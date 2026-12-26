//! The HAL's `Device` contract as Vulkan keeps it, each long body in the
//! module that owns it.

use std::sync::Arc;
use std::time::Duration;

use crcbl_hal::{
    AcquiredFrame, BackendKind, BindGroupDesc, BindGroupEntry, BindGroupHandle,
    BindGroupLayoutDesc, BindGroupLayoutHandle, BufferDesc, BufferHandle, Capability,
    CommandBufferHandle, CommandEncoder, CommandEncoderDesc, ComputePipelineDesc,
    ComputePipelineHandle, Device, DeviceCaps, DisplayTiming, GraphicsPipelineDesc,
    GraphicsPipelineHandle, HalError, ImageDesc, ImageHandle, ImageViewDesc, ImageViewHandle,
    PipelineLayoutDesc, PipelineLayoutHandle, PresentInfo, QuerySetDesc, QuerySetHandle,
    QueueHandle, QueueKind, ReadbackDesc, ReadbackHandle, ReadbackState, SamplerDesc,
    SamplerHandle, SemaphoreDesc, SemaphoreHandle, SemaphoreWait, ShaderModuleDesc,
    ShaderModuleHandle, SubmitInfo, Support, SurfaceError, SwapchainDesc, SwapchainHandle,
};

use crate::command::VkCommandEncoder;
use crate::debug::VALIDATION_LAYER;
use crate::handle::{queue_handle, queue_index, take_owned};

use super::{Trash, VkDevice};

impl Device for VkDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::Vulkan
    }

    fn supports(&self, capability: Capability) -> Support {
        self.supports_impl(capability)
    }

    fn caps(&self) -> DeviceCaps {
        self.inner.caps
    }

    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        self.inner.queues[queue_index(kind) as usize].map(|_| queue_handle(self.inner.tag, kind))
    }

    /// The validation layer's errors, one per call.
    ///
    /// A specification violation is exactly the seam's out-of-band failure: the
    /// call that committed it returns nothing at all — `vkCmdCopyBuffer` has no
    /// return value — and the message arrives later on the debug messenger, so a
    /// caller watching return values sees a healthy device. Draining them here
    /// is what puts them in front of the engine's frame loop, which asks before
    /// recording anything and fails the run on an answer; until this existed
    /// every headless sample exited 0 with the layer complaining into a log.
    ///
    /// **Errors only, and opt-in.** [`crate::debug`]'s "Failing the run on an
    /// error" has both reasons: a performance warning is a correct frame, and an
    /// unconditional version would end a developer's `cargo run` at the first
    /// violation and take away the frame that caused it.
    fn take_error(&self) -> Option<String> {
        if !self.inner.instance.fatal_validation {
            return None;
        }
        self.inner.instance.sink.take_error().map(|message| {
            format!(
                "{VALIDATION_LAYER} reported {}: {}",
                message.id, message.text
            )
        })
    }

    // --- resources ---

    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        self.create_buffer_impl(desc)
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        self.destroy_buffer_impl(buffer);
    }

    fn write_buffer(&self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<(), HalError> {
        self.write_buffer_impl(buffer, offset, data)
    }

    fn request_readback(&self, desc: &ReadbackDesc<'_>) -> Result<ReadbackHandle, HalError> {
        self.request_readback_impl(desc)
    }

    fn poll_readback(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        self.poll_readback_impl(readback, out)
    }

    fn destroy_readback(&self, readback: ReadbackHandle) {
        // No driver object: the mapping belongs to the buffer, which the caller
        // still owns. Dropping the tracking entry is the whole of it.
        let mut state = self.inner.state();
        take_owned(&mut state.readbacks, readback, &self.inner);
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        self.create_image_impl(desc)
    }

    fn destroy_image(&self, image: ImageHandle) {
        self.destroy_image_impl(image);
    }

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
        self.retire_from(
            |state| &mut state.samplers,
            sampler,
            |entry| Trash::Sampler(entry.raw),
        );
    }

    // --- shaders and pipelines ---
    //
    // The bodies live in `pipeline.rs`; these forward so the `Device` impl stays
    // a readable index of the seam rather than a second thousand lines.

    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        self.create_shader_module_impl(desc)
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        self.retire_from(
            |state| &mut state.shader_modules,
            module,
            |entry| Trash::ShaderModule(entry.raw),
        );
    }

    fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        self.create_bind_group_layout_impl(desc)
    }

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        self.retire_from(
            |state| &mut state.bind_group_layouts,
            layout,
            |entry| Trash::DescriptorSetLayout(entry.raw),
        );
    }

    fn create_bind_group(&self, desc: &BindGroupDesc<'_>) -> Result<BindGroupHandle, HalError> {
        self.create_bind_group_impl(desc)
    }

    fn update_bind_group(
        &self,
        group: BindGroupHandle,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        self.update_bind_group_impl(group, entries)
    }

    fn destroy_bind_group(&self, group: BindGroupHandle) {
        self.retire_from(
            |state| &mut state.bind_groups,
            group,
            |entry| Trash::DescriptorPool(entry.pool),
        );
    }

    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        self.create_pipeline_layout_impl(desc)
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        self.retire_from(
            |state| &mut state.pipeline_layouts,
            layout,
            |entry| Trash::PipelineLayout(entry.raw),
        );
    }

    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_graphics_pipeline_impl(desc)
    }

    fn create_mesh_pipeline(
        &self,
        desc: &crcbl_hal::MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_mesh_pipeline_impl(desc)
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        self.destroy_pipeline_handle(pipeline.cast());
    }

    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        self.create_compute_pipeline_impl(desc)
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        self.destroy_pipeline_handle(pipeline.cast());
    }

    // --- queries ---

    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        self.create_query_set_impl(desc)
    }

    fn destroy_query_set(&self, set: QuerySetHandle) {
        self.destroy_query_set_impl(set);
    }

    /// `vkGetCalibratedTimestampsKHR` over the device time domain alone, in
    /// nanoseconds through the period [`query_results`](Device::query_results)
    /// converts a timestamp with: the clock a timestamp query writes.
    fn gpu_clock(&self) -> Result<u64, HalError> {
        self.gpu_clock_impl()
    }

    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        self.query_results_impl(set, first_query, out)
    }

    fn pipeline_statistics(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [crcbl_hal::PipelineStatistics],
    ) -> Result<(), HalError> {
        self.pipeline_statistics_impl(set, first_query, out)
    }

    // --- synchronisation ---

    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        self.create_semaphore_impl(desc)
    }

    fn destroy_semaphore(&self, semaphore: SemaphoreHandle) {
        self.destroy_semaphore_impl(semaphore);
    }

    fn semaphore_value(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        self.semaphore_value_impl(semaphore)
    }

    /// `vkSignalSemaphore`, with the seam's forwards-only rule checked first.
    ///
    /// Vulkan requires the rule itself — the layers answer a value at or below
    /// the counter with `VUID-VkSemaphoreSignalInfo-value-03258`, seen from this
    /// crate while red-checking the seam suite's exercise — but a validation
    /// message is not a `Result`, and on a build without layers there is nothing
    /// at all. So the counter is read and compared here,
    /// which is what makes the refusal the same *returned* error a caller sees
    /// on D3D12 and Metal, where the API would set the value backwards in
    /// silence.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`]; [`HalError::Unsupported`] for a binary
    /// semaphore, which has no value to signal; and
    /// [`HalError::InvalidDescriptor`] for a value that does not exceed the one
    /// the timeline already holds.
    fn signal_semaphore(&self, semaphore: SemaphoreHandle, value: u64) -> Result<(), HalError> {
        self.signal_semaphore_impl(semaphore, value)
    }

    fn wait_semaphores(&self, waits: &[SemaphoreWait], timeout_ns: u64) -> Result<bool, HalError> {
        self.wait_semaphores_impl(waits, timeout_ns)
    }

    fn wait_idle(&self) -> Result<(), HalError> {
        self.wait_idle_impl()
    }

    // --- commands ---

    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        Box::new(VkCommandEncoder::new(Arc::clone(&self.inner), desc))
    }

    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        self.destroy_command_buffer_impl(buffer);
    }

    fn submit(&self, queue: QueueHandle, submit: &SubmitInfo<'_>) -> Result<(), HalError> {
        self.submit_impl(queue, submit)
    }

    // --- presentation ---

    fn create_swapchain(&self, desc: &SwapchainDesc<'_>) -> Result<SwapchainHandle, SurfaceError> {
        self.create_swapchain_impl(desc)
    }

    fn reconfigure_swapchain(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        self.reconfigure_swapchain_impl(swapchain, desc)
    }

    fn destroy_swapchain(&self, swapchain: SwapchainHandle) {
        self.destroy_swapchain_impl(swapchain);
    }

    fn acquire_next_frame(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        self.acquire_next_frame_impl(swapchain)
    }

    fn present(&self, queue: QueueHandle, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        self.present_impl(queue, present)
    }

    /// `vkWaitForPresentKHR`, on a device that has
    /// [`Features::PRESENT_FEEDBACK`](crcbl_hal::Features::PRESENT_FEEDBACK),
    /// and an immediate `Ok(())` on one that does not.
    ///
    /// Three things answer at once rather than blocking, and each is the seam's
    /// documented answer rather than a shortcut: a device without the
    /// extensions has nothing to wait on; an offscreen ring's "present" is a
    /// cursor bump with no display behind it and no `VkSwapchainKHR` to name;
    /// and an id this swapchain object was never given — one whose present
    /// failed, or one from before a reconfigure — names a frame that will never
    /// arrive, which `vkWaitForPresentKHR` would sit out the whole timeout for.
    fn wait_until_presented(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        timeout: Duration,
    ) -> Result<(), SurfaceError> {
        self.wait_until_presented_impl(swapchain, present_id, timeout)
    }

    /// `vkGetSwapchainTimingPropertiesEXT`, on a device that has
    /// [`Features::PRESENT_TIMING`](crcbl_hal::Features::PRESENT_TIMING), and
    /// `Ok(DisplayTiming::Unknown)` on one that does not.
    ///
    /// Two things answer without reaching the driver, and each is the seam's
    /// documented answer rather than a shortcut: a device without the extension
    /// chain has nothing to ask, and an offscreen ring is a set of images with
    /// no `VkSwapchainKHR` to name and no display behind it to have a cadence.
    /// The handle is resolved before either, so a foreign or destroyed
    /// swapchain is still the `ForeignObject`/`InvalidHandle` the seam's
    /// obligation 3 requires.
    ///
    /// Read under the state lock and not cached: the answer is driver-side
    /// state that changes with the panel, so it is queried afresh each call.
    ///
    /// **The lock is required, not merely convenient.** `vk.xml` marks this
    /// command's `swapchain` parameter `externsync="true"`, exactly as it marks
    /// `vkWaitForPresentKHR`'s, so the swapchain must be externally
    /// synchronised for the duration of the call — and the state lock is this
    /// backend's external synchronisation for swapchains. It is also what stops
    /// a concurrent `destroy_swapchain` or `reconfigure_swapchain` from freeing
    /// the handle underneath the query.
    fn display_timing(&self, swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        self.display_timing_impl(swapchain)
    }
}
