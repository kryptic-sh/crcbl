//! Per-camera grass passes: uniform rings, cached bind groups and pass
//! recording.

use crcbl_hal::{
    BindGroupEntry, BindGroupHandle, BindGroupLayoutHandle, BindingResource, BufferDesc,
    BufferHandle, BufferUsage, ClearValue, Device, DrawIndirect, FilterMode, HalError,
    ImageViewHandle, LoadOp, MemoryLocation, ResourceState, SamplerAddressMode, SamplerDesc,
    SamplerHandle, StoreOp,
};
use crcbl_shaders::grass::{
    BLADE_FAR_DRAW, BLADE_NEAR_DRAW, CARD_DRAW, DRAW_ARGS_BYTES, FIN_DRAW, GEN_PARAMS_BYTES,
    GenParams, PARAMS_BYTES, Params, SHELL_DRAW, SLOT_ARGS_BYTES, TILE_BYTES, WORKGROUP_SIZE,
};
use crcbl_shaders::wind::{PARAMS_BYTES as WIND_PARAMS_BYTES, WindParams};

use crate::graph::{BufferId, ImageId, ImportedBuffer, RenderGraph};
use crate::partial::Partial;
use crate::ssao::cached_group;

use super::pipelines::GrassPipelines;
use super::{CELLS_PER_TILE, GrassFrame, TILE_STRIDE, binding, gen_binding};

/// The graph transients the grass pass reads and writes.
#[derive(Clone, Copy, Debug)]
pub struct GrassImages {
    /// The HDR frame the opaque pass left: drawn into, in place.
    pub color: ImageId,
    /// The scene depth: tested and written.
    pub depth: ImageId,
    /// The shadow atlas the frame's shadow pass drew.
    pub shadow_atlas: ImageId,
}
/// Everything else the three passes read, as handles other passes own.
#[derive(Clone, Copy, Debug)]
pub struct GrassInputs {
    /// This view's `FrameUniforms` slot — the forward pass's block.
    pub frame_block: BufferHandle,
    /// This frame's light rows and froxel lists, as the forward pass binds them.
    pub lights: BufferHandle,
    pub cluster_lights: BufferHandle,
    /// The froxel grid as the graph knows it, so the read is declared against
    /// the pass that wrote it.
    pub light_grid: BufferId,
    /// What the scene's field holds this frame.
    pub field: GrassFrame,
}
/// What the two generation dispatches bind, and the cache each keeps.
///
/// `Copy`, so both `execute` bodies take one of their own — the resources are
/// handles and the closures are the only readers.
#[derive(Clone, Copy)]
struct GenGroup {
    layout: BindGroupLayoutHandle,
    field: GrassFrame,
    gen_params: BufferHandle,
    wind_params: BufferHandle,
    wind_sampler: SamplerHandle,
}
impl GenGroup {
    /// The group, built or taken from `cached`.
    fn build(
        self,
        device: &dyn Device,
        named: &mut Option<Vec<BufferHandle>>,
        cached: &mut Option<(Vec<ImageViewHandle>, BindGroupHandle)>,
    ) -> Option<BindGroupHandle> {
        let field = self.field;
        // A replaced field is new buffers, and a group naming the old ones is
        // stale whatever its views say.
        let now = vec![
            field.instances,
            field.cells,
            field.args,
            field.blades,
            field.tiles,
        ];
        if named.as_ref() != Some(&now) {
            if let Some((_, stale)) = cached.take() {
                device.destroy_bind_group(stale);
            }
            *named = Some(now);
        }
        let buffer = |binding, buffer| BindGroupEntry {
            binding,
            array_index: 0,
            resource: BindingResource::whole_buffer(buffer),
        };
        let view = |binding, view| BindGroupEntry {
            binding,
            array_index: 0,
            resource: BindingResource::ImageView(view),
        };
        let entries = [
            buffer(gen_binding::WIND, self.wind_params),
            view(gen_binding::WIND_DIRECTION, field.wind_direction),
            view(gen_binding::WIND_INTENSITY, field.wind_intensity),
            BindGroupEntry {
                binding: gen_binding::WIND_SAMPLER,
                array_index: 0,
                resource: BindingResource::Sampler(self.wind_sampler),
            },
            buffer(gen_binding::PARAMS, self.gen_params),
            // **The bound range is one block, not the buffer**: a dynamic
            // offset is added to it, so a whole-buffer binding would let the
            // last tile's offset run past the end.
            BindGroupEntry {
                binding: gen_binding::TILE,
                array_index: 0,
                resource: BindingResource::Buffer {
                    buffer: field.tiles,
                    offset: 0,
                    size: TILE_BYTES as u64,
                },
            },
            buffer(gen_binding::BLADES, field.blades),
            view(gen_binding::GROUND, field.ground),
            view(gen_binding::COVER, field.cover),
            buffer(gen_binding::INSTANCES, field.instances),
            buffer(gen_binding::ARGS, field.args),
            buffer(gen_binding::CELLS, field.cells),
        ];
        cached_group(
            cached,
            device,
            &[
                (gen_binding::WIND_DIRECTION, field.wind_direction),
                (gen_binding::WIND_INTENSITY, field.wind_intensity),
                (gen_binding::GROUND, field.ground),
                (gen_binding::COVER, field.cover),
            ],
            "grass generate",
            self.layout,
            &entries,
        )
    }
}
/// A group, cached against the views it names and the buffers a replaced field
/// moves.
type RasterCache = (
    Option<Vec<BufferHandle>>,
    Option<(Vec<ImageViewHandle>, BindGroupHandle)>,
);
/// The graph resources the grass raster pass attaches and declares.
#[derive(Clone, Copy)]
struct RasterTargets {
    color: ImageId,
    depth: ImageId,
    shadow_atlas: ImageId,
    instances: BufferId,
    args: BufferId,
    light_grid: BufferId,
}
/// The handles the grass raster pass binds besides the field's own.
#[derive(Clone, Copy)]
struct RasterBindings {
    frame_block: BufferHandle,
    lights: BufferHandle,
    cluster_lights: BufferHandle,
    wind_params: BufferHandle,
    raster_params: BufferHandle,
    card_sampler: SamplerHandle,
    wind_sampler: SamplerHandle,
    shadow_sampler: SamplerHandle,
}
/// Everything one camera's grass passes own.
#[derive(Debug)]
pub struct Grass {
    /// The layouts and the pipelines, compiled ahead of the rings — see
    /// [`GrassPipelines`].
    pipelines: GrassPipelines,
    /// `[frame]`: `grass_gen.slang`'s own block.
    gen_params: Vec<BufferHandle>,
    /// `[frame]`: the wind's block, `crcbl_shaders::wind::WindParams`.
    wind_params: Vec<BufferHandle>,
    /// `[frame]`: `grass.slang`'s own block. A ring rather than one buffer
    /// beside the field, because its screen scale is **this view's** and a
    /// second view of the same field draws at another extent.
    raster_params: Vec<BufferHandle>,
    /// `[frame]`: the clearing dispatch's group — see [`Grass::add_passes`] for
    /// why there are two of one set.
    clear_groups: Vec<RasterCache>,
    /// `[frame]`: the generation dispatch's group.
    gen_groups: Vec<RasterCache>,
    /// `[frame]`: the raster group — see [`RasterCache`].
    raster_groups: Vec<RasterCache>,
    card_sampler: SamplerHandle,
    wind_sampler: SamplerHandle,
    shadow_sampler: SamplerHandle,
}
impl Grass {
    /// Passes [`Grass::add_passes`] adds to a frame that has a field.
    pub const PASSES: u32 = 3;

    /// Builds the two samplers and the three uniform rings against
    /// `pipelines`, which it owns from here.
    ///
    /// # Errors
    ///
    /// [`HalError`] from any seam call. A failure part-way through releases
    /// everything already created and `pipelines` with it, so the caller has
    /// nothing left to clean up — see [`crate::partial`].
    pub fn new(
        device: &dyn Device,
        pipelines: GrassPipelines,
        frames: usize,
        shadow_sampler: SamplerHandle,
    ) -> Result<Self, HalError> {
        let mut made = Partial::new(device);
        pipelines.hold(&mut made);
        let card_sampler = made.add(device.create_sampler(&SamplerDesc {
            label: Some("grass card"),
            // **Linear within a level, and the level is the shader's.**
            // `grass.slang`'s `grassCardLevel` picks a whole level per instance
            // and reads it with `SampleLevel`, so the mip filter below never
            // blends two of them — it is `Linear` because a level between two
            // whole ones would be read exactly if the shader ever asked for
            // one, and `Nearest` would then silently round it a second time.
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            mip_filter: FilterMode::Linear,
            address_mode: [SamplerAddressMode::ClampToEdge; 3],
            ..SamplerDesc::default()
        })?);
        let wind_sampler = made.add(device.create_sampler(&SamplerDesc {
            label: Some("wind layers"),
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            // The layers have no chain; `wind.slang` reads level zero.
            mip_filter: FilterMode::Nearest,
            // `repeat` on every axis — the addressing `crcbl_wind`'s wrapped
            // texel indices are the statement of.
            address_mode: [SamplerAddressMode::Repeat; 3],
            ..SamplerDesc::default()
        })?);

        let mut gen_params = Vec::with_capacity(frames);
        let mut wind_params = Vec::with_capacity(frames);
        let mut raster_params = Vec::with_capacity(frames);
        for _ in 0..frames {
            raster_params.push(made.add(device.create_buffer(&BufferDesc {
                label: Some("grass params"),
                size: PARAMS_BYTES as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            })?));
            gen_params.push(made.add(device.create_buffer(&BufferDesc {
                label: Some("grass generate params"),
                size: GEN_PARAMS_BYTES as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            })?));
            wind_params.push(made.add(device.create_buffer(&BufferDesc {
                label: Some("grass wind params"),
                size: WIND_PARAMS_BYTES as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            })?));
        }

        made.keep();
        Ok(Self {
            pipelines,
            gen_params,
            wind_params,
            raster_params,
            clear_groups: (0..frames).map(|_| (None, None)).collect(),
            gen_groups: (0..frames).map(|_| (None, None)).collect(),
            raster_groups: (0..frames).map(|_| (None, None)).collect(),
            card_sampler,
            wind_sampler,
            shadow_sampler,
        })
    }

    /// Writes `frame`'s three blocks.
    ///
    /// Written whether or not the frame has a field, on every other per-frame
    /// block in this crate's terms: a block written only on the frames that draw
    /// one is stale on the frame a caller first sets a field.
    ///
    /// # Errors
    ///
    /// [`HalError`] from a mapped write.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub fn begin_frame(
        &self,
        device: &dyn Device,
        frame: usize,
        generation: GenParams,
        wind: WindParams,
        raster: Params,
    ) -> Result<(), HalError> {
        device.write_buffer(self.gen_params[frame], 0, &generation.to_bytes())?;
        device.write_buffer(self.raster_params[frame], 0, &raster.to_bytes())?;
        device.write_buffer(self.wind_params[frame], 0, &wind.to_bytes())
    }

    /// Adds `grass-clear`, `grass-generate` and `grass`, in that order.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub fn add_passes<'a>(
        &'a mut self,
        graph: &mut RenderGraph<'a>,
        frame: usize,
        images: GrassImages,
        inputs: GrassInputs,
    ) {
        let GrassImages {
            color,
            depth,
            shadow_atlas,
        } = images;
        let GrassInputs {
            frame_block,
            lights,
            cluster_lights,
            light_grid,
            field,
        } = inputs;

        let mut imported = |label: &str, buffer| {
            graph.import_buffer(
                label,
                ImportedBuffer {
                    buffer,
                    initial: ResourceState::ShaderReadWrite,
                    final_state: ResourceState::ShaderReadWrite,
                },
            )
        };
        let instances_id = imported("grass-instances", field.instances);
        let args_id = imported("grass-draw-args", field.args);

        let slots = field.slots;
        let gen_params = self.gen_params[frame];
        let wind_params = self.wind_params[frame];
        let wind_sampler = self.wind_sampler;
        let group_of = GenGroup {
            layout: self.pipelines.layouts.gen_layout,
            field,
            gen_params,
            wind_params,
            wind_sampler,
        };
        // **One cache per pass, and they build the same descriptor set.** The
        // two dispatches bind one layout over one set of resources and differ in
        // a pipeline and a dynamic offset; they hold a cache each because two
        // `execute` bodies cannot share one mutable borrow, and the price of
        // that is one descriptor set per frame slot.
        add_clear_pass(
            graph,
            &mut self.clear_groups[frame],
            &self.pipelines,
            group_of,
            slots,
            args_id,
        );
        add_generate_pass(
            graph,
            &mut self.gen_groups[frame],
            &self.pipelines,
            group_of,
            slots,
            args_id,
            instances_id,
        );

        let targets = RasterTargets {
            color,
            depth,
            shadow_atlas,
            instances: instances_id,
            args: args_id,
            light_grid,
        };
        let bindings = RasterBindings {
            frame_block,
            lights,
            cluster_lights,
            wind_params,
            raster_params: self.raster_params[frame],
            card_sampler: self.card_sampler,
            wind_sampler: self.wind_sampler,
            shadow_sampler: self.shadow_sampler,
        };
        add_raster_pass(
            graph,
            &mut self.raster_groups[frame],
            &self.pipelines,
            targets,
            bindings,
            field,
        );
    }

    /// Releases everything, in dependency order. The device must be idle.
    pub fn destroy(self, device: &dyn Device) {
        for (_, group) in self
            .clear_groups
            .into_iter()
            .filter_map(|(_, cached)| cached)
            .chain(self.gen_groups.into_iter().filter_map(|(_, cached)| cached))
            .chain(
                self.raster_groups
                    .into_iter()
                    .filter_map(|(_, cached)| cached),
            )
        {
            device.destroy_bind_group(group);
        }
        self.pipelines.destroy(device);
        device.destroy_sampler(self.wind_sampler);
        device.destroy_sampler(self.card_sampler);
        for buffer in self
            .gen_params
            .into_iter()
            .chain(self.wind_params)
            .chain(self.raster_params)
        {
            device.destroy_buffer(buffer);
        }
    }
}

/// Records `grass-clear`: the dispatch that zeroes every slot's draw arguments.
fn add_clear_pass<'a>(
    graph: &mut RenderGraph<'a>,
    cached: &'a mut RasterCache,
    pipelines: &GrassPipelines,
    group_of: GenGroup,
    slots: u32,
    args_id: BufferId,
) {
    let clear_pipeline = pipelines.clear;
    let gen_pipeline_layout = pipelines.layouts.gen_pipeline_layout;
    let (named, group_cache) = &mut *cached;
    graph
        .add_compute_pass("grass-clear")
        .use_buffer(args_id, ResourceState::ShaderReadWrite)
        .execute(move |ctx| {
            let device = ctx.device();
            let Some(group) = group_of.build(device, named, group_cache) else {
                return;
            };
            let encoder = ctx.encoder();
            encoder.bind_compute_pipeline(clear_pipeline);
            encoder.bind_group(0, group, &[0], gen_pipeline_layout);
            encoder.dispatch(slots.div_ceil(WORKGROUP_SIZE), 1, 1);
        });
}

/// Records `grass-generate`: one dispatch per tile that fills the instance
/// list of each slot.
fn add_generate_pass<'a>(
    graph: &mut RenderGraph<'a>,
    cached: &'a mut RasterCache,
    pipelines: &GrassPipelines,
    group_of: GenGroup,
    slots: u32,
    args_id: BufferId,
    instances_id: BufferId,
) {
    let generate_pipeline = pipelines.generate;
    let gen_pipeline_layout = pipelines.layouts.gen_pipeline_layout;
    let (named, group_cache) = &mut *cached;
    graph
        .add_compute_pass("grass-generate")
        .use_buffer(args_id, ResourceState::ShaderReadWrite)
        .use_buffer(instances_id, ResourceState::ShaderReadWrite)
        .execute(move |ctx| {
            let device = ctx.device();
            let Some(group) = group_of.build(device, named, group_cache) else {
                return;
            };
            let encoder = ctx.encoder();
            encoder.bind_compute_pipeline(generate_pipeline);
            // One dispatch per tile — decision 1's cost, and the dynamic
            // offset is what tells the shader which tile it is.
            for slot in 0..slots {
                encoder.bind_group(0, group, &[slot * TILE_STRIDE], gen_pipeline_layout);
                encoder.dispatch(
                    (CELLS_PER_TILE * CELLS_PER_TILE).div_ceil(WORKGROUP_SIZE),
                    1,
                    1,
                );
            }
        });
}

/// Records `grass`: the raster pass that draws each slot's looks.
fn add_raster_pass<'a>(
    graph: &mut RenderGraph<'a>,
    cached: &'a mut RasterCache,
    pipelines: &GrassPipelines,
    targets: RasterTargets,
    bindings: RasterBindings,
    field: GrassFrame,
) {
    let RasterTargets {
        color,
        depth,
        shadow_atlas,
        instances: instances_id,
        args: args_id,
        light_grid,
    } = targets;
    let RasterBindings {
        frame_block,
        lights,
        cluster_lights,
        wind_params,
        raster_params,
        card_sampler,
        wind_sampler,
        shadow_sampler,
    } = bindings;
    let raster_pipeline = pipelines.raster;
    let shell_pipeline = pipelines.shell;
    let fin_pipeline = pipelines.fin;
    let blade_near_pipeline = pipelines.blade_near;
    let blade_far_pipeline = pipelines.blade_far;
    let raster_pipeline_layout = pipelines.layouts.raster_pipeline_layout;
    let raster_layout = pipelines.layouts.raster_layout;
    let slots = field.slots;
    let (named, group_cache) = &mut *cached;
    graph
        .add_render_pass("grass")
        // **Loaded**, like the water surface's attachment: the cards cover
        // some pixels and every other one has to stay what the frame drew.
        .color(color, LoadOp::Load, StoreOp::Store, ClearValue::default())
        // Loaded and stored **with writes on**: a card is opaque where its
        // cutout keeps it, so it stands in the depth buffer for the
        // background, the pyramid and the march that follow.
        .depth(depth, LoadOp::Load, StoreOp::Store, ClearValue::default())
        .read_image(shadow_atlas)
        .read_buffer(instances_id)
        .read_buffer(light_grid)
        .use_buffer(args_id, ResourceState::IndirectArgument)
        .execute(move |ctx| {
            let atlas_view = ctx.image_view(shadow_atlas);
            let device = ctx.device();
            let now = vec![
                field.instances,
                field.cells,
                field.blades,
                field.tiles,
                field.field_block,
                lights,
            ];
            if named.as_ref() != Some(&now) {
                if let Some((_, stale)) = group_cache.take() {
                    device.destroy_bind_group(stale);
                }
                *named = Some(now);
            }
            let buffer = |binding, buffer| BindGroupEntry {
                binding,
                array_index: 0,
                resource: BindingResource::whole_buffer(buffer),
            };
            let entries = [
                buffer(binding::FRAME, frame_block),
                buffer(binding::PARAMS, raster_params),
                BindGroupEntry {
                    binding: binding::TILE,
                    array_index: 0,
                    resource: BindingResource::Buffer {
                        buffer: field.tiles,
                        offset: 0,
                        size: TILE_BYTES as u64,
                    },
                },
                buffer(binding::INSTANCES, field.instances),
                buffer(binding::BLADES, field.blades),
                BindGroupEntry {
                    binding: binding::CARD,
                    array_index: 0,
                    resource: BindingResource::ImageView(field.card),
                },
                BindGroupEntry {
                    binding: binding::CARD_SAMPLER,
                    array_index: 0,
                    resource: BindingResource::Sampler(card_sampler),
                },
                BindGroupEntry {
                    binding: binding::SHADOW_ATLAS,
                    array_index: 0,
                    resource: BindingResource::ImageView(atlas_view),
                },
                BindGroupEntry {
                    binding: binding::SHADOW_SAMPLER,
                    array_index: 0,
                    resource: BindingResource::Sampler(shadow_sampler),
                },
                buffer(binding::LIGHTS, lights),
                buffer(binding::CLUSTER_LIGHTS, cluster_lights),
                buffer(binding::FIELD, field.field_block),
                buffer(binding::CELLS, field.cells),
                BindGroupEntry {
                    binding: binding::GROUND,
                    array_index: 0,
                    resource: BindingResource::ImageView(field.ground),
                },
                buffer(binding::WIND, wind_params),
                BindGroupEntry {
                    binding: binding::WIND_DIRECTION,
                    array_index: 0,
                    resource: BindingResource::ImageView(field.wind_direction),
                },
                BindGroupEntry {
                    binding: binding::WIND_INTENSITY,
                    array_index: 0,
                    resource: BindingResource::ImageView(field.wind_intensity),
                },
                BindGroupEntry {
                    binding: binding::WIND_SAMPLER,
                    array_index: 0,
                    resource: BindingResource::Sampler(wind_sampler),
                },
            ];
            let Some(group) = cached_group(
                group_cache,
                device,
                &[
                    (binding::CARD, field.card),
                    (binding::SHADOW_ATLAS, atlas_view),
                    (binding::GROUND, field.ground),
                    (binding::WIND_DIRECTION, field.wind_direction),
                    (binding::WIND_INTENSITY, field.wind_intensity),
                ],
                "grass",
                raster_layout,
                &entries,
            ) else {
                return;
            };
            let encoder = ctx.encoder();
            // One draw per slot and look, each reading the instance count its
            // own dispatch left — decision 1's fixed indirect slots, and an
            // empty one draws nothing because its count is the zero the
            // clear left. The shells, the fins and the blades are recorded
            // only for a field that draws them, so a card field's stream is
            // rung G1's.
            let looks = [
                Some((raster_pipeline, CARD_DRAW)),
                field.shells.then_some((shell_pipeline, SHELL_DRAW)),
                (field.shells && field.fins).then_some((fin_pipeline, FIN_DRAW)),
                field
                    .mesh_blades
                    .then_some((blade_near_pipeline, BLADE_NEAR_DRAW)),
                field
                    .mesh_blades
                    .then_some((blade_far_pipeline, BLADE_FAR_DRAW)),
            ];
            for (pipeline, draw) in looks.into_iter().flatten() {
                encoder.bind_graphics_pipeline(pipeline);
                for slot in 0..slots {
                    encoder.bind_group(0, group, &[slot * TILE_STRIDE], raster_pipeline_layout);
                    encoder.draw_indirect(&DrawIndirect {
                        args: field.args,
                        offset: u64::from(slot) * SLOT_ARGS_BYTES as u64
                            + u64::from(draw) * DRAW_ARGS_BYTES as u64,
                        draw_count: 1,
                        stride: DRAW_ARGS_BYTES as u32,
                    });
                }
            }
        });
}
