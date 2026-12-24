//! Shader-module, pipeline-layout, and pipeline creation probes: fixtures, [`Probe`]
//! methods, and wasm exports.

use crcbl_hal::{
    BindGroupLayoutHandle, BlendState, ColorTargetState, ColorWrites, CompareOp,
    ComputePipelineDesc, ComputePipelineHandle, CullMode, DepthBias, DepthStencilState, Format,
    FrontFace, GraphicsPipelineDesc, GraphicsPipelineHandle, MultisampleState, PipelineLayoutDesc,
    PipelineLayoutHandle, PolygonMode, PrimitiveState, PrimitiveTopology, ShaderEntry,
    ShaderModuleDesc, ShaderModuleHandle,
};

use super::resources::{PROBE_BIND_GROUP_LAYOUT, PROBE_BIND_GROUP_LAYOUT_DESC};
use super::{Probe, probe_handle};

/// The shader module [`shim::__crcbl_web_gpu_probe_shader_module`](crate::probe::shim::__crcbl_web_gpu_probe_shader_module) creates, every
/// time.
///
/// The same bits a seventh time, on [`PROBE_BIND_GROUP`](crate::probe::PROBE_BIND_GROUP)'s terms: a handle
/// carries no kind, so a page filing seven kinds under one key would be a
/// replayer with one table where the crate docs require seven.
pub const PROBE_SHADER_MODULE: ShaderModuleHandle = probe_handle(1 << 32);
/// A trivial vertex entry point — valid WGSL a software adapter compiles.
///
/// The probe is what proves a real `GPUShaderModule` comes back from a real WGSL
/// string, so the source has to be one `createShaderModule` accepts *and*
/// `getCompilationInfo()` reports no error for. A bare vertex entry that writes a
/// clip-space position is the smallest such thing SwiftShader will take —
/// smaller than a fragment shader, which would need a colour target to be worth
/// anything, and unambiguously non-empty, unlike `""` (which is also valid but
/// says nothing about whether a compiler ran).
pub const PROBE_SHADER_MODULE_WGSL: &str =
    "@vertex fn main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }";
/// The descriptor [`shim::__crcbl_web_gpu_probe_shader_module`](crate::probe::shim::__crcbl_web_gpu_probe_shader_module) asks with.
///
/// A `const` rather than a function for [`PROBE_IMAGE_VIEW_DESC`](crate::probe::PROBE_IMAGE_VIEW_DESC)'s reason: there
/// is nothing for a caller to pass. **Only [`wgsl`](ShaderModuleDesc::wgsl) is
/// filled**, because a browser consumes only WGSL — the other three artifacts are
/// absent (`spirv` empty, `msl` `None`, `dxil` empty), which the seam's four
/// distinct absence conventions each spell differently and each cross verbatim.
/// A `GPUShaderModule` reports its `label`, so that is one piece of evidence; the
/// stronger piece is that compilation happened here, so the gate reads
/// `getCompilationInfo()` and holds it to no errors — see
/// `web/tools/browser-e2e.mjs`.
pub const PROBE_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu probe shader"),
    spirv: &[],
    wgsl: Some(PROBE_SHADER_MODULE_WGSL),
    msl: None,
    dxil: &[],
};
/// The pipeline layout [`shim::__crcbl_web_gpu_probe_pipeline_layout`](crate::probe::shim::__crcbl_web_gpu_probe_pipeline_layout) creates,
/// every time.
///
/// The same bits an eighth time, on [`PROBE_SHADER_MODULE`]'s terms: a handle
/// carries no kind, so a page filing eight kinds under one key would be a
/// replayer with one table where the crate docs require eight. Its bits are
/// [`PROBE_BIND_GROUP_LAYOUT`]'s too — and here the sharing is the *point*, as it
/// is for the image and its view: a pipeline layout and a bind-group layout are
/// alive at the same time and the pipeline layout **names** the bind-group
/// layout, so a replayer with one table would resolve the pipeline layout's own
/// id as the set it is built from.
pub const PROBE_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(1 << 32);
/// The bind-group layouts [`PROBE_PIPELINE_LAYOUT_DESC`] is built from.
///
/// One entry, [`PROBE_BIND_GROUP_LAYOUT`], which the pipeline-layout probe's
/// frame creates just before the pipeline layout — a pipeline layout names live
/// bind-group layouts, so they have to exist first. One is enough here: the
/// *order* of a longer list is pinned by the corpus, which carries a two-layout
/// pipeline layout; what this probe puts in front of a browser is a real
/// `createPipelineLayout` accepting a set it can resolve.
pub const PROBE_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_BIND_GROUP_LAYOUT];
/// The descriptor [`shim::__crcbl_web_gpu_probe_pipeline_layout`](crate::probe::shim::__crcbl_web_gpu_probe_pipeline_layout) asks with.
///
/// A `const` rather than a function for [`PROBE_IMAGE_VIEW_DESC`](crate::probe::PROBE_IMAGE_VIEW_DESC)'s reason: there
/// is nothing for a caller to pass. **A `GPUPipelineLayout` reports its `label`
/// and nothing else** — not its bind-group layouts, not its push-constant ranges
/// (it has none) — so this is [`PROBE_BIND_GROUP_LAYOUT_DESC`](crate::probe::PROBE_BIND_GROUP_LAYOUT_DESC)'s situation
/// exactly, and what a browser can be asked is the same two things: that the
/// object is an instance of this browser's own `GPUPipelineLayout`, and that the
/// device reported nothing about the descriptor afterwards.
///
/// **`push_constants` is `None`.** A `Some` is the "WebGPU cannot express it"
/// case the replayer refuses — WebGPU has no push constants at all — so a probe
/// naming one would be testing the refusal rather than the creation. The corpus
/// drives that refusal instead, through a pipeline layout the writer really
/// carries a `Some` on.
pub const PROBE_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu probe pipeline layout"),
    bind_group_layouts: &PROBE_PIPELINE_LAYOUT_BIND_GROUP_LAYOUTS,
    push_constants: None,
};
/// The compute pipeline [`shim::__crcbl_web_gpu_probe_compute_pipeline`](crate::probe::shim::__crcbl_web_gpu_probe_compute_pipeline) creates,
/// every time.
///
/// The same bits a ninth time, on [`PROBE_PIPELINE_LAYOUT`]'s terms: a handle
/// carries no kind, so a page filing nine kinds under one key would be a replayer
/// with one table where the crate docs require nine. Its bits are
/// [`PROBE_SHADER_MODULE`]'s and [`PROBE_PIPELINE_LAYOUT`]'s too — and here the
/// sharing is the *point*: the pipeline resolves those two ids into two
/// *different* tables in the same frame, so a replayer with one table would
/// resolve the pipeline's own id as its layout or its module.
pub const PROBE_COMPUTE_PIPELINE: ComputePipelineHandle = probe_handle(1 << 32);
/// A trivial compute entry point — valid WGSL a software adapter compiles into a
/// real compute pipeline.
///
/// **`@workgroup_size(1)`, and that is where the real workgroup size lives.**
/// WebGPU reads the size from this attribute, not from the descriptor —
/// `GPUComputePipelineDescriptor` has no member for it — so a pipeline built from
/// this module launches `1×1×1` whatever
/// [`ComputePipelineDesc::workgroup_size`](crcbl_hal::ComputePipelineDesc::workgroup_size)
/// says. The empty body is the smallest thing SwiftShader accepts as a compute
/// stage; `fn main` is the entry point [`PROBE_COMPUTE_PIPELINE_DESC`] names.
pub const PROBE_COMPUTE_PIPELINE_WGSL: &str = "@compute @workgroup_size(1) fn main() {}";
/// The compute shader module the pipeline probe's frame creates just before the
/// pipeline.
///
/// **Its own descriptor rather than [`PROBE_SHADER_MODULE_DESC`]**, because that
/// one carries a *vertex* entry point and a compute pipeline needs a compute one.
/// WGSL alone, on [`PROBE_SHADER_MODULE_DESC`]'s terms: a browser consumes only
/// WGSL, so the other three artifacts are absent. It is filed at
/// [`PROBE_SHADER_MODULE`] — the shader-module table, one of the two the pipeline
/// then resolves against.
pub const PROBE_COMPUTE_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu probe compute shader"),
    spirv: &[],
    wgsl: Some(PROBE_COMPUTE_PIPELINE_WGSL),
    msl: None,
    dxil: &[],
};
/// The pipeline layout the compute pipeline probe's frame creates just before the
/// pipeline.
///
/// **Empty, unlike [`PROBE_PIPELINE_LAYOUT_DESC`]** — no bind-group layouts, no
/// push constants — so the frame need not build a bind-group layout first: the
/// compute shader binds nothing, and an empty pipeline layout is what a shader
/// with no `@group` declarations wants. It is filed at [`PROBE_PIPELINE_LAYOUT`],
/// the other of the two tables the pipeline resolves against.
pub const PROBE_COMPUTE_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu probe compute pipeline layout"),
    bind_group_layouts: &[],
    push_constants: None,
};
/// The descriptor [`shim::__crcbl_web_gpu_probe_compute_pipeline`](crate::probe::shim::__crcbl_web_gpu_probe_compute_pipeline) asks with.
///
/// A `const` rather than a function for [`PROBE_IMAGE_VIEW_DESC`](crate::probe::PROBE_IMAGE_VIEW_DESC)'s reason: there
/// is nothing for a caller to pass. **A `GPUComputePipeline` reports its `label`,
/// and — unlike a sampler or a layout — one thing more the gate can reach:
/// `getBindGroupLayout(0)`**, which only a genuinely-built pipeline answers,
/// because it is where the shader and the layout are bound together. So beyond
/// `instanceof GPUComputePipeline` the gate has that call and the device's silent
/// error queue.
///
/// **`layout` is [`PROBE_PIPELINE_LAYOUT`] and `compute.module` is
/// [`PROBE_SHADER_MODULE`]** — the two ids the pipeline resolves into two
/// different tables, filed by the two creations the frame records first.
/// `entry_point` is `"main"`, the entry [`PROBE_COMPUTE_PIPELINE_WGSL`] declares.
///
/// **`workgroup_size` is `[1, 1, 1]`, matching the module's
/// `@workgroup_size(1)`.** The replayer drops the field — WebGPU reads the real
/// value from the module — so the corpus carries the non-uniform case where a
/// transposition is visible; here it is chosen to agree with the shader so the
/// pipeline the browser builds is the one the descriptor describes.
pub const PROBE_COMPUTE_PIPELINE_DESC: ComputePipelineDesc<'static> = ComputePipelineDesc {
    label: Some("crcbl-webgpu probe compute pipeline"),
    layout: PROBE_PIPELINE_LAYOUT,
    compute: ShaderEntry {
        module: PROBE_SHADER_MODULE,
        entry_point: "main",
    },
    workgroup_size: [1, 1, 1],
};
/// The graphics pipeline [`shim::__crcbl_web_gpu_probe_graphics_pipeline`](crate::probe::shim::__crcbl_web_gpu_probe_graphics_pipeline)
/// creates, every time.
///
/// The same bits a tenth time, on [`PROBE_COMPUTE_PIPELINE`]'s terms: a handle
/// carries no kind, so a page filing ten kinds under one key would be a replayer
/// with one table where the crate docs require ten. Its bits are
/// [`PROBE_SHADER_MODULE`]'s and [`PROBE_PIPELINE_LAYOUT`]'s too — and, as for the
/// compute pipeline, the sharing is the *point*: the pipeline resolves those two
/// into two different tables in the same frame, and the module twice more (once
/// for the vertex stage, once for the fragment), so a replayer with one table
/// would resolve the pipeline's own id as its layout or one of its stages.
pub const PROBE_GRAPHICS_PIPELINE: GraphicsPipelineHandle = probe_handle(1 << 32);
/// A trivial vertex-plus-fragment WGSL module — valid WGSL a software adapter
/// compiles into a real render pipeline.
///
/// **One module with both entry points**, rather than two: it is the smaller
/// thing SwiftShader accepts and still exercises the two-lookup path the replayer
/// takes, since the pipeline names this same module for its vertex stage and its
/// fragment stage. The vertex entry writes a fixed clip-space position and the
/// fragment entry a fixed colour at location 0 — the smallest pair that builds a
/// pipeline with a colour target, and unambiguously non-empty. `vsMain` and
/// `fsMain` are the entry points [`PROBE_GRAPHICS_PIPELINE_DESC`] names.
pub const PROBE_GRAPHICS_PIPELINE_WGSL: &str = concat!(
    "@vertex fn vsMain() -> @builtin(position) vec4<f32> ",
    "{ return vec4<f32>(0.0, 0.0, 0.0, 1.0); } ",
    "@fragment fn fsMain() -> @location(0) vec4<f32> ",
    "{ return vec4<f32>(1.0, 1.0, 1.0, 1.0); }"
);
/// The shader module the graphics-pipeline probe's frame creates just before the
/// pipeline.
///
/// **Its own descriptor rather than [`PROBE_SHADER_MODULE_DESC`]**, because that
/// one carries a vertex entry alone and a raster pipeline needs a fragment entry
/// too. WGSL alone, on [`PROBE_SHADER_MODULE_DESC`]'s terms: a browser consumes
/// only WGSL, so the other three artifacts are absent. It is filed at
/// [`PROBE_SHADER_MODULE`] — the shader-module table, which the pipeline then
/// resolves against for both stages.
pub const PROBE_GRAPHICS_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu probe raster shader"),
    spirv: &[],
    wgsl: Some(PROBE_GRAPHICS_PIPELINE_WGSL),
    msl: None,
    dxil: &[],
};
/// The pipeline layout the graphics-pipeline probe's frame creates just before
/// the pipeline.
///
/// **Empty**, like [`PROBE_COMPUTE_PIPELINE_LAYOUT_DESC`] — no bind-group
/// layouts, no push constants — because the shaders bind nothing, and an empty
/// pipeline layout is what a shader with no `@group` declarations wants. It is
/// filed at [`PROBE_PIPELINE_LAYOUT`], one of the two tables the pipeline resolves
/// against.
pub const PROBE_GRAPHICS_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu probe raster pipeline layout"),
    bind_group_layouts: &[],
    push_constants: None,
};
/// The one colour target [`PROBE_GRAPHICS_PIPELINE_DESC`] writes to.
///
/// [`Format::Rgba8Unorm`] because it is core WebGPU, which is what makes the
/// pipeline buildable on the software adapter the browser gate uses. A `Some`
/// blend rather than opaque, so the `GPUBlendState` mapping — six factors and two
/// ops across two components — is exercised at a real `createRenderPipeline`
/// rather than only in the corpus. [`BlendState::alpha`] is a mode `Rgba8Unorm`
/// can blend.
pub const PROBE_GRAPHICS_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: Some(BlendState::alpha()),
    write_mask: ColorWrites::ALL,
}];
/// The descriptor [`shim::__crcbl_web_gpu_probe_graphics_pipeline`](crate::probe::shim::__crcbl_web_gpu_probe_graphics_pipeline) asks with.
///
/// A `const` rather than a function for [`PROBE_IMAGE_VIEW_DESC`](crate::probe::PROBE_IMAGE_VIEW_DESC)'s reason: there
/// is nothing for a caller to pass. **A `GPURenderPipeline` reports its `label`,
/// and — like a compute pipeline — `getBindGroupLayout(0)`**, which only a
/// genuinely-built pipeline answers, because it is where the shaders and the
/// layout are bound together. So beyond `instanceof GPURenderPipeline` the gate
/// has that call and the device's silent error queue.
///
/// **Genuinely rich, not the minimum.** `layout` is the empty
/// [`PROBE_PIPELINE_LAYOUT`]; `vertex` and `fragment` both name
/// [`PROBE_SHADER_MODULE`] with the two entry points its WGSL declares — the
/// fragment present, so this is not a depth-only pass. The primitive is a plain
/// [`PrimitiveTopology::TriangleList`] with counter-clockwise winding and no
/// culling so it builds; the depth-stencil is the engine's own reversed-Z default
/// ([`Format::D32Float`], [`CompareOp::Greater`], writes on, no stencil), which
/// exercises `depthCompare`, `depthWriteEnabled` and the depth-format mapping;
/// and the one colour target carries a `Some` blend. The multisample is
/// single-sampled so no attachment needs to be multisampled for it to build.
///
/// **`depth_clamp` is `false`.** `true` maps to `unclippedDepth`, which is
/// feature-gated and would be refused on a device that did not enable
/// `depth-clip-control`; keeping it `false` builds, and the refusal is driven
/// through `web/tools/gpu-replay.mjs` instead.
pub const PROBE_GRAPHICS_PIPELINE_DESC: GraphicsPipelineDesc<'static> = GraphicsPipelineDesc {
    label: Some("crcbl-webgpu probe raster pipeline"),
    layout: PROBE_PIPELINE_LAYOUT,
    vertex: ShaderEntry {
        module: PROBE_SHADER_MODULE,
        entry_point: "vsMain",
    },
    fragment: Some(ShaderEntry {
        module: PROBE_SHADER_MODULE,
        entry_point: "fsMain",
    }),
    primitive: PrimitiveState {
        topology: PrimitiveTopology::TriangleList,
        front_face: FrontFace::Ccw,
        cull_mode: CullMode::None,
        polygon_mode: PolygonMode::Fill,
        depth_clamp: false,
    },
    depth_stencil: Some(DepthStencilState {
        format: Format::D32Float,
        depth_write: true,
        depth_compare: CompareOp::Greater,
        stencil: None,
        bias: DepthBias {
            constant: 0,
            slope_scale: 0.0,
            clamp: 0.0,
        },
    }),
    multisample: MultisampleState {
        samples: 1,
        alpha_to_coverage: false,
    },
    color_targets: &PROBE_GRAPHICS_COLOR_TARGETS,
};

impl Probe {
    /// Encode one [`CreateShaderModule`](crate::Command::CreateShaderModule)
    /// against [`PROBE_SHADER_MODULE`], with [`PROBE_SHADER_MODULE_DESC`].
    ///
    /// [`request_sampler`](Self::request_sampler)'s twin in every structural
    /// respect — a device method, so it refuses until a device has opened; no wait
    /// registered, because nothing answers a creation; no arguments, because the
    /// descriptor is fixed. What differs is what a browser can be asked about the
    /// result: a `GPUShaderModule` is where *compilation* happens, so the gate
    /// reads `getCompilationInfo()` off it — evidence a stub cannot fake and a
    /// clamp or a filter cannot stand in for. `crcbl.gpu.replayer.shaderModules`
    /// is the table the module lands in.
    pub(super) fn request_shader_module(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| {
                stream.create_shader_module(PROBE_SHADER_MODULE, &PROBE_SHADER_MODULE_DESC)
            })
            .is_some()
    }
    /// Encode one [`CreatePipelineLayout`](crate::Command::CreatePipelineLayout)
    /// against [`PROBE_PIPELINE_LAYOUT`], built from a bind-group layout the same
    /// frame creates.
    ///
    /// **Two commands in one frame**, like the bind group: a pipeline layout
    /// names a live bind-group layout, so this records the layout
    /// ([`PROBE_BIND_GROUP_LAYOUT_DESC`]) and then the pipeline layout — one
    /// export, because a creation is answered by nothing and there is no reply to
    /// poll for at either step.
    ///
    /// [`request_sampler`](Self::request_sampler)'s ordering rule and wait rule
    /// both apply — `create_pipeline_layout` is a device method, so it refuses
    /// until a device has opened, and nothing answers a creation.
    ///
    /// **It cannot check that its bind-group layout will resolve, and does not
    /// pretend to**: the layout lives in the page's replayer and nothing here
    /// holds one. A pipeline layout naming a set the browser cannot resolve, or
    /// carrying push constants, is reported through `Device::take_error`, exactly
    /// as a bind group naming a missing resource is. `web/engine/gpu-replay.js`
    /// argues that where it is made.
    pub(super) fn request_pipeline_layout(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| {
                stream.create_bind_group_layout(
                    PROBE_BIND_GROUP_LAYOUT,
                    &PROBE_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_pipeline_layout(PROBE_PIPELINE_LAYOUT, &PROBE_PIPELINE_LAYOUT_DESC)
            })
            .is_some()
    }
    /// Encode one [`CreateComputePipeline`](crate::Command::CreateComputePipeline)
    /// against [`PROBE_COMPUTE_PIPELINE`], built from a shader module and a
    /// pipeline layout the same frame creates.
    ///
    /// **Three commands in one frame.** A compute pipeline names a live shader
    /// module and a live pipeline layout, so this records the compute shader
    /// ([`PROBE_COMPUTE_SHADER_MODULE_DESC`]) and the empty pipeline layout
    /// ([`PROBE_COMPUTE_PIPELINE_LAYOUT_DESC`]) before the pipeline — one export,
    /// because a creation is answered by nothing and there is no reply to poll for
    /// at any step.
    ///
    /// [`request_sampler`](Self::request_sampler)'s ordering rule and wait rule
    /// both apply — `create_compute_pipeline` is a device method, so it refuses
    /// until a device has opened, and nothing answers a creation.
    ///
    /// **It cannot check that its two handles will resolve, and does not pretend
    /// to**: the module and the layout live in the page's replayer and nothing
    /// here holds one. A pipeline naming a stale layout or module is reported
    /// through `Device::take_error`, exactly as a pipeline layout naming a stale
    /// set is. `web/engine/gpu-replay.js` argues that where it is made.
    pub(super) fn request_compute_pipeline(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| {
                stream.create_shader_module(PROBE_SHADER_MODULE, &PROBE_COMPUTE_SHADER_MODULE_DESC);
                stream.create_pipeline_layout(
                    PROBE_PIPELINE_LAYOUT,
                    &PROBE_COMPUTE_PIPELINE_LAYOUT_DESC,
                );
                stream.create_compute_pipeline(PROBE_COMPUTE_PIPELINE, &PROBE_COMPUTE_PIPELINE_DESC)
            })
            .is_some()
    }
    /// Encode one [`CreateGraphicsPipeline`](crate::Command::CreateGraphicsPipeline)
    /// against [`PROBE_GRAPHICS_PIPELINE`], built from a shader module and a
    /// pipeline layout the same frame creates.
    ///
    /// **Three commands in one frame**, like the compute pipeline. A raster
    /// pipeline names a live shader module and a live pipeline layout, so this
    /// records the shader ([`PROBE_GRAPHICS_SHADER_MODULE_DESC`], both entry
    /// points) and the empty pipeline layout
    /// ([`PROBE_GRAPHICS_PIPELINE_LAYOUT_DESC`]) before the pipeline — one export,
    /// because a creation is answered by nothing and there is no reply to poll for
    /// at any step.
    ///
    /// [`request_sampler`](Self::request_sampler)'s ordering rule and wait rule
    /// both apply — `create_graphics_pipeline` is a device method, so it refuses
    /// until a device has opened, and nothing answers a creation.
    ///
    /// **It cannot check that its handles will resolve, and does not pretend
    /// to**: the module and the layout live in the page's replayer and nothing
    /// here holds one. A pipeline naming a stale one, or a descriptor field WebGPU
    /// cannot express, is reported through `Device::take_error`, exactly as the
    /// compute pipeline's is. `web/engine/gpu-replay.js` argues that where it is
    /// made.
    pub(super) fn request_graphics_pipeline(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| {
                stream
                    .create_shader_module(PROBE_SHADER_MODULE, &PROBE_GRAPHICS_SHADER_MODULE_DESC);
                stream.create_pipeline_layout(
                    PROBE_PIPELINE_LAYOUT,
                    &PROBE_GRAPHICS_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_GRAPHICS_PIPELINE,
                    &PROBE_GRAPHICS_PIPELINE_DESC,
                )
            })
            .is_some()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Ask the page to make a shader module on the device it opened.
    ///
    /// `1` when one [`CreateShaderModule`](crate::Command::CreateShaderModule) is
    /// on the stream; `0` on [`__crcbl_web_gpu_probe_bind_group`](crate::probe::shim::__crcbl_web_gpu_probe_bind_group)'s three
    /// conditions.
    ///
    /// **No `state` beside it and no arguments either**, exactly as its neighbours
    /// have none — nothing answers a creation, and the descriptor is fixed in
    /// `crates/crcbl-webgpu/src/probe/pipelines.rs`. What is new is *why* this module is
    /// worth a group of its own: a shader module is where compilation happens, so
    /// beyond `instanceof GPUShaderModule` the gate reads `getCompilationInfo()`
    /// off the object and holds it to no errors for the known-good WGSL
    /// [`PROBE_SHADER_MODULE_DESC`](super::PROBE_SHADER_MODULE_DESC) carries.
    /// `crcbl.gpu.replayer.shaderModules` is the table the `GPUShaderModule` lands
    /// in.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_shader_module() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_shader_module()),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a pipeline layout on the device it opened.
    ///
    /// `1` when the frame — a bind-group layout and the
    /// [`CreatePipelineLayout`](crate::Command::CreatePipelineLayout) built from
    /// it — is on the stream; `0` on
    /// [`__crcbl_web_gpu_probe_shader_module`]'s three conditions.
    ///
    /// **No `state` beside it and no arguments either**, exactly as its
    /// neighbours have none and for the same two reasons: nothing answers a
    /// creation, and a `GPUPipelineLayout` reports its `label` and nothing else —
    /// not its bind-group layouts, not its push-constant ranges — so a number
    /// chosen by the page could not be read back off the object. The descriptor
    /// is fixed in `crates/crcbl-webgpu/src/probe/pipelines.rs`, with `push_constants:
    /// None` so it *builds* rather than being refused; the `Some` refusal is the
    /// corpus's to drive.
    ///
    /// **What is new is that this one export encodes a whole *frame*.** A
    /// pipeline layout names a live bind-group layout, so wasm records the layout
    /// before the pipeline layout — and the pipeline layout resolves that layout
    /// out of a table keyed by handle bits it shares with the pipeline layout's
    /// own id, which is what puts the set-index resolution in front of a real
    /// `createPipelineLayout`. `crcbl.gpu.replayer.pipelineLayouts` is the table
    /// the `GPUPipelineLayout` lands in.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_pipeline_layout() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_pipeline_layout()),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a compute pipeline on the device it opened.
    ///
    /// `1` when the frame — a compute shader module, an empty pipeline layout, and
    /// the [`CreateComputePipeline`](crate::Command::CreateComputePipeline) built
    /// from both — is on the stream; `0` on
    /// [`__crcbl_web_gpu_probe_pipeline_layout`]'s three conditions.
    ///
    /// **No `state` beside it and no arguments either**, exactly as its neighbours
    /// have none and for the same two reasons: nothing answers a creation, and a
    /// `GPUComputePipeline` reports its `label` and — unlike every object before it
    /// — `getBindGroupLayout(n)`, neither of which a page could have chosen. The
    /// descriptor is fixed in `crates/crcbl-webgpu/src/probe/pipelines.rs`.
    ///
    /// **What is new is that the pipeline resolves handles into two *different*
    /// tables.** It records a compute shader module and a pipeline layout before
    /// itself, then resolves one id out of the shader-module table and one out of
    /// the pipeline-layout table — the first command anywhere to do that, which is
    /// what puts it in front of a real `createComputePipeline`.
    /// `crcbl.gpu.replayer.computePipelines` is the table the `GPUComputePipeline`
    /// lands in.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_compute_pipeline() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_compute_pipeline()),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a render pipeline on the device it opened.
    ///
    /// `1` when the frame — a vertex-plus-fragment shader module, an empty
    /// pipeline layout, and the
    /// [`CreateGraphicsPipeline`](crate::Command::CreateGraphicsPipeline) built
    /// from both — is on the stream; `0` on
    /// [`__crcbl_web_gpu_probe_compute_pipeline`]'s three conditions.
    ///
    /// **No `state` beside it and no arguments either**, exactly as its neighbours
    /// have none and for the same two reasons: nothing answers a creation, and a
    /// `GPURenderPipeline` reports its `label` and — like a compute pipeline —
    /// `getBindGroupLayout(n)`, neither of which a page could have chosen. The
    /// descriptor is fixed in `crates/crcbl-webgpu/src/probe/pipelines.rs`.
    ///
    /// **It is the largest descriptor on the seam**, and the point of this export
    /// is to put its whole nested tree — the primitive state, the reversed-Z
    /// depth-stencil, the multisample state, and the blended colour target — in
    /// front of a real `createRenderPipeline`, where a stride wrong by a byte
    /// anywhere in it would build a different pipeline or none.
    /// `crcbl.gpu.replayer.graphicsPipelines` is the table the `GPURenderPipeline`
    /// lands in.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_graphics_pipeline() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_graphics_pipeline()),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
