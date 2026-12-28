//! Pipeline layouts, bind groups, and graphics/compute pipeline state.
//!
//! # No vertex input state
//!
//! [`GraphicsPipelineDesc`] has no vertex-buffer layout, and there is no
//! `bind_vertex_buffer`. **Vertex pulling is the only geometry path**: position
//! and attribute streams live in storage buffers and the vertex shader indexes
//! them (stage 2 §2.5, topic 03
//! §3.1). That is what makes a mesh three integers and lets 10 objects and
//! 10 000 objects record the same commands.
//!
//! Index buffers *do* exist ([`bind_index_buffer`](crate::CommandEncoder::bind_index_buffer)),
//! because the post-transform vertex cache is real hardware the shader cannot
//! reach.
//!
//! # Bindless-capable descriptors
//!
//! [`BindGroupLayoutEntry`] carries a `count` and [`BindingFlags`]. A backend
//! with [`Features::DESCRIPTOR_INDEXING`](crate::Features::DESCRIPTOR_INDEXING)
//! turns `count: u32::MAX` plus `VARIABLE_COUNT | PARTIALLY_BOUND |
//! UPDATE_AFTER_BIND` into a runtime-sized descriptor array; one without it sees
//! a fixed `count` and produces an ordinary texture array page. Same
//! declaration, both [`BindingModel`](crate::BindingModel)s — which is the point
//! of topic 03's "the lesser path is a constraint on data layout, not a separate
//! renderer".

mod bindings;
mod state;

pub use bindings::{
    BindGroupDesc,
    BindGroupEntry,
    BindGroupLayoutDesc,
    BindGroupLayoutEntry,
    BindingFlags,
    BindingKind,
    BindingResource,
    PORTABLE_STORAGE_BUFFERS_PER_STAGE,
    PipelineLayoutDesc,
    PushConstantRange,
    SampleType,
    check_binding_offset_alignment,
    check_dynamic_offsets,
    check_portable_storage_buffers,
};
pub use state::{
    BlendFactor,
    BlendOp,
    BlendState,
    ColorTargetState,
    ColorWrites,
    CompareOp,
    CullMode,
    DepthBias,
    DepthStencilState,
    FrontFace,
    MultisampleState,
    PolygonMode,
    PrimitiveState,
    PrimitiveTopology,
    StencilFaceState,
    StencilOp,
    StencilState,
    Viewport,
};

use crcbl_core::Handle;

use crate::{
    HalError,
    Limits,
    ShaderEntry,
};

/// Marker type for pipeline-layout handles. Uninhabited.
#[derive(Debug)]
pub enum PipelineLayout {}
/// Marker type for bind-group-layout handles. Uninhabited.
#[derive(Debug)]
pub enum BindGroupLayout {}
/// Marker type for bind-group handles. Uninhabited.
#[derive(Debug)]
pub enum BindGroup {}
/// Marker type for graphics-pipeline handles. Uninhabited.
#[derive(Debug)]
pub enum GraphicsPipeline {}
/// Marker type for compute-pipeline handles. Uninhabited.
#[derive(Debug)]
pub enum ComputePipeline {}

/// A pipeline layout.
pub type PipelineLayoutHandle = Handle<PipelineLayout>;
/// A bind-group (descriptor-set) layout.
pub type BindGroupLayoutHandle = Handle<BindGroupLayout>;
/// A bind group (descriptor set).
pub type BindGroupHandle = Handle<BindGroup>;
/// A graphics pipeline.
pub type GraphicsPipelineHandle = Handle<GraphicsPipeline>;
/// A compute pipeline.
pub type ComputePipelineHandle = Handle<ComputePipeline>;

// --- pipelines -------------------------------------------------------------

/// Creation parameters for a graphics pipeline.
///
/// Dynamic-rendering shaped: attachment *formats* are declared here, actual
/// attachments at [`begin_render_pass`](crate::CommandEncoder::begin_render_pass).
/// There is no render-pass or framebuffer object to keep compatible.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphicsPipelineDesc<'a> {
    /// Debug name; see [`BufferDesc::label`](crate::BufferDesc::label).
    pub label: Option<&'a str>,
    /// Resource layout.
    pub layout: PipelineLayoutHandle,
    /// Vertex stage. Reads geometry from storage buffers — see the module docs
    /// on vertex pulling.
    pub vertex: ShaderEntry<'a>,
    /// Fragment stage; `None` for a depth-only pass (shadow maps, prepass).
    pub fragment: Option<ShaderEntry<'a>>,
    /// Rasteriser state.
    pub primitive: PrimitiveState,
    /// Depth/stencil state; `None` for a pass with no depth attachment.
    /// Defaults to reversed-Z when present — see [`DepthStencilState`].
    pub depth_stencil: Option<DepthStencilState>,
    /// Multisampling state.
    pub multisample: MultisampleState,
    /// Colour attachment formats and blend state, in attachment order.
    pub color_targets: &'a [ColorTargetState],
}

/// Creation parameters for a **mesh** pipeline — the primary geometry path.
///
/// Topic 03 §3.5 makes mesh shading the geometry
/// path the engine reaches for first, with the indirect draws in
/// [`GeometryPath`](crate::GeometryPath) as what a device without
/// [`Features::MESH_SHADER`](crate::Features::MESH_SHADER) falls back to.
///
/// # Decision: a sibling descriptor, the *same* handle type
///
/// This is a separate descriptor from [`GraphicsPipelineDesc`] but it produces
/// a [`GraphicsPipelineHandle`], is bound with
/// [`bind_graphics_pipeline`](crate::CommandEncoder::bind_graphics_pipeline)
/// and destroyed with
/// [`destroy_graphics_pipeline`](crate::Device::destroy_graphics_pipeline).
/// Both halves of that were deliberate.
///
/// **A separate descriptor, because the field sets are disjoint where it
/// matters.** A mesh pipeline has no vertex stage, and the only honest way to
/// express that on [`GraphicsPipelineDesc`] would be to make
/// [`vertex`](GraphicsPipelineDesc::vertex) an `Option` and add `mesh` and
/// `task` beside it — three optional stage slots of which exactly two
/// combinations are legal, checked at run time, in a type every existing caller
/// would have to be edited for. There is also nothing for
/// [`PrimitiveState::topology`] to mean here: the topology is fixed by the mesh
/// shader's own `[outputtopology(…)]`, and there is no primitive assembly to
/// configure because there are no input primitives to assemble.
///
/// **The same handle, because on all three native APIs a mesh pipeline is the
/// same kind of object as a raster one.** Vulkan builds it with
/// `vkCreateGraphicsPipelines` and binds it at
/// `VK_PIPELINE_BIND_POINT_GRAPHICS`; D3D12 produces an `ID3D12PipelineState`
/// bound by `SetPipelineState`; Metal produces an `MTLRenderPipelineState` from
/// an `MTLMeshRenderPipelineDescriptor`. A distinct `MeshPipelineHandle` would
/// buy one thing — making "bind a raster pipeline, then
/// [`draw_mesh_tasks`](crate::CommandEncoder::draw_mesh_tasks)" a type error —
/// and this seam does not track that kind of pairing anywhere else either
/// ([`draw`](crate::CommandEncoder::draw) after binding nothing is equally
/// unchecked, and is left to the validation layer). It would cost a second
/// handle type, a second destroy, a second bind, and a second pool in every
/// backend, all aliasing one driver object.
///
/// # No vertex input, in a stronger sense than everywhere else
///
/// The module docs above say the seam has no vertex-buffer layout because
/// vertex pulling is the only geometry path. A mesh shader takes that further:
/// there is no vertex *stage*, no `SV_VertexID`, and no index buffer in play —
/// the mesh stage writes its vertices and its index triples into output arrays
/// and says how many of each it produced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshPipelineDesc<'a> {
    /// Debug name; see [`BufferDesc::label`](crate::BufferDesc::label).
    pub label: Option<&'a str>,
    /// Resource layout.
    pub layout: PipelineLayoutHandle,
    /// Task stage, if any. Runs first and chooses how many mesh workgroups to
    /// launch, which is where per-cluster culling will live (§3.5).
    ///
    /// Requires [`Features::TASK_SHADER`](crate::Features::TASK_SHADER) — a
    /// device may have the mesh stage without it, which is why the seam reports
    /// the two separately.
    pub task: Option<ShaderEntry<'a>>,
    /// Invocations per **task** workgroup — the same numbers the task stage's
    /// own `[numthreads(x, y, z)]` declares. Ignored when
    /// [`task`](Self::task) is `None`, and
    /// [`check_workgroup_sizes`](Self::check_workgroup_sizes) checks it only
    /// then.
    ///
    /// Here for [`mesh_workgroup_size`](Self::mesh_workgroup_size)'s reason.
    pub task_workgroup_size: [u32; 3],
    /// Mesh stage. Emits vertices and primitives; there is no vertex stage.
    pub mesh: ShaderEntry<'a>,
    /// Invocations per **mesh** workgroup — the same numbers the mesh stage's
    /// own `[numthreads(x, y, z)]` declares.
    ///
    /// # Why this is on the descriptor, exactly as it is for compute
    ///
    /// [`ComputePipelineDesc::workgroup_size`] gives the whole argument and it
    /// is the same one here, one stage along: SPIR-V, DXIL and WGSL bake the
    /// declared size into the module — `vkCmdDrawMeshTasksEXT` and
    /// `DispatchMesh` therefore take workgroup *counts* and nothing else —
    /// while **MSL has nowhere to declare it**. Slang's Metal target drops the
    /// `[numthreads(…)]` entirely: `msl/mesh_shader.metal` emits
    /// `[[mesh]] void meshMain(uint3 index [[thread_position_in_grid]], …)`
    /// with no thread count anywhere in the artifact, and
    /// `drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:`
    /// takes both sizes at the **call**. A Metal backend holding only a module
    /// and an entry point has no number to pass and cannot draw at all.
    ///
    /// So this is the second field of this seam `crcbl-mtl` is the reason for,
    /// and it carries the same obligation: **take it from the crate that owns
    /// the shader source rather than writing a literal**, because a value that
    /// disagrees with the `[numthreads(…)]` is invisible on the three backends
    /// that read the size out of the module and launches the wrong number of
    /// threads only on Metal.
    pub mesh_workgroup_size: [u32; 3],
    /// Fragment stage; `None` for a depth-only pass, as on
    /// [`GraphicsPipelineDesc`].
    pub fragment: Option<ShaderEntry<'a>>,
    /// Rasteriser state. [`PrimitiveState::topology`] is **ignored**: the mesh
    /// shader's `[outputtopology(…)]` decides it, and there is no input
    /// assembly. Everything else — winding, culling, fill mode, depth clamp —
    /// applies exactly as it does to a raster pipeline.
    pub primitive: PrimitiveState,
    /// Depth/stencil state; `None` for a pass with no depth attachment.
    pub depth_stencil: Option<DepthStencilState>,
    /// Multisampling state.
    pub multisample: MultisampleState,
    /// Colour attachment formats and blend state, in attachment order.
    pub color_targets: &'a [ColorTargetState],
}

/// Creation parameters for a compute pipeline.
///
/// # Why the workgroup size is here at all
///
/// SPIR-V, DXIL and WGSL each bake it into the module — `[numthreads(…)]` in
/// the Slang source becomes `OpExecutionMode … LocalSize`, a DXIL metadata
/// entry, and `@workgroup_size(…)` respectively — so Vulkan and D3D12 need no
/// such field. **Metal has nowhere to declare it.** MSL's `[[kernel]]` carries
/// no thread count, and `dispatchThreadgroups:threadsPerThreadgroup:` takes it
/// at the *call*, which means a Metal backend with only a module and an entry
/// point has no number to pass and cannot dispatch at all. Carrying it on the
/// descriptor is what makes the compute half of this seam expressible on every
/// backend rather than on three of the four.
///
/// The cost is a second place the number lives, and
/// [`workgroup_size`](Self::workgroup_size) says where to take it from so the
/// two cannot be written independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComputePipelineDesc<'a> {
    /// Debug name; see [`BufferDesc::label`](crate::BufferDesc::label).
    pub label: Option<&'a str>,
    /// Resource layout.
    pub layout: PipelineLayoutHandle,
    /// Compute stage.
    pub compute: ShaderEntry<'a>,
    /// Invocations per workgroup, in the three dimensions — the same numbers
    /// the shader's own `[numthreads(x, y, z)]` declares.
    ///
    /// **Take it from the crate that owns the shader source rather than
    /// writing a literal.** `crcbl-shaders` publishes a `WORKGROUP_SIZE` beside
    /// every compute shader it compiles, checked against the `[numthreads(…)]`
    /// in the `.slang` file by that module's own test, so
    /// `[crcbl_shaders::cull::WORKGROUP_SIZE, 1, 1]` is one number in one place.
    /// A hand-written value that disagrees with the shader is the failure this
    /// field introduces, and it is invisible on the backends that read the size
    /// out of the module: only Metal would launch the wrong number of threads.
    ///
    /// A backend that *can* see the declared size checks this against it and
    /// fails by name — `crcbl-vk` does, from the SPIR-V it is compiling.
    /// [`check_workgroup_size`](Self::check_workgroup_size) is the half every
    /// backend can perform.
    pub workgroup_size: [u32; 3],
}

impl MeshPipelineDesc<'_> {
    /// Checks [`mesh_workgroup_size`](Self::mesh_workgroup_size), and
    /// [`task_workgroup_size`](Self::task_workgroup_size) when there is a task
    /// stage to launch.
    ///
    /// **Takes no [`Limits`], unlike
    /// [`ComputePipelineDesc::check_workgroup_size`], because the seam models
    /// no mesh or task workgroup ceiling** — and borrowing the compute one
    /// would be wrong in both directions: Vulkan reports
    /// `maxTaskWorkGroupSize` and `maxMeshWorkGroupSize` separately from
    /// compute's, and D3D12 caps a mesh `[numthreads(…)]` product at 128
    /// whatever a compute one may be. So this is the half every backend can
    /// perform with nothing to consult, and the device's own ceiling stays the
    /// backend's to check where it can see one — `crcbl-mtl` does, against the
    /// `maxTotalThreadsPerObjectThreadgroup` and
    /// `maxTotalThreadsPerMeshThreadgroup` the built `MTLRenderPipelineState`
    /// reports, because on Metal exceeding it is a raise and a raise aborts the
    /// process.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`], naming the stage and the dimension.
    pub fn check_workgroup_sizes(&self) -> Result<(), HalError> {
        workgroup_invocations(self.mesh_workgroup_size, "mesh_workgroup_size")?;
        if self.task.is_some() {
            workgroup_invocations(self.task_workgroup_size, "task_workgroup_size")?;
        }
        Ok(())
    }
}

/// A declared workgroup size multiplied out, or why it describes no workgroup.
///
/// The half of a workgroup-size check that needs no device to make: a zero
/// extent runs nothing and no shader declares one, and a product that overflows
/// a `u32` is a number no API has a field for. `what` names the field, because
/// a mesh pipeline has two of them and the message has to say which.
fn workgroup_invocations(size: [u32; 3], what: &str) -> Result<u32, HalError> {
    for (axis, extent) in size.into_iter().enumerate() {
        if extent == 0 {
            return Err(HalError::InvalidDescriptor(format!(
                "{what} {size:?} is zero in dimension {axis}: a workgroup with no invocations runs \
                 nothing, and no shader declares one"
            )));
        }
    }
    size[0]
        .checked_mul(size[1])
        .and_then(|product| product.checked_mul(size[2]))
        .ok_or_else(|| {
            HalError::InvalidDescriptor(format!(
                "{what} {size:?} overflows a u32 when multiplied out"
            ))
        })
}

impl ComputePipelineDesc<'_> {
    /// Checks [`workgroup_size`](Self::workgroup_size) against what the device
    /// can actually launch.
    ///
    /// Every backend calls this, because none of them gets a usable diagnostic
    /// from below: Vulkan reports an over-large size as a VUID against
    /// `vkCreateComputePipelines` naming neither the number nor the dimension,
    /// and Metal raises an Objective-C exception at the dispatch — which aborts
    /// the process rather than returning an error at all.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`], naming the dimension and the limit it
    /// exceeded.
    pub fn check_workgroup_size(&self, limits: &Limits) -> Result<(), HalError> {
        let size = self.workgroup_size;
        // The zero and overflow halves are shared with
        // `MeshPipelineDesc::check_workgroup_sizes`; the per-axis ceiling below
        // is compute's own and has no mesh equivalent in `Limits`.
        let invocations = workgroup_invocations(size, "workgroup_size")?;
        for (axis, (extent, max)) in size
            .into_iter()
            .zip(limits.max_compute_workgroup_size)
            .enumerate()
        {
            if extent > max {
                return Err(HalError::InvalidDescriptor(format!(
                    "workgroup_size {size:?} exceeds this device's \
                     max_compute_workgroup_size {:?} in dimension {axis}",
                    limits.max_compute_workgroup_size
                )));
            }
        }
        if invocations > limits.max_compute_invocations_per_workgroup {
            return Err(HalError::InvalidDescriptor(format!(
                "workgroup_size {size:?} is {invocations} invocations, over this device's \
                 max_compute_invocations_per_workgroup {}",
                limits.max_compute_invocations_per_workgroup
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BackendKind,
        DeviceCaps,
        Features,
        Format,
        ImageViewType,
        ShaderStages,
        depth,
        resource::BufferHandle,
    };

    /// The locked decision from stage 2 (`docs/backends.md`). If this test
    /// fails, someone changed the depth convention — that invalidates every
    /// golden image in the repo, so it needs a deliberate re-bless, not a
    /// test edit.
    #[test]
    fn depth_defaults_are_reversed_z() {
        let state = DepthStencilState::default();
        assert_eq!(state.depth_compare, CompareOp::Greater);
        assert_eq!(state.format, Format::D32Float);
        assert!(state.depth_write);
        assert_eq!(CompareOp::default(), CompareOp::Greater);
    }

    #[test]
    fn equal_depth_pass_uses_greater_or_equal_with_writes_off() {
        let state = DepthStencilState::equal_depth_read_only(Format::D32Float);
        assert_eq!(state.depth_compare, CompareOp::GreaterOrEqual);
        assert!(!state.depth_write);
    }

    /// Reversed-Z lives in the projection matrix; the viewport depth range
    /// stays 0..1. See [`Viewport`] for why conflating them is a trap.
    #[test]
    fn viewport_depth_range_is_not_inverted() {
        let viewport = Viewport::from_size(1920, 1080);
        assert_eq!(viewport.depth_min, 0.0);
        assert_eq!(viewport.depth_max, 1.0);
        assert!(viewport.depth_min < viewport.depth_max);
        assert_eq!(Viewport::default().depth_min, 0.0);
    }

    /// The clear value and the compare op have to agree: with `Greater`, the
    /// cleared buffer must hold the *failing* extreme, or nothing draws.
    #[test]
    fn clear_depth_agrees_with_the_default_compare_op() {
        assert_eq!(depth::CLEAR, 0.0);
        assert_eq!(depth::NEAR, 1.0);
        let state = DepthStencilState::default();
        assert_eq!(state.depth_compare, CompareOp::Greater);
        const {
            assert!(
                depth::NEAR > depth::CLEAR,
                "geometry at the near plane must beat the cleared far value"
            );
        }
    }

    /// **The storage-buffer budget is per stage and summed across bind group
    /// layouts**, and going one over is refused.
    ///
    /// Falsified by the arms below rather than asserted: a layout at exactly the
    /// floor passes, the same layout with one more binding fails, and a 7+7
    /// *split* fails too — which is the whole point, because splitting is what
    /// an author reaches for first and it is what a device also refuses.
    #[test]
    fn a_pipeline_layout_over_the_portable_storage_budget_is_refused() {
        let storage = |binding: u32, visibility: ShaderStages| BindGroupLayoutEntry {
            binding,
            visibility,
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: 4,
            },
            count: 1,
            flags: BindingFlags::empty(),
        };
        let compute: Vec<BindGroupLayoutEntry> = (0..PORTABLE_STORAGE_BUFFERS_PER_STAGE)
            .map(|binding| storage(binding, ShaderStages::COMPUTE))
            .collect();
        let at_the_floor = BindGroupLayoutDesc {
            label: Some("at the floor"),
            entries: &compute,
        };
        check_portable_storage_buffers(at_the_floor.label, &[&at_the_floor])
            .expect("exactly the guaranteed number is legal");

        let mut over = compute.clone();
        over.push(storage(
            PORTABLE_STORAGE_BUFFERS_PER_STAGE,
            ShaderStages::COMPUTE,
        ));
        let over = BindGroupLayoutDesc {
            label: Some("one over"),
            entries: &over,
        };
        let error = check_portable_storage_buffers(over.label, &[&over]).expect_err("one over");
        assert!(error.to_string().contains("one over"), "{error}");
        assert!(error.to_string().contains("compute"), "{error}");

        // Split across two groups, which is what the limit does *not* forgive.
        let (first, second) = compute.split_at(4);
        let mut tail = second.to_vec();
        tail.push(storage(
            PORTABLE_STORAGE_BUFFERS_PER_STAGE,
            ShaderStages::COMPUTE,
        ));
        let first = BindGroupLayoutDesc {
            label: Some("split"),
            entries: first,
        };
        let second = BindGroupLayoutDesc {
            label: Some("split"),
            entries: &tail,
        };
        check_portable_storage_buffers(Some("split"), &[&first, &second])
            .expect_err("the limit sums over every bind group layout in the pipeline layout");

        // The graphics stages are counted apart from each other: eight in the
        // vertex stage and eight in the fragment stage is sixteen bindings and
        // still legal.
        let graphics: Vec<BindGroupLayoutEntry> = (0..PORTABLE_STORAGE_BUFFERS_PER_STAGE)
            .map(|binding| storage(binding, ShaderStages::VERTEX))
            .chain((0..PORTABLE_STORAGE_BUFFERS_PER_STAGE).map(|binding| {
                storage(
                    binding + PORTABLE_STORAGE_BUFFERS_PER_STAGE,
                    ShaderStages::FRAGMENT,
                )
            }))
            .collect();
        let graphics = BindGroupLayoutDesc {
            label: Some("both stages"),
            entries: &graphics,
        };
        check_portable_storage_buffers(graphics.label, &[&graphics])
            .expect("the budget is per stage");
    }

    /// A mesh-stage binding is not measured against a WebGPU limit, because no
    /// WebGPU device has a mesh stage — but one it *shares* with the fragment
    /// stage still counts there.
    #[test]
    fn the_mesh_stages_are_outside_the_webgpu_budget_and_the_fragment_stage_is_not() {
        let storage = |binding: u32, visibility: ShaderStages| BindGroupLayoutEntry {
            binding,
            visibility,
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: 4,
            },
            count: 1,
            flags: BindingFlags::empty(),
        };
        let mesh_only: Vec<BindGroupLayoutEntry> = (0..PORTABLE_STORAGE_BUFFERS_PER_STAGE * 2)
            .map(|binding| storage(binding, ShaderStages::MESH.union(ShaderStages::TASK)))
            .collect();
        let mesh_only = BindGroupLayoutDesc {
            label: Some("mesh path"),
            entries: &mesh_only,
        };
        check_portable_storage_buffers(mesh_only.label, &[&mesh_only])
            .expect("a mesh pipeline is never a WebGPU pipeline");

        let shared: Vec<BindGroupLayoutEntry> = (0..PORTABLE_STORAGE_BUFFERS_PER_STAGE + 1)
            .map(|binding| storage(binding, ShaderStages::MESH.union(ShaderStages::FRAGMENT)))
            .collect();
        let shared = BindGroupLayoutDesc {
            label: Some("shared with the fragment stage"),
            entries: &shared,
        };
        let error = check_portable_storage_buffers(shared.label, &[&shared])
            .expect_err("the fragment half is still a WebGPU stage");
        assert!(error.to_string().contains("fragment"), "{error}");
    }

    /// An array binding spends its whole length, so the bindless sentinel is
    /// refused — which is the truth about it rather than a technicality.
    #[test]
    fn an_array_of_storage_buffers_spends_its_whole_count() {
        let entries = [BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: 4,
            },
            count: PORTABLE_STORAGE_BUFFERS_PER_STAGE + 1,
            flags: BindingFlags::empty(),
        }];
        let desc = BindGroupLayoutDesc {
            label: Some("an array"),
            entries: &entries,
        };
        check_portable_storage_buffers(desc.label, &[&desc]).expect_err("nine descriptors");
    }

    #[test]
    fn blend_presets_differ_only_where_they_should() {
        let alpha = BlendState::alpha();
        let premul = BlendState::premultiplied();
        assert_eq!(alpha.color_src, BlendFactor::SrcAlpha);
        assert_eq!(premul.color_src, BlendFactor::One);
        assert_eq!(alpha.color_dst, premul.color_dst);
        assert_eq!(BlendState::additive().color_dst, BlendFactor::One);
    }

    #[test]
    fn color_writes_all_covers_four_channels() {
        assert_eq!(ColorWrites::ALL.bits().count_ones(), 4);
        assert!(ColorWrites::ALL.contains(ColorWrites::A));
    }

    #[test]
    fn opaque_target_has_no_blending() {
        let target = ColorTargetState::opaque(Format::Rgba16Float);
        assert!(target.blend.is_none());
        assert_eq!(target.write_mask, ColorWrites::ALL);
        assert!(target.format.is_hdr_capable(), "P1 renders to RGBA16F");
    }

    #[test]
    fn primitive_defaults_are_the_common_case() {
        let primitive = PrimitiveState::default();
        assert_eq!(primitive.topology, PrimitiveTopology::TriangleList);
        assert_eq!(primitive.polygon_mode, PolygonMode::Fill);
        assert_eq!(
            primitive.cull_mode,
            CullMode::None,
            "culling must be asked for: the default cannot know the winding of \
             imported geometry"
        );
    }

    /// A workgroup size no device could launch is refused, and the message
    /// names the dimension.
    ///
    /// **What turns it red.** Dropping the zero check — a `[0, 1, 1]` pipeline
    /// builds on every backend and dispatches nothing, which is exactly the
    /// silent no-op this field exists to make impossible. Comparing against the
    /// wrong axis, or against the total only — the `z` case passes its own
    /// dimension's limit and fails on the product, and the `x` case is the
    /// reverse. Accepting the size that satisfies both limits — the last case,
    /// which is what every real shader here looks like.
    #[test]
    fn a_workgroup_size_the_device_cannot_launch_is_refused_by_dimension() {
        let mut pool: crcbl_core::Pool<u8> = crcbl_core::Pool::new();
        let layout: PipelineLayoutHandle = pool.insert(0).cast();
        let module: crate::ShaderModuleHandle = pool.insert(0).cast();
        let desc = |workgroup_size| ComputePipelineDesc {
            label: Some("guard"),
            layout,
            compute: ShaderEntry {
                module,
                entry_point: "computeMain",
            },
            workgroup_size,
        };
        let limits = Limits::minimum();

        let zero = desc([0, 1, 1])
            .check_workgroup_size(&limits)
            .expect_err("a workgroup of no invocations");
        assert!(zero.to_string().contains("zero in dimension 0"), "{zero}");

        let wide = desc([limits.max_compute_workgroup_size[0] + 1, 1, 1])
            .check_workgroup_size(&limits)
            .expect_err("over the per-dimension limit");
        assert!(
            wide.to_string().contains("dimension 0"),
            "the dimension must be named: {wide}"
        );

        // Under every per-dimension limit and still too many threads, which is
        // the case a per-axis check alone would let through.
        let deep = [8, 8, limits.max_compute_workgroup_size[2]];
        assert!(
            deep.iter()
                .zip(limits.max_compute_workgroup_size)
                .all(|(extent, max)| *extent <= max),
            "this case must be legal on every axis or it proves nothing"
        );
        let total = desc(deep)
            .check_workgroup_size(&limits)
            .expect_err("over the invocation total");
        assert!(
            total.to_string().contains("invocations"),
            "the total must be named: {total}"
        );

        desc([64, 1, 1])
            .check_workgroup_size(&limits)
            .expect("the size every compute shader in this workspace declares");
    }

    fn caps(features: Features) -> DeviceCaps {
        DeviceCaps {
            features,
            limits: Limits::desktop(),
        }
    }

    fn binding(binding: u32, flags: BindingFlags, count: u32) -> BindGroupLayoutEntry {
        BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::VERTEX,
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: 4,
            },
            count,
            flags,
        }
    }

    fn check(entries: &[BindGroupLayoutEntry], caps: &DeviceCaps) -> Result<(), HalError> {
        BindGroupLayoutDesc {
            label: Some("guard"),
            entries,
        }
        .check_entries(caps, BackendKind::Null)
    }

    /// A legal layout passes — the half without which every rejection below is
    /// satisfied by a checker that refuses everything.
    ///
    /// The triangle's own layout is one read-only storage buffer with no flags,
    /// and it must be legal on **both** tiers: vertex pulling is not a Tier A
    /// feature, it is the engine's only geometry path.
    #[test]
    fn the_vertex_pulling_layout_is_legal_on_both_tiers() {
        let entries = [binding(0, BindingFlags::empty(), 1)];
        check(&entries, &caps(Features::GPU_DRIVEN)).expect("Tier A");
        check(&entries, &caps(Features::empty())).expect("Tier B too");

        // And the shape the bindless model is actually written in, on a device
        // that reports the feature.
        let bindless = [
            binding(0, BindingFlags::empty(), 1),
            BindGroupLayoutEntry {
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                ..binding(
                    1,
                    BindingFlags::VARIABLE_COUNT
                        | BindingFlags::PARTIALLY_BOUND
                        | BindingFlags::UPDATE_AFTER_BIND,
                    u32::MAX,
                )
            },
        ];
        check(&bindless, &caps(Features::GPU_DRIVEN))
            .expect("u32::MAX is a request to clamp, not an over-large request");
    }

    /// A binding holding no descriptors is one no shader can index, and wgpu
    /// spells "no count" and "a count of one" the same way — so a zero would
    /// arrive there as an ordinary scalar binding.
    #[test]
    fn a_zero_count_is_refused_by_binding_number() {
        let error = check(
            &[binding(3, BindingFlags::empty(), 0)],
            &caps(Features::GPU_DRIVEN),
        )
        .expect_err("a binding holding nothing");
        assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
        let text = error.to_string();
        for expected in ["binding 3", "count 0"] {
            assert!(text.contains(expected), "{expected:?} missing from {text}");
        }
    }

    /// Two entries claiming one binding number is a caller bug, and which of
    /// the two wins is not something the seam decides.
    #[test]
    fn a_duplicated_binding_number_is_refused() {
        let entries = [
            binding(3, BindingFlags::empty(), 1),
            binding(3, BindingFlags::empty(), 1),
        ];
        let error = check(&entries, &caps(Features::GPU_DRIVEN)).expect_err("binding 3 twice");
        assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
        assert!(error.to_string().contains("twice"), "{error}");
    }

    /// The seam's rule, and the reason it exists: "a bindless array quietly
    /// downgraded to a fixed one reads garbage at index 4097".
    ///
    /// Every flag individually, because one standing for the others is a
    /// reading the loop would hide.
    #[test]
    fn a_device_without_descriptor_indexing_refuses_the_flags_rather_than_ignoring_them() {
        for flag in [
            BindingFlags::PARTIALLY_BOUND,
            BindingFlags::UPDATE_AFTER_BIND,
            BindingFlags::VARIABLE_COUNT,
        ] {
            assert!(!flag.is_empty(), "{flag:?} would prove nothing");
            let entries = [binding(0, flag, 4)];
            let error = check(&entries, &caps(Features::empty()))
                .expect_err("a device without the feature");
            assert!(
                matches!(error, HalError::Unsupported { backend, .. } if backend == BackendKind::Null),
                "{flag:?}: {error:?}"
            );
            check(&entries, &caps(Features::GPU_DRIVEN))
                .unwrap_or_else(|error| panic!("{flag:?} on a device reporting it: {error}"));
        }
    }

    /// A binding visible to a mesh stage is legal on a device that reports the
    /// stage and nowhere else. `GPU_DRIVEN` carries neither mesh flag, which is
    /// what makes the refusing half a real device rather than a contrived one.
    #[test]
    fn a_mesh_visible_binding_needs_the_matching_capability() {
        for (stage, feature) in [
            (ShaderStages::MESH, Features::MESH_SHADER),
            (ShaderStages::TASK, Features::TASK_SHADER),
        ] {
            let entries = [BindGroupLayoutEntry {
                visibility: stage,
                ..binding(0, BindingFlags::empty(), 1)
            }];
            let error = check(&entries, &caps(Features::GPU_DRIVEN))
                .expect_err("GPU_DRIVEN carries neither mesh flag");
            assert!(
                matches!(error, HalError::Unsupported { .. }),
                "{stage:?}: {error}"
            );
            check(&entries, &caps(Features::GPU_DRIVEN | feature))
                .unwrap_or_else(|error| panic!("{stage:?} on a device reporting it: {error}"));
        }
    }

    /// Both halves of the `VARIABLE_COUNT` rule, and each refusal says which
    /// half it is.
    ///
    /// **What turns it red.** Checking only "last in the slice" accepts the
    /// second case, which every driver refuses. Checking only "highest
    /// numbered" accepts the first, which leaves `entries.last()` pointing at
    /// the wrong entry in every backend that reads it that way. Checking
    /// neither accepts the layout the third case builds legally, so the passing
    /// half is what keeps the two apart.
    #[test]
    fn variable_count_must_be_both_last_and_highest_numbered() {
        let tier_a = caps(Features::GPU_DRIVEN);

        // Highest-numbered, but not last in the slice.
        let entries = [
            binding(7, BindingFlags::VARIABLE_COUNT, 8),
            binding(2, BindingFlags::empty(), 1),
        ];
        let error = check(&entries, &tier_a).expect_err("not the last entry");
        assert!(
            error.to_string().contains("not the last entry"),
            "the half that failed must be named: {error}"
        );

        // Last in the slice, but binding 2 sits below binding 7.
        let entries = [
            binding(7, BindingFlags::empty(), 1),
            binding(2, BindingFlags::VARIABLE_COUNT, 8),
        ];
        let error = check(&entries, &tier_a).expect_err("not the highest binding number");
        assert!(
            error
                .to_string()
                .contains("not the highest-numbered binding"),
            "the half that failed must be named: {error}"
        );

        // Both halves satisfied.
        let entries = [
            binding(2, BindingFlags::empty(), 1),
            binding(7, BindingFlags::VARIABLE_COUNT, 8),
        ];
        check(&entries, &tier_a).expect("last and highest");
    }

    /// The sentinel is exempt from the ceiling it is about to be clamped to;
    /// an explicit count above it is still a caller bug.
    ///
    /// **What turns it red.** Dropping the `u32::MAX` exemption — the sentinel
    /// is larger than any real device's ceiling, so the portable bindless
    /// declaration would be refused on every one of them. Dropping the ceiling
    /// check — an explicit over-large count reaches the driver as a VUID naming
    /// neither the binding nor the limit.
    #[test]
    fn the_count_ceiling_exempts_the_sentinel_and_nothing_else() {
        let tier_a = caps(Features::GPU_DRIVEN);
        let ceiling = tier_a.limits.max_bindless_descriptors;
        assert!(ceiling > 1, "a ceiling of {ceiling} would prove nothing");

        check(&[binding(0, BindingFlags::empty(), u32::MAX)], &tier_a)
            .expect("the sentinel is a request to clamp");
        check(&[binding(0, BindingFlags::empty(), ceiling)], &tier_a).expect("exactly the ceiling");

        let error = check(&[binding(0, BindingFlags::empty(), ceiling + 1)], &tier_a)
            .expect_err("one past the ceiling is not a sentinel");
        assert!(
            error.to_string().contains("max_bindless_descriptors"),
            "the limit must be named: {error}"
        );
    }

    /// The sentinel resolves to what the device can do, and never to zero.
    ///
    /// **What turns it red.** Resolving `u32::MAX` verbatim — which is what
    /// `crcbl-wgpu` did, and wgpu refused the layout outright. Clamping an
    /// ordinary count as well, which would silently shrink a fixed array.
    /// Dropping the floor of one, which turns the sentinel into a zero-length
    /// array on a device reporting no bindless descriptors at all.
    #[test]
    fn the_sentinel_resolves_to_the_devices_own_ceiling() {
        let desktop = Limits::desktop();
        assert!(desktop.max_bindless_descriptors > 1);
        assert_eq!(
            binding(0, BindingFlags::VARIABLE_COUNT, u32::MAX).resolved_count(&desktop),
            desktop.max_bindless_descriptors
        );
        assert_eq!(
            binding(0, BindingFlags::empty(), 16).resolved_count(&desktop),
            16,
            "an explicit count is left alone"
        );

        let minimum = Limits::minimum();
        assert_eq!(minimum.max_bindless_descriptors, 0);
        assert_eq!(
            binding(0, BindingFlags::empty(), u32::MAX).resolved_count(&minimum),
            1,
            "a device with no bindless ceiling still owes a creatable binding"
        );
    }

    /// A dynamic-offset slot of one kind, for the two checks below.
    fn dynamic_slot(binding: u32, uniform: bool) -> BindGroupLayoutEntry {
        BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::ALL,
            kind: if uniform {
                BindingKind::UniformBuffer { dynamic: true }
            } else {
                BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: true,
                    stride: 4,
                }
            },
            count: 1,
            flags: BindingFlags::empty(),
        }
    }

    /// The two [`Limits`] fields that are an alignment rather than a ceiling.
    /// A misaligned binding offset used to reach the driver as a VU violation
    /// naming a descriptor type instead of an `InvalidDescriptor` naming the
    /// binding.
    #[test]
    fn a_binding_offset_is_checked_against_its_own_kinds_alignment() {
        let limits = Limits::desktop();
        assert_eq!(limits.min_uniform_buffer_offset_alignment, 64);
        assert_eq!(limits.min_storage_buffer_offset_alignment, 16);
        let uniform = BindingKind::UniformBuffer { dynamic: false };
        let storage = BindingKind::StorageBuffer {
            read_only: true,
            dynamic: false,
            stride: 4,
        };

        // The accepting half: without it every rejection below is satisfied by
        // a check that refuses everything.
        check_binding_offset_alignment(&limits, uniform, 0, 128).expect("128 is a multiple of 64");
        check_binding_offset_alignment(&limits, storage, 1, 32).expect("32 is a multiple of 16");

        // 32 is a legal *storage* offset and an illegal uniform one, which is
        // exactly why one shared alignment would be wrong.
        let error = check_binding_offset_alignment(&limits, uniform, 0, 32)
            .expect_err("32 is not a multiple of 64");
        let text = error.to_string();
        assert!(text.contains("binding 0"), "{text}");
        assert!(text.contains("64-byte"), "{text}");

        let error = check_binding_offset_alignment(&limits, storage, 1, 8)
            .expect_err("8 is not a multiple of 16");
        assert!(error.to_string().contains("binding 1"), "{error}");
    }

    /// An image or sampler slot takes no offset, so it carries no rule — and a
    /// device reporting an alignment of 1 requires nothing of any slot. Both
    /// halves accept, which is what keeps the check from being one that
    /// refuses everything.
    #[test]
    fn an_alignment_of_one_and_a_slotless_kind_accept_every_offset() {
        let limits = Limits::desktop();
        let sampler = BindingKind::Sampler { comparison: false };
        check_binding_offset_alignment(&limits, sampler, 0, 3)
            .expect("a sampler slot takes no offset");

        let mut unaligned = limits;
        unaligned.min_uniform_buffer_offset_alignment = 1;
        unaligned.min_storage_buffer_offset_alignment = 1;
        for kind in [
            BindingKind::UniformBuffer { dynamic: false },
            BindingKind::StorageBuffer {
                read_only: false,
                dynamic: false,
                stride: 4,
            },
        ] {
            check_binding_offset_alignment(&unaligned, kind, 7, 3)
                .expect("an alignment of 1 accepts every offset");
        }
    }

    /// The bind-time half of the same rule: a dynamic offset is added to the
    /// descriptor's own offset, so it satisfies the same alignment.
    #[test]
    fn dynamic_offsets_are_checked_against_the_right_alignment() {
        let limits = Limits::desktop();
        let slots = [dynamic_slot(0, true), dynamic_slot(1, false)];

        check_dynamic_offsets(&limits, &slots, &[128, 32]).expect("both are aligned");

        let error = check_dynamic_offsets(&limits, &slots, &[32, 32])
            .expect_err("32 is not a multiple of 64");
        assert!(error.to_string().contains("binding 0"), "{error}");

        let error = check_dynamic_offsets(&limits, &slots, &[128, 8])
            .expect_err("8 is not a multiple of 16");
        assert!(error.to_string().contains("binding 1"), "{error}");

        let mut unaligned = limits;
        unaligned.min_uniform_buffer_offset_alignment = 1;
        unaligned.min_storage_buffer_offset_alignment = 1;
        check_dynamic_offsets(&unaligned, &slots, &[3, 7])
            .expect("an alignment of 1 accepts every offset");
    }

    /// A count mismatch is a caller bug too: `dynamic_offsets` is positional,
    /// so one too few silently shifts every later offset onto the wrong slot.
    #[test]
    fn the_offset_count_must_match_the_layouts_dynamic_bindings() {
        let limits = Limits::desktop();
        let slots = [dynamic_slot(0, true)];
        assert!(check_dynamic_offsets(&limits, &slots, &[]).is_err());
        assert!(check_dynamic_offsets(&limits, &slots, &[0, 0]).is_err());
        check_dynamic_offsets(&limits, &[], &[]).expect("no dynamic bindings, no offsets");
        check_dynamic_offsets(&limits, &slots, &[0]).expect("one binding, one aligned offset");
    }

    #[test]
    fn whole_buffer_binding_uses_the_sentinel() {
        let mut pool: crcbl_core::Pool<u8> = crcbl_core::Pool::new();
        let buffer: BufferHandle = pool.insert(0).cast();
        let BindingResource::Buffer { offset, size, .. } = BindingResource::whole_buffer(buffer)
        else {
            panic!("wrong variant");
        };
        assert_eq!(offset, 0);
        assert_eq!(size, BindingResource::WHOLE_BUFFER);
    }
}
