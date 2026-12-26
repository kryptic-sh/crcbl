//! `NullDevice`'s handle checks and its `Device` implementation, which
//! delegates the longer bodies to the modules below.

mod bindings;
mod pipelines;
mod queries;
mod readback;
mod resources;
mod semaphores;
mod submit;
mod support;
mod swapchains;

use super::*;

impl NullDevice {
    /// Resolves a handle against an expected owner.
    ///
    /// Three outcomes, kept distinct because their fixes differ: resolved,
    /// resolved-but-someone-else's ([`HalError::ForeignObject`]), and gone
    /// ([`HalError::InvalidHandle`]).
    fn check_owner(
        &self,
        kind: ObjectKind,
        bits: u64,
        name: &'static str,
        owner: u64,
    ) -> Result<(), HalError> {
        self.check_lost()?;
        let state = self.recorder.lock();
        if state.is_owned_by(kind, bits, owner) {
            Ok(())
        } else if state.is_live(kind, bits) {
            Err(HalError::ForeignObject { kind: name, bits })
        } else {
            Err(HalError::InvalidHandle { kind: name, bits })
        }
    }

    /// Resolves a device-owned handle.
    fn check(&self, kind: ObjectKind, bits: u64, name: &'static str) -> Result<(), HalError> {
        self.check_owner(kind, bits, name, self.device_id)
    }

    /// Fails once [`Recorder::lose_device`] has been called, and thereafter.
    ///
    /// One insertion point rather than one per method: [`check_owner`] and
    /// [`check_queue`] are the two funnels every fallible call that names a
    /// handle already passes through, so gating them is what makes a lost
    /// device lost everywhere at once — and it lands the error in the right
    /// vocabulary for free, since the presentation calls wrap what they return
    /// in [`SurfaceError::Hal`], which is exactly what `crcbl-vk`'s
    /// `surface_error` does with `VK_ERROR_DEVICE_LOST`.
    ///
    /// [`check_owner`]: Self::check_owner
    /// [`check_queue`]: Self::check_queue
    fn check_lost(&self) -> Result<(), HalError> {
        match self.recorder.lock().lost_device.clone() {
            Some(message) => Err(HalError::DeviceLost(message)),
            None => Ok(()),
        }
    }

    /// Resolves a swapchain handle for one of the three calls a frame makes on
    /// it, and reports the out-of-date latch first.
    ///
    /// `acquire_next_frame`, `present` and `wait_until_presented` all have to
    /// answer the same way while the surface has moved under the swapchain —
    /// that is what makes a resize storm a storm rather than one bad call — so
    /// they ask in one place instead of three.
    ///
    /// The handle is resolved *before* the latch is read, so a swapchain that
    /// was destroyed still reports its own bug rather than an out-of-date one;
    /// and a lost device beats both, through [`check_lost`](Self::check_lost)
    /// inside the resolve.
    fn check_current(&self, swapchain: SwapchainHandle) -> Result<(), SurfaceError> {
        self.check(ObjectKind::Swapchain, swapchain.to_bits(), "swapchain")
            .map_err(SurfaceError::Hal)?;
        if self.recorder.lock().swapchain_out_of_date {
            return Err(SurfaceError::OutOfDate);
        }
        Ok(())
    }

    /// Resolves an instance-owned handle — surfaces, and only surfaces.
    fn check_instance_owned(
        &self,
        kind: ObjectKind,
        bits: u64,
        name: &'static str,
    ) -> Result<(), HalError> {
        self.check_owner(kind, bits, name, self.instance_id)
    }

    /// Resolves one pipeline stage: its module handle, and that the module can
    /// actually supply the entry point the stage names.
    ///
    /// The second half only bites a module that offered DXIL. That is the one
    /// artifact format with a container *per entry point*, so it is the one a
    /// call site can under-supply — offering the vertex container and not the
    /// fragment one leaves every other backend working and D3D12 with no
    /// bytecode for half the pipeline. Every real backend that consumes DXIL
    /// refuses that; saying so here means the no-GPU suite catches it on a
    /// machine with no D3D12, which is where these call sites are written.
    ///
    /// A module with no DXIL at all is not held to anything: it made no claim,
    /// and the backends that read its SPIR-V, WGSL or MSL find every entry
    /// point inside the one artifact.
    fn check_stage(&self, stage: crate::ShaderEntry<'_>) -> Result<(), HalError> {
        let bits = stage.module.to_bits();
        self.check(ObjectKind::ShaderModule, bits, "shader module")?;
        let state = self.recorder.lock();
        let Some(Detail::ShaderModule { dxil }) = state
            .get(ObjectKind::ShaderModule, bits)
            .map(|object| &object.detail)
        else {
            return Ok(());
        };
        if dxil.is_empty() || dxil.iter().any(|(name, _)| name == stage.entry_point) {
            return Ok(());
        }
        Err(HalError::ShaderCompilation(format!(
            "shader module `{label}` offers DXIL for {held}, and this stage names `{wanted}`; a \
             DXIL container is compiled for one entry point, so a module used at two stages has \
             to offer a container for each",
            label = state
                .get(ObjectKind::ShaderModule, bits)
                .and_then(|object| object.label.as_deref())
                .unwrap_or("<unlabelled>"),
            held = dxil
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            wanted = stage.entry_point,
        )))
    }

    /// Files a pipeline that has passed every check in
    /// [`Recorder::pipelines_created`], resolving its layout's sets and each
    /// stage's DXIL container while the handles are still live.
    fn record_pipeline(
        &self,
        label: Option<&str>,
        layout: PipelineLayoutHandle,
        stages: &[(ShaderStages, crate::ShaderEntry<'_>)],
    ) {
        let mut state = self.recorder.lock();
        let (sets, push_constants) = match state
            .get(ObjectKind::PipelineLayout, layout.to_bits())
            .map(|object| &object.detail)
        {
            Some(Detail::PipelineLayout {
                sets,
                push_constants,
            }) => (sets.clone(), *push_constants),
            _ => unreachable!("every caller checked the pipeline layout handle first"),
        };
        let stages = stages
            .iter()
            .map(|(stage, entry)| StageRecord {
                stage: *stage,
                entry_point: entry.entry_point.to_owned(),
                dxil: match state
                    .get(ObjectKind::ShaderModule, entry.module.to_bits())
                    .map(|object| &object.detail)
                {
                    Some(Detail::ShaderModule { dxil }) => dxil
                        .iter()
                        .find(|(name, _)| name == entry.entry_point)
                        .map(|(_, bytes)| bytes.clone()),
                    _ => None,
                },
            })
            .collect();
        state.pipelines_created.push(PipelineRecord {
            label: label.map(ToOwned::to_owned),
            sets,
            push_constants,
            stages,
        });
    }

    fn insert<T>(&self, kind: ObjectKind, label: Option<&str>, detail: Detail) -> Handle<T> {
        self.recorder.lock().insert_owned(
            kind,
            self.device_id,
            label.map(ToOwned::to_owned),
            detail,
        )
    }

    /// Destroys a handle, but only if this device owns it.
    ///
    /// One lock for the check and the removal — see `destroy_surface`.
    fn remove(&self, kind: ObjectKind, bits: u64) {
        let mut state = self.recorder.lock();
        if state.is_owned_by(kind, bits, self.device_id) {
            state.remove(kind, bits);
        }
    }

    /// The injected failure [`Recorder::fail_create_after`] owes, if this
    /// creation is the one it falls on.
    fn injected_create_failure(&self) -> Result<(), HalError> {
        if self.recorder.take_create_failure() {
            Err(HalError::OutOfDeviceMemory)
        } else {
            Ok(())
        }
    }

    fn unsupported(&self, what: &'static str) -> HalError {
        HalError::Unsupported {
            backend: BackendKind::Null,
            what,
        }
    }

    /// The checks a raster and a mesh pipeline share.
    ///
    /// Everything after the geometry stages is identical between the two —
    /// same layout, same fragment stage, same attachment formats, same
    /// rasteriser state — so the two `create_*_pipeline` methods differ only in
    /// the stages they resolve and the capability they demand. Splitting it
    /// this way is what keeps a fix to one of these checks from landing in one
    /// pipeline kind and not the other.
    fn check_raster_state(
        &self,
        layout: PipelineLayoutHandle,
        fragment: Option<crate::ShaderEntry<'_>>,
        color_targets: &[crate::ColorTargetState],
        primitive: crate::PrimitiveState,
        depth_stencil: Option<crate::DepthStencilState>,
    ) -> Result<(), HalError> {
        self.check(
            ObjectKind::PipelineLayout,
            layout.to_bits(),
            "pipeline layout",
        )?;
        if let Some(fragment) = fragment {
            self.check_stage(fragment)?;
        }
        if color_targets.len() > self.caps.limits.max_color_attachments as usize {
            return Err(HalError::InvalidDescriptor(format!(
                "{} colour targets exceeds max_color_attachments {}",
                color_targets.len(),
                self.caps.limits.max_color_attachments
            )));
        }
        if primitive.polygon_mode == crate::PolygonMode::Line
            && !self.caps.features.contains(Features::POLYGON_MODE_LINE)
        {
            return Err(self.unsupported("wireframe polygon mode"));
        }
        if primitive.depth_clamp && !self.caps.features.contains(Features::DEPTH_CLAMP) {
            return Err(self.unsupported("depth clamping"));
        }
        if let Some(depth) = depth_stencil
            && !depth.format.is_depth_stencil()
        {
            return Err(HalError::InvalidDescriptor(format!(
                "{:?} is not a depth/stencil format",
                depth.format
            )));
        }
        Ok(())
    }

    /// Whether this device has a queue of `kind` at all.
    fn has_queue(&self, kind: QueueKind) -> bool {
        match kind {
            QueueKind::Graphics => true,
            QueueKind::Compute => self
                .adapter_features
                .contains(Features::ASYNC_COMPUTE_QUEUE),
            QueueKind::Transfer => self.adapter_features.contains(Features::TRANSFER_QUEUE),
        }
    }

    /// Resolves a queue handle against *this* device.
    ///
    /// Obligation 3 covers queues too. `submit`, `present` and
    /// `create_command_encoder` used to ignore the argument entirely, so a
    /// handle from another device — or a hand-made one — submitted happily.
    fn check_queue(&self, queue: QueueHandle) -> Result<(), HalError> {
        self.check_lost()?;
        let bits = queue.to_bits();
        let Some(index) = queue_index_of(self.device_id, queue) else {
            // Another device's queue handle is well-formed but not ours; a
            // hand-made one is neither, and there is no way to tell them apart
            // from the bits, so the more specific error is the honest one only
            // when the shape is right.
            return Err(if queue.generation() == 1 {
                HalError::ForeignObject {
                    kind: "queue",
                    bits,
                }
            } else {
                HalError::InvalidHandle {
                    kind: "queue",
                    bits,
                }
            });
        };
        let kind = match index {
            0 => QueueKind::Graphics,
            1 => QueueKind::Compute,
            2 => QueueKind::Transfer,
            _ => {
                return Err(HalError::InvalidHandle {
                    kind: "queue",
                    bits,
                });
            }
        };
        if self.has_queue(kind) {
            Ok(())
        } else {
            Err(HalError::InvalidHandle {
                kind: "queue",
                bits,
            })
        }
    }
}

impl Device for NullDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::Null
    }

    fn caps(&self) -> DeviceCaps {
        self.caps
    }

    fn preferred_geometry_path(&self) -> crate::GeometryPath {
        self.geometry_preference
            .unwrap_or_else(|| self.caps.geometry_path())
    }

    fn supports(&self, capability: Capability) -> Support {
        self.supports_impl(capability)
    }

    /// Whatever [`Recorder::report_device_error`] queued, oldest first.
    ///
    /// Nothing in this backend fails on its own — it is a recorder, not a
    /// driver — so every error here was put there by a test that wants to see
    /// what its caller does with one.
    fn take_error(&self) -> Option<String> {
        self.recorder.take_device_error()
    }

    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        self.has_queue(kind)
            .then(|| queue_handle(self.device_id, queue_kind_index(kind)))
    }

    // --- resources ---

    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        self.create_buffer_impl(desc)
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        self.remove(ObjectKind::Buffer, buffer.to_bits());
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
        self.remove(ObjectKind::Readback, readback.to_bits());
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        self.create_image_impl(desc)
    }

    fn destroy_image(&self, image: ImageHandle) {
        self.remove(ObjectKind::Image, image.to_bits());
    }

    fn create_image_view(&self, desc: &ImageViewDesc<'_>) -> Result<ImageViewHandle, HalError> {
        self.create_image_view_impl(desc)
    }

    fn destroy_image_view(&self, view: ImageViewHandle) {
        self.remove(ObjectKind::ImageView, view.to_bits());
    }

    fn create_sampler(&self, desc: &SamplerDesc<'_>) -> Result<SamplerHandle, HalError> {
        self.create_sampler_impl(desc)
    }

    fn destroy_sampler(&self, sampler: SamplerHandle) {
        self.remove(ObjectKind::Sampler, sampler.to_bits());
    }

    // --- shaders and pipelines ---

    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        self.create_shader_module_impl(desc)
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        self.remove(ObjectKind::ShaderModule, module.to_bits());
    }

    fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        self.create_bind_group_layout_impl(desc)
    }

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        self.remove(ObjectKind::BindGroupLayout, layout.to_bits());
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
        self.remove(ObjectKind::BindGroup, group.to_bits());
    }

    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        self.create_pipeline_layout_impl(desc)
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        self.remove(ObjectKind::PipelineLayout, layout.to_bits());
    }

    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_graphics_pipeline_impl(desc)
    }

    fn create_mesh_pipeline(
        &self,
        desc: &MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_mesh_pipeline_impl(desc)
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        self.remove(ObjectKind::GraphicsPipeline, pipeline.to_bits());
    }

    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        self.create_compute_pipeline_impl(desc)
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        self.remove(ObjectKind::ComputePipeline, pipeline.to_bits());
    }

    // --- queries ---

    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        self.create_query_set_impl(desc)
    }

    fn destroy_query_set(&self, set: QuerySetHandle) {
        self.remove(ObjectKind::QuerySet, set.to_bits());
    }

    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        self.query_results_impl(set, first_query, out)
    }

    // --- synchronisation ---

    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        self.create_semaphore_impl(desc)
    }

    fn destroy_semaphore(&self, semaphore: SemaphoreHandle) {
        self.remove(ObjectKind::Semaphore, semaphore.to_bits());
    }

    fn semaphore_value(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        self.semaphore_value_impl(semaphore)
    }

    fn signal_semaphore(&self, semaphore: SemaphoreHandle, value: u64) -> Result<(), HalError> {
        self.signal_semaphore_impl(semaphore, value)
    }

    fn wait_semaphores(&self, waits: &[SemaphoreWait], _timeout_ns: u64) -> Result<bool, HalError> {
        self.wait_semaphores_impl(waits)
    }

    fn wait_idle(&self) -> Result<(), HalError> {
        self.wait_idle_impl()
    }

    // --- commands ---

    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        self.create_command_encoder_impl(desc)
    }

    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        self.remove(ObjectKind::CommandBuffer, buffer.to_bits());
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
        self.destroy_swapchain_impl(swapchain)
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

    fn wait_until_presented(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        _timeout: Duration,
    ) -> Result<(), SurfaceError> {
        self.wait_until_presented_impl(swapchain, present_id)
    }

    fn display_timing(&self, swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        self.display_timing_impl(swapchain)
    }
}
