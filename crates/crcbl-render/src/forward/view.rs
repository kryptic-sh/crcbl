//! One camera's share of the forward frame.
//!
//! [`ForwardRenderer`] owns two kinds of state, and this module is the line
//! between them. The **scene** is what every camera draws: the geometry and
//! instance pools, the materials and their pages, the probes, the shadow atlas
//! and everything that decides what it holds. A **view** is what one camera
//! needs to turn that scene into a picture: its own cull and the survivor lists
//! it writes, its frame block, its light clustering, its bind groups and the
//! ring of per-frame blocks every screen-space pass keeps.
//!
//! # Why the line is here
//!
//! Everything on this side is either sized by what one camera sees or carries
//! one camera's history from a frame to the next. Topic 25's
//! hysteresis lives in [`DrawGen::group_state`], so two cameras sharing one
//! generator would each undo the other's cut. Auto-exposure reads the previous
//! slot's measurement, and [`View::previous_view_projection`] is where the
//! motion vectors come from. Every one of those is wrong the moment a second
//! camera writes it.
//!
//! Nothing on the other side is. An instance is where it is whoever looks at
//! it, and the shadow atlas is drawn once for the frame.

use super::*;

mod begin;
mod build;
mod desc;
mod passes;
mod pipelines;
mod renderer;

pub(super) use begin::ViewFrame;
pub use desc::{
    FrameTargets, MAX_VIEWS, ViewBackground, ViewDesc, ViewId, ViewLighting, ViewMask, ViewTarget,
};
pub(super) use passes::{FramePasses, Overlays, TonemapPipeline, ViewOutput};
pub(super) use pipelines::{ContentPasses, ViewPipelineLayouts, ViewPipelines};

/// Everything [`View::build`] reads out of the scene it draws.
///
/// Handles and borrowed tables, and nothing a view owns: each is created and
/// destroyed by [`ForwardRenderer`], which outlives every view built against
/// it.
pub(super) struct ViewInputs<'a> {
    /// Which view this is, whose bit its cull rejects instances on.
    pub(super) id: ViewId,
    /// The effects it may draw — see [`ViewDesc::effects`].
    pub(super) effects: RenderEffects,
    /// The effects its first frame is expected to draw, whose passes are built
    /// now rather than on that frame — see [`View::build_passes`]. A guess,
    /// and only a cost either way: one it misses is built by the frame that
    /// asks for it, and one it names that no frame asks for is built for
    /// nothing.
    pub(super) expected: RenderEffects,
    /// What it draws where no geometry is — see [`ViewDesc::background`].
    pub(super) background: ViewBackground,
    /// What lights it — see [`ViewDesc::lighting`].
    pub(super) lighting: ViewLighting,
    /// The format the caller's target has, which the resolves and the upscale
    /// write.
    pub(super) target_format: Format,
    /// Whether its first frame is expected to be drawn below its target's
    /// extent, which builds the upscale now on [`ViewInputs::expected`]'s
    /// terms.
    pub(super) expected_upscale: bool,
    /// Which call the forward pass records.
    pub(super) emit: EmitTail,
    /// The instance ring, one buffer per frame in flight.
    pub(super) instances: &'a [BufferHandle],
    /// The mesh table's buffer.
    pub(super) mesh_table: BufferHandle,
    /// The renderer's one set of draw-generation pipelines, which this view's
    /// generator dispatches and does not build — see [`DrawGenPipelines`].
    pub(super) draw_pipelines: &'a Arc<DrawGenPipelines>,
    /// The bucket and level tables every generator of the scene is built from
    /// — see [`DrawGenDesc`].
    pub(super) bucket_meshes: &'a [u32],
    pub(super) bucket_modes: &'a [u32],
    pub(super) bucket_clusters: &'a [u32],
    pub(super) bucket_cluster_bases: &'a [u32],
    pub(super) mesh_levels: &'a [level_select::MeshLevels],
    pub(super) level_groups: &'a [level_select::LevelGroup],
    pub(super) level_meshes: &'a [u32],
    /// [`SceneDesc::capacities`]' instance and light counts.
    pub(super) instance_capacity: u32,
    pub(super) light_capacity: u32,
    /// §3.5's clusters, on the mesh path only.
    pub(super) clusters: Option<&'a ClusterPool>,
    /// [`DrawGenDesc::task_lanes`] for this view's generator: the task chunk
    /// where the mesh tail runs behind the amplification stage, zero
    /// everywhere else.
    pub(super) task_lanes: u32,
    /// The mesh layout every group below is built against.
    pub(super) mesh_layout: BindGroupLayoutHandle,
    /// The scene's half of every group — see [`SharedBindings`]. The pages
    /// and their sampler are per slot, because [`ForwardRenderer::adopt_pages`]
    /// moves each slot to new ones on that slot's own frame.
    pub(super) vertices: BufferHandle,
    pub(super) draw_constants: BufferHandle,
    pub(super) materials: BufferHandle,
    pub(super) pages: &'a [PageBindings],
    pub(super) probes: &'a [BufferHandle],
    pub(super) specular_dfg: ImageViewHandle,
    pub(super) ltc_table: ImageViewHandle,
    /// The renderer's sky prefilter table, which the view's [`Ssr`] borrows —
    /// see [`crate::ssr::Ssr::sky_prefilter_view`].
    pub(super) sky_prefilter: ImageViewHandle,
    /// The shadow atlas and the sampler that compares against it.
    pub(super) shadow_map: ImageViewHandle,
    pub(super) shadow_sampler: SamplerHandle,
    /// The stand-ins a group names until the forward pass rebuilds it against
    /// the frame's own images.
    pub(super) ambient_occlusion: ImageViewHandle,
    pub(super) contact_shadow: ImageViewHandle,
    pub(super) probe_visibility: ImageViewHandle,
}

/// Declares everything a depth prepass binds — the early one and, with the
/// occlusion cull on, the late one, which bind the same group and draw from the
/// same generator.
/// [`DrawGenDesc::task_lanes`] for a renderer whose mesh pipeline does or does
/// not carry the amplification stage — see
/// [`ForwardRenderer::culls_clusters`]. Every generator of one renderer takes
/// the same answer, because every pass draws through the same pipeline kind.
pub(super) fn task_lanes(culls_clusters: bool) -> u32 {
    if culls_clusters {
        crcbl_shaders::meshlet::TASK_LANES
    } else {
        0
    }
}

/// One camera's resources and history — see the [module docs](self).
#[derive(Debug)]
pub(super) struct View {
    /// The effects this view may draw, as [`ViewDesc::effects`] asked for them.
    pub(super) effects: RenderEffects,
    /// What this view draws where no geometry is, as
    /// [`ViewDesc::background`] asked for it.
    pub(super) background: ViewBackground,
    /// What lights this view, as [`ViewDesc::lighting`] asked for it.
    pub(super) lighting: ViewLighting,
    /// The format the caller's target has, which the resolves and the upscale
    /// are built against when [`View::build_passes`] first needs them.
    pub(super) target_format: Format,
    /// What this frame draws in this view: the frame's resolved effects under
    /// [`View::effects`], frozen by [`View::begin_frame`] so that the frame's
    /// two halves agree on it.
    pub(super) frame_effects: RenderEffects,
    /// Whether this frame puts the atmosphere's air in front of this view's
    /// surfaces — an atmosphere under [`ViewLighting::Scene`] — frozen by
    /// [`View::begin_frame`] beside [`View::frame_effects`] and for its
    /// reason: the block that switch writes and the composite
    /// [`View::add_passes`] adds for it have to agree.
    pub(super) frame_aerial: bool,
    /// The internal extent this frame is drawn at in this view, and its
    /// target's, frozen by [`View::begin_frame`] beside
    /// [`View::frame_effects`] and for its reason: that call wrote the blocks
    /// for these extents and built the upscale where they differ, so the
    /// frame's passes are recorded at them and a target of any other extent is
    /// refused — see [`ForwardRenderer::add_passes`].
    pub(super) frame_extent: (u32, u32),
    pub(super) frame_target_extent: (u32, u32),
    /// The extent of the image the reflection march writes this frame —
    /// [`crate::ssr::march_extent`] of the frame's extent at
    /// `crate::ssr::r_ssr_resolution` — frozen by [`View::begin_frame`] beside
    /// [`View::frame_effects`] and for its reason: the block that tells
    /// `ssr.slang` this extent and the image [`View::add_passes`] creates at it
    /// have to agree, and the console can move the variable between the two.
    pub(super) frame_ssr_extent: (u32, u32),
    /// The frame serial [`View::begin_frame`] last ran for — see
    /// [`ForwardRenderer::frame_serial`]. A secondary view records passes only
    /// in the frame it was begun for.
    pub(super) begun: u64,
    /// The cull and draw-argument passes, and the indirect arguments they
    /// produce.
    pub(super) draws: DrawGen,
    /// One buffer per frame in flight holding the cut the descent chose, or
    /// empty where there is no amplification stage to choose one. See
    /// [`ForwardRenderer::cluster_selection`].
    pub(super) cluster_selection: Vec<BufferHandle>,
    /// The one zeroed probe row a [`ViewLighting::Fixed`] view's groups, its
    /// reflection march and its water surface bind in place of the scene's
    /// table, or `None` for a view lit by the scene — see [`View::build`].
    pub(super) fixed_probes: Option<BufferHandle>,
    /// What [`begin_frame`](ForwardRenderer::begin_frame) last handed
    /// [`DrawGen::begin_frame`], kept so a reader can compute the same cut
    /// host-side without re-deriving it from the camera.
    ///
    /// Pixels per unit, the budget a group starts expanding over, and the budget
    /// it is held down to — topic 25's hysteresis, and
    /// [`LOD_HOLD_RATIO`] is what puts the third below the second.
    pub(super) lod_params: [f32; 3],
    /// Topic 18's light list and froxel grid, and the compute pass between them.
    pub(super) lights: LightGrid,
    /// This frame's froxel grid, as [`begin_frame`](ForwardRenderer::begin_frame)
    /// decided it from the viewport and the camera.
    ///
    /// Held rather than recomputed at [`ForwardRenderer::add_passes`], because
    /// the number of froxels the dispatch covers and the number the frame block
    /// tells the fragment stage about have to be the same one.
    pub(super) grid: Grid,
    /// `[frame]`: the frame block, one per frame in flight — see the
    /// [forward module docs](super) on why it is a ring.
    pub(super) uniforms: Vec<BufferHandle>,
    /// `[frame]`: the camera's group of the mesh layout, naming this view's
    /// frame block and survivors.
    pub(super) mesh_groups: Vec<BindGroupHandle>,
    /// `[frame]`: `tonemap.slang`'s exposure block, written by
    /// [`begin_frame`](ForwardRenderer::begin_frame).
    ///
    /// One per frame in flight for the frame uniforms' reason exactly — the
    /// previous frame may still be reading last frame's while this one is
    /// written.
    pub(super) tonemap_uniforms: Vec<BufferHandle>,
    /// `[frame]`: the tonemap group, cached against the scene target's view.
    ///
    /// Rebuilt only when that view changes, which is only on a resize. The graph
    /// hands the view to the pass body; caching against it is what keeps a
    /// steady-state frame free of descriptor writes.
    ///
    /// **One per frame in flight**, for [`crate::ssao`]'s reason: this group
    /// names [`View::tonemap_uniforms`] as well as the scene transient, and that
    /// is a ring — a single cache keyed on the view alone would hand the even
    /// frames' block to the odd frames.
    pub(super) tonemap_groups: Vec<Option<(Vec<ImageViewHandle>, BindGroupHandle)>>,
    /// `[frame]`: the entries [`View::mesh_groups`] was built from.
    ///
    /// Kept because the occlusion image is a graph transient: its view is known
    /// only at execute time, so the camera's group has to be rebuilt inside the
    /// forward pass, and re-deriving twenty bindings there would mean carrying
    /// half of `build`'s locals into the frame. Exactly two entries —
    /// [`AMBIENT_OCCLUSION_BINDING`]'s and [`CONTACT_SHADOW_BINDING`]'s — differ
    /// between the stored list and what the rebuild writes.
    pub(super) mesh_group_entries: Vec<Vec<BindGroupEntry>>,
    /// `[frame]`: the entries [`View::prepass_groups`] was built from.
    ///
    /// Kept for one rebuild only: the pages' and their sampler's, which
    /// [`ForwardRenderer::adopt_pages`] performs on every group of the mesh
    /// layout a slot holds. Handles, so the cost is a few words a group.
    pub(super) prepass_group_entries: Vec<Vec<BindGroupEntry>>,
    /// `[frame]`: the camera's group rebuilt against the two screen-space
    /// channels the forward pass reads — the blurred occlusion and the contact
    /// shadow — cached against both views together.
    ///
    /// [`View::tonemap_groups`]' shape, one per frame in flight because the
    /// group it replaces is per frame in flight. Rebuilt only when a view
    /// changes, which is only on a resize or a toggle.
    ///
    /// **One cache for both channels rather than one each**, because they are
    /// two bindings of *one* group: rebuilding it twice a frame would be a
    /// descriptor write per pass per frame, which is what
    /// [`crate::ssao::cached_group`] exists to avoid. Its key is every view, so
    /// either one moving is a miss.
    ///
    /// [`View::mesh_groups`] is the fallback and is *not* dead weight: it is
    /// what the depth prepass binds, because that pass runs before there is any
    /// occlusion to name.
    pub(super) screen_channel_groups: Vec<Option<(Vec<ImageViewHandle>, BindGroupHandle)>>,
    /// `[frame]`: the depth prepass's group — the camera's, with the occlusion
    /// placeholder and **a culling-statistics buffer of its own**.
    ///
    /// The second half is the whole reason this is a group rather than
    /// [`View::mesh_groups`] reused. On the mesh-shader path the prepass runs
    /// the same amplification stage the forward pass does, and that stage counts
    /// every surviving cluster into the buffer bound at CLUSTER_CULL_STATS_BINDING — so sharing
    /// the camera's would make
    /// [`CullStats::clusters`](crate::cull_stats::CullStats::clusters) report
    /// every cluster of the frame twice, which is a plausible number and a wrong
    /// one.
    ///
    /// **Nothing reads what this counts and nothing clears it.** It is a sink: a
    /// wrapping `u32` whose value is never looked at, which is the honest price
    /// of a prepass that shares a pipeline with the pass it precedes.
    pub(super) prepass_groups: Vec<BindGroupHandle>,
    /// `[frame]`: the sink [`View::prepass_groups`] counts into.
    ///
    /// Held so the prepass can declare it and the graph can barrier it. A ring
    /// rather than one buffer for every other per-frame resource's reason: the
    /// previous frame's submission may still be writing last frame's.
    pub(super) prepass_stats: Vec<BufferHandle>,
    /// This frame's camera view-projection, as
    /// [`begin_frame`](ForwardRenderer::begin_frame) computed it.
    ///
    /// Kept because the ground grid's pass needs it and `add_passes` has no
    /// camera: recomputing it there would be a second `aspect` to get wrong, and
    /// a grid drawn through a camera the frame is not drawn with lands on the
    /// wrong pixels while still looking like a grid.
    pub(super) camera_view_proj: Mat4,
    /// The view-projection the **previous** frame was drawn with, or [`None`]
    /// before there was one.
    ///
    /// The camera-side twin of
    /// [`GpuInstance::previous_transform`](crcbl_shaders::mesh::GpuInstance::previous_transform):
    /// the pool says where each object was and this says where the viewer was,
    /// and `mesh.slang`'s `motion_vector` is what turns the pair into a screen
    /// offset. It reaches the shader as
    /// [`FrameUniforms::previous_view_proj`](crcbl_shaders::mesh::FrameUniforms::previous_view_proj).
    ///
    /// **Advanced once per frame, in
    /// [`begin_frame_body`](ForwardRenderer::begin_frame_body)** — which runs
    /// exactly once per [`InstancePool::rotate`], so the camera's history and
    /// the instances' settle on the same boundary. Advancing it anywhere a
    /// frame can reach twice would report a camera that moved half as far as it
    /// did, and a still scene would never come back to rest.
    ///
    /// [`None`] means the first frame, which is drawn with its own matrix in
    /// both slots: a camera that has not moved yet has not moved, and an
    /// identity or a zero here would put every pixel of the first frame in
    /// motion.
    pub(super) previous_view_projection: Option<Mat4>,
    /// Topic 46's occlusion pair — see [`crate::ssao`]. Built with the view
    /// where [`ViewInputs::expected`] holds [`RenderEffects::AMBIENT_OCCLUSION`]
    /// — the default stack does — and otherwise by the first frame that draws
    /// it; kept either way — see [`View::build_passes`].
    pub(super) ssao: Option<Ssao>,
    /// Topic 45's contact-shadow march — see
    /// [`crate::contact_shadows`]. Built on [`View::ssao`]'s terms for
    /// [`RenderEffects::CONTACT_SHADOWS`]: with the view where the expected
    /// stack holds it — the default does not — and otherwise by the first
    /// frame that draws it.
    pub(super) contact_shadows: Option<ContactShadows>,
    /// Topic 47's depth pyramid, which the reflection
    /// march climbs — see [`crate::hiz`]. Built on [`View::ssao`]'s terms for
    /// [`RenderEffects::REFLECTIONS`] — the default stack holds it — because
    /// the march is its only reader, unlike [`View::ssr`]'s, which water
    /// reads too.
    pub(super) hiz: Option<Hiz>,
    /// Topic 03 §3.3's farthest-depth pyramid,
    /// which the occlusion cull reads — see [`crate::occlusion_cull`].
    pub(super) occlusion_pyramid: OcclusionPyramid,
    /// Topic 47's reflection march — see
    /// [`crate::ssr`].
    pub(super) ssr: Ssr,
    /// The froxel volume and its composite — see
    /// [`crate::volumetric`].
    pub(super) volumetric: Volumetric,
    /// Topic 43 §6's auto-exposure — see
    /// [`crate::exposure`]. Named for what it owns rather than for the value:
    /// [`ForwardRenderer::exposure`] is the number a caller set.
    pub(super) auto_exposure: Exposure,
    /// Topic 48's bloom chain — see [`crate::bloom`]. Built on
    /// [`View::ssao`]'s terms for [`RenderEffects::BLOOM`], which the default
    /// stack leaves out.
    pub(super) bloom: Option<Bloom>,
    /// The cheap antialiasing tier — see
    /// [`crate::fxaa`]. Built on [`View::ssao`]'s terms for the frames that
    /// resolve through it — [`RenderEffects::ANTIALIASING`] without
    /// [`RenderEffects::CMAA2`], which the default stack is not.
    pub(super) fxaa: Option<Fxaa>,
    /// The higher antialiasing tier — see
    /// [`crate::cmaa2`]. It takes the resolve slot from [`View::fxaa`] on the
    /// frames [`RenderEffects::CMAA2`] is set for, so at most one of the two
    /// records; each is built on [`View::ssao`]'s terms for the frames that
    /// record it — this one with the view under the default stack, which
    /// carries [`RenderEffects::CMAA2`].
    pub(super) cmaa2: Option<Cmaa2>,
    /// [`crate::upscale`]. Built with the view where
    /// [`ViewInputs::expected_upscale`] says its first frame is drawn below
    /// its target, and otherwise by the first frame that is — none at a
    /// [`render_scale`](ForwardRenderer::render_scale) of `1.0`.
    pub(super) upscale: Option<Upscale>,
    /// Topic 43 §8's background pass — see
    /// [`crate::sky_pass`]. It draws on no frame whose sky is [`Sky::NONE`],
    /// which is every frame until a caller calls
    /// [`set_sky`](ForwardRenderer::set_sky).
    pub(super) sky_pass: SkyPass,
    /// `docs/plan/55-water.md`'s surface passes — see [`crate::water`]. They
    /// draw on no frame with no bodies, which is every frame until a caller
    /// calls [`set_water`](ForwardRenderer::set_water), so they are built by
    /// the first frame that has a body and kept from then on — see
    /// [`View::build_content`].
    pub(super) water: Option<Water>,
    /// `docs/plan/57-grass.md`'s three passes — see [`crate::grass`]. They run
    /// on no frame with no field, which is every frame until a caller calls
    /// [`set_grass`](ForwardRenderer::set_grass), and are built on
    /// [`View::water`]'s terms.
    pub(super) grass: Option<crate::grass::Grass>,
    /// The atlas's comparison sampler, which the renderer owns for its life
    /// and [`View::build_content`] hands the water and grass passes.
    pub(super) shadow_sampler: SamplerHandle,
}

// Uses `forward::tests`' fixtures, which are native-only with them.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
