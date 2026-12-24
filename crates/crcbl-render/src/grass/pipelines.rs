//! Layouts and pipeline sets for the grass generation and raster passes.

use crcbl_hal::{
    BindGroupLayoutDesc, BindGroupLayoutEntry, BindGroupLayoutHandle, BindingFlags, BindingKind,
    ColorTargetState, CompareOp, ComputePipelineHandle, DepthBias, DepthStencilState, Device,
    Format, GraphicsPipelineDesc, GraphicsPipelineHandle, HalError, ImageViewType,
    MultisampleState, PipelineLayoutDesc, PipelineLayoutHandle, PrimitiveTopology, SampleType,
    ShaderEntry, ShaderModuleDesc, ShaderStages, check_portable_storage_buffers,
};
use crcbl_shaders::grass::{BLADE_STRIDE, INSTANCE_STRIDE, WORKGROUP_SIZE};
use crcbl_shaders::{GRASS, GRASS_GEN, Stage};

use crate::draw_gen::compute_pipeline_entry;
use crate::partial::Partial;

use super::{binding, gen_binding};

/// One draw pipeline of the `grass` pass: its vertex and fragment entry
/// points in `grass.slang`, and how its vertices assemble.
#[derive(Clone, Copy, Debug)]
pub struct Draw {
    entries: (&'static str, &'static str),
    topology: PrimitiveTopology,
}
impl Draw {
    const fn list(vertex: &'static str, fragment: &'static str) -> Self {
        Self {
            entries: (vertex, fragment),
            topology: PrimitiveTopology::TriangleList,
        }
    }

    const fn strip(vertex: &'static str, fragment: &'static str) -> Self {
        Self {
            entries: (vertex, fragment),
            topology: PrimitiveTopology::TriangleStrip,
        }
    }
}
/// The grass passes' layouts, created ahead of their pipelines so each
/// pipeline can be one member of somebody else's [`pipeline_batch`] — see
/// [`GrassPipelines`].
///
/// Handles only, and `Copy` so a batch's jobs can each take them: nothing here
/// owns them until [`GrassLayouts::finish`] hands them to the set.
///
/// [`pipeline_batch`]: crate::pipeline_batch
#[derive(Clone, Copy, Debug)]
pub struct GrassLayouts {
    pub(super) gen_layout: BindGroupLayoutHandle,
    pub(super) gen_pipeline_layout: PipelineLayoutHandle,
    pub(super) raster_layout: BindGroupLayoutHandle,
    pub(super) raster_pipeline_layout: PipelineLayoutHandle,
}
impl GrassLayouts {
    /// The draw pipelines, in the order [`finish`](Self::finish) takes them:
    /// the cards, then the shells and the fins, then the near and far mesh
    /// blades. **Strips** for a blade: it is a pair of vertices at each height
    /// and one at the tip, which is decision 3's fifteen and seven only as a
    /// strip.
    pub const DRAWS: [Draw; 5] = [
        Draw::list("vertexMain", "fragmentMain"),
        Draw::list("shellVertexMain", "shellFragmentMain"),
        Draw::list("finVertexMain", "shellFragmentMain"),
        Draw::strip("bladeNearVertexMain", "bladeFragmentMain"),
        Draw::strip("bladeFarVertexMain", "bladeFragmentMain"),
    ];

    /// Creates the generation layout and the raster one, each held in `made`
    /// — so the caller's guard releases them if anything after fails.
    ///
    /// # Errors
    ///
    /// [`HalError`] from either layout.
    pub fn new(device: &dyn Device, made: &mut Partial<'_>) -> Result<Self, HalError> {
        let compute = ShaderStages::COMPUTE;
        let gen_entries = [
            uniform(gen_binding::WIND, compute, false),
            sampled(gen_binding::WIND_DIRECTION, compute, SampleType::Float),
            sampled(gen_binding::WIND_INTENSITY, compute, SampleType::Float),
            sampler(gen_binding::WIND_SAMPLER, compute),
            uniform(gen_binding::PARAMS, compute, false),
            uniform(gen_binding::TILE, compute, true),
            storage(gen_binding::BLADES, compute, true, BLADE_STRIDE as u32),
            // `UnfilterableFloat`, which is what a WebGPU device reports for
            // `R32Float`: the field is read with `Load` and never sampled, so
            // there is no filter to want here — see `crate::grass::field`.
            BindGroupLayoutEntry {
                binding: gen_binding::GROUND,
                visibility: compute,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::UnfilterableFloat,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            sampled(gen_binding::COVER, compute, SampleType::Float),
            storage(
                gen_binding::INSTANCES,
                compute,
                false,
                INSTANCE_STRIDE as u32,
            ),
            storage(gen_binding::ARGS, compute, false, 4),
            storage(gen_binding::CELLS, compute, false, INSTANCE_STRIDE as u32),
        ];
        let gen_desc = BindGroupLayoutDesc {
            label: Some("grass generate"),
            entries: &gen_entries,
        };
        check_portable_storage_buffers(Some("grass generate"), &[&gen_desc])?;
        let gen_layout = made.add(device.create_bind_group_layout(&gen_desc)?);
        let gen_pipeline_layout = made.add(device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("grass generate"),
            bind_group_layouts: &[gen_layout],
            push_constants: None,
        })?);

        // **Every binding is visible to both stages**, on `crate::water`'s
        // terms: Slang's Metal backend materialises every global into every
        // entry point, and Metal's draw validation refuses a fragment function
        // missing a vertex-only buffer. The four storage buffers this puts in
        // the vertex stage stay inside the browser's limit, which
        // `check_portable_storage_buffers` below holds it to.
        let both = ShaderStages::VERTEX.union(ShaderStages::FRAGMENT);
        let raster_entries = [
            uniform(binding::FRAME, both, false),
            uniform(binding::PARAMS, both, false),
            uniform(binding::TILE, both, true),
            storage(binding::INSTANCES, both, true, INSTANCE_STRIDE as u32),
            storage(binding::BLADES, both, true, BLADE_STRIDE as u32),
            BindGroupLayoutEntry {
                binding: binding::CARD,
                visibility: both,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            sampler(binding::CARD_SAMPLER, both),
            sampled(binding::SHADOW_ATLAS, both, SampleType::Depth),
            BindGroupLayoutEntry {
                binding: binding::SHADOW_SAMPLER,
                visibility: both,
                kind: BindingKind::Sampler { comparison: true },
                count: 1,
                flags: BindingFlags::empty(),
            },
            storage(
                binding::LIGHTS,
                both,
                true,
                crcbl_shaders::light::LIGHT_STRIDE as u32,
            ),
            storage(binding::CLUSTER_LIGHTS, both, true, 4),
            uniform(binding::FIELD, both, false),
            storage(binding::CELLS, both, true, INSTANCE_STRIDE as u32),
            // `UnfilterableFloat` and read with `Load`, on the generation
            // layout's terms for the same image.
            BindGroupLayoutEntry {
                binding: binding::GROUND,
                visibility: both,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::UnfilterableFloat,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            uniform(binding::WIND, both, false),
            sampled(binding::WIND_DIRECTION, both, SampleType::Float),
            sampled(binding::WIND_INTENSITY, both, SampleType::Float),
            sampler(binding::WIND_SAMPLER, both),
        ];
        let raster_desc = BindGroupLayoutDesc {
            label: Some("grass"),
            entries: &raster_entries,
        };
        check_portable_storage_buffers(Some("grass"), &[&raster_desc])?;
        let raster_layout = made.add(device.create_bind_group_layout(&raster_desc)?);
        let raster_pipeline_layout =
            made.add(device.create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("grass"),
                bind_group_layouts: &[raster_layout],
                push_constants: None,
            })?);
        Ok(Self {
            gen_layout,
            gen_pipeline_layout,
            raster_layout,
            raster_pipeline_layout,
        })
    }

    /// The dispatch that zeroes each slot's draw arguments.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the module or the pipeline.
    pub fn clear(self, device: &dyn Device) -> Result<ComputePipelineHandle, HalError> {
        compute_pipeline_entry(
            device,
            "grass clear",
            &GRASS_GEN,
            "clearMain",
            self.gen_pipeline_layout,
            WORKGROUP_SIZE,
        )
    }

    /// The dispatch that places each tile's instances.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the module or the pipeline.
    pub fn generate(self, device: &dyn Device) -> Result<ComputePipelineHandle, HalError> {
        compute_pipeline_entry(
            device,
            "grass generate",
            &GRASS_GEN,
            "generateMain",
            self.gen_pipeline_layout,
            WORKGROUP_SIZE,
        )
    }

    /// One of [`DRAWS`](Self::DRAWS)' pipelines — each a compile on the order
    /// of the forward pass's on a cold driver cache, and none needs another.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the manifest lookup, the module or the pipeline.
    pub fn draw(self, device: &dyn Device, draw: Draw) -> Result<GraphicsPipelineHandle, HalError> {
        build_raster(
            device,
            self.raster_pipeline_layout,
            draw.entries,
            draw.topology,
        )
    }

    /// The whole set, out of these layouts, the dispatches and the draws
    /// in [`DRAWS`](Self::DRAWS)' order, which it owns from here.
    pub fn finish(
        self,
        clear: ComputePipelineHandle,
        generate: ComputePipelineHandle,
        draws: [GraphicsPipelineHandle; Self::DRAWS.len()],
    ) -> GrassPipelines {
        let [raster, shell, fin, blade_near, blade_far] = draws;
        GrassPipelines {
            layouts: self,
            clear,
            generate,
            raster,
            shell,
            fin,
            blade_near,
            blade_far,
        }
    }
}
/// The grass passes' layouts and pipelines: everything [`Grass`] owns that
/// names none of its samplers or buffers.
///
/// **Built apart from [`Grass::new`]** so its compiles can overlap each other
/// and the water passes': `View::build_content` compiles these as members of
/// one [`pipeline_batch`] with a body's, out of [`GrassLayouts`], and hands
/// the set to the view's grass passes.
///
/// [`Grass`]: super::Grass
/// [`Grass::new`]: super::Grass::new
/// [`pipeline_batch`]: crate::pipeline_batch
#[derive(Debug)]
pub struct GrassPipelines {
    pub(super) layouts: GrassLayouts,
    pub(super) clear: ComputePipelineHandle,
    pub(super) generate: ComputePipelineHandle,
    /// The cards, then the shells and the fins, then the near and far mesh
    /// blades — one pipeline each over one layout.
    pub(super) raster: GraphicsPipelineHandle,
    pub(super) shell: GraphicsPipelineHandle,
    pub(super) fin: GraphicsPipelineHandle,
    pub(super) blade_near: GraphicsPipelineHandle,
    pub(super) blade_far: GraphicsPipelineHandle,
}
impl GrassPipelines {
    /// Holds every handle in `made`, layouts first, so a constructor that
    /// takes the set releases it with whatever else it was building — after
    /// what it made later, since a guard releases in reverse.
    pub(super) fn hold(&self, made: &mut Partial<'_>) {
        let layouts = self.layouts;
        made.add(layouts.gen_layout);
        made.add(layouts.gen_pipeline_layout);
        made.add(self.clear);
        made.add(self.generate);
        made.add(layouts.raster_layout);
        made.add(layouts.raster_pipeline_layout);
        for pipeline in [
            self.raster,
            self.shell,
            self.fin,
            self.blade_near,
            self.blade_far,
        ] {
            made.add(pipeline);
        }
    }

    /// Releases everything, in dependency order. The device must be idle.
    pub fn destroy(self, device: &dyn Device) {
        device.destroy_graphics_pipeline(self.blade_far);
        device.destroy_graphics_pipeline(self.blade_near);
        device.destroy_graphics_pipeline(self.fin);
        device.destroy_graphics_pipeline(self.shell);
        device.destroy_graphics_pipeline(self.raster);
        device.destroy_pipeline_layout(self.layouts.raster_pipeline_layout);
        device.destroy_bind_group_layout(self.layouts.raster_layout);
        device.destroy_compute_pipeline(self.generate);
        device.destroy_compute_pipeline(self.clear);
        device.destroy_pipeline_layout(self.layouts.gen_pipeline_layout);
        device.destroy_bind_group_layout(self.layouts.gen_layout);
    }
}
/// One of the grass pass's pipelines — cards, shells, fins or a level of mesh
/// blades, by the vertex and fragment entry points named and assembled as
/// `topology`: no vertex stream, depth-tested and written under reversed-Z, one
/// opaque `Rgba16Float` target.
fn build_raster(
    device: &dyn Device,
    layout: PipelineLayoutHandle,
    (vertex, fragment): (&'static str, &'static str),
    topology: PrimitiveTopology,
) -> Result<GraphicsPipelineHandle, HalError> {
    // Resolved before the module exists, on `crate::water`'s terms, and by name:
    // `grass.slang` has more than one entry point per stage.
    let vertex = crate::forward::named_entry(&GRASS, vertex, Stage::Vertex)?;
    let fragment = crate::forward::named_entry(&GRASS, fragment, Stage::Fragment)?;
    let module = device.create_shader_module(&ShaderModuleDesc {
        label: Some(GRASS.source()),
        spirv: GRASS.spirv(),
        wgsl: GRASS.wgsl(),
        msl: GRASS.msl(),
        dxil: &GRASS.dxil_containers(),
    })?;
    let pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
        label: Some(vertex),
        layout,
        vertex: ShaderEntry {
            module,
            entry_point: vertex,
        },
        fragment: Some(ShaderEntry {
            module,
            entry_point: fragment,
        }),
        // **Nothing is culled**, and it is `crcbl_hal::CullMode`'s default
        // rather than a choice spelled here: a card is a flat quad seen from
        // both sides, and half a crossed pair faces away from any camera. A
        // shell is seen from below where the ground dips, and a fin and a mesh
        // blade from either side, so none of them has a back face either.
        primitive: crcbl_hal::PrimitiveState {
            topology,
            ..crcbl_hal::PrimitiveState::default()
        },
        depth_stencil: Some(DepthStencilState {
            format: crate::forward::SCENE_DEPTH_FORMAT,
            depth_write: true,
            depth_compare: CompareOp::Greater,
            stencil: None,
            bias: DepthBias::default(),
        }),
        multisample: MultisampleState::default(),
        color_targets: &[ColorTargetState::opaque(Format::Rgba16Float)],
    });
    device.destroy_shader_module(module);
    pipeline
}
/// A uniform-buffer layout entry.
const fn uniform(binding: u32, visibility: ShaderStages, dynamic: bool) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::UniformBuffer { dynamic },
        count: 1,
        flags: BindingFlags::empty(),
    }
}
/// A storage-buffer layout entry of `stride` bytes a row.
const fn storage(
    binding: u32,
    visibility: ShaderStages,
    read_only: bool,
    stride: u32,
) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::StorageBuffer {
            read_only,
            dynamic: false,
            stride,
        },
        count: 1,
        flags: BindingFlags::empty(),
    }
}
/// A 2D sampled-image layout entry.
const fn sampled(
    binding: u32,
    visibility: ShaderStages,
    sample_type: SampleType,
) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type,
        },
        count: 1,
        flags: BindingFlags::empty(),
    }
}
/// A filtering-sampler layout entry.
const fn sampler(binding: u32, visibility: ShaderStages) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::Sampler { comparison: false },
        count: 1,
        flags: BindingFlags::empty(),
    }
}
