//! What this backend does with each seam behaviour.

use crcbl_hal::{
    Capability,
    Features,
    Support,
};

use super::Dx12Device;

#[cfg(doc)]
use super::DeviceInner;

impl Dx12Device {
    /// What this backend does with each seam behaviour.
    ///
    /// **This is the backend mid-build, and the reasons say so.** D3D12 has
    /// every capability below; what is missing is this crate's expression of it,
    /// and each refusal names the slice that owes it. The buffer clear is not
    /// one of them: it lands as a copy out of [`DeviceInner::zero`], and the two
    /// *valued* fills this backend once declined left with the seam verb's
    /// `value`.
    ///
    /// The honest reading of this list is that `crcbl-dx12` is the furthest from
    /// parity of the five, and the point of writing it down is that the number
    /// is now visible instead of being spread across twenty-six refusal sites.
    ///
    /// Exhaustive with no wildcard arm, and `deny`-ed as such.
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
            // A CopyBufferRegion in a loop; see crate::command's clear_buffer
            // and DeviceInner::zero.
            Capability::BufferFillZero => Support::Yes,
            // Both sides are subresource-index locations, which is the copy
            // `crate::command::copies::plan_image_copy` builds — including the plane
            // slice a depth format's aspect names, since an image-to-image copy
            // needs no placed footprint at all.
            Capability::ImageToImageCopy => Support::Yes,
            // `crate::conv::copy_footprint_format` is the placed footprint's
            // fourth column and `crate::command::copies::plan_copy` lays the rows out
            // against the plane's own texel, so a depth plane copies both ways.
            // The capability asks whether the backend has an expression for the
            // copy at all; the one pair D3D12 withholds — `D24UnormS8Uint`'s
            // depth plane, which no fully typed single-plane DXGI format
            // describes — is refused by name at the call, which is what the
            // capability's own documentation says a `Yes` still does.
            Capability::DepthImageCopy => Support::Yes,
            // `crate::command`'s `end_render_pass` records the
            // `ResolveSubresource` a resolve view asks for, one call per array
            // layer, and `crate::resolve` refuses by name every pairing the seam
            // allows and D3D12 has no such call for — a format or extent
            // mismatch, a volume, a destination that is itself multisampled.
            // The capability asks whether the backend has an expression for the
            // resolve at all, which is what those refusals leave intact.
            Capability::MsaaResolveAttachment => Support::Yes,
            Capability::StencilReference => Support::Yes,
            Capability::DrawIndirectCount => gated(
                Features::DRAW_INDIRECT_COUNT,
                "this device reports no DRAW_INDIRECT_COUNT",
            ),
            // An `ID3D12CommandSignature` is built per stride, so a padded one
            // is described rather than assumed away.
            Capability::IndirectArgumentPaddedStride => Support::Yes,
            // `pipeline::mesh` packs the subobject stream and the encoder records
            // `DispatchMesh` and its indirect twin; `adapter::features_of`
            // reports both stages where the mesh tier and the shader model are
            // there.
            Capability::MeshShading => {
                gated(Features::MESH_SHADER, "this device reports no MESH_SHADER")
            }
            Capability::TaskShaderStage => {
                gated(Features::TASK_SHADER, "this device reports no TASK_SHADER")
            }
            Capability::UpdateBindGroup => Support::Yes,
            // `create_pipeline_layout` builds a
            // `D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS` parameter at the `b`
            // register the committed DXIL puts the block at, and
            // `CommandEncoder::push_constants` sets it through
            // `SetGraphicsRoot32BitConstants` or its compute twin. Root
            // constants are core D3D12, so the gate below never fires — it is
            // the flag's own arm, not a device question.
            Capability::PushConstants => gated(
                Features::PUSH_CONSTANTS,
                "this device reports no PUSH_CONSTANTS",
            ),
            Capability::BindlessDescriptorArray => gated(
                Features::DESCRIPTOR_INDEXING,
                "this device reports no DESCRIPTOR_INDEXING, so its resource binding tier is below \
                 3",
            ),
            Capability::StorageImageBinding => Support::Yes,
            Capability::PolygonModeLine => gated(
                Features::POLYGON_MODE_LINE,
                "this device reports no POLYGON_MODE_LINE",
            ),
            Capability::DepthClamp => {
                gated(Features::DEPTH_CLAMP, "this device reports no DEPTH_CLAMP")
            }
            Capability::SamplerAnisotropy => gated(
                Features::SAMPLER_ANISOTROPY,
                "this device reports no SAMPLER_ANISOTROPY",
            ),
            // `CreateQueryHeap` takes all three heap types on every D3D12
            // device, so `features_of` reports the three flags unconditionally
            // — but the answer is still read off this device's own caps, for the
            // reason the semaphore arms below give. `Device::create_query_set`
            // builds the heap and the readback buffer a result comes back
            // through, `RenderPassDesc::timestamp_writes` and
            // `CommandEncoder::resolve_query_set` record `EndQuery` and
            // `ResolveQueryData`, and
            // `Device::query_results` submits a resolve of its own and reads it.
            Capability::TimestampQuery => gated(
                Features::TIMESTAMP_QUERY,
                "this device reports no TIMESTAMP_QUERY",
            ),
            // **Not a device question, unlike the two query arms around it.**
            // `CreateQueryHeap` takes `D3D12_QUERY_HEAP_TYPE_OCCLUSION` on every
            // D3D12 device and `features_of` reports the flag unconditionally,
            // so a gate here would never fire; what is missing is a verb on
            // `crcbl_hal::CommandEncoder` that would put a `BeginQuery` and an
            // `EndQuery` around a draw, and no device supplies one.
            // `create_query_set` refuses the same set with the same sentence.
            Capability::OcclusionQuery => Support::No(crcbl_hal::NO_OCCLUSION_QUERY_VERB),
            Capability::PipelineStatisticsQuery => gated(
                Features::PIPELINE_STATISTICS_QUERY,
                "this device reports no PIPELINE_STATISTICS_QUERY",
            ),
            Capability::GpuClock => gated(
                Features::GPU_CLOCK,
                "this device was opened without GPU_CLOCK",
            ),
            // `CreateFence` is on every D3D12 device, so `features_of` reports
            // the flag unconditionally — but the answer is still the device's
            // rather than a constant, because a backend claiming a capability
            // its own caps deny is the lie this enum exists to catch.
            // `ID3D12Fence` carries all three: `GetCompletedValue` to read,
            // `SetEventOnCompletion` to wait, and a CPU-side `Signal` to
            // advance. One object, so one flag.
            Capability::TimelineSemaphore
            | Capability::CpuTimelineWait
            | Capability::CpuTimelineSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE",
            ),
            // D3D12 has one primitive, so a binary semaphore is the same
            // `ID3D12Fence` driven one integer at a time and it is handed out
            // whatever the flag says — which is what the seam requires, since a
            // device with no timeline must still have a binary one to give.
            Capability::BinarySemaphore => Support::Yes,
            // A real `ID3D12Fence` blocks until somebody signals it, and it has
            // a CPU-side `Signal` of its own, so `ID3D12CommandQueue::Wait` may
            // be issued for a value nothing has submitted yet — which is how
            // D3D12 expresses ordering in the first place.
            Capability::TimelineWaitBeforeSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE, so there is no timeline to wait on",
            ),
        }
    }
}
