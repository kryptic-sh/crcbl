//! Shader modules, pipeline layouts and pipelines on the null device.

use super::*;

impl NullDevice {
    /// Accepts every format the seam defines and records which ones it was
    /// handed.
    ///
    /// The null backend compiles nothing, so it is the one backend with no
    /// reason to prefer a format — and that is what makes it the place a test
    /// asserts what a *caller* supplied. See
    /// [`Recorder::shader_modules_created`](crate::null::Recorder::shader_modules_created).
    pub(super) fn create_shader_module_impl(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        self.injected_create_failure()?;
        let sources = desc.provided();
        if sources.is_empty() {
            // Every real backend rejects this too; saying so here means the
            // no-GPU suite catches a call site that stopped passing artifacts.
            return Err(desc.unusable(ShaderSources::all()));
        }
        // The SPIR-V magic number. Checking it costs nothing and catches the
        // classic "passed bytes where words were wanted" mistake, which
        // otherwise surfaces as a driver error at P1. Only when SPIR-V was
        // offered at all: a WGSL-only module is legal and has no magic number.
        const SPIRV_MAGIC: u32 = 0x0723_0203;
        if let Some(&word) = desc.spirv.first()
            && word != SPIRV_MAGIC
        {
            return Err(HalError::ShaderCompilation(format!(
                "not SPIR-V: first word is {word:#010x}, expected {SPIRV_MAGIC:#010x}"
            )));
        }
        self.recorder
            .lock()
            .shader_modules_created
            .push((desc.label.map(ToOwned::to_owned), sources));
        Ok(self.insert(
            ObjectKind::ShaderModule,
            desc.label,
            Detail::ShaderModule {
                dxil: desc
                    .dxil
                    .iter()
                    .map(|(entry_point, bytes)| ((*entry_point).to_owned(), bytes.to_vec()))
                    .collect(),
            },
        ))
    }

    pub(super) fn create_pipeline_layout_impl(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        self.injected_create_failure()?;
        for layout in desc.bind_group_layouts {
            self.check(
                ObjectKind::BindGroupLayout,
                layout.to_bits(),
                "bind group layout",
            )?;
        }
        if desc.bind_group_layouts.len() > self.caps.limits.max_bind_groups as usize {
            return Err(HalError::InvalidDescriptor(format!(
                "{} bind groups exceeds max_bind_groups {}",
                desc.bind_group_layouts.len(),
                self.caps.limits.max_bind_groups
            )));
        }
        if let Some(range) = desc.push_constants {
            if !self.caps.features.contains(Features::PUSH_CONSTANTS) {
                // Loudly, at layout creation — not by silently dropping the
                // writes later. This is the trap the seam exists to make
                // visible.
                return Err(self.unsupported("push constants"));
            }
            range
                .stages
                .check_supported(self.caps.features, BackendKind::Null)?;
            // Saturating, not wrapping: `PushConstantRange { offset: u32::MAX,
            // size: 1 }` panicked in debug and wrapped to 0 in release, and 0
            // then *passed* the check it was supposed to fail.
            let end = range.offset.saturating_add(range.size);
            if end > self.caps.limits.max_push_constant_size {
                return Err(HalError::InvalidDescriptor(format!(
                    "push constant range ends at {end} but max_push_constant_size is {}",
                    self.caps.limits.max_push_constant_size
                )));
            }
        }
        let sets = desc
            .bind_group_layouts
            .iter()
            .map(|layout| self.layout_of(*layout).map(|record| record.entries))
            .collect::<Result<_, _>>()?;
        Ok(self.insert(
            ObjectKind::PipelineLayout,
            desc.label,
            Detail::PipelineLayout {
                sets,
                push_constants: desc.push_constants,
            },
        ))
    }

    pub(super) fn create_graphics_pipeline_impl(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.injected_create_failure()?;
        self.check_stage(desc.vertex)?;
        self.check_raster_state(
            desc.layout,
            desc.fragment,
            desc.color_targets,
            desc.primitive,
            desc.depth_stencil,
        )?;
        let mut stages = vec![(ShaderStages::VERTEX, desc.vertex)];
        stages.extend(desc.fragment.map(|entry| (ShaderStages::FRAGMENT, entry)));
        self.record_pipeline(desc.label, desc.layout, &stages);
        // **The vertex stage is filed rather than dropped**, which is what makes
        // "this pass runs that entry point" a question with a no-GPU answer —
        // see [`Detail::GraphicsPipeline`], which carries the argument.
        Ok(self.insert(
            ObjectKind::GraphicsPipeline,
            desc.label,
            Detail::GraphicsPipeline {
                vertex_entry: desc.vertex.entry_point.to_owned(),
            },
        ))
    }

    pub(super) fn create_mesh_pipeline_impl(
        &self,
        desc: &MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.injected_create_failure()?;
        // Before anything else, so a device modelling the absent capability
        // refuses for the reason the caller needs to hear rather than tripping
        // over a stale handle first.
        if !self.caps.features.contains(Features::MESH_SHADER) {
            return Err(self.unsupported("mesh shading without Features::MESH_SHADER"));
        }
        if desc.task.is_some() && !self.caps.features.contains(Features::TASK_SHADER) {
            return Err(self.unsupported("a task stage without Features::TASK_SHADER"));
        }
        // The half of a workgroup-size check that needs no device, which this
        // recorder is exactly the shape to perform; see
        // `MeshPipelineDesc::check_workgroup_sizes`.
        desc.check_workgroup_sizes()?;
        self.check_stage(desc.mesh)?;
        if let Some(task) = desc.task {
            self.check_stage(task)?;
        }
        self.check_raster_state(
            desc.layout,
            desc.fragment,
            desc.color_targets,
            desc.primitive,
            desc.depth_stencil,
        )?;
        let mut stages: Vec<_> = desc
            .task
            .map(|entry| (ShaderStages::TASK, entry))
            .into_iter()
            .collect();
        stages.push((ShaderStages::MESH, desc.mesh));
        stages.extend(desc.fragment.map(|entry| (ShaderStages::FRAGMENT, entry)));
        self.record_pipeline(desc.label, desc.layout, &stages);
        // The same pool as a raster pipeline, because the seam gives the two
        // one handle type — see `MeshPipelineDesc`'s decision note. `Detail::None`
        // beside the raster arm's `Detail::GraphicsPipeline` and it is not an
        // omission: this pipeline has no vertex stage to record.
        Ok(self.insert(ObjectKind::GraphicsPipeline, desc.label, Detail::None))
    }

    pub(super) fn create_compute_pipeline_impl(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        self.injected_create_failure()?;
        if !self.caps.features.contains(Features::COMPUTE) {
            return Err(self.unsupported("compute shaders"));
        }
        self.check(
            ObjectKind::PipelineLayout,
            desc.layout.to_bits(),
            "pipeline layout",
        )?;
        self.check_stage(desc.compute)?;
        // This recorder has no module contents to compare the declared size
        // against, so it checks the half that needs none: a size the device's
        // own limits could not launch.
        desc.check_workgroup_size(&self.caps.limits)?;
        self.record_pipeline(
            desc.label,
            desc.layout,
            &[(ShaderStages::COMPUTE, desc.compute)],
        );
        Ok(self.insert(ObjectKind::ComputePipeline, desc.label, Detail::None))
    }
}
