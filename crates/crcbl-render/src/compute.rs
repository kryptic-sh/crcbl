//! Whole-buffer bind-group entries and compute-pipeline constructors.

use crcbl_hal::{
    BindGroupEntry, BindingResource, BufferHandle, ComputePipelineDesc, ComputePipelineHandle,
    Device, HalError, PipelineLayoutHandle, ShaderEntry, ShaderModuleDesc,
};
use crcbl_shaders::Stage;

/// A whole-buffer bind group entry.
pub const fn bound(binding: u32, buffer: BufferHandle) -> BindGroupEntry {
    BindGroupEntry {
        binding,
        array_index: 0,
        resource: BindingResource::whole_buffer(buffer),
    }
}

/// Creates a compute pipeline from `shader`'s single compute entry point,
/// destroying the module whether or not the pipeline was created.
pub fn compute_pipeline(
    device: &dyn Device,
    label: &str,
    shader: &crcbl_shaders::Shader,
    layout: PipelineLayoutHandle,
    workgroup_size: u32,
) -> Result<ComputePipelineHandle, HalError> {
    // Resolved before the module exists, for `crate::forward`'s reason: a
    // manifest that disagreed with the artifact would otherwise fail inside the
    // descriptor literal, with the module already created and nothing holding
    // it.
    let entry_point = shader.entry_point(Stage::Compute).ok_or_else(|| {
        HalError::ShaderCompilation(format!(
            "{}.slang exposes no unambiguous compute entry point; the committed SPIR-V and its \
             manifest disagree, which crates/crcbl-shaders/tools/compile-shaders.sh would fix",
            shader.name()
        ))
    })?;
    compute_pipeline_entry(device, label, shader, entry_point, layout, workgroup_size)
}

/// [`compute_pipeline`] for a module with **more than one** compute entry
/// point, which is a thing Slang compiles and [`Shader::entry_point`] refuses
/// to guess between.
///
/// `crate::volumetric` is the caller that needs it: its scatter and integrate
/// kernels are two entry points of one module because they share the froxel
/// arithmetic and there is no `#include` to share it any other way.
///
/// The name is not checked against the module here — a wrong one fails at
/// pipeline creation, which is where every backend reports it.
///
/// [`Shader::entry_point`]: crcbl_shaders::Shader::entry_point
pub fn compute_pipeline_entry(
    device: &dyn Device,
    label: &str,
    shader: &crcbl_shaders::Shader,
    entry_point: &str,
    layout: PipelineLayoutHandle,
    workgroup_size: u32,
) -> Result<ComputePipelineHandle, HalError> {
    compute_pipeline_entry_with_workgroup(
        device,
        label,
        shader,
        entry_point,
        layout,
        [workgroup_size, 1, 1],
    )
}

/// [`compute_pipeline_entry`] with the complete three-dimensional workgroup
/// shape for kernels whose lanes form a tile rather than a row.
pub fn compute_pipeline_entry_with_workgroup(
    device: &dyn Device,
    label: &str,
    shader: &crcbl_shaders::Shader,
    entry_point: &str,
    layout: PipelineLayoutHandle,
    workgroup_size: [u32; 3],
) -> Result<ComputePipelineHandle, HalError> {
    let module = device.create_shader_module(&ShaderModuleDesc {
        label: Some(shader.name()),
        spirv: shader.spirv(),
        wgsl: shader.wgsl(),
        msl: shader.msl(),
        // One DXIL container per entry point, all of them, exactly as the
        // two-stage graphics modules pass theirs — the backend picks the one
        // `entry_point` names below.
        dxil: &shader.dxil_containers(),
    })?;
    let pipeline = device.create_compute_pipeline(&ComputePipelineDesc {
        label: Some(label),
        layout,
        compute: ShaderEntry {
            module,
            entry_point,
        },
        // The shader's own shape rather than literals: a dispatch sized against
        // a different one tests part of the array and reads as a cull.
        workgroup_size,
    });
    device.destroy_shader_module(module);
    pipeline
}
