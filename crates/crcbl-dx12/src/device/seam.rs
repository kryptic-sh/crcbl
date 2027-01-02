//! The HAL's `Device` contract as D3D12 keeps it, each long body in the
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
    ShaderModuleDesc,
    ShaderModuleHandle,
    SubmitInfo,
    Support,
    SurfaceError,
    SwapchainDesc,
    SwapchainHandle,
};

use super::Dx12Device;
use crate::command::Dx12CommandEncoder;
use crate::handle;

#[cfg(doc)]
use super::{
    DeviceInner,
    QuerySetEntry,
    ReadbackWait,
    SemaphoreEntry,
};
#[cfg(doc)]
use crate::query::QueryLayout;
#[cfg(doc)]
use crate::{
    present,
    query,
    sync,
};
#[cfg(doc)]
use crcbl_hal::{
    Features,
    MemoryLocation,
    SemaphoreKind,
};
#[cfg(doc)]
use std::sync::Mutex;

impl Device for Dx12Device {
    fn backend(&self) -> BackendKind {
        BackendKind::Dx12
    }

    fn caps(&self) -> DeviceCaps {
        self.inner.caps
    }

    fn supports(&self, capability: Capability) -> Support {
        self.supports_impl(capability)
    }

    /// The graphics queue, and only ever the graphics queue.
    ///
    /// D3D12's command list types are exactly this enum's three variants —
    /// which is what [`QueueKind`] says is why it is not named `QueueFamily` —
    /// so [`QueueKind::Compute`] and [`QueueKind::Transfer`] are creatable and
    /// deliberately not created. The seam ties each to a feature
    /// ([`Features::ASYNC_COMPUTE_QUEUE`], [`Features::TRANSFER_QUEUE`]), this
    /// backend reports neither, and a queue handed out for a feature that is not
    /// reported is the flag-without-a-call mistake in reverse.
    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        match kind {
            QueueKind::Graphics => Some(handle::queue(self.inner.owner, kind)),
            QueueKind::Compute | QueueKind::Transfer => None,
        }
    }

    // --- resources ---

    /// Creates a buffer as a committed resource on the heap its memory location
    /// names.
    ///
    /// Committed rather than placed: a placed resource needs a suballocator over
    /// `ID3D12Heap`, which is what `gpu-allocator` is to `crcbl-vk`, and picking
    /// one is a decision with a lifetime and defragmentation story attached.
    /// **Committed is correct and slower**, which is the right direction for a
    /// backend with no frame loop of its own to be slow in.
    ///
    /// There is no [`BufferUsage::DEVICE_ADDRESS`](crcbl_hal::BufferUsage::DEVICE_ADDRESS)
    /// check, and that is not an omission: every D3D12 buffer answers
    /// `GetGPUVirtualAddress`, which is why `crcbl_dx12::adapter` reports
    /// [`Features::BUFFER_DEVICE_ADDRESS`] unconditionally. A check against a
    /// feature that is always present is a check that cannot fail.
    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        self.create_buffer_impl(desc)
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        self.destroy_buffer_impl(buffer);
    }

    /// Copies `data` into a host-visible buffer.
    ///
    /// # Anything but `HostUpload` is refused, never silently dropped
    ///
    /// A [`MemoryLocation::DeviceLocal`] buffer lives on the default heap, which
    /// `ID3D12Resource::Map` rejects — D3D12's only route into one is a copy
    /// from a buffer on the upload heap, and recording that copy is the command
    /// encoder's job. So this refuses with [`HalError::InvalidDescriptor`]
    /// naming the location, which is both what the seam documents ("
    /// `InvalidDescriptor` … if the buffer is not host-visible") and what
    /// `crcbl-vk` and `crcbl-mtl` answer for the same call, so the backends
    /// disagree about nothing.
    ///
    /// [`MemoryLocation::HostReadback`] is refused beside it, and that one is
    /// worth saying out loud because D3D12 *will* map it: a readback heap is
    /// cached, CPU-readable memory a copy fills, so it is mappable and still not
    /// an upload target. This backend gated on "is it mappable" until
    /// 2026-09-03, which let the same call succeed here and fail on the
    /// reference backend. A test that wants a sentinel in a readback buffer
    /// writes it through the mapping itself — see `device::tests::prime`.
    ///
    /// # The map ranges are not decoration
    ///
    /// `Map` is given an empty read range and `Unmap` the exact range written.
    /// Both matter on a discrete GPU: an empty read range tells the runtime the
    /// CPU will not read what is there, and a precise written range is what
    /// keeps a write-combined upload buffer from flushing bytes nobody touched.
    /// Passing `None` to either is the "assume everything" answer and is
    /// correct, slowly — which for a staging ring written every frame is the
    /// wrong default to start from.
    fn write_buffer(&self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<(), HalError> {
        self.write_buffer_impl(buffer, offset, data)
    }

    /// Records what a later [`Device::poll_readback`] has to wait for.
    ///
    /// Nothing happens on the GPU here and nothing blocks: the whole request is
    /// a completion point plus a range, which is what makes the seam's
    /// poll-shaped readback implementable in a browser and is why this backend
    /// is shaped the same way. See [`crcbl_hal::readback`].
    ///
    /// # `after` is a completion point, so it must be a timeline
    ///
    /// [`ReadbackDesc::after`] names a semaphore and a value, and the poll
    /// reads that counter instead of the device fence. A **binary** semaphore
    /// is refused rather than approximated: it has no CPU-visible value, so
    /// there is nothing for a poll to compare against and the readback would
    /// resolve against the wrong completion point — handing back whatever
    /// happened to be in the buffer. `crcbl-mtl` refuses the same case for the
    /// same reason.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`],
    /// [`HalError::InvalidDescriptor`] for a buffer that is not
    /// [`MemoryLocation::HostReadback`] or a range outside it, and
    /// [`HalError::Unsupported`] for an `after` naming a binary semaphore.
    fn request_readback(&self, desc: &ReadbackDesc<'_>) -> Result<ReadbackHandle, HalError> {
        self.request_readback_impl(desc)
    }

    /// A poll, never a wait.
    ///
    /// The fence is sampled and the answer is [`ReadbackState::Pending`] if it
    /// has not arrived — no event is armed and nothing blocks, because a caller
    /// polling once per frame must not lose the frame to a readback that is one
    /// submission late.
    ///
    /// Both completion points are read the same way — a counter sampled, never
    /// an event armed. [`ReadbackWait::Submission`] reads the device fence and
    /// [`ReadbackWait::Timeline`] reads the caller's semaphore; neither blocks.
    ///
    /// The buffer and the semaphore are re-resolved from the handles stored at
    /// request time rather than kept as pointers, so either one destroyed
    /// between the request and the poll fails lookup instead of being read
    /// through a reference the caller thought they had released.
    fn poll_readback(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        self.poll_readback_impl(readback, out)
    }

    /// Drops the tracking entry.
    ///
    /// There is no driver object: the mapping belongs to the buffer, which the
    /// caller still owns, and the completion point is a number.
    fn destroy_readback(&self, readback: ReadbackHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.readbacks, readback, self.inner.owner);
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        self.create_image_impl(desc)
    }

    fn destroy_image(&self, image: ImageHandle) {
        self.destroy_image_impl(image);
    }

    /// Creates the descriptors a view of `desc.image` needs.
    ///
    /// # The view format must equal the image's, and that is a real gap
    ///
    /// [`ImageViewDesc::format`](crcbl_hal::ImageViewDesc::format) is documented
    /// as free to differ from its image's "for sRGB reinterpretation", and
    /// `crcbl-mtl` honours that. **This backend refuses it**, because D3D12
    /// offers two ways to allow the cast and neither is free:
    ///
    /// * Create every colour image with a **typeless** format. That works
    ///   everywhere and gives up the driver's format-specific compression on
    ///   every render target in the engine, for a capability almost none of them
    ///   use.
    /// * Query `D3D12_FEATURE_DATA_D3D12_OPTIONS3::CastingFullyTypedFormatSupported`
    ///   and allow the cast where it is reported. That makes the seam's promise
    ///   hold on some machines and not others, which is the "correct on one
    ///   class of machine" failure `crcbl-mtl`'s storage-mode decision was
    ///   written to avoid.
    ///
    /// Refusing uniformly is the only one of the three that is honest on every
    /// machine, so that is what this does — with the reason in the error. The
    /// depth spelling is *not* a reinterpretation and is handled underneath: a
    /// sampled depth image is stored typeless and its shader view names the
    /// depth plane's format, both derived from the one seam format the caller
    /// passed.
    fn create_image_view(&self, desc: &ImageViewDesc<'_>) -> Result<ImageViewHandle, HalError> {
        self.create_image_view_impl(desc)
    }

    fn destroy_image_view(&self, view: ImageViewHandle) {
        self.destroy_image_view_impl(view);
    }

    fn create_sampler(&self, desc: &SamplerDesc<'_>) -> Result<SamplerHandle, HalError> {
        self.create_sampler_impl(desc)
    }

    fn destroy_sampler(&self, sampler: SamplerHandle) {
        self.destroy_sampler_impl(sampler);
    }

    // --- shaders and pipelines ---

    /// Validates the caller's DXIL containers and files them.
    ///
    /// See [`crate::pipeline`] for why nothing is compiled, why the containers
    /// are parsed here rather than left to the driver, and why a module holds
    /// **one container per entry point**.
    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        self.create_shader_module_impl(desc)
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.shader_modules, module, self.inner.owner);
    }

    /// Plans the descriptor ranges a set becomes. See [`crate::binding`].
    ///
    /// `plan_layout` runs `BindGroupLayoutDesc::check_entries` — the seam's own
    /// rules, mesh-stage visibility among them — before adding what only D3D12
    /// refuses.
    fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        self.create_bind_group_layout_impl(desc)
    }

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.bind_group_layouts, layout, self.inner.owner);
    }

    /// Takes a block in the shader-visible heaps and writes the descriptors.
    ///
    /// The entries are applied through the same path
    /// [`update_bind_group`](Self::update_bind_group) uses, so a group created
    /// with entries and one created empty and then updated are the same object.
    fn create_bind_group(&self, desc: &BindGroupDesc<'_>) -> Result<BindGroupHandle, HalError> {
        self.create_bind_group_impl(desc)
    }

    /// Rewrites some of a group's descriptors.
    ///
    /// The references the group holds **grow** rather than being replaced: a
    /// descriptor this call overwrote may still be recorded into a command
    /// buffer that has not been submitted, so releasing the resource behind it
    /// now would be the use-after-free the retire queue exists to prevent. The
    /// group's own destruction is what drops them.
    fn update_bind_group(
        &self,
        group: BindGroupHandle,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        self.update_bind_group_impl(group, entries)
    }

    fn destroy_bind_group(&self, group: BindGroupHandle) {
        self.destroy_bind_group_impl(group);
    }

    /// Builds a root signature from the sets. See [`crate::pipeline`].
    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        self.create_pipeline_layout_impl(desc)
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.pipeline_layouts, layout, self.inner.owner);
    }

    /// Builds a `D3D12_GRAPHICS_PIPELINE_STATE_DESC` and the object from it.
    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_graphics_pipeline_impl(desc)
    }

    /// Builds a `D3D12_PIPELINE_STATE_STREAM_DESC` and the object from it.
    ///
    /// The same lookups [`create_graphics_pipeline`](Self::create_graphics_pipeline)
    /// makes, with the vertex module replaced by a mesh module and an optional
    /// amplification one, and `ID3D12Device2::CreatePipelineState` in place of
    /// `CreateGraphicsPipelineState` — see [`crate::pipeline`]'s `mesh` for why
    /// there is no other call, and [`crate::stream`] for the packing.
    ///
    /// A device not granted
    /// [`Features::MESH_SHADER`](crcbl_hal::Features::MESH_SHADER) is refused
    /// the pipeline with [`HalError::Unsupported`], as is a task stage without
    /// `TASK_SHADER`. Its bind group layouts naming
    /// [`ShaderStages::MESH`](crcbl_hal::ShaderStages::MESH) or `TASK` are
    /// refused too, by
    /// [`ShaderStages::check_supported`](crcbl_hal::ShaderStages::check_supported).
    /// A set declared `ShaderStages::ALL` reaches both stages either way,
    /// through `D3D12_SHADER_VISIBILITY_ALL`.
    fn create_mesh_pipeline(
        &self,
        desc: &crcbl_hal::MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_mesh_pipeline_impl(desc)
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.graphics_pipelines, pipeline, self.inner.owner);
    }

    /// Builds a `D3D12_COMPUTE_PIPELINE_STATE_DESC` and the object from it.
    ///
    /// The workgroup size is checked twice and each check catches something the
    /// other cannot: [`ComputePipelineDesc::check_workgroup_size`] against this
    /// device's limits, which is the half every backend performs, and
    /// `crate::pipeline`'s against the `[numthreads(…)]` the container declares,
    /// which is the half only a backend that can see the artifact's own number
    /// can.
    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        self.create_compute_pipeline_impl(desc)
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        let mut state = self.state();
        handle::take_owned(&mut state.compute_pipelines, pipeline, self.inner.owner);
    }

    // --- queries ---

    /// Creates a query heap, and the readback buffer a result comes back
    /// through.
    ///
    /// The buffer is the part no other backend needs; [`QuerySetEntry`] says
    /// why. Both objects are created here so that a failure leaves neither
    /// behind — a heap filed in the pool with no destination would be a set
    /// [`Device::query_results`] could never answer for.
    ///
    /// # Errors
    ///
    /// [`HalError::Unsupported`] for an occlusion set, or for a kind the device
    /// was not granted; [`HalError::InvalidDescriptor`] for a count of zero; or
    /// [`HalError::Backend`] / [`HalError::OutOfDeviceMemory`] from
    /// `CreateQueryHeap` or the resolve buffer's creation.
    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        self.create_query_set_impl(desc)
    }

    /// Releases the heap and its resolve buffer.
    ///
    /// **The heap is parked and the buffer is not**, which is the difference
    /// between the two objects rather than an inconsistency. The heap can be
    /// named by a command list a caller recorded and has not submitted yet, so
    /// it goes on [`crate::retire`]'s queue at the last value handed out, for
    /// the reason [`Device::destroy_command_buffer`] parks. The buffer is named
    /// only by the resolves the encoder appends to a list that wrote the set's
    /// queries, and that encoder takes its own reference to it, which the
    /// submission parks like any other resource's — so dropping this reference
    /// here is what every other `destroy_buffer` does, and it can never free a
    /// resource a running list resolves into.
    fn destroy_query_set(&self, set: QuerySetHandle) {
        self.destroy_query_set_impl(set);
    }

    /// Reads a query set back from the readback buffer the set's own
    /// submissions resolved into.
    ///
    /// # This is the one seam call D3D12 has no shape for
    ///
    /// The seam reads results "directly, without a resolve-to-buffer round
    /// trip", which is `vkGetQueryPoolResults` and Metal's
    /// `resolveCounterRange:`: device calls, no encoder, no queue.
    /// **`ID3D12QueryHeap` has no such call at all** — it cannot be mapped and
    /// has no `GetData`, and `ResolveQueryData` is a command list method. So the
    /// round trip is not avoidable here; it is moved into the lists that wrote
    /// the queries, each of which ends by resolving them into the set's buffer
    /// (see `crate::command::WrittenQueries`), and this call waits for the
    /// set's [`last_submission`](QuerySetEntry::last_submission) and maps.
    ///
    /// # It waits for the set, not for the queue
    ///
    /// This used to record a resolve of its own, submit it and wait for it —
    /// and on the one in-order queue that wait covered **everything submitted
    /// before the read**, so `PassTimers` reading a ring slot whose frame
    /// retired frames ago still drained the frame just submitted, on every
    /// read. Now a set whose submission has retired reads without waiting at
    /// all, which is the case the seam's portable rule — read a set whose
    /// frame is known to have retired — is written for, and a set still in
    /// flight waits for its own submission and nothing queued after it, as on
    /// `crcbl-vk`.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`],
    /// [`HalError::InvalidDescriptor`] if the range exceeds the set, and
    /// [`HalError::Unsupported`] for a
    /// [`crcbl_hal::QueryKind::PipelineStatistics`] set — see below.
    ///
    /// # A statistics set is refused rather than half-read
    ///
    /// `out` is one `u64` per query and D3D12 resolves a whole
    /// `D3D12_QUERY_DATA_PIPELINE_STATISTICS` per statistics query, so there is no
    /// `out.len()` that both names a legal query range and matches what the
    /// resolve wrote. Returning the first counter would be answering a different
    /// question in the shape of this one, so this refuses and says so.
    /// `crcbl-vk` refuses the same way. The kind's own read is
    /// [`Device::pipeline_statistics`].
    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        self.query_results_impl(set, first_query, out)
    }

    /// `ID3D12CommandQueue::GetClockCalibration`'s GPU half, in nanoseconds
    /// through the queue's own frequency, as
    /// [`query_results`](Device::query_results) converts a timestamp: the same
    /// queue's clock, so the two compare.
    fn gpu_clock(&self) -> Result<u64, HalError> {
        self.gpu_clock_impl()
    }

    /// Reads statistics queries back from the set's readback buffer, as
    /// [`query_results`](Device::query_results) reads timestamps, and decodes
    /// each through [`query::decode_statistics`].
    ///
    /// A set on a device that counts the mesh stages resolves
    /// `D3D12_QUERY_DATA_PIPELINE_STATISTICS1` and reports task and mesh counts;
    /// one on any other device resolves the plain structure and reports them as
    /// `None`. See [`QueryLayout`].
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`], and
    /// [`HalError::InvalidDescriptor`] for a set of another kind or a range past
    /// its end.
    fn pipeline_statistics(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [crcbl_hal::PipelineStatistics],
    ) -> Result<(), HalError> {
        self.pipeline_statistics_impl(set, first_query, out)
    }

    // --- synchronisation ---

    /// Creates a semaphore, which is an `ID3D12Fence` for either kind.
    ///
    /// # One primitive, two seam kinds
    ///
    /// D3D12 has no binary semaphore: `ID3D12Fence` is a monotonic `u64`
    /// counter and that is the whole of its synchronisation vocabulary. So a
    /// [`SemaphoreKind::Binary`] is the same object driven one integer at a
    /// time, with the value kept in [`SemaphoreEntry::submitted`] — a signal
    /// takes the next one and a wait takes the one most recently handed out,
    /// which is the seam's "`value` is ignored for a binary semaphore" made
    /// concrete. `crcbl-mtl` reached the same arrangement from the opposite
    /// side, where the two kinds *are* two Metal types.
    ///
    /// **So a binary semaphore must be signalled by an earlier submission than
    /// the one that waits on it**, which is how the seam says they are used —
    /// the swapchain owns them, and `crcbl_dx12::swapchain` creates none: DXGI's
    /// flip model hands back a back-buffer index synchronously, so acquire and
    /// present are the implicit shape [`AcquiredFrame`] documents and neither
    /// half needs one.
    ///
    /// `initial_value` is `CreateFence`'s own first argument, so a timeline
    /// starts where the caller asked rather than at zero and then being nudged.
    ///
    /// # Errors
    ///
    /// [`HalError::Backend`] if `CreateFence` fails.
    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        self.create_semaphore_impl(desc)
    }

    /// Releases a semaphore, once the queue has passed the operations naming it.
    ///
    /// The fence goes on the retire queue rather than being dropped here, for
    /// the reason [`Device::destroy_command_buffer`] gives: the seam's rule that
    /// a caller waits first is a rule above the seam, and the cost of it being
    /// broken is the driver reading a released fence out of a queued `Wait` or
    /// `Signal`. Parking costs one queue entry.
    ///
    /// The value it is parked at is the last the device fence has handed out,
    /// and that is sufficient rather than approximate: every submission issues
    /// its semaphore operations *before* the device fence's own `Signal` on the
    /// same queue, so a device fence that has reached that value has already
    /// executed every semaphore operation submitted before this call.
    fn destroy_semaphore(&self, semaphore: SemaphoreHandle) {
        self.destroy_semaphore_impl(semaphore);
    }

    /// What the GPU has reached on a timeline.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`];
    /// [`HalError::Unsupported`] for a binary semaphore, whose counter is this
    /// crate's private bookkeeping rather than a value the seam defines; and
    /// [`HalError::DeviceLost`] for a reading past every value signalled, which
    /// is what a removed device's fence gives.
    fn semaphore_value(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        self.semaphore_value_impl(semaphore)
    }

    /// Advances a timeline from the host with `ID3D12Fence::Signal`.
    ///
    /// The CPU-side twin of the queue's `Signal`, and it goes through the same
    /// [`sync::signal_value`] rule against the same floor: the highest value
    /// *submitted*, not the highest reached. Comparing against
    /// `GetCompletedValue` instead would let the host take a number a queued
    /// `Signal` is already going to use, and the fence would then go backwards
    /// when the queue got to it — silently, which is what [`crate::sync`] exists
    /// for.
    ///
    /// The floor is moved only after `Signal` returns, for the reason the
    /// submission path gives: a failed signal that had already claimed the value
    /// would block the number a retry would use.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`];
    /// [`HalError::Unsupported`] for a binary semaphore, whose counter is this
    /// crate's private bookkeeping rather than a value the seam defines;
    /// [`HalError::InvalidDescriptor`] for a value that does not exceed the
    /// floor; and [`HalError::DeviceLost`] if `Signal` fails.
    fn signal_semaphore(&self, semaphore: SemaphoreHandle, value: u64) -> Result<(), HalError> {
        self.signal_semaphore_impl(semaphore, value)
    }

    /// Blocks until every wait is satisfied, or until the timeout runs out.
    ///
    /// # A timeout is `Ok(false)`, and that is what the event buys
    ///
    /// [`DeviceInner::wait_for`] passes `Duration::MAX` because a device idle
    /// has nothing to time out against, and treats a timeout as a lost device.
    /// Here the seam's contract is explicit that a timeout is "a normal outcome
    /// for a frame-pacing poll, not an error", so the same wait is given the
    /// caller's budget and `WAIT_TIMEOUT` becomes `Ok(false)`. Returning an
    /// error there would make a caller's pacing poll indistinguishable from a
    /// lost device.
    ///
    /// `ID3D12Fence` offers one wait per fence, so several waits are performed
    /// in sequence against a **shared deadline** — the same answer either way,
    /// because the seam's contract is that *all* of them must be reached, and
    /// the shared deadline is what stops N waits taking N times as long to time
    /// out. `crcbl-mtl` does exactly this for exactly this reason.
    ///
    /// The event is created and closed per wait, which is the arrangement
    /// `wgpu-hal`'s `dx12` backend uses for its own timed fence wait: the
    /// registration a timed-out wait leaves on the fence names a handle this
    /// call has closed, and `SetEvent` on a closed handle is the runtime's
    /// problem to shrug at rather than a wait that silently did not wait. A
    /// shared, longer-lived event would be worse in both directions — an
    /// auto-reset event lets one concurrent waiter consume another's signal,
    /// and a Win32 `HANDLE` is neither `Send` nor `Sync`.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`],
    /// [`HalError::Unsupported`] for a binary semaphore — which D3D12 can only
    /// wait on from a queue — and [`HalError::DeviceLost`] if the wait could not
    /// be armed, returned with the fence short of its value, or was satisfied
    /// by a device whose fence reads past every value signalled.
    fn wait_semaphores(
        &self,
        waits: &[crcbl_hal::SemaphoreWait],
        timeout_ns: u64,
    ) -> Result<bool, HalError> {
        self.wait_semaphores_impl(waits, timeout_ns)
    }

    /// Blocks until the device has finished everything submitted so far.
    ///
    /// D3D12 has no `vkDeviceWaitIdle`. What it has is the fence idiom, and this
    /// is it: signal the queue's fence with a value nobody else took, then wait
    /// for the fence to reach it. A queue executes in submission order, so the
    /// signal lands after everything submitted before it.
    ///
    /// The wait itself is outside the device lock — two callers block
    /// concurrently, they just do not race to signal — which is why the retire
    /// sweep afterwards takes the lock again rather than holding it across a
    /// block that can last a frame.
    fn wait_idle(&self) -> Result<(), HalError> {
        self.wait_idle_impl()
    }

    // --- commands ---

    /// Opens an encoder, which takes its command list immediately.
    ///
    /// The seam returns a bare `Box` here, so a queue handle from another device
    /// and a driver that would not open a list both become a failure the encoder
    /// carries to [`CommandEncoder::finish`]. See [`crate::command`].
    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        Box::new(Dx12CommandEncoder::new(Arc::clone(&self.inner), desc))
    }

    /// Releases a command buffer, once the GPU has finished with it.
    ///
    /// The list, the allocator and every resource the recording names go on the
    /// retire queue at the last value handed out rather than being dropped here.
    /// The seam says this call must not arrive before the submission that used
    /// the buffer completed — but "must not" is a rule above the seam, and the
    /// cost of it being broken is a driver reading a freed command list. Parking
    /// costs one queue entry.
    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        self.destroy_command_buffer_impl(buffer);
    }

    /// Executes command buffers on the queue, and signals the fence they retire
    /// against.
    ///
    /// # Waits go on the queue before the lists, signals after
    ///
    /// `ID3D12CommandQueue::Wait` and `Signal` are queue operations rather than
    /// parameters of the execute, so the submission's shape is spelled out in
    /// the order they are issued: every wait, then `ExecuteCommandLists`, then
    /// every signal. A queue processes its operations in order, which is what
    /// makes that ordering the seam's "waits happen before any command buffer
    /// runs; signals happen after all of them complete".
    ///
    /// **A wait on a value nothing has signalled is accepted**, which is
    /// [`Capability::TimelineWaitBeforeSignal`] and where this backend parts
    /// company with `crcbl-mtl`. An `ID3D12Fence` is a real object with a
    /// CPU-side `Signal` of its own, so a queue wait blocks until *somebody*
    /// signals rather than until an earlier submission on this queue does —
    /// exactly `crcbl-vk`'s reading of a `VkSemaphore`. Metal has to refuse
    /// because a wait it cannot satisfy stops the queue with no diagnostic
    /// anywhere.
    ///
    /// A **timeline** signal must exceed everything already submitted onto that
    /// semaphore, including an earlier signal in this same
    /// [`SubmitInfo`]; a fence value that went backwards would leave every
    /// waiter past it asleep for good, so it is
    /// [`HalError::InvalidDescriptor`] rather than a hang. A **binary**
    /// semaphore's `value` is ignored per the seam, and takes the next integer.
    ///
    /// # An empty submission is a no-op that still moves the fence
    ///
    /// There is no work to run, but "everything submitted before this call" is a
    /// question [`Device::request_readback`] asks of the same counter, so the
    /// value advances either way. That costs one `Signal` and keeps a readback
    /// requested after an empty submit coherent with one requested before it.
    fn submit(&self, queue: QueueHandle, submit: &SubmitInfo<'_>) -> Result<(), HalError> {
        self.submit_impl(queue, submit)
    }

    // --- presentation ---

    /// Configures a flip-model swapchain on a window.
    ///
    /// The surface handle is resolved through the **instance**, not this
    /// device: obligation 2 makes surfaces instance-scoped and obligation 3
    /// says they are checked against the instance id, so any device from that
    /// instance may present to them and another instance's handle is
    /// [`HalError::ForeignObject`].
    ///
    /// # The swapchain owns its images and its views
    ///
    /// D3D12 hands back plain `ID3D12Resource` back buffers, so each one is
    /// filed in this device's image table and given a whole-image render target
    /// view — which is what makes `AcquiredFrame::view` a real object a render
    /// pass can take, rather than something every caller rebuilds. They are
    /// reissued on every reconfigure and removed with the swapchain, exactly as
    /// [`crcbl_hal::swapchain`] requires.
    ///
    /// The views carry the **caller's** format, which may be sRGB while the
    /// buffer is linear; see [`crate::swapchain`] for why that is the only way
    /// to present sRGB through flip-discard, and note that it is the one place
    /// this backend performs the differing-format cast `create_image_view`
    /// refuses — legal here because a swapchain buffer is the case D3D12
    /// permits it on.
    fn create_swapchain(&self, desc: &SwapchainDesc<'_>) -> Result<SwapchainHandle, SurfaceError> {
        self.create_swapchain_impl(desc)
    }

    /// Resizes, reformats or re-paces an existing swapchain in place.
    ///
    /// `ResizeBuffers` is the call, and it has two preconditions this method
    /// discharges in order: **every reference to the old back buffers must be
    /// gone**, and the GPU must be finished with them. So the queue is waited
    /// on — which also lets [`crate::retire`] release the references a
    /// submission was holding — and then the views and images are destroyed,
    /// and only then does DXGI see the resize. Skipping either is
    /// `E_INVALIDARG` from `ResizeBuffers` at best and a use-after-free at
    /// worst.
    ///
    /// **One reference this cannot release is a command buffer the caller has
    /// not destroyed.** `crcbl_dx12::command`'s encoder takes its own reference
    /// to every resource it records against, and a [`CommandBufferHandle`]
    /// still in the caller's hand still holds it — so a windowed swapchain
    /// whose back buffer such a command buffer recorded against is refused with
    /// [`HalError::InvalidDescriptor`] naming that handle, before anything is
    /// destroyed, rather than reaching DXGI's anonymous `E_INVALIDARG` half-way
    /// through. Destroying finished command buffers is something the seam
    /// already asks for; this is the first call where forgetting is visible.
    /// See `crcbl_dx12::swapchain`'s `check_back_buffers_released`.
    ///
    /// The handle survives, which is the seam's promise across a resize storm —
    /// but the image and view handles do **not**: they are reissued, and a
    /// caller holding one from before this call gets
    /// [`HalError::InvalidHandle`] rather than a stale object. That is the same
    /// contract `AcquiredFrame::view` states.
    ///
    /// The present numbering starts over here, which is what
    /// [`PresentInfo::present_id`] documents: the ledger is replaced with a
    /// fresh one, so a wait for an id the old configuration presented is
    /// answered at once instead of blocking on a swapchain that has forgotten
    /// it.
    ///
    /// # The format may change; the composite alpha may not
    ///
    /// A new [`SwapchainDesc::format`] is checked against what the surface
    /// offers exactly as `create_swapchain` checks it, then handed to
    /// `ResizeBuffers` as [`present::buffer_format`] of it — so an sRGB
    /// request still gets a linear buffer under an sRGB view — or, on an
    /// offscreen ring, used for the replacement images. A new composite alpha
    /// is refused, because `ResizeBuffers` takes none.
    ///
    /// # What a failed reconfigure leaves
    ///
    /// A refusal before the queue is waited on — a different surface, a
    /// descriptor the surface did not offer, a changed composite alpha, a
    /// command buffer holding a back buffer — changes nothing. A failure after
    /// it leaves the swapchain **with no images, no views and no outstanding
    /// acquire**, so `acquire_next_frame` is an error rather than a dead view,
    /// and the handle valid for another reconfigure or a destroy. The entry
    /// records no format of its own, so it cannot claim one DXGI does not have
    /// whether `ResizeBuffers` failed (the buffers are whatever DXGI left) or
    /// succeeded and the views did not (the buffers are the new format); the
    /// next reconfigure hands `ResizeBuffers` its own descriptor's format
    /// either way.
    fn reconfigure_swapchain(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        self.reconfigure_swapchain_impl(swapchain, desc)
    }

    /// Destroys a swapchain and everything it owns.
    ///
    /// The queue is waited on first, for the same reason `ResizeBuffers`
    /// demands it: releasing the last reference to a back buffer the GPU is
    /// still writing is the use-after-free [`crate::retire`] exists to prevent,
    /// arriving through the one path that queue cannot see. A failed wait is
    /// logged rather than propagated — this signature returns `()`, and a
    /// device already lost has nothing left to protect.
    fn destroy_swapchain(&self, swapchain: SwapchainHandle) {
        self.destroy_swapchain_impl(swapchain);
    }

    /// The back buffer DXGI says is next, with no synchronisation attached.
    ///
    /// **This is the implicit-acquire shape the seam documents for
    /// `crcbl-webgpu` and `crcbl-mtl`, and D3D12 is a third example of it**:
    /// there is no acquire semaphore to signal and no present semaphore to
    /// wait, because `GetCurrentBackBufferIndex` is a read of state DXGI
    /// already maintains and `Present` is ordered on the queue the swapchain
    /// was created against. Both are `None`, so the renderer's splice becomes
    /// an empty slice with no tier branch.
    ///
    /// `suboptimal` is always `false`, and that is not a stub: DXGI has no
    /// notion of a swapchain that no longer matches its window — see
    /// [`crate::swapchain`] — so there is nothing to report and inventing one
    /// would put a caller into an unending reconfigure. An offscreen ring has
    /// no window to stop matching in the first place.
    ///
    /// **An offscreen ring answers from its own cursor**, and nothing else
    /// about the call changes: the same handle lookup, the same bounds check,
    /// the same two `None` semaphores. That is what makes `crcbl screenshot`
    /// exercise the path a window uses rather than a second one.
    fn acquire_next_frame(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        self.acquire_next_frame_impl(swapchain)
    }

    /// Presents the current back buffer, and numbers it if the caller asked.
    ///
    /// **There must be an outstanding acquire**, and that is checked here
    /// rather than left to D3D12, which has nothing to check it with: the
    /// implicit-acquire shape means `Present` is handed no image at all, so a
    /// present nothing acquired is a call DXGI serves. The outstanding acquire
    /// is [`SwapchainEntry::acquired`](crate::swapchain::SwapchainEntry), taken
    /// here, and a present that finds it empty is
    /// [`HalError::InvalidDescriptor`].
    ///
    /// The id is recorded **only on a present that succeeded**, which is the
    /// half that makes [`Device::wait_until_presented`]'s "no record of this
    /// id" answer mean something: a caller that spent an id on a present DXGI
    /// refused has a number nothing will ever complete, and blocking for the
    /// whole timeout on it is the worst of the available answers.
    fn present(&self, queue: QueueHandle, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        self.present_impl(queue, present)
    }

    /// Blocks until fewer than the swapchain's maximum frame latency presents
    /// are outstanding.
    ///
    /// # What a return actually promises here
    ///
    /// The seam's guarantee is "the numbered present is no longer waiting to
    /// happen", and it says in the same breath that it takes the **weakest** of
    /// the three platforms' answers — one of which is, in its own words, "only
    /// knows that fewer than *n* presents are still outstanding". That is
    /// exactly this one. DXGI's waitable object carries no id at all, so the id
    /// is matched against [`crate::present`]'s ledger and the *blocking* is
    /// done against a count.
    ///
    /// Two consequences worth stating rather than discovering:
    ///
    /// * The first [`present::frame_latency`] waits on a fresh swapchain return
    ///   immediately, because the object starts signalled that many times. That
    ///   is the pipeline filling, not a wait that failed.
    /// * One call blocks at most once. The seam's own advice — "ask for a frame
    ///   or more back, never the one just submitted" — is what makes that the
    ///   right cadence: a caller pacing on this calls it once per frame, which
    ///   is exactly how DXGI's object is meant to be consumed.
    ///
    /// # The seam's immediate answers
    ///
    /// Two of the three arise here. There is no "device without the
    /// capability": `crcbl_dx12::adapter` reports
    /// [`Features::PRESENT_FEEDBACK`] for every adapter and every swapchain
    /// this backend creates carries the waitable-object flag. The other two are
    /// the ledger's: an id of zero numbers nothing, and an id above the highest
    /// this swapchain **object** was given names a frame it was never asked to
    /// present — a present that failed after the caller spent the id, or one
    /// from before a `reconfigure_swapchain`, which is where `ResizeBuffers`
    /// restarts the numbering.
    ///
    /// The lock is released before the wait. Blocking with the device's one
    /// [`Mutex`] held would stall every other thread's `create_buffer` for the
    /// length of a frame.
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
    /// # What DXGI actually offers, which is less than it looks
    ///
    /// Three things come close and none of them answers the question:
    ///
    /// * `IDXGIOutput::GetFrameStatistics` gives `SyncRefreshCount` and
    ///   `SyncQPCTime`, so differencing two samples yields an *average* vblank
    ///   period. That is a measurement of what the display did, which is what
    ///   [`DisplayTiming::Fixed`] and [`DisplayTiming::Variable`] look
    ///   identical under whenever the frame rate happens to be steady — and
    ///   telling those two apart is the whole point of the query.
    /// * `DXGI_MODE_DESC::RefreshRate`, from `IDXGIOutput::GetDisplayModeList`,
    ///   gives the mode's nominal rate. On a VRR panel that is the *maximum*,
    ///   presented as though it were the cadence.
    /// * `DXGI_FEATURE_PRESENT_ALLOW_TEARING`, which this backend already
    ///   queries at instance creation, says tearing presents are permitted.
    ///   That is a precondition for variable refresh, not an observation that
    ///   it is engaged; it is equally true on a fixed-refresh monitor.
    ///
    /// So an honest DXGI implementation could reach
    /// [`DisplayTiming::Stepped`]/[`Variable`](DisplayTiming::Variable) only by
    /// inference, and reporting [`Fixed`](DisplayTiming::Fixed) from a steady
    /// average is precisely the lie this seam exists to prevent. Windows has no
    /// equivalent of `VK_EXT_present_timing`'s `refreshInterval` — a value that
    /// states the dynamics rather than letting a caller guess at them.
    ///
    /// The handle is resolved first regardless, per the seam's obligation 3.
    fn display_timing(&self, swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        self.display_timing_impl(swapchain)
    }
}
