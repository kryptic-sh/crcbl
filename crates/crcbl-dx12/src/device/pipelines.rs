//! Shader modules, pipeline layouts and pipelines.

use std::sync::Arc;

use crcbl_hal::{
    ComputePipelineDesc, ComputePipelineHandle, GraphicsPipelineDesc, GraphicsPipelineHandle,
    HalError, PipelineLayoutDesc, PipelineLayoutHandle, ShaderModuleDesc, ShaderModuleHandle,
};

use super::{Dx12Device, label_object};
use crate::{binding, grant, handle, pipeline};

#[cfg(test)]
thread_local! {
    static DURING_NEXT_COMPILE: core::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { core::cell::Cell::new(None) };
}

/// Runs `hook` inside the next pipeline compile this thread makes, once the
/// state lock has been released and before the driver call — the test hook
/// `crcbl-vk`'s `during_next_pipeline_compile` is, for this crate's own tests.
///
/// The hook stays armed until a compile runs it or the returned guard drops,
/// so a create call that fails before reaching the driver cannot leave it to
/// fire inside some later test on the same thread.
#[cfg(test)]
#[must_use = "dropping the guard disarms the hook"]
pub(super) fn during_next_pipeline_compile(hook: impl FnOnce() + 'static) -> CompileHookGuard {
    DURING_NEXT_COMPILE.set(Some(Box::new(hook)));
    CompileHookGuard(core::marker::PhantomData)
}

/// Disarms [`during_next_pipeline_compile`]'s hook on drop, if no compile has
/// run it. Tied to the arming thread, whose thread-local it clears.
#[cfg(test)]
pub(super) struct CompileHookGuard(core::marker::PhantomData<*const ()>);

#[cfg(test)]
impl Drop for CompileHookGuard {
    fn drop(&mut self) {
        drop(DURING_NEXT_COMPILE.take());
    }
}

/// The unlocked window before a pipeline compile: where the hook
/// `during_next_pipeline_compile` armed runs, and nothing outside tests.
fn compile_window() {
    #[cfg(test)]
    if let Some(hook) = DURING_NEXT_COMPILE.take() {
        hook();
    }
}

impl Dx12Device {
    pub(super) fn create_shader_module_impl(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        let entry = crate::dxil::module(desc, self.inner.owner.id)?;
        let handle = self.state().shader_modules.insert(Arc::new(entry));
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn create_pipeline_layout_impl(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        let ceiling = self.inner.caps.limits.max_bind_groups as usize;
        if desc.bind_group_layouts.len() > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "{} bind group layouts exceed this device's limit of {ceiling}",
                desc.bind_group_layouts.len()
            )));
        }
        let mut state = self.state();
        let mut sets = Vec::with_capacity(desc.bind_group_layouts.len());
        let mut placed = Vec::new();
        // Each set's registers are its binding numbers in the space its index
        // names, so no set's assignment depends on another's. See
        // `crate::binding`.
        for (index, handle) in desc.bind_group_layouts.iter().enumerate() {
            let record = handle::lookup(
                &state.bind_group_layouts,
                "bind group layout",
                *handle,
                self.inner.owner,
            )?;
            let space = crate::root::space_of(index)?;
            sets.push((*handle, binding::ranges(record, space)));
            placed.extend(crate::registers::place_set(
                &record.entries,
                space,
                &self.inner.caps.limits,
            ));
        }
        // `b0` in a space of its own, past every set's. See `crate::root`.
        let push = crate::root::plan_push_constants(desc.push_constants, &self.inner.caps)?;
        let registers = crate::registers::LayoutRegisters {
            bindings: placed,
            push_constants: push.map(|constants| (constants.space, constants.register)),
        };
        let entry = pipeline::layout(
            &self.inner.raw,
            desc,
            &sets,
            push,
            registers,
            self.inner.owner.id,
        )?;
        if let Some(label) = desc.label {
            label_object(&entry.raw, label);
        }
        let handle = state.pipeline_layouts.insert(Arc::new(entry));
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn create_graphics_pipeline_impl(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let ceiling = self.inner.caps.limits.max_color_attachments as usize;
        if desc.color_targets.len() > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "{} colour targets exceed this device's limit of {ceiling}",
                desc.color_targets.len()
            )));
        }
        grant::check_primitive(desc.primitive, self.inner.caps.features)?;
        // Under the lock: resolve, and take a reference to each entry. See the
        // `device` module docs on why the compile below runs without it.
        let (layout, vertex, fragment) = {
            let state = self.state();
            let layout = handle::lookup(
                &state.pipeline_layouts,
                "pipeline layout",
                desc.layout,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            let vertex = handle::lookup(
                &state.shader_modules,
                "shader module",
                desc.vertex.module,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            let fragment = match desc.fragment {
                Some(entry) => Some(
                    handle::lookup(
                        &state.shader_modules,
                        "shader module",
                        entry.module,
                        self.inner.owner,
                    )
                    .map(Arc::clone)?,
                ),
                None => None,
            };
            (layout, vertex, fragment)
        };
        compile_window();
        let entry = pipeline::graphics(
            &self.inner.raw,
            desc,
            &layout,
            &vertex,
            fragment.as_deref(),
            self.inner.owner.id,
        )?;
        if let Some(label) = desc.label {
            label_object(&entry.raw, label);
        }
        let handle = self.state().graphics_pipelines.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn create_mesh_pipeline_impl(
        &self,
        desc: &crcbl_hal::MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        grant::check_mesh_stages(desc.task.is_some(), self.inner.caps.features)?;
        let ceiling = self.inner.caps.limits.max_color_attachments as usize;
        if desc.color_targets.len() > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "{} colour targets exceed this device's limit of {ceiling}",
                desc.color_targets.len()
            )));
        }
        grant::check_primitive(desc.primitive, self.inner.caps.features)?;
        // D3D12 reads the declared size out of the DXIL and takes workgroup
        // *counts* at `DispatchMesh`, so these two fields say nothing here —
        // `crcbl_hal::MeshPipelineDesc::mesh_workgroup_size` explains that they
        // exist for Metal, which has no declaration to read. What this backend
        // can still do is refuse the values no API has a field for, so a
        // descriptor that is wrong everywhere fails here too rather than only
        // on the one backend that reads it.
        desc.check_workgroup_sizes()?;
        // Under the lock, as `create_graphics_pipeline`.
        let (layout, mesh, task, fragment) = {
            let state = self.state();
            let module = |id| {
                handle::lookup(&state.shader_modules, "shader module", id, self.inner.owner)
                    .map(Arc::clone)
            };
            let layout = handle::lookup(
                &state.pipeline_layouts,
                "pipeline layout",
                desc.layout,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            let mesh = module(desc.mesh.module)?;
            let task = desc.task.map(|entry| module(entry.module)).transpose()?;
            let fragment = desc
                .fragment
                .map(|entry| module(entry.module))
                .transpose()?;
            (layout, mesh, task, fragment)
        };
        compile_window();
        let entry = pipeline::mesh(
            &self.inner.raw,
            desc,
            &layout,
            &pipeline::MeshStages {
                task: task.as_deref(),
                mesh: &mesh,
                fragment: fragment.as_deref(),
                null_pixel: self.inner.null_pixel.as_ref(),
            },
            self.inner.owner.id,
        )?;
        if let Some(label) = desc.label {
            label_object(&entry.raw, label);
        }
        let handle = self.state().graphics_pipelines.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn create_compute_pipeline_impl(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        desc.check_workgroup_size(&self.inner.caps.limits)?;
        // Under the lock, as `create_graphics_pipeline`.
        let (layout, module) = {
            let state = self.state();
            let layout = handle::lookup(
                &state.pipeline_layouts,
                "pipeline layout",
                desc.layout,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            let module = handle::lookup(
                &state.shader_modules,
                "shader module",
                desc.compute.module,
                self.inner.owner,
            )
            .map(Arc::clone)?;
            (layout, module)
        };
        compile_window();
        let entry =
            pipeline::compute(&self.inner.raw, desc, &layout, &module, self.inner.owner.id)?;
        if let Some(label) = desc.label {
            label_object(&entry.raw, label);
        }
        let handle = self.state().compute_pipelines.insert(entry);
        Ok(handle::stamp(self.inner.owner, handle))
    }
}
