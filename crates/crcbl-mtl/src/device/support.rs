//! What this backend does with each seam behaviour.

use crcbl_hal::{
    Capability,
    Features,
    Support,
};

use super::MetalDevice;

impl MetalDevice {
    /// What this backend does with each seam behaviour.
    ///
    /// A refusal names whose it is, which is what [`Support::NotOnThisDevice`]
    /// and [`Support::No`] separate. [`crcbl_hal::DivergenceKind`] sorts the
    /// `DIVERGENCES` rows, not these answers.
    ///
    /// * **This device or system did not grant it, or the caller did not ask
    ///   for it.** Features are reported from the device, the system the
    ///   selector arrives in, or a call this backend makes, and only for what
    ///   the caller requested; a device without the feature answers
    ///   [`Support::NotOnThisDevice`] through `gated`, naming the missing part
    ///   rather than claiming Metal or this crate cannot.
    /// * **The backend itself refuses it.** `Support::No` carries the refusal's
    ///   reason: the seam has no begin/end verb for `OcclusionQuery`, and
    ///   `sampleTimestamps:gpuTimestamp:` is already called by
    ///   `crate::adapter::sample_correlation` and converted by
    ///   `crate::query::timestamp_nanos`, but `Device::gpu_clock` itself is not
    ///   bound here yet.
    ///
    /// Exhaustive with no wildcard arm, and `deny`-ed as such: a capability
    /// added to the enum must be answered here.
    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    pub(super) fn supports_impl(&self, capability: Capability) -> Support {
        let has = self.inner.caps.features;
        let gated = |feature: Features, why: &'static str| -> Support {
            Support::granted(has, feature, why)
        };

        match capability {
            // `MTLBlitCommandEncoder fillBuffer:range:value:` takes a
            // `uint8_t`, so a zero fill is represented directly.
            Capability::BufferFillZero => Support::Yes,
            Capability::ImageToImageCopy => Support::Yes,
            // A Metal depth texture is a single-plane typed texture, so the blit
            // encoder's texture↔buffer calls take it with the bytes-per-row
            // `conv::copy_footprint` computes from the depth aspect's own texel
            // size — the same call and the same footprint a colour copy uses.
            Capability::DepthImageCopy => Support::Yes,
            // `MTLRenderPassColorAttachmentDescriptor` carries `resolveTexture`
            // and a `MTLStoreAction` that resolves.
            Capability::MsaaResolveAttachment => Support::Yes,
            Capability::StencilReference => Support::Yes,
            // **No longer this backend's refusal, which is why it goes through
            // `gated`.** `crcbl_mtl::indirect_count` packs the argument
            // structures with a compute kernel that runs before the render
            // encoder opens and leaves every structure past the count with no
            // instances, and `crcbl_mtl::command`'s `indirect_count` issues the
            // draws. The flag is `crate::adapter`'s to decide and is on for
            // every adapter, so only a device that did not ask for it lacks it;
            // the shared sentence is what
            // `command`'s refusal reports too, so the two cannot drift.
            Capability::DrawIndirectCount => gated(
                Features::DRAW_INDIRECT_COUNT,
                crcbl_hal::METAL_NO_DRAW_INDIRECT_COUNT,
            ),
            // A multi-draw is a loop over the argument structures, so a stride
            // larger than one of them is exactly what the loop steps by.
            Capability::IndirectArgumentPaddedStride => Support::Yes,
            // Adapter reporting and pipeline creation share the Metal3/macOS13
            // gate. Paravirtual devices remain NotOnThisDevice, not a backend gap.
            Capability::MeshShading => gated(
                Features::MESH_SHADER,
                "this device reports no MESH_SHADER, which takes asking for it on a Metal 3 \
                 device on macOS 13 or later",
            ),
            Capability::TaskShaderStage => gated(
                Features::TASK_SHADER,
                "this device reports no TASK_SHADER, which takes asking for it on a Metal 3 \
                 device on macOS 13 or later",
            ),
            Capability::UpdateBindGroup => Support::Yes,
            // `create_pipeline_layout` places the block at the buffer index the
            // committed MSL puts it at — one past every binding, which
            // `crcbl_mtl::argument` derives — and `push_constants` sends it with
            // `setBytes:length:atIndex:` or its vertex/fragment twins.
            // `setBytes:` is on every Metal encoder, so every adapter has the
            // flag and the gate below fires only on a device that did not ask
            // for it.
            Capability::PushConstants => gated(
                Features::PUSH_CONSTANTS,
                "this device reports no PUSH_CONSTANTS",
            ),
            // `create_bind_group_layout` turns a VARIABLE_COUNT slot into one
            // argument buffer of `MTLBuffer::gpuAddress` values, the bind group
            // fills it and keeps its contents resident with `useResource:`, and
            // `crcbl_mtl::binding` carries the construction. The gate is
            // `crate::adapter`'s `gpu_address_is_available`, the macOS 13
            // check: CI's `Apple Paravirtual device` answers `Metal3 = false`
            // and `Tier1` and still serves the address table correctly.
            Capability::BindlessDescriptorArray => gated(
                Features::DESCRIPTOR_INDEXING,
                "this device reports no DESCRIPTOR_INDEXING, which takes asking for it on \
                 macOS 13 or later, where MTLBuffer::gpuAddress, the value the argument-buffer \
                 table is filled with, arrives",
            ),
            Capability::StorageImageBinding => Support::Yes,
            Capability::PolygonModeLine => gated(
                Features::POLYGON_MODE_LINE,
                "this device reports no POLYGON_MODE_LINE",
            ),
            // The one flag `crate::adapter` withholds from a measurement rather
            // than a query: a paravirtual GPU accepts `setDepthClipMode:` and
            // clips the primitive regardless, so `crate::quirk` takes the flag
            // off that device and `create_graphics_pipeline` refuses the state.
            Capability::DepthClamp => gated(
                Features::DEPTH_CLAMP,
                "this device reports no DEPTH_CLAMP, which takes asking for it on a device that \
                 honours it: crcbl_mtl::quirk withholds it from a paravirtual GPU, which was \
                 measured to accept MTLDepthClipMode::Clamp and clip the primitive anyway",
            ),
            Capability::SamplerAnisotropy => gated(
                Features::SAMPLER_ANISOTROPY,
                "this device reports no SAMPLER_ANISOTROPY",
            ),
            // **Not a device question, unlike the two query arms below.**
            // `visibilityResultBuffer` is a property of every
            // `MTLRenderPassDescriptor` and `crate::adapter` reports
            // `Features::OCCLUSION_QUERY` unconditionally, so a gate here would
            // never fire; what is missing is a verb on
            // `crcbl_hal::CommandEncoder` that would put a
            // `setVisibilityResultMode:offset:` around a draw, and no device
            // supplies one. `create_query_set` refuses the same set with the
            // same sentence, and every other backend answers this identically.
            Capability::OcclusionQuery => Support::No(crcbl_hal::NO_OCCLUSION_QUERY_VERB),
            // **The one query capability with a whole path behind it.**
            // `Capability::TimestampQuery` is "a QueryKind::Timestamp query set,
            // the PassTimestampWrites that fill it and the query_results that
            // read it", and all three are here: `create_query_set` builds an
            // `MTLCounterSampleBuffer` over `MTLCommonCounterSetTimestamp`,
            // `crcbl_mtl::command` puts it in a pass descriptor's
            // `sampleBufferAttachments` with the seam's two indices, and
            // `query_results` resolves it and converts to nanoseconds. The gate
            // is the device's, and it is two questions rather than one — see
            // `crate::adapter`'s `features_of`.
            //
            // **It has run on hardware**, including render and compute
            // boundaries, GPU-side resolves, gated submissions and fresh and
            // reused sets; `docs/metal-local-baseline.md` records the evidence.
            // `query_results` waits for the last command buffer that named the
            // set. Of the two counter-sampled query kinds,
            // `crcbl_hal::DIVERGENCES` has no timestamp row and keeps the
            // pipeline-statistics row. `Support` is still the *device's*
            // verdict: a device reporting the flag has answered
            // both questions the code depends on. The Mac in CI reports neither
            // flag and takes `NotOnThisDevice` through `gated`, which is the
            // honest answer there.
            Capability::TimestampQuery => gated(
                Features::TIMESTAMP_QUERY,
                "this device reports no TIMESTAMP_QUERY, which takes asking for it on a \
                 device that advertises MTLCommonCounterSetTimestamp in MTLDevice::counterSets \
                 and answers supportsCounterSampling: at a stage boundary, which is where a pass \
                 descriptor's sampleBufferAttachments take their samples",
            ),
            // **This claims what the capability defines and no more.**
            // `Capability::PipelineStatisticsQuery` is "a
            // QueryKind::PipelineStatistics query set" and nothing else. The
            // seam's `PassStatisticsWrites` exists, but `crcbl_mtl::command`
            // refuses it with `crcbl_hal::NO_PIPELINE_STATISTICS`, so nothing a
            // caller records through this seam writes into the set.
            // What is claimed is that `create_query_set` builds an
            // `MTLCounterSampleBuffer` over `MTLCommonCounterSetStatistic` of
            // the size asked for, that `resolve_query_set` reaches it at the
            // `MTLCounterResultStatistic` width `crate::query` derives, and that
            // `destroy_query_set` releases it. `query_results` is the one verb
            // that refuses, and it refuses on the width rather than on the kind
            // — `STATISTICS_ARE_WIDER_THAN_A_U64` says so, and `crcbl-dx12`
            // refuses the identical read in the identical words.
            Capability::PipelineStatisticsQuery => gated(
                Features::PIPELINE_STATISTICS_QUERY,
                "this device reports no PIPELINE_STATISTICS_QUERY, which takes asking for it on \
                 a device that advertises MTLCommonCounterSetStatistic in \
                 MTLDevice::counterSets",
            ),
            // The trait's refusing `Device::gpu_clock` is this backend's: see
            // the `DIVERGENCES` row.
            Capability::GpuClock => Support::No(crcbl_hal::NO_GPU_CLOCK),
            // `MTLSharedEvent` is the seam's timeline almost verbatim: a
            // monotonic `u64` the GPU signals and waits on, the host reads
            // through `signaledValue` and writes through `setSignaledValue:`.
            Capability::TimelineSemaphore
            | Capability::CpuTimelineWait
            | Capability::CpuTimelineSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE",
            ),
            Capability::BinarySemaphore => Support::Yes,
            // `encodeWaitForEvent:value:` blocks the command buffer until the
            // event reaches the value, and `setSignaledValue:` can deliver that
            // value from outside the queue — so a wait may be submitted before
            // anything has signalled it. One queue is not the obstacle it was
            // while the seam had no host signal to pair with the wait. Such a
            // submission is not committed until the signal, as Metal gives up
            // on a GPU-side wait after a few seconds; see `crate::held`.
            Capability::TimelineWaitBeforeSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE, so there is no timeline to wait on",
            ),
        }
    }
}
