//! Pass recording: the frame's pass list, its bounds and the graph declarations
//! it makes.

use super::*;

/// The passes [`ForwardRenderer::add_passes`] records itself: the shadow
/// atlas's, the two reflective shadow maps, the depth prepass, the forward pass,
/// the debug draw layer, the tonemap, the ground grid and the
/// culling-statistics copy — plus [`Ssao::MAX_PASSES`], [`Ssr::PASSES`],
/// [`ProbeGather::PASSES`], [`Bloom::MAX_PASSES`], [`Exposure::PASSES`],
/// [`POST_TONEMAP_PASSES`] and [`Upscale::PASSES`] beside them.
///
/// [`AtlasView::PASSES`] has no term of its own and is inside
/// [`POST_TONEMAP_PASSES`] instead, which is where that is argued: the atlas
/// viewer and the resolve are never both recorded.
///
/// The reflective shadow maps and [`ProbeGather::PASSES`] are counted on the
/// ground grid's terms: all three are off unless a scene's
/// [`ProbeUpdate`] asks for them, and a bound short
/// of the frame that does ask would silently stop timing its last pass. The
/// punctual map is a pass whether or not the frame has a punctual light to draw
/// into it — see `ForwardRenderer::add_shadow_pass`, where the clear is what the
/// gather reads on a frame that lights none.
///
/// Every other pass in the frame belongs to a [`DrawGen`] or to the
/// [`LightGrid`], which is why this is the only count written here rather than
/// derived — see [`ForwardRenderer::MAX_PASSES`]. The copy is counted even
/// though a device that refused the readback records one fewer: this is a
/// ceiling, and one that came up short would silently stop timing the last pass
/// of every frame. It is the **all-effects-on** count for the same reason: a
/// frame that switched one off records fewer, and a bound that tracked the
/// toggles would have to be re-sized whenever they moved.
///
/// The ground grid is counted on the same terms, even though it is off by
/// default and is not a [`RenderEffects`] bit: a caller that switches it on
/// records one more pass, and a bound short of that would silently stop timing
/// the last pass of every frame it drew. The render-scale upscale is the second
/// of those — see [`ForwardRenderer::set_render_scale`], which is `1.0` and
/// therefore absent until a caller moves it. The debug draw layer is the third,
/// and [`DebugDraw::MAX_PASSES`] is its own ceiling.
///
/// **The bloom, Hi-Z and occlusion terms are ceilings where the others are
/// counts**: a chain's length is a function of the target's extent — see
/// [`crate::bloom`] and [`crate::hiz`] — and the occlusion pair's is a function
/// of [`crate::ssao::r_ssao_blur_passes`], while this constant is read before
/// either an extent or a console is known. The frame that lands on
/// it is a large one with bloom switched on; every smaller frame records fewer,
/// exactly as a frame with a free shadow slot does.
const RENDER_PASSES: u32 = 8
    // The occlusion cull's late depth prepass and its farthest pyramid, on the
    // ground grid's terms: off unless a caller switches the cull on.
    + 1
    + OcclusionPyramid::PASSES
    + DebugDraw::MAX_PASSES
    + ProbeGather::PASSES
    + Ssao::MAX_PASSES
    + ContactShadows::PASSES
    + Hiz::PASSES
    + Ssr::PASSES
    + Volumetric::PASSES
    + Water::PASSES
    + Grass::PASSES
    + Exposure::PASSES
    + Bloom::MAX_PASSES
    + POST_TONEMAP_PASSES
    + Upscale::PASSES;

/// What the frame's one resolve slot costs at its widest: the larger of the two
/// antialiasing tiers.
///
/// **The larger and not the sum**, because the two are never both recorded —
/// [`RenderEffects::CMAA2`] carries that in writing and
/// [`ForwardRenderer::add_passes`] is where the choice is made. So this is the
/// all-effects-on count as well as the ceiling, which is the property
/// [`RENDER_PASSES`] needs from every term it adds up.
///
/// [`ForwardRenderer::add_passes`]: ForwardRenderer::add_passes
const RESOLVE_PASSES: u32 = if Fxaa::PASSES > Cmaa2::PASSES {
    Fxaa::PASSES
} else {
    Cmaa2::PASSES
};

/// What the frame's one **post-tonemap** slot costs at its widest: the resolve
/// above, or [`crate::atlas_view`]'s pass, which replaces the picture instead of
/// filtering it.
///
/// **The larger and not the sum**, on [`RESOLVE_PASSES`]' terms and for a
/// reason of the same shape: [`ForwardRenderer::resolved_effects`] takes *both*
/// antialiasing tiers off for every debug view, and the atlas viewer records
/// only on the frame [`ForwardRenderer::debug_view`] resolved to
/// [`DebugView::ShadowAtlas`] — which is a debug view. So a frame that draws the
/// atlas resolves nothing, a frame that resolves is not drawing the atlas, and
/// neither can be short of this. `the_pass_bound_is_the_widest_frame_the_renderer_records`
/// is what holds the arithmetic to a frame that was actually recorded.
const POST_TONEMAP_PASSES: u32 = if RESOLVE_PASSES > AtlasView::PASSES {
    RESOLVE_PASSES
} else {
    AtlasView::PASSES
};

/// The two `ArrayPages` images every group of the mesh layout names, as the
/// graph knows them.
///
/// One value rather than two arguments because the two travel together
/// everywhere: every pass that declares one declares the other, and a pass
/// handed them the wrong way round would order a caller's copy into the wrong
/// image — which is a barrier bug, and therefore one that reproduces on one
/// backend and not the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MaterialPages {
    /// The base-colour page — [`ForwardRenderer::base_color_page_import`].
    pub(super) base_color: ImageId,
    /// The normal page — [`ForwardRenderer::normal_page_import`].
    pub(super) normal: ImageId,
    /// The metallic-roughness-occlusion page —
    /// [`ForwardRenderer::mro_page_import`].
    pub(super) mro: ImageId,
    /// The emissive page — [`ForwardRenderer::emissive_page_import`].
    pub(super) emissive: ImageId,
}

/// Imports a buffer a pass both reads and writes, carried from one frame on
/// its slot to the next: it arrives in the state the previous frame that used
/// the slot left it in, and that is the state it is declared to leave in.
///
/// A record of the cut or a statistics sink, which a pass writes and the next
/// frame on the same slot writes again — a barrier naming `Undefined` as its
/// source would carry no source scope and order this frame's write against
/// nothing.
pub(super) fn import_read_write(
    graph: &mut RenderGraph<'_>,
    label: &str,
    buffer: BufferHandle,
) -> BufferId {
    graph.import_buffer(
        label,
        ImportedBuffer {
            buffer,
            initial: ResourceState::ShaderReadWrite,
            final_state: ResourceState::ShaderReadWrite,
        },
    )
}

/// Declares the buffers a geometry pass reads to find its draws.
///
/// The other half of [`BucketDraws`]: what the *graph* has to be told, where that
/// struct is what the encoder is told. Three passes declare exactly this set, and
/// the seam calls the barrier it produces the single most important one in a
/// GPU-driven frame — its absence produces "sometimes nothing draws".
///
/// A caller with a cluster-selection buffer of its own appends it; that is the
/// one declaration that differs between the colour pass, a cascade and the depth
/// prepass.
pub(super) fn read_draw_sources<'g, 'a>(
    pass: PassBuilder<'g, 'a>,
    draws: &GeneratedDraws,
    emit: EmitTail,
) -> PassBuilder<'g, 'a> {
    // The buffers the draws come out of. Declaring them is what makes the graph
    // transition them out of the compute pass's `ShaderReadWrite`.
    let pass = pass.read_buffer(draws.runs_id);
    if emit.is_mesh() {
        // **The same arguments, read as data rather than executed**, which is
        // what the stages use to bound the run of surviving instances they index.
        // The per-bucket draw *counts* are not read at all, because nothing here
        // is a draw whose count could come from memory.
        //
        // The dispatch *extents* are a real indirect read — one structure per
        // bucket, written by the same pass. They are in a **different buffer**
        // from the arguments above and that separation is load-bearing: a
        // resource is in exactly one state per pass and these two are in
        // different ones. They share a buffer with the counts instead, which
        // this path does not read at all — see [`GeneratedDraws::counts`].
        let pass = pass
            .read_buffer(draws.args_id)
            .use_buffer(draws.counts_id, ResourceState::IndirectArgument);
        // The amplification stage counts its survivors into the culling
        // statistics, which the draw-argument pass read a moment ago — so this
        // is a write-after-read the graph has to order, and declaring it is
        // the whole of how it learns to.
        //
        // The LOD hysteresis state is read here and written by the
        // draw-argument pass a moment ago. Declaring it is what orders the two
        // — and what puts it back into `ShaderReadWrite` at the end of the
        // graph, which is where the next frame's draw-argument pass expects to
        // find it.
        //
        // **Declared on the whole mesh path, not only where there is an
        // amplification stage**, because that is where the bind group now
        // names both — see the layout, which is where the Metal argument-table
        // arithmetic that forced it is argued. A buffer bound writable and
        // never transitioned is a descriptor in the wrong resource state, which
        // is what the graph exists to prevent.
        pass.use_buffer(draws.visible_count_id, ResourceState::ShaderReadWrite)
            .read_buffer(draws.group_state_id)
    } else {
        pass.use_buffer(draws.args_id, ResourceState::IndirectArgument)
            .use_buffer(draws.counts_id, ResourceState::IndirectArgument)
    }
}

/// What [`ForwardRenderer::add_frame_passes`] resolved before anything was
/// recorded: the extents, the frame slot and the checked secondary views.
struct FrameSetup<'v> {
    target: ImageId,
    target_extent: (u32, u32),
    extent: (u32, u32),
    upscaling: bool,
    frame: usize,
    instance_count: u32,
    emit: EmitTail,
    skinning: Option<&'v Skinning>,
    views: &'v [ViewTarget],
    secondary: Vec<(ViewTarget, (u32, u32))>,
}

/// The resources a frame's scene passes read, imported before any pass that
/// names them is recorded.
struct FrameResources {
    tile_selection: Vec<BufferId>,
    probe_buffer: BufferHandle,
    probe_table: BufferId,
    occlusion_placeholder: ImageId,
    contact_placeholder: ImageId,
    pages: MaterialPages,
    effects: RenderEffects,
    draws_sky: bool,
    water: Option<WaterFrame>,
    grass: Option<GrassFrame>,
    draws_atlas_view: bool,
}

/// What the shadow pass returned for the passes recorded after it.
struct ShadowPassOutput {
    atlas: ImageId,
    draws: u64,
    tile_clears: u64,
    rsm_images: Option<RsmImages>,
}

/// What the frame's scene passes left for the view passes.
struct FramePassValues {
    resources: FrameResources,
    partitions: FramePartitions,
    skinned: Option<BufferId>,
    shadow_atlas: ImageId,
    probe_visibility: ImageViewHandle,
}

/// What the frame's partitions left for every view's passes.
struct FramePartitions {
    wireframe: Option<SidedPipelines>,
    prepass_partitions: Vec<BucketDraws>,
    color_partitions: Vec<BucketDraws>,
}

impl ForwardRenderer {
    /// `draws` split by the **whole** material mode, each partition under the
    /// depth-only pipeline that honours it — what the depth prepass and every
    /// shadow view record instead of one call list under one pipeline.
    ///
    /// Four pipelines for [`DEPTH_MODES`]' four values, which is what makes the
    /// split total: the opaque buckets are drawn with
    /// [`shadow_pipeline`](ShadowState::shadow_pipeline) — `depthVertexMain` and no
    /// fragment stage — the masked ones with
    /// [`depth_masked_pipeline`](Self::depth_masked_pipeline), which can
    /// `discard`, and each of those has a [`CullMode::None`] twin for the
    /// buckets whose material is double-sided. A scene with one cutout in it
    /// pays a fragment stage for that mesh's draws and for no others; before
    /// this it paid for the whole frame, which on lavapipe roughly doubled the
    /// prepass and added two thirds to the shadow pass.
    ///
    /// **Both depth passes and not just the atlas.** A double-sided plate whose
    /// back face the prepass culled writes no depth there, so the colour pass's
    /// `GreaterOrEqual` test against it rejects the fragment and the surface is
    /// missing from the frame; and a cascade that culled it casts no shadow.
    pub(super) fn depth_partitions(&self, draws: &BucketDraws) -> Vec<BucketDraws> {
        self.partitions(
            draws,
            mesh::GpuMaterial::MODE_MASK,
            &[
                (DEPTH_MODES[0], Some(self.shadow.shadow_pipeline.single)),
                (
                    DEPTH_MODES[1],
                    self.depth_masked_pipeline.map(|masked| masked.single),
                ),
                (DEPTH_MODES[2], self.shadow.shadow_pipeline.double),
                (
                    DEPTH_MODES[3],
                    self.depth_masked_pipeline.and_then(|masked| masked.double),
                ),
            ],
        )
    }

    /// `draws` split by the material's **side** alone, each partition under the
    /// matching half of `pipelines` — what the colour pass and the two
    /// reflective shadow maps record.
    ///
    /// Two partitions where [`depth_partitions`](Self::depth_partitions) has
    /// four, and the difference is the whole of what these passes do not care
    /// about: their pipelines carry a fragment stage either way and cut the
    /// alpha mask inside it, so a masked bucket and an opaque one are the same
    /// draw here. What they cannot express inside the stage is the cull mode.
    pub(super) fn sided_partitions(
        &self,
        draws: &BucketDraws,
        pipelines: SidedPipelines,
    ) -> Vec<BucketDraws> {
        self.partitions(draws, mesh::GpuMaterial::DOUBLE_SIDED, &pipelines.by_side())
    }

    /// The most passes [`add_passes`](Self::add_passes) adds to one frame.
    ///
    /// [`DrawGen::MAX_PASSES`] per cull — the camera's, and one per shadow cull
    /// beside it — plus [`LightGrid::MAX_PASSES`] for the froxel grid and the
    /// passes that draw. **A ceiling, not a count**: a frame whose shadow slots
    /// are not all filled runs fewer culls, which is what makes a free tile
    /// free.
    ///
    /// Derived rather than written down, because a number written down is one
    /// that stops matching the frame the day a pass is added — which is exactly
    /// how the samples' hand-picked `8` came to time the first eight passes of a
    /// fourteen-pass frame. A caller sizing
    /// [`PassTimers`](crate::timing::PassTimers) wants
    /// [`MAX_TIMED_PASSES`](crate::timing::MAX_TIMED_PASSES), which adds this to
    /// what the overlay renderers record.
    pub const MAX_PASSES: u32 = DrawGen::MAX_PASSES * (1 + SHADOW_CULLS as u32)
        + DrawGen::LATE_PASSES
        + LightGrid::MAX_PASSES
        + RENDER_PASSES;

    /// Adds the forward and tonemap passes to `graph`, rendering into `target`,
    /// and returns the HDR scene target they went through.
    ///
    /// `target` is normally the imported swapchain image. Everything else — the
    /// HDR scene colour, the depth buffer, and every barrier between them — is
    /// the graph's.
    ///
    /// The returned [`ImageId`] is the `Rgba16Float` frame the tonemap read:
    /// the scene colour **with the screen-space reflections already added**, not
    /// the target the forward pass wrote. A caller that wants to add a pass of
    /// its own after the tonemap — a debug overlay, or a readback proving the
    /// HDR range is real — declares a read of it and the graph works out the
    /// transition, exactly as it does for the tonemap.
    ///
    /// The two are the same description and different images, which is the
    /// design's off-switch as data rather than as a branch: a frame with
    /// [`RenderEffects::REFLECTIONS`] off adds neither pass, returns the forward
    /// pass's own id, and is bit-identical.
    ///
    /// # Which passes this adds is [`effects`](Self::effects)
    ///
    /// Resolved by the [`begin_frame`](Self::begin_frame) that opened this frame
    /// and read here — see [`crate::effects`] for the four layers and for what
    /// each toggle removes. Every effect is on by default, which is the frame
    /// every caller drew before the toggles existed.
    ///
    /// A switched-off effect is **fewer passes and one different bound
    /// descriptor**, never a shader permutation: the shadow atlas keeps its
    /// reversed-Z clear and reads as fully lit, the occlusion binding falls back
    /// to the renderer's white 1×1, and the reflection pair simply is not there.
    ///
    /// # The ground grid comes last, and after the tonemap
    ///
    /// [`set_ground_grid`](Self::set_ground_grid) is what puts it in the frame,
    /// and it is off by default. When it is on, its pass is added **after** the
    /// tonemap and writes `target` rather than the HDR scene colour, depth-tested
    /// against the scene depth: the grid is reference chrome, and a grid drawn
    /// before the tonemap would be exposed and tonemapped like geometry, so its
    /// colour would move with how bright the scene is. See [`crate::grid`].
    ///
    /// # `pool` is where the shadow atlas's incoming state comes from
    ///
    /// It must be the same pool the caller is about to
    /// [`compile`](RenderGraph::compile) and
    /// [`execute`](crate::CompiledGraph::execute) against, because the atlas and
    /// its placeholder are imports this renderer owns across frames and the
    /// pool's ledger is the record of what the last executed graph left them in
    /// — [`TransientPool::imported_image_use`], with [`None`] read as
    /// [`ResourceState::Undefined`]. Reading it here rather than carrying a
    /// field of our own is what keeps the declaration and the audit
    /// ([`InitialClaim::Tracked`]) one answer instead of two that drift: a frame
    /// whose `compile` fails is a frame that never ran, and a field advanced at
    /// build time would already have moved on without it.
    ///
    /// # Panics
    ///
    /// If `extent` is not the extent the [`begin_frame`](Self::begin_frame)
    /// that opened this frame was handed: the frame's internal extent, its
    /// blocks and the passes it builds were all decided there.
    pub fn add_passes<'a>(
        &'a mut self,
        graph: &mut RenderGraph<'a>,
        pool: &TransientPool,
        target: ImageId,
        extent: (u32, u32),
    ) -> ImageId {
        self.add_frame_passes(
            graph,
            pool,
            FrameTargets::primary(target, extent, None),
            |_, _| {},
        )
    }

    /// [`add_passes`](Self::add_passes) for a frame that **skins**: the same
    /// frame with `skinning`'s dispatch in front of every pass that draws.
    ///
    /// # This takes the pass rather than its [`BufferId`], and that is the point
    ///
    /// [`Skinning::add_pass`] hands back the id of the vertex pool so that a
    /// mesh pass can declare a read of it and be ordered after the dispatch. The
    /// obvious seam is therefore an id parameter here — and it is the wrong one,
    /// because every way of getting it wrong is silent. A caller can pass the id
    /// of a *different* import, add the skinning pass after this one, or not add
    /// it at all, and in each case the graph orders nothing, the draws read the
    /// region before the compute write has been made visible, and what comes out
    /// is a mesh that flickers between two poses on hardware and looks perfect
    /// under a validation layer.
    ///
    /// So this takes the [`Skinning`] and **adds the pass itself**, first, with
    /// this renderer's own frame slot, and declares the read on the three passes
    /// that pull vertices out of the pool — the shadow atlas, the depth prepass
    /// and the forward pass. There is no order for a caller to get right,
    /// because there is only one call.
    ///
    /// A frame whose [`begin_skinned_frame`](Self::begin_skinned_frame) was
    /// handed no ranges adds no dispatch and no declarations, and is the frame
    /// [`add_passes`](Self::add_passes) would have built. So is one whose every
    /// range was dropped because nothing the frame draws can read it — see
    /// [`set_skinning_culls`](Self::set_skinning_culls).
    ///
    /// # It records one pass more than [`MAX_PASSES`](Self::MAX_PASSES)
    ///
    /// That constant is the bound on [`add_passes`](Self::add_passes) and stays
    /// so; the skinning dispatch is [`Skinning::MAX_PASSES`], and
    /// [`MAX_TIMED_PASSES`](crate::timing::MAX_TIMED_PASSES) — what a caller
    /// sizes [`PassTimers`](crate::PassTimers) with — already sums the two.
    ///
    /// # Panics
    ///
    /// If `extent` is not the extent the [`begin_skinned_frame`](Self::begin_skinned_frame)
    /// that opened this frame was handed: the frame's internal extent, its
    /// blocks and the passes it builds were all decided there.
    pub fn add_skinned_passes<'a>(
        &'a mut self,
        graph: &mut RenderGraph<'a>,
        pool: &TransientPool,
        target: ImageId,
        extent: (u32, u32),
        skinning: &Skinning,
    ) -> ImageId {
        self.add_frame_passes(
            graph,
            pool,
            FrameTargets::primary(target, extent, Some(skinning)),
            |_, _| {},
        )
    }

    /// [`add_skinned_passes`](Self::add_skinned_passes) with one game-owned
    /// overlay inserted after the display-space frame is complete and before
    /// antialiasing or render-scale reconstruction.
    ///
    /// The callback receives the display target and its matching scene depth
    /// attachment at the internal render extent. It may add graph passes that
    /// sample `display` and attach `depth` read-only; it must leave both images
    /// in states its declarations name. The forward renderer continues with its
    /// existing resolve and upscale passes after the callback returns.
    ///
    /// # Panics
    ///
    /// On [`add_skinned_passes`](Self::add_skinned_passes)' terms.
    pub fn add_skinned_passes_with_overlay<'a, F>(
        &'a mut self,
        graph: &mut RenderGraph<'a>,
        pool: &TransientPool,
        target: ImageId,
        extent: (u32, u32),
        skinning: &Skinning,
        overlay: F,
    ) -> ImageId
    where
        F: FnOnce(&mut RenderGraph<'a>, ForwardOverlayTargets),
    {
        self.add_frame_passes(
            graph,
            pool,
            FrameTargets::primary(target, extent, Some(skinning)),
            overlay,
        )
    }

    /// [`add_skinned_passes_with_overlay`](Self::add_skinned_passes_with_overlay)
    /// for a frame that also draws secondary views — see
    /// [`create_view`](Self::create_view).
    ///
    /// **The scene's passes are recorded once**: one skinning dispatch (where
    /// `skinning` is `Some`), one shadow atlas, one probe gather. Then each view
    /// in `views` records its own cull, clustering and frame into its own
    /// target, and the primary camera's frame into `target` comes last — so
    /// `overlay` may read a view's target, which is already drawn by then.
    ///
    /// Every view named must have been begun this frame by
    /// [`begin_view`](Self::begin_view).
    ///
    /// # Panics
    ///
    /// If a [`ViewTarget`] in [`FrameTargets::views`] names [`ViewId::PRIMARY`],
    /// a view this renderer did not build, a view not begun this frame, or a
    /// view twice — or if [`FrameTargets`]' extent is not the one the frame's
    /// [`begin_frame`](Self::begin_frame) was handed, or a view's is not the
    /// one its [`begin_view`](Self::begin_view) was.
    pub fn add_passes_with_views<'a, F>(
        &'a mut self,
        graph: &mut RenderGraph<'a>,
        pool: &TransientPool,
        frame: FrameTargets<'_>,
        overlay: F,
    ) -> ImageId
    where
        F: FnOnce(&mut RenderGraph<'a>, ForwardOverlayTargets),
    {
        self.add_frame_passes(graph, pool, frame, overlay)
    }

    /// The body of every `add_*passes` entry point, which differ in their
    /// arguments and in nothing else.
    fn add_frame_passes<'a, F>(
        &'a mut self,
        graph: &mut RenderGraph<'a>,
        pool: &TransientPool,
        frame: FrameTargets<'_>,
        overlay: F,
    ) -> ImageId
    where
        F: FnOnce(&mut RenderGraph<'a>, ForwardOverlayTargets),
    {
        let setup = self.check_frame_views(frame);

        // **The skinning dispatch, before anything else is added.** It imports
        // the vertex pool and hands back that node's id; every pass below that
        // pulls vertices declares a read of it, and the graph is what turns the
        // two declarations into the barrier between the compute write and the
        // draws. `None` is a frame with nothing to skin, which adds no pass and
        // declares nothing — see `Skinning::add_pass`.
        //
        // **Less the regions nothing this frame draws**, decided here rather
        // than at `begin_skinned_frame` because only now has every view the
        // frame records been begun — see `cull_skinned_regions`.
        let skinned = self.dispatch_frame_skinning(graph, &setup);

        // The camera's cull dispatch and the draw-argument dispatch, and the
        // light clustering after them — before anything draws, and before the
        // shadow atlas, which is where they always ran. See [`View::add_cull`].
        let cull = self
            .primary
            .add_cull(graph, pool, setup.frame, setup.instance_count);

        let resources = self.import_frame_resources(graph, &setup);
        let shadow = self.record_shadow_pass(graph, pool, &resources, skinned);

        let partitions = self.record_frame_counters(&resources, &setup, &shadow);

        // --- the probe gather ---
        //
        // The irradiance probes' updater, second half: the map
        // the pass above drew, read into every row of the table. **Here rather
        // than beside that pass** because the write is `&mut` — the group naming
        // the map's transient views is cached across frames, and a group naming a
        // transient cannot be built where the others are; see
        // [`crate::ssao::cached_group`].
        //
        // It is before the depth prepass and the forward pass, which is the
        // ordering that matters: both declare a read of these rows, so the graph
        // barriers this write against them.
        //
        // Which map layer a row is weighed against is the row's own index, so
        // the view is resolved exactly as the drawing passes resolve it — the
        // placeholder until `capture_probe_visibility` has run, and off entirely
        // where `r_probe_visibility` is off. A gather against the placeholder
        // occludes nothing, which is the honest answer for a scene that never
        // captured.
        let ShadowPassOutput {
            atlas: shadow_atlas,
            rsm_images,
            ..
        } = shadow;
        let probe_visibility_view = match &self.probe_visibility {
            Some(captured) if crate::probe_visibility::enabled() => captured.view,
            _ => self.probe_visibility_placeholder.view,
        };
        let frame = self.frame;
        let draws_atlas_view = resources.draws_atlas_view;
        let probe_table = resources.probe_table;
        let passes = self.frame_passes(
            &setup,
            FramePassValues {
                resources,
                partitions,
                skinned,
                shadow_atlas,
                probe_visibility: probe_visibility_view,
            },
        );
        add_probe_gather_pass(
            graph,
            &mut self.probe_gather,
            frame,
            probe_visibility_view,
            rsm_images,
            probe_table,
        );
        // From here the frame is borrowed field by field, because every view's
        // passes hold its own caches for the life of the graph.
        let Self {
            primary,
            views: built,
            debug_draw,
            ground_grid,
            ground_grid_on,
            atlas_viewer,
            cull_stats,
            ..
        } = self;

        // **Every secondary view before the primary camera's frame**, so a pass
        // the primary records — an overlay compositing a scope's picture onto
        // the lens it is seen through — reads a view that is already drawn. Each
        // records its whole frame straight through: its own cull, its own
        // clustering, and every pass the primary records after them, against the
        // atlas and the probe rows the scene passes above left behind.
        add_secondary_view_passes(built, graph, pool, &passes, &setup);

        // The statistics buffer's id, read before the cull moves into the pass
        // recording below: the copy that reads it is the frame's last pass.
        let stats_id = cull.generated.visible_count_id;
        let tonemapped = primary.add_passes(
            graph,
            &passes,
            cull,
            ViewOutput {
                target: setup.target,
                target_extent: setup.target_extent,
                extent: setup.extent,
            },
            Overlays {
                debug_draw: Some(debug_draw),
                ground_grid: ground_grid.as_ref().filter(|_| *ground_grid_on),
                atlas_viewer: atlas_viewer.as_mut().filter(|_| draws_atlas_view),
            },
            overlay,
        );

        // **Last, and that is the point.** Three passes add to the statistics
        // buffer — the cull dispatch, the light grid's overflow counter and the
        // amplification stage inside the forward pass — so a copy scheduled any
        // earlier would take a total the frame had not finished writing. The
        // graph puts it in `TransferSrc` for this and back into the state the
        // next frame on this slot imports it in; there is not a barrier written
        // here.
        if let Some(stats) = cull_stats.as_mut() {
            stats.add_copy_pass(graph, stats_id);
        }

        tonemapped
    }

    /// Destructures a frame's targets, asserts the extent it was opened at, and
    /// checks every secondary view before anything of theirs is recorded.
    fn check_frame_views<'v>(&self, frame: FrameTargets<'v>) -> FrameSetup<'v> {
        let FrameTargets {
            target,
            extent,
            skinning,
            views,
        } = frame;
        // **From here down `extent` is the extent the frame is *drawn* at**,
        // which is the caller's at a render scale of `1.0` and smaller below it.
        // Every use of it in this function sizes a transient, and every one of
        // those transients belongs to the internal frame; `target` is the only
        // thing here at the caller's extent, and it is an id whose image already
        // knows how big it is. `begin_frame_body` shadows it the same way and
        // for the same reason, so the two halves of a frame cannot disagree.
        //
        // `upscaling` is derived from the two extents rather than from the scale
        // itself, which is what makes it exact: a target small enough that the
        // scaled extent rounds back onto it adds no pass, because there would be
        // nothing for the pass to do.
        //
        // **Both are the ones `begin_frame` froze** — see
        // [`View::frame_extent`]. A render scale moved since then is the next
        // frame's, on [`Self::set_render_scale`]'s word, and a target of
        // another size is refused rather than drawn out of blocks and passes
        // decided for this one.
        assert_eq!(
            extent, self.primary.frame_target_extent,
            "`add_passes` was handed a target of {extent:?}, and the `begin_frame` that \
             opened this frame one of {:?}: hand both the same extent",
            self.primary.frame_target_extent
        );
        let target_extent = extent;
        let extent = self.primary.frame_extent;
        let upscaling = extent != target_extent;
        let frame = self.frame;
        let instance_count = self.instances.slot_count();
        let emit = self.emit;

        // Every secondary view the caller asked for, checked before anything of
        // theirs is recorded: a view that does not exist, or one nothing began
        // this frame, would draw out of blocks written for some other frame.
        let secondary: Vec<(ViewTarget, (u32, u32))> = views
            .iter()
            .map(|view| {
                assert!(
                    view.view != ViewId::PRIMARY,
                    "the primary camera draws into the target `add_passes_with_views` takes, \
                     not into a `ViewTarget`"
                );
                let built = self
                    .views
                    .get(view.view.index() - 1)
                    .and_then(Option::as_ref)
                    .unwrap_or_else(|| panic!("{:?} is not a view this renderer built", view.view));
                assert_eq!(
                    built.begun, self.frame_serial,
                    "{:?} was not begun this frame; call `begin_view` after `begin_frame`",
                    view.view
                );
                assert!(
                    views.iter().filter(|other| other.view == view.view).count() == 1,
                    "{:?} was named twice in one frame",
                    view.view
                );
                assert_eq!(
                    view.extent, built.frame_target_extent,
                    "{:?} was handed a target of {:?} here and one of {:?} by `begin_view`: \
                     hand both the same extent",
                    view.view, view.extent, built.frame_target_extent
                );
                (*view, built.frame_extent)
            })
            .collect();

        FrameSetup {
            target,
            target_extent,
            extent,
            upscaling,
            frame,
            instance_count,
            emit,
            skinning,
            views,
            secondary,
        }
    }

    /// Records the skinning dispatch where a frame skins, less the regions
    /// nothing this frame draws.
    fn dispatch_frame_skinning(
        &mut self,
        graph: &mut RenderGraph<'_>,
        setup: &FrameSetup<'_>,
    ) -> Option<BufferId> {
        setup.skinning.and_then(|skinning| {
            self.cull_skinned_regions(skinning.planned_regions(setup.frame), setup.views);
            let cull = &self.skin_cull;
            skinning.add_pass_where(graph, setup.frame, |region| !cull.skips(region))
        })
    }

    /// Imports every resource the frame's scene passes read, after the camera's
    /// cull and before the shadow pass.
    fn import_frame_resources(
        &self,
        graph: &mut RenderGraph<'_>,
        setup: &FrameSetup<'_>,
    ) -> FrameResources {
        let frame = setup.frame;
        // LOD's record of each cascade's cut. Each is written by exactly one
        // mesh pass, so what the graph orders here is this frame's write
        // against the next frame's use of the same slot. Each arrives in the
        // state the previous frame left it in, which is the one declared as
        // final.
        let tile_selection: Vec<BufferId> = self
            .shadow
            .shadow_selection
            .get(frame)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(tile, &buffer)| {
                import_read_write(graph, &format!("shadow-selection-{tile}"), buffer)
            })
            .collect();

        // **This frame's slot of the probe ring**, which is the buffer every
        // one of this frame's bind groups names — see [`crate::probe`] for why
        // there is more than one. Imported in `ShaderRead` and handed back in
        // it: the build's staging copy left it there and no pass in the frame
        // writes it yet.
        let probe_buffer = self.probes.buffer(frame);
        let probe_table = graph.import_buffer(
            "probes",
            ImportedBuffer {
                buffer: probe_buffer,
                initial: ResourceState::ShaderRead,
                final_state: ResourceState::ShaderRead,
            },
        );

        // The occlusion placeholder, imported once and read by every pass whose
        // bind group names it: the shadow pass's views, the depth prepass's copy
        // of the camera's group, and — on a frame drawing without
        // `RenderEffects::AMBIENT_OCCLUSION` — the forward pass itself. It was
        // uploaded at build, so it is already in `ShaderRead` and the graph has
        // nothing to transition; declaring it is what keeps that true if a later
        // pass wants it in some other state.
        let occlusion_placeholder = graph.import_image(
            "ssao-placeholder",
            ImportedImage {
                image: self.ambient_occlusion_placeholder.image,
                view: self.ambient_occlusion_placeholder.view,
                format: Format::R8Unorm,
                extent: (1, 1),
                initial: ResourceState::ShaderRead,
                claim: InitialClaim::Tracked,
                final_state: ResourceState::ShaderRead,
            },
        );

        // The contact-shadow placeholder, imported beside the occlusion one and
        // on its terms exactly: every group of the mesh layout names this
        // binding, and on a frame drawing without `RenderEffects::CONTACT_SHADOWS`
        // it is what the forward pass binds.
        let contact_placeholder = graph.import_image(
            "contact-shadows-placeholder",
            ImportedImage {
                image: self.contact_shadow_placeholder.image,
                view: self.contact_shadow_placeholder.view,
                format: Format::R8Unorm,
                extent: (1, 1),
                initial: ResourceState::ShaderRead,
                claim: InitialClaim::Tracked,
                final_state: ResourceState::ShaderRead,
            },
        );

        // The base-colour page, in every bind group of `mesh_layout` and so
        // read by all three of the passes that draw geometry. Like the
        // placeholder above it is already in `ShaderRead` and the graph has
        // nothing to transition on a frame nothing writes it — **the
        // declaration is for the frames something does**. A caller that copies a
        // render-to-texture view into one of its layers imports the same handle,
        // gets this same id back (`RenderGraph::import_image`), and the graph
        // then has an edge to order its write against these reads. Without the
        // declaration there is no such edge: the page is bound out of a
        // descriptor the graph never hears about, and a copy scheduled anywhere
        // but the tail of the frame leaves it in `TransferDst` for the passes
        // that sample it.
        let base_color_page =
            graph.import_image(Self::BASE_COLOR_PAGE_LABEL, self.base_color_page_import());
        // The normal page beside it, declared for exactly the reason above: it
        // is in every group of `mesh_layout` too, so a caller copying into one
        // of its layers needs the same edge against these draws.
        let normal_page = graph.import_image(Self::NORMAL_PAGE_LABEL, self.normal_page_import());
        // The other two material pages beside them, declared for exactly the
        // same reason: both are in every group of `mesh_layout`, so a caller
        // copying into one of their layers needs the same edge against these
        // draws.
        let mro_page = graph.import_image(Self::MRO_PAGE_LABEL, self.mro_page_import());
        let emissive_page =
            graph.import_image(Self::EMISSIVE_PAGE_LABEL, self.emissive_page_import());

        // What this frame draws, resolved by the `begin_frame` that opened it —
        // see [`crate::effects`]. Read once here so every conditional below is
        // about one value rather than about four reads of a field.
        let effects = self.frame_effects;
        // Read here for `effects`' reason and for one more: the passes below
        // borrow `self` field by field, and a `&self` method called between
        // them would borrow the whole of it.
        let draws_sky = self.draws_sky();
        // What the frame's water draws, or `None` for a frame with none — read
        // here for `draws_sky`'s reason, and the same value every view records
        // from.
        let water = self.water.frame(frame);
        // The same, for the grass field, as `begin_frame` froze it: the value
        // every view's passes were built and its blocks written for.
        let grass = self.frame_grass;
        // Whether this frame ends by drawing the shadow atlas over itself — the
        // resolved view rather than the switch, so a caller who left the atlas
        // up and then asked for normals gets normals — as `begin_frame` froze
        // it, because that call built the viewer and wrote its block.
        let draws_atlas_view = self.frame_atlas_view;

        let pages = MaterialPages {
            base_color: base_color_page,
            normal: normal_page,
            mro: mro_page,
            emissive: emissive_page,
        };
        FrameResources {
            tile_selection,
            probe_buffer,
            probe_table,
            occlusion_placeholder,
            contact_placeholder,
            pages,
            effects,
            draws_sky,
            water,
            grass,
            draws_atlas_view,
        }
    }

    /// Records the shadow atlas and the probe updater's maps, and returns what
    /// the passes below them draw from.
    fn record_shadow_pass(
        &self,
        graph: &mut RenderGraph<'_>,
        pool: &TransientPool,
        resources: &FrameResources,
        skinned: Option<BufferId>,
    ) -> ShadowPassOutput {
        let (atlas, draws, tile_clears, rsm_images) = self.add_shadow_pass(
            graph,
            pool,
            &resources.tile_selection,
            ShadowReads {
                occlusion_placeholder: resources.occlusion_placeholder,
                pages: resources.pages,
                skinned,
                probes: resources.probe_table,
            },
        );
        ShadowPassOutput {
            atlas,
            draws,
            tile_clears,
            rsm_images,
        }
    }

    /// Runs the frame's bucket partitions and records what this frame submits,
    /// before any view's passes are recorded.
    fn record_frame_counters(
        &mut self,
        resources: &FrameResources,
        setup: &FrameSetup<'_>,
        shadow: &ShadowPassOutput,
    ) -> FramePartitions {
        let extent = setup.extent;
        let upscaling = setup.upscaling;
        let frame = setup.frame;
        let emit = setup.emit;
        let effects = resources.effects;
        let draws_sky = resources.draws_sky;
        let water = resources.water.as_ref();
        let grass = resources.grass;
        let draws_atlas_view = resources.draws_atlas_view;
        // The wireframe twin where a caller switched the view on, and `None`
        // everywhere else — see `set_wireframe`. Written on `ground_grid`'s
        // terms, and the `filter` is what keeps "switched on" from outrunning
        // "built": the field is only `Some` after a build that succeeded.
        //
        // The depth prepass below takes the depth-only pipeline and is untouched
        // by this, which is the half that makes a wireframe frame legible: the
        // occlusion pair still reads solid depth. **It is also what makes this
        // one variable rather than two**: the colour pass's depth attachment
        // branches on it as well, because a wireframe is not the geometry the
        // prepass drew — see `MeshModules::color_depth_stencil`.
        let wireframe = self.wireframe_pipeline.filter(|_| self.wireframe_on);
        let bucket_draws = BucketDraws {
            // Replaced per partition below, in both passes that draw this list —
            // see [`ForwardRenderer::sided_partitions`] and
            // [`ForwardRenderer::depth_partitions`]. The field is what the
            // partitions inherit everything else from.
            pipeline: self.mesh_pipeline.single,
            layout: self.mesh_pipeline_layout,
            indices: self.pool.index_buffer(),
            emit,
            calls: self
                .bucket_constants
                .iter()
                .enumerate()
                .map(|(bucket, constant_offset)| {
                    let bucket = u32::try_from(bucket)
                        .unwrap_or_else(|_| unreachable!("a fixed table of a few buckets"));
                    (
                        *constant_offset,
                        self.primary.draws.args_offset(bucket),
                        self.primary.draws.count_offset(bucket),
                        self.primary.draws.mesh_args_offset(bucket),
                    )
                })
                .collect(),
            region_step: self.region_step,
            // Packed per partition, where the partition's buckets are known.
            ranges: None,
            flat: None,
        };

        // Every draw this frame records: the shadow pass's, one per bucket — or
        // per range of buckets, or per partition behind a task stage — in
        // **each** of the depth prepass and the forward pass, and one full-screen
        // triangle per full-screen pass. Assigned before the passes below borrow
        // the fields they need, so it is the count for the frame being built
        // rather than the one before it — and off this frame's resolved effects
        // rather than off a constant, so a switched-off effect's triangle is not
        // counted as submitted.
        //
        // The ground grid is added on top rather than folded into
        // `fullscreen_passes`: it is not a [`RenderEffects`] bit and is not
        // resolved by the toggle order — it is a caller's opt-in, off by
        // default — so what decides it is the field and not this frame's
        // effects.
        self.recorded_fullscreen = fullscreen_passes(effects, extent, upscaling, self.frame_ssao_blurs)
                + u64::from(self.ground_grid().is_some() && !draws_atlas_view)
                + if draws_sky { SkyPass::PASSES } else { 0 }
                // The composite on an atmosphere frame whose fog effect is off,
                // on the sky's terms: it is there for the air in front of the
                // scene, which the atmosphere decides and no effect bit does.
                // With the effect on, `fullscreen_passes` already counted it.
                + if self.primary.frame_aerial
                    && !effects.contains(RenderEffects::VOLUMETRIC_FOG)
                {
                    u64::from(Volumetric::COMPOSITE_PASSES)
                } else {
                    0
                }
                // The water copy's triangle, on the sky's terms: content rather
                // than an effect bit, so the bodies decide it.
                + if water.is_some() { Water::FULLSCREEN_PASSES } else { 0 }
                // The atlas viewer, on the ground grid's terms: not an effect
                // bit and not resolved by the toggle order, so what decides it
                // is the debug view and not this frame's effects. It *replaces*
                // the tonemap `fullscreen_passes` counted and the grid above —
                // see `View::add_passes` — so its passes stand in for the one.
                + if draws_atlas_view {
                    u64::from(AtlasView::PASSES) - 1
                } else {
                    0
                };
        // The debug draw layer's own call, on the ground grid's terms: not an
        // effect bit, and decided by whether this frame's slot has a segment in
        // it. One direct draw of one instance covering every segment appended,
        // which is why it joins the full-screen triangles rather than the
        // indirect draws — `counters` counts both as submitted *and* drawn,
        // because the CPU knows what they cover.
        self.recorded_debug_draw = u64::from(self.debug_draw.records_pass(frame));
        // The shadow pass's tile resets, on the same terms: one over-sized
        // triangle of one instance per tile it redrew, and none at all on a
        // frame that cleared the whole attachment — see
        // [`MeshModules::depth_clear_pipeline`].
        self.recorded_tile_clears = shadow.tile_clears;
        // One indexed draw per body the frame's water holds.
        self.recorded_water_draws = water.map_or(0, |water: &WaterFrame| water.draws.len() as u64);
        // One indirect draw per tile slot the frame's field holds, per look it
        // draws.
        self.recorded_grass_draws = grass.as_ref().map_or(0, |grass: &GrassFrame| {
            u64::from(grass.slots) * u64::from(grass.draws_per_slot())
        });
        // The late depth prepass is a third list of calls, on a frame whose
        // camera culls in two phases.
        let camera_passes: u64 = if self.primary.draws.frame_mode(frame)
            == crcbl_shaders::draw_gen::DrawMode::Occlusion
        {
            3
        } else {
            2
        };
        let prepass_partitions = self.depth_partitions(&bucket_draws);
        // And the colour pass's own split, which is by **side** alone: its
        // pipeline has a fragment stage either way, so an alpha mask is nothing
        // it has to route around and a cull mode is. The wireframe twin pair
        // substitutes for the shaded one here exactly as the single pipeline
        // used to.
        let color_partitions =
            self.sided_partitions(&bucket_draws, wireframe.unwrap_or(self.mesh_pipeline));
        // Off the partitions the passes below record, because where a call
        // draws a range of buckets the two splits pack into different numbers
        // of ranges — see [`BucketDraws::call_count`].
        let calls = |partitions: &[BucketDraws]| -> u64 {
            partitions.iter().map(BucketDraws::call_count).sum()
        };
        self.recorded_draws = shadow.draws
            + (camera_passes - 1) * calls(&prepass_partitions)
            + calls(&color_partitions)
            + self.recorded_grass_draws
            + self.direct_draws();
        FramePartitions {
            wireframe,
            prepass_partitions,
            color_partitions,
        }
    }

    /// Assembles the frame's scene-pass values for every view's passes.
    fn frame_passes(&self, setup: &FrameSetup<'_>, values: FramePassValues) -> FramePasses {
        let FramePassValues {
            resources,
            partitions,
            skinned,
            shadow_atlas,
            probe_visibility,
        } = values;
        let FrameResources {
            probe_buffer,
            probe_table,
            occlusion_placeholder,
            contact_placeholder,
            pages,
            draws_sky,
            water,
            grass,
            ..
        } = resources;
        let FramePartitions {
            wireframe,
            prepass_partitions,
            color_partitions,
        } = partitions;
        FramePasses {
            slot: setup.frame,
            emit: setup.emit,
            target_format: self.target_format,
            ssao_blurs: self.frame_ssao_blurs,
            draws_sky,
            water,
            grass,
            skinned,
            probe_buffer,
            probe_table,
            occlusion_placeholder,
            contact_placeholder,
            pages,
            shadow_atlas,
            probe_visibility,
            mesh_layout: self.mesh_layout,
            wireframe,
            prepass_partitions,
            color_partitions,
            tonemap: TonemapPipeline {
                sampler: self.sampler,
                layout: self.tonemap_layout,
                pipeline_layout: self.tonemap_pipeline_layout,
                pipeline: self.tonemap_pipeline,
            },
        }
    }
}

/// Records the probe gather that reads the maps the shadow pass drew.
fn add_probe_gather_pass<'a>(
    graph: &mut RenderGraph<'a>,
    gather: &'a mut Option<ProbeGather>,
    frame: usize,
    probe_visibility_view: ImageViewHandle,
    rsm_images: Option<RsmImages>,
    probe_table: BufferId,
) {
    if let Some((gather, images)) = gather.as_mut().zip(rsm_images) {
        gather.add_pass(graph, frame, images, probe_visibility_view, probe_table);
    }
}

/// Records every secondary view's frame, before the primary camera's.
fn add_secondary_view_passes<'a>(
    views: &'a mut [Option<View>],
    graph: &mut RenderGraph<'a>,
    pool: &TransientPool,
    passes: &FramePasses,
    setup: &FrameSetup<'_>,
) {
    for (index, slot) in views.iter_mut().enumerate() {
        let Some((view_target, view_extent)) = setup
            .secondary
            .iter()
            .find(|(view, _)| view.view.index() == index + 1)
        else {
            continue;
        };
        let view = slot
            .as_mut()
            .unwrap_or_else(|| unreachable!("checked against the built views above"));
        let view_cull = view.add_cull(graph, pool, setup.frame, setup.instance_count);
        view.add_passes(
            graph,
            passes,
            view_cull,
            ViewOutput {
                target: view_target.target,
                target_extent: view_target.extent,
                extent: *view_extent,
            },
            Overlays::default(),
            |_, _| {},
        );
    }
}
