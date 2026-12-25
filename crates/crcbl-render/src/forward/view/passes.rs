//! Recording a view's cull and the frame's passes, and the values and
//! helpers they pass along.

use super::*;

/// What a [`ViewBackground::Transparent`] view's scene colour is cleared to.
const TRANSPARENT_CLEAR: [f32; 4] = [0.0; 4];

/// Where [`View::add_passes`] ends a view's frame, and the two extents it is
/// drawn between.
#[derive(Clone, Copy, Debug)]
pub(in crate::forward) struct ViewOutput {
    /// The image the frame ends in.
    pub(in crate::forward) target: ImageId,
    /// That image's extent.
    pub(in crate::forward) target_extent: (u32, u32),
    /// The internal extent the frame is drawn at — see
    /// [`ForwardRenderer::frame_extents`].
    pub(in crate::forward) extent: (u32, u32),
}

/// What [`View::add_cull`] recorded, for [`View::add_passes`] to draw from.
#[derive(Clone, Debug)]
pub(in crate::forward) struct ViewCull {
    /// The cull and draw-argument pair's outputs.
    pub(in crate::forward) generated: GeneratedDraws,
    /// The view's record of the cut, on the mesh path.
    pub(in crate::forward) selection: Option<BufferId>,
    /// The froxel grid the clustering pass filled.
    pub(in crate::forward) light_grid: BufferId,
    /// The farthest-depth pyramid a two-phase occlusion frame reads and
    /// rewrites, or `None` for a frame that culls in one phase.
    pub(in crate::forward) pyramid: Option<ViewPyramid>,
    /// Instances the cull tested, which the second phase tests again.
    pub(in crate::forward) instance_count: u32,
}

/// [`ViewCull::pyramid`]: the pyramid's levels as this frame's graph knows them,
/// and the cull's group naming them.
#[derive(Clone, Debug)]
pub(in crate::forward) struct ViewPyramid {
    pub(in crate::forward) levels: Vec<ImageId>,
    pub(in crate::forward) group: BindGroupHandle,
}

/// The tonemap's pipeline and what its group names besides the frame.
#[derive(Clone, Copy, Debug)]
pub(in crate::forward) struct TonemapPipeline {
    pub(in crate::forward) sampler: SamplerHandle,
    pub(in crate::forward) layout: BindGroupLayoutHandle,
    pub(in crate::forward) pipeline_layout: PipelineLayoutHandle,
    pub(in crate::forward) pipeline: GraphicsPipelineHandle,
}

/// What the frame's scene passes left in the graph, and the scene's own
/// handles, for every view's [`View::add_passes`] to read.
pub(in crate::forward) struct FramePasses {
    /// The frame-in-flight slot.
    pub(in crate::forward) slot: usize,
    pub(in crate::forward) emit: EmitTail,
    pub(in crate::forward) target_format: Format,
    /// How many occlusion blurs this frame runs — see
    /// `ForwardRenderer::frame_ssao_blurs`.
    pub(in crate::forward) ssao_blurs: u32,
    /// Whether the background pass draws.
    pub(in crate::forward) draws_sky: bool,
    /// What the frame's water draws, or `None` for a frame with none — see
    /// [`crate::water`].
    pub(in crate::forward) water: Option<WaterFrame>,
    /// What the frame's grass field holds, or `None` for a frame with none —
    /// see [`crate::grass`].
    pub(in crate::forward) grass: Option<crate::grass::GrassFrame>,
    /// The skinning dispatch's vertex pool, when the frame skins.
    pub(in crate::forward) skinned: Option<BufferId>,
    /// This frame's slot of the probe ring, as a handle and as the graph's id.
    pub(in crate::forward) probe_buffer: BufferHandle,
    pub(in crate::forward) probe_table: BufferId,
    /// The two 1×1 stand-ins a group names when an effect is off.
    pub(in crate::forward) occlusion_placeholder: ImageId,
    pub(in crate::forward) contact_placeholder: ImageId,
    /// The material pages, imported once for the frame.
    pub(in crate::forward) pages: MaterialPages,
    /// The atlas the shadow pass drew, or its import where it was cached.
    pub(in crate::forward) shadow_atlas: ImageId,
    /// The probe-visibility maps, or their placeholder.
    pub(in crate::forward) probe_visibility: ImageViewHandle,
    pub(in crate::forward) mesh_layout: BindGroupLayoutHandle,
    /// The wireframe twin pair, where a caller switched the view on.
    pub(in crate::forward) wireframe: Option<SidedPipelines>,
    /// The two passes' call lists, split by pipeline — see
    /// `ForwardRenderer::depth_partitions` and `ForwardRenderer::sided_partitions`.
    /// The same for every view: a bucket's offsets are a function of the bucket
    /// alone.
    pub(in crate::forward) prepass_partitions: Vec<BucketDraws>,
    pub(in crate::forward) color_partitions: Vec<BucketDraws>,
    pub(in crate::forward) tonemap: TonemapPipeline,
}

/// What both depth prepasses declare and do not write, as the graph knows it —
/// see [`declare_prepass_reads`].
#[derive(Clone, Copy, Debug)]
struct PrepassReads {
    shadow_atlas: ImageId,
    occlusion_placeholder: ImageId,
    pages: MaterialPages,
    probe_table: BufferId,
    skinned: Option<BufferId>,
    selection: Option<BufferId>,
    prepass_stats: BufferId,
}

fn declare_prepass_reads<'g, 'a>(
    pass: PassBuilder<'g, 'a>,
    reads: &PrepassReads,
    generated: &GeneratedDraws,
    emit: EmitTail,
) -> PassBuilder<'g, 'a> {
    let pass = pass
        // Both are in this pass's bind group and neither is sampled by
        // either depth-only pipeline — but a bound descriptor whose image is
        // in the wrong layout is what
        // `VUID-vkCmdDrawIndexedIndirectCount-imageLayout-00344` names, and
        // the other backends read whatever the last writer left behind.
        .read_image(reads.shadow_atlas)
        .read_image(reads.occlusion_placeholder)
        // And the page, which the **cutout** pipeline does sample: the alpha
        // it cuts against is a texel of it. Declared on every frame rather
        // than on the masked ones, because a declaration is also what lets
        // the graph order a copy into a page layer against this pass — see
        // `base_color_page_import`.
        .read_image(reads.pages.base_color)
        // And §2's other three pages, which are in the same groups for the
        // same reason and are sampled here just as little.
        .read_image(reads.pages.normal)
        .read_image(reads.pages.mro)
        .read_image(reads.pages.emissive)
        // And the probe rows, which `mesh_layout` names in this group too
        // and which the depth-only pipeline reads not at all — declared for
        // the colour pass's reason exactly: they are device-local and
        // writable-by-copy so a gather can fill them, and the graph orders a
        // write against a pass only if that pass declared the read.
        .read_buffer(reads.probe_table);
    // `read_draw_sources` declares the *camera's* statistics buffer, because
    // that is the one the arguments came out of; the prepass writes its own
    // instead, so both are declared and the graph barriers both.
    let pass = read_draw_sources(pass, generated, emit)
        .use_buffer(reads.prepass_stats, ResourceState::ShaderReadWrite);
    // The skinned vertices, on the shadow pass's terms. This pass writes the
    // depth the occlusion pair samples and the forward pass tests against,
    // so a prepass reading the region before the dispatch is visible lays
    // down the previous pose's silhouette and the frame is rejected against
    // it.
    let pass = match reads.skinned {
        Some(vertices) => pass.read_buffer(vertices),
        None => pass,
    };
    // The camera's own cut, written here and again by the forward pass with
    // the same camera and the same budget. Shared rather than a buffer of its
    // own — unlike a cascade's, which a *later* pass would overwrite before
    // anything could read it — because the second write is the one that stands
    // and it writes the same words.
    match reads.selection {
        Some(selection) if emit.is_mesh() => {
            pass.use_buffer(selection, ResourceState::ShaderReadWrite)
        }
        _ => pass,
    }
}

/// Why [`View::add_passes`] may take a settings-driven pass as built: the
/// [`View::begin_frame`] that froze [`View::frame_effects`] built every pass
/// those effects record — see [`View::build_passes`].
const BUILT_BY_BEGIN_FRAME: &str =
    "`View::begin_frame` builds every pass the effects and extents it froze record";

/// Why [`View::add_passes`] may take the water or grass passes as built: the
/// [`View::begin_frame`] that opened this frame was handed the same bodies and
/// field — see [`View::build_content`].
const CONTENT_BUILT_BY_BEGIN_FRAME: &str =
    "`View::begin_frame` builds the water and grass passes for the frame it froze";

/// The primary camera's overlays — nothing for a secondary view.
#[derive(Default)]
pub(in crate::forward) struct Overlays<'a> {
    /// The debug draw layer, drawn into the HDR frame before the tonemap.
    pub(in crate::forward) debug_draw: Option<&'a DebugDraw>,
    /// The ground grid, where a caller switched it on.
    pub(in crate::forward) ground_grid: Option<&'a GroundGrid>,
    /// The shadow atlas viewer, on the frame the debug view shows it.
    pub(in crate::forward) atlas_viewer: Option<&'a mut AtlasView>,
}

/// The inputs [`create_view_pass_images`] reads to request a frame's
/// transients.
struct ViewTargetInputs {
    effects: RenderEffects,
    output: ViewOutput,
    ssao_blurs: u32,
    target_format: Format,
    frame_aerial: bool,
    frame_ssr_extent: (u32, u32),
}

/// The transients a view's frame asks the graph for, in request order.
struct ViewPassImages {
    scene_color: ImageId,
    scene_depth: ImageId,
    occlusion_chain: Option<crate::ssao::OcclusionImages>,
    contact_mask: Option<ImageId>,
    reflectivity: ImageId,
    motion: ImageId,
    reflected: Option<(ImageId, ImageId)>,
    fogged: Option<ImageId>,
    pyramid: Vec<ImageId>,
    bloomed: Option<(Vec<ImageId>, ImageId)>,
    present: ImageId,
    display: ImageId,
}

/// What [`View::add_passes`] resolved once, for its step helpers to read.
struct ViewFrameValues {
    frame: usize,
    effects: RenderEffects,
    target: ImageId,
    extent: (u32, u32),
    transparent: bool,
    draws_sky: bool,
    generated: GeneratedDraws,
    selection: Option<BufferId>,
    light_grid: BufferId,
    instance_count: u32,
    emit: EmitTail,
    skinned: Option<BufferId>,
    probe_buffer: BufferHandle,
    probe_table: BufferId,
    occlusion_placeholder: ImageId,
    contact_placeholder: ImageId,
    shadow_atlas: ImageId,
    pages: MaterialPages,
    wireframe: Option<SidedPipelines>,
    group: BindGroupHandle,
    mesh_layout: BindGroupLayoutHandle,
    probe_visibility: ImageViewHandle,
    prepass_group: BindGroupHandle,
    prepass_stats: BufferHandle,
    frame_block: BufferHandle,
}

/// The two screen-space channels the forward pass reads.
#[derive(Clone, Copy)]
struct ViewScreenChannels {
    occlusion: ImageId,
    contact: ImageId,
}

/// The handles the water surface reads out of other passes' state.
struct ViewWaterReads {
    frame_block: BufferHandle,
    reflection_block: BufferHandle,
    sky_prefilter: ImageViewHandle,
    froxels: crate::volumetric::FroxelBuffers,
    sky_view: BufferHandle,
}

/// What the froxel volume's composite left for the passes after it.
struct ViewFroxelOutput {
    scene_color: ImageId,
    froxel_ids: Option<(BufferId, BufferId)>,
}

/// What the water step reads after the reflection composite.
struct ViewWaterPassInputs {
    tonemapped: ImageId,
    froxel_ids: Option<(BufferId, BufferId)>,
    mesh: Option<WaterFrame>,
    reads: ViewWaterReads,
}

/// What the bloom chain and auto-exposure left for the tonemap.
struct ViewBloomOutput {
    tonemapped: ImageId,
    measured: BufferHandle,
}

/// The handles the tonemap and ground-grid passes read.
struct ViewTonemapInputs<'a> {
    tonemap: TonemapPipeline,
    exposure_block: BufferHandle,
    measured: BufferHandle,
    camera_view_proj: Mat4,
    debug_draw: Option<&'a DebugDraw>,
    ground_grid: Option<&'a GroundGrid>,
    has_atlas_viewer: bool,
}

/// The passes after the tonemap.
struct ViewResolvePasses<'a> {
    atlas_viewer: Option<&'a mut AtlasView>,
    cmaa2: &'a mut Option<Cmaa2>,
    fxaa: &'a mut Option<Fxaa>,
    upscale: &'a mut Option<Upscale>,
}

impl View {
    /// Records this view's cull and draw-argument dispatches and the light
    /// clustering after them — the passes every other pass of the view reads.
    ///
    /// Separate from [`View::add_passes`] because the primary camera records
    /// these before the shadow atlas, which is where they always ran, and a
    /// secondary view records them straight before the rest of its frame.
    pub(in crate::forward) fn add_cull(
        &self,
        graph: &mut RenderGraph<'_>,
        pool: &TransientPool,
        slot: usize,
        instance_count: u32,
    ) -> ViewCull {
        // The cull dispatch and the draw-argument dispatch, before anything
        // draws. Every barrier between them and the passes that draw — including
        // the one into `IndirectArgument` — is the graph's, computed from what
        // each pass declares.
        //
        // **Through the occlusion entry point** on a frame `begin_frame` began
        // with occlusion or small-feature culling, reading the pyramid the last
        // frame left: `DrawGen::begin_frame_with` recorded which.
        let occlusion_group = self
            .occlusion_pyramid
            .cull_group()
            .filter(|_| self.draws.uses_occlusion_entry(slot));
        let (generated, pyramid) = match occlusion_group {
            Some(group) => {
                let levels = self.occlusion_pyramid.import(graph, pool);
                let generated = self.draws.add_occlusion_passes(
                    graph,
                    slot,
                    instance_count,
                    &crate::draw_gen::PyramidInputs {
                        levels: &levels,
                        group,
                    },
                );
                let two_phase =
                    self.draws.frame_mode(slot) == crcbl_shaders::draw_gen::DrawMode::Occlusion;
                (
                    generated,
                    two_phase.then_some(ViewPyramid { levels, group }),
                )
            }
            None => (self.draws.add_passes(graph, slot, instance_count), None),
        };
        // Topic 25's record of the view's cut. Written by exactly
        // one mesh pass of this view, so what the graph orders here is this
        // frame's write against the next frame's use of the same slot.
        let selection = self
            .cluster_selection
            .get(slot)
            .map(|&buffer| import_read_write(graph, "cluster-selection", buffer));
        // Topic 18's clustering, **after the pair above and before anything
        // draws**. After, because the clearing dispatch is what zeroes the
        // overflow counter this pass adds to, and the two are ordered by the
        // graph out of the one id they both declare — which is why `stats` is
        // the id the draw generator handed back rather than a second import of
        // the same buffer. It has no other dependency on the cull: lights are
        // assigned to froxels, and a froxel is a property of the camera.
        let light_grid = self
            .lights
            .add_pass(graph, slot, generated.visible_count_id, self.grid);
        ViewCull {
            generated,
            selection,
            light_grid,
            pyramid,
            instance_count,
        }
    }

    /// Records this view's frame: its prepass, the screen-space passes, the
    /// forward pass and every pass after it, ending in `target`.
    ///
    /// `output` is where the frame ends and how large it is drawn; `cull` is
    /// what [`View::add_cull`] recorded for this frame. The scene's passes — the
    /// skinning dispatch, the shadow atlas and the probe gather — are already
    /// in `graph`, and `passes` names what they left behind.
    ///
    /// Returns the image the tonemap read, which is the HDR frame before the
    /// operator.
    pub(in crate::forward) fn add_passes<'a, F>(
        &'a mut self,
        graph: &mut RenderGraph<'a>,
        passes: &FramePasses,
        cull: ViewCull,
        output: ViewOutput,
        overlays: Overlays<'a>,
        overlay: F,
    ) -> ImageId
    where
        F: FnOnce(&mut RenderGraph<'a>, ForwardOverlayTargets),
    {
        let ViewOutput { target, extent, .. } = output;
        let frame = passes.slot;
        // What this frame draws in this view, frozen by `begin_frame` — see
        // [`View::frame_effects`]. Read once here so every conditional below is
        // about one value rather than about a read of a field each.
        let effects = self.frame_effects;
        let ViewCull {
            generated,
            selection,
            light_grid,
            pyramid: culled_pyramid,
            instance_count,
        } = cull;
        let emit = passes.emit;
        let skinned = passes.skinned;
        // The frame's sky, on every view but a transparent one — whose
        // background is the empty one it clears to. See
        // [`ViewBackground::Transparent`].
        let transparent = self.background.is_transparent();
        let draws_sky = passes.draws_sky && !transparent;
        // The table the reflection march and the water surface fall back to:
        // the scene's, or a fixed view's zeroed row — the one its forward
        // groups were built naming, see [`View::fixed_probes`]. The graph read
        // stays the scene's slot, which the frame wrote either way.
        let probe_buffer = self.fixed_probes.unwrap_or(passes.probe_buffer);
        let probe_table = passes.probe_table;
        let occlusion_placeholder = passes.occlusion_placeholder;
        let contact_placeholder = passes.contact_placeholder;
        let shadow_atlas = passes.shadow_atlas;
        let wireframe = passes.wireframe;
        let prepass_partitions = passes.prepass_partitions.clone();
        let color_partitions = passes.color_partitions.clone();
        let group = self.mesh_groups[frame];
        let images = create_view_pass_images(
            graph,
            &ViewTargetInputs {
                effects,
                output,
                ssao_blurs: passes.ssao_blurs,
                target_format: passes.target_format,
                frame_aerial: self.frame_aerial,
                frame_ssr_extent: self.frame_ssr_extent,
            },
        );
        let values = ViewFrameValues {
            frame,
            effects,
            target,
            extent,
            transparent,
            draws_sky,
            generated,
            selection,
            light_grid,
            instance_count,
            emit,
            skinned,
            probe_buffer,
            probe_table,
            occlusion_placeholder,
            contact_placeholder,
            shadow_atlas,
            pages: passes.pages,
            wireframe,
            group,
            mesh_layout: passes.mesh_layout,
            probe_visibility: passes.probe_visibility,
            prepass_group: self.prepass_groups[frame],
            prepass_stats: self.prepass_stats[frame],
            frame_block: self.uniforms[frame],
        };
        record_view_depth_prepass(
            graph,
            &values,
            &images,
            culled_pyramid,
            &mut self.occlusion_pyramid,
            &self.draws,
            prepass_partitions,
        );
        let channels = record_view_occlusion(
            graph,
            &mut self.ssao,
            &mut self.contact_shadows,
            &values,
            &images,
        );
        record_view_forward_pass(
            graph,
            &values,
            &images,
            channels,
            color_partitions,
            &mut self.screen_channel_groups[frame],
            self.mesh_group_entries[frame].as_slice(),
        );
        record_view_grass_and_sky(
            graph,
            &values,
            &images,
            &mut self.grass,
            passes.grass,
            &self.sky_pass,
            &self.lights,
        );
        // What the water surface reads out of three other passes' state, read
        // before those passes take their mutable borrows below — see
        // [`crate::water`] for why it binds their handles rather than copies.
        let water_reads = ViewWaterReads {
            frame_block: self.uniforms[frame],
            reflection_block: self.ssr.uniforms(frame),
            sky_prefilter: self.ssr.sky_prefilter_view(),
            froxels: self.volumetric.buffers(frame),
            sky_view: self.sky_pass.lut(frame),
        };
        let froxel = record_view_volumetric(
            graph,
            &values,
            &images,
            &mut self.volumetric,
            &self.sky_pass,
            self.grid,
        );
        let tonemapped = record_view_reflections(
            graph,
            &values,
            &images,
            froxel.scene_color,
            &mut self.hiz,
            &mut self.ssr,
            &self.sky_pass,
        );
        record_view_water(
            graph,
            &values,
            &images,
            &mut self.water,
            ViewWaterPassInputs {
                tonemapped,
                froxel_ids: froxel.froxel_ids,
                mesh: passes.water.clone(),
                reads: water_reads,
            },
        );
        let bloom = record_view_bloom_and_exposure(
            graph,
            &values,
            &images,
            tonemapped,
            &mut self.bloom,
            &mut self.auto_exposure,
        );
        record_view_tonemap(
            graph,
            &values,
            &images,
            bloom.tonemapped,
            &mut self.tonemap_groups,
            ViewTonemapInputs {
                tonemap: passes.tonemap,
                exposure_block: self.tonemap_uniforms[frame],
                measured: bloom.measured,
                camera_view_proj: self.camera_view_proj,
                debug_draw: overlays.debug_draw,
                ground_grid: overlays.ground_grid,
                has_atlas_viewer: overlays.atlas_viewer.is_some(),
            },
        );
        record_view_resolve(
            graph,
            &values,
            &images,
            ViewResolvePasses {
                atlas_viewer: overlays.atlas_viewer,
                cmaa2: &mut self.cmaa2,
                fxaa: &mut self.fxaa,
                upscale: &mut self.upscale,
            },
            overlay,
        );
        bloom.tonemapped
    }
}

/// Requests the frame's transients in the order the pool hands them out.
fn create_view_pass_images(
    graph: &mut RenderGraph<'_>,
    inputs: &ViewTargetInputs,
) -> ViewPassImages {
    let ViewOutput {
        target,
        target_extent,
        extent,
    } = inputs.output;
    let effects = inputs.effects;
    let upscaling = extent != target_extent;
    let scene_color = graph.create_image("scene-color", crate::targets::scene_color(extent));
    let scene_depth = graph.create_image("scene-depth", crate::targets::scene_depth(extent));
    // The occlusion chain's transients, and **every one of them is
    // conditional**: a transient nothing reads or writes is a physical image
    // taken out of the pool for a pass that does not exist. What the forward
    // pass binds when they are absent is the 1×1 placeholder — see the pair
    // below.
    //
    // **Three of the four are at [`crate::ssao::half_extent`]**, which is
    // where the march and the blurs run — see that module's header. Only the
    // reconstruction's target is the scene's own size, because it is the
    // image `mesh.slang` reads at `SV_Position`.
    //
    // The blur's target is requested first, which is the order the two were
    // requested in when only one of them was conditional. The pool hands out
    // physical images in request order, and an AO-on frame has to be the
    // frame it was before this became a chain.
    let occlusion_chain = effects.contains(RenderEffects::AMBIENT_OCCLUSION).then(|| {
        let gathered = crate::ssao::half_extent(extent);
        let blurred =
            graph.create_image("ssao-blurred", crate::targets::ambient_occlusion(gathered));
        let raw = graph.create_image("ssao", crate::targets::ambient_occlusion(gathered));
        // The second blur's target, and requested **last of the small ones**
        // so the two above keep the physical images they had before this one
        // could be asked for — the pool hands them out in request order, and
        // a frame at the default switch has to be the frame it was.
        let again = (inputs.ssao_blurs > 1).then(|| {
            graph.create_image(
                "ssao-blurred-2",
                crate::targets::ambient_occlusion(gathered),
            )
        });
        // The reconstruction's target, and the only one of these at the
        // scene's extent. Requested after the small ones for their reason
        // inverted: it is a different description, so it could not have
        // aliased them whatever the order, and asking for it last leaves
        // every request before it where it was.
        let upsampled =
            graph.create_image("ssao-upsampled", crate::targets::ambient_occlusion(extent));
        crate::ssao::OcclusionImages {
            raw,
            blurred,
            again,
            upsampled,
        }
    });
    // The contact march's one transient, conditional for the occlusion
    // pair's reason: an image nothing reads or writes is a physical image
    // out of the pool for a pass that does not exist. Requested **after**
    // the pair so that a frame with contact shadows off keeps the physical
    // images it had before this rung existed — the pool hands them out in
    // request order.
    let contact_mask = effects
        .contains(RenderEffects::CONTACT_SHADOWS)
        .then(|| graph.create_image("contact-shadows", crate::targets::contact_shadows(extent)));
    // **Created whatever the reflections are doing**, unlike the pair above.
    // It is one of the forward pass's colour attachments, which is in that
    // pipeline whether or not anything reads what it wrote — see the
    // `clear_color` on it below.
    let reflectivity = graph.create_image("reflectivity", crate::targets::reflectivity(extent));
    // **Created whatever else the frame is doing**, on the reflectivity
    // attachment's terms exactly: it is the forward pass's third colour
    // attachment, which is in that pipeline whether or not anything reads
    // what it wrote. Nothing does yet — TAA
    // (`docs/backlog/rendering-temporal-passes.md`) is the first pass that
    // will, and until then `DebugView::Motion` is what observes the
    // subtraction.
    let motion = graph.create_image("motion", crate::targets::motion(extent));
    // The march's output and the blur's, both in the scene target's format:
    // the blur writes the scene colour plus a term, so a narrower image
    // there would tonemap a truncated frame, and the march writes a
    // reflection *out of* that same colour, so an eight-bit image here would
    // clip the frame's bright end before the tonemap saw it. The march runs
    // at the extent `begin_frame` froze (`crate::ssr::march_extent`), which
    // is the scene's own at full resolution — and then three live requests
    // for one description are three physical images, see
    // `TransientPool::image`. The composite stays at the scene extent
    // because it replaces the scene colour from here on.
    let reflected = effects.contains(RenderEffects::REFLECTIONS).then(|| {
        (
            graph.create_image(
                "reflection",
                crate::targets::scene_color(inputs.frame_ssr_extent),
            ),
            graph.create_image("scene-reflected", crate::targets::scene_color(extent)),
        )
    });
    // Where the froxel volume's composite writes, conditional on the effect
    // for the reflection pair's reason exactly: an image nobody reads or
    // writes is a physical image taken out of the pool for a pass that does
    // not exist. It is the scene target's description, because it stands in
    // for that image from here on.
    //
    // **The fog effect or an atmosphere**: the composite is also what puts
    // the air in front of the scene — see [`crate::volumetric`] — so a
    // frame with an atmosphere composites whether or not its fog does.
    let fogged = (effects.contains(RenderEffects::VOLUMETRIC_FOG) || inputs.frame_aerial)
        .then(|| graph.create_image("scene-fogged", crate::targets::scene_color(extent)));
    // The Hi-Z pyramid's levels, **conditional on the march** that is the
    // only thing that reads them: an image nobody samples is a physical
    // image out of the pool for a pass that does not exist. Level 0 is the
    // prepass itself and is not in this list.
    //
    // Empty on a target too small to halve, which is a frame the march walks
    // at full resolution — `crate::hiz::levels_for` carries that floor, and
    // `SsrParams::hiz_levels` is what tells the shader about it.
    let pyramid: Vec<ImageId> = if reflected.is_some() {
        (1..=crate::hiz::levels_for(extent))
            .map(|level| {
                graph.create_image(
                    format!("hiz-{level}"),
                    crate::targets::hiz_level(crate::hiz::level_extent(extent, level)),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    // The bloom chain's levels and the image its composite writes, and
    // **all of them are conditional** on the pair above's terms exactly: a
    // transient nothing reads or writes is a physical image taken out of the
    // pool for a pass that does not exist.
    //
    // `None` covers two cases that are one case downstream — the toggle is
    // off, or the target is too small for even one level of chain (see
    // [`crate::bloom`]) — and in both the tonemap reads whatever it would
    // have read before, which is what makes this effect's off-switch
    // bit-identical.
    //
    // The levels are requested largest first, which is the order the
    // downsample chain writes them in. The composite's target is the scene
    // target's description exactly — it stands in for that image from here
    // on, so a narrower one would tonemap a truncated frame — which makes it
    // a fourth live request for that description on a frame that also
    // reflects, and therefore a fourth distinct physical image out of the
    // pool. See `TransientPool::image`.
    let bloomed = effects
        .contains(RenderEffects::BLOOM)
        .then(|| crate::bloom::mips_for(extent))
        .filter(|levels| *levels > 0)
        .map(|levels| {
            let mips: Vec<ImageId> = (1..=levels)
                .map(|level| {
                    graph.create_image(
                        format!("bloom-mip-{level}"),
                        crate::targets::bloom_mip(crate::bloom::mip_extent(extent, level)),
                    )
                })
                .collect();
            (
                mips,
                graph.create_image("bloom-color", crate::targets::scene_color(extent)),
            )
        });
    // Where the tonemap writes, and it is the caller's `target` on every
    // frame that adds no resolve.
    //
    // **This is the one effect that changes the shape of the frame rather
    // than adding a pass to it** — see [`crate::fxaa`]. The resolve reads
    // what the tonemap wrote, so the tonemap has to write something the
    // resolve can sample, and a swapchain image is not that. So with the bit
    // on the tonemap writes a transient of the target's own description and
    // the resolve writes the target; with it off the tonemap writes the
    // target and there is no second image at all, which is what makes this
    // effect's off-switch bit-identical on the three above's terms.
    // Where the last pass of the internal frame writes, and it is the
    // caller's `target` on every frame drawn at full render scale.
    //
    // **This is the second effect in the frame that changes its shape rather
    // than adding a pass to it** — see [`crate::upscale`], and the resolve
    // below for the first. The upscale reads what the internal frame ended
    // with, so that last write has to go somewhere it can sample, and a
    // swapchain image at the caller's own extent is not it. So with the
    // scale below one the chain ends in a transient at the *internal*
    // extent and the upscale writes the target; at full scale there is no
    // second image at all, which is what makes the knob's off position
    // bit-identical.
    let present = if upscaling {
        graph.create_image(
            "render-scale-color",
            crate::targets::display_color(extent, inputs.target_format),
        )
    } else {
        target
    };
    //
    // **Two tiers share that slot and at most one fills it** — see
    // [`RenderEffects::CMAA2`], which is where "never both" is written down.
    // The shape above is the same either way; what differs is what the
    // resolve reads besides the tonemap's image. CMAA2's two working
    // buffers are declared inside its own pass group rather than here,
    // where the tier it replaced declared two images: they are buffers,
    // and [`crate::cmaa2`]'s header says why the graph owns them all the
    // same.
    let resolving = effects.intersects(RenderEffects::ANTIALIASING.union(RenderEffects::CMAA2));
    let display = if resolving {
        graph.create_image(
            "display-color",
            crate::targets::display_color(extent, inputs.target_format),
        )
    } else {
        present
    };
    ViewPassImages {
        scene_color,
        scene_depth,
        occlusion_chain,
        contact_mask,
        reflectivity,
        motion,
        reflected,
        fogged,
        pyramid,
        bloomed,
        present,
        display,
    }
}

/// Records the depth prepass and, on a two-phase cull frame, the late prepass
/// the rescued survivors draw into.
fn record_view_depth_prepass<'a>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    culled_pyramid: Option<ViewPyramid>,
    occlusion_pyramid: &'a mut OcclusionPyramid,
    draws: &DrawGen,
    prepass_partitions: Vec<BucketDraws>,
) {
    let frame = values.frame;
    let scene_depth = images.scene_depth;
    let shadow_atlas = values.shadow_atlas;
    let occlusion_placeholder = values.occlusion_placeholder;
    let probe_table = values.probe_table;
    let skinned = values.skinned;
    let selection = values.selection;
    let generated = values.generated;
    let emit = values.emit;
    let instance_count = values.instance_count;
    // --- the depth prepass ---
    //
    // Topic 46's prepass, and it is unusually cheap:
    // the depth-only pipeline is already the shadow cascades' own, built from
    // the same modules and the same layout as the colour pipeline, so driven
    // with the camera's draws and a copy of the camera's bind group it *is* a
    // scene depth prepass — no new pipeline and no new shader. On a frame
    // whose material table masks nothing it is `depthVertexMain` and no
    // fragment stage, which is why the split-stream vertex pool pays for this
    // pass as well as for the atlas; a scene that masks something records its
    // masked buckets under the cutout twin and its opaque ones under this
    // one, and `depth_partitions` is where that split and its price are
    // argued.
    //
    // **Stored, unlike the depth the forward pass writes.** This is what the
    // occlusion pass samples, and it is the only reason
    // `crate::targets::scene_depth` carries `SAMPLED`.
    //
    // # The overdraw win, and what it rests on
    //
    // With this depth in the buffer the colour pass tests `GreaterOrEqual`
    // with writes off — `PassBuilder::depth_read` and
    // `DepthStencilState::equal_depth_read_only` — so every hidden fragment's
    // clustered-forward shading goes away. See
    // `MeshModules::color_depth_stencil`.
    //
    // **It rests on `SV_Position.z` invariance between the two pipelines**,
    // which the engine does not decorate for: a fragment the colour pass
    // places a hair farther than this pass did is *rejected*, and that
    // arrives as holes in the frame rather than as an error. Two things make
    // it hold rather than hope. On the mesh path the two passes run the
    // **same** geometry stage — `depth_pipeline`'s doc says so — so there is
    // nothing to diverge. On the vertex path `depthVertexMain` is the same
    // clip position written the same way as `vertexMain`'s, out of the same
    // module compiled in one invocation — and the cutout pipeline runs
    // `vertexMain` itself, so a masked frame's prepass is not merely the same
    // arithmetic as the colour pass's but the same code. The observable is a screenshot:
    // holes are not subtle, and the render-e2e goldens are what would catch
    // them on a rasteriser this machine does not have.
    let depth_group = values.prepass_group;
    // The prepass's own cluster counter — see
    // [`View::prepass_stats`]. Imported in the state the last frame
    // on this slot left it in, on `cluster-selection`'s terms exactly: a
    // barrier naming `Undefined` as its source carries no source scope, so it
    // would order this frame's write against nothing.
    let prepass_stats = import_read_write(graph, "prepass-stats", values.prepass_stats);
    let prepass_reads = PrepassReads {
        shadow_atlas,
        occlusion_placeholder,
        pages: values.pages,
        probe_table,
        skinned,
        selection,
        prepass_stats,
    };
    // **Which of the generator's draw regions the prepass draws.** With the
    // occlusion cull on it is the survivors the first phase passed — the
    // late prepass below draws the ones the second phase rescued, and the
    // forward pass region 0, which is both. Off, it is region 0, which is
    // every survivor, exactly as before the cull existed.
    let two_phase = culled_pyramid.is_some();
    let early_region = if two_phase {
        crcbl_shaders::draw_gen::EARLY_REGION
    } else {
        0
    };
    let prepass = graph.add_render_pass("depth-prepass").depth(
        scene_depth,
        LoadOp::Clear,
        StoreOp::Store,
        crcbl_hal::ClearValue {
            depth: crcbl_hal::depth::CLEAR,
            ..crcbl_hal::ClearValue::default()
        },
    );
    let prepass = declare_prepass_reads(prepass, &prepass_reads, &generated, emit);
    let early_partitions = if two_phase {
        prepass_partitions.clone()
    } else {
        Vec::new()
    };
    prepass.execute(move |ctx| {
        let encoder = ctx.encoder();
        // One `open` per partition and its own buckets under it: the whole
        // pass is still one indirect call per bucket, drawn under the
        // pipeline that bucket's mode asked for.
        for partition in &prepass_partitions {
            partition.open(encoder);
            partition.record_region(encoder, depth_group, &generated, early_region);
        }
    });

    // --- the occlusion cull's second phase ---
    //
    // Topic 03 §3.3: this frame's farthest
    // pyramid out of the early depth, every survivor the first phase marked
    // tested against it, and the ones it rescues drawn into the same depth
    // before anything reads it. See [`crate::occlusion_cull`].
    if let Some(culled) = &culled_pyramid {
        let levels = culled.levels.clone();
        let group = culled.group;
        occlusion_pyramid.add_passes(graph, frame, scene_depth, &levels);
        draws.add_late_passes(
            graph,
            frame,
            instance_count,
            &generated,
            &crate::draw_gen::PyramidInputs {
                levels: &levels,
                group,
            },
        );
        // **Loaded, not cleared**: the early prepass's depth is what the
        // rescued survivors are drawn into, and what everything after reads
        // is the two together.
        let late = graph.add_render_pass("depth-prepass-late").depth(
            scene_depth,
            LoadOp::Load,
            StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        );
        let late = declare_prepass_reads(late, &prepass_reads, &generated, emit);
        late.execute(move |ctx| {
            let encoder = ctx.encoder();
            for partition in &early_partitions {
                partition.open(encoder);
                partition.record_region(
                    encoder,
                    depth_group,
                    &generated,
                    crcbl_shaders::draw_gen::LATE_REGION,
                );
            }
        });
    }
}

/// Records the occlusion pair and the contact march, or names the placeholders
/// that stand in for them.
fn record_view_occlusion<'a>(
    graph: &mut RenderGraph<'a>,
    ssao: &'a mut Option<Ssao>,
    contact_shadows: &'a mut Option<ContactShadows>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
) -> ViewScreenChannels {
    let frame = values.frame;
    let extent = values.extent;
    let scene_depth = images.scene_depth;
    let occlusion_placeholder = values.occlusion_placeholder;
    let contact_placeholder = values.contact_placeholder;
    // Topic 46's occlusion pair, or the one texel
    // that stands for "no occlusion was computed" where it is switched off.
    //
    // # The switched-off arm is the 1×1 placeholder, and the shader is what
    // makes that work
    //
    // Topic 18 sanctions the placeholder — "a renderer-owned 1×1 `R8Unorm`
    // cleared to 1.0, bound when the AO passes are not added" — and it is
    // what this binds. The property it rests on is not free: `mesh.slang`
    // reads this channel with a `Load` at `SV_Position.xy`, and a `Load`
    // outside a texture's extent yields **zero** rather than the nearest
    // texel, so the fetch has to be clamped against the image's own extent
    // or a one-texel image occludes everything but the origin. That clamp is
    // in `mesh.slang` and `crcbl`'s `forward_e2e::depth_probe` is what asks
    // whether it is; a frame drawn without it is black wherever ambient is the whole of
    // the light, on real hardware, with nothing reporting an error.
    //
    // So an AO-off frame records **no occlusion pass at all** and takes no
    // frame-sized image out of the transient pool: no shader permutation, no
    // uniform branch, one pipeline, and a bound value that occludes nothing.
    //
    // The placeholder's other job is unchanged — filling the binding for the
    // two depth-only passes, neither of which has a fragment stage and so
    // neither of which ever samples it.
    let occlusion = match images.occlusion_chain {
        Some(images) => ssao.as_mut().expect(BUILT_BY_BEGIN_FRAME).add_passes(
            graph,
            frame,
            extent,
            scene_depth,
            images,
        ),
        None => occlusion_placeholder,
    };
    // Topic 45's contact march, or the one texel that
    // stands for "the sun reaches this surface" where it is switched off.
    //
    // The occlusion pair's arms exactly, and the clamp the off-arm rests on
    // is `mesh.slang`'s `contact_at`. What differs is what it costs to get
    // wrong: an unclamped `Load` past this placeholder's one texel would
    // report *total* shadow at every pixel but one, so a frame with the
    // effect off would lose its sun rather than its ambient.
    //
    // Recorded here, after the occlusion pair and before the forward pass,
    // because the forward pass is what binds it — and the prepass it reads
    // has already run.
    let contact = match images.contact_mask {
        Some(mask) => contact_shadows
            .as_mut()
            .expect(BUILT_BY_BEGIN_FRAME)
            .add_passes(graph, frame, scene_depth, mask),
        None => contact_placeholder,
    };
    ViewScreenChannels { occlusion, contact }
}

/// Records the forward colour pass, rebuilding its group against the two
/// screen-space channels the graph realised.
fn record_view_forward_pass<'a>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    channels: ViewScreenChannels,
    color_partitions: Vec<BucketDraws>,
    cached_mesh: &'a mut Option<(Vec<ImageViewHandle>, BindGroupHandle)>,
    entries: &'a [BindGroupEntry],
) {
    let MaterialPages {
        base_color: base_color_page,
        normal: normal_page,
        mro: mro_page,
        emissive: emissive_page,
    } = values.pages;
    let transparent = values.transparent;
    let scene_color = images.scene_color;
    let scene_depth = images.scene_depth;
    let reflectivity = images.reflectivity;
    let motion = images.motion;
    let wireframe = values.wireframe;
    let occlusion = channels.occlusion;
    let contact = channels.contact;
    let shadow_atlas = values.shadow_atlas;
    let light_grid = values.light_grid;
    let probe_table = values.probe_table;
    let skinned = values.skinned;
    let generated = values.generated;
    let emit = values.emit;
    let selection = values.selection;
    let group = values.group;
    let pass = graph
        .add_render_pass("forward")
        // Transparent black on a transparent view: zero coverage where no
        // geometry lands, and no colour for the air in front of the far
        // plane to add to but its own.
        .clear_color(
            scene_color,
            if transparent {
                TRANSPARENT_CLEAR
            } else {
                SCENE_CLEAR
            },
        )
        // `mesh.slang`'s second target, and **cleared rather than loaded or
        // discarded**. A pixel no geometry covered has no material, and the
        // pass that will read this marches a ray from whatever it finds
        // there — so the value that has to be in it is the one that says
        // "nothing reflects here", not the last frame's or an undefined
        // one. `NO_REFLECTION` is that value: no `F0`, and fully rough —
        // the alpha is a roughness, so a zero there would read as a
        // mirror. No picture tells the two apart, because a zero `F0`
        // leaves the reflection nothing to scale but Schlick's grazing
        // tail; what the alpha buys is that `ssr.slang` takes its early
        // return on every uncovered pixel instead of marching the sky.
        .clear_color(reflectivity, ssr::NO_REFLECTION)
        // `mesh.slang`'s third target, **cleared to zero** on the
        // reflectivity attachment's terms: a pixel no geometry covered has
        // no motion of its own, and zero is what a consumer reading its
        // history at `uv - motion` needs there — it reads the same pixel
        // back. It is not the *right* answer for the sky, whose motion is
        // the camera's and is owed to the pass that first wants it; it is
        // the answer that reprojects onto itself rather than onto
        // somewhere undefined. What is owed is in
        // `docs/backlog/rendering-temporal-passes.md`.
        .clear_color(motion, [0.0; 4]);
    // **Loaded and stored rather than cleared, and read-only**, which is the
    // half of the depth prepass that pays for the pass itself:
    // `MeshModules::color_depth_stencil` tests `GreaterOrEqual` with writes
    // off, so a fragment survives only where the prepass already put its
    // surface — and the clustered-forward shading of everything a nearer
    // surface goes on to cover is never run. It is stored because the
    // reflection march is downstream and reads exactly this image; the
    // values are the prepass's, which are this pass's own answer written by
    // the same transform.
    //
    // **The wireframe frame keeps the old shape**, because
    // `PolygonMode::Line` does not reproduce the prepass's depths — see
    // `color_depth_stencil`. It must *clear*: loading the prepass's depth
    // under the default `Greater` test rejects every fragment of the same
    // geometry, and the frame goes black.
    let pass = match wireframe {
        Some(_) => pass.depth(
            scene_depth,
            LoadOp::Clear,
            StoreOp::Store,
            crcbl_hal::ClearValue {
                depth: crcbl_hal::depth::CLEAR,
                ..crcbl_hal::ClearValue::default()
            },
        ),
        None => pass.depth_read(scene_depth),
    };
    let pass = pass
        // The occlusion channel this frame's ambient term is scaled by. On
        // an AO-on frame the blur pass wrote it as a colour attachment a
        // moment ago, so this declaration is the barrier into a
        // shader-readable layout; on an AO-off frame it is the imported
        // placeholder, which is in that layout already and has nothing to
        // transition.
        .read_image(occlusion)
        // The contact-shadow channel this frame's sun is scaled by, declared
        // on the occlusion channel's terms exactly: the march wrote it as a
        // colour attachment a moment ago and this is the barrier into a
        // shader-readable layout, or it is the imported placeholder and there
        // is nothing to transition.
        .read_image(contact)
        // **The page this pass's materials actually sample**, and the one
        // pass of the three where that is literally true. Declared so the
        // graph can order a caller's copy into a page layer against these
        // draws — see `base_color_page_import`.
        .read_image(base_color_page)
        // **And §2's other three pages, every one of which this pass's
        // fragment stage literally samples** — the normal map it perturbs
        // through, the packed roughness and metalness its lobe takes, and
        // the emissive radiance it adds. See `normal_page_import`.
        .read_image(normal_page)
        .read_image(mro_page)
        .read_image(emissive_page)
        // **The barrier out of the shadow pass's depth attachment.** The
        // atlas is in this pass's bind group at `SHADOW_ATLAS_BINDING`, and
        // without this declaration the graph leaves it in
        // `DepthStencilWrite` — which Vulkan reports as
        // `VUID-vkCmdDrawIndexedIndirectCount-imageLayout-00344` naming the
        // binding, and which every other backend reads as whatever the
        // depth writes left behind.
        .read_image(shadow_atlas)
        // The froxel grid, on the shadow atlas's terms exactly: the
        // clustering pass left it in `ShaderReadWrite` and the fragment
        // stage has it bound, so declaring the read is what moves it — and
        // without the declaration the fragment stage reads a buffer the
        // compute pass may still be writing.
        .read_buffer(light_grid)
        // The probe rows, on the froxel grid's terms and for a hazard that
        // does not exist yet: nothing writes a probe on the GPU today, so
        // this frame's slot is already in `ShaderRead` and the graph has
        // nothing to transition. It is declared anyway, because the rows are
        // device-local and `TRANSFER_DST` precisely so
        // the irradiance probes' gather can write them — and
        // a pass that binds a buffer without declaring it is a pass the
        // graph cannot barrier the day something does.
        .read_buffer(probe_table);
    // And the skinned vertices, which is the declaration this whole entry
    // point exists for: without it the vertex stage pulls a region the
    // compute dispatch may still be writing, and the graph — which is told
    // about every other hazard in the frame — has not been told about this
    // one.
    let pass = match skinned {
        Some(vertices) => pass.read_buffer(vertices),
        None => pass,
    };
    let pass = read_draw_sources(pass, &generated, emit);
    let pass = match selection {
        // The colour pass's own, which no cascade writes — the cascades
        // record into buffers of their own, so what survives a frame here is
        // the camera's cut and what survives there is each cascade's. The
        // depth prepass above writes this one too, with the same camera and
        // the same budget, and is ordered before this pass by the graph.
        Some(selection) if emit.is_mesh() => {
            pass.use_buffer(selection, ResourceState::ShaderReadWrite)
        }
        _ => pass,
    };

    // The camera's group rebuilt against the two screen-space channels the
    // graph just realised, cached against both views and the probe
    // visibility maps — the shape the tonemap group has, and for the
    // same reason: a graph transient's view is not known until execute time.
    // Three entries of the stored list differ; see
    // `View::mesh_group_entries`.
    //
    //
    // The rebuild is unconditional, so there is one shape of forward pass
    // rather than two: the group is cached against the views it was built
    // from, so an AO-off frame naming the placeholder's view and an AO-on
    // frame naming the blur's target are the same code and one cache miss
    // apiece when a toggle moves. **The key is both views**, because a group
    // naming two transients is stale as soon as either one moves.
    let mesh_layout = values.mesh_layout;
    // The captured probe-visibility maps, or the one-texel placeholder when
    // nothing has been captured or the console switch is off. It rides
    // through the same cache as the two channels beside it — it is not a
    // graph transient, but it does change between frames when the switch
    // moves, and a group cached against a view it no longer names is the
    // failure that cache exists to stop.
    let probe_visibility_view = values.probe_visibility;
    pass.execute(move |ctx| {
        let view = ctx.image_view(occlusion);
        let contact_view = ctx.image_view(contact);
        let device = ctx.device();
        let group = cached_group(
            cached_mesh,
            device,
            &[
                (AMBIENT_OCCLUSION_BINDING, view),
                (CONTACT_SHADOW_BINDING, contact_view),
                (PROBE_VISIBILITY_BINDING, probe_visibility_view),
            ],
            "mesh frame",
            mesh_layout,
            entries,
        )
        // Falling back to the group built at `build` rather than dropping
        // the frame, and **the fallback costs the occlusion and the contact
        // shadow and nothing else**: that group names the two 1×1 white
        // placeholders, which `mesh.slang` clamps its `Load`s into and reads
        // as "nothing occludes" and "the sun reaches here". A descriptor
        // failure therefore draws the frame this scene would have drawn with
        // both effects switched off, rather than one with no ambient term
        // and no sun in it.
        .unwrap_or(group);
        let encoder = ctx.encoder();
        // One `open` per partition and its own buckets under it, on the
        // depth prepass's terms: the pass is still one indirect call per
        // bucket, drawn under the pipeline that bucket's side asked for.
        for partition in &color_partitions {
            partition.open(encoder);
            partition.record(encoder, group, &generated);
        }
    });
}

/// Records the grass field and the background sky, in that order.
fn record_view_grass_and_sky<'a>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    grass: &'a mut Option<crate::grass::Grass>,
    grass_field: Option<crate::grass::GrassFrame>,
    sky_pass: &'a SkyPass,
    lights: &LightGrid,
) {
    let frame = values.frame;
    let scene_color = images.scene_color;
    let scene_depth = images.scene_depth;
    let shadow_atlas = values.shadow_atlas;
    let light_grid = values.light_grid;
    let draws_sky = values.draws_sky;
    // `docs/plan/57-grass.md`'s field, **after the forward pass and before
    // the background**. Grass is opaque scene content with a cutout: the
    // depth its cards write has to be in the buffer before the sky decides
    // which pixels it covers, before the Hi-Z pyramid is built and before
    // the reflection march reads the frame. A frame with no field adds
    // nothing here and takes no transient — see [`crate::grass`].
    if let Some(field) = grass_field {
        let frame_block = values.frame_block;
        grass
            .as_mut()
            .expect(CONTENT_BUILT_BY_BEGIN_FRAME)
            .add_passes(
                graph,
                frame,
                crate::grass::GrassImages {
                    color: scene_color,
                    depth: scene_depth,
                    shadow_atlas,
                },
                crate::grass::GrassInputs {
                    frame_block,
                    lights: lights.lights(frame),
                    cluster_lights: lights.grid(frame),
                    light_grid,
                    field,
                },
            );
    }

    // --- the background ---
    //
    // **After the forward pass and before everything that reads the scene
    // colour**, which is what makes the sky the background of the frame the
    // reflection composite, the bloom chain and the tonemap all work on
    // rather than a colour added at the end.
    //
    // It does not disturb the reflection itself. The march reads the scene
    // colour only at a crossing it found in the depth prepass, and the far
    // plane has no surface to cross to — `ssr.slang` returns before it
    // marches on a pixel whose depth is the clear value — so nothing this
    // pass writes is ever tapped as a reflected colour. A ray that leaves
    // the frame still falls back to the analytic gradient rather than to
    // these texels, which is the same sky evaluated exactly.
    //
    // Conditional on the sky and not on [`RenderEffects`], on the ground
    // grid's terms: see [`crate::sky_pass`] for why the off position has to
    // be no pass at all.
    if draws_sky {
        sky_pass.add_pass(graph, frame, scene_color, scene_depth);
    }
}

/// Records the froxel volume's passes, or hands the scene colour on unchanged.
fn record_view_volumetric<'a>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    volumetric: &'a mut Volumetric,
    sky_pass: &SkyPass,
    grid: Grid,
) -> ViewFroxelOutput {
    let frame = values.frame;
    let effects = values.effects;
    let scene_color = images.scene_color;
    let scene_depth = images.scene_depth;
    let shadow_atlas = values.shadow_atlas;
    let light_grid = values.light_grid;
    let fogged = images.fogged;
    // The froxel volume, and it composites over
    // the sky as well as over the geometry — a pixel at the far plane is a
    // whole column of air, which is exactly what makes a distant horizon
    // read as distant.
    //
    // **Before the reflection march**, where `mesh.slang`'s closed form also
    // ran: the march reads the scene colour as reflected radiance, and fog
    // it can see is fog the surface it bounced off could see. The reflection
    // the blur adds afterwards is still unfogged, which is the same gap the
    // analytic path has
    // (`docs/backlog/rendering-reflections-gaps.md`).
    //
    // The atmosphere's air is composed in the same pass, and on the same
    // side of the reflection march, for the same reason: the march reads
    // what the surface it bounced off could see.
    let (scene_color, froxel_ids) = match fogged {
        Some(composited) => {
            // Read before the split borrow below, on `sky_view_lut`'s
            // terms: `volumetric` is taken mutably.
            let aerial = sky_pass.aerial(frame);
            let ids = volumetric.add_passes(
                graph,
                frame,
                grid,
                VolumetricImages {
                    depth: scene_depth,
                    color: scene_color,
                    composited,
                    shadow_atlas,
                },
                VolumetricReads {
                    light_grid,
                    local: effects.contains(RenderEffects::VOLUMETRIC_FOG),
                    aerial,
                },
            );
            (composited, Some(ids))
        }
        None => (scene_color, None),
    };
    ViewFroxelOutput {
        scene_color,
        froxel_ids,
    }
}

/// Records the reflection march and its blur, or hands the scene colour on
/// unchanged.
fn record_view_reflections<'a>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    scene_color: ImageId,
    hiz: &'a mut Option<Hiz>,
    ssr: &'a mut Ssr,
    sky_pass: &SkyPass,
) -> ImageId {
    let frame = values.frame;
    let extent = values.extent;
    let scene_depth = images.scene_depth;
    let reflectivity = images.reflectivity;
    let probe_buffer = values.probe_buffer;
    let probe_table = values.probe_table;
    let probe_visibility_view = values.probe_visibility;
    let pyramid = &images.pyramid;
    // Topic 47's reflection march and its blur, and
    // **the second of them is the composite**: the march reads the scene
    // colour, the depth prepass and the reflectivity attachment and writes
    // the reflection alone, and the blur filters that and adds it to the
    // scene colour — so this match hands on the composite image rather than
    // `scene_color`. A frame that does not add the pair hands `scene_color`
    // on and is bit-identical, which is this effect's whole off-switch.
    match images.reflected {
        Some((reflection, composited)) => {
            // Read before the split borrow below: `ssr` is taken
            // mutably by `add_passes` and this names a different field.
            let sky_view_lut = sky_pass.lut(frame);
            // The pyramid first: the march climbs it, so every level has to
            // be written before the pass that reads it is recorded. Skipped
            // outright on a frame whose extent has no levels, which
            // `Hiz::add_passes` would record zero passes for anyway.
            hiz.as_mut().expect(BUILT_BY_BEGIN_FRAME).add_passes(
                graph,
                frame,
                extent,
                scene_depth,
                pyramid,
            );
            ssr.add_passes(
                graph,
                frame,
                SsrImages {
                    depth: scene_depth,
                    color: scene_color,
                    reflectivity,
                    reflection,
                    composited,
                    pyramid: crate::hiz::level_slots(scene_depth, pyramid),
                },
                SsrEnvironment {
                    probes: probe_buffer,
                    probe_id: probe_table,
                    // The same view the forward pass's own group named, so
                    // the reflection's probe fallback is weighed by the
                    // maps the diffuse gather was weighed by — or by the
                    // placeholder, when there are none and every probe
                    // keeps all of its weight.
                    probe_visibility: probe_visibility_view,
                    // The background pass's own LUT slot, not a copy of it
                    // — see [`crate::sky_pass::SkyPass::lut`]. A frame with
                    // no atmosphere binds the zeroes that buffer was
                    // created holding, and `ssr.slang` returns before
                    // reading it.
                    sky_view: sky_view_lut,
                },
            );
            composited
        }
        None => scene_color,
    }
}

/// Records the water surface's passes where the frame has bodies.
fn record_view_water<'a>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    water: &'a mut Option<Water>,
    inputs: ViewWaterPassInputs,
) {
    let ViewWaterPassInputs {
        tonemapped,
        froxel_ids,
        mesh,
        reads: water_reads,
    } = inputs;
    let frame = values.frame;
    let extent = values.extent;
    let scene_depth = images.scene_depth;
    let shadow_atlas = values.shadow_atlas;
    let probe_buffer = values.probe_buffer;
    let probe_table = values.probe_table;
    let probe_visibility = values.probe_visibility;
    // `docs/plan/55-water.md`'s surface, **after the reflection composite
    // and before the bloom chain**. After, because the surface computes its
    // own reflection and is not a receiver of the shared march, which has
    // already run; before, because water is scene content and the chain is
    // a lens. It draws into the image the chain would have read and into the
    // scene depth, in place, so every pass below reads the same two images
    // it always did. A frame with no bodies adds nothing here and takes no
    // transient — see [`crate::water`] — and requests its two after every
    // other image this view asks for, so the pool hands each of those the
    // physical image it had before water existed.
    if let Some(mesh) = mesh {
        let color_copy = graph.create_image("water-color", crate::targets::scene_color(extent));
        let depth_copy = graph.create_image("water-depth", crate::targets::hiz_level(extent));
        let ViewWaterReads {
            frame_block,
            reflection_block,
            sky_prefilter,
            froxels,
            sky_view,
        } = water_reads;
        let inputs = WaterInputs {
            frame_block,
            reflection_block,
            froxels,
            froxel_ids,
            probes: probe_buffer,
            probe_id: probe_table,
            probe_visibility,
            sky_prefilter,
            sky_view,
            mesh,
        };
        water
            .as_mut()
            .expect(CONTENT_BUILT_BY_BEGIN_FRAME)
            .add_passes(
                graph,
                frame,
                WaterImages {
                    color: tonemapped,
                    depth: scene_depth,
                    color_copy,
                    depth_copy,
                    shadow_atlas,
                },
                inputs,
            );
    }
}

/// Records the bloom chain and auto-exposure, returning what the tonemap
/// reads.
fn record_view_bloom_and_exposure<'a>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    tonemapped: ImageId,
    bloom: &'a mut Option<Bloom>,
    auto_exposure: &'a mut Exposure,
) -> ViewBloomOutput {
    let frame = values.frame;
    let extent = values.extent;
    let effects = values.effects;
    // Topic 48's bloom chain, and it slots in
    // exactly where the reflection composite left off: it reads whatever the
    // tonemap was about to read, writes a new full-resolution image, and the
    // tonemap reads that instead. A frame that does not add it hands the
    // image on untouched and is bit-identical, which is this effect's whole
    // off-switch — and the group the tonemap builds below is cached against
    // its source view, so a toggle costs one cache miss and nothing else.
    let tonemapped = match &images.bloomed {
        Some((mips, composited)) => {
            bloom.as_mut().expect(BUILT_BY_BEGIN_FRAME).add_passes(
                graph,
                frame,
                extent,
                tonemapped,
                mips,
                *composited,
            );
            *composited
        }
        None => tonemapped,
    };

    // Topic 43 §6's auto-exposure, and it reads
    // the image the tonemap is about to read: the frame with the medium, the
    // reflection and the chain already in it, which is the picture a viewer
    // sees and therefore the one to expose for. Binning `scene_color`
    // instead would expose the frame for a picture nobody looks at.
    //
    // Read first because the passes borrow the ring for the rest of this
    // function, and the tonemap below needs the handle out of it.
    let measured = auto_exposure.measured(frame);
    if effects.contains(RenderEffects::AUTO_EXPOSURE) {
        auto_exposure.add_passes(graph, frame, extent, tonemapped);
    }
    ViewBloomOutput {
        tonemapped,
        measured,
    }
}

/// Records the debug draw layer, the tonemap and the ground grid, none of the
/// display work under the shadow atlas viewer.
fn record_view_tonemap<'a>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    tonemapped: ImageId,
    tonemap_groups: &'a mut [Option<(Vec<ImageViewHandle>, BindGroupHandle)>],
    inputs: ViewTonemapInputs<'a>,
) {
    let frame = values.frame;
    let scene_depth = images.scene_depth;
    let display = images.display;
    let measured = inputs.measured;
    // --- the debug draw layer ---
    //
    // **Before the tonemap, into the HDR image the tonemap is about to
    // read**, which is the overlay rule of `docs/rendering.md`: debug
    // overlays render before the tonemap, in HDR, since they are in the
    // world, and UI-space panels do not. A segment is therefore exposed and
    // tonemapped like the geometry it annotates, which is the opposite of
    // the ground grid below — and [`crate::grid`]'s header and
    // [`crate::debug_draw`]'s carry the two halves of that argument.
    //
    // **And after everything that reads the scene colour.** The reflection
    // march, the bloom chain and the auto-exposure histogram have all
    // already been recorded against this image, so a debug line does not
    // reflect in a surface, does not bloom, and does not move the exposure
    // the scene is metered at. Each of those would be an overlay changing
    // the picture it is drawn over, which is the one thing an overlay must
    // not do.
    //
    // Nothing here is conditional on [`RenderEffects`], on the ground
    // grid's terms: a frame that appended no segment is the frame this
    // renderer recorded before [`crate::debug_draw`] existed — no pass, no
    // pipeline, no block.
    if let Some(debug_draw) = inputs.debug_draw {
        debug_draw.add_pass(graph, frame, tonemapped, scene_depth);
    }

    // **None of the display work under the shadow atlas viewer.** It fills
    // every display pixel with a `DontCare` load, so a tonemapped frame or a
    // grid recorded first would be stored and immediately discarded. The HDR
    // scene passes above stay: callers still read their output.
    if !inputs.has_atlas_viewer {
        // The tonemap group names a *graph-owned* view, so it can only be built
        // once the graph has realised one. It is cached against the view handle
        // and therefore rebuilt only on a resize.
        let TonemapPipeline {
            sampler,
            layout,
            pipeline_layout,
            pipeline: tonemap_pipeline,
        } = inputs.tonemap;
        let exposure_block = inputs.exposure_block;
        let cached = &mut tonemap_groups[frame];

        graph
            .add_render_pass("tonemap")
            // `DontCare`, not `Clear`: the full-screen triangle writes every
            // pixel of the target, so loading or clearing it is pure bandwidth.
            .color(
                display,
                LoadOp::DontCare,
                StoreOp::Store,
                crcbl_hal::ClearValue::default(),
            )
            // **The reflection pass's output where there is one, and the forward
            // pass's where there is not.** The two are the same description and
            // different images, and tonemapping the first one on a frame that
            // reflected would compile, draw a picture, and silently be the frame
            // without reflections in it.
            .read_image(tonemapped)
            .execute(move |ctx| {
                let view = ctx.image_view(tonemapped);
                let device = ctx.device();
                let entries = [
                    BindGroupEntry {
                        binding: 0,
                        array_index: 0,
                        resource: BindingResource::ImageView(view),
                    },
                    BindGroupEntry {
                        binding: 1,
                        array_index: 0,
                        resource: BindingResource::Sampler(sampler),
                    },
                    BindGroupEntry {
                        binding: 2,
                        array_index: 0,
                        resource: BindingResource::whole_buffer(exposure_block),
                    },
                    BindGroupEntry {
                        binding: 3,
                        array_index: 0,
                        resource: BindingResource::whole_buffer(measured),
                    },
                ];
                let Some(group) = cached_group(
                    cached,
                    device,
                    &[(0, view)],
                    "tonemap scene",
                    layout,
                    &entries,
                ) else {
                    return;
                };
                let encoder = ctx.encoder();
                encoder.bind_graphics_pipeline(tonemap_pipeline);
                encoder.bind_group(0, group, &[], pipeline_layout);
                // Three vertices, no geometry bound, no vertex buffer anywhere.
                encoder.draw(0..3, 0..1);
            });

        // --- the ground grid ---
        //
        // **After the tonemap, into the target the tonemap just wrote**, and
        // that placement is the decision rather than an accident of ordering.
        // The grid is reference chrome, not scene content: drawn into
        // `scene_color` it would be exposed and tonemapped like geometry, so its
        // colour would shift with how bright the scene happens to be — and a
        // grid whose lines change with the exposure is no longer a reference.
        // Blender draws its overlays the same way, in display space after the
        // render.
        //
        // It still takes `scene_depth`, read-only, so geometry in front of the
        // ground occludes it. That the depth survives this far is not luck: the
        // forward pass stores it (`StoreOp::Store`) because the reflection march
        // reads it, and the graph moves it from whatever state that left it in
        // into `DepthStencilRead` for this pass.
        //
        // Nothing here is conditional on [`RenderEffects`]: the grid is a
        // caller's opt-in, and a frame that never asked for one is the frame
        // this renderer recorded before [`crate::grid`] existed — no pass, no
        // pipeline, no block.
        if let Some(grid) = inputs.ground_grid {
            let view_proj = inputs.camera_view_proj;
            grid.add_pass(
                graph,
                frame,
                display,
                scene_depth,
                view_proj,
                // The one inversion in the frame, and it is here rather than in
                // the pass: `begin_frame` has no reason to compute it for a grid
                // that is usually off.
                view_proj.inverse(),
            );
        }
    }
}

/// Records the shadow atlas viewer, the caller's overlay, the antialiasing
/// resolve and the render-scale upscale.
fn record_view_resolve<'a, F>(
    graph: &mut RenderGraph<'a>,
    values: &ViewFrameValues,
    images: &ViewPassImages,
    passes: ViewResolvePasses<'a>,
    overlay: F,
) where
    F: FnOnce(&mut RenderGraph<'a>, ForwardOverlayTargets),
{
    let frame = values.frame;
    let shadow_atlas = values.shadow_atlas;
    let display = images.display;
    let scene_depth = images.scene_depth;
    let present = images.present;
    let extent = values.extent;
    let effects = values.effects;
    let target = values.target;
    // --- the shadow atlas viewer ---
    //
    // **After the grid and before the resolve, and it replaces what both of
    // them were about.** Sundial's atlas viewer:
    // the `D32Float` image the shadow pass filled, drawn over the finished
    // frame so that which slot holds which map is something a reviewer can
    // look at. [`crate::atlas_view`] carries why it draws here — in display
    // space, after the operator — rather than into the scene colour.
    //
    // After the grid because a grid over a readout is noise; before the
    // resolve because there is nothing to resolve, and nothing to resolve
    // *with*: [`Self::resolved_effects`] takes both antialiasing tiers off
    // for every debug view, so `display` and `present` are one image on
    // every frame this branch runs on.
    //
    // Nothing here is conditional on [`RenderEffects`], on the ground
    // grid's terms: a frame that resolved any other view is the frame this
    // renderer recorded before this module existed — no pass, no pipeline,
    // no block read.
    if let Some(atlas_viewer) = passes.atlas_viewer {
        atlas_viewer.add_pass(graph, frame, shadow_atlas, display);
    }

    overlay(
        graph,
        ForwardOverlayTargets {
            display,
            depth: scene_depth,
            internal_extent: extent,
        },
    );

    // --- the antialiasing resolve ---
    //
    // **After the grid, and that is the same decision the grid's placement
    // was.** The grid is a field of thin high-contrast lines, which is the
    // thing an edge filter exists for; drawing it into the target *after*
    // the resolve would leave it the one aliased element in an antialiased
    // frame. The UI goes the other way and is composited onto `target` by
    // the caller after this, so its glyphs are never filtered — topic 18
    // refuses to antialias text in as many words.
    //
    // `display` is `present` when neither antialiasing bit is on, and this
    // is the branch that makes that true: no pass, no second image, and the
    // frame the tonemap wrote is already where the frame ends.
    //
    // **Which tier fills the slot is decided here, once.** CMAA2 is the
    // higher one and takes it whenever its bit is on, whatever the FXAA bit
    // says — the two are never both recorded, which is what
    // [`RenderEffects::CMAA2`] means by a tier that is off being a frame with
    // fewer passes rather than a shader branch. Everything the paragraph
    // above says about the grid, the UI and the ordering holds for either.
    if display != present {
        if effects.contains(RenderEffects::CMAA2) {
            passes
                .cmaa2
                .as_mut()
                .expect(BUILT_BY_BEGIN_FRAME)
                .add_passes(graph, frame, display, present);
        } else {
            passes
                .fxaa
                .as_mut()
                .expect(BUILT_BY_BEGIN_FRAME)
                .add_pass(graph, frame, display, present);
        }
    }

    // --- the render-scale upscale ---
    //
    // **After the resolve, and that ordering is not interchangeable.**
    // Either tier filters the edges the renderer actually drew; run the
    // other way round
    // it would be filtering an interpolation of them, which is both more
    // expensive — the resolve would run at the target's extent rather than
    // the internal one — and worse, because the edge it is looking for has
    // already been spread across several target texels.
    //
    // The UI goes the other way and is composited onto `target` by the
    // caller after this, at native resolution. That is the whole reason a
    // render-scale knob is usable: the 3D frame gets cheap and the text does
    // not get soft.
    //
    // The `begin_frame` that opened this frame froze both extents and
    // built this where they differ — see [`View::frame_extent`].
    if present != target {
        passes
            .upscale
            .as_mut()
            .expect(BUILT_BY_BEGIN_FRAME)
            .add_pass(graph, frame, present, target);
    }
}
