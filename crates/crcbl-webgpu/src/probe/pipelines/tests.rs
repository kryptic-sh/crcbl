use super::shim::{
    __crcbl_web_gpu_probe_compute_pipeline, __crcbl_web_gpu_probe_graphics_pipeline,
    __crcbl_web_gpu_probe_pipeline_layout, __crcbl_web_gpu_probe_shader_module,
};
use super::*;
use crate::Command;
use crate::probe::resources::PROBE_BIND_GROUP_LAYOUT;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{grant, granted, open_device, take_frame, waiting_replies};
use crate::probe::{DEVICE_WAITING, PROBE_BIND_GROUP};
use crate::web::shim::__crcbl_web_gpu_stream_len;

/// The shader module shares its bits with everything else, so seven kinds now
/// stand on one index and one generation, distinguished only by the opcode.
#[test]
fn the_probes_shader_module_names_the_same_handle_bits_as_everything_else() {
    assert_eq!(PROBE_SHADER_MODULE.to_bits(), PROBE_BIND_GROUP.to_bits());
}
/// The shader-module half: one export, one command, and the descriptor this
/// module fixed — WGSL alone, with the other three artifacts spelled absent by
/// their own conventions, because a browser consumes only WGSL and that is the
/// one the gate builds a real `GPUShaderModule` from.
#[test]
fn the_shader_module_export_encodes_one_create_shader_module_carrying_only_wgsl() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_shader_module(), 1);
    assert_eq!(
        take_frame(),
        vec![Command::CreateShaderModule {
            module: PROBE_SHADER_MODULE,
            label: Some("crcbl-webgpu probe shader".into()),
            spirv: Vec::new(),
            wgsl: Some(PROBE_SHADER_MODULE_WGSL.into()),
            msl: None,
            dxil: Vec::new(),
        }]
    );
}
/// **Nothing waits on it**, for the image pair's reason.
#[test]
fn the_shader_module_request_registers_no_wait_because_nothing_answers_it() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_shader_module(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(take_frame().len(), 1);
}
/// **A device has to have opened first**, for the sampler export's reason:
/// `Device::create_shader_module` is a device method too.
#[test]
fn a_shader_module_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_shader_module(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_shader_module(), 0);
    assert_eq!(take_frame().len(), 1);
}
/// The pipeline layout shares its bits with everything else, so eight kinds
/// now stand on one index and one generation, distinguished only by the
/// opcode — and here two of those eight, the pipeline layout and the
/// bind-group layout it is built from, are alive at once.
#[test]
fn the_probes_pipeline_layout_names_the_same_handle_bits_as_everything_else() {
    assert_eq!(PROBE_PIPELINE_LAYOUT.to_bits(), PROBE_BIND_GROUP.to_bits());
    assert_eq!(
        PROBE_PIPELINE_LAYOUT.to_bits(),
        PROBE_BIND_GROUP_LAYOUT.to_bits()
    );
}
/// The pipeline-layout half: **one export, a whole frame.** A pipeline layout
/// names a live bind-group layout, so the export records the layout before
/// the pipeline layout, and the pipeline layout carries that layout's handle
/// in its set list.
#[test]
fn the_pipeline_layout_export_encodes_the_layout_and_the_pipeline_layout() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_pipeline_layout(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec!["CreateBindGroupLayout", "CreatePipelineLayout"],
        "the frame builds the bind-group layout before the pipeline layout"
    );
    assert_eq!(
        commands.last(),
        Some(&Command::CreatePipelineLayout {
            layout: PROBE_PIPELINE_LAYOUT,
            label: Some("crcbl-webgpu probe pipeline layout".into()),
            bind_group_layouts: PROBE_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS.to_vec(),
            push_constants: None,
        })
    );
}
/// **Nothing waits on the frame**, for the image pair's reason: every command
/// in it is a creation, and a creation is answered by nothing.
#[test]
fn the_pipeline_layout_request_registers_no_wait_because_nothing_answers_it() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_pipeline_layout(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(take_frame().len(), 2);
}
/// **A device has to have opened first**, for the sampler export's reason:
/// both commands the frame carries are device methods.
#[test]
fn a_pipeline_layout_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_pipeline_layout(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_pipeline_layout(), 0);
    assert_eq!(take_frame().len(), 1);
}
/// The compute pipeline shares its bits with everything else, so nine kinds
/// now stand on one index and one generation, distinguished only by the
/// opcode — and here three of those nine, the pipeline and the shader module
/// and pipeline layout it is built from, are alive at once.
#[test]
fn the_probes_compute_pipeline_names_the_same_handle_bits_as_everything_else() {
    assert_eq!(
        PROBE_COMPUTE_PIPELINE.to_bits(),
        PROBE_PIPELINE_LAYOUT.to_bits()
    );
    assert_eq!(
        PROBE_COMPUTE_PIPELINE.to_bits(),
        PROBE_SHADER_MODULE.to_bits()
    );
}
/// The compute-pipeline half: **one export, a whole frame.** A compute
/// pipeline names a live shader module and a live pipeline layout, so the
/// export records the compute shader and the empty pipeline layout before the
/// pipeline — and the pipeline carries one handle for its layout and one for
/// its compute module, into two *different* tables.
#[test]
fn the_compute_pipeline_export_encodes_the_shader_layout_and_the_pipeline() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_compute_pipeline(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateComputePipeline",
        ],
        "the frame builds the shader module and pipeline layout before the pipeline"
    );
    assert_eq!(
        commands.last(),
        Some(&Command::CreateComputePipeline {
            pipeline: PROBE_COMPUTE_PIPELINE,
            label: Some("crcbl-webgpu probe compute pipeline".into()),
            layout: PROBE_PIPELINE_LAYOUT,
            module: PROBE_SHADER_MODULE,
            entry_point: "main".into(),
            workgroup_size: [1, 1, 1],
        })
    );
}
/// **Nothing waits on the frame**, for the image pair's reason: every command
/// in it is a creation, and a creation is answered by nothing.
#[test]
fn the_compute_pipeline_request_registers_no_wait_because_nothing_answers_it() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_compute_pipeline(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(take_frame().len(), 3);
}
/// **A device has to have opened first**, for the sampler export's reason:
/// every command the frame carries is a device method.
#[test]
fn a_compute_pipeline_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_compute_pipeline(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_compute_pipeline(), 0);
    assert_eq!(take_frame().len(), 1);
}
/// The graphics pipeline names the same handle bits as everything else, for
/// the compute pipeline's reason: it, its shader module and its pipeline
/// layout are alive at once and a page filing them under one key would be a
/// replayer with one table where the crate docs require several.
#[test]
fn the_probes_graphics_pipeline_names_the_same_handle_bits_as_everything_else() {
    assert_eq!(
        PROBE_GRAPHICS_PIPELINE.to_bits(),
        PROBE_PIPELINE_LAYOUT.to_bits()
    );
    assert_eq!(
        PROBE_GRAPHICS_PIPELINE.to_bits(),
        PROBE_SHADER_MODULE.to_bits()
    );
}
/// The graphics-pipeline half: **one export, a whole frame.** A raster
/// pipeline names a live shader module and a live pipeline layout, so the
/// export records the vertex-plus-fragment shader and the empty pipeline
/// layout before the pipeline — and the pipeline names its layout once and its
/// module twice (vertex and fragment), all resolving out of tables the two
/// creations before it fill.
#[test]
fn the_graphics_pipeline_export_encodes_the_shader_layout_and_the_pipeline() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_graphics_pipeline(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
        ],
        "the frame builds the shader module and pipeline layout before the pipeline"
    );
    assert_eq!(
        commands.last(),
        Some(&Command::CreateGraphicsPipeline {
            pipeline: PROBE_GRAPHICS_PIPELINE,
            label: Some("crcbl-webgpu probe raster pipeline".into()),
            layout: PROBE_PIPELINE_LAYOUT,
            vertex_module: PROBE_SHADER_MODULE,
            vertex_entry_point: "vsMain".into(),
            fragment: Some((PROBE_SHADER_MODULE, "fsMain".into())),
            primitive: PROBE_GRAPHICS_PIPELINE_DESC.primitive,
            depth_stencil: PROBE_GRAPHICS_PIPELINE_DESC.depth_stencil,
            multisample: PROBE_GRAPHICS_PIPELINE_DESC.multisample,
            color_targets: PROBE_GRAPHICS_COLOR_TARGETS.to_vec(),
        })
    );
}
/// **Nothing waits on the frame**, for the compute pipeline's reason: every
/// command in it is a creation, and a creation is answered by nothing.
#[test]
fn the_graphics_pipeline_request_registers_no_wait_because_nothing_answers_it() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_graphics_pipeline(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(take_frame().len(), 3);
}
/// **A device has to have opened first**, for the compute pipeline's reason:
/// every command the frame carries is a device method.
#[test]
fn a_graphics_pipeline_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_graphics_pipeline(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_graphics_pipeline(), 0);
    assert_eq!(take_frame().len(), 1);
}
