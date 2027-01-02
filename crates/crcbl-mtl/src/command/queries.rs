//! Timestamped passes and query-set writes and resolves.

use core::ops::Range;

use crcbl_hal::{
    BufferHandle,
    HalError,
    PassTimestampWrites,
    QuerySetHandle,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{
    NSRange,
    NSUInteger,
};
use objc2_metal::{
    MTLBlitCommandEncoder,
    MTLBuffer,
    // The compute pass's descriptor form, taken only when a pass carries
    // timestamps: `sampleBufferAttachments` is the only place a compute encoder
    // can be told to sample counters at its own boundaries.
    MTLComputePassDescriptor,
    // `MTLCounterDontSample` is the sentinel that keeps the stage boundaries the
    // seam does *not* name from sampling — an index left at its default is a
    // real index, not an absence.
    MTLCounterDontSample,
    MTLCounterSampleBuffer,
    MTLRenderPassDescriptor,
};

use crate::device::{
    QuerySetRaw,
    to_ns,
};

use super::MetalCommandEncoder;

/// The sample buffer and the two sample indices a timed pass carries, in
/// Metal's own types.
///
/// Built by [`MetalCommandEncoder::pass_timestamps`] from the seam's
/// [`PassTimestampWrites`], which is where the pair is validated.
pub(super) struct PassSamples {
    raw: Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>,
    beginning_of_pass: NSUInteger,
    end_of_pass: NSUInteger,
}

impl PassSamples {
    /// Fills a render pass descriptor's first sample-buffer attachment.
    ///
    /// The vertex start opens the pair. **Both stage ends write the closing
    /// slot**: a clear-only pass on Apple silicon runs no fragment stage, so
    /// sampling only its end leaves zero in a fresh buffer or an older pass's
    /// timestamp in a reused one. Vertex completion supplies the end in that
    /// case; fragment completion overwrites it when that later stage runs.
    ///
    /// This preserves fragment work in the measured interval without changing
    /// the seam's two-query representation or its GPU-side resolve path. The
    /// M3 Pro probe in `docs/metal-local-baseline.md` reproduces both the
    /// missing stage and the reused-buffer case under strict Metal validation.
    /// Fragment start is not sampled: leaving its index at a default would
    /// overwrite a query the pass did not ask to write.
    ///
    /// Attachment `0` because the seam names one set per pass. Metal's array has
    /// several slots so that a pass can sample several counter sets at once,
    /// which nothing above this seam can ask for.
    pub(super) fn attach_render(&self, descriptor: &MTLRenderPassDescriptor) {
        // SAFETY: `objc2` marks the subscript unsafe because Metal does not
        // bounds-check the attachment index. Zero is inside every
        // `MTLRenderPassSampleBufferAttachmentDescriptorArray` there is — the
        // array is fixed-size and non-empty on every device.
        let slot = unsafe {
            descriptor
                .sampleBufferAttachments()
                .objectAtIndexedSubscript(0)
        };
        slot.setSampleBuffer(Some(&self.raw));
        // SAFETY: `objc2` marks these unsafe because Metal does not bounds-check
        // a sample index against the buffer's `sampleCount`.
        // `crate::query::check_timestamp_pair` has bounded both against the
        // set's own count, which is that `sampleCount`; `MTLCounterDontSample`
        // is the API's own sentinel and is exempt from the bound by definition.
        unsafe {
            slot.setStartOfVertexSampleIndex(self.beginning_of_pass);
            slot.setEndOfVertexSampleIndex(self.end_of_pass);
            slot.setStartOfFragmentSampleIndex(MTLCounterDontSample);
            slot.setEndOfFragmentSampleIndex(self.end_of_pass);
        }
    }

    /// Fills a compute pass descriptor's first sample-buffer attachment.
    ///
    /// Simpler than the render side because a compute encoder has one stage:
    /// `startOfEncoderSampleIndex` and `endOfEncoderSampleIndex` are the seam's
    /// two boundaries with nothing to sit between them.
    pub(super) fn attach_compute(&self, descriptor: &MTLComputePassDescriptor) {
        // SAFETY: as `attach_render` — zero is inside every
        // `MTLComputePassSampleBufferAttachmentDescriptorArray`.
        let slot = unsafe {
            descriptor
                .sampleBufferAttachments()
                .objectAtIndexedSubscript(0)
        };
        slot.setSampleBuffer(Some(&self.raw));
        // SAFETY: as `attach_render` — both indices were bounded against this
        // buffer's `sampleCount` by `crate::query::check_timestamp_pair`.
        unsafe {
            slot.setStartOfEncoderSampleIndex(self.beginning_of_pass);
            slot.setEndOfEncoderSampleIndex(self.end_of_pass);
        }
    }
}

impl MetalCommandEncoder {
    /// Records that this recording named `raw`, once, for `finish` to hand to
    /// submission's query-wait tracking.
    fn note_query_set(&mut self, raw: &QuerySetRaw) {
        if !self.query_sets.iter().any(|held| held.same_object(raw)) {
            self.query_sets.push(raw.clone());
        }
    }

    /// Resolves the sample buffer a pass's timestamps go into, or fails the
    /// encoder saying why.
    ///
    /// `Ok(None)` is a pass that asked for no timestamps, which is every pass
    /// but a timed one. `Err(())` means the encoder has already been failed and
    /// the caller must return without opening anything.
    ///
    /// **A malformed pair fails rather than being dropped**, which is the seam's
    /// rule (`crcbl_hal::null`'s recorder reports the identical two violations)
    /// and `crcbl_mtl::query`'s `check_timestamp_pair` is where the three
    /// conditions live so a machine without Metal can check them. Dropping one
    /// silently would leave the caller reading zeros out of a set nothing wrote
    /// and reporting them as timings, which is the shape the whole capability
    /// model exists to prevent.
    ///
    /// **A device without the feature never reaches the failure path**, and it
    /// is `Device::create_query_set` that makes that true rather than a check
    /// here: it refuses [`QueryKind::Timestamp`](crcbl_hal::QueryKind::Timestamp)
    /// on such a device, so no handle of that kind can exist to be named, and a
    /// stale or foreign one is an invalid-handle failure instead. Above the
    /// seam, `crcbl_render::PassTimers` gates on the feature bit and builds
    /// nothing without it, so nothing records a timed pass there at all. That is
    /// the whole of the seam's degrading rule on this backend: the HUD shows
    /// blanks, the frame still renders.
    pub(super) fn pass_timestamps(
        &mut self,
        what: &'static str,
        writes: Option<PassTimestampWrites>,
    ) -> Result<Option<PassSamples>, ()> {
        let Some(writes) = writes else {
            return Ok(None);
        };
        let resolved = match self.device.query_set_raw(writes.set) {
            Ok(resolved) => resolved,
            Err(error) => {
                self.fail(error);
                return Err(());
            }
        };
        if let Err(error) =
            crate::query::check_timestamp_pair(what, &writes, resolved.kind, resolved.count)
        {
            self.fail(error);
            return Err(());
        }
        self.note_query_set(&resolved.raw);
        let QuerySetRaw::Counters(raw) = resolved.raw else {
            // Unreachable through `check_timestamp_pair`, which has just
            // established the kind is `Timestamp` and therefore that the object
            // is a counter sample buffer. Reported rather than asserted, because
            // the alternative is a panic inside a seam call.
            self.fail(HalError::Backend(format!(
                "{what} named a timestamp set whose Metal object is not an \
                 MTLCounterSampleBuffer"
            )));
            return Err(());
        };
        Ok(Some(PassSamples {
            raw,
            beginning_of_pass: to_ns(u64::from(writes.beginning_of_pass)),
            end_of_pass: to_ns(u64::from(writes.end_of_pass)),
        }))
    }

    /// Whether a command the seam places *between* passes may be recorded here,
    /// recording the failure if it may not.
    ///
    /// [`Self::blit`] refuses the same case, and this exists so the two query
    /// commands say which call was refused rather than borrowing the copy's
    /// sentence. The rule is the seam's rather than Metal's —
    /// `crcbl_hal::null`'s recorder puts `ResetQuerySet` and `ResolveQuerySet`
    /// through the same `need_outside` check copies and barriers get — but Metal
    /// is where it bites: opening a blit encoder inside a pass ends that pass's
    /// own encoder, taking its pipeline state and argument tables with it.
    fn outside_a_pass(&mut self, what: &'static str) -> bool {
        if self.in_render_pass || self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} inside a pass: the seam records it between passes, and serving it here \
                 would end the pass's own encoder"
            )));
            return false;
        }
        true
    }

    /// Metal has no `vkCmdResetQueryPool`: that pool is a plain `MTLBuffer`
    /// (`crate::query` says why) and a fresh allocation's contents are not
    /// promised to be anything. So "reset so it can be written again" is a
    /// `fillBuffer:range:value:` of zero — the same call `clear_buffer` makes.
    /// An `MTLCounterSampleBuffer` is opaque — it has no contents a blit can
    /// reach and no reset call of its own — and a sample index is written
    /// wholesale by the pass that names it; an index no pass has written
    /// resolves to `MTLCounterErrorValue`, which `Device::query_results`
    /// already reports as zero. Recorded through the blit encoder;
    /// `crcbl_hal::null`'s recorder puts `ResetQuerySet` through the same
    /// `need_outside` check.
    pub(super) fn reset_query_set_impl(&mut self, set: QuerySetHandle, range: Range<u32>) {
        if !self.ok() {
            return;
        }
        let resolved = match self.device.query_set_raw(set) {
            Ok(resolved) => resolved,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let count = resolved.count;
        if range.end > count {
            self.fail(HalError::InvalidDescriptor(format!(
                "reset_query_set range {}..{} exceeds the set's {count} queries",
                range.start, range.end
            )));
            return;
        }
        if range.start >= range.end {
            return;
        }
        // Before the kind is looked at, so the seam's scope rule is reported the
        // same way whichever object is behind the handle — a check that applies
        // to one kind and silently not the other is worse than none.
        if !self.outside_a_pass("reset_query_set") {
            return;
        }
        let QuerySetRaw::Visibility(raw) = &resolved.raw else {
            return;
        };
        let Some(encoder) = self.blit() else {
            return;
        };
        self.note_query_set(&resolved.raw);
        let queries = u64::from(range.end - range.start);
        let kind = resolved.kind;
        encoder.fillBuffer_range_value(
            raw,
            NSRange::new(
                to_ns(crate::query::span_bytes(kind, u64::from(range.start))),
                to_ns(crate::query::span_bytes(kind, queries)),
            ),
            0,
        );
    }

    /// An occlusion pool is already one `u64` per query, which is the layout
    /// the seam's two read paths assume, so it is `copyFromBuffer:…:size:` at
    /// `crate::query`'s offsets. A counter sample buffer is opaque and its
    /// values come out through
    /// `resolveCounters:inRange:destinationBuffer:destinationOffset:`, which
    /// writes the counter set's own structure per query — one `u64` for a
    /// timestamp, a whole `MTLCounterResultStatistic` for a statistics query.
    ///
    /// `crate::query`'s `check_destination` names the real stride in the error
    /// rather than reporting a size mismatch. `crcbl_mtl::adapter` leaves the
    /// minimum constant buffer alignment at the seam's floor; reading it
    /// rather than spelling a constant is what keeps the check and the promise
    /// the same number.
    pub(super) fn resolve_query_set_impl(
        &mut self,
        set: QuerySetHandle,
        range: Range<u32>,
        dst: BufferHandle,
        dst_offset: u64,
    ) {
        if !self.ok() {
            return;
        }
        let resolved = match self.device.query_set_raw(set) {
            Ok(resolved) => resolved,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(destination) = self.buffer(dst) else {
            return;
        };
        let count = resolved.count;
        if range.end > count {
            self.fail(HalError::InvalidDescriptor(format!(
                "resolve_query_set range {}..{} exceeds the set's {count} queries",
                range.start, range.end
            )));
            return;
        }
        let kind = resolved.kind;
        let queries = u64::from(range.end.saturating_sub(range.start));
        if let Err(error) =
            crate::query::check_destination(kind, dst_offset, queries, destination.length() as u64)
        {
            self.fail(error);
            return;
        }
        if matches!(resolved.raw, QuerySetRaw::Counters(_))
            && let Err(error) = crate::query::check_resolve_alignment(
                dst_offset,
                self.device.caps.limits.min_uniform_buffer_offset_alignment,
            )
        {
            self.fail(error);
            return;
        }
        if queries == 0 {
            return;
        }
        if !self.outside_a_pass("resolve_query_set") {
            return;
        }
        let Some(encoder) = self.blit() else {
            return;
        };
        self.note_query_set(&resolved.raw);
        match &resolved.raw {
            QuerySetRaw::Visibility(raw) => {
                // SAFETY: `objc2` marks this unsafe because Metal bounds-checks
                // neither offset nor size. The source span was bounded by the
                // set's own query count and the destination span by the
                // destination's own `length()` immediately above, and both
                // objects are kept alive by the `Retained` held across the call.
                unsafe {
                    encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                        raw,
                        to_ns(crate::query::span_bytes(kind, u64::from(range.start))),
                        &destination,
                        to_ns(dst_offset),
                        to_ns(crate::query::span_bytes(kind, queries)),
                    );
                }
            }
            QuerySetRaw::Counters(raw) => {
                // SAFETY: `objc2` marks this unsafe because Metal bounds-checks
                // neither the sample range nor the destination offset. The range
                // was bounded by the set's own `sampleCount` and the destination
                // span by the destination's own `length()` at the kind's stride,
                // both immediately above, and the offset was checked against the
                // alignment this device promises. Both objects are kept alive by
                // the `Retained` held across the call.
                unsafe {
                    encoder.resolveCounters_inRange_destinationBuffer_destinationOffset(
                        raw,
                        NSRange::new(to_ns(u64::from(range.start)), to_ns(queries)),
                        &destination,
                        to_ns(dst_offset),
                    );
                }
            }
        }
    }
}

#[cfg(all(test, feature = "mtl-e2e"))]
mod timestamp_tests {
    use super::*;
    use objc2_foundation::{
        NSRange,
        NSString,
    };
    use objc2_metal::{
        MTLCommandBuffer,
        MTLCommandBufferStatus,
        MTLCommandEncoder,
        MTLCommandQueue as _,
        MTLCounterSampleBufferDescriptor,
        MTLDevice as _,
        MTLLibrary as _,
        MTLLoadAction,
        MTLPixelFormat,
        MTLPrimitiveType,
        MTLRenderCommandEncoder,
        MTLRenderPassDescriptor,
        MTLRenderPipelineDescriptor,
        MTLStorageMode,
        MTLStoreAction,
        MTLTextureDescriptor,
        MTLTextureUsage,
    };

    /// Removing either closing sample loses fragment work or leaves stale data
    /// after a clear-only pass. Independent stage samples check both cases.
    #[test]
    #[ignore = "executes a shader on a real Metal device; run tests/run-mtl-e2e.sh"]
    fn render_timestamps_include_fragments_and_refresh_after_a_clear_only_pass() {
        let (_validated, device) = crate::device::tests::open_device();
        let raw = &device.inner.raw;
        if !raw.supportsCounterSampling(crate::adapter::TIMESTAMP_SAMPLING_POINT) {
            eprintln!("timestamp regression: this device cannot sample at stage boundaries");
            return;
        }
        let Some(set) = crate::adapter::counter_set(raw, crcbl_hal::QueryKind::Timestamp) else {
            eprintln!("timestamp regression: this device has no timestamp counter set");
            return;
        };
        // Opening, closing, and the independent fragment-start sample.
        const SAMPLES: usize = 3;
        let desc = MTLCounterSampleBufferDescriptor::new();
        desc.setCounterSet(Some(&set));
        desc.setStorageMode(MTLStorageMode::Shared);
        // SAFETY: `SAMPLES` slots, and every index below is less than it.
        unsafe { desc.setSampleCount(SAMPLES) };
        let samples = raw
            .newCounterSampleBufferWithDescriptor_error(&desc)
            .expect("shared timestamp samples");
        let writes = PassSamples {
            raw: samples.clone(),
            beginning_of_pass: 0,
            end_of_pass: 1,
        };
        let texture_desc = MTLTextureDescriptor::new();
        // SAFETY: 256 is nonzero and within every Metal device's texture limit.
        unsafe {
            texture_desc.setWidth(256);
            texture_desc.setHeight(256);
        }
        texture_desc.setPixelFormat(MTLPixelFormat::RGBA8Unorm);
        texture_desc.setUsage(MTLTextureUsage::RenderTarget);
        let texture = raw.newTextureWithDescriptor(&texture_desc).expect("target");
        let source = NSString::from_str(
            "#include <metal_stdlib>\nusing namespace metal;\n\
             vertex float4 vs(uint id [[vertex_id]]) {\
             float2 p[3] = {float2(-1,-1),float2(1,-1),float2(0,1)};\
             return float4(p[id],0,1); }\n\
             fragment float4 fs() { return float4(1,0,0,1); }",
        );
        let library = raw
            .newLibraryWithSource_options_error(&source, None)
            .expect("timestamp workload shaders");
        let pipeline_desc = MTLRenderPipelineDescriptor::new();
        pipeline_desc.setVertexFunction(
            library
                .newFunctionWithName(&NSString::from_str("vs"))
                .as_deref(),
        );
        pipeline_desc.setFragmentFunction(
            library
                .newFunctionWithName(&NSString::from_str("fs"))
                .as_deref(),
        );
        // SAFETY: attachment zero exists on every render pipeline descriptor.
        unsafe { pipeline_desc.colorAttachments().objectAtIndexedSubscript(0) }
            .setPixelFormat(MTLPixelFormat::RGBA8Unorm);
        let pipeline = raw
            .newRenderPipelineStateWithDescriptor_error(&pipeline_desc)
            .expect("timestamp workload pipeline");
        for draw in [true, false, true, false] {
            let pass = MTLRenderPassDescriptor::renderPassDescriptor();
            // SAFETY: attachment zero exists.
            unsafe {
                let color = pass.colorAttachments().objectAtIndexedSubscript(0);
                color.setTexture(Some(&texture));
                color.setLoadAction(MTLLoadAction::Clear);
                color.setStoreAction(MTLStoreAction::Store);
            }
            writes.attach_render(&pass);
            // SAFETY: sample 2 is inside the three-slot buffer. This independent
            // fragment-start sample must precede the closing query when drawing,
            // so dropping the fragment-end write cannot pass on vertex time alone.
            unsafe {
                pass.sampleBufferAttachments()
                    .objectAtIndexedSubscript(0)
                    .setStartOfFragmentSampleIndex(2);
            }
            let commands = device.inner.queue.commandBuffer().expect("command buffer");
            let encoder = commands
                .renderCommandEncoderWithDescriptor(&pass)
                .expect("render encoder");
            if draw {
                encoder.setRenderPipelineState(&pipeline);
                // SAFETY: the shader indexes three literal vertices and no resources.
                unsafe {
                    encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3)
                };
            }
            encoder.endEncoding();
            commands.commit();
            commands.waitUntilCompleted();
            assert_eq!(commands.status(), MTLCommandBufferStatus::Completed);
            // SAFETY: the GPU completed and the range covers exactly the
            // `SAMPLES` slots the buffer was created with.
            let data = unsafe { samples.resolveCounterRange(NSRange::new(0, SAMPLES)) }
                .expect("resolved samples");
            let bytes = data.to_vec();
            let values: Vec<u64> = bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|word| u64::from_ne_bytes(*word))
                .collect();
            assert_eq!(values.len(), SAMPLES);
            assert!(values[1] > values[0], "draw={draw}: {values:?}");
            if draw {
                assert!(
                    values[2] > values[0] && values[1] > values[2],
                    "closing query must include fragment completion: {values:?}"
                );
            } else {
                assert!(
                    values[0] > values[2],
                    "clear completion must refresh the reused query: {values:?}"
                );
            }
        }
    }
}
