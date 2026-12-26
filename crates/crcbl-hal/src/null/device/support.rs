//! What the null recorder answers for each seam capability.

use super::*;

impl NullDevice {
    /// What this recorder does with each seam behaviour.
    ///
    /// **"Supported" here means recorded faithfully, not executed.** This
    /// backend has no GPU, so a [`Support::Yes`] is the claim that the call is
    /// accepted with all of its arguments and appears in the stream a test reads
    /// back — which is exactly the property the graph's unit suite asserts
    /// against, and all a recorder can promise.
    ///
    /// The refusals are the ones this backend already has, and every one of them
    /// is a feature the preset did not grant: `NullInstance::portable` and
    /// `NullInstance::gpu_driven` differ, so this answer differs between two
    /// devices of the same backend, which is the shape a real backend's answer
    /// has too.
    ///
    /// Exhaustive with no wildcard arm, and `deny`-ed as such: a capability
    /// added to the enum has to be answered here as well as in the five GPU
    /// backends, because a recorder that silently accepted a command nothing
    /// implements would be the first place the rot could hide.
    #[deny(clippy::wildcard_enum_match_arm)]
    pub(super) fn supports_impl(&self, capability: Capability) -> Support {
        let has = self.caps.features;
        // One place the "the preset did not grant it" sentence is written, so
        // fourteen arms cannot word it fourteen ways.
        let gated = |feature: Features, why: &'static str| -> Support {
            Support::granted(has, feature, why)
        };

        match capability {
            // Recorded verbatim, arguments and all.
            Capability::BufferFillZero
            | Capability::ImageToImageCopy
            | Capability::DepthImageCopy
            | Capability::MsaaResolveAttachment
            | Capability::StencilReference
            | Capability::IndirectArgumentPaddedStride
            | Capability::BinarySemaphore
            | Capability::TimelineWaitBeforeSignal
            | Capability::StorageImageBinding => Support::Yes,
            // `update_bind_group` is refused per *layout*, on the UPDATE_AFTER_BIND
            // flag it was built with, so the backend has the operation.
            Capability::UpdateBindGroup => Support::Yes,
            Capability::DrawIndirectCount => gated(
                Features::DRAW_INDIRECT_COUNT,
                "this preset did not grant DRAW_INDIRECT_COUNT",
            ),
            Capability::MeshShading => gated(
                Features::MESH_SHADER,
                "this preset did not grant MESH_SHADER",
            ),
            Capability::TaskShaderStage => gated(
                Features::TASK_SHADER,
                "this preset did not grant TASK_SHADER",
            ),
            Capability::PushConstants => gated(
                Features::PUSH_CONSTANTS,
                "this preset did not grant PUSH_CONSTANTS",
            ),
            Capability::BindlessDescriptorArray => gated(
                Features::DESCRIPTOR_INDEXING,
                "this preset did not grant DESCRIPTOR_INDEXING",
            ),
            Capability::PolygonModeLine => gated(
                Features::POLYGON_MODE_LINE,
                "this preset did not grant POLYGON_MODE_LINE",
            ),
            Capability::DepthClamp => gated(
                Features::DEPTH_CLAMP,
                "this preset did not grant DEPTH_CLAMP",
            ),
            Capability::SamplerAnisotropy => gated(
                Features::SAMPLER_ANISOTROPY,
                "this preset did not grant SAMPLER_ANISOTROPY",
            ),
            Capability::TimestampQuery => gated(
                Features::TIMESTAMP_QUERY,
                "this preset did not grant TIMESTAMP_QUERY",
            ),
            // Not a preset question, unlike every gate around it: this
            // recorder refuses the kind whatever it was granted, because what
            // is missing is a verb on `CommandEncoder` rather than a feature on
            // a device. See `crate::NO_OCCLUSION_QUERY_VERB`, and
            // `create_query_set` in `queries`, which refuses the same set.
            Capability::OcclusionQuery => Support::No(crate::NO_OCCLUSION_QUERY_VERB),
            Capability::PipelineStatisticsQuery => gated(
                Features::PIPELINE_STATISTICS_QUERY,
                "this preset did not grant PIPELINE_STATISTICS_QUERY",
            ),
            // Whatever it was granted: this recorder executes nothing, so there
            // is no GPU clock to read, and the trait's refusal is its answer.
            Capability::GpuClock => Support::No(crate::NO_GPU_CLOCK),
            Capability::TimelineSemaphore
            | Capability::CpuTimelineWait
            | Capability::CpuTimelineSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this preset did not grant TIMELINE_SEMAPHORE",
            ),
        }
    }
}
