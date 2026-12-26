//! The shadow atlas pass, the punctual producer's faces, the tile helpers and
//! the shadow accessors.

use super::*;

/// Everything the shadow atlas owns and remembers: the resources, the
/// pipelines, the cull and view state, and the answers one frame leaves for
/// the next.
///
/// Gathered into one struct so the shadow pass's methods own one piece of
/// state rather than a field apiece on [`ForwardRenderer`].
#[derive(Debug)]
pub(super) struct ShadowState {
    /// The same three numbers the shadow cascades selected under, which is
    /// [`ForwardRenderer::lod_params`] with both budgets scaled by
    /// [`SHADOW_LOD_BIAS`] and the same pixels-per-unit.
    ///
    /// Kept beside the camera's for its reason: a reader comparing the two cuts
    /// takes both pairs from here rather than re-deriving the bias, which would
    /// be comparing two copies of one arithmetic instead of two selections.
    pub(super) shadow_lod_params: [f32; 3],
    /// Every shadow cull this frame redraws, and the probe updater's on a
    /// frame with shadows off: the shadow half of what
    /// [`ForwardRenderer::cull_skinned_regions`] tests a skinned object's
    /// footprint against. Written by `begin_frame_body`.
    pub(super) skin_shadow_reach: Vec<Frustum>,
    /// Whether a point light's six faces cull separately — see
    /// [`set_point_face_culls`](ForwardRenderer::set_point_face_culls).
    pub(super) point_face_culls: bool,
    /// What a test asked every shadow view's uploaded block to be rewritten
    /// with — see
    /// [`set_shadow_view_tamper`](ForwardRenderer::set_shadow_view_tamper).
    /// [`None`] outside a test.
    pub(super) shadow_view_tamper: Option<fn(&mut mesh::FrameUniforms)>,
    /// The shadow atlas: one `D32Float` image holding [`shadow::TILES`] square
    /// tiles in a fixed grid — the sun's cascades first, then one per shadowed
    /// light.
    ///
    /// Owned here rather than created by the graph per frame, because its
    /// extent is a **quality setting and not a window size** — nothing about it
    /// changes on a resize, so a transient would be re-created for no reason
    /// and could not be read back by a test that does not own the graph.
    pub(super) shadow_atlas: ImageHandle,
    pub(super) shadow_atlas_view: ImageViewHandle,
    /// A 1×1 depth image that exists so the depth-only pipeline's bind group can
    /// fill [`bindings::SHADOW_ATLAS_BINDING`] without naming the atlas it is writing.
    ///
    /// Both halves of that sentence are forced:
    ///
    /// * **The slot has to be filled.** Slang's Metal backend materialises every
    ///   global into every entry point — `msl/mesh.metal`'s `vertexMain` takes
    ///   `shadow_atlas [[texture(1)]]` whether it reads it or not — so a
    ///   depth-only pipeline sharing this layout still declares the argument. A
    ///   layout with the slot removed would break Metal alone, on a runner this
    ///   team cannot debug on, which is the trap binding 6's comment already
    ///   records.
    /// * **It cannot be the atlas.** WebGPU refuses a texture that is a render
    ///   attachment and a bind-group resource in the same pass, and the shadow
    ///   pass is exactly that pass.
    ///
    /// Nothing samples it: the shadow pipeline has no fragment stage. It is
    /// brought into the graph beside the atlas so its layout transition is the
    /// graph's like every other, rather than a hand-written barrier.
    pub(super) shadow_placeholder: ImageHandle,
    pub(super) shadow_placeholder_view: ImageViewHandle,
    /// The **comparison** sampler the atlas is read through — hardware PCF.
    pub(super) shadow_sampler: SamplerHandle,
    /// The depth-only pipeline every tile is rendered with — and, driven with
    /// the camera's own draws, the depth prepass's: `mesh.slang`'s
    /// `depthVertexMain` where the geometry comes from a vertex stage, the same
    /// geometry stage as [`ForwardRenderer::mesh_pipeline`] where it comes from
    /// a mesh one, and no fragment stage in either case.
    pub(super) shadow_pipeline: SidedPipelines,
    /// The pipeline that resets one tile of the atlas before it is redrawn, on a
    /// frame that is keeping some of the others — see
    /// [`MeshModules::depth_clear_pipeline`], which is where the whole argument
    /// for it lives.
    pub(super) shadow_clear_pipeline: GraphicsPipelineHandle,
    /// The irradiance probes' reflective shadow map — see
    /// [`MeshModules::rsm_pipeline`]. Built only for a volume that asked for
    /// [`ProbeUpdate::EveryFrame`], beside [`ForwardRenderer::probe_gather`] and
    /// for its reason, and [`None`] everywhere else; the pass that draws the
    /// map is recorded only where this is `Some`.
    pub(super) rsm_pipeline: Option<SidedPipelines>,
    /// Whether cascade 0's view block and cull parameters were written for the
    /// frame being recorded, so the reflective shadow map can be drawn from
    /// them.
    ///
    /// Not [`ShadowState::shadow_group_redrawn`], which is a claim about the
    /// *atlas*: a frame drawing without
    /// [`RenderEffects::SHADOWS`](crate::effects::RenderEffects::SHADOWS) fits
    /// cascade 0 for the map and writes no tile, and overloading that flag would
    /// report a cascade as redrawn when nothing drew it.
    pub(super) rsm_cull_ready: bool,
    /// How far cascade 0 reached on the frame being recorded, which is the
    /// radius of the sphere it was fitted to — `crate::rsm::texel_area` is what
    /// reads it.
    ///
    /// Written by [`ForwardRenderer::begin_frame`] beside the cascade matrices
    /// themselves, rather than recomputed at pass-record time: a frame that
    /// scaled its gather by one cascade's footprint while drawing the map
    /// through another's would be a bounce that is uniformly wrong, and nothing
    /// in the frame could see it.
    pub(super) cascade_reach: f32,
    /// The sun's colour premultiplied by its intensity, this frame.
    ///
    /// The reflective shadow map holds albedo rather than flux — `RsmOutput` in
    /// `mesh.slang` argues why — so this is what the gather multiplies by, and it
    /// is read off the same [`DirectionalLight`] the cascades were fitted to.
    /// The sun's *direction* is not carried beside it: the gather needs none, on
    /// `probe_gather.slang`'s own derivation.
    pub(super) sun_color: Vec3,
    /// One cull and draw-argument pass **per cascade and per shadowed light**,
    /// which is `docs/rendering.md`'s "one cull dispatch per cascade and per
    /// shadowed light against the same pools".
    ///
    /// A whole [`DrawGen`] rather than just its cull half: the shadow pass emits
    /// the same indirect call the colour pass does, so it needs the same
    /// arguments, and there is no "cull only" constructor to reach for. The cost
    /// is [`DrawGen`]'s own buffers and per-instance state — see
    /// [`TileBuffers::group_state`], which is where that price is written down,
    /// and [`SHADOW_CULLS`], which is why a point light has one of these rather
    /// than six.
    ///
    /// **Indexed by cull**: `0..shadow::CASCADES` are the sun's and
    /// [`shadow_cull`] is where a light slot's is.
    pub(super) shadow_draws: Vec<DrawGen>,
    /// `[frame][view]`: a copy of the frame block whose `view_proj` **is** that
    /// view's matrix, so the depth-only pipeline runs the unmodified vertex and
    /// mesh stages rather than a second transform path.
    pub(super) shadow_uniforms: Vec<Vec<BufferHandle>>,
    /// Empty between frame preparations, with capacity retained for assembly.
    pub(super) shadow_prepare_views: Vec<(usize, usize, mesh::FrameUniforms)>,
    /// Empty between frame preparations, with capacity retained for frusta.
    pub(super) shadow_prepare_culls: Vec<(usize, Frustum)>,
    /// `[frame][view]`: the mesh layout again, reading that view's uniforms and
    /// the survivors of the cull its slot owns.
    pub(super) shadow_groups: Vec<Vec<BindGroupHandle>>,
    /// `[frame][view]`: the cut that view's amplification stage chose, one word
    /// per resident cluster — and empty where there is no such stage.
    ///
    /// **A buffer per view rather than the camera's**, unlike every other
    /// resource these passes share: the colour pass is recorded last and writes
    /// [`ForwardRenderer::cluster_selection`] over whatever a view left in it,
    /// so a view writing there leaves nothing behind to read. Without one of
    /// these the shadow pass's descent is unobservable — which is the state
    /// [`SHADOW_LOD_BIAS`] arrived in, and it is what a bias nothing can measure
    /// would have stayed in.
    pub(super) shadow_selection: Vec<Vec<BufferHandle>>,
    /// Which of [`ForwardRenderer::extra_lights`] holds each shadow slot, where
    /// in the atlas's light region its tiles are, and the memory that keeps that
    /// answer from flickering.
    ///
    /// Re-run every [`ForwardRenderer::begin_frame`] and read by
    /// [`ForwardRenderer::add_shadow_pass`], which records a cull for each
    /// occupied slot and a viewport per face it has, and nothing at all for the
    /// free ones — so an unheld tile keeps the reversed-Z clear, which reads as
    /// "nothing stored, fully lit" wherever anything did sample it.
    pub(super) shadow_lights: shadow::Selection,
    /// `[group]`: everything that group's maps would be drawn from, as
    /// [`ForwardRenderer::shadow_group_record`] spells it.
    ///
    /// Kept only to tell one frame's answer from the last one's: it is compared
    /// and then replaced, and what travels from there is the number below.
    ///
    /// **Per group rather than per atlas**, since the cadence rung: a group is a
    /// cascade or a light slot's whole run of tiles, and holding one map while
    /// redrawing another is the whole of what that rung buys.
    pub(super) shadow_group_inputs: Vec<Vec<u8>>,
    /// `[group]`: a number that moves whenever that group's entry of
    /// [`ShadowState::shadow_group_inputs`] does, and never comes back to a
    /// value it has had.
    ///
    /// So "the image already holds this" is one integer comparison, which is
    /// what lets the pass body below carry the answer out of the graph.
    pub(super) shadow_group_id: Vec<u64>,
    /// `[group]`: how many instance writes that group's cull could have seen,
    /// over the renderer's life — the per-group stand-in for
    /// [`InstancePool::revision`] in
    /// [`ForwardRenderer::shadow_group_record`], moved by
    /// [`ForwardRenderer::note_caster_writes`].
    pub(super) shadow_group_writes: Vec<u64>,
    /// `[element]`: where each element of the instance array could draw into a
    /// shadow map, as of the last [`ForwardRenderer::note_caster_writes`] —
    /// which is what a write's *before* is read from. Grows to the highest
    /// element written; an element past its end has never been written and is
    /// [`shadow_inputs::CasterFootprint::Nowhere`].
    pub(super) shadow_footprints: Vec<shadow_inputs::CasterFootprint>,
    /// The live elements whose mesh has a DAG, and so whose level the selection
    /// eye chooses — the ones that put the eye into a light group's record.
    pub(super) shadow_dag_elements: std::collections::BTreeSet<u32>,
    /// Scratch for [`InstancePool::take_written`], kept so a frame that moved
    /// an instance does not allocate its list.
    pub(super) shadow_written: Vec<u32>,
    /// This frame's written elements' footprints, before and after the write,
    /// from [`ForwardRenderer::note_caster_writes`] for
    /// [`shadow_inputs::shadow_groups_reached`]. Empty on a frame nothing was
    /// written in.
    pub(super) shadow_moved: Vec<(
        shadow_inputs::CasterFootprint,
        shadow_inputs::CasterFootprint,
    )>,
    /// The number given to the shadow pass this renderer recorded last.
    ///
    /// Moves once per recorded pass, so the body below can say *which* pass ran
    /// with one integer.
    pub(super) shadow_pass_id: u64,
    /// The [`ShadowState::shadow_pass_id`] of the last shadow pass that
    /// **ran**, written by that pass's own body.
    ///
    /// By the body rather than by the call that recorded it, and that is the
    /// whole of why this is shared state rather than a plain field: a frame
    /// whose graph was refused — or built and dropped — recorded a pass that
    /// never executed, so the image still holds whatever the frame before it
    /// left there. `a_refused_frame_leaves_the_shadow_atlas_where_it_was` is
    /// that case, and it is the same boundary [`TransientPool`]'s ledger of
    /// imported images uses for the same reason.
    ///
    /// Zero until a pass has run, and the ids start above it, so the first frame
    /// of all draws.
    pub(super) shadow_pass_ran: Arc<AtomicU64>,
    /// What the shadow pass recorded last would leave the image holding, if its
    /// body ran.
    ///
    /// Taken and applied by the next [`ForwardRenderer::begin_frame`], which is
    /// the only place that can tell whether it did — see
    /// [`ShadowState::shadow_pass_ran`].
    pub(super) shadow_pending: Option<ShadowCommit>,
    /// `[group]`: the id, the centre that group's maps were projected from and
    /// how far they reach, as the record the **image** holds describes them.
    ///
    /// The id is what says a map is out of date. The centre and reach are what
    /// say it is about somewhere else: a map whose own centre has moved further
    /// than its own reach covers ground it was never drawn for, and holding
    /// that is worse than a shadow that lags — see
    /// [`ForwardRenderer::shadow_cadence_reset`].
    pub(super) shadow_group_held: Vec<(u64, Vec3, f32)>,
    /// `[group]`: whether this frame redraws that group's maps.
    ///
    /// Frozen by [`ForwardRenderer::begin_frame`] for
    /// [`ForwardRenderer::frame_effects`]' reason: this call decides it and
    /// `add_passes` acts on it, and a value that moved between them would skip
    /// a cull whose draws were recorded, or the other way about.
    pub(super) shadow_group_redrawn: Vec<bool>,
    /// Where every atlas slot's map was laid out on the frame the **image** was
    /// drawn from, so a frame can tell whether the texels it is keeping still
    /// describe the layout it is about to sample through.
    ///
    /// A layout that has moved is what makes a frame clear the whole attachment
    /// and redraw every group: a tile left over from a different layout is
    /// texels nothing this frame can account for. Promoted beside
    /// [`ShadowState::shadow_group_held`].
    ///
    /// [`None`] until a pass has drawn, which is **not** the layout a frame
    /// with shadows off produces: an image no pass has touched holds undefined
    /// memory rather than a clear, so the first frame of all has to write one
    /// whatever it is asked for.
    pub(super) shadow_atlas_layout: Option<Vec<shadow::TileRect>>,
    /// Whether any map this frame samples is one an earlier frame drew, rather
    /// than one this frame did.
    ///
    /// The cadence's own readback — see
    /// [`ForwardRenderer::shadow_atlas_cached`], which is this for the whole
    /// atlas.
    pub(super) shadow_atlas_cached: bool,
    /// Whether this frame ignored the cadence because some map's region moved
    /// out from under it — see [`ForwardRenderer::shadow_cadence_reset`].
    pub(super) shadow_cadence_reset: bool,
    /// How many tiles this frame redraws — see
    /// [`ForwardRenderer::shadow_faces_redrawn`].
    pub(super) shadow_faces_redrawn: u32,
    /// A shadow cadence the caller pinned, or [`None`] to take the console's.
    ///
    /// [`ForwardRenderer::set_effect_request`]'s shape at this knob and for its
    /// reason: `shadow::r_shadow_cadence` and `shadow::r_shadow_faces` are
    /// process-global, and an application that wants a tier's own pair — or a
    /// test that wants a frame nothing else in the process can move — needs one
    /// that is not.
    pub(super) shadow_cadence_request: Option<shadow::Cadence>,
    /// Whether this frame's shadow pass clears the whole attachment, rather
    /// than loading it and resetting only the tiles it redraws.
    ///
    /// Frozen beside [`ShadowState::shadow_group_redrawn`] and for its
    /// reason: the decision is `begin_frame`'s and the recording is
    /// `add_shadow_pass`'s, and a value that moved between them would load an
    /// attachment whose tiles nothing had reset.
    pub(super) shadow_atlas_clears: bool,
    /// How many frames have been opened, which is what the cadence is keyed to.
    ///
    /// **Monotonic, unlike [`ForwardRenderer::frame`]**, which is the index of
    /// the frame in flight and wraps every [`FRAMES_IN_FLIGHT`]. A schedule
    /// keyed to that would repeat every few frames and bound nothing.
    pub(super) shadow_frame: u64,
    /// `[frame][view]`: the entries [`ShadowState::shadow_groups`] was built
    /// from.
    ///
    /// Kept for one rebuild only: the pages' and their sampler's, which
    /// [`ForwardRenderer::adopt_pages`] performs on every group of the mesh
    /// layout a slot holds — [`View::prepass_group_entries`]' reason.
    pub(super) shadow_group_entries: Vec<Vec<Vec<BindGroupEntry>>>,
}

/// How many culls the shadow atlas needs: one per cascade and **one per shadowed
/// light**, whatever kind of light it is.
///
/// The shadows plan's (`docs/rendering.md`) fourth decision, as a number. A
/// point light's six faces share the light's sphere — which is what a cull
/// tests against — so they share one [`DrawGen`] and its visible set, and the
/// six draws differ in a matrix and a viewport. Six generators per light would
/// be six copies of [`TileBuffers::group_state`], which is where the cost of
/// one is written down.
pub(super) const SHADOW_CULLS: usize = shadow::CASCADES + shadow::LIGHT_SLOTS;

/// How many shadow *views* there are: one per cascade, and one per face of every
/// light slot.
///
/// A view is what has a matrix, so it is what has a frame-block copy, a bind
/// group and a cut of its own — while a *tile* is where a view lands in the
/// atlas and a *cull* is which visible set it draws. The three were one number
/// until a light could own six tiles.
///
/// Every slot carries [`shadow::POINT_FACES`] views whether the light in it is a
/// point or a spot, because a bind group names its buffers when it is created
/// and the kind of light holding a slot changes per frame. A spot uses face 0's
/// view and the other five are never recorded — they cost a uniform buffer and a
/// descriptor each, which is nothing beside the [`DrawGen`] a second *cull*
/// would cost.
pub(super) const SHADOW_VIEWS: usize = shadow::CASCADES + shadow::LIGHT_SLOTS * shadow::POINT_FACES;

/// Cascade 0's view, which is the one the irradiance probes'
/// reflective shadow map is drawn through.
///
/// **A cascade is its own view index**, which is what `add_shadow_pass`'s view
/// list pushes; [`shadow_view`] numbers a *light slot's* faces and starts past
/// [`shadow::CASCADES`], so it is not the function to reach for here.
pub(super) const CASCADE_ZERO_VIEW: usize = 0;

const _: () = assert!(
    CASCADE_ZERO_VIEW < shadow::CASCADES,
    "cascade 0's view has to be one of the cascades' own, not a light slot's"
);

/// Which view is face `face` of light slot `slot`.
pub(super) const fn shadow_view(slot: usize, face: usize) -> usize {
    shadow::CASCADES + slot * shadow::POINT_FACES + face
}

/// Which cull light slot `slot` draws from.
pub(super) const fn shadow_cull(slot: usize) -> usize {
    shadow::CASCADES + slot
}

/// One punctual shadow face this frame draws into the punctual reflective
/// shadow map, and everything both halves of the updater need of it.
///
/// The irradiance probes' punctual producer. It carries no
/// matrix and no visible set: a face's transform is already in the uniform block
/// [`ShadowState::shadow_groups`] binds, and its draws are the ones its
/// slot's cull generated for the atlas — which is what makes this rung cost no
/// second cull and no second matrix.
#[derive(Clone, Copy, Debug)]
pub(super) struct PunctualFace {
    /// Which shadow view this face is — [`shadow_view`]'s answer, and the index
    /// of the bind group whose block holds that face's own `view_proj`.
    view: usize,
    /// Which of the frame's shadow culls generated its draws — [`shadow_cull`]'s
    /// answer for the slot this face belongs to.
    cull: usize,
    /// Which face of its light this is, and so — where the light's cull tagged
    /// its casters by face — which draw region it draws.
    face: usize,
    /// Where it lands in the punctual map — [`rsm::punctual_tile`], which is the
    /// rectangle the pass sets its viewport to *and* the one the gather reads
    /// this face's texels out of.
    tile: shadow::TileRect,
    /// The light this is a face of, as the gather weighs its texels.
    pub(super) producer: PunctualProducer,
}

/// The draw region face `face` of a light draws: its own region where the
/// light's cull tagged casters by face, and region 0 — every survivor — where it
/// did not. See [`crcbl_shaders::draw_gen::FACE_REGION_BASE`].
fn face_region(by_face: bool, face: usize) -> u32 {
    if by_face {
        crcbl_shaders::draw_gen::FACE_REGION_BASE
            + u32::try_from(face).unwrap_or_else(|_| unreachable!("a light has six faces"))
    } else {
        0
    }
}

/// One light's row in the gather's producer table, for the face standing at
/// `tile`.
///
/// **Built out of the light's own row**, which is the one place a light becomes
/// numbers — so the falloff, the cone and the colour the bounce is weighed by
/// are the very ones `mesh.slang` weighs the same light's direct term by, rather
/// than a second reading of the same fields that could round or widen
/// differently. [`Light::row`](crate::light::Light::row) is handed [`None`]
/// because a producer occludes through nothing: the gather gates a texel with
/// the probe's own visibility map, not with the light's.
fn producer_row(light: &Light, tile: shadow::TileRect) -> PunctualProducer {
    let row = light.row(None);
    PunctualProducer {
        position: [row.position[0], row.position[1], row.position[2]],
        radius: row.position[3],
        color: [row.color[0], row.color[1], row.color[2]],
        cos_outer: row.direction[3],
        axis: [row.direction[0], row.direction[1], row.direction[2]],
        cos_inner: row.cos_inner,
        origin: [tile.x, tile.y],
        side: tile.side,
        kind: row.kind,
    }
}

const _: () = assert!(
    SHADOW_CULLS == shadow::GROUPS,
    "a cull is a cadence group: `shadow::Cadence` schedules what this file \
     dispatches, and two different counts would schedule a group nothing draws"
);

/// Vertices in the over-sized triangle `mesh.slang`'s `depthClearVertexMain`
/// generates from `SV_VertexID`. No geometry is bound.
const TILE_CLEAR_VERTICES: u32 = 3;

const _: () = assert!(
    crcbl_shaders::mesh::SHADOW_ATLAS_CLEAR_DEPTH == crcbl_hal::depth::CLEAR,
    "the stage that resets one tile writes a depth the attachment's own clear \
     does not, so a held tile and a cleared one would answer differently where \
     nothing was drawn"
);

/// Narrows the shadow pass's viewport and scissor to one tile of the atlas.
///
/// The rectangle the allocator handed out — the same one the fragment stage
/// samples through, out of [`shadow::Selection`]. The graph set a viewport over
/// the whole atlas before the pass body ran, and this is what narrows it: the
/// same clip-space matrix mapped into a different part of the image, and for a
/// point light six different matrices into six of them off one visible set.
///
/// A function rather than the two calls inline, because the tile clear and the
/// draws that follow it walk the same tiles and a viewport set one way for one
/// of them would clear a rectangle nothing draws into.
fn set_shadow_tile(encoder: &mut dyn crcbl_hal::CommandEncoder, tile: shadow::TileRect) {
    let rect = Rect2d {
        x: i32::try_from(tile.x).unwrap_or(i32::MAX),
        y: i32::try_from(tile.y).unwrap_or(i32::MAX),
        width: tile.side,
        height: tile.side,
    };
    encoder.set_viewport(&Viewport {
        x: rect.x as f32,
        y: rect.y as f32,
        width: rect.width as f32,
        height: rect.height as f32,
        ..Viewport::from_size(rect.width, rect.height)
    });
    encoder.set_scissor(&rect);
}

/// Everything [`ForwardRenderer::add_shadow_pass`] declares and does not write,
/// as the graph knows it.
///
/// One value rather than an argument apiece for [`MaterialPages`]' reason, and
/// the list grew past what an argument list should be the moment the probe rows
/// joined it: each of these is in every cascade's bind group and read by no
/// cascade, so what the pass does with them is one thing — declare them, so the
/// graph can order whoever writes them against these draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ShadowReads {
    /// The occlusion placeholder every cascade's group stands the real channel
    /// in for — [`ForwardRenderer::ambient_occlusion_placeholder`].
    pub(super) occlusion_placeholder: ImageId,
    /// The material pages, which the cascades name and never sample.
    pub(super) pages: MaterialPages,
    /// The skinned vertex region, where a frame has one — the cascades pull the
    /// same geometry the colour pass does.
    pub(super) skinned: Option<BufferId>,
    /// This frame's slot of the probe ring — see [`crate::probe`].
    pub(super) probes: BufferId,
}

/// One shadow cull's per-frame buffers, read out of its [`DrawGen`] before that
/// generator is handed to the rollback.
pub(super) struct TileBuffers {
    pub(super) runs: Vec<BufferHandle>,
    pub(super) args: Vec<BufferHandle>,
    pub(super) cull_params: Vec<BufferHandle>,
    pub(super) cull_stats: Vec<BufferHandle>,
    /// This cull's own hysteresis state, and not the camera's.
    ///
    /// A shadow view selects from the camera's eye at the camera's scale, like
    /// the colour pass, but under budgets [`SHADOW_LOD_BIAS`] times as large — so
    /// it reaches a different answer for the same group, and an answer carried
    /// between frames needs somewhere of its own to be carried. Sharing the
    /// camera's buffer would be two rules writing one history and each undoing
    /// the other's band every frame.
    ///
    /// One per cull rather than one for the shadow pass, even though every one of
    /// them selects identically: each cull is its own [`DrawGen`], and one buffer
    /// between them would be several dispatches writing one element with nothing
    /// ordering them.
    ///
    /// **This is what a cull costs that is not a dispatch.** It is
    /// [`Capacities::instances`](crate::scene::Capacities::instances) × the
    /// resident group count words of device-local
    /// memory, held for the renderer's whole life whether anything is drawn
    /// through it or not, and it is the reason [`shadow::LIGHT_SLOTS`] is a
    /// budget rather than "however many lights the scene has" — and the reason a
    /// point light's six faces share one of these rather than owning six.
    pub(super) group_state: BufferHandle,
}

/// What the shadow pass a frame recorded would leave the image holding, held
/// until the frame after can say whether its body ran.
///
/// The static-caching rung, per group: recording a pass is not drawing one, so
/// nothing here is believed until [`ShadowState::shadow_pass_ran`] carries this
/// [`ShadowCommit::id`] back out of the graph.
#[derive(Clone, Debug)]
pub(super) struct ShadowCommit {
    /// The [`ShadowState::shadow_pass_id`] the body publishes.
    pub(super) id: u64,
    /// `[group]`: what the group's entry of
    /// [`ShadowState::shadow_group_held`] becomes for every group the pass
    /// redraws, and [`None`] for the groups it holds.
    pub(super) groups: Vec<Option<(u64, Vec3, f32)>>,
    /// The layout the pass draws under, where it clears the whole attachment —
    /// and [`None`] where it loads, because a loading pass leaves every tile it
    /// does not redraw exactly as it found it.
    pub(super) layout: Option<Vec<shadow::TileRect>>,
}

/// The shadow atlas's plan for one frame: the imports it made and, unless the
/// atlas is cached, what the shadow passes draw from them.
struct ShadowAtlasPlan {
    atlas: ImageId,
    draw: Option<ShadowAtlasDraw>,
}

/// What the shadow passes draw this frame, resolved before any of their graph
/// passes is recorded.
struct ShadowAtlasDraw {
    placeholder: ImageId,
    punctual: Vec<PunctualFace>,
    generated: Vec<(usize, GeneratedDraws)>,
    views: Vec<(usize, shadow::TileRect, usize, u32)>,
    groups: Vec<BindGroupHandle>,
    cascade_zero: Option<(BindGroupHandle, GeneratedDraws)>,
    punctual_views: Vec<(BindGroupHandle, shadow::TileRect, GeneratedDraws, u32)>,
    punctual_sources: Vec<GeneratedDraws>,
}

/// What the shadow passes declare: the atlas and its placeholder, the reads
/// they do not write, and the selection buffers to declare.
#[derive(Clone, Copy)]
struct ShadowPassDecls<'a> {
    atlas: ImageId,
    placeholder: ImageId,
    reads: ShadowReads,
    selection: &'a [BufferId],
}

/// The shadow atlas pass's own view of the plan: everything its pass body
/// captures, owned so the closure can outlive this borrow.
struct ShadowAtlasDrawPass {
    generated: Vec<(usize, GeneratedDraws)>,
    views: Vec<(usize, shadow::TileRect, usize, u32)>,
    groups: Vec<BindGroupHandle>,
}

/// The sun's reflective shadow map pass, on cascade 0's draws.
struct SunRsmPass<'a> {
    decls: ShadowPassDecls<'a>,
    cascade_group: BindGroupHandle,
    cascade_draws: GeneratedDraws,
    bucket_calls: &'a BucketDraws,
    pipeline: SidedPipelines,
}

/// The punctual reflective shadow map pass, on the shadowed lights' faces.
struct PunctualRsmPass<'a> {
    decls: ShadowPassDecls<'a>,
    faces: &'a [PunctualFace],
    views: Vec<(BindGroupHandle, shadow::TileRect, GeneratedDraws, u32)>,
    sources: &'a [GeneratedDraws],
    bucket_calls: &'a BucketDraws,
    pipeline: SidedPipelines,
}

impl ForwardRenderer {
    /// Whether this frame records the irradiance probes' two
    /// updater passes.
    ///
    /// The scene's own answer and the console's together: the volume decides
    /// whether the feature applies at all — see [`ProbeUpdate`], which is where
    /// the reason it is not an effect bit lives — and `r_probe_bounce` is the
    /// on/off pair a pricing run reads the two passes' cost off with everything
    /// else held still.
    ///
    /// **It is not the whole condition.** The map is cascade 0's own draws, so
    /// the pass is recorded only where that cascade is being drawn too — see
    /// `add_shadow_pass`, which is where the rest of it is.
    pub(super) fn probe_update_runs(&self) -> bool {
        self.probe_update == ProbeUpdate::EveryFrame && rsm::enabled()
    }

    /// The six side-plane sets a point light's face culls test, or `None` for
    /// a light that is not a point — or with the face culls switched off, which
    /// is one cull against the light's box drawn into all six faces.
    ///
    /// `faces` are the light's face matrices in face order, the ones its tiles
    /// render through.
    pub(super) fn point_face_planes(
        &self,
        light: &Light,
        faces: &[Mat4],
    ) -> Option<crate::cull::FacePlanes> {
        if !self.shadow.point_face_culls || !matches!(light, Light::Point(_)) {
            return None;
        }
        let matrices: [Mat4; shadow::POINT_FACES] = faces.try_into().ok()?;
        Some(crate::cull::face_planes(&matrices))
    }

    /// Every punctual shadow face this frame draws into the punctual reflective
    /// shadow map, in the order the pass draws them and the producer table lists
    /// them.
    ///
    /// **One list for both halves of the updater**, and that is the point:
    /// `add_shadow_pass` sets a viewport from a face's
    /// [`tile`](PunctualFace::tile) and the gather reads that same rectangle out
    /// of the matching producer row, so a face the pass drew and a row the
    /// gather walked have to be the same face. Building the two from separate
    /// filters is two things that can drift, and the drift would be a light
    /// bouncing another light's map.
    ///
    /// **The occupied slots this frame redraws**, which is the same set
    /// `add_shadow_pass` gives the atlas: a face's transform is a shadow view's
    /// block and its draws are a shadow cull's, and
    /// [`Self::begin_frame_body`](Self::begin_frame) writes neither for a slot
    /// it is holding.
    ///
    /// # Every occupied tile, and no budget of its own
    ///
    /// The producers are exactly the atlas's occupied faces — up to
    /// [`shadow::LIGHT_SLOTS`] lights and [`shadow::LIGHT_TILES`] tiles between
    /// them — rather than the highest-ranked light or some smaller count.
    ///
    /// **Because the budget already exists and is spent.**
    /// [`shadow::Selection`] has ranked these lights by projected screen
    /// influence and handed out every tile there is; a second budget on top
    /// would rank the same lights again, differently, and produce a light that
    /// casts a shadow and lends no bounce. That is a difference no picture shows
    /// — the same argument [`Self::shadow_lights`] makes about a map's size —
    /// and it is the kind of quiet inconsistency the two halves of one light are
    /// worst placed to have.
    ///
    /// It is affordable at the extent that was chosen for it:
    /// `apps/lantern` lights seven faces, and
    /// [`PUNCTUAL_RSM_SIDE`](crcbl_shaders::probe_gather::PUNCTUAL_RSM_SIDE)
    /// carries the sweep that priced them.
    ///
    /// **Empty where shadows are off**, for that same reason — a punctual face
    /// *is* a shadow view. The sun's half is not, which is what
    /// `updater_drives_cascade_zero` exists for: switching shadows off keeps the
    /// sun's bounce and loses every punctual one, rather than switching the
    /// whole updater off with them.
    pub(super) fn punctual_faces(&self) -> Vec<PunctualFace> {
        if !self.probe_update_runs() {
            return Vec::new();
        }
        // A frame with the shadows switched off draws no atlas, so no group of
        // it is *redrawn* — and `begin_frame_body`'s `updater_drives_cascade_zero`
        // branch has still written every one of these views and dispatched every
        // one of these culls, for this pass to draw through.
        let updater_drives = !self.frame_effects.contains(RenderEffects::SHADOWS);
        let mut faces = Vec::new();
        for (slot, held) in self.shadow.shadow_lights.slots().iter().enumerate() {
            let Some(held) = *held else {
                continue;
            };
            if !updater_drives && !self.shadow.shadow_group_redrawn[shadow_cull(slot)] {
                continue;
            }
            let Some(light) = self.extra_lights.get(held.light) else {
                continue;
            };
            // A spot draws face 0 alone and a point light all six, each through
            // its own matrix into its own tile — `shadow::tile_span` is the same
            // function `Selection` allocated the run with, so a face here and a
            // tile there cannot disagree about how many there are.
            for face in 0..shadow::tile_span(light) {
                let tile = rsm::punctual_tile(held.base + face);
                faces.push(PunctualFace {
                    view: shadow_view(slot, face),
                    cull: shadow_cull(slot),
                    face,
                    tile,
                    producer: producer_row(light, tile),
                });
            }
        }
        faces
    }

    /// Adds the cull dispatches and the depth-only pass that fill the shadow
    /// atlas, and returns the atlas as the graph knows it.
    ///
    /// Every tile is one viewport of one render pass. A pass per tile would be
    /// one clear of the same image and one more barrier per tile, and the graph
    /// would have to be told each of them only touches part of it — where one
    /// pass with a viewport per tile is what a shadow *atlas* is for in the first
    /// place.
    ///
    /// **Only the occupied tiles get a cull and a viewport.** The cascades
    /// always are; a light tile is occupied when
    /// [`shadow::Selection`] gave it to a light. A free one keeps the
    /// reversed-Z clear the pass wrote, which is `0.0` — "nothing stored, as far
    /// away as depth goes" — so anything that did sample it would come back
    /// fully lit rather than fully shadowed.
    ///
    /// # With [`RenderEffects::SHADOWS`] off, every tile is a free one
    ///
    /// That is the whole switch, and it is the same mechanism a free tile
    /// already had rather than a second one: no cull is dispatched and no
    /// viewport is drawn, the pass records its clear and nothing else, and every
    /// comparison against the atlas comes back fully lit. The pass itself stays
    /// on the frame that switches it off — it is what *writes* that clear, and a
    /// frame that skipped it would leave the atlas holding the last frame that
    /// did draw into it, or undefined memory on the first frame of all.
    ///
    /// # A cached atlas records nothing at all
    ///
    /// The static-caching rung. When [`ForwardRenderer::shadow_atlas_cached`]
    /// says the image already holds what this frame would draw, this adds **no
    /// cull and no pass**: the atlas is imported so the passes that sample it
    /// have an edge to the resource, and it keeps the contents an earlier frame
    /// left in it. That is why the image is a persistent one with a tracked
    /// ledger entry rather than a transient — nothing else in the frame can
    /// alias it, so what it holds is what the last pass to write it wrote.
    ///
    /// # Per group, and what pays for the tiles it keeps
    ///
    /// The cadence rung. A **group** — a cascade, or a light slot's whole run
    /// of tiles — is redrawn or held on its own, and
    /// [`ShadowState::shadow_group_redrawn`] is what says which. A frame
    /// that holds nothing clears the whole attachment, which is the recording
    /// that shipped before the rung; a frame that holds something **loads** the
    /// attachment instead and resets each tile it redraws with
    /// [`MeshModules::depth_clear_pipeline`], which is the portable statement of
    /// a clear bounded to one tile.
    ///
    /// The attachment's own [`LoadOp::Clear`] cannot serve there: it covers
    /// every tile including the ones being kept, and the region-bounded
    /// alternatives are not portable — Metal's load action and WebGPU's
    /// `loadOp` have no render area to bound them, so a clear that covered part
    /// of the image on Vulkan and all of it on Metal would be a held tile that
    /// survives on one backend and is erased on another.
    pub(super) fn add_shadow_pass(
        &self,
        graph: &mut RenderGraph<'_>,
        pool: &TransientPool,
        selection: &[BufferId],
        reads: ShadowReads,
    ) -> (ImageId, u64, u64, Option<RsmImages>) {
        let ShadowAtlasPlan { atlas, draw } = self.plan_shadow_atlas(graph, pool);
        let Some(ShadowAtlasDraw {
            placeholder,
            punctual,
            generated,
            views,
            groups,
            cascade_zero,
            punctual_views,
            punctual_sources,
        }) = draw
        else {
            return (atlas, 0, 0, None);
        };
        let bucket_draws = self.shadow_bucket_draws();
        // Kept for the reflective shadow map below, which is the same
        // per-bucket call list under a different pipeline — the depth prepass
        // plays exactly this trick with the camera's.
        let decls = ShadowPassDecls {
            atlas,
            placeholder,
            reads,
            selection,
        };
        let (recorded, clears) = self.record_shadow_atlas_pass(
            graph,
            decls,
            ShadowAtlasDrawPass {
                generated,
                views,
                groups,
            },
            &bucket_draws,
        );

        // --- the reflective shadow map ---
        //
        // The irradiance probes' updater, first half, recorded
        // here because this is where cascade 0's bind group and its
        // already-generated draws are. **A pass of its own at its own extent**,
        // and [`crate::rsm`]'s header argues why it cannot ride the atlas above:
        // one colour attachment there spans the whole 3072² image for data only
        // one 768² tile is read from, and it would give all fourteen light tiles
        // a fragment stage.
        //
        // No viewport is set: the graph opens a pass with a full-target viewport
        // and scissor already, and every attachment here is the map's own square.
        // Both or nothing: the map is drawn with pipelines `build` made only
        // for a volume that is updated, so a renderer without them has no map
        // to record and no gather to feed.
        let (Some((cascade_group, cascade_draws)), Some(rsm_pipeline)) =
            (cascade_zero, self.shadow.rsm_pipeline)
        else {
            return (atlas, recorded, clears, None);
        };
        let (sun, rsm_recorded) = self.record_sun_rsm_pass(
            graph,
            SunRsmPass {
                decls,
                cascade_group,
                cascade_draws,
                bucket_calls: &bucket_draws,
                pipeline: rsm_pipeline,
            },
        );

        // --- the punctual reflective shadow map ---
        //
        // The irradiance probes' punctual producer: the same
        // pipeline and the same per-bucket call list as the pass above, under
        // one viewport per shadowed light face instead of one whole map. A spot
        // is a tile and a point light is six, which is `shadow::tile_span` — so
        // this is the atlas pass's own view loop drawn into a second, much
        // smaller set of targets.
        //
        // **Recorded whether or not the frame lights a punctual face**, unlike
        // the map above. The clear is a legitimate answer — a frame with no
        // shadowed punctual light has no punctual bounce, and the coverage flag
        // in `w` says so at every texel — and a pass that came and went with the
        // lights would be a pass list that changes shape with the scene, which
        // is what `RENDER_PASSES` and every timing reader are written against.
        let (punctual_targets, punctual_recorded) = self.record_punctual_rsm_pass(
            graph,
            PunctualRsmPass {
                decls,
                faces: &punctual,
                views: punctual_views,
                sources: &punctual_sources,
                bucket_calls: &bucket_draws,
                pipeline: rsm_pipeline,
            },
        );

        let images = RsmImages {
            sun,
            punctual: punctual_targets,
        };
        (
            atlas,
            recorded + rsm_recorded + punctual_recorded,
            clears,
            Some(images),
        )
    }

    /// Imports the shadow atlas and resolves what this frame's shadow passes
    /// draw, or nothing beyond the atlas where the cached frame records none.
    fn plan_shadow_atlas(
        &self,
        graph: &mut RenderGraph<'_>,
        pool: &TransientPool,
    ) -> ShadowAtlasPlan {
        let shadows = self.frame_effects.contains(RenderEffects::SHADOWS);
        let (atlas_width, atlas_height) = shadow::atlas_extent();
        let atlas = graph.import_image(
            "shadow-atlas",
            ImportedImage {
                image: self.shadow.shadow_atlas,
                view: self.shadow.shadow_atlas_view,
                format: Format::D32Float,
                extent: (atlas_width, atlas_height),
                // What the previous executed frame left it in — `Undefined` on
                // the first, which is what makes the graph give it a layout at
                // all.
                initial: imported_state(pool, self.shadow.shadow_atlas),
                // The renderer keeps this image across frames, so the pool's
                // ledger is the record of what happened to it and the line above
                // is that record read back rather than a second copy of it.
                claim: InitialClaim::Tracked,
                final_state: ResourceState::ShaderRead,
            },
        );
        // The cached frame's whole answer: the image above and nothing that
        // touches it. It is already in `ShaderRead` — the frame that drew it
        // handed it back that way — so the graph has no transition to make, and
        // the passes that sample it read the maps an earlier frame left there.
        if self.shadow.shadow_atlas_cached {
            // **And no reflective shadow map either**, which cannot happen while
            // the updater is on: `begin_frame` keeps cascade 0 off the hold in
            // exactly that case, so a frame reaching here has nothing to draw
            // the map from. See `probe_update_runs`.
            return ShadowAtlasPlan { atlas, draw: None };
        }
        let placeholder = graph.import_image(
            "shadow-placeholder",
            ImportedImage {
                image: self.shadow.shadow_placeholder,
                view: self.shadow.shadow_placeholder_view,
                format: Format::D32Float,
                extent: (1, 1),
                // **Its own ledger entry, not the atlas's.** The two move
                // together today — both are imported by this function on every
                // frame and both are handed back in `ShaderRead` — so one lookup
                // would answer both, and that is exactly the coincidence a
                // second declared state here stops depending on.
                initial: imported_state(pool, self.shadow.shadow_placeholder),
                claim: InitialClaim::Tracked,
                final_state: ResourceState::ShaderRead,
            },
        );

        // Which light slots have a light this frame, resolved once: a slot's
        // cull is dispatched and its faces are drawn together or not at all, and
        // `begin_frame` filled that generator's parameters under exactly this
        // condition.
        //
        // **And only the ones this frame redraws**, since the cadence rung: a
        // held slot keeps the texels it has, so recording its cull and its
        // draws would be the same picture at the full price.
        let occupied: Vec<(usize, shadow::Assignment, &Light)> = self
            .shadow
            .shadow_lights
            .slots()
            .iter()
            .enumerate()
            .filter(|_| shadows)
            .filter(|(slot, _)| self.shadow.shadow_group_redrawn[shadow_cull(*slot)])
            .filter_map(|(slot, held)| {
                let held = (*held)?;
                Some((slot, held, self.extra_lights.get(held.light)?))
            })
            .collect();

        // One cull dispatch per cascade and per occupied slot, before the pass
        // that draws from them — **not one per tile**, which is the shadows
        // plan's fourth decision: a point light's six faces draw one visible
        // set.
        let cascades: Vec<usize> = if shadows {
            (0..shadow::CASCADES)
                .filter(|cascade| self.shadow.shadow_group_redrawn[*cascade])
                .collect()
        } else {
            Vec::new()
        };
        // **Cascade 0's cull, on a frame that is not drawing it into the
        // atlas.** `begin_frame` fits it whenever the updater is on, shadows or
        // no shadows — see `rsm_cull_ready` — so this is the case where the map
        // is drawn and the atlas keeps its clear. Chained **last**, because the
        // occupied slots' entries are indexed by `cascades.len() + index` a few
        // lines below and an insertion before them would hand a light's draws to
        // the wrong viewport.
        let rsm_only_cull = self.shadow.rsm_cull_ready && !cascades.contains(&0);
        // The punctual producer's faces, which are also the light slots'
        // atlas views — see `punctual_faces`, the one list both halves of the
        // updater walk.
        let punctual = self.punctual_faces();
        // And their culls on a frame that is not drawing the atlas, which
        // `occupied` is empty on for the same reason `cascades` is. Deduplicated
        // because a point light's six faces draw one visible set, and chained
        // **after** the entries `views` indexes positionally below.
        let punctual_only_culls: Vec<usize> = if shadows {
            Vec::new()
        } else {
            punctual
                .iter()
                .map(|face| face.cull)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        let generated: Vec<(usize, GeneratedDraws)> = cascades
            .iter()
            .copied()
            .chain(occupied.iter().map(|(slot, _, _)| shadow_cull(*slot)))
            .chain(rsm_only_cull.then_some(0))
            .chain(punctual_only_culls)
            .map(|cull| {
                (
                    cull,
                    self.shadow.shadow_draws[cull].add_passes(
                        graph,
                        self.frame,
                        self.instances.slot_count(),
                    ),
                )
            })
            .collect();

        // What the pass body records, in order: which view's bind group, which
        // rectangle of the atlas its viewport covers, and which of the culls
        // above it draws from. Paired rather than positional, because the free
        // slots are missing from every one of these lists and a bare index into
        // one would hand a light's draws to the wrong viewport the moment one
        // slot is free and a later one is not.
        //
        // **The rectangle rather than the slot**, resolved here: the body runs
        // in a closure that outlives this borrow, and asking the selection for
        // it there would be a second reading of an allocation that has to be the
        // one the frame block was written from.
        //
        // **And which draw region of that cull**: region 0, every survivor, for
        // a cascade and a spot; and for a point light whose cull tagged its
        // casters by face, the region of the face being drawn — see
        // `set_point_face_culls`.
        let mut views: Vec<(usize, shadow::TileRect, usize, u32)> = cascades
            .iter()
            .enumerate()
            .map(|(position, cascade)| {
                (
                    *cascade,
                    self.shadow.shadow_lights.atlas_rect(*cascade),
                    position,
                    0,
                )
            })
            .collect();
        for (index, (slot, held, light)) in occupied.iter().enumerate() {
            // A spot draws face 0 alone; a point light draws all six, each
            // through its own matrix into its own tile. `shadow::tile_span` is
            // the same function `Selection` allocated the run with, so a face
            // here and a tile there cannot disagree about how many there are.
            let by_face = self.shadow.shadow_draws[shadow_cull(*slot)].frame_mode(self.frame)
                == crcbl_shaders::draw_gen::DrawMode::Faces;
            for face in 0..shadow::tile_span(light) {
                views.push((
                    shadow_view(*slot, face),
                    self.shadow
                        .shadow_lights
                        .atlas_rect(shadow::light_tile(held.base + face)),
                    cascades.len() + index,
                    face_region(by_face, face),
                ));
            }
        }
        let groups = self.shadow.shadow_groups[self.frame].clone();
        // **What the reflective shadow map is drawn from**, read out here rather
        // than reconstructed by the caller: cascade 0's bind group — whose
        // uniform block already holds that cascade's `view_proj`, which is what
        // "reusing cascade 0's matrix" means — and the `GeneratedDraws` its cull
        // produced a moment ago. Both are `Copy`, so recording a second pass
        // from them costs no second cull and no second matrix.
        //
        // [`None`] on a frame that is not drawing cascade 0 at all: shadows off,
        // or a `r_shadow_cadence` past one that held the group anyway. The rows
        // then keep what the last gather wrote — see [`ProbeUpdate::EveryFrame`],
        // which says so.
        let cascade_zero: Option<(BindGroupHandle, GeneratedDraws)> = self
            .shadow
            .rsm_cull_ready
            .then(|| {
                generated
                    .iter()
                    .find(|(cull, _)| *cull == 0)
                    .map(|(_, draws)| (groups[CASCADE_ZERO_VIEW], *draws))
            })
            .flatten();
        // **What the punctual reflective shadow map is drawn from**, resolved
        // here for `cascade_zero`'s reason and on its terms: each face's own
        // bind group — whose uniform block already holds that face's
        // `view_proj` — and the `GeneratedDraws` its slot's cull produced a
        // moment ago. Both are `Copy`, so the second pass costs no second cull
        // and no second matrix.
        //
        // Found by cull id rather than by position, so this list and the atlas's
        // cannot be knocked out of step by a slot the other one skipped.
        //
        // And the face's draw region, on the atlas's terms: a point light whose
        // cull tagged its casters draws each face from that face's region.
        let punctual_views: Vec<(BindGroupHandle, shadow::TileRect, GeneratedDraws, u32)> =
            punctual
                .iter()
                .filter_map(|face| {
                    let (_, draws) = generated.iter().find(|(cull, _)| *cull == face.cull)?;
                    let by_face = self.shadow.shadow_draws[face.cull].frame_mode(self.frame)
                        == crcbl_shaders::draw_gen::DrawMode::Faces;
                    Some((
                        groups[face.view],
                        face.tile,
                        *draws,
                        face_region(by_face, face.face),
                    ))
                })
                .collect();
        // The culls those faces draw from, **once each**: a point light's six
        // faces draw one visible set, so declaring a face's sources would
        // declare the same buffers six times in one pass.
        let punctual_sources: Vec<GeneratedDraws> = punctual
            .iter()
            .map(|face| face.cull)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter_map(|cull| {
                let (_, draws) = generated.iter().find(|(candidate, _)| *candidate == cull)?;
                Some(*draws)
            })
            .collect();
        ShadowAtlasPlan {
            atlas,
            draw: Some(ShadowAtlasDraw {
                placeholder,
                punctual,
                generated,
                views,
                groups,
                cascade_zero,
                punctual_views,
                punctual_sources,
            }),
        }
    }

    /// The per-bucket call list every shadow pass records, inherited by the
    /// partitions the atlas and the reflective shadow maps draw.
    fn shadow_bucket_draws(&self) -> BucketDraws {
        BucketDraws {
            // Replaced per partition below; the field is what the tile clears
            // and the reflective shadow map inherit, and neither binds it.
            pipeline: self.shadow.shadow_pipeline.single,
            layout: self.mesh_pipeline_layout,
            indices: self.pool.index_buffer(),
            emit: self.emit,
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
        }
    }

    /// Records the shadow atlas pass: the tile clears on a loaded attachment and
    /// each tile partition's indirect draws.
    fn record_shadow_atlas_pass(
        &self,
        graph: &mut RenderGraph<'_>,
        decls: ShadowPassDecls<'_>,
        draws: ShadowAtlasDrawPass,
        bucket_draws: &BucketDraws,
    ) -> (u64, u64) {
        let ShadowPassDecls {
            atlas,
            placeholder,
            reads,
            selection,
        } = decls;
        let ShadowAtlasDrawPass {
            generated,
            views,
            groups,
        } = draws;
        let mut pass = graph
            .add_render_pass("shadow")
            // **Stored, unlike the scene's depth.** This is the one depth buffer
            // in the engine that something downstream reads, which is what
            // `PassBuilder::clear_depth`'s docs said would need a `StoreOp` the
            // day a prepass existed.
            .depth(
                atlas,
                // **Loaded on a frame that is keeping a tile**, which is the
                // cadence rung's whole seam: a clear here covers the image, so
                // the tiles this frame *does* redraw are reset one at a time by
                // the pipeline below instead. A frame keeping nothing clears,
                // which is what shipped.
                if self.shadow.shadow_atlas_clears {
                    LoadOp::Clear
                } else {
                    LoadOp::Load
                },
                StoreOp::Store,
                crcbl_hal::ClearValue {
                    depth: crcbl_hal::depth::CLEAR,
                    ..crcbl_hal::ClearValue::default()
                },
            )
            // Declared so the graph gives it a shader-read layout: it is in
            // every cascade's bind group, standing in for the atlas this pass is
            // writing. See `ShadowState::shadow_placeholder`.
            .read_image(placeholder)
            // Likewise, and it is in every one of those groups too — see
            // `ForwardRenderer::ambient_occlusion_placeholder`. Nothing samples
            // it here either: the depth-only pipeline has no fragment stage.
            .read_image(reads.occlusion_placeholder)
            // And the base-colour page, which `mesh_layout` names in every
            // group — a cascade's included. See
            // `ForwardRenderer::base_color_page_import` for what the
            // declaration buys a caller that writes the page.
            .read_image(reads.pages.base_color)
            // And the other three material pages beside it, in those same
            // groups and sampled by no cascade — see
            // `ForwardRenderer::normal_page_import`.
            .read_image(reads.pages.normal)
            .read_image(reads.pages.mro)
            .read_image(reads.pages.emissive)
            // And the probe rows, which are in those groups too and which no
            // cascade reads — declared on the placeholder's and the pages'
            // terms, plus one of their own: the rows are device-local and a copy
            // destination so the irradiance probes' gather can
            // write them, and a pass that binds a buffer it has not declared is
            // one the graph cannot order that write against.
            .read_buffer(reads.probes);
        // Each tile's mesh pass records the cut it descended to, into a buffer
        // of its own — see `ShadowState::shadow_selection`. Empty where
        // there is no amplification stage to descend anything.
        //
        // Declared for every tile rather than for the occupied ones: the state
        // is what the buffer is *in*, which does not depend on whether this
        // frame happened to write it, and a free tile's buffer still has to
        // arrive in the state the next frame's import claims.
        for &buffer in selection {
            pass = pass.use_buffer(buffer, ResourceState::ShaderReadWrite);
        }
        // The skinned vertices this pass may pull, and the reason it is declared
        // here as well as on the colour passes: a cascade draws the same
        // geometry out of the same pool, so a shadow that fell before the
        // dispatch was visible would be cast by the previous pose — a shadow
        // that does not match its caster, on a frame whose picture is otherwise
        // right.
        if let Some(vertices) = reads.skinned {
            pass = pass.read_buffer(vertices);
        }
        for (_, draws) in &generated {
            pass = read_draw_sources(pass, draws, self.emit);
        }
        // The atlas's own split by material mode: an opaque bucket's tile is
        // drawn with no fragment stage in a scene that has a cutout in it. Every
        // view draws every partition — one call per bucket, per range of
        // buckets, or behind a task stage one flat call, per view, under a
        // pipeline per mode.
        let tile_partitions = self.depth_partitions(bucket_draws);

        // Counted off the two loops the body below runs, before it takes them:
        // every partition's calls per occupied view. `ForwardRenderer::counters`
        // is what reports it, and reading it back off the same `Vec`s is what
        // makes it move when the tile allocation does.
        let recorded = views.len() as u64
            * tile_partitions
                .iter()
                .map(BucketDraws::call_count)
                .sum::<u64>();
        // And the tile resets beside them, which are direct draws of one
        // instance rather than indirect ones: a frame that cleared the whole
        // attachment records none, and a frame that loaded it records one per
        // tile it redraws.
        let clears = if self.shadow.shadow_atlas_clears {
            0
        } else {
            views.len() as u64
        };

        // What the image will hold once this body has run, carried into it so
        // that *recording* the pass is not what claims the atlas was drawn — see
        // [`ForwardRenderer::shadow_atlas_drawn`].
        let ran = Arc::clone(&self.shadow.shadow_pass_ran);
        let pass_id = self.shadow.shadow_pass_id;
        // The tiles this pass redraws have to be reset before anything is drawn
        // into them, and on a frame that loaded the attachment there is nothing
        // else that will — see [`MeshModules::depth_clear_pipeline`]. A frame
        // that cleared has already had every tile reset by the attachment, so
        // this is `None` and the recording is the one that shipped.
        let clear = (!self.shadow.shadow_atlas_clears).then_some(self.shadow.shadow_clear_pipeline);
        // **The reset draw has to bind a group, and only a browser says so.**
        // `MeshModules::depth_clear_pipeline` builds this pipeline from
        // `mesh_pipeline_layout`, so its layout declares group 0 whether or not
        // the one triangle's vertex shader reads a byte of it — and WebGPU
        // refuses a draw with any group the *layout* declares left unset, where
        // Vulkan and the others only care about what the shader dereferences. An
        // unbound reset therefore fails no native run and rejects the whole
        // browser frame: `No bind group set at group index 0` arrives when the
        // encoder is finished, so every pass recorded after it is thrown away
        // with it and the canvas stays at the clear colour.
        //
        // Any bucket's offset does: the block is what the mesh draws index and
        // this draw reads none of it, so what matters is that the offset is one
        // the layout accepts rather than which bucket it names.
        let clear_layout = bucket_draws.layout;
        let clear_offset = bucket_draws
            .calls
            .first()
            .map_or(0, |(constant_offset, ..)| *constant_offset);
        pass.execute(move |ctx| {
            ran.store(pass_id, Ordering::Relaxed);
            let encoder = ctx.encoder();
            if let Some(clear) = clear {
                encoder.bind_graphics_pipeline(clear);
                for (view, tile, _, _) in &views {
                    set_shadow_tile(encoder, *tile);
                    encoder.bind_group(0, groups[*view], &[clear_offset], clear_layout);
                    encoder.draw(0..TILE_CLEAR_VERTICES, 0..1);
                }
            }
            for partition in &tile_partitions {
                partition.open(encoder);
                for (view, tile, cull, region) in &views {
                    set_shadow_tile(encoder, *tile);
                    partition.record_region(encoder, groups[*view], &generated[*cull].1, *region);
                }
            }
        });
        (recorded, clears)
    }

    /// Records the sun's reflective shadow map pass, over cascade 0's bind group
    /// and draws.
    fn record_sun_rsm_pass(
        &self,
        graph: &mut RenderGraph<'_>,
        pass: SunRsmPass<'_>,
    ) -> (RsmTargets, u64) {
        let SunRsmPass {
            decls,
            cascade_group,
            cascade_draws,
            bucket_calls,
            pipeline: rsm_pipeline,
        } = pass;
        let ShadowPassDecls {
            placeholder,
            reads,
            selection,
            ..
        } = decls;
        let extent = rsm::extent();
        let sun = RsmTargets {
            albedo: graph.create_image("rsm-albedo", rsm::albedo_target(extent)),
            normal: graph.create_image("rsm-normal", rsm::normal_target(extent)),
            world: graph.create_image("rsm-world", rsm::world_target(extent)),
        };
        // Its own depth, cleared and discarded: it resolves which surface a
        // texel of the map holds and nothing reads it afterwards.
        let rsm_depth = graph.create_image("rsm-depth", rsm::depth_target(extent));
        let mut rsm = graph
            .add_render_pass("rsm")
            // **Cleared, and the world target's clear is load-bearing**: `w` is
            // the coverage flag `RsmOutput::world` writes, so a texel the pass
            // draws nothing into reads back zero there and the gather skips it.
            // Without the clear the world origin would stand in for every part
            // of the cascade the geometry does not cover.
            .clear_color(sun.albedo, [0.0; 4])
            .clear_color(sun.normal, [0.0; 4])
            .clear_color(sun.world, [0.0; 4])
            .clear_depth(rsm_depth)
            // The same declarations the cascade above makes, for the same
            // reason: every group of the mesh layout names these, and this pass
            // binds one of those groups. Unlike the cascade, this one has a
            // fragment stage — so the pages really are sampled here.
            .read_image(placeholder)
            .read_image(reads.occlusion_placeholder)
            .read_image(reads.pages.base_color)
            .read_image(reads.pages.normal)
            .read_image(reads.pages.mro)
            .read_image(reads.pages.emissive)
            .read_buffer(reads.probes);
        if let Some(vertices) = reads.skinned {
            rsm = rsm.read_buffer(vertices);
        }
        // Cascade 0's cluster-selection buffer, which the mesh path's stages
        // write — declared on the atlas pass's terms, and only for the one view
        // this pass draws.
        if let Some(&buffer) = selection.get(CASCADE_ZERO_VIEW) {
            rsm = rsm.use_buffer(buffer, ResourceState::ShaderReadWrite);
        }
        rsm = read_draw_sources(rsm, &cascade_draws, self.emit);
        // Split by side, on the colour pass's terms: this stage cuts the alpha
        // mask itself, so the only thing it cannot say inside the fragment stage
        // is which faces the rasteriser keeps.
        let rsm_partitions = self.sided_partitions(bucket_calls, rsm_pipeline);
        let rsm_recorded: u64 = rsm_partitions.iter().map(BucketDraws::call_count).sum();
        rsm.execute(move |ctx| {
            let encoder = ctx.encoder();
            for partition in &rsm_partitions {
                partition.open(encoder);
                partition.record(encoder, cascade_group, &cascade_draws);
            }
        });
        (sun, rsm_recorded)
    }

    /// Records the punctual reflective shadow map pass, over the shadowed
    /// lights' faces.
    fn record_punctual_rsm_pass(
        &self,
        graph: &mut RenderGraph<'_>,
        pass: PunctualRsmPass<'_>,
    ) -> (RsmTargets, u64) {
        let PunctualRsmPass {
            decls,
            faces,
            views,
            sources,
            bucket_calls,
            pipeline: rsm_pipeline,
        } = pass;
        let ShadowPassDecls {
            placeholder,
            reads,
            selection,
            ..
        } = decls;
        let punctual_extent = rsm::punctual_extent();
        let punctual_targets = RsmTargets {
            albedo: graph.create_image("rsm-punctual-albedo", rsm::albedo_target(punctual_extent)),
            normal: graph.create_image("rsm-punctual-normal", rsm::normal_target(punctual_extent)),
            world: graph.create_image("rsm-punctual-world", rsm::world_target(punctual_extent)),
        };
        let punctual_depth =
            graph.create_image("rsm-punctual-depth", rsm::depth_target(punctual_extent));
        let mut punctual_pass = graph
            .add_render_pass("rsm-punctual")
            // Cleared on the map above's terms, and the world target's clear is
            // load-bearing for its reason as well as for one of this map's own:
            // the tiles the cascades would hold are drawn into by nothing at
            // all, and a coverage flag of zero is what keeps the gather out of
            // them.
            .clear_color(punctual_targets.albedo, [0.0; 4])
            .clear_color(punctual_targets.normal, [0.0; 4])
            .clear_color(punctual_targets.world, [0.0; 4])
            .clear_depth(punctual_depth)
            .read_image(placeholder)
            .read_image(reads.occlusion_placeholder)
            .read_image(reads.pages.base_color)
            .read_image(reads.pages.normal)
            .read_image(reads.pages.mro)
            .read_image(reads.pages.emissive)
            .read_buffer(reads.probes);
        if let Some(vertices) = reads.skinned {
            punctual_pass = punctual_pass.read_buffer(vertices);
        }
        // Each face's own cluster-selection buffer, which the mesh path's stages
        // write — declared on the atlas pass's terms, and only for the views
        // this pass draws.
        for face in faces {
            if let Some(&buffer) = selection.get(face.view) {
                punctual_pass = punctual_pass.use_buffer(buffer, ResourceState::ShaderReadWrite);
            }
        }
        for draws in sources {
            punctual_pass = read_draw_sources(punctual_pass, draws, self.emit);
        }
        let punctual_partitions = self.sided_partitions(bucket_calls, rsm_pipeline);
        let punctual_recorded = views.len() as u64
            * punctual_partitions
                .iter()
                .map(BucketDraws::call_count)
                .sum::<u64>();
        punctual_pass.execute(move |ctx| {
            let encoder = ctx.encoder();
            // The partition is **outside** the view loop, on the shadow atlas's
            // terms: one pipeline bind covers every face of that side.
            for partition in &punctual_partitions {
                partition.open(encoder);
                for (group, tile, draws, region) in &views {
                    set_shadow_tile(encoder, *tile);
                    partition.record_region(encoder, *group, draws, *region);
                }
            }
        });
        (punctual_targets, punctual_recorded)
    }

    /// Which lights hold the atlas's light tiles this frame, and where each
    /// map was laid out.
    ///
    /// **The observable the priority rung otherwise has none for.** A map's
    /// *size* leaves no trace in the picture that a golden can hold anyone to:
    /// a light demoted to a quarter of a cell draws a slightly softer shadow,
    /// which is a perfectly plausible frame and one a re-bless accepts.
    /// [`Selection::atlas_rect`](crate::shadow::Selection) off this is what
    /// says which level the allocator actually handed out, and
    /// `crates/crcbl/tests/mesh_e2e/shadow_tiles.rs` is what reads it.
    ///
    /// Named for the selection's own subject rather than for its type, because
    /// [`Self::shadow_selection`] is a *buffer* — the cut a cascade
    /// descended to — and two accessors of one name is a caller reaching for
    /// the wrong one.
    ///
    /// It is this frame's answer, written by [`Self::begin_frame`]: before the
    /// first frame every slot is free.
    /// Whether this frame took the shadow atlas as an earlier frame left it,
    /// rather than drawing it again.
    ///
    /// The static-caching rung, read back. True means this frame recorded
    /// **no** shadow cull and no shadow pass, and every map sampled through
    /// [`Self::shadow_lights`]'s rectangles is the one the last frame that did
    /// draw put there — so a caller comparing two frames' pass lists, draw
    /// counts or GPU timings has to know which of them redrew.
    ///
    /// Decided by [`Self::begin_frame`] out of everything each group of the
    /// atlas is a function of — see `ForwardRenderer::shadow_group_record` —
    /// and it answers `false` before the first frame, because no frame has been
    /// opened and so none of them has held anything.
    ///
    /// **Whole-atlas, and since the cadence rung a frame can be neither.** A
    /// frame that redraws one map and holds another answers `false` here and
    /// `false` from [`Self::shadow_slot_redrawn`] for the maps it held; the two
    /// together are what say which.
    #[must_use]
    pub const fn shadow_atlas_cached(&self) -> bool {
        self.shadow.shadow_atlas_cached
    }

    /// Whether this frame redrew cascade `cascade`'s map, rather than keeping
    /// the one an earlier frame put there.
    ///
    /// The cadence rung, read back. **The observable that rung otherwise has
    /// none for**: a held map draws a shadow lagging its caster by a frame or
    /// two, which is a perfectly plausible picture and one a golden accepts —
    /// so nothing but this distinguishes a cadence that is working from one
    /// that is not running at all.
    ///
    /// `false` for a `cascade` past [`shadow::CASCADES`] and before the first
    /// frame, which is the same answer for the same reason: no map was drawn
    /// there.
    #[must_use]
    pub fn shadow_cascade_redrawn(&self, cascade: usize) -> bool {
        cascade < shadow::CASCADES && self.shadow.shadow_group_redrawn[cascade]
    }

    /// Whether this frame redrew the maps of light slot `slot` —
    /// [`shadow::Selection::slots`]' index — rather than keeping the ones an
    /// earlier frame put there.
    ///
    /// [`Self::shadow_cascade_redrawn`]'s answer for the light region, and a
    /// point light's [`shadow::POINT_FACES`] faces answer together: they cull
    /// once and draw one visible set, so they are redrawn or held as one.
    #[must_use]
    pub fn shadow_slot_redrawn(&self, slot: usize) -> bool {
        slot < shadow::LIGHT_SLOTS && self.shadow.shadow_group_redrawn[shadow_cull(slot)]
    }

    /// How many tiles of the atlas this frame redrew.
    ///
    /// What [`shadow::r_shadow_faces`] is spent in, read back — so a test can
    /// say the budget bound rather than that it was configured. A cascade costs
    /// one and a point light's cube costs [`shadow::POINT_FACES`].
    #[must_use]
    pub const fn shadow_faces_redrawn(&self) -> u32 {
        self.shadow.shadow_faces_redrawn
    }

    /// Pins the shadow cadence for this renderer, or hands it back to the
    /// console.
    ///
    /// [`Self::set_effect_request`]'s shape at this knob:
    /// [`shadow::r_shadow_cadence`] and [`shadow::r_shadow_faces`] are
    /// process-global, so they are the *default* rather than the only answer —
    /// an application drawing two views at two qualities, or a test that needs a
    /// frame nothing else in the process can move, pins its own.
    ///
    /// [`None`] hands it back, which is what a renderer starts at.
    ///
    /// Read once per [`Self::begin_frame`], on `ForwardRenderer::frame_effects`'
    /// terms: this call decides it and `add_passes` acts on it.
    pub const fn set_shadow_cadence(&mut self, cadence: Option<shadow::Cadence>) {
        self.shadow.shadow_cadence_request = cadence;
    }

    /// Whether this frame ignored the cadence for at least one map because the
    /// region that map covers had moved out from under it.
    ///
    /// The cadence rung's reset on a moving light or a camera cut, made
    /// precise: a map is *reset* rather than merely out of date when the centre
    /// it is projected from has moved further than the map's own reach — a
    /// light further than its own radius, or a cascade's eye further than the
    /// sphere that cascade was fitted to. Holding such a map is not a shadow
    /// that lags; it is a shadow of somewhere else.
    ///
    /// A frame whose atlas was **relaid** — a light gained, lost or resized a
    /// tile, or shadows were switched on or off — answers `true` as well, and
    /// that frame redraws every map it has: the only clear this seam can make
    /// covers the whole image, so there is nothing left to hold.
    #[must_use]
    pub const fn shadow_cadence_reset(&self) -> bool {
        self.shadow.shadow_cadence_reset
    }

    #[must_use]
    pub const fn shadow_lights(&self) -> &shadow::Selection {
        &self.shadow.shadow_lights
    }

    /// The shadow atlas, for a caller that wants to read it back.
    ///
    /// **The observable this whole slice can otherwise hide behind.** A shadow
    /// pass that renders nothing leaves every texel at
    /// [`depth::CLEAR`](crcbl_hal::depth::CLEAR) and produces a frame in which
    /// everything is lit — which is a perfectly plausible picture and matches
    /// any golden blessed from it. Copying this image back and finding a texel
    /// that is not the clear value is what distinguishes the two.
    ///
    /// It is created with
    /// [`ImageUsage::TRANSFER_SRC`](crcbl_hal::ImageUsage::TRANSFER_SRC) for
    /// exactly that, and its extent is [`shadow::atlas_extent`].
    #[must_use]
    pub const fn shadow_atlas(&self) -> crcbl_hal::ImageHandle {
        self.shadow.shadow_atlas
    }

    /// The view [`shadow_atlas`](Self::shadow_atlas) is bound and imported
    /// through, for a reader importing the atlas into a graph of its own.
    #[must_use]
    pub const fn shadow_atlas_view(&self) -> ImageViewHandle {
        self.shadow.shadow_atlas_view
    }

    /// **A test hook**: from the next [`begin_frame`](Self::begin_frame),
    /// rewrites every block the shadow atlas's depth pass is fed with `tamper`
    /// on its way to the GPU, or stops doing so with [`None`] — the default,
    /// and the only value a frame outside a test runs under.
    ///
    /// Applied **after** the atlas cache has read the blocks, so the rewrite is
    /// invisible to the decision whether to redraw a map and visible only to the
    /// depth pass that draws it. That is what makes it a probe of the shaders:
    /// `crcbl`'s `mesh_e2e` `shadow_block_reads` draws the atlas with each
    /// [`UniformsReader::ColourOnly`] entry of [`FRAME_UNIFORMS_READERS`]
    /// perturbed through here and holds the depth to the untampered frame's, bit
    /// for bit. It reaches the atlas's views alone — not the probe updater's
    /// shadows-off writes, which draw nothing into the atlas.
    pub fn set_shadow_view_tamper(&mut self, tamper: Option<fn(&mut mesh::FrameUniforms)>) {
        self.shadow.shadow_view_tamper = tamper;
    }

    /// Creates the shadow atlas, its placeholder and both views.
    pub(super) fn build_shadow_atlas_images(
        device: &dyn Device,
        rollback: &mut Rollback,
    ) -> Result<ShadowAtlasImages, HalError> {
        // --- the shadow map's own resources ---
        //
        // Before the bind groups, because every one of them names the atlas or
        // the placeholder standing in for it.
        let (atlas_width, atlas_height) = shadow::atlas_extent();
        let shadow_atlas = device.create_image(&ImageDesc {
            label: Some("shadow atlas"),
            image_type: ImageType::D2,
            format: Format::D32Float,
            extent: crcbl_hal::Extent3d::d2(atlas_width, atlas_height),
            mip_levels: 1,
            samples: 1,
            // `TRANSFER_SRC` so a test can copy the cascades back and check
            // that something was written into them. A shadow map that stayed at
            // its clear value produces a frame that looks entirely plausible —
            // everything is lit — so the readback is the only thing that can
            // tell a working pass from one that drew nothing.
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT
                .union(ImageUsage::SAMPLED)
                .union(ImageUsage::TRANSFER_SRC),
        })?;
        rollback.images.push(shadow_atlas);
        let shadow_atlas_view = device.create_image_view(&ImageViewDesc {
            label: Some("shadow atlas"),
            image: shadow_atlas,
            view_type: ImageViewType::D2,
            format: Format::D32Float,
            range: ImageSubresourceRange::all(Format::D32Float),
        })?;
        rollback.image_views.push(shadow_atlas_view);

        let shadow_placeholder = device.create_image(&ImageDesc {
            label: Some("shadow placeholder"),
            image_type: ImageType::D2,
            format: Format::D32Float,
            extent: crcbl_hal::Extent3d::d2(1, 1),
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT.union(ImageUsage::SAMPLED),
        })?;
        rollback.images.push(shadow_placeholder);
        let shadow_placeholder_view = device.create_image_view(&ImageViewDesc {
            label: Some("shadow placeholder"),
            image: shadow_placeholder,
            view_type: ImageViewType::D2,
            format: Format::D32Float,
            range: ImageSubresourceRange::all(Format::D32Float),
        })?;
        rollback.image_views.push(shadow_placeholder_view);

        Ok(ShadowAtlasImages {
            atlas: shadow_atlas,
            atlas_view: shadow_atlas_view,
            placeholder: shadow_placeholder,
            placeholder_view: shadow_placeholder_view,
        })
    }

    /// Creates the shadow cull generators and extracts their per-frame handles.
    fn create_shadow_draws(
        env: &BuildEnv<'_, '_, '_>,
        uploads: &mut UploadBatch<'_>,
        built: &BuiltScene,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<Vec<TileBuffers>, HalError> {
        let device = env.device;
        let culls_clusters = env.culls_clusters;
        let scene = env.scene;
        let tables = &built.tables;
        let buckets = &built.buckets;
        let clusters = &built.clusters;
        let instance_buffers: &[BufferHandle] = &tables.instance_buffers;
        let mesh_table = tables.mesh_table;
        let bucket_meshes: &[u32] = &buckets.bucket_meshes;
        let bucket_modes: &[u32] = &buckets.bucket_modes;
        let bucket_clusters: &[u32] = &clusters.bucket_clusters;
        let bucket_cluster_bases: &[u32] = &clusters.bucket_cluster_bases;
        let mesh_levels: &[level_select::MeshLevels] = &buckets.mesh_levels;
        let level_groups: &[level_select::LevelGroup] = &buckets.level_groups;
        let level_meshes: &[u32] = &buckets.level_meshes;

        // The cull, once per cascade and once per shadowed light. Each gets its
        // own `DrawGen` and therefore its own frustum, survivor list and
        // indirect arguments — which is what "one cull dispatch per cascade and
        // per shadowed light against the same pools" means, and why the
        // instance ring and the mesh table below are the same handles the
        // camera's cull was given.
        //
        // **One per light rather than one per tile**, which is the shadows
        // plan's fourth decision and what `SHADOW_CULLS` is: a point light's
        // six faces cull against the light's sphere once and draw that one
        // visible set through six matrices.
        //
        // **Built for every slot, including the ones no light may ever hold.** A
        // generator's buffers are sized by the instance capacity rather than by
        // the scene, so building one on demand would mean allocating device
        // memory inside `begin_frame` — and a frame that cannot allocate is a
        // frame that cannot draw. The unused ones cost memory and no dispatch:
        // `add_shadow_pass` records passes for the occupied slots alone.
        for cull in 0..SHADOW_CULLS {
            // Into the rollback as each is built, on the same terms as the
            // camera's: a failure two culls in has to release the first one,
            // and the rollback is the only thing that knows about it.
            let label = if cull < shadow::CASCADES {
                format!("shadow cascade {cull}")
            } else {
                format!("shadow light {}", cull - shadow::CASCADES)
            };
            let draws = DrawGen::new(
                device,
                uploads,
                rollback
                    .draw_pipelines
                    .as_ref()
                    .unwrap_or_else(|| unreachable!("built ahead of the camera")),
                &DrawGenDesc {
                    label: Some(&label),
                    instances: instance_buffers,
                    mesh_table,
                    bucket_meshes,
                    bucket_modes,
                    bucket_clusters,
                    bucket_cluster_bases,
                    mesh_levels,
                    level_groups,
                    level_meshes,
                    instance_capacity: scene.capacities.instances,
                    // No view's: a shadow map is drawn from everything resident
                    // that casts, so an instance a camera hides still casts its
                    // shadow and one `set_instance_casts_shadow` turned off does
                    // not — on every geometry path, since this is the cull they
                    // all draw from. The reflective shadow maps draw these same
                    // survivors, so such an instance bounces no light either.
                    hidden_view: mesh::GpuInstance::CASTS_NO_SHADOW,
                    // A light slot may hold a point light, whose six faces cull
                    // separately into six regions of the one generator; a
                    // cascade never does.
                    mode: if cull < shadow::CASCADES {
                        crcbl_shaders::draw_gen::DrawMode::Plain
                    } else {
                        crcbl_shaders::draw_gen::DrawMode::Faces
                    },
                    task_lanes: view::task_lanes(culls_clusters),
                },
            )?;
            rollback.shadow_draws.push(draws);
            service();
        }
        // The handles are `Copy` and are read out here for the same reason the
        // camera's are: the pool they came from is the rollback's now.
        let tile_buffers: Vec<TileBuffers> = rollback
            .shadow_draws
            .iter()
            .map(|draws| TileBuffers {
                runs: (0..instance_buffers.len())
                    .map(|frame| draws.runs(frame))
                    .collect(),
                args: (0..instance_buffers.len())
                    .map(|frame| draws.args(frame))
                    .collect(),
                cull_params: (0..instance_buffers.len())
                    .map(|frame| draws.cull_params(frame))
                    .collect(),
                cull_stats: (0..instance_buffers.len())
                    .map(|frame| draws.visible_count(frame))
                    .collect(),
                group_state: draws.group_state(),
            })
            .collect();

        Ok(tile_buffers)
    }

    /// Builds every shadow view's uniform block and bind group.
    fn create_shadow_groups(
        env: &BuildEnv<'_, '_, '_>,
        built: &BuiltScene,
        tile_buffers: &[TileBuffers],
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<ShadowViews, HalError> {
        let device = env.device;
        let emit = env.emit;
        let tables = &built.tables;
        let clusters = &built.clusters;
        let images = &built.images;
        let instance_buffers: &[BufferHandle] = &tables.instance_buffers;
        let vertices = tables.vertices;
        let draw_constants = built.draw_constants.buffer;
        let mesh_table = tables.mesh_table;
        let material_buffer = tables.material_buffer;
        let page_bindings = tables.pages.bindings;
        let probe_buffers: &[BufferHandle] = &tables.probe_buffers;
        let mesh_layout = built.mesh_layout;
        let shadow_sampler = images.shadow_sampler;
        let tile_selection = &clusters.tile_selection;
        let specular_dfg = images.specular_dfg;
        let ltc_table = images.ltc_table;
        let shadow_placeholder_view = images.shadow_placeholder_view;
        let ambient_occlusion_placeholder = images.ambient_occlusion_placeholder;
        let contact_shadow_placeholder = images.contact_shadow_placeholder;
        let probe_visibility_placeholder = images.probe_visibility_placeholder;
        let primary = rollback.primary.as_ref().expect("just stored");

        let mut shadow_uniforms = Vec::with_capacity(FRAMES_IN_FLIGHT);
        let mut shadow_groups = Vec::with_capacity(FRAMES_IN_FLIGHT);
        let mut shadow_selection = Vec::with_capacity(FRAMES_IN_FLIGHT);
        let mut shadow_group_entries = Vec::with_capacity(FRAMES_IN_FLIGHT);
        for (frame, &slot_instances) in instance_buffers.iter().enumerate() {
            // Everything a group of this layout names that is the same in all of
            // this frame's — the camera's list and table buffers included, which
            // a shadow view binds because the layout declares them and reads
            // nothing of. The per-group half is what `MeshGroup` below varies,
            // and the two exist so the colour pass's group and the shadow pass's
            // are one description rather than two that agree today.
            let shared = SharedBindings {
                vertices,
                draw_constants,
                mesh_table,
                materials: material_buffer,
                pages: page_bindings,
                clusters: rollback.clusters.as_ref(),
                shadow_sampler,
                lights: primary.lights.lights(frame),
                light_grid: primary.lights.grid(frame),
                probes: probe_buffers[frame],
                tables: primary.draws.tables(),
                specular_dfg: specular_dfg.view,
                ltc_table: ltc_table.view,
            };

            // The same layout again, once per shadow view, differing in exactly
            // the things a view is: which matrix, and which cull's survivors.
            //
            // **The view's own uniforms and the cull's shared buffers**, which
            // is the whole of what a point light's six faces are: one visible
            // set, six matrices. `shadow_cull` is the map from a view to the
            // generator behind it, and it is a compile-time one because a bind
            // group names its buffers when it is created — where a face's *tile*
            // is decided per frame and reaches the device as a viewport.
            let mut frame_shadow_uniforms = Vec::with_capacity(SHADOW_VIEWS);
            let mut frame_shadow_groups = Vec::with_capacity(SHADOW_VIEWS);
            let mut frame_shadow_selection = Vec::with_capacity(SHADOW_VIEWS);
            let mut frame_shadow_entries = Vec::with_capacity(SHADOW_VIEWS);
            for view in 0..SHADOW_VIEWS {
                let buffers = &tile_buffers[if view < shadow::CASCADES {
                    view
                } else {
                    shadow_cull((view - shadow::CASCADES) / shadow::POINT_FACES)
                }];
                let tile_uniforms = device.create_buffer(&BufferDesc {
                    label: Some("shadow view uniforms"),
                    size: mesh::FRAME_UNIFORMS_SIZE as u64,
                    usage: BufferUsage::UNIFORM,
                    memory: MemoryLocation::HostUpload,
                })?;
                rollback.buffers.push(tile_uniforms);
                let entries = MeshGroup {
                    uniforms: tile_uniforms,
                    instances: slot_instances,
                    runs: buffers.runs[frame],
                    args: buffers.args[frame],
                    // The amplification stage culls clusters against whatever
                    // frustum is in this block, and against
                    // `frame.camera_position` — which in a view's copy is the
                    // *light*. So the per-cluster cull rejects what faces away
                    // from the light, which is the right question for a shadow
                    // map and the wrong one to have asked with the camera's
                    // frustum.
                    cull_params: buffers.cull_params[frame],
                    cull_stats: buffers.cull_stats[frame],
                    // **This view's own**, and not the colour pass's: that pass
                    // is recorded last and would write over it. See
                    // `ShadowState::shadow_selection`.
                    cluster_selection: tile_selection.get(view).map(|ring| ring[frame]),
                    // Its cull's — see `TileBuffers::group_state`, which is
                    // where that budget is argued.
                    group_state: emit.is_mesh().then_some(buffers.group_state),
                    shadow_map: shadow_placeholder_view,
                    // A cascade shades nothing — the pipeline has no fragment
                    // stage — so this slot exists only because Metal
                    // materialises every global into every entry point.
                    ambient_occlusion: ambient_occlusion_placeholder.view,
                    contact_shadow: contact_shadow_placeholder.view,
                    probe_visibility: probe_visibility_placeholder.view,
                }
                .entries(&shared);
                let group = device.create_bind_group(&BindGroupDesc {
                    label: Some("shadow view"),
                    layout: mesh_layout,
                    entries: &entries,
                    variable_count: None,
                })?;
                rollback.bind_groups.push(group);
                frame_shadow_uniforms.push(tile_uniforms);
                frame_shadow_groups.push(group);
                frame_shadow_entries.push(entries);
                frame_shadow_selection.extend(tile_selection.get(view).map(|ring| ring[frame]));
            }
            shadow_uniforms.push(frame_shadow_uniforms);
            shadow_groups.push(frame_shadow_groups);
            shadow_group_entries.push(frame_shadow_entries);
            shadow_selection.push(frame_shadow_selection);
            service();
        }

        Ok(ShadowViews {
            uniforms: shadow_uniforms,
            groups: shadow_groups,
            selection: shadow_selection,
            group_entries: shadow_group_entries,
        })
    }

    /// Creates each shadow cull and then the shadow views' bind groups.
    pub(super) fn build_shadow_views(
        env: &BuildEnv<'_, '_, '_>,
        uploads: &mut UploadBatch<'_>,
        built: &BuiltScene,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<ShadowViews, HalError> {
        let tile_buffers = Self::create_shadow_draws(env, uploads, built, rollback, service)?;
        Self::create_shadow_groups(env, built, &tile_buffers, rollback, service)
    }
}

/// The shadow atlas, its one-texel stand-in and both views.
pub(super) struct ShadowAtlasImages {
    pub(super) atlas: ImageHandle,
    pub(super) atlas_view: ImageViewHandle,
    pub(super) placeholder: ImageHandle,
    pub(super) placeholder_view: ImageViewHandle,
}

/// Every shadow view's uniform buffers, bind groups and entries.
pub(super) struct ShadowViews {
    pub(super) uniforms: Vec<Vec<BufferHandle>>,
    pub(super) groups: Vec<Vec<BindGroupHandle>>,
    pub(super) selection: Vec<Vec<BufferHandle>>,
    pub(super) group_entries: Vec<Vec<Vec<BindGroupEntry>>>,
}
