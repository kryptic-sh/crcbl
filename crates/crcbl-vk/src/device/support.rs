//! What this backend does with each seam behaviour.

use crcbl_hal::{Capability, Features, Support};

use super::VkDevice;

impl VkDevice {
    /// What this backend does with each seam behaviour.
    ///
    /// **Vulkan is the reference implementation**, so almost every arm is
    /// [`Support::Yes`] and the rest are the device's own report rather than
    /// this backend's limits — `crcbl-vk` refuses a capability only where the
    /// adapter said the device has not got it, which is
    /// [`crcbl_hal::Features`] doing its job and not a divergence. That is why
    /// `crcbl_hal::DIVERGENCES` names Vulkan nowhere.
    ///
    /// Exhaustive with no wildcard arm, and `deny`-ed as such: a capability
    /// added to the enum must be answered here, and an arm that swept the rest
    /// under a `_` would put this backend back where the enum found it.
    #[deny(clippy::wildcard_enum_match_arm)]
    pub(super) fn supports_impl(&self, capability: Capability) -> Support {
        let has = self.inner.caps.features;
        let gated = |feature: Features, why: &'static str| -> Support {
            Support::granted(has, feature, why)
        };

        match capability {
            // `vkCmdFillBuffer` takes a `uint32_t` and writes it whole, which is
            // the seam's own wording and the reason the three fill capabilities
            // are separable at all: this is the backend that has all three.
            Capability::BufferFillZero => Support::Yes,
            Capability::ImageToImageCopy => Support::Yes,
            // `VkBufferImageCopy::imageSubresource` names the aspect, so a depth
            // plane is addressed by the same call and the same struct a colour
            // copy is — there is no second footprint to describe.
            Capability::DepthImageCopy => Support::Yes,
            // `VkRenderingAttachmentInfo` carries `resolveImageView` and
            // `resolveMode`, filled from `ColorAttachment::resolve`.
            Capability::MsaaResolveAttachment => Support::Yes,
            Capability::StencilReference => Support::Yes,
            Capability::DrawIndirectCount => gated(
                Features::DRAW_INDIRECT_COUNT,
                "this device reports no DRAW_INDIRECT_COUNT, so vkCmdDrawIndirectCount is not \
                 available on it",
            ),
            // `vkCmdDrawIndirect` takes `stride` and honours it.
            Capability::IndirectArgumentPaddedStride => Support::Yes,
            Capability::MeshShading => gated(
                Features::MESH_SHADER,
                "this device reports no MESH_SHADER, so VK_EXT_mesh_shader was not enabled on it",
            ),
            Capability::TaskShaderStage => gated(
                Features::TASK_SHADER,
                "this device reports no TASK_SHADER, so its mesh-shader extension has no task \
                 stage",
            ),
            // Refused per *layout*, on the UPDATE_AFTER_BIND flag the caller
            // built it with — writing a set a pending command buffer might
            // reference is otherwise undefined behaviour. The operation exists.
            // **Gated on descriptor indexing, because this backend's rewrite
            // needs the flag that rides with it.** `update_bind_group` refuses a
            // layout without `UPDATE_AFTER_BIND`, and the
            // `descriptor_binding_*_update_after_bind` bits this device is
            // opened with all come from `Features::DESCRIPTOR_INDEXING` — so
            // without it there is no layout this call will take. Answering `Yes`
            // unconditionally was true on every device CI opens and false on a
            // lesser one; `CRCBL_SEAM_WITHHOLD=all` is what found it.
            Capability::UpdateBindGroup => gated(
                Features::DESCRIPTOR_INDEXING,
                "this device reports no DESCRIPTOR_INDEXING, so no layout carries \
                 UPDATE_AFTER_BIND and update_bind_group has nothing it will take",
            ),
            Capability::PushConstants => gated(
                Features::PUSH_CONSTANTS,
                "this device reports no PUSH_CONSTANTS",
            ),
            Capability::BindlessDescriptorArray => gated(
                Features::DESCRIPTOR_INDEXING,
                "this device reports no DESCRIPTOR_INDEXING, so it has no runtime-sized descriptor \
                 array",
            ),
            Capability::StorageImageBinding => Support::Yes,
            Capability::PolygonModeLine => gated(
                Features::POLYGON_MODE_LINE,
                "this device reports no POLYGON_MODE_LINE, so `fillModeNonSolid` was not enabled \
                 on it",
            ),
            Capability::DepthClamp => gated(
                Features::DEPTH_CLAMP,
                "this device reports no DEPTH_CLAMP, so `depthClamp` was not enabled on it",
            ),
            Capability::SamplerAnisotropy => gated(
                Features::SAMPLER_ANISOTROPY,
                "this device reports no SAMPLER_ANISOTROPY, so `samplerAnisotropy` was not enabled \
                 on it",
            ),
            Capability::TimestampQuery => gated(
                Features::TIMESTAMP_QUERY,
                "this device reports no TIMESTAMP_QUERY",
            ),
            // **Not a device question, unlike the two query arms around it.**
            // Occlusion queries are core Vulkan and `crate::adapter` reports the
            // flag for every device this backend opens, so a gate here would
            // never fire and would be reporting the wrong thing if it did: what
            // is missing is a verb on `crcbl_hal::CommandEncoder`, and no
            // adapter supplies one. `create_query_set` refuses the same set with
            // the same sentence.
            Capability::OcclusionQuery => Support::No(crcbl_hal::NO_OCCLUSION_QUERY_VERB),
            Capability::PipelineStatisticsQuery => gated(
                Features::PIPELINE_STATISTICS_QUERY,
                "this device reports no PIPELINE_STATISTICS_QUERY",
            ),
            Capability::GpuClock => gated(
                Features::GPU_CLOCK,
                "this device reports no GPU_CLOCK: VK_KHR_calibrated_timestamps calibrating the \
                 device time domain",
            ),
            // `crcbl-vk` requires Vulkan 1.3, where `timelineSemaphore` is core,
            // so the flag is reported by every device this backend opens — but
            // the answer is still the device's rather than a constant, because a
            // backend claiming a capability its own caps deny is the exact lie
            // this enum exists to catch.
            // `vkSignalSemaphore` is part of the same Vulkan 1.2 promotion as
            // the counter read and the host wait, and `crcbl-vk` requires
            // `timelineSemaphore` at device creation — so the three arrive
            // together or the device is not opened.
            Capability::TimelineSemaphore
            | Capability::CpuTimelineWait
            | Capability::CpuTimelineSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE",
            ),
            Capability::BinarySemaphore => Support::Yes,
            // A real `VkSemaphore` blocks until somebody signals it, so a wait
            // may be recorded or submitted before the signal exists — but only
            // where there is a timeline to wait on at all, which is why this
            // rides the same gate the timeline rows do rather than answering
            // `Yes` unconditionally. Found by `CRCBL_SEAM_WITHHOLD=all`: on a
            // device opened without the feature this declared support and then
            // refused, because `create_semaphore` now honours the declaration.
            Capability::TimelineWaitBeforeSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE, so there is no timeline to wait on",
            ),
        }
    }
}
