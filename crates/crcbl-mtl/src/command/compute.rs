//! Compute passes, pipeline binding, dispatches and the indirect argument
//! size.

use crcbl_hal::{
    BufferHandle,
    CommandEncoder,
    ComputePassDesc,
    ComputePipelineHandle,
    HalError,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBuffer,
    MTLCommandBuffer,
    MTLCommandEncoder as _,
    MTLComputeCommandEncoder,
    // The compute pass's descriptor form, taken only when a pass carries
    // timestamps: `sampleBufferAttachments` is the only place a compute encoder
    // can be told to sample counters at its own boundaries.
    MTLComputePassDescriptor,
};

use crate::device::to_ns;

use super::{
    MetalCommandEncoder,
    Open,
    UNLABELLED_COMPUTE_PASS,
};

impl MetalCommandEncoder {
    /// Opens a compute pass, **and the `MTLComputeCommandEncoder` that is its
    /// Metal object**.
    ///
    /// The encoder's lifetime is the pass's, which is the one shape that keeps
    /// the seam's scope and Metal's agreeing: everything a compute pass does —
    /// the pipeline state, the argument tables a `bind_group` writes, the
    /// dispatches — lives on that encoder and dies with `endEncoding`. Opening
    /// it at the first dispatch instead would leave `bind_group` and
    /// `bind_compute_pipeline` with nowhere to record, which is precisely the
    /// state this backend was in before compute could dispatch at all.
    pub(super) fn begin_compute_pass_impl(&mut self, desc: &ComputePassDesc<'_>) {
        if !self.ok() {
            return;
        }
        if self.in_compute_pass || self.in_render_pass {
            self.fail(HalError::InvalidDescriptor(
                "begin_compute_pass inside a pass; passes do not nest".to_string(),
            ));
            return;
        }
        if desc.statistics_writes.is_some() {
            self.fail(HalError::Unsupported {
                backend: crcbl_hal::BackendKind::Metal,
                what: crcbl_hal::NO_PIPELINE_STATISTICS,
            });
            return;
        }
        let Ok(samples) = self.pass_timestamps("begin_compute_pass", desc.timestamp_writes) else {
            return;
        };
        // Metal raises on a second encoder, so the copy encoder a preceding
        // upload left open goes first — which is also this backend's barrier.
        self.close_open();
        let Some(raw) = self.raw.as_ref() else {
            return;
        };
        // **Two ways to open the same encoder, and the descriptor form is taken
        // only when there is something to put in a descriptor.**
        // `MTLComputePassDescriptor` exists for exactly one reason here — its
        // `sampleBufferAttachments` is the only place a compute encoder can be
        // told to sample counters at its own boundaries — and its other
        // property, `dispatchType`, defaults to the `Serial` that
        // `computeCommandEncoder` gives. So the two are equivalent for an
        // untimed pass, and the plain call is the one every existing test on
        // this backend drives.
        let encoder = match &samples {
            None => raw.computeCommandEncoder(),
            Some(samples) => {
                let descriptor = MTLComputePassDescriptor::computePassDescriptor();
                samples.attach_compute(&descriptor);
                raw.computeCommandEncoderWithDescriptor(&descriptor)
            }
        };
        let Some(encoder) = encoder else {
            self.fail(HalError::DeviceLost(
                "MTLCommandBuffer::computeCommandEncoder returned nil".to_string(),
            ));
            return;
        };
        self.epoch += 1;
        encoder.setLabel(Some(&NSString::from_str(
            desc.label.unwrap_or(UNLABELLED_COMPUTE_PASS),
        )));
        self.open = Open::Compute(encoder);
        self.in_compute_pass = true;
        self.timed_compute_empty = samples.is_some();
        if let Some(label) = desc.label {
            self.begin_debug_label(label);
            self.compute_pass_label = true;
        }
    }

    pub(super) fn end_compute_pass_impl(&mut self) {
        if !self.in_compute_pass {
            return;
        }
        if core::mem::take(&mut self.compute_pass_label) {
            self.end_debug_label();
        }
        // Not gated on `ok`, as `end_render_pass`: an already-failed encoder
        // still has to close its compute encoder, because `commit` with one
        // still encoding raises.
        self.close_open();
        self.in_compute_pass = false;
    }

    /// Sets the pipeline state, and records the threadgroup size the dispatch
    /// after it will need.
    ///
    /// Metal takes threads-per-threadgroup at
    /// `dispatchThreadgroups:threadsPerThreadgroup:` while every other backend
    /// reads it out of the module, which is why
    /// [`ComputePipelineDesc::workgroup_size`](crcbl_hal::ComputePipelineDesc::workgroup_size)
    /// exists — see `crcbl_mtl::pipeline`, where the size is checked and
    /// stored on the pipeline entry. This is where it comes back off.
    pub(super) fn bind_compute_pipeline_impl(&mut self, pipeline: ComputePipelineHandle) {
        if !self.ok() {
            return;
        }
        let Open::Compute(encoder) = &self.open else {
            self.fail(HalError::InvalidDescriptor(
                "bind_compute_pipeline outside a compute pass: Metal keeps pipeline state on the \
                 compute encoder, so there is nowhere to record it"
                    .to_string(),
            ));
            return;
        };
        let encoder = encoder.clone();
        let bound = match self.device.compute_pipeline_raw(pipeline) {
            Ok(bound) => bound,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let mask = bound.mask;
        encoder.setComputePipelineState(&bound.raw);
        self.bound_threads = Some(bound.threads_per_threadgroup);
        // `setComputePipelineState:` changes what the argument tables are read
        // as, so every group in force has to be reconsidered under the new
        // pipeline's mask — including one bound before any pipeline was, which
        // the seam permits. See `RenderArguments`, whose argument this is.
        self.compute_mask = mask;
        for (_, bindings, applied) in &mut self.compute_groups {
            if *applied == mask {
                continue;
            }
            *applied = mask;
            crate::binding::apply_compute(bindings, &encoder, &mut self.binds, mask);
        }
    }

    pub(super) fn dispatch_impl(&mut self, x: u32, y: u32, z: u32) {
        let Some((encoder, threads)) = self.dispatch_target("dispatch") else {
            return;
        };
        // A dispatch of nothing, which `vkCmdDispatch` accepts as a no-op — and
        // which a caller computing `count.div_ceil(WORKGROUP_SIZE)` writes
        // whenever `count` is zero. Metal's header documents every threadgroup
        // count as at least one, and its validation layer raises on a zero,
        // which aborts the process; the no-op is performed here instead.
        if x == 0 || y == 0 || z == 0 {
            return;
        }
        self.timed_compute_empty = false;
        encoder.dispatchThreadgroups_threadsPerThreadgroup(
            objc2_metal::MTLSize {
                width: to_ns(u64::from(x)),
                height: to_ns(u64::from(y)),
                depth: to_ns(u64::from(z)),
            },
            threads,
        );
    }

    /// `dispatchThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerThreadgroup:`.
    ///
    /// The argument structure is `MTLDispatchThreadgroups­IndirectArguments` —
    /// three `uint32_t`s, field for field what Vulkan calls
    /// `VkDispatchIndirectCommand`, which is what lets one compute pass write
    /// arguments both backends read. The **threadgroup size is still a CPU
    /// value**: only the counts come from the buffer.
    pub(super) fn dispatch_indirect_impl(&mut self, args: BufferHandle, offset: u64) {
        let Some((encoder, threads)) = self.dispatch_target("dispatch_indirect") else {
            return;
        };
        let Some(raw) = self.buffer(args) else {
            return;
        };
        // Metal reads three `uint32_t`s and bounds-checks neither the offset
        // nor the span, so a short buffer is a GPU fault rather than an error.
        // Refused here while it is still one a caller can catch.
        let length = raw.length() as u64;
        if offset
            .checked_add(DISPATCH_ARGUMENTS_BYTES)
            .is_none_or(|end| end > length)
        {
            self.fail(HalError::InvalidDescriptor(format!(
                "dispatch_indirect reads {DISPATCH_ARGUMENTS_BYTES} bytes at offset {offset} of a \
                 {length}-byte buffer"
            )));
            return;
        }
        self.timed_compute_empty = false;
        // SAFETY: `objc2` marks this unsafe because Metal bounds-checks neither
        // the offset nor the argument structure it reads. The span was checked
        // against this buffer's own length just above, the buffer is kept alive
        // by the `Retained` held here, and the encoder is the open one.
        unsafe {
            encoder
                .dispatchThreadgroupsWithIndirectBuffer_indirectBufferOffset_threadsPerThreadgroup(
                    &raw,
                    to_ns(offset),
                    threads,
                );
        }
    }

    /// The open compute encoder and the threadgroup size a dispatch needs, or
    /// the failure that says which is missing.
    ///
    /// The compute twin of [`Self::draw_target`], and refused for the same
    /// reason: Metal answers a dispatch with no pipeline bound by raising,
    /// which aborts the process, so it is caught here while it is still an
    /// error a caller can handle.
    fn dispatch_target(
        &mut self,
        what: &str,
    ) -> Option<(
        Retained<ProtocolObject<dyn MTLComputeCommandEncoder>>,
        objc2_metal::MTLSize,
    )> {
        if !self.ok() {
            return None;
        }
        let Open::Compute(encoder) = &self.open else {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} outside a compute pass; the seam places every dispatch inside one"
            )));
            return None;
        };
        let encoder = encoder.clone();
        let Some(threads) = self.bound_threads else {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} with no compute pipeline bound: Metal takes the threadgroup size at the \
                 dispatch and raises rather than reporting it, and a raise aborts the process"
            )));
            return None;
        };
        Some((encoder, threads))
    }
}

/// Bytes an indirect dispatch reads: `MTLDispatchThreadgroupsIndirectArguments`
/// is three `uint32_t`s, fixed by Metal's own header.
const DISPATCH_ARGUMENTS_BYTES: u64 = 12;
