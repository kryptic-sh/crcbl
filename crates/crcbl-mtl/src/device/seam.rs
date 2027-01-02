//! The HAL's `Device` contract as Metal keeps it, each long body in the
//! module that owns it.

use std::sync::Arc;
use std::time::Duration;

use crcbl_hal::{
    AcquiredFrame,
    BackendKind,
    BindGroupDesc,
    BindGroupEntry,
    BindGroupHandle,
    BindGroupLayoutDesc,
    BindGroupLayoutHandle,
    BufferDesc,
    BufferHandle,
    Capability,
    CommandBufferHandle,
    CommandEncoder,
    CommandEncoderDesc,
    ComputePipelineDesc,
    ComputePipelineHandle,
    Device,
    DeviceCaps,
    DisplayTiming,
    GraphicsPipelineDesc,
    GraphicsPipelineHandle,
    HalError,
    ImageDesc,
    ImageHandle,
    ImageViewDesc,
    ImageViewHandle,
    PipelineLayoutDesc,
    PipelineLayoutHandle,
    PresentInfo,
    QuerySetDesc,
    QuerySetHandle,
    QueueHandle,
    QueueKind,
    ReadbackDesc,
    ReadbackHandle,
    ReadbackState,
    SamplerDesc,
    SamplerHandle,
    SemaphoreDesc,
    SemaphoreHandle,
    SemaphoreWait,
    ShaderModuleDesc,
    ShaderModuleHandle,
    SubmitInfo,
    Support,
    SurfaceError,
    SwapchainDesc,
    SwapchainHandle,
};

#[cfg(doc)]
use crcbl_hal::{
    Features,
    MemoryLocation,
    QueryKind,
    SemaphoreKind,
};
#[cfg(doc)]
use objc2_metal::MTLCommandBufferStatus;

use objc2::rc::autoreleasepool;

use crate::command::MetalCommandEncoder;
use crate::handle::queue_handle;

use super::MetalDevice;

/// The lifetime rule for the autorelease pools this crate opens: most calls
/// that send a Metal message run in an [`autoreleasepool`] opened and closed
/// inside that one call on the calling thread. The four create calls for shader
/// modules, graphics pipelines, mesh pipelines and compute pipelines are the
/// exception: they open no pool, because draining them made heavy
/// validation-on render tests about twice as slow. Validation-off timing shows
/// no slowdown (22.5 s against 22.0 s), so draining appears to drop
/// validation-layer state reused across devices. Any autoreleased temporaries
/// stay until the calling thread ends or an outer pool drains.
///
/// A pool is never stored in device state or returned to a caller: it would
/// outlive a call boundary, `MetalCommandEncoder` is `Send`, and a pool must
/// pop on the thread that pushed it. Several calls open one even on arms that
/// only record state: `bind_group` and `push_constants` in a render pass share
/// one wrapper with an encoder arm, and `bind_index_buffer`, `draw_indirect`,
/// `draw_indexed_indirect` and `draw_mesh_tasks_indirect` open a pool although
/// they only record state and have no encoder arm. Calls that only look up or
/// validate open none; dropping retained references opens none either, though
/// dropping the last reference runs Metal's own code, so none being seen to
/// autorelease from it is as far as that claim goes.
///
/// The other exception is `fault::sweep`'s `command_buffer.status()` getter,
/// which returns an enum: production callers (`submit` and `present`) sweep
/// inside their own pools, and only the test-only `Validated::report` calls it
/// outside one. All methods below that send a Metal message run their bodies in
/// an autorelease pool under this rule, except the four create calls named
/// above.
impl Device for MetalDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::Metal
    }

    fn caps(&self) -> DeviceCaps {
        self.inner.caps
    }

    fn preferred_geometry_path(&self) -> crcbl_hal::GeometryPath {
        match self.inner.caps.geometry_path() {
            // Count draws are supported, but emulated by a packing dispatch.
            // The per-bucket renderer already writes zero instances for empty
            // buckets, so ordinary indirect draws avoid that extra GPU work.
            crcbl_hal::GeometryPath::IndirectCount => crcbl_hal::GeometryPath::IndirectPerBatch,
            // The mesh tail is reported and provable, but measured no faster
            // than per-batch at 720p and 1080p, so the preference stays on the
            // cheaper tail. The capability is not withheld — a caller can still
            // select it exactly (the samples' `--force-geometry mesh-shader`),
            // and `docs/metal-geometry-preference.md` carries the paired
            // figures.
            crcbl_hal::GeometryPath::MeshShader => crcbl_hal::GeometryPath::IndirectPerBatch,
            path => path,
        }
    }

    fn supports(&self, capability: Capability) -> Support {
        self.supports_impl(capability)
    }

    /// The graphics queue, and only ever the graphics queue.
    ///
    /// Metal has one `MTLCommandQueue` type that accepts render, compute and
    /// blit work, and no queue families at all — so there is nothing an
    /// [`QueueKind::Compute`] or [`QueueKind::Transfer`] handle could name that
    /// the graphics one does not. `crcbl-mtl`'s adapter module reports neither
    /// [`Features::ASYNC_COMPUTE_QUEUE`] nor [`Features::TRANSFER_QUEUE`] for
    /// the same reason, and the seam's contract — "check the feature first, or
    /// just fall back to `Graphics`, which always exists" — is then answered
    /// consistently from both ends.
    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        match kind {
            QueueKind::Graphics => Some(queue_handle(self.inner.tag, kind)),
            QueueKind::Compute | QueueKind::Transfer => None,
        }
    }

    // --- resources ---

    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        autoreleasepool(|_| self.create_buffer_impl(desc))
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        self.destroy_buffer_impl(buffer)
    }

    /// Copies `data` into a host-visible buffer.
    ///
    /// # `DeviceLocal` is refused, never silently dropped
    ///
    /// A [`MemoryLocation::DeviceLocal`] buffer is `MTLStorageMode::Private`
    /// and has no `contents` pointer at all — Metal's only route into one is a
    /// blit from a staging buffer, which is
    /// [`CommandEncoder::copy_buffer_to_buffer`] and not this call. So this
    /// refuses with [`HalError::InvalidDescriptor`] naming the location, which
    /// is both what the seam documents ("`InvalidDescriptor` … if the buffer is
    /// not host-visible") and what `crcbl-vk` answers for the same call, so the
    /// two backends disagree about nothing.
    ///
    /// The alternative — accepting the call and writing nothing — is the shape
    /// this workspace treats as a defect: a caller would upload a mesh, draw
    /// it, and see an empty screen with no error anywhere.
    ///
    /// # No `didModifyRange:`
    ///
    /// That call exists for `MTLStorageMode::Managed` and, per Metal's own
    /// header, "is not valid to invoke … on buffers of other storage modes".
    /// Both host-visible locations here are `Shared` — see
    /// `conv::storage_mode` for that decision — where the write is coherent
    /// at the next command-buffer boundary with no call at all.
    fn write_buffer(&self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<(), HalError> {
        autoreleasepool(|_| self.write_buffer_impl(buffer, offset, data))
    }

    /// Records what a readback is waiting for. It does not wait.
    ///
    /// # The completion point, and why it is a command buffer
    ///
    /// The seam says a readback covers "everything submitted to this device
    /// before this call" unless [`ReadbackDesc::after`] names a timeline point.
    /// On Metal the first of those is **the last command buffer of the last
    /// submission**, retained here: a queue runs its command buffers in commit
    /// order, so that one reaching
    /// [`MTLCommandBufferStatus::Completed`] means every buffer committed
    /// before it has completed too.
    ///
    /// Nothing submitted yet is not an error — the set of work being waited for
    /// is empty, and an empty set is already finished — so the request is
    /// created ready. That is the same answer WebGPU's `mapAsync` gives for a
    /// buffer nothing has written.
    ///
    /// An explicit [`ReadbackDesc::after`] naming a value **nothing has
    /// signalled yet is perfectly legal here**, unlike the same value in a
    /// [`Device::submit`] wait. The difference is who is waiting: a submission's
    /// wait occupies the queue and so cannot be satisfied by anything the queue
    /// has not yet reached, while this one is a CPU-side poll that simply keeps
    /// answering [`ReadbackState::Pending`] until a later submission signals it.
    ///
    /// # Why a `Shared` buffer still needs the wait
    ///
    /// It is tempting to read a `HostReadback` buffer's `contents` immediately,
    /// since the pointer is valid the moment the buffer exists. Metal
    /// guarantees coherency for a `Shared` resource **at command buffer
    /// boundaries**, so a blit that has not completed has not necessarily
    /// landed. Reading early is how a screenshot comes back as the frame before
    /// it, intermittently, on one machine.
    fn request_readback(&self, desc: &ReadbackDesc<'_>) -> Result<ReadbackHandle, HalError> {
        self.request_readback_impl(desc)
    }

    /// Observes the completion point, and copies the bytes once it is reached.
    ///
    /// A poll, never a wait: the two branches are
    /// `MTLCommandBuffer::status` and `MTLSharedEvent::signaledValue`, both of
    /// which answer immediately. Neither `waitUntilCompleted` nor
    /// `waitUntilSignaledValue:timeoutMS:` appears here, which is the whole
    /// point of the shape [`crcbl_hal::readback`] argues for.
    fn poll_readback(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        autoreleasepool(|_| self.poll_readback_impl(readback, out))
    }

    fn destroy_readback(&self, readback: ReadbackHandle) {
        self.destroy_readback_impl(readback)
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        autoreleasepool(|_| self.create_image_impl(desc))
    }

    /// Destroys an image — unless the swapchain owns it.
    ///
    /// The seam says an [`AcquiredFrame`] image is the swapchain's and must not
    /// be destroyed, and this is what makes that a no-op rather than a ring with
    /// a hole in it. `destroy_*` has no way to report anything, which is why it
    /// logs.
    fn destroy_image(&self, image: ImageHandle) {
        self.destroy_image_impl(image)
    }

    /// Creates a view onto a subrange of an image.
    ///
    /// Metal's `newTextureViewWithPixelFormat:textureType:levels:slices:` takes
    /// absolute ranges, so the seam's
    /// [`ImageSubresourceRange::ALL`](crcbl_hal::ImageSubresourceRange::ALL)
    /// sentinel is resolved here against the texture's own level and slice
    /// counts, read back off the object rather than remembered.
    /// `ImageViewDesc::check` verifies `desc.format` against the image's format
    /// and the subresource range against the texture's level and slice counts
    /// (without clamping), so the resolved mip and layer ranges are in bounds;
    /// `view_type` is not checked against the image type or slice count
    /// (`docs/backlog/gpu-seam-coverage-gaps.md`). The texture's `textureType`
    /// is read the same way, because it is what decides whether the seam's `D2`
    /// view is a multisampled one — see `conv::view_texture_type`.
    ///
    /// A view that reinterprets nothing is the image's own texture rather than a
    /// second object; the block after the range checks argues why.
    fn create_image_view(&self, desc: &ImageViewDesc<'_>) -> Result<ImageViewHandle, HalError> {
        autoreleasepool(|_| self.create_image_view_impl(desc))
    }

    /// Destroys a view — unless the swapchain owns it. See
    /// [`destroy_image`](Self::destroy_image).
    fn destroy_image_view(&self, view: ImageViewHandle) {
        self.destroy_image_view_impl(view)
    }

    fn create_sampler(&self, desc: &SamplerDesc<'_>) -> Result<SamplerHandle, HalError> {
        autoreleasepool(|_| self.create_sampler_impl(desc))
    }

    fn destroy_sampler(&self, sampler: SamplerHandle) {
        self.destroy_sampler_impl(sampler)
    }

    // --- shaders and pipelines ---

    /// Compiles [`ShaderModuleDesc::msl`] through
    /// `MTLDevice::newLibraryWithSource:options:error:`; see
    /// `crcbl_mtl::pipeline`.
    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        // No pool, by the lifetime rule: the module's strings and data stay
        // until the thread ends or an outer pool drains.
        self.create_shader_module_impl(desc)
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        self.destroy_shader_module_impl(module);
    }

    /// Places a set's bindings in Metal's flat argument tables, and a
    /// `VARIABLE_COUNT` slot in an argument buffer of its own. See
    /// `crcbl_mtl::binding` for both models and the evidence behind them.
    fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        self.create_bind_group_layout_impl(desc)
    }

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        self.destroy_bind_group_layout_impl(layout);
    }

    fn create_bind_group(&self, desc: &BindGroupDesc<'_>) -> Result<BindGroupHandle, HalError> {
        autoreleasepool(|_| self.create_bind_group_impl(desc))
    }

    fn update_bind_group(
        &self,
        group: BindGroupHandle,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        autoreleasepool(|_| self.update_bind_group_impl(group, entries))
    }

    fn destroy_bind_group(&self, group: BindGroupHandle) {
        self.destroy_bind_group_impl(group);
    }

    /// Lays out every set in the argument tables. See `crcbl_mtl::pipeline`.
    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        self.create_pipeline_layout_impl(desc)
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        self.destroy_pipeline_layout_impl(layout);
    }

    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        // No pool, by the lifetime rule: its reflection stays until the thread
        // ends or an outer pool drains.
        self.create_graphics_pipeline_impl(desc)
    }

    /// Builds an `MTLMeshRenderPipelineDescriptor`; see `crcbl_mtl::pipeline`.
    ///
    /// Reporting and creation use the same hardware/OS check in
    /// `crcbl_mtl::quirk`: Metal3 plus macOS13. Creation retains the detailed
    /// refusal naming the missing device or OS requirement.
    fn create_mesh_pipeline(
        &self,
        desc: &crcbl_hal::MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        // No pool, by the lifetime rule: any autoreleased temporaries stay
        // until the thread ends or an outer pool drains.
        self.create_mesh_pipeline_impl(desc)
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        self.destroy_graphics_pipeline_impl(pipeline);
    }

    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        // No pool, by the lifetime rule: its reflection and string stay until
        // the thread ends or an outer pool drains.
        self.create_compute_pipeline_impl(desc)
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        self.destroy_compute_pipeline_impl(pipeline);
    }

    // --- queries ---

    /// Creates a counter-sampled query set on a device that has one, and
    /// refuses the occlusion kind.
    ///
    /// **Two Metal objects behind one seam handle**, which is what `crate::query`
    /// spends its module docs on. An occlusion pool is a plain `MTLBuffer` — the
    /// one a render pass names through
    /// `MTLRenderPassDescriptor::visibilityResultBuffer` — allocated here at
    /// that module's stride, with `HostReadback` making it CPU-readable, which is
    /// what [`Device::query_results`] reads it through. The other two are
    /// `MTLCounterSampleBuffer`s; this type's `new_counter_sample_buffer` builds
    /// them and carries the descriptor.
    ///
    /// # What each kind can and cannot then do
    ///
    /// **Occlusion: refused, and not by Metal.**
    /// [`crcbl_hal::CommandEncoder`] has no begin/end query verb, so
    /// `setVisibilityResultMode:offset:` has no seam call to be reached from and
    /// no work a caller records could ever count into the buffer.
    /// [`QueryKind::check_supported`](crcbl_hal::QueryKind::check_supported)
    /// therefore refuses the kind here and on every other backend — see
    /// [`crcbl_hal::NO_OCCLUSION_QUERY_VERB`]. The visibility arm is left
    /// standing: `new_visibility_buffer` builds the pool that verb would count
    /// into, and this is where it would be reached from.
    ///
    /// **Timestamp: the pool exists and a pass writes it.**
    /// [`PassTimestampWrites`](crcbl_hal::PassTimestampWrites) on a render or
    /// compute pass descriptor becomes an entry in Metal's own
    /// `sampleBufferAttachments`, which is the one placement Metal offers and
    /// exactly the one the seam asks for — `crcbl_mtl::command` carries that, and
    /// `crate::adapter`'s `TIMESTAMP_SAMPLING_POINT` is the device question it
    /// rests on.
    ///
    /// **Pipeline statistics: the pool exists and nothing can write it.** The
    /// seam's [`PassStatisticsWrites`](crcbl_hal::PassStatisticsWrites) is
    /// refused by `crcbl_mtl::command` with `crcbl_hal::NO_PIPELINE_STATISTICS`,
    /// so nothing a caller records samples `MTLCommonCounterSetStatistic`. What
    /// this kind can do is be created, resolved into a buffer and destroyed;
    /// [`Device::supports`] claims that and no more, and
    /// [`Device::query_results`] refuses it on the width — see `device.rs`'s
    /// `STATISTICS_ARE_WIDER_THAN_A_U64`.
    ///
    /// # Where the counter path has run
    ///
    /// On hardware it has run: timestamp queries at render and compute
    /// boundaries and GPU-side resolves, gated submissions, and fresh and
    /// reused sets; `docs/metal-local-baseline.md` records the evidence.
    /// Pipeline statistics is still `Unrun`: the Mac this backend's CI runs on
    /// advertises `counterSets=0` and `AtStageBoundary=false`, so
    /// `crate::adapter` reports neither feature there and every call takes the
    /// refusal instead. Of the two counter-sampled query kinds,
    /// `crcbl_hal::DIVERGENCES` has no timestamp row and keeps the
    /// pipeline-statistics row; timestamp queries are gated per device rather
    /// than a backend divergence.
    ///
    /// # Errors
    ///
    /// [`HalError::Unsupported`] for [`QueryKind::Occlusion`] and for a
    /// counter-sampled kind this device does not report the feature for,
    /// [`HalError::InvalidDescriptor`] for a set of no queries, and
    /// [`HalError::OutOfDeviceMemory`] if the allocation fails.
    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        autoreleasepool(|_| self.create_query_set_impl(desc))
    }

    /// Releases the set's Metal object, whichever of the two it is.
    ///
    /// No deletion queue, for the reason `device.rs`'s docs give for every
    /// other `destroy_*`: an `MTLCommandBuffer` retains the resources its
    /// encoders name, so releasing the last reference to a buffer a submitted
    /// [`reset_query_set`](crcbl_hal::CommandEncoder::reset_query_set) is still
    /// filling frees it after that command buffer completes rather than during.
    /// The same holds of an `MTLCounterSampleBuffer` a pass descriptor named:
    /// `MTLRenderPassDescriptor` retains the sample buffer its attachment
    /// carries, and the command buffer retains the descriptor's contents.
    fn destroy_query_set(&self, set: QuerySetHandle) {
        self.destroy_query_set_impl(set)
    }

    /// Reads a set's results, which is a different call for each of the two
    /// objects behind one.
    ///
    /// An occlusion pool is read with a memcpy: the seam's "directly, without a
    /// resolve-to-buffer round trip" is free there because the pool *is* the
    /// destination, it is `Shared` storage with a `contents` pointer, and there
    /// is nothing to resolve. A counter sample buffer is read with
    /// `resolveCounterRange:`, which is Metal's own device-side call for exactly
    /// this and needs no encoder either. `crcbl-dx12` resolves its query heap
    /// into a readback buffer at the end of each command list and maps that
    /// buffer here, without submitting a command list inside this call.
    ///
    /// The wait is [`Device::query_results`]'s: this backend waits for the last
    /// command buffer that named the set, not the whole submission, and reports
    /// a failed naming command buffer as [`HalError::DeviceLost`]. Timestamped
    /// passes and counter resolves name a counter set, and visibility resets
    /// and resolves name the visibility buffer. The blocking `waitUntilCompleted`
    /// runs without the device lock and the handle is resolved again afterwards
    /// because the set may have been destroyed meanwhile; the status and error
    /// reads happen under it.
    ///
    /// # A timestamp comes back in nanoseconds, and Metal states no period
    ///
    /// The seam reports nanoseconds and leaves each backend to convert from what
    /// its API counts in. Vulkan and D3D12 each state a fixed rate; Metal states
    /// none at all, because `sampleTimestamps:gpuTimestamp:` correlates the two
    /// clocks at the moment of asking. So the conversion is two correlations —
    /// one taken when this device opened, one taken here — and
    /// `crate::query`'s `timestamp_nanos` is the arithmetic, which is the one
    /// part of this path a machine without Metal can check.
    ///
    /// A sample nothing wrote resolves to `MTLCounterErrorValue`, and a device
    /// whose GPU clock does not move has no rate at all; both read back as `0`,
    /// which is the seam's degrading rule rather than an error.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`] for a set this
    /// device did not create, [`HalError::InvalidDescriptor`] for a range that
    /// exceeds the set, [`HalError::Unsupported`] for a
    /// [`QueryKind::PipelineStatistics`] set — see `device.rs`'s
    /// `STATISTICS_ARE_WIDER_THAN_A_U64`, which is the wall `crcbl-dx12` meets
    /// from the same side — and [`HalError::DeviceLost`] if the command buffer
    /// naming the set failed.
    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        autoreleasepool(|_| self.query_results_impl(set, first_query, out))
    }

    // --- synchronisation ---

    /// Creates a semaphore: `MTLSharedEvent` for a timeline, `MTLEvent` for a
    /// binary one.
    ///
    /// # Timeline
    ///
    /// `MTLSharedEvent` is a one-for-one fit: a monotonic `u64` that the GPU
    /// signals through `encodeSignalEvent:value:`, that the GPU waits on
    /// through `encodeWaitForEvent:value:`, and that the CPU can both read
    /// (`signaledValue`) and block on (`waitUntilSignaledValue:timeoutMS:`).
    /// The seam's [`SemaphoreKind::Timeline::initial_value`] becomes a CPU-side
    /// `setSignaledValue:` before the object is ever handed out.
    ///
    /// # Binary, and the one rule it comes with
    ///
    /// Metal has no one-shot GPU-only signal, so a binary semaphore is a plain
    /// `MTLEvent` — device-private, and deliberately *not* a shared one, because
    /// a binary semaphore has no CPU-visible value and lending it one would
    /// invite exactly the reads [`Device::semaphore_value`] refuses. The value
    /// is kept in this crate's own `SemaphoreEntry`: a submission that signals it
    /// encodes the next integer, and a submission that waits on it waits for
    /// the one most recently encoded. **So a binary semaphore must be signalled
    /// by an earlier submission than the one that waits on it**, which is how
    /// the seam says they are used ("the swapchain owns them").
    ///
    /// That rule was left open against WSI acquire, where in Vulkan the
    /// *presentation engine* signals and no submission does. **The swapchain
    /// closed it by not needing it:** `nextDrawable` blocks the CPU and hands
    /// back a ready texture, so `crcbl_mtl::swapchain` creates no semaphore at
    /// all and hands back `None` for both of [`AcquiredFrame`]'s — the
    /// implicit-acquire shape the seam documents for `crcbl-webgpu`. Nothing
    /// here signals a binary semaphore from outside a submission, so the rule
    /// stands unweakened.
    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        autoreleasepool(|_| self.create_semaphore_impl(desc))
    }

    fn destroy_semaphore(&self, semaphore: SemaphoreHandle) {
        self.destroy_semaphore_impl(semaphore)
    }

    /// The value the timeline has reached: see `SemaphoreEntry::reached`
    /// for why that can trail `signaledValue`.
    fn semaphore_value(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        autoreleasepool(|_| self.semaphore_value_impl(semaphore))
    }

    /// Advances a timeline from the host with `MTLSharedEvent`'s
    /// `setSignaledValue:`.
    ///
    /// This is what makes a submit-time wait on a value nothing has encoded
    /// satisfiable on a one-queue backend
    /// ([`Capability::TimelineWaitBeforeSignal`]): the value arrives from
    /// outside the queue, so the queue does not have to reach a later
    /// submission to produce it. [`Device::submit`] holds such a submission,
    /// and this call commits it once all of its waits are met.
    ///
    /// # The floor is what has been *encoded*, not what has been signalled
    ///
    /// `setSignaledValue:` is a plain assignment: Metal will set the event
    /// backwards without a diagnostic, and every waiter past the higher value
    /// then stops waking on a queue that is otherwise healthy. So the seam's
    /// forwards-only rule is checked here, against the same `encoded` floor
    /// [`Device::submit`] uses — a signal sitting in a committed command buffer
    /// has not fired yet, and comparing against `signaledValue` would let the
    /// host take a number that submission is already going to use.
    ///
    /// A value at or below the floor is taken too when it lies above
    /// `signaledValue` and below the lowest pending signal, while held work
    /// keeps that signal from firing. A submission that waits for 1 and signals
    /// 2 on one timeline is opened that way. The floor stays where it was.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`];
    /// [`HalError::Unsupported`] for a binary semaphore, which is a plain
    /// `MTLEvent` with no host-visible value; and
    /// [`HalError::InvalidDescriptor`] for a value that neither exceeds the
    /// floor nor lies below such a held signal.
    fn signal_semaphore(&self, semaphore: SemaphoreHandle, value: u64) -> Result<(), HalError> {
        autoreleasepool(|_| self.signal_semaphore_impl(semaphore, value))
    }

    /// Blocks until every wait is satisfied, or until the timeout runs out.
    ///
    /// Metal offers one wait per event (`waitUntilSignaledValue:timeoutMS:`)
    /// rather than Vulkan's wait-on-many, so several waits are performed in
    /// sequence against a shared deadline — which is the same answer either way,
    /// because the seam's contract is that *all* of them must be reached. The
    /// deadline rather than a per-wait timeout is what stops N waits taking N
    /// times as long to time out.
    ///
    /// Metal counts in **milliseconds** and the seam counts in nanoseconds, so
    /// the remaining budget is rounded *up*: rounding down would turn a
    /// sub-millisecond timeout into a busy poll that never waits at all.
    fn wait_semaphores(&self, waits: &[SemaphoreWait], timeout_ns: u64) -> Result<bool, HalError> {
        autoreleasepool(|_| self.wait_semaphores_impl(waits, timeout_ns))
    }

    /// Blocks until the device has finished everything submitted so far.
    ///
    /// Metal has no `vkDeviceWaitIdle`. What it has is ordering: an
    /// `MTLCommandQueue` runs its command buffers in commit order, so an empty
    /// command buffer committed now completes only after everything committed
    /// before it, and waiting on that one waits for all of them. That is the
    /// standard Metal idiom for a device idle and it is what this does.
    ///
    /// A held submission (see [`Device::submit`]) is ahead of that empty
    /// buffer in the queue, so this waits for it too: until another thread
    /// signals its semaphore, and for ever if none does.
    fn wait_idle(&self) -> Result<(), HalError> {
        autoreleasepool(|_| self.wait_idle_impl())
    }

    // --- commands ---

    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        autoreleasepool(|_| Box::new(MetalCommandEncoder::new(Arc::clone(&self.inner), desc)))
    }

    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        self.destroy_command_buffer_impl(buffer)
    }

    /// Commits command buffers to the queue, with the waits before and the
    /// signals after.
    ///
    /// # Metal has no `vkQueueSubmit`, so this is three things at once
    ///
    /// An `MTLCommandBuffer` is created already recording and `commit` *is* the
    /// submission, so there is no submit-info structure to fill and nowhere to
    /// hang a wait or a signal except on a command buffer. The three parts of
    /// [`SubmitInfo`] therefore land in three different places:
    ///
    /// * **Signals go on the last command buffer**, through
    ///   `encodeSignalEvent:value:`. That call is legal only when no encoder is
    ///   open on the buffer, which is exactly the state
    ///   [`CommandEncoder::finish`] leaves it in, and it fires when the GPU has
    ///   finished everything encoded before it — which is the seam's "signalled
    ///   on completion".
    /// * **Waits go on a command buffer of their own, committed first.**
    ///   `encodeWaitForEvent:value:` has to precede the work it gates, and the
    ///   work's command buffer already has its encoders recorded, so there is no
    ///   way to insert one at the front. A leading empty buffer holding only the
    ///   waits does the job because a queue schedules its command buffers in
    ///   commit order — the same property `wait_idle` relies on.
    /// * **The command buffers themselves** are committed in order.
    ///
    /// # Wait-before-signal, and held submissions
    ///
    /// That same commit ordering is what makes a wait for a value **no earlier
    /// submission has encoded** unsatisfiable *from the queue*: the queue would
    /// have to reach a later submission to signal it, and it cannot while an
    /// earlier one is still waiting. Only [`Device::signal_semaphore`] can
    /// supply it, which is what [`Capability::TimelineWaitBeforeSignal`] claims
    /// on this backend.
    ///
    /// The GPU cannot be left to wait for that call: Metal kills a command
    /// buffer that has waited about 5 s on an event and runs the work behind
    /// it. So such a submission is **held**: its command buffers are
    /// `enqueue`d, which takes their place in the queue, and committed by the
    /// `signal_semaphore` that meets the last of its waits. Everything else the
    /// caller can observe at submit happens at submit.
    ///
    /// * Whatever is submitted or presented later runs behind it. A later
    ///   submission may wait on a value a held one signals.
    /// * A signal a later submission encodes never releases it, and neither does
    ///   its own. The host opens it with a value below that signal, while the
    ///   signal is above the value waited for. Where it is not (a wait for 1,
    ///   and the held or a later submission signals 1), no value the seam allows
    ///   opens it.
    /// * A value never signalled leaves the queue stopped there, as on Vulkan.
    ///   [`Device::wait_idle`] then blocks for ever, and so does a query read
    ///   of a set the held work names.
    /// * Destroying the semaphore while a submission waits on it leaves that
    ///   submission held, and logs an error.
    /// * Dropping the device abandons held work and everything after it,
    ///   without running any of it and without blocking.
    /// * The queue allows 64 unfinished command buffers, held and queued ones
    ///   included. Past that, whatever makes another blocks, so the thread
    ///   that is to signal must not record or submit that much first.
    ///
    /// # Timeline values may not go backwards
    ///
    /// `MTLSharedEvent` is monotonic and so is the seam
    /// ([`SemaphoreSignal::value`](crcbl_hal::SemaphoreSignal::value) "must
    /// exceed the semaphore's current value"). Signalling a value at or below
    /// one already encoded does not fail loudly on Metal: the event simply
    /// never reaches the value a later waiter is blocked on, and the process
    /// hangs. The check is against the highest value *encoded*, not the
    /// highest *signalled*, because a signal sitting in a committed buffer has
    /// not fired yet and comparing against `signaledValue` would let two
    /// in-flight submissions encode the same value.
    fn submit(&self, queue: QueueHandle, submit: &SubmitInfo<'_>) -> Result<(), HalError> {
        autoreleasepool(|_| self.submit_impl(queue, submit))
    }

    // --- presentation ---

    /// Configures a `CAMetalLayer`, or builds the offscreen ring. See
    /// `crcbl_mtl::swapchain`.
    fn create_swapchain(&self, desc: &SwapchainDesc<'_>) -> Result<SwapchainHandle, SurfaceError> {
        autoreleasepool(|_| self.create_swapchain_impl(desc))
    }

    fn reconfigure_swapchain(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        autoreleasepool(|_| self.reconfigure_swapchain_impl(swapchain, desc))
    }

    fn destroy_swapchain(&self, swapchain: SwapchainHandle) {
        self.destroy_swapchain_impl(swapchain);
    }

    /// `nextDrawable` on a layer, a ring step offscreen. See
    /// `crcbl_mtl::swapchain` for why neither returns a semaphore.
    fn acquire_next_frame(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        autoreleasepool(|_| self.acquire_next_frame_impl(swapchain))
    }

    fn present(&self, queue: QueueHandle, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        autoreleasepool(|_| self.present_impl(queue, present))
    }

    /// Blocks until `present_id`'s drawable has been shown, which on Metal
    /// means until the `addPresentedHandler:` block that present attached has
    /// run.
    ///
    /// Metal has neither a number for a present nor a handle to wait on, so the
    /// count is kept on this side of the seam and the caller's own id is what
    /// it is kept under; `crcbl_mtl::present` holds that ledger and
    /// `crcbl_mtl::swapchain` attaches the handler. The seam's immediate
    /// answers that do apply are an offscreen ring, which has no drawable, and
    /// an id this swapchain was never given — one whose present was refused, or
    /// one from before a reconfigure. The third, a device without
    /// [`Features::PRESENT_FEEDBACK`](crcbl_hal::Features::PRESENT_FEEDBACK),
    /// cannot arise here: every Metal device has the capability and
    /// `crcbl_mtl::adapter` reports it unconditionally.
    fn wait_until_presented(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        timeout: Duration,
    ) -> Result<(), SurfaceError> {
        self.wait_until_presented_impl(swapchain, present_id, timeout)
    }

    /// Always [`DisplayTiming::Unknown`]: this backend does not advertise
    /// [`Features::PRESENT_TIMING`](crcbl_hal::Features::PRESENT_TIMING).
    ///
    /// # What Metal and Core Animation offer, and why none of it is reachable
    ///
    /// `CAMetalLayer` has no refresh-cadence property at all. Its
    /// `maximumDrawableCount` is the size of the drawable ring — how many
    /// frames may be in flight — which is a swapchain image count and says
    /// nothing about the panel. What this backend *does* already have is
    /// `MTLDrawable`'s `addPresentedHandler:` and the `presentedTime` it
    /// carries, which is what [`Features::PRESENT_FEEDBACK`] is built on; two
    /// of those differenced give the interval between frames that were shown,
    /// which is a measurement of the loop rather than a statement about the
    /// display, and looks the same on a fixed panel and on a ProMotion one
    /// holding steady.
    ///
    /// The real answers are `CADisplayLink` — whose `targetTimestamp`,
    /// `duration` and `preferredFrameRateRange` between them do express the
    /// dynamics — and `NSScreen`'s `maximumFramesPerSecond` /
    /// `minimumRefreshInterval`. **Both are out of reach by this crate's own
    /// design, not by omission**: `lib.rs` docs state that no `NSView`,
    /// `NSWindow` or `NSScreen` is ever reached from anywhere here, and that
    /// restriction is what discharges the crate's thread-affinity argument.
    /// Answering this properly on Metal is therefore a shell-side change that
    /// hands the timing down, not a query to add in this file.
    ///
    /// The handle is resolved first regardless, per the seam's obligation 3.
    fn display_timing(&self, swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        self.display_timing_impl(swapchain)
    }
}
