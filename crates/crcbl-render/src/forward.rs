//! The forward frame: a lit mesh into an HDR target, then a
//! tonemap into whatever the caller is presenting to.
//!
//! ```text
//! ┌ cull ───────────┐ ┌ draw-args ──────┐ ┌ forward ──────────┐ ┌ tonemap ──────┐
//! │ instances ─────▶│ │ visible ───────▶│ │ scene-color Clear │ │ reads it      │
//! │ visible list    │ │ per-bucket runs │ │ scene-depth Clear │ │ writes the    │
//! │ + a GPU count   │ │ + indirect args │ │ one indirect call │ │ target        │
//! │                 │ │ + a draw count  │ │ per bucket        │ │               │
//! └─────────────────┘ └─────────────────┘ └───────────────────┘ └───────────────┘
//! ```
//!
//! Two passes and one graph. Everything that makes them ordered, everything that
//! transitions `scene-color` from a colour attachment into a sampled texture,
//! and everything that returns the target to [`ResourceState::Present`] is
//! computed by [`crate::graph`] — **there is not one hand-written barrier in
//! this file, or anywhere above the seam.**
//!
//! # Scope
//!
//! Stage 2's ladder rungs 3–5, and nothing beyond:
//!
//! * **3** — depth-tested spinning mesh, perspective camera in a uniform buffer.
//! * **4** — one directional light (in `mesh.slang`). The rung's own wording is
//!   "Lambert+Blinn"; what shipped is Lambert plus a Cook-Torrance GGX lobe over
//!   a glTF metallic-roughness row, which is that rung's "real material model"
//!   arriving early rather than a different rung.
//! * **5** — orthographic mode, which is [`Camera::projection`] and *nothing
//!   else*: no second pipeline, no branch in this file, no shader permutation.
//!
//! Explicitly not here: bindless at scale (P3), shadows and real post (P7),
//! material authoring (topic 37), asset loading (P9). The mesh is a constant in
//! `crcbl-shaders` because rung 3 says "hardcoded cube/sphere".
//!
//! What *is* here since 2026-08 is [`crate::material_table`]: §3.2's material
//! table, holding **both** halves of "texture indices + factors", with
//! [`mesh::GpuInstance::material`] selecting a row. Three rows are resident and
//! two of them exist to be seen: [`scene::DEMO_TINTED`] differs from the default
//! row in its factor and its roughness, and [`scene::DEMO_TEXTURED`] in its
//! base-colour page layer alone. Which rows those are is [`crate::scene::demo`]'s
//! to say, and so is why the shading factor rides on that row rather than on a
//! fourth.
//!
//! The page is the texture side, and it is one `D2Array` image rather than an
//! array of descriptors — `BindingModel::ArrayPages` rather than `Bindless`.
//! That is the whole of the binding-model decision §3.2 leaves open, taken
//! here because a layer index needs nothing of a device where a descriptor
//! array needs `Features::DESCRIPTOR_INDEXING`, which `crcbl-mtl` withdraws. So
//! there is one lookup, one layout and one artifact rather than a permutation,
//! and a device that reports the feature runs the same declaration. What
//! bindless buys later is capacity, not a second path — see [`crate::scene::PageDesc`]
//! and the layout entry for binding 7.
//!
//! What *was* on that list until 2026-08 is GPU culling and the indirect draw
//! count, and both are here now: [`crate::draw_gen`] runs `cull.slang` and
//! `draw_gen.slang` in front of this pass, and the draws below come out of the
//! arguments they wrote. See that module for what a bucket is and why the
//! arguments are per bucket rather than per surviving instance.
//!
//! # The CPU records a fixed number of draws
//!
//! One per bucket, whatever the scene holds — topic 03's
//! headline goal, "10 objects and 10,000 objects record roughly the same
//! commands". Adding an object is an instance in the pool and nothing else;
//! removing one is [`InstancePool::remove`] and nothing else. Neither changes a
//! single command this file records, because what varies — how many instances a
//! bucket draws, and which — is written by a compute pass into a buffer the
//! draw reads.
//!
//! Which *call* those draws are is the one branch: [`GeometryPath::IndirectCount`]
//! takes the count from GPU memory too, and [`GeometryPath::IndirectPerBatch`] —
//! Metal, whose API has multi-draw-indirect and no GPU-side count — reads each
//! bucket's one argument structure unconditionally and leans on its instance
//! count being zero.
//!
//! What *is* here, since 2026-08, is [`crate::mesh_pool`]: the cube is the first
//! resident of the global vertex and index pools rather than owning two buffers
//! of its own, so it is `{base_vertex, base_index, index_count}` like everything
//! P7 will draw. Same geometry, different residence.
//!
//! And since the same month, [`crate::instance_pool`]: the cube's model matrix
//! is a `GpuInstance` in a storage buffer rather than a field of the frame's
//! uniform block, uploaded by delta. It holds the same matrix `begin_frame` used
//! to write into the uniform, which is why the golden images did not move.
//!
//! # A second resident, and how it finds its own vertices
//!
//! A pool whose only mesh is at base vertex 0 cannot tell a base vertex that
//! works from one that is silently cancelled out, and `mesh.slang`'s header
//! shows the four targets disagreeing about exactly that: the SPIR-V subtracts
//! `BaseVertex` back out of `SV_VertexID`, so the pool's base — passed through
//! `draw_indexed`'s own argument — reached the shader as zero, while WGSL and
//! MSL kept it. The same disagreement covers `SV_InstanceID`, which is what
//! [`crate::sprite_pass`] paid for first.
//!
//! So **every draw this pass records passes zero for both of its bases**, and
//! the real ones arrive as data. The base vertex comes from
//! [`MeshPool`]'s mesh table, indexed by the drawn instance's
//! [`mesh::GpuInstance::mesh`] — so it is resolved per instance, by the GPU,
//! and one draw could cover instances of different meshes. The instance comes
//! from the bucket's run of survivors, walked with `SV_InstanceID`, which counts
//! from zero on every target *because* the first instance is zero. All a draw
//! says for itself is which word holds its run's start — the start is the GPU's,
//! per frame — in a [`mesh::DrawConstants`] block reached through a dynamic
//! offset: one block per bucket, written once at build.
//!
//! That is what makes the pool's *second* resident,
//! [`mesh::pyramid_vertices`], draw its own geometry rather than the cube's.
//!
//! The pyramid is in the pools from `new` but has no *instance* until a caller
//! places one with [`ForwardRenderer::add_instance`] — an instance in the pool
//! is an object in the scene now that culling decides what draws. The frame the
//! samples draw is still the cube alone, which is why their golden images did
//! not move either.
//!
//! # A third resident, and how it finds its own clusters
//!
//! The same argument one layer down. A mesh that fits **one** cluster cannot
//! tell a per-cluster offset that works from one that is lost, and the cube and
//! the pyramid fit one each — 24 and 16 vertices against a bound of 64. So the
//! pool's third resident is [`mesh::open_box_vertices`], five clusters of one
//! flat face each, four of them at a `Meshlet::vertex_offset` that is not zero.
//! It is [`crate::cluster_pool`]'s counterpart to what the pyramid is for
//! [`crate::mesh_pool`], and it is what §3.5's per-cluster culling will need
//! before a surviving-cluster count can mean anything.
//!
//! It arrives on the pyramid's terms exactly: resident from `new`, in the scene
//! only when a caller places it, so no golden moved for it either.
//!
//! # Uniforms are a ring, and they have to be
//!
//! The camera spins, so the uniform block is rewritten every frame — and the
//! previous frame may still be reading it. One buffer would be a
//! read-after-write hazard *across* submissions, which is precisely what
//! `CRCBL_VK_SYNC_VALIDATION=1` exists to find and precisely what
//! stage 2 called its headline risk. So there
//! is one uniform buffer and one bind group per frame in flight, and
//! [`ForwardRenderer::begin_frame`] rotates them.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource, BufferDesc, BufferHandle,
    BufferUsage, ColorTargetState, CompareOp, CullMode, DepthBias, DepthStencilState, Device,
    DeviceCaps, Features, FilterMode, Format, GeometryPath, GraphicsPipelineDesc,
    GraphicsPipelineHandle, HalError, ImageDesc, ImageHandle, ImageSubresourceRange, ImageType,
    ImageUsage, ImageViewDesc, ImageViewHandle, ImageViewType, LoadOp, MemoryLocation,
    MeshPipelineDesc, MultisampleState, PipelineLayoutDesc, PipelineLayoutHandle, PolygonMode,
    PrimitiveState, QueueHandle, Rect2d, ResourceState, SampleType, SamplerAddressMode,
    SamplerDesc, SamplerHandle, ShaderEntry, ShaderModuleDesc, ShaderModuleHandle, ShaderStages,
    StoreOp, Viewport, check_portable_storage_buffers,
};
use crcbl_shaders::meshlet::MeshClusters;
use crcbl_shaders::probe_gather::PunctualProducer;
use crcbl_shaders::{
    MESH, MESH_CLUSTER, Stage, TONEMAP, contact_shadows, dfg, level_select, ltc, mesh,
    sky_prefilter, ssao, ssr, tonemap,
};
use glam::{Mat4, Quat, Vec3};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::camera::{Atmosphere, Camera, DirectionalLight, Fog, Sky};
use crate::cluster_pool::{ClusterPool, ClusterRange, PooledMesh};
use crate::contact_shadows::ContactShadows;
use crate::counters::FrameCounters;
use crate::cull::{Aabb, Frustum};
use crate::cull_stats::CullStatsRing;
use crate::debug_draw::DebugDraw;
use crate::draw_gen::{DrawGen, DrawGenDesc, DrawGenPipelines, FrameCull, GeneratedDraws};
use crate::effects::{EffectRequest, RenderEffects};
use crate::graph::{
    BufferId, ImageId, ImportedBuffer, ImportedImage, InitialClaim, PassBuilder, RenderGraph,
};
// Renamed on the way in, because [`crate::light_grid::Grid`] already holds the
// bare name here and means the froxel grid — the collision [`crate::grid`]'s
// header predicted.
use crate::atlas_view::AtlasView;
use crate::bloom::Bloom;
use crate::cmaa2::Cmaa2;
use crate::exposure::{Exposure, ExposureAdaptation, ExposureBuffers};
use crate::fxaa::Fxaa;
use crate::grass::{Grass, GrassFrame, GrassLayouts, GrassPipelines, GrassScene};
use crate::grid::{Grid as GroundGrid, GridStyle};
use crate::hiz::Hiz;
use crate::instance_pool::{InstanceHandle, InstancePool, InstancePoolDesc, InstancePoolError};
use crate::light::{Light, sun_row};
use crate::light_grid::{FROXEL_CAPACITY, FrameView, Grid, LightGrid, LightGridDesc};
use crate::material_table::{MaterialTable, MaterialTableDesc};
use crate::mesh_pool::{MeshHandle, MeshPool, MeshPoolDesc, MeshPoolError, MeshUpload};
use crate::occlusion_cull::{OcclusionCulling, OcclusionPyramid};
use crate::partial::Partial;
use crate::pipeline_batch::{self, Pipeline};
use crate::probe::{ProbeTable, ProbeTableDesc};
use crate::probe_gather::{ProbeGather, ProbeGatherDesc, RsmImages, RsmTargets};
use crate::rsm;
use crate::scene::{self, Geometry, InstanceDesc, PageKind, ProbeUpdate, SceneDesc};
use crate::shadow::{self, Cascades};
use crate::skinning::{SkinRange, SkinnedMesh, Skinning, SkinningError};
use crate::sky_pass::SkyPass;
use crate::ssao::{Ssao, cached_group};
use crate::ssr::{Ssr, SsrEnvironment, SsrImages, SsrLayouts, SsrPipelines};
use crate::stack::CameraStack;
use crate::texture::{PendingUpload, UploadBatch, UploadedTexture, upload_texture_mip_layers};
use crate::transient::TransientPool;
use crate::upscale::Upscale;
use crate::volumetric::{
    FroxelBuffers, Medium, Volumetric, VolumetricImages, VolumetricLayouts, VolumetricPipelines,
    VolumetricReads,
};
use crate::water::{
    Water, WaterBodies, WaterFrame, WaterImages, WaterInputs, WaterLayouts, WaterPipelines,
};
use crcbl_shaders::atmosphere::{SKY_VIEW_BUILD_ROWS, SkyView, SkyViewBuild};

mod bindings;
mod bucket_draws;
mod build;
mod culling;
mod debug_view;
mod environment;
mod frame_prepare;
mod inspect;
mod instances;
mod load;
mod pages;
mod pipelines;
mod probe_volume;
mod quality;
mod record;
mod release;
mod shadow_inputs;
mod shadow_pass;
mod skin_cull;
mod view;

use bindings::{
    AMBIENT_OCCLUSION_BINDING, BASE_COLOR_PAGE_BINDING, CLUSTER_CULL_BINDING,
    CLUSTER_CULL_STATS_BINDING, CLUSTER_DRAW_ARGS_BINDING, CLUSTER_GROUP_STATE_BINDING,
    CLUSTER_SELECT_BINDING, CLUSTER_SELECTION_BINDING, CLUSTERS_BINDING, CONTACT_SHADOW_BINDING,
    EMISSIVE_PAGE_BINDING, LEVEL_GROUP_TABLE_BINDING, LIGHT_GRID_BINDING, LIGHT_LIST_BINDING,
    LTC_TABLE_BINDING, MRO_PAGE_BINDING, MeshGroup, NORMAL_PAGE_BINDING, PAGE_SAMPLER_BINDING,
    PROBE_TABLE_BINDING, PROBE_VISIBILITY_BINDING, SHADOW_ATLAS_BINDING, SHADOW_SAMPLER_BINDING,
    SPECULAR_DFG_BINDING, SharedBindings,
};
use load::ResidentMesh;
use pipelines::{MeshModules, SidedPipelines, entry};

use pages::{PageBindings, RetiredPage, upload_page};

pub use debug_view::DebugView;
pub(crate) use pipelines::named_entry;
pub use shadow_inputs::{FRAME_UNIFORMS_READERS, UniformsField, UniformsReader};

use bucket_draws::{BucketDraws, EmitTail, RegionStep};
use instances::SkinnedInstance;
use release::Rollback;

use record::{MaterialPages, import_read_write, read_draw_sources};
use shadow_pass::{
    CASCADE_ZERO_VIEW, SHADOW_CULLS, SHADOW_VIEWS, ShadowCommit, ShadowReads, TileBuffers,
    shadow_cull, shadow_view,
};

use view::{
    FramePasses, Overlays, TonemapPipeline, View, ViewInputs, ViewOutput, ViewPipelineLayouts,
    ViewPipelines,
};
pub use view::{
    FrameTargets, MAX_VIEWS, ViewBackground, ViewDesc, ViewId, ViewLighting, ViewMask, ViewTarget,
};

/// The clear behind the mesh, in **linear** light.
///
/// The scene target is `Rgba16Float`, so this is a linear value and the tonemap
/// pass plus the swapchain's sRGB encode are what turn it into pixels. Writing a
/// display-referred colour here would come out visibly paler, which is the
/// classic HDR-pipeline mistake and worth a sentence rather than a surprise.
pub const SCENE_CLEAR: [f32; 4] = [0.012, 0.016, 0.030, 1.0];

/// How many frames of uniform buffers to keep. Matches the frame loop's
/// frames-in-flight.
pub const FRAMES_IN_FLIGHT: usize = 2;

// The UI pass this renderer draws its HUD through keeps a ring of its own,
// built at `crcbl_frame`'s default depth; held equal here, where both are in
// scope, so the HUD cannot fall a frame behind the ring it shares a submit with.
const _: () = assert!(crcbl_frame::ui_pass::FRAMES_IN_FLIGHT == FRAMES_IN_FLIGHT);

/// The darkest exposure [`ForwardRenderer::set_exposure`] will accept: **five
/// stops below** [`crcbl_shaders::tonemap::DEFAULT_EXPOSURE`].
///
/// The floor exists so that the control cannot be driven somewhere it cannot be
/// driven back from. The operator clamps its own *output* to `[0, 1]`, so an
/// unclamped input has two dead ends: far enough down and every pixel rounds to
/// the same black byte, far enough up and every pixel saturates to white — and
/// in both the picture stops carrying the information a user would need to see
/// which way to go. Five stops is well inside either: it is a sixteenth of the
/// scene's brightness, dark but plainly still a picture, and it is the range a
/// camera's exposure-compensation dial covers.
pub const EXPOSURE_MIN: f32 = 1.0 / 32.0;

/// The brightest exposure [`ForwardRenderer::set_exposure`] will accept: **five
/// stops above** [`crcbl_shaders::tonemap::DEFAULT_EXPOSURE`], for
/// [`EXPOSURE_MIN`]'s reason.
pub const EXPOSURE_MAX: f32 = 32.0;

/// The default has to be reachable from both ends of the range, or a control
/// that steps by a ratio starts somewhere it can only leave in one direction.
const _: () = assert!(
    EXPOSURE_MIN > 0.0
        && EXPOSURE_MIN < crcbl_shaders::tonemap::DEFAULT_EXPOSURE
        && EXPOSURE_MAX > crcbl_shaders::tonemap::DEFAULT_EXPOSURE
);

/// The format the frame's depth buffer is created with, taken from the
/// description that creates it rather than written down a second time.
///
/// Read by [`ForwardRenderer::set_ground_grid`], whose pipeline is built for a
/// depth attachment before there is a frame to ask. The extent is irrelevant to
/// a format, which is why any is passed.
pub(crate) const SCENE_DEPTH_FORMAT: Format = crate::targets::scene_depth((1, 1)).format;

/// The format the frame's HDR scene target is created with, taken from the
/// description that creates it rather than written down a second time.
///
/// Read by [`crate::debug_draw`], whose pipeline blends into whichever image the
/// chain of HDR passes ended with — every one of them is a
/// [`crate::targets::scene_color`]. The extent is irrelevant to a format,
/// which is why any is passed.
pub(crate) const SCENE_COLOR_FORMAT: Format = crate::targets::scene_color((1, 1)).format;

/// The format §3.2's base-colour page is created with.
///
/// **`Rgba8UnormSrgb`, and that is the colour-space decision** — the argument
/// for it is at the `upload_texture_mip_layers` call inside
/// [`ForwardRenderer::with_scene`]. Named rather than spelled twice because
/// [`ForwardRenderer::base_color_page_import`] has to declare the same format
/// the image was created with, and a barrier naming a format the image is not in
/// picks the wrong aspects.
const BASE_COLOR_PAGE_FORMAT: Format = Format::Rgba8UnormSrgb;

/// The format topic 43 §2's **normal** page is
/// created with.
///
/// **`Rgba8Unorm`, and the missing `Srgb` is the whole decision.**
/// Topic 44's rung 2 argues it: a base-colour texel is a
/// colour and glTF defines it as sRGB-encoded, so the format above is what makes
/// the sampler decode it; a normal texel is a *number* — three components of a
/// direction, stored as `n * 0.5 + 0.5` — and pushing it through the sRGB
/// transfer curve is wrong by a gamma. What that looks like is not an error but
/// a surface that leans further off vertical than the author drew, which is why
/// the mistake survives review everywhere it is made.
///
/// `the_page_formats_split_colour_from_number` is the whole guard, and it is
/// worth having because the four constants sit a few lines apart and the wrong
/// one compiles.
const NORMAL_PAGE_FORMAT: Format = Format::Rgba8Unorm;

/// The format topic 43 §2's **metallic-roughness-
/// occlusion** page is created with.
///
/// **`Rgba8Unorm`, and the missing `Srgb` is the same decision
/// [`NORMAL_PAGE_FORMAT`] argues.** An occlusion, a roughness and a metalness
/// are numbers rather than colours — glTF 2.0 §3.9.2 and §3.9.5 define them as
/// linear factors — and a surface shaded through an sRGB decode of them is
/// smoother and shinier than the author drew, which is a failure that survives
/// review because it looks like a choice.
///
/// A separate constant from [`NORMAL_PAGE_FORMAT`] rather than a reuse of it,
/// for [`LTC_SIZE_U32`]'s reason: the two stand for different facts, and a day
/// one of them wanted a different format should be an edit here rather than a
/// search for which callers of a shared name meant which page.
const MRO_PAGE_FORMAT: Format = Format::Rgba8Unorm;

/// The format topic 43 §2's **emissive** page is
/// created with.
///
/// **`Rgba8UnormSrgb`, and it is the base-colour page's decision rather than
/// the normal page's.** An emissive texel is a colour: glTF 2.0 §3.9.4 defines
/// `emissiveTexture` as sRGB-encoded exactly as it defines `baseColorTexture`,
/// and `GpuMaterial::emissive` beside it is a linear radiance, so the format is
/// what puts the two in one space before they are multiplied.
///
/// A separate constant from [`BASE_COLOR_PAGE_FORMAT`] for the reason above it,
/// and `the_page_formats_split_colour_from_number` is the guard that the four
/// do not drift into one another.
const EMISSIVE_PAGE_FORMAT: Format = Format::Rgba8UnormSrgb;

/// The one texel a page **nothing names** is created with.
///
/// [`crate::texture::upload_texture_mip_layers`] refuses a zero-layer image, and
/// every bind group of the mesh layout has to fill both page bindings whether or
/// not the description carried either page — so a [`PageKind`] with no layers
/// gets a 1×1 single-layer image in its own format instead of an `extent²` one
/// nobody samples. That is the whole of what row (d) bought back:
/// `apps/alcove`, `apps/sundial` and `apps/quarry` name no page at all, and
/// every scene in the tree that has no normal map used to carry a full neutral
/// layer and a third again for its chain.
///
/// **Magenta, and it is never sampled for its value.** A material naming no page
/// carries [`GpuMaterial::NO_PAGE`](mesh::GpuMaterial::NO_PAGE):
/// `mesh.slang`'s `base_color_texel` discards the fetch with a select and
/// returns the literal `1.0`, and `shading_normal_of` returns before it fetches
/// at all. So nothing should ever read this — and the value is chosen so that if
/// something does, the frame says so in a colour no lit surface in this engine
/// produces. White would blend into every untextured surface and black would
/// read as a shadow; both are failures a golden could pass.
const PAGE_PLACEHOLDER_TEXEL: [u8; 4] = [0xFF, 0x00, 0xFF, 0xFF];

/// The format the motion-vector target is created with: two channels of half
/// float, topic 43 §9's third colour attachment.
///
/// **Named here rather than in [`crate::targets::motion`]**, on
/// [`crate::graph`]'s other format-owning descriptions' terms: the description
/// and
/// [`MeshModules::COLOR_TARGETS`] have to agree, and the pass that builds the
/// pipeline is the one that owns the answer.
///
/// # The convention the target holds, so a consumer never has to guess it
///
/// **Current minus previous, in texture coordinates, `+y` down.** A pass
/// holding the previous frame reads its history at `uv - motion`, and a surface
/// travelling right and down the screen has both components positive.
/// `mesh.slang`'s `motion_vector` is where the mapping is written out and this
/// is the same sentence on the host side, because the first consumer will read
/// one of the two and not both.
///
/// # Two channels and half float
///
/// A motion vector is a screen-space offset and has no third component. Half
/// float rather than a normalised integer because the value is signed and
/// unbounded — an object crossing the frame in one frame is a motion past `1.0`
/// — and because the interesting magnitudes are small: a surface moving a
/// tenth of a pixel is the case a temporal filter is most sensitive to, and
/// eight or even sixteen unsigned bits over a `-1..1` range would quantise it
/// into rest. It is also the format `crcbl_hal::Format::Rg16Float`'s own doc
/// names motion vectors as the use for.
pub(crate) const MOTION_FORMAT: Format = Format::Rg16Float;

/// [`crcbl_shaders::dfg::DFG_SIZE`] as an image extent.
///
/// The table is square, and its size is a compile-time constant, so the
/// conversion belongs here rather than as a fallible one at the upload.
const DFG_SIZE_U32: u32 = dfg::DFG_SIZE as u32;

/// [`crcbl_shaders::ltc::LTC_SIZE`] as an image extent.
///
/// The same number as [`DFG_SIZE_U32`], and a separate constant rather than a
/// reuse of it: `crcbl_shaders::ltc`'s `the_grid_is_the_dfg_table_s_grid` is
/// what says the two tables are the same square, and each upload naming its own
/// module is what would make a day they were not into a compile error here
/// rather than a stretched image.
const LTC_SIZE_U32: u32 = ltc::LTC_SIZE as u32;

/// [`crcbl_shaders::sky_prefilter::PREFILTER_SIZE`] as an image extent, on
/// [`DFG_SIZE_U32`]'s terms.
const SKY_PREFILTER_SIZE_U32: u32 = sky_prefilter::PREFILTER_SIZE as u32;

/// The `Rgba8Unorm` texel that occludes nothing and steers nothing.
///
/// What [`ForwardRenderer::ambient_occlusion_placeholder`] holds, and therefore
/// what `mesh.slang` reads on a frame drawing without
/// [`RenderEffects::AMBIENT_OCCLUSION`].
///
/// **`r` is `0xFF`, which is `1.0`**: the shading multiplies its ambient by
/// this and the term is untouched. Any other value would be a silent global
/// ambient scale.
///
/// **`gba` are [`ssao::BENT_NORMAL_NONE`], which decodes to a zero-length
/// direction** — the sentinel the occlusion chain writes wherever it has no
/// bent direction to report, and which `mesh.slang`'s `bent_normal_at` answers
/// with the fragment's own shading normal. So "no occlusion pass ran" and "no
/// direction at this pixel" are one case with one answer, and a frame drawn
/// with the effect off is the frame this renderer drew before the channel was
/// widened. Encoding a direction here instead would tilt every ambient term in
/// such a frame towards one world axis.
const AMBIENT_OCCLUSION_NONE: [u8; 4] = [
    0xFF,
    ssao::BENT_NORMAL_NONE,
    ssao::BENT_NORMAL_NONE,
    ssao::BENT_NORMAL_NONE,
];

/// The `R8Unorm` texel the sun reaches unobstructed: `1.0`, which is `0xFF`.
///
/// What [`ForwardRenderer::contact_shadow_placeholder`] holds, and therefore
/// what `mesh.slang` reads on a frame drawing without
/// [`RenderEffects::CONTACT_SHADOWS`] — it multiplies `sun_visibility` by this
/// and the cascades have the last word alone. Any other value would be a silent
/// global scale on the sun.
///
/// The same byte as [`AMBIENT_OCCLUSION_NONE`]'s first and a constant of its
/// own, for the reason [`LTC_SIZE_U32`] is not [`DFG_SIZE_U32`]: the two
/// placeholders stand for different facts, and a day one of them wanted a
/// different value should be an edit here rather than a search for which
/// callers of a shared name meant which thing.
const CONTACT_SHADOW_NONE: u8 = 0xFF;

/// The one `Rg32Float` texel that occludes nothing: a mean distance of
/// [`probe_visibility::FAR`](crcbl_shaders::probe_visibility::FAR) and its
/// square.
///
/// What [`ForwardRenderer::probe_visibility_placeholder`] holds, and therefore
/// what `mesh.slang` reads on a frame drawn before anything was captured or with
/// `r_probe_visibility` off. No surface in any scene is further away than that,
/// so `probe_weight` answers one for every probe and every fragment, and the
/// grid is the unweighted trilinear blend it was before this rung — which is
/// what makes the off position bit-identical rather than merely close.
///
/// Any *smaller* value would be a silent occluder: every probe in every scene
/// would read as being behind a wall, and the whole grid would collapse onto
/// `PROBE_OCCLUDED_WEIGHT`.
fn probe_visibility_none() -> [u8; crcbl_shaders::probe_visibility::TEXEL_BYTES] {
    let mut texel = [0u8; crcbl_shaders::probe_visibility::TEXEL_BYTES];
    let far = crcbl_shaders::probe_visibility::FAR;
    texel[..4].copy_from_slice(&far.to_le_bytes());
    texel[4..].copy_from_slice(&(far * far).to_le_bytes());
    texel
}

/// The reversed-Z far plane, in the two places that have to agree about it.
///
/// `ssao.slang` leaves early at exactly this depth because the unprojection there
/// divides by a `clip.w` an infinite reversed-Z projection takes to zero. The
/// shader cannot include the seam and `crcbl-shaders` does not depend on it, so
/// the mirror is checked here — which is the only place both names are in scope.
const _: () = assert!(crcbl_hal::depth::CLEAR == crcbl_shaders::ssao::DEPTH_FAR);

/// How many buckets a resident mesh occupies, which is **not the same on every
/// geometry path** — the one place in this renderer the two differ in shape
/// rather than in the call they record.
///
/// A flat mesh is one bucket either way. A DAG is one bucket on
/// [`EmitTail::Mesh`]: a bucket is a mesh's run of clusters, and the point of
/// topic 25's per-cluster selection is that one dispatch covers
/// several levels at once, so the run is every level's clusters end to end and
/// the bucket's mesh id is level 0's.
///
/// On the two indirect tails a DAG is one bucket **per level**, because there
/// the same plan takes a uniform cut and a level is drawn as an ordinary index
/// range: a DAG's levels are separate mesh table entries, `draw_gen.slang`
/// selects one per instance, and a bucket is what an indexed draw of one index
/// range *is*. See [`ForwardRenderer::level_buckets`].
const fn buckets_for(levels: usize, emit: EmitTail) -> usize {
    if emit.is_mesh() { 1 } else { levels }
}

/// Every material mode this renderer routes a draw by, and the order the bucket
/// table lays its per-mode runs of every mesh's levels down in.
///
/// [`GpuMaterial::mode`](mesh::GpuMaterial::mode)'s whole range, which is why
/// the routing is total rather than checked: a row's mode is
/// `flags & GpuMaterial::MODE_MASK`, that mask is the alpha-mask bit and the
/// double-sided one, and the four combinations of them are these — so no
/// material can carry a mode that is not in this list and no instance can
/// scatter into a bucket that does not exist. Widening the mask means adding the
/// mode here **and** giving it a depth pipeline in
/// [`ForwardRenderer::depth_partitions`] in the same change — the two are the
/// producer and the consumer of one list.
///
/// **A scene emits a twin per mode its own materials carry**, not one per
/// entry here: two materials of two modes are two twins whichever two they are,
/// and only a scene actually holding all four pays for four. The build below is
/// where that filter is, and this module's
/// `an_all_opaque_scene_keeps_one_bucket_per_mesh_level` is what holds it.
const DEPTH_MODES: [u32; 4] = [
    0,
    mesh::GpuMaterial::ALPHA_MODE_MASK,
    mesh::GpuMaterial::DOUBLE_SIDED,
    mesh::GpuMaterial::ALPHA_MODE_MASK | mesh::GpuMaterial::DOUBLE_SIDED,
];

/// The pixel budget topic 25's descent compares a group's projected
/// error against, unless a caller sets another with
/// [`ForwardRenderer::set_lod_error_budget`].
///
/// One pixel, because that is what the metric is *for*: a level's error is how
/// far its simplification may have moved the surface, so a budget of a pixel is
/// the point at which a level change stops being something a viewer can see.
/// Correct thresholds make pops sub-pixel by definition, and this number is
/// that threshold.
const LOD_ERROR_BUDGET: f32 = 1.0;

/// Bytes one bucket's draw-constant block occupies, whichever of the two blocks
/// it holds.
///
/// The larger of [`mesh::DRAW_CONSTANTS_SIZE`] and
/// [`CLUSTER_DRAW_CONSTANTS_SIZE`](crcbl_shaders::meshlet::CLUSTER_DRAW_CONSTANTS_SIZE),
/// because which one a bucket holds is the geometry path's decision and the
/// buffer, its dynamic stride and the range the bind group names are all fixed
/// before that decision reaches them.
///
/// **The bound range is the half that bites.** A range sized for the smaller
/// block leaves the larger one's tail outside it, and a uniform read past the
/// bound range is not a fault — it is a zero. Sized at sixteen bytes, the mesh
/// path's `group_stride` read back as zero and every instance descended against
/// instance zero's LOD state.
const DRAW_CONSTANTS_BLOCK: u64 =
    if mesh::DRAW_CONSTANTS_SIZE > crcbl_shaders::meshlet::CLUSTER_DRAW_CONSTANTS_SIZE {
        mesh::DRAW_CONSTANTS_SIZE as u64
    } else {
        crcbl_shaders::meshlet::CLUSTER_DRAW_CONSTANTS_SIZE as u64
    };

/// How far below the budget an already-expanded group is held before it
/// collapses again — topic 25's "switch-up and switch-down differ",
/// as a fraction of [`LOD_ERROR_BUDGET`].
///
/// A ratio and not an offset because the band has to scale with the budget: a
/// fixed number of pixels is most of a one-pixel budget and none of a
/// fifty-pixel one. A fifth of the budget is a deadband a camera has to move
/// decisively out of, and one a camera drifting along a boundary never leaves —
/// which is the flicker the band is there to stop.
/// `crcbl_shaders::cluster_select::LodBudgets` is the pair this produces, and a
/// ratio of one is that type's `sharp`: no band, and the setting that shows the
/// band is what stops the flicker.
const LOD_HOLD_RATIO: f32 = 0.8;

/// How much larger than the camera's the pixel budget a shadow cascade selects
/// under is — topic 25's "**Shadow LOD bias**: shadow-pass culling
/// selects +1/+2 coarser levels — casters are cheap where it never shows".
///
/// # A budget factor, because a level is not a parameter of the rule
///
/// The descent compares a group's projected error to a pixel budget; it never
/// names a level. So "one or two levels coarser" is an *intent*, and the budget
/// that produces it is the setting — and the two do not convert, because how far
/// apart two levels' errors are is a property of the mesh. The committed dunes
/// DAG is the demonstration: the step from one level's error to the next is
/// several times larger in the middle of that hierarchy than at its base, and
/// across its top levels there is no step at all — they report one error and are
/// never separately selected by any budget. A bias expressed in levels would
/// mean something different at each of those. `cook-clusters` prints the per
/// level errors it built.
///
/// Four, then, is two doublings of the budget: enough that a caster is drawn
/// coarser than the same object is in the colour pass, and small enough to stay
/// inside what a shadow hides. What hides it is that a shadow edge is filtered —
/// the atlas is read through a comparison sampler with linear filtering, so an
/// edge arrives already spread over neighbouring texels — and that the atlas
/// quantises every caster to [`shadow::TILE`] texels per cascade before anything
/// samples it.
///
/// # Why one number, applied to the whole pass
///
/// **A cut is a cover only while expansion is monotone up the DAG**, and this
/// scaling is what keeps it so. Multiplying both budgets by one positive
/// constant leaves the rule in
/// [`crcbl_shaders::cluster_select`]'s form with different constants in it, and
/// that module's induction turns on the projected error being monotone up the
/// DAG rather than on what the constants are — so the shadow pass's cut is a
/// cover for exactly the reason the camera's is. A bias that varied by cluster,
/// by group, by level or by cascade would not be: two groups on one branch would
/// be judged against different budgets, and a child expanding under an
/// unexpanded parent is a hole.
///
/// Being larger than one also makes the shadow pass's expanded set a **subset**
/// of the colour pass's, since the two now select from one eye at one scale: a
/// group over `k` times the budget is over the budget. So the shadow cut is
/// never finer than the camera's anywhere, which is the property
/// `crcbl-vk`'s `the_shadow_cascades_select_coarser_than_the_camera` reads back
/// and asserts.
pub const SHADOW_LOD_BIAS: f32 = 4.0;

/// What the last executed graph left the renderer-owned import `image` in, as an
/// [`ImportedImage::initial`].
///
/// **[`ResourceState::Undefined`] is the answer to an empty ledger, not a
/// fallback around one.** The ledger records what a graph *executed*, so nothing
/// recorded means nothing has run against this image on this pool — a freshly
/// created image before its first frame, and an image whose pool has been
/// through [`TransientPool::destroy`] — and `Undefined` is what an image no
/// barrier has moved is in. It is also the only declaration that lets the
/// incoming barrier hand the image a layout at all: every other state names an
/// old layout the image is not in.
///
/// The reason this is a lookup and not a field the renderer advances: a graph is
/// built, then compiled, and [`RenderGraph::compile`] can refuse it. A field
/// stepped forward while the passes were declared would have moved for a frame
/// that never reached the GPU, and the next frame's declaration — now wrong —
/// has no ledger entry to contradict it, so [`InitialClaim::Tracked`] would pass
/// it through. One source of truth is what removes that gap rather than
/// narrowing it.
fn imported_state(pool: &TransientPool, image: ImageHandle) -> ResourceState {
    pool.imported_image_use(image)
        .unwrap_or(ResourceState::Undefined)
}

/// Draws a full-screen pass records: the over-sized triangle, drawn once.
///
/// The smallest fraction of the target extent a frame may be drawn at.
///
/// A quarter in each dimension, which is a sixteenth of the pixels — below that
/// the internal frame is small enough that a Catmull-Rom reconstruction of it
/// stops being a picture of the scene and starts being a picture of the filter,
/// and the Hi-Z pyramid and the bloom chain both run out of levels. Every
/// engine's resolution slider bottoms out somewhere; this is where this one
/// does, and [`ForwardRenderer::set_render_scale`] clamps to it rather than
/// refusing, so a settings slider cannot hand the renderer a frame it cannot
/// draw.
pub const MIN_RENDER_SCALE: f32 = 0.25;

/// The anisotropy the base-colour page is sampled with where the device grants
/// [`Features::SAMPLER_ANISOTROPY`].
///
/// Eight, which is topic 43's filtering rung's
/// default and the figure current engines default their own slider to: past it
/// the footprint's long axis is already sampled finely enough that sixteen is
/// invisible at a grazing angle and costs the same again in fetches. A device
/// whose [`Limits::max_sampler_anisotropy`](crcbl_hal::Limits) is lower gets
/// that limit instead — [`ForwardRenderer::anisotropy_for`] is the clamp — and a
/// device without the feature gets one, which is the value that turns it off.
pub const DEFAULT_ANISOTROPY: f32 = 8.0;

/// Named rather than written into [`ForwardRenderer::counters`]'s arithmetic,
/// because these are the only draws in this file whose instance and triangle
/// counts the CPU knows exactly — everything else here goes through an indirect
/// call.
const FULLSCREEN_DRAWS: u64 = 1;

/// How many full-screen passes a frame drawing `effects` at `extent` records:
/// the tonemap, always, and each switched-on effect's passes beside it.
///
/// **A function of the frame rather than a constant**, since
/// topic 48's toggles: it was the tonemap alone, then
/// five, and either written down is a number that stops matching the frame. The
/// tonemap is the one that is not conditional — a frame has to reach the
/// swapchain.
///
/// **`extent` is here because the bloom chain's length depends on it** — see
/// [`crate::bloom`] — where the two pairs above are the same two passes at every
/// size. A frame too small for even one chain level records none of them, which
/// is the same arithmetic as the toggle being off. It is the **internal** render
/// extent for the same reason: that is the extent every one of these passes runs
/// at.
///
/// `upscaling` is not a [`RenderEffects`] bit and could not be one — it is a
/// resolution, not an effect — so it arrives as its own argument, on the ground
/// grid's terms. It is false on every frame at full render scale, which is the
/// frame this function counted before the knob existed.
///
/// `ssao_blurs` arrives the same way and for the same reason: it is a console
/// variable rather than an effect bit, and it is the caller's job to read it
/// **once** for the frame. Reading it here as well would be a second read that
/// a command landing between the two could disagree with, and the disagreement
/// would be a counter describing a frame that was not recorded.
fn fullscreen_passes(
    effects: RenderEffects,
    extent: (u32, u32),
    upscaling: bool,
    ssao_blurs: u32,
) -> u64 {
    let mut passes = 1;
    if upscaling {
        passes += Upscale::PASSES as u64;
    }
    if effects.contains(RenderEffects::AMBIENT_OCCLUSION) {
        passes += u64::from(Ssao::passes(ssao_blurs));
    }
    if effects.contains(RenderEffects::CONTACT_SHADOWS) {
        passes += u64::from(ContactShadows::PASSES);
    }
    if effects.contains(RenderEffects::REFLECTIONS) {
        // The march's pair, and the pyramid it climbs — which is as long as the
        // extent allows and is zero on a frame too small to halve once, so this
        // term is the only one here that is not a constant per effect.
        passes += Ssr::PASSES as u64 + u64::from(crate::hiz::levels_for(extent));
    }
    if effects.contains(RenderEffects::BLOOM) {
        passes += u64::from(Bloom::passes_for(extent));
    }
    // **One resolve slot, and the higher tier takes it.** Both bits set is a
    // frame with CMAA2's passes and no FXAA pass at all, which is what
    // [`RenderEffects::CMAA2`] means by the two never both running — so this is
    // an `else if` rather than two independent terms.
    //
    // **[`Cmaa2::FULLSCREEN_PASSES`] and not [`Cmaa2::PASSES`]**: what this
    // function counts is full-screen *draws*, and two of that tier's three
    // passes are compute dispatches. [`crate::exposure`]'s three are left out
    // of this arithmetic for the same reason.
    if effects.contains(RenderEffects::CMAA2) {
        passes += Cmaa2::FULLSCREEN_PASSES;
    } else if effects.contains(RenderEffects::ANTIALIASING) {
        passes += Fxaa::PASSES as u64;
    }
    if effects.contains(RenderEffects::VOLUMETRIC_FOG) {
        // **[`Volumetric::COMPOSITE_PASSES`], not [`Volumetric::PASSES`].** The
        // scatter and the column scan are compute dispatches; what this
        // function counts is full-screen *draws*, and only the composite is
        // one. An atmosphere runs the composite without the effect, and the
        // caller adds that one — it is not an effect bit.
        passes += u64::from(Volumetric::COMPOSITE_PASSES);
    }
    // [`RenderEffects::AUTO_EXPOSURE`] adds none, and that is the whole of its
    // entry here: all three of its passes are compute dispatches, and the
    // exposure they measure reaches the picture through the tonemap's own draw.
    passes
}

/// The budget an **orthographic** camera selects under: one no group satisfies,
/// so every group expands and the base level is drawn whole.
///
/// The metric divides a projected error by the distance to the group's sphere,
/// and an orthographic projection has no such falloff — see
/// [`Projection::pixels_per_unit`], which is where the trade is written down.
/// Drawing the finest level is the conservative answer and the honest one; a
/// distance term invented for a projection that has none would be neither.
///
/// [`Projection::pixels_per_unit`]: crate::camera::Projection::pixels_per_unit
const LOD_BUDGET_NONE: f32 = f32::NEG_INFINITY;

/// Where a skinned object is, and what it draws: [`InstanceDesc`] with a
/// [`SkinnedMesh`] where the description's mesh index would be.
///
/// The mesh is a reservation rather than an index because a skinned draw is not
/// only a mesh — it also names a *run of the vertex pool* the skinning dispatch
/// fills, and which of the reservation's two runs that is changes every frame.
/// [`ForwardRenderer::begin_skinned_frame`] is what keeps it current, so nothing
/// here carries a parity.
#[derive(Clone, Copy, Debug)]
pub struct SkinnedInstanceDesc<'a> {
    /// The region this object is drawn out of, from
    /// [`ForwardRenderer::reserve_skinned`].
    pub mesh: &'a SkinnedMesh,
    /// Which [`SceneDesc::materials`] row it shades through, exactly as
    /// [`InstanceDesc::material`].
    pub material: usize,
    /// Where it is: a model matrix, on [`InstanceDesc::transform`]'s terms.
    ///
    /// The joints are **not** in it — a palette carries each joint's global
    /// transform times its inverse bind matrix, and this is what puts the
    /// deformed mesh in the world. See
    /// [`SkinRange::palette`](crate::skinning::SkinRange::palette).
    pub transform: Mat4,
    /// A **model-space** box around every pose this object will be drawn in
    /// until it is next set, in the space [`transform`](Self::transform)
    /// carries into the world — or `None`, which keeps it in every cull.
    ///
    /// **`None` is the safe default and the costly one.** The region's source
    /// mesh's box is its bind pose, which says nothing about where a skinning
    /// dispatch moves the vertices, so an object without a box of its own is
    /// drawn by every camera and every shadow map wherever it is. With one, the
    /// frustum culls, the occlusion culls and the shadow cache's footprints
    /// test it exactly as they test a rigid mesh's box. **The box has to
    /// contain every vertex the palette can put anywhere**: a cull that finds
    /// it outside drops the whole object, so a box that misses part of a pose
    /// can make an object vanish while that part is on screen.
    /// [`ForwardRenderer::set_skinned_bounds`] moves it each frame, for a pose
    /// — a ragdoll — that travels far from the object's origin.
    ///
    /// Every corner must be finite and `min` must not exceed `max` on any
    /// axis. An inverted or non-finite box is refused rather than written,
    /// because the culls would read it as a box nothing reaches and drop the
    /// object everywhere — see [`InstancePoolError::InvalidBounds`].
    pub bounds: Option<Aabb>,
}

/// The sky-view LUT a frame is drawn from, and everything taken out of it.
///
/// **The two projections are cached beside the LUT rather than taken per
/// frame**, which is what makes a frame under a sun that has not moved do no
/// host LUT work at all: both are functions of the LUT alone, and the LUT only
/// changes when [`ForwardRenderer::refresh_sky_view`] swaps a finished build
/// in. [`crate::sky_pass`] still encodes [`SkyView::rows`] and its aerial LUT's
/// rows per frame, because those are writes into the frame's own ring slots
/// rather than projections.
#[derive(Clone, Debug)]
struct PresentedSky {
    /// The normalised sun and viewpoint the LUT was marched for, which is what
    /// [`ForwardRenderer::refresh_sky_view`] compares this frame's atmosphere
    /// against.
    parameters: crcbl_shaders::atmosphere::Atmosphere,
    /// The marched LUT: what [`crate::sky_pass`] uploads and the background
    /// samples.
    view: SkyView,
    /// [`SkyView::gradient_fit`], which `ssr.slang` reflects with and the sky
    /// pass's block carries.
    gradient: crcbl_shaders::sky::SkyGradient,
    /// [`SkyView::irradiance`], which is the frame block's L1 ambient term.
    irradiance: crcbl_shaders::probe::GpuProbe,
}

impl PresentedSky {
    /// Takes both projections from a LUT that has just been marched.
    fn new(parameters: crcbl_shaders::atmosphere::Atmosphere, view: SkyView) -> Self {
        Self {
            parameters,
            gradient: view.gradient_fit(),
            irradiance: view.irradiance(),
            view,
        }
    }
}

/// What [`ForwardRenderer::begin_frame`] fitted for the whole frame, kept so a
/// secondary view begun after it writes its blocks against the same sun, light
/// rows and shadow matrices the primary camera's were written against.
///
/// Everything here is decided by the primary camera and drawn once: the rows
/// carry the shadow tiles the primary camera's selection handed out, and the
/// cascades are fitted to its frustum. A secondary view samples the maps those
/// passes drew — `docs/plan/29-fp-rendering.md`'s "shadow maps reused".
#[derive(Clone, Debug)]
struct FrameScene {
    light: DirectionalLight,
    rows: Vec<crcbl_shaders::light::GpuLight>,
    cascades: Cascades,
    shadow_view_proj: [[f32; 16]; shadow::CASCADES],
    light_view_proj: [[f32; 16]; shadow::LIGHT_TILES],
    atlas_rects: [[f32; 4]; shadow::TILES],
}

/// The bucket and level tables a scene's generators are all built from, kept
/// so [`ForwardRenderer::create_view`] can build one more after `build` has
/// returned.
#[derive(Debug)]
struct DrawTables {
    bucket_meshes: Vec<u32>,
    bucket_clusters: Vec<u32>,
    bucket_cluster_bases: Vec<u32>,
    mesh_levels: Vec<level_select::MeshLevels>,
    level_groups: Vec<level_select::LevelGroup>,
    level_meshes: Vec<u32>,
    instance_capacity: u32,
    light_capacity: u32,
}

/// The primary frame attachments an overlay may use before antialiasing and
/// render-scale reconstruction.
///
/// `display` is the display-space image the tonemap and post-tonemap overlays
/// have written. `depth` is the matching internal scene depth image, retained
/// as a read-only attachment for depth-tested overlays. Both have
/// `internal_extent` dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForwardOverlayTargets {
    pub display: ImageId,
    pub depth: ImageId,
    pub internal_extent: (u32, u32),
}

/// Everything the forward frame owns, created once.
#[derive(Debug)]
pub struct ForwardRenderer {
    // Geometry: the global pools, and the meshes resident in them. Each
    // range is resolved once, at build, and `MeshPool::mesh` only hands one out
    // for a mesh whose upload has completed — so there is no way to reach a
    // draw below with a mesh the GPU has not received.
    pool: MeshPool,
    /// The dynamic offset of each bucket's [`mesh::DrawConstants`] block, in
    /// [`SceneDesc::meshes`] order. Its length is the bucket count, which
    /// [`buckets_for`] says is a property of the path as well as of the scene.
    ///
    /// **The whole of what the CPU still says per draw.** Everything else a
    /// draw needs — how many instances, which indices, which vertices — is in
    /// the arguments the GPU wrote or in a table it resolves them through.
    bucket_constants: Vec<u32>,
    /// What one draw region adds to a bucket's offsets — the same for every
    /// generator this renderer built, because they share one bucket table.
    region_step: RegionStep,
    /// The material mode of each bucket, in the same order — the copy the
    /// **passes** read, where `DrawGen`'s copy is the one the GPU scatters
    /// against.
    ///
    /// What it is for: the depth prepass and the shadow atlas partition their
    /// call list on it and bind a pipeline per partition, so an opaque mesh in a
    /// scene with a cutout in it keeps the vertex-only stage. See
    /// [`ForwardRenderer::depth_partitions`].
    ///
    /// All zeroes for a scene whose materials are all opaque — every demo and
    /// every golden in this tree — which is exactly one bucket per mesh and one
    /// partition, byte for byte the stream they recorded before modes existed.
    bucket_modes: Vec<u32>,

    // The instance array, and the objects' places in it. Nothing here is
    // rewritten per frame: the pool uploads what a caller changed and nothing
    // else, so a scene nobody moved costs no transfer at all.
    instances: InstancePool,
    /// The mesh table id of each description mesh's **level 0**, in
    /// [`SceneDesc::meshes`] order — what an [`InstanceDesc::mesh`] index
    /// resolves through.
    ///
    /// Level 0's and not the whole run, because that is the entry an instance
    /// carries: `cull.slang` reads a bounding box out of it and a DAG's coarser
    /// levels approximate the same surface inside the same box. The coarser
    /// entries are resident and no instance names one — a cluster reaches its
    /// own level's vertices through
    /// [`crcbl_shaders::cluster_select::ClusterSelect::vertex_base`], and the
    /// uniform cut reaches them through the bucket table.
    ///
    /// Kept rather than resolved per call because every write of an instance
    /// writes the whole record, and an instance that lost its mesh id would
    /// resolve to entry 0 — which is a mesh, and the wrong one.
    mesh_ids: Vec<u32>,
    /// Level 0's pool handle for each description mesh that can be skinned, in
    /// [`SceneDesc::meshes`] order, and [`None`] for the ones that cannot — see
    /// [`ResidentMesh::skinnable`].
    ///
    /// What [`ForwardRenderer::reserve_skinned`] resolves an
    /// [`InstanceDesc::mesh`] index through. Kept rather than looked up, because
    /// there is no way back from a table id to the handle that owns it: an id is
    /// a bare index and a [`MeshHandle`] is generational.
    skinnable_meshes: Vec<Option<MeshHandle>>,
    /// Every object [`ForwardRenderer::add_skinned_instance`] placed, with the
    /// two base vertices it alternates between.
    ///
    /// The list [`ForwardRenderer::begin_skinned_frame`] walks to point each one
    /// at the half of its region *this* frame's dispatch fills. Entries whose
    /// instance has gone stale are dropped as it walks, so
    /// [`ForwardRenderer::remove_instance`] needs to know nothing about
    /// skinning.
    skinned_instances: Vec<SkinnedInstance>,

    /// §3.2's material table, and the rows in it.
    ///
    /// One buffer shared by every frame's bind group, not a ring — see
    /// [`crate::material_table`], which is where that decision lives.
    materials: MaterialTable,
    /// The table row of each description material, in [`SceneDesc::materials`]
    /// order — what an [`InstanceDesc::material`] index resolves through.
    ///
    /// Kept for the reason [`ForwardRenderer::mesh_ids`] is: a `set` writes the
    /// whole record, and an instance that lost its material id would name row 0
    /// by accident, which is a material and only *happens* to be the untinted
    /// one.
    material_ids: Vec<u32>,
    /// Topic 50's irradiance grid, row by row.
    ///
    /// One buffer shared by every frame's bind group, like the material table
    /// and for a stronger version of its reason: a probe is written when the
    /// scene is made resident and there is no call that rewrites one. See
    /// [`crate::probe`].
    probes: ProbeTable,
    /// Where those rows are, which rides in the frame block rather than in a
    /// buffer of its own — a fragment needs it before it knows which row to
    /// fetch.
    ///
    /// Kept rather than re-derived because [`SceneDesc`] is read once, at build.
    /// [`ProbeVolume::default`](crcbl_shaders::probe::ProbeVolume::default) is a
    /// grid of nothing, which is what a description with no probes leaves here
    /// and what makes the whole feature add zero.
    probe_volume: crcbl_shaders::probe::ProbeVolume,
    /// §3.2's texture side: one `D2Array` image whose layers the material rows
    /// index. One page, bound once, for every material — see the module docs on
    /// why this is [`ArrayPages`](crcbl_hal::BindingModel::ArrayPages) and not
    /// a bindless descriptor array.
    base_color_page: UploadedTexture,
    /// §2's second page: one `D2Array` image of tangent-space normals, whose
    /// layers [`GpuMaterial::normal_texture`](mesh::GpuMaterial::normal_texture)
    /// indexes.
    ///
    /// The base-colour page's own shape at [`NORMAL_PAGE_BINDING`], sampled
    /// through the same UV and the same sampler, and **created linear** — see
    /// [`NORMAL_PAGE_FORMAT`]. Its extent is its own: a description sizes each
    /// [`PageKind`] separately, so a 512² normal page beside a 2048²
    /// base-colour one is what the caller wrote and what this holds.
    normal_page: UploadedTexture,
    /// §2's third page: one `D2Array` image of glTF's packed occlusion,
    /// roughness and metallic, whose layers
    /// [`metallic_roughness_occlusion_texture`](mesh::GpuMaterial::metallic_roughness_occlusion_texture)
    /// indexes.
    ///
    /// The normal page's own shape at [`MRO_PAGE_BINDING`], sampled through the
    /// same UV and the same sampler, and **created linear** — see
    /// [`MRO_PAGE_FORMAT`].
    mro_page: UploadedTexture,
    /// §2's fourth page: one `D2Array` image of emitted radiance, whose layers
    /// [`emissive_texture`](mesh::GpuMaterial::emissive_texture) indexes.
    ///
    /// The base-colour page's own shape at [`EMISSIVE_PAGE_BINDING`], and
    /// **created sRGB** rather than linear, because an emissive texel is a
    /// colour — see [`EMISSIVE_PAGE_FORMAT`].
    emissive_page: UploadedTexture,
    /// Each [`PageKind`]'s image size in texels, as a width and a height,
    /// indexed by [`PageKind::index`].
    ///
    /// Square, because [`PageDesc`](crate::scene::PageDesc) carries one extent
    /// per kind rather than a rectangle. `(1, 1)` for a kind the description
    /// named no layer of, which is the placeholder's extent and not the
    /// description's — see [`PAGE_PLACEHOLDER_TEXEL`]. Kept rather than
    /// re-derived because [`add_passes`](Self::add_passes) declares both pages
    /// to the graph and an [`ImportedImage`] names an extent, and the
    /// description they came from is the caller's, read once at build.
    page_extents: [(u32, u32); PageKind::ALL.len()],
    /// The sampler the page is read through.
    base_color_sampler: SamplerHandle,
    /// The anisotropy [`ForwardRenderer::base_color_sampler`] was created
    /// with, after [`set_anisotropy`](ForwardRenderer::set_anisotropy)'s clamp.
    anisotropy: f32,
    /// How many layers each [`PageKind`]'s page holds, indexed by
    /// [`PageKind::index`] — zero for a kind the description named none of.
    ///
    /// What [`replace_page`](ForwardRenderer::replace_page) holds a
    /// replacement to, so every material row's layer number goes on naming the
    /// same texture.
    page_layers: [usize; PageKind::ALL.len()],
    /// `[frame]`: the page sampler and the four page views that slot's
    /// mesh-layout groups name.
    ///
    /// A slot moves onto [`ForwardRenderer::page_bindings`] at its own
    /// `begin_frame` and not before — see [`ForwardRenderer::adopt_pages`] —
    /// so this is what says which slots still name a sampler
    /// [`set_anisotropy`](ForwardRenderer::set_anisotropy) replaced or a page
    /// [`replace_page`](ForwardRenderer::replace_page) did.
    slot_pages: Vec<PageBindings>,
    /// Page samplers and pages replaced while some slot may still name them.
    /// Each is destroyed as the last slot naming it moves off, or at
    /// [`destroy`](ForwardRenderer::destroy).
    retired_pages: Vec<RetiredPage>,

    /// Draw calls the last [`ForwardRenderer::add_passes`] recorded — see
    /// [`ForwardRenderer::counters`], which is the only thing that reads it.
    ///
    /// Kept rather than recomputed because the shadow pass's share is the number
    /// of **occupied** tiles, which [`ForwardRenderer::add_shadow_pass`] works
    /// out from topic 45's tile allocation and nothing outside
    /// it can restate without becoming the second copy that drifts.
    recorded_draws: u64,
    /// Which call the forward pass records — the device's [`GeometryPath`],
    /// resolved once.
    emit: EmitTail,
    /// The most buckets one call of the geometry passes draws, or `None` where
    /// they record a call per bucket — [`EmitTail::range_limit`], resolved at
    /// build with [`emit`](Self::emit) and for its reason.
    range_limit: Option<u32>,
    /// §3.5's clusters, and **only on [`EmitTail::Mesh`]**: the two indirect
    /// tails draw the same geometry out of the index pool and read none of
    /// this. `None` is therefore the ordinary state on most devices rather than
    /// a failure, and it is also what makes a fall-through impossible — see
    /// [`ForwardRenderer::geometry_path`].
    clusters: Option<ClusterPool>,
    /// Whether the mesh pipeline was built with §3.5's amplification stage in
    /// front of it — see [`ForwardRenderer::culls_clusters`], which is where
    /// what it means is written down.
    culls_clusters: bool,
    /// Where each description mesh's clusters are in
    /// [`ForwardRenderer::clusters`] — every level of it, as one run, in
    /// [`SceneDesc::meshes`] order. Empty off the mesh path, where there is no
    /// cluster pool at all. See [`ForwardRenderer::cluster_range`].
    mesh_clusters: Vec<ClusterRange>,
    /// The bucket each level of each description mesh draws through, finest
    /// first, in [`SceneDesc::meshes`] order — and empty on the mesh path. See
    /// [`ForwardRenderer::level_buckets`].
    ///
    /// **The run for the scene's first material mode**, which is `OPAQUE`
    /// wherever the scene has an opaque material at all: the table is every
    /// mesh's levels once per mode the scene holds, mode by mode, and this
    /// names a mesh's levels in the first of those runs. See
    /// [`ForwardRenderer::bucket_modes`].
    mesh_level_buckets: Vec<Vec<u32>>,
    /// The pixel budget topic 25's descent compares a group's
    /// projected error against. [`LOD_ERROR_BUDGET`] until
    /// [`ForwardRenderer::set_lod_error_budget`] says otherwise.
    lod_error_budget: f32,
    /// How far below that an expanded group is held before it collapses again.
    /// [`LOD_HOLD_RATIO`] until
    /// [`ForwardRenderer::set_lod_hold_ratio`] says otherwise.
    lod_hold_ratio: f32,
    /// The same three numbers the shadow cascades selected under, which is
    /// [`ForwardRenderer::lod_params`] with both budgets scaled by
    /// [`SHADOW_LOD_BIAS`] and the same pixels-per-unit.
    ///
    /// Kept beside the camera's for its reason: a reader comparing the two cuts
    /// takes both pairs from here rather than re-deriving the bias, which would
    /// be comparing two copies of one arithmetic instead of two selections.
    shadow_lod_params: [f32; 3],

    /// The lights a caller set beside the sun, as
    /// [`ForwardRenderer::set_lights`] was handed them.
    ///
    /// Kept rather than converted on the way in, because a row is the *frame's*
    /// artefact: the sun arrives per frame at
    /// [`begin_frame`](ForwardRenderer::begin_frame) and is row 0, so the list a
    /// frame uploads cannot be assembled until then.
    extra_lights: Vec<Light>,

    /// One [`mesh::DrawConstants`] block per draw, a device dynamic-offset
    /// alignment apart. Shared by every frame's bind group rather than ringed,
    /// because nothing rewrites it after `build`: a mesh's base vertex and an
    /// object's instance index are decided when the pools allocate them.
    draw_constants: BufferHandle,
    /// The camera's resources and history — see [`view`], which is where the
    /// line between a camera's state and the scene's is drawn.
    primary: View,
    /// Every secondary view [`ForwardRenderer::create_view`] built, indexed by
    /// [`ViewId::index`] less one — a free id is `None`.
    views: Vec<Option<View>>,
    /// The tables a view's generator is built from — see [`DrawTables`].
    draw_tables: DrawTables,
    /// Counts every [`begin_frame`](ForwardRenderer::begin_frame), so a view can
    /// say which frame it was last begun for — see [`View::begun`].
    frame_serial: u64,
    /// The frame the last `begin_frame` opened, for
    /// [`begin_view`](ForwardRenderer::begin_view). `None` before the first.
    frame_scene: Option<FrameScene>,
    /// Which frame-in-flight slot is current. Set from
    /// [`InstancePool::begin_frame`]'s return rather than counted here, so the
    /// uniform ring and the instance ring cannot drift apart.
    frame: usize,

    mesh_layout: BindGroupLayoutHandle,
    mesh_pipeline_layout: PipelineLayoutHandle,
    mesh_pipeline: SidedPipelines,
    /// [`ForwardRenderer::mesh_pipeline`] again in
    /// [`PolygonMode::Line`], for
    /// [`set_wireframe`](ForwardRenderer::set_wireframe).
    ///
    /// [`None`] until a caller first switches the view on — the ground grid's
    /// arrangement exactly, and for its reason: a second pipeline compiled at
    /// build would be paid for by every sample, golden and headless run that
    /// never asks for a wireframe, which is all of them. Once built it is kept,
    /// because switching the view off is
    /// [`ForwardRenderer::wireframe_on`] and not a release.
    ///
    /// **A pair, like the pipeline it replaces**, because [`PolygonMode::Line`]
    /// does not disable culling: a single-sided wireframe drawn over a
    /// double-sided bucket would leave a surface out of the debug view that the
    /// shaded frame beside it draws, which is a view of the document that
    /// disagrees with the document.
    wireframe_pipeline: Option<SidedPipelines>,
    /// Whether [`add_passes`](ForwardRenderer::add_passes) drives the forward
    /// pass through [`ForwardRenderer::wireframe_pipeline`]. **`false` by
    /// default**: a wireframe is a tool's view of a document, and every sample
    /// and every golden image predates it.
    wireframe_on: bool,
    /// The occlusion and small-feature culls a caller asked for — see
    /// [`set_occlusion_culling`](ForwardRenderer::set_occlusion_culling).
    occlusion_culling: OcclusionCulling,
    /// Whether the skinning dispatch skips a region no view and no shadow
    /// cull can draw this frame — see
    /// [`set_skinning_culls`](ForwardRenderer::set_skinning_culls).
    skinning_culls: bool,
    /// Every shadow cull this frame redraws, and the probe updater's on a
    /// frame with shadows off: the shadow half of what
    /// [`ForwardRenderer::cull_skinned_regions`] tests a skinned object's
    /// footprint against. Written by `begin_frame_body`.
    skin_shadow_reach: Vec<Frustum>,
    /// The skinning cull's storage and its last answer — see
    /// [`ForwardRenderer::cull_skinned_regions`].
    skin_cull: skin_cull::SkinCull,
    /// Regions the last recorded skinned frame planned and did not dispatch —
    /// see [`skinned_regions_skipped`](ForwardRenderer::skinned_regions_skipped).
    skinned_skipped: u32,
    /// Whether a point light's six faces cull separately — see
    /// [`set_point_face_culls`](ForwardRenderer::set_point_face_culls).
    point_face_culls: bool,
    /// What a test asked every shadow view's uploaded block to be rewritten
    /// with — see
    /// [`set_shadow_view_tamper`](ForwardRenderer::set_shadow_view_tamper).
    /// [`None`] outside a test.
    shadow_view_tamper: Option<fn(&mut mesh::FrameUniforms)>,
    /// Whether [`begin_frame`](ForwardRenderer::begin_frame) writes
    /// [`FrameUniforms::NORMALS_VIEW_ON`] into the frame block, which makes
    /// `mesh.slang`'s fragment stage draw world-space normals instead of shading
    /// — see [`set_normals_view`](ForwardRenderer::set_normals_view).
    ///
    /// **`false` by default**, on [`ForwardRenderer::wireframe_on`]'s terms
    /// exactly: it is a tool's view of a document, and every sample and every
    /// golden image predates it.
    ///
    /// [`FrameUniforms::NORMALS_VIEW_ON`]: crcbl_shaders::mesh::FrameUniforms::NORMALS_VIEW_ON
    normals_view: bool,

    /// The exponential height fog the colour pass composites over its
    /// radiance — see [`set_fog`](ForwardRenderer::set_fog).
    ///
    /// **[`Fog::NONE`] by default**, on [`normals_view`](Self::normals_view)'s
    /// terms: a caller who never asks for fog draws the frame this renderer
    /// drew before the feature existed, and exactly that frame — the shader's
    /// composite is an identity at zero density rather than an interpolation
    /// that nearly is.
    fog: Fog,

    /// The gradient sky whose irradiance the colour pass adds to the ambient
    /// term — see [`set_sky`](ForwardRenderer::set_sky).
    ///
    /// **[`Sky::NONE`] by default**, on [`fog`](Self::fog)'s terms: a black
    /// gradient projects to coefficients that are all zero, so the three dot
    /// products the fragment stage adds are zero and no frame drawn before a
    /// sky existed moves.
    sky: Sky,
    /// The atmosphere that **replaces** [`Self::sky`] when a caller sets one —
    /// see [`set_atmosphere`](ForwardRenderer::set_atmosphere).
    ///
    /// `None` by default, so a renderer nobody calls that on is the renderer it
    /// was.
    atmosphere: Option<Atmosphere>,
    /// The marched sky-view LUT this renderer is drawing, with the parameters
    /// it was marched for and the projections taken from it.
    ///
    /// **Cached against the parameters rather than rebuilt per frame**, because
    /// the march is tens of milliseconds of CPU and the sun in most frames has
    /// not moved. The stored parameters are the *normalised* ones the shader
    /// crate takes, so a caller handing over the same sun spelled two lengths
    /// does not force a rebuild.
    ///
    /// This is the LUT a frame is **drawn from**, which is not the one being
    /// marched: see [`Self::sky_view_build`].
    sky_view: Option<PresentedSky>,
    /// The march in flight, when the sun has moved away from
    /// [`Self::sky_view`]'s.
    ///
    /// [`ForwardRenderer::refresh_sky_view`] steps it
    /// [`SKY_VIEW_BUILD_ROWS`] rows per frame and swaps it into
    /// [`Self::sky_view`] when it finishes.
    ///
    /// **The host side is where the double buffer is**: the LUT being drawn and
    /// the LUT being marched are these two fields, and [`crate::sky_pass`]'s
    /// device ring is untouched. Putting the stripe on the device instead would
    /// mean writing part of a ring slot per frame, and that ring's slots are
    /// written whole precisely because each is a frame in flight — a partial
    /// write would have to track, per slot, which rows of *which* sun that slot
    /// already holds, which is bookkeeping the host copy does not need at all.
    sky_view_build: Option<SkyViewBuild>,

    /// Whether the colour pass tints each cluster by its DAG level instead of
    /// shading — see [`set_lod_view`](ForwardRenderer::set_lod_view).
    ///
    /// **Wins over [`normals_view`](Self::normals_view) when both are set**,
    /// because one uniform lane carries both switches and the fragment stage
    /// tests the LOD threshold first. `crcbl_shaders`'
    /// `the_lod_view_threshold_lies_above_the_normals_view` is what keeps that
    /// order true.
    lod_view: bool,

    /// Whether the colour pass shades each cluster by the projected error the
    /// LOD selection judged it on, instead of shading it or tinting it — see
    /// [`set_heatmap`](ForwardRenderer::set_heatmap).
    ///
    /// **Wins over both [`lod_view`](Self::lod_view) and
    /// [`normals_view`](Self::normals_view)**, on the same terms and for the same
    /// reason: one uniform lane carries all three switches and the shaders test
    /// the outermost threshold first. `crcbl_shaders`'
    /// `the_heatmap_view_threshold_lies_above_the_lod_view` is what keeps that
    /// order true, and
    /// `the_three_debug_views_resolve_in_one_order_however_they_are_set` is what
    /// holds this side to it.
    heatmap: bool,

    /// Whether the colour pass draws the ambient-occlusion channel as grey
    /// instead of shading — see
    /// [`set_occlusion_view`](ForwardRenderer::set_occlusion_view).
    ///
    /// **Wins over every other view**, on [`heatmap`](Self::heatmap)'s terms and
    /// for its reason: one uniform lane, outermost threshold first.
    /// `crcbl_shaders`' `the_occlusion_view_threshold_lies_above_the_heatmap` is
    /// what keeps that order true, and
    /// `the_debug_views_resolve_in_one_order_however_they_are_set` is what holds
    /// this side to it.
    occlusion_view: bool,

    /// Whether the colour pass draws the motion vector instead of shading — see
    /// [`set_motion_view`](ForwardRenderer::set_motion_view).
    ///
    /// **Wins over every other view**, on [`occlusion_view`](Self::occlusion_view)'s
    /// terms and for its reason: one uniform lane, outermost threshold first.
    /// `crcbl_shaders`' `the_motion_view_threshold_lies_above_the_occlusion_view`
    /// is what keeps that order true, and
    /// `the_debug_views_resolve_in_one_order_however_they_are_set` is what holds
    /// this side to it.
    motion_view: bool,
    /// Whether the colour pass draws the occlusion channel's bent direction
    /// instead of shading — see
    /// [`set_bent_normal_view`](ForwardRenderer::set_bent_normal_view).
    ///
    /// **Wins over every other view**, on [`motion_view`](Self::motion_view)'s
    /// terms: it is the outermost sentinel in the lane, and
    /// `crcbl_shaders`' `the_bent_normal_view_threshold_lies_above_the_motion_view`
    /// is what holds the shader's branch order to it.
    bent_normal_view: bool,

    /// Whether the colour pass tints the shaded picture by the cascade each
    /// sun-lit fragment's shadow was sampled from — see
    /// [`set_cascade_view`](ForwardRenderer::set_cascade_view).
    ///
    /// **Loses to every other view**, which is the opposite of every field
    /// above and for the reason [`DebugView::Cascades`] carries: every one of them
    /// replaces the shaded picture and this one multiplies it, so a frame drawing
    /// any of them has nothing for this tint to reach. `crcbl_shaders`'
    /// `the_cascade_view_threshold_lies_below_every_replacing_view` is what
    /// holds the shader to the same order, from the other end of the lane.
    cascade_view: bool,

    /// Whether the frame draws the shadow atlas over the finished picture — see
    /// [`set_atlas_view`](ForwardRenderer::set_atlas_view).
    ///
    /// **Not a lane of the frame block**, unlike every field above: this view is
    /// a pass rather than a branch in `mesh.slang`, so what reads this is
    /// [`ForwardRenderer::add_passes`] deciding whether to record
    /// [`crate::atlas_view`]'s. It resolves below every replacing view and above
    /// [`cascade_view`](Self::cascade_view) — see
    /// [`ForwardRenderer::debug_view`].
    atlas_view: bool,

    /// Where [`begin_frame`](ForwardRenderer::begin_frame) projects
    /// topic 25's selection from, when that is not the camera's own
    /// eye — see
    /// [`set_frozen_selection_eye`](ForwardRenderer::set_frozen_selection_eye).
    ///
    /// **[`None`] is not a position, it is "follow the camera"**, and it is what
    /// every frame the engine has drawn so far did: the eye handed to
    /// [`DrawGen::begin_frame`] is `camera.eye`, byte for byte, so a caller that
    /// never sets this writes the parameter block it wrote before this field
    /// existed.
    ///
    /// **Not a [`DebugView`]**, and deliberately: the three views are one
    /// picture chosen between, while this is a change to what the *selection*
    /// answers and leaves the picture's choice alone. A reviewer freezing the
    /// cut and then reading it off the LOD tint is the combination the feature
    /// exists for, so the two cannot be alternatives.
    frozen_selection_eye: Option<Vec3>,

    /// Topic 18's shadow atlas: one `D32Float` image holding
    /// [`shadow::TILES`] square tiles in a fixed grid — the sun's cascades
    /// first, then one per shadowed light.
    ///
    /// Owned here rather than created by the graph per frame, because its
    /// extent is a **quality setting and not a window size** — nothing about it
    /// changes on a resize, so a transient would be re-created for no reason
    /// and could not be read back by a test that does not own the graph.
    shadow_atlas: ImageHandle,
    shadow_atlas_view: ImageViewHandle,
    /// A 1×1 depth image that exists so the depth-only pipeline's bind group can
    /// fill [`SHADOW_ATLAS_BINDING`] without naming the atlas it is writing.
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
    shadow_placeholder: ImageHandle,
    shadow_placeholder_view: ImageViewHandle,
    /// The **comparison** sampler the atlas is read through — hardware PCF.
    shadow_sampler: SamplerHandle,
    /// The depth-only pipeline every tile is rendered with — and, driven with
    /// the camera's own draws, the depth prepass's: `mesh.slang`'s
    /// `depthVertexMain` where the geometry comes from a vertex stage, the same
    /// geometry stage as [`ForwardRenderer::mesh_pipeline`] where it comes from
    /// a mesh one, and no fragment stage in either case.
    shadow_pipeline: SidedPipelines,
    /// The same two passes' pipeline for the buckets whose material mode cuts
    /// an alpha mask: `vertexMain` and `depthMaskedFragmentMain` — see
    /// [`MeshModules::depth_masked_pipeline`].
    ///
    /// [`None`] for a scene whose materials mask nothing, such as the demo
    /// scene: the bucket table is fixed at build, so a scene
    /// without a masked bucket then never has one — see [`SidedPipelines`] for
    /// the twin's same argument. Which buckets are drawn with it is
    /// [`ForwardRenderer::depth_partitions`], and it is a **partition of one
    /// frame's draws** rather than a choice for the whole frame.
    depth_masked_pipeline: Option<SidedPipelines>,
    /// The pipeline that resets one tile of the atlas before it is redrawn, on a
    /// frame that is keeping some of the others — see
    /// [`MeshModules::depth_clear_pipeline`], which is where the whole argument
    /// for it lives.
    shadow_clear_pipeline: GraphicsPipelineHandle,
    /// The irradiance probes' reflective shadow map — see
    /// [`MeshModules::rsm_pipeline`]. Built only for a volume that asked for
    /// [`ProbeUpdate::EveryFrame`], beside [`ForwardRenderer::probe_gather`] and
    /// for its reason, and [`None`] everywhere else; the pass that draws the
    /// map is recorded only where this is `Some`.
    rsm_pipeline: Option<SidedPipelines>,
    /// The compute pass that reads that map into the probe rows, and [`None`]
    /// for every scene whose volume is [`ProbeUpdate::Authored`] — which is the
    /// whole of what the default costs such a scene: no pipeline, no buffers, no
    /// pass and no frame time.
    probe_gather: Option<ProbeGather>,
    /// Whether cascade 0's view block and cull parameters were written for the
    /// frame being recorded, so the reflective shadow map can be drawn from
    /// them.
    ///
    /// Not [`ForwardRenderer::shadow_group_redrawn`], which is a claim about the
    /// *atlas*: a frame drawing without
    /// [`RenderEffects::SHADOWS`](crate::effects::RenderEffects::SHADOWS) fits
    /// cascade 0 for the map and writes no tile, and overloading that flag would
    /// report a cascade as redrawn when nothing drew it.
    rsm_cull_ready: bool,
    /// What the scene said fills the probe rows.
    ///
    /// Read by [`ForwardRenderer::begin_frame`] — which keeps cascade 0 off the
    /// shadow atlas's static-cache hold when the updater is on, because the map
    /// is that cascade's own draws — and by the pass recording below.
    probe_update: ProbeUpdate,
    /// How far cascade 0 reached on the frame being recorded, which is the
    /// radius of the sphere it was fitted to — `crate::rsm::texel_area` is what
    /// reads it.
    ///
    /// Written by [`ForwardRenderer::begin_frame`] beside the cascade matrices
    /// themselves, rather than recomputed at pass-record time: a frame that
    /// scaled its gather by one cascade's footprint while drawing the map
    /// through another's would be a bounce that is uniformly wrong, and nothing
    /// in the frame could see it.
    cascade_reach: f32,
    /// The sun's colour premultiplied by its intensity, this frame.
    ///
    /// The reflective shadow map holds albedo rather than flux — `RsmOutput` in
    /// `mesh.slang` argues why — so this is what the gather multiplies by, and it
    /// is read off the same [`DirectionalLight`] the cascades were fitted to.
    /// The sun's *direction* is not carried beside it: the gather needs none, on
    /// `probe_gather.slang`'s own derivation.
    sun_color: Vec3,
    /// One cull and draw-argument pass **per cascade and per shadowed light**,
    /// which is topic 18's "one cull dispatch per cascade against the same
    /// instance/geometry pools" with a shadowed light counting as a cascade does.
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
    shadow_draws: Vec<DrawGen>,
    /// The layouts and pipelines every [`DrawGen`] above and in each view
    /// dispatches, compiled once and shared rather than once per generator.
    ///
    /// This reference is the renderer's own, held so [`create_view`] can hand
    /// the set to a view built later; [`destroy`](Self::destroy) gives it back
    /// after every generator, and whichever reference goes last destroys it.
    ///
    /// [`create_view`]: Self::create_view
    draw_pipelines: Arc<DrawGenPipelines>,
    /// `[frame][view]`: a copy of the frame block whose `view_proj` **is** that
    /// view's matrix, so the depth-only pipeline runs the unmodified vertex and
    /// mesh stages rather than a second transform path.
    shadow_uniforms: Vec<Vec<BufferHandle>>,
    /// Empty between frame preparations, with capacity retained for assembly.
    shadow_prepare_views: Vec<(usize, usize, mesh::FrameUniforms)>,
    /// Empty between frame preparations, with capacity retained for frusta.
    shadow_prepare_culls: Vec<(usize, Frustum)>,
    /// `[frame][view]`: the mesh layout again, reading that view's uniforms and
    /// the survivors of the cull its slot owns.
    shadow_groups: Vec<Vec<BindGroupHandle>>,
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
    shadow_selection: Vec<Vec<BufferHandle>>,
    /// Which of [`ForwardRenderer::extra_lights`] holds each shadow slot, where
    /// in the atlas's light region its tiles are, and the memory that keeps that
    /// answer from flickering.
    ///
    /// Re-run every [`ForwardRenderer::begin_frame`] and read by
    /// [`ForwardRenderer::add_shadow_pass`], which records a cull for each
    /// occupied slot and a viewport per face it has, and nothing at all for the
    /// free ones — so an unheld tile keeps the reversed-Z clear, which reads as
    /// "nothing stored, fully lit" wherever anything did sample it.
    shadow_lights: shadow::Selection,
    /// `[group]`: everything that group's maps would be drawn from, as
    /// [`ForwardRenderer::shadow_group_record`] spells it.
    ///
    /// Kept only to tell one frame's answer from the last one's: it is compared
    /// and then replaced, and what travels from there is the number below.
    ///
    /// **Per group rather than per atlas**, since the cadence rung: a group is a
    /// cascade or a light slot's whole run of tiles, and holding one map while
    /// redrawing another is the whole of what that rung buys.
    shadow_group_inputs: Vec<Vec<u8>>,
    /// `[group]`: a number that moves whenever that group's entry of
    /// [`ForwardRenderer::shadow_group_inputs`] does, and never comes back to a
    /// value it has had.
    ///
    /// So "the image already holds this" is one integer comparison, which is
    /// what lets the pass body below carry the answer out of the graph.
    shadow_group_id: Vec<u64>,
    /// `[group]`: how many instance writes that group's cull could have seen,
    /// over the renderer's life — the per-group stand-in for
    /// [`InstancePool::revision`] in
    /// [`ForwardRenderer::shadow_group_record`], moved by
    /// [`ForwardRenderer::note_caster_writes`].
    shadow_group_writes: Vec<u64>,
    /// `[element]`: where each element of the instance array could draw into a
    /// shadow map, as of the last [`ForwardRenderer::note_caster_writes`] —
    /// which is what a write's *before* is read from. Grows to the highest
    /// element written; an element past its end has never been written and is
    /// [`shadow_inputs::CasterFootprint::Nowhere`].
    shadow_footprints: Vec<shadow_inputs::CasterFootprint>,
    /// The live elements whose mesh has a DAG, and so whose level the selection
    /// eye chooses — the ones that put the eye into a light group's record.
    shadow_dag_elements: std::collections::BTreeSet<u32>,
    /// Scratch for [`InstancePool::take_written`], kept so a frame that moved
    /// an instance does not allocate its list.
    shadow_written: Vec<u32>,
    /// This frame's written elements' footprints, before and after the write,
    /// from [`ForwardRenderer::note_caster_writes`] for
    /// [`shadow_inputs::shadow_groups_reached`]. Empty on a frame nothing was
    /// written in.
    shadow_moved: Vec<(
        shadow_inputs::CasterFootprint,
        shadow_inputs::CasterFootprint,
    )>,
    /// The number given to the shadow pass this renderer recorded last.
    ///
    /// Moves once per recorded pass, so the body below can say *which* pass ran
    /// with one integer.
    shadow_pass_id: u64,
    /// The [`ForwardRenderer::shadow_pass_id`] of the last shadow pass that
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
    shadow_pass_ran: Arc<AtomicU64>,
    /// What the shadow pass recorded last would leave the image holding, if its
    /// body ran.
    ///
    /// Taken and applied by the next [`ForwardRenderer::begin_frame`], which is
    /// the only place that can tell whether it did — see
    /// [`ForwardRenderer::shadow_pass_ran`].
    shadow_pending: Option<ShadowCommit>,
    /// `[group]`: the id, the centre that group's maps were projected from and
    /// how far they reach, as the record the **image** holds describes them.
    ///
    /// The id is what says a map is out of date. The centre and reach are what
    /// say it is about somewhere else: a map whose own centre has moved further
    /// than its own reach covers ground it was never drawn for, and holding
    /// that is worse than a shadow that lags — see
    /// [`ForwardRenderer::shadow_cadence_reset`].
    shadow_group_held: Vec<(u64, Vec3, f32)>,
    /// `[group]`: whether this frame redraws that group's maps.
    ///
    /// Frozen by [`ForwardRenderer::begin_frame`] for
    /// [`ForwardRenderer::frame_effects`]' reason: this call decides it and
    /// `add_passes` acts on it, and a value that moved between them would skip
    /// a cull whose draws were recorded, or the other way about.
    shadow_group_redrawn: Vec<bool>,
    /// Where every atlas slot's map was laid out on the frame the **image** was
    /// drawn from, so a frame can tell whether the texels it is keeping still
    /// describe the layout it is about to sample through.
    ///
    /// A layout that has moved is what makes a frame clear the whole attachment
    /// and redraw every group: a tile left over from a different layout is
    /// texels nothing this frame can account for. Promoted beside
    /// [`ForwardRenderer::shadow_group_held`].
    ///
    /// [`None`] until a pass has drawn, which is **not** the layout a frame
    /// with shadows off produces: an image no pass has touched holds undefined
    /// memory rather than a clear, so the first frame of all has to write one
    /// whatever it is asked for.
    shadow_atlas_layout: Option<Vec<shadow::TileRect>>,
    /// Whether any map this frame samples is one an earlier frame drew, rather
    /// than one this frame did.
    ///
    /// The cadence's own readback — see
    /// [`ForwardRenderer::shadow_atlas_cached`], which is this for the whole
    /// atlas.
    shadow_atlas_cached: bool,
    /// Whether this frame ignored the cadence because some map's region moved
    /// out from under it — see [`ForwardRenderer::shadow_cadence_reset`].
    shadow_cadence_reset: bool,
    /// How many tiles this frame redraws — see
    /// [`ForwardRenderer::shadow_faces_redrawn`].
    shadow_faces_redrawn: u32,
    /// A shadow cadence the caller pinned, or [`None`] to take the console's.
    ///
    /// [`ForwardRenderer::set_effect_request`]'s shape at this knob and for its
    /// reason: `shadow::r_shadow_cadence` and `shadow::r_shadow_faces` are
    /// process-global, and an application that wants a tier's own pair — or a
    /// test that wants a frame nothing else in the process can move — needs one
    /// that is not.
    shadow_cadence_request: Option<shadow::Cadence>,
    /// Whether this frame's shadow pass clears the whole attachment, rather
    /// than loading it and resetting only the tiles it redraws.
    ///
    /// Frozen beside [`ForwardRenderer::shadow_group_redrawn`] and for its
    /// reason: the decision is `begin_frame`'s and the recording is
    /// `add_shadow_pass`'s, and a value that moved between them would load an
    /// attachment whose tiles nothing had reset.
    shadow_atlas_clears: bool,
    /// How many frames have been opened, which is what the cadence is keyed to.
    ///
    /// **Monotonic, unlike [`ForwardRenderer::frame`]**, which is the index of
    /// the frame in flight and wraps every [`FRAMES_IN_FLIGHT`]. A schedule
    /// keyed to that would repeat every few frames and bound nothing.
    shadow_frame: u64,

    /// Topic 03 §3.6's one permitted readback: the camera cull's statistics, on
    /// a delayed ring — see [`crate::cull_stats`], which is where the shape and
    /// the latency are argued.
    ///
    /// **The camera's cull only.** [`ForwardRenderer::shadow_draws`] each have a
    /// statistics buffer of their own and none of them is read: a cascade's
    /// survivor count is a different question about a different frustum, and
    /// added into this one it would produce a number larger than the pool holds.
    ///
    /// [`None`] on a device that would not give out the buffers, which is what
    /// makes the counters row degrade to `indirect` rather than fail.
    cull_stats: Option<CullStatsRing>,

    tonemap_layout: BindGroupLayoutHandle,
    tonemap_pipeline_layout: PipelineLayoutHandle,
    tonemap_pipeline: GraphicsPipelineHandle,
    sampler: SamplerHandle,
    /// The multiplier the tonemap pass applies before its clamp — see
    /// [`set_exposure`](ForwardRenderer::set_exposure).
    ///
    /// Always within [`EXPOSURE_MIN`]`..=`[`EXPOSURE_MAX`], because the setter is
    /// the only thing that writes it and it clamps.
    exposure: f32,
    /// How far auto-exposure may move in one frame — see
    /// [`set_exposure_adaptation`](ForwardRenderer::set_exposure_adaptation).
    ///
    /// [`None`] until a caller says otherwise, and that is the whole distance in
    /// one frame: the picture the pass drew before adaptation existed.
    exposure_adaptation: Option<ExposureAdaptation>,
    /// Which operator the tonemap pass runs — see
    /// [`set_tonemap_curve`](ForwardRenderer::set_tonemap_curve).
    ///
    /// [`TonemapCurve::Aces`](crcbl_shaders::tonemap::TonemapCurve::Aces) until
    /// a caller says otherwise: this renderer shades in linear HDR, so the
    /// filmic roll-off is what a view that has said nothing wants. A
    /// display-referred view — a 2D sample, or a fixture whose assertions
    /// predict a code value — asks for
    /// [`TonemapCurve::Clamp`](crcbl_shaders::tonemap::TonemapCurve::Clamp),
    /// which is the identity on `0..=1`.
    tonemap_curve: tonemap::TonemapCurve,

    /// The format the tonemap pipeline was built for. A swapchain format change
    /// needs a new pipeline, which is why it is remembered rather than assumed.
    target_format: Format,

    /// A 1×1 `R8Unorm` image holding [`AMBIENT_OCCLUSION_NONE`], so a group of
    /// the mesh layout can fill [`AMBIENT_OCCLUSION_BINDING`] without naming an
    /// occlusion image that does not exist yet.
    ///
    /// [`ForwardRenderer::shadow_placeholder`]'s argument, one binding along.
    /// The shadow pass and the depth prepass name it and never sample it — a
    /// depth-only pipeline has no fragment stage — and **the forward pass names
    /// it too on a frame drawing without [`RenderEffects::AMBIENT_OCCLUSION`]**,
    /// where it is the whole of that effect's off-switch. An AO-on frame binds
    /// the occlusion pair's blurred output instead.
    ///
    /// **It is white because that is the value that occludes nothing**, which is
    /// what makes it an honest stand-in for "no occlusion was computed" rather
    /// than decoration. That it *reads* as white is `mesh.slang`'s doing: the
    /// binding is fetched with a `Load`, and a `Load` past a 1×1 image's one
    /// texel is zero on every backend, so the shader clamps the coordinate to the
    /// image's extent. See [`add_passes`](ForwardRenderer::add_passes).
    ///
    /// It is uploaded rather than cleared, so it is in
    /// [`ResourceState::ShaderRead`] from the moment it exists and no pass has to
    /// declare it to give it a layout.
    ambient_occlusion_placeholder: UploadedTexture,
    /// A 1×1 `R8Unorm` image holding [`CONTACT_SHADOW_NONE`], so a group of the
    /// mesh layout can fill [`CONTACT_SHADOW_BINDING`] without naming a
    /// contact-shadow image that does not exist yet.
    ///
    /// [`ForwardRenderer::ambient_occlusion_placeholder`]'s argument, one
    /// binding along and with one difference worth stating: an unclamped `Load`
    /// past this one's single texel would cost the frame its **sun**, not its
    /// ambient. `mesh.slang`'s `contact_at` is what clamps it.
    contact_shadow_placeholder: UploadedTexture,
    /// A 1×1×1 `Rg32Float` image holding [`probe_visibility_none`], so a group
    /// of the mesh layout can fill [`PROBE_VISIBILITY_BINDING`] before anything
    /// has been captured — and so the console switch has something to name when
    /// the maps are turned off.
    ///
    /// [`ForwardRenderer::ambient_occlusion_placeholder`]'s argument, with the
    /// same clamp on the shader's side: `mesh.slang`'s `probe_moments` clamps
    /// against `GetDimensions`, so all four of its taps land on this image's one
    /// texel and every probe reads as unobstructed.
    probe_visibility_placeholder: UploadedTexture,
    /// The captured maps, one `Rg32Float` layer per probe — `None` until
    /// [`ForwardRenderer::capture_probe_visibility`] has run, which is every
    /// frame drawn by a caller that never calls it.
    probe_visibility: Option<UploadedTexture>,
    /// The scene's static triangles, kept for that capture and for nothing else.
    ///
    /// Empty for a description that reserved no probes, which is what makes the
    /// retention cost of this rung zero for every caller that does not use it —
    /// see [`crate::probe_visibility`].
    probe_occluders: crate::probe_visibility::Occluders,
    /// The split-sum `DFG` table as an `Rgba8Unorm` image — binding
    /// [`SPECULAR_DFG_BINDING`], read by multi-scatter energy compensation and
    /// by every area light's specular term.
    ///
    /// Uploaded once from `crcbl_shaders::dfg::pair_texels` and never written
    /// again: it is a property of the GGX lobe rather than of a scene, a view or
    /// a frame. Unlike [`ForwardRenderer::ambient_occlusion_placeholder`] beside
    /// it this is not a stand-in for anything — there is no path on which the
    /// table is absent, because there is no path on which the lobe is.
    specular_dfg: UploadedTexture,
    /// The linearly transformed cosine fit as an `Rgba16Float` image — binding
    /// [`LTC_TABLE_BINDING`], and the whole of an area light's specular shape.
    ///
    /// Uploaded once from `crcbl_shaders::ltc::texels`, on the table above it's
    /// terms exactly and for the same reason: it is a property of the lobe, and
    /// it is bound on every path because Slang's Metal backend materialises
    /// every global into every entry point.
    ltc_table: UploadedTexture,
    /// `crcbl_shaders::sky_prefilter`'s table as an `Rgba8Unorm` image, which
    /// every view's reflection march reads the sky through at a surface's
    /// roughness — see [`crate::ssr::Ssr::sky_prefilter_view`] — and the water
    /// surface beside it.
    ///
    /// Uploaded once, on [`ForwardRenderer::specular_dfg`]'s terms: the bytes
    /// are the same for every view, so each view's [`crate::ssr::Ssr`] borrows
    /// this image, and it is destroyed after the views.
    sky_prefilter: UploadedTexture,
    /// `[frame][view]`: the entries [`ForwardRenderer::shadow_groups`] was built
    /// from.
    ///
    /// Kept for one rebuild only: the pages' and their sampler's, which
    /// [`ForwardRenderer::adopt_pages`] performs on every group of the mesh
    /// layout a slot holds — [`View::prepass_group_entries`]' reason.
    shadow_group_entries: Vec<Vec<Vec<BindGroupEntry>>>,

    /// The ground grid's pipeline and uniform ring — see [`crate::grid`].
    ///
    /// [`None`] until a caller first switches it on with
    /// [`set_ground_grid`](ForwardRenderer::set_ground_grid), which is what
    /// keeps a sample that never asks for a grid from building a pipeline and a
    /// ring of blocks for a pass it does not record. Once built it is kept —
    /// switching the grid off is [`ForwardRenderer::ground_grid_on`] and not a
    /// release, because releasing a uniform ring the frames in flight may still
    /// be reading is exactly what the ring exists to prevent.
    ground_grid: Option<GroundGrid>,
    /// Whether [`add_passes`](ForwardRenderer::add_passes) records the ground
    /// grid's pass. **`false` by default**: the grid is a tool's chrome, and
    /// every sample and every golden image predates it.
    ground_grid_on: bool,

    /// The debug draw layer's immediate-mode buffer and its pass — see
    /// [`crate::debug_draw`].
    ///
    /// Always present and empty by default, because appending to it is what a
    /// system does and the buffer is a `Vec`; the pipeline and the rings inside
    /// it are what stay unbuilt until a frame has both a segment and
    /// [`crate::debug_draw::r_debug_draw`] switched on.
    debug_draw: DebugDraw,

    /// The shadow atlas viewer — see [`crate::atlas_view`]. It draws on no frame
    /// but the one [`debug_view`](Self::debug_view) resolved to
    /// [`DebugView::ShadowAtlas`], which is none until a caller calls
    /// [`set_atlas_view`](Self::set_atlas_view) — and that frame's
    /// [`begin_frame`](Self::begin_frame) is what builds it, so a renderer
    /// whose atlas nobody looks at holds no pipeline for it.
    atlas_viewer: Option<AtlasView>,
    /// Whether the frame [`begin_frame`](Self::begin_frame) opened draws the
    /// shadow atlas viewer: [`debug_view`](Self::debug_view) as that call
    /// resolved it, frozen on [`frame_effects`](Self::frame_effects)' terms —
    /// the viewer's block is written and its pipeline built there, so
    /// [`add_passes`](Self::add_passes) has to agree with that call.
    frame_atlas_view: bool,
    /// How large the internal render target is as a fraction of the extent a
    /// caller hands `begin_frame` — see [`set_render_scale`](Self::set_render_scale).
    render_scale: f32,
    /// [`render_scale`](Self::render_scale) as the frame
    /// [`begin_frame`](Self::begin_frame) opened froze it, on
    /// [`frame_effects`](Self::frame_effects)' terms: every view's internal
    /// extent this frame is taken at it, so a scale moved before
    /// [`add_passes`](Self::add_passes) waits for the next frame, as
    /// [`set_render_scale`](Self::set_render_scale) says it does.
    frame_render_scale: f32,

    /// The three layers a caller supplies — see [`crate::effects`].
    effect_request: EffectRequest,
    /// The fourth layer: what this device can draw, which clamps last and
    /// absolutely.
    ///
    /// **Every effect, and that is a fact about the effects rather than an
    /// unfinished clamp.** Topic 18 says so of the occlusion pair in as many
    /// words — "there is no device fact to gate on … inventing a capability that
    /// is really a performance opinion is what topic 39 exists to prevent" — and
    /// the reflection pair's module says it of itself. The shadow atlas is a
    /// `D32Float` image and a depth-only pass, which is not something a device
    /// that got this far can be missing either: one too small for the atlas
    /// fails to *build* this renderer rather than degrading past it.
    ///
    /// So the clamp is real and its rule set is empty. The first rule arrives
    /// with the ray-traced variants of these same three effects, which
    /// [`LightingPath`](crcbl_hal::LightingPath) selects and which nothing
    /// builds yet.
    device_effects: RenderEffects,
    /// What the frame [`begin_frame`](ForwardRenderer::begin_frame) opened
    /// draws, resolved once there.
    ///
    /// **Frozen for the frame on purpose.** `begin_frame` skips a shadow cull's
    /// parameter write when shadows are off and
    /// [`add_passes`](ForwardRenderer::add_passes) skips its dispatch; a request
    /// changed between the two would dispatch a cull whose counters nothing
    /// zeroed, which is a plausible frame drawn off last frame's numbers.
    frame_effects: RenderEffects,
    /// How many blur passes the frame [`begin_frame`](ForwardRenderer::begin_frame)
    /// opened runs over the raw occlusion channel — [`crate::ssao::blur_passes`],
    /// read once there.
    ///
    /// **Frozen for the frame on [`ForwardRenderer::frame_effects`]'s terms.**
    /// [`add_passes`](ForwardRenderer::add_passes) both counts the frame's
    /// full-screen triangles and records its passes, and a console command
    /// landing between the two reads would leave `counters` describing a frame
    /// that was never submitted.
    frame_ssao_blurs: u32,
    /// Full-screen passes the last [`add_passes`](ForwardRenderer::add_passes)
    /// recorded, which is what [`counters`](ForwardRenderer::counters) reports
    /// as submitted beside the pool's instances.
    ///
    /// Stored rather than re-derived from [`ForwardRenderer::frame_effects`]:
    /// `counters` describes the frame that *was* recorded, and a request set
    /// after it would otherwise change the count of a frame already submitted.
    recorded_fullscreen: u64,

    /// Whether the last [`add_passes`](ForwardRenderer::add_passes) recorded the
    /// debug draw layer's pass, as the one direct draw it costs.
    ///
    /// Separate from [`ForwardRenderer::recorded_fullscreen`] because it is not
    /// a full-screen triangle: it is one line-list draw of every segment this
    /// frame appended. Both are direct draws of one instance, which is what
    /// [`ForwardRenderer::direct_draws`] adds up.
    recorded_debug_draw: u64,
    /// How many tiles of the shadow atlas the last
    /// [`add_passes`](ForwardRenderer::add_passes) reset with a draw rather
    /// than with the attachment's own clear.
    ///
    /// Zero on every frame that clears the whole attachment, which is every
    /// frame until the cadence is switched on — see
    /// [`MeshModules::depth_clear_pipeline`]. One over-sized triangle of one
    /// instance each, so it joins the full-screen draws rather than the
    /// indirect ones.
    recorded_tile_clears: u64,
    /// `docs/plan/55-water.md`'s bodies of water, meshed, and the ring of
    /// buffers every view draws them from — see [`crate::water`]. Empty until
    /// [`set_water`](ForwardRenderer::set_water), and an empty set records no
    /// pass.
    water: WaterBodies,
    /// The surface draws the last [`add_passes`](ForwardRenderer::add_passes)
    /// recorded for the primary camera: one indexed draw per body, each of one
    /// instance, so they join the direct draws on the debug draw layer's terms.
    recorded_water_draws: u64,
    /// `docs/plan/57-grass.md`'s field, its device resources and the ring of
    /// retirements a replaced one leaves — see [`crate::grass`]. Empty until
    /// [`set_grass`](ForwardRenderer::set_grass), and an empty field records no
    /// pass.
    grass: GrassScene,
    /// What [`ForwardRenderer::grass`]'s field draws this frame, or [`None`]
    /// for a frame with none, frozen by `begin_frame` so that every view's
    /// blocks, the grass passes it builds and the passes
    /// [`add_passes`](ForwardRenderer::add_passes) records are one field's —
    /// a field set between the two is drawn from the next frame on, as a
    /// body of water is.
    frame_grass: Option<GrassFrame>,
    /// The wind block every view writes into its own ring — see
    /// [`set_wind`](ForwardRenderer::set_wind). Calm until a caller sets one.
    wind: crcbl_shaders::wind::WindParams,
    /// The grass draws the last [`add_passes`](ForwardRenderer::add_passes)
    /// recorded for the primary camera: one per tile slot per look the field
    /// draws.
    ///
    /// **Not among the direct draws**, unlike the water surface's: every one of
    /// them is an indirect call whose instance count lives in a buffer a
    /// dispatch wrote, so the CPU knows how many *calls* it submitted and
    /// nothing about how many blades came out of them.
    recorded_grass_draws: u64,
    /// Start-up uploads submitted without a wait — the build's batch, and one
    /// for each [`create_view`](ForwardRenderer::create_view) and
    /// [`set_wind_layers`](ForwardRenderer::set_wind_layers) since — whose
    /// staging the GPU may still be reading.
    ///
    /// Each is retired by the first `begin_frame` that finds its semaphore
    /// signalled, and waited for by [`destroy`](ForwardRenderer::destroy) and
    /// [`destroy_view`](ForwardRenderer::destroy_view) before they release
    /// anything the copies write. Queue order is what lets a frame read the
    /// uploaded resources without waiting first — see [`PendingUpload`] — so
    /// every one of them was submitted to the device's graphics queue.
    uploads_in_flight: Vec<PendingUpload>,
}

/// What the mesh pass's bind-group layout is called.
///
/// Named rather than written twice because a test asserts on it: the layout's
/// *binding numbers* are what `crcbl-mtl` turns into Metal argument-table
/// indices by counting, so `the_mesh_layout_declares_the_same_bindings_with_and_without_a_task_stage`
/// has to find this one layout among the recorder's.
const MESH_LAYOUT_LABEL: &str = "mesh frame";

impl ForwardRenderer {
    /// The model matrix for a cube spinning at `seconds` into the run.
    ///
    /// Two axes at incommensurable rates, so the animation never repeats and
    /// every face comes into view — which is what makes "the cube is spinning"
    /// observable rather than a claim about a matrix.
    #[must_use]
    pub fn spin(seconds: f32) -> Mat4 {
        Mat4::from_quat(
            Quat::from_axis_angle(Vec3::Y, seconds * 0.9)
                * Quat::from_axis_angle(Vec3::X, seconds * 0.55),
        )
    }

    /// The format the tonemap pass renders into.
    #[must_use]
    pub const fn target_format(&self) -> Format {
        self.target_format
    }

    /// The debug draw layer's immediate-mode buffer, to append to.
    ///
    /// The UI's debug item 5 (`docs/tooling.md`): any system appends lines, boxes,
    /// spheres and frusta during the frame, and
    /// [`begin_frame`](Self::begin_frame) uploads and clears what is there — so
    /// a segment lives exactly the frame it was appended in and nothing has to
    /// be un-appended. See [`crate::debug_draw`] for where the pass lands and
    /// for the console switch that has to be on before anything is drawn.
    ///
    /// **Appending is free while the layer is off**, but building the geometry
    /// is the caller's: a system whose overlay costs something to compute asks
    /// [`DebugDraw::enabled`] first.
    pub fn debug_draw(&mut self) -> &mut DebugDraw {
        &mut self.debug_draw
    }

    /// Describes the imported swapchain image the frame ends in.
    ///
    /// A helper rather than something every caller writes, because getting
    /// `initial`/`final_state` wrong is exactly the hand-written barrier this
    /// slice removed: an acquired image's contents are undefined, and the
    /// compositor may only be handed one in [`ResourceState::Present`].
    #[must_use]
    pub fn present_target(
        image: crcbl_hal::ImageHandle,
        view: ImageViewHandle,
        format: Format,
        extent: (u32, u32),
    ) -> ImportedImage {
        ImportedImage {
            image,
            view,
            format,
            extent,
            initial: ResourceState::Undefined,
            // The acquire's semaphore, not a barrier, is what orders this frame
            // after the last use of the image — which is what makes `Undefined`
            // honest here and what makes it uncheckable. See `InitialClaim`.
            claim: InitialClaim::Acquired,
            final_state: ResourceState::Present,
        }
    }
}

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
