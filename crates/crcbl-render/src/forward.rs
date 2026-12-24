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

mod bucket_draws;
mod frame_prepare;
mod pages;
mod shadow_inputs;
mod skin_cull;
mod view;

use pages::{PageBindings, RetiredPage, upload_page};

pub use shadow_inputs::{FRAME_UNIFORMS_READERS, UniformsField, UniformsReader};

use bucket_draws::{BucketDraws, EmitTail, RegionStep};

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

/// What the renderer needs of a [`PageKind`] to create and fill its image.
///
/// Written here rather than in [`crate::scene`] because the two answers are the
/// device's: the format is the one [`base_color_page_import`] and
/// [`normal_page_import`] have to declare, and the filter is the one
/// [`crate::mip`] builds the chain with. A kind added by
/// topic 43 §2's rung 3 is a new arm in each.
///
/// [`base_color_page_import`]: ForwardRenderer::base_color_page_import
/// [`normal_page_import`]: ForwardRenderer::normal_page_import
impl PageKind {
    /// The format this kind's image is created with.
    ///
    /// The sRGB in one and its absence in the other is the whole colour-space
    /// decision — see [`BASE_COLOR_PAGE_FORMAT`] and [`NORMAL_PAGE_FORMAT`],
    /// which is where each is argued.
    const fn format(self) -> Format {
        match self {
            Self::BaseColor => BASE_COLOR_PAGE_FORMAT,
            Self::Normal => NORMAL_PAGE_FORMAT,
            Self::MetallicRoughnessOcclusion => MRO_PAGE_FORMAT,
            Self::Emissive => EMISSIVE_PAGE_FORMAT,
        }
    }

    /// Every mip level below `level0`, built on the host with this kind's own
    /// filter.
    ///
    /// [`crate::mip::normal_chain`] averages the decoded vectors plainly and
    /// renormalises, where [`crate::mip::chain`] decodes an sRGB curve and
    /// weights by alpha. A normal map mipped through the colour filter leans
    /// further off vertical at every level than the map it was built from, and
    /// nothing in a frame reports it.
    fn chain(self, level0: &[u8], extent: u32) -> Vec<Vec<u8>> {
        match self {
            Self::BaseColor | Self::Emissive => crate::mip::chain(level0, extent),
            Self::Normal => crate::mip::normal_chain(level0, extent),
            Self::MetallicRoughnessOcclusion => crate::mip::linear_chain(level0, extent),
        }
    }

    /// The device label this kind's image is created under.
    const fn upload_label(self) -> &'static str {
        match self {
            Self::BaseColor => "material base colour",
            Self::Normal => "material normals",
            Self::MetallicRoughnessOcclusion => "material metallic-roughness-occlusion",
            Self::Emissive => "material emissive",
        }
    }
}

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

/// Which picture the colour pass draws instead of the shaded one.
///
/// The engine's debug views, as one value rather than as independent booleans,
/// because they are not independent: every one of them rides in a single lane of
/// the frame's uniform block and the shaders test the thresholds outermost
/// first, so a renderer with two of them set draws exactly one.
/// [`ForwardRenderer::debug_view`] is where that order lives, and this is what it
/// answers with — so a menu row, a debug panel and the picture cannot disagree
/// about which view is on.
///
/// **The declaration order is not the precedence** — each view was appended as
/// it arrived, and [`ForwardRenderer::debug_view`] is the one place the order is
/// decided. The sentinels in
/// [`FrameUniforms`](crcbl_shaders::mesh::FrameUniforms) ascend with it, though:
/// see its `HEATMAP_VIEW_ON`, and the shaders test the outermost threshold
/// first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DebugView {
    /// The lit picture. What every frame draws unless a caller asked otherwise.
    #[default]
    Shaded,
    /// Each cluster shaded by the projected screen-space error the LOD
    /// selection judged it on — [`ForwardRenderer::set_heatmap`].
    Heatmap,
    /// Each cluster tinted by the DAG level it was decimated to —
    /// [`ForwardRenderer::set_lod_view`].
    LodTint,
    /// World-space surface normals — [`ForwardRenderer::set_normals_view`].
    Normals,
    /// The ambient-occlusion channel alone, as grey —
    /// [`ForwardRenderer::set_occlusion_view`].
    AmbientOcclusion,
    /// The motion vector each fragment wrote, stretched and centred on grey —
    /// [`ForwardRenderer::set_motion_view`].
    Motion,
    /// The bent direction the occlusion channel carries beside its scalar, as
    /// `n * 0.5 + 0.5` — [`ForwardRenderer::set_bent_normal_view`]. **Wins over
    /// every other view.**
    BentNormal,
    /// The sun's cascades and the lit tiles beside them — the `D32Float` shadow
    /// atlas itself, letterboxed over the finished frame with a border round
    /// every occupied slot — [`ForwardRenderer::set_atlas_view`].
    ///
    /// **The one view that is a pass rather than a branch in `mesh.slang`**, and
    /// therefore the one whose lane is the off sentinel: the colour pass draws
    /// the shaded picture exactly as it always did and `crate::atlas_view`
    /// replaces it afterwards. That module's header is where the placement is
    /// argued.
    ///
    /// It resolves **below every view above and above [`Self::Cascades`]** — see
    /// [`ForwardRenderer::debug_view`].
    ShadowAtlas,
    /// The shaded picture tinted by the cascade each sun-lit fragment's shadow
    /// was sampled from, with the cross-fade band drawn as the blend of the two
    /// — [`ForwardRenderer::set_cascade_view`].
    ///
    /// **Loses to every other view**, and it is the only one that does. The views
    /// above draw something *instead of* the shaded picture; this one draws the
    /// shaded picture and multiplies it, so there is nothing left for it to
    /// modulate as soon as one of them is on. See
    /// [`ForwardRenderer::debug_view`].
    Cascades,
}

impl DebugView {
    /// What a panel row or a summary line calls it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Shaded => "shaded",
            Self::Heatmap => "heatmap",
            Self::LodTint => "lod tint",
            Self::Normals => "normals",
            Self::AmbientOcclusion => "ambient occlusion",
            Self::Motion => "motion",
            Self::BentNormal => "bent normal",
            Self::ShadowAtlas => "shadow atlas",
            Self::Cascades => "cascades",
        }
    }
}

// Mesh-only resources follow the complete common fragment binding range.
// Metal assigns dense native indices by resource-table order, so inserting a
// mesh-only buffer before lights/probes would shift the layout away from the
// independently compiled fragment stage. Sparse logical bindings cost no slots.
const CLUSTERS_BINDING: u32 = 32;
const CLUSTER_VERTICES_BINDING: u32 = 33;
const CLUSTER_CORNERS_BINDING: u32 = 34;
const CLUSTER_DRAW_ARGS_BINDING: u32 = 35;
const CLUSTER_CULL_BINDING: u32 = 36;
const CLUSTER_CULL_STATS_BINDING: u32 = 37;
const CLUSTER_SELECT_BINDING: u32 = 38;
const CLUSTER_SELECTION_BINDING: u32 = 39;
const CLUSTER_GROUP_STATE_BINDING: u32 = 40;

/// The shared fragment shader's shadow atlas slot. Historical logical gaps
/// remain reserved so the raster shader bindings stay unchanged.
const SHADOW_ATLAS_BINDING: u32 = 15;

/// The bind-group slot the shadow atlas's **comparison** sampler is bound to.
const SHADOW_SAMPLER_BINDING: u32 = 16;

/// The bind-group slot the base-colour page is bound to.
///
/// Named because [`ForwardRenderer::replace_page`] rewrites it in every group
/// of the mesh layout, as it does each page's binding — see
/// `pages::page_binding`.
const BASE_COLOR_PAGE_BINDING: u32 = 7;

/// The bind-group slot the base-colour page's sampler is bound to.
///
/// Named because it is an entry [`ForwardRenderer::set_anisotropy`] rewrites
/// in every group of the mesh layout: a sampler is a resource a group holds by
/// handle, so a new sampler is a new group, and the rebuild finds the entry by
/// this number.
const PAGE_SAMPLER_BINDING: u32 = 8;

/// The shared fragment shader's light list. Both shader modules declare it
/// before mesh-only buffers so native buffer index 7 is common to both stages.
const LIGHT_LIST_BINDING: u32 = 20;

/// The bind-group slot the froxel grid is read through.
const LIGHT_GRID_BINDING: u32 = 21;

/// The fragment shader's screen-space occlusion texture. Mesh-only additions
/// are buffers, so this resource does not shift their native argument table.
const AMBIENT_OCCLUSION_BINDING: u32 = 22;

/// The shared irradiance probe table, native buffer 9 in both shader modules.
/// `mesh_cluster.slang` mirrors it before its own buffers to preserve the prefix.
const PROBE_TABLE_BINDING: u32 = 23;

/// The mesh path's packed `DrawGen` table, read for the screen-error heatmap.
/// Its logical binding stays 24; after the shared fragment buffer prefix it is
/// native buffer 10. The raster path does not declare this storage buffer.
const LEVEL_GROUP_TABLE_BINDING: u32 = 24;

/// The bind-group slot the split-sum `DFG` table is fetched through — how much
/// of the light arriving at a GGX lobe that lobe hands back.
///
/// No mirror is needed in `mesh_cluster.slang`: that module adds only buffers
/// after the shared prefix. The fragment shader's `specular_dfg` remains at
/// native texture 3, following `ambient_occlusion` at texture 2.
///
/// **An image rather than a storage buffer, and that is forced.** The table is
/// 4096 pairs and a buffer would carry it exactly; but the raster path's layout
/// is at the WebGPU storage-buffer ceiling in its *vertex* stage, and Slang's
/// Metal backend materialises every global into every entry point — so a row
/// bound to the fragment stage alone would be a global the vertex stage names
/// and nothing fills. See [`crcbl_hal::check_portable_storage_buffers`] and
/// binding 7's `geometry` visibility.
const SPECULAR_DFG_BINDING: u32 = 25;

/// The bind-group slot §2's normal page is sampled through.
///
/// **Appended past [`SPECULAR_DFG_BINDING`], never inserted**, for
/// [`PROBE_TABLE_BINDING`]'s reason exactly: `crcbl-mtl` gives a resource the
/// next index in its Metal argument table by counting the same-table entries of
/// this layout, and Slang numbers a stage's arguments by declaration order, so
/// the two agree only while both ascend. No mirror is needed in
/// `mesh_cluster.slang`, which adds only buffers after the shared prefix.
///
/// **No sampler of its own.** The page is read through
/// [`PAGE_SAMPLER_BINDING`]'s sampler, the same trilinear anisotropic one the
/// base-colour page uses, because it is sampled at the same UV over an image of
/// the same extent. A second sampler would be a second layout entry, a second
/// index in Metal's sampler argument table, and a second thing
/// [`ForwardRenderer::set_anisotropy`] has to rebuild — for a filter that would
/// be identical.
const NORMAL_PAGE_BINDING: u32 = 26;

/// The bind-group slot topic 44's rung 5 reads its linearly
/// transformed cosine table through.
///
/// **Appended past [`NORMAL_PAGE_BINDING`], never inserted**, for that
/// constant's reason exactly: `crcbl-mtl` gives a resource the next index in its
/// Metal argument table by counting the same-table entries of this layout, and
/// Slang numbers a stage's arguments by declaration order, so the two agree only
/// while both ascend. `mesh_cluster.slang` adds only buffers after this texture, so it
/// needs no mirror there and no index anything already owns moves.
///
/// **No sampler**, like the table two rows below it: four `Load`s and a bilinear
/// blend written out in the shader, because a hardware filter's weights are
/// fixed-function arithmetic four rasterisers compute independently and these
/// goldens are compared across all four.
const LTC_TABLE_BINDING: u32 = 27;

/// The bind-group slot topic 45's contact-shadow channel is
/// read through.
///
/// **Appended past [`LTC_TABLE_BINDING`], never inserted**, for that constant's
/// reason exactly: `crcbl-mtl` gives a resource the next index in its Metal
/// argument table by counting the same-table entries of this layout, and Slang
/// numbers a stage's arguments by declaration order, so the two agree only while
/// both ascend. `mesh_cluster.slang` adds only buffers after this texture, so it needs
/// no mirror there and no index anything already owns moves.
///
/// **No sampler**, like the occlusion channel: `mesh.slang`'s `contact_at` is a
/// clamped `Load` at `SV_Position.xy`, and the channel is exactly the size of
/// the frame on every pass that computed one.
const CONTACT_SHADOW_BINDING: u32 = 28;

/// The bind-group slot the irradiance probes' per-probe
/// visibility maps are read through: one `Rg32Float` layer per probe.
///
/// **Appended past [`CONTACT_SHADOW_BINDING`], never inserted**, for that
/// constant's reason exactly: `crcbl-mtl` gives a resource the next index in its
/// Metal argument table by counting the same-table entries of this layout, and
/// Slang numbers a stage's arguments by declaration order, so the two agree only
/// while both ascend. `mesh_cluster.slang` adds only buffers after this texture, so it
/// needs no mirror there and no index anything already owns moves —
/// `msl/mesh.metal` puts it at `texture(7)`, the next free index of that table.
///
/// **A texture rather than a storage buffer, and that is forced**: the raster
/// path's vertex stage is already at every storage buffer a WebGPU device
/// guarantees, which is the same reason [`SPECULAR_DFG_BINDING`] is an image.
///
/// **No sampler**, like the occlusion channel and both cooked tables:
/// `mesh.slang`'s `probe_moments` is four clamped `Load`s and a blend written
/// out, because a hardware filter's weights are fixed-function arithmetic four
/// rasterisers compute independently — and because `Rg32Float` is not a
/// filterable format on WebGPU without an optional feature.
const PROBE_VISIBILITY_BINDING: u32 = 29;

/// The bind-group slot topic 43 §2's packed
/// **metallic-roughness-occlusion** page is sampled through.
///
/// **Appended past [`PROBE_VISIBILITY_BINDING`], never inserted**, for
/// [`NORMAL_PAGE_BINDING`]'s reason exactly: `crcbl-mtl` gives a resource the
/// next index in its Metal argument table by counting the same-table entries of
/// this layout, and Slang numbers a stage's arguments by declaration order, so
/// the two agree only while both ascend. No mirror is needed in
/// `mesh_cluster.slang`, which adds only buffers after the shared prefix.
///
/// **No sampler of its own**, for [`NORMAL_PAGE_BINDING`]'s reason: the page is
/// read at the same UV over an image of the same shape as the base-colour one,
/// so it goes through [`PAGE_SAMPLER_BINDING`]'s sampler and adds no entry to
/// Metal's sampler argument table.
const MRO_PAGE_BINDING: u32 = 30;

/// The bind-group slot topic 43 §2's **emissive**
/// page is sampled through.
///
/// **Appended past [`MRO_PAGE_BINDING`], never inserted**, for that constant's
/// reason exactly, and it shares [`PAGE_SAMPLER_BINDING`]'s sampler on the same
/// terms. `mesh_cluster.slang` adds only buffers after these textures, so it needs no
/// mirror there and no index anything already owns moves.
const EMISSIVE_PAGE_BINDING: u32 = 31;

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

/// A pipeline and its [`CullMode::None`] twin: the two objects a pass binds to
/// draw single-sided and double-sided buckets of one frame.
///
/// **A pipeline rather than a per-draw state, because no backend seam exposes
/// dynamic cull mode** — and `crcbl_hal::CommandEncoder::set_stencil_reference`
/// is the precedent for why one would not be added: a raster state a recorded
/// stream carried per draw is a state every backend has to be able to change
/// between two indirect calls, and the portable answer to "this draw rasterises
/// differently" is a second pipeline. Which draws take which is
/// [`ForwardRenderer::sided_partitions`].
///
/// Four passes need the pair — the colour pass, the two depth-only ones and the
/// reflective shadow map — so it is a type rather than eight fields.
///
/// **The twin exists only where the scene can draw with it.** A bucket table is
/// fixed at build, from the modes the description's materials carry (see
/// [`ForwardRenderer::bucket_modes`]), and nothing adds a material afterwards;
/// so `build` knows then whether any bucket will ever be double-sided, and
/// compiles the twin for that scene alone. Each twin is a cold compile as long
/// as the pipeline it twins.
///
/// [`ForwardRenderer::partitions`] is what makes an unbuilt twin unbindable:
/// it takes each pipeline as an [`Option`], so there is no handle to record
/// for one that was never compiled, and a partition with draws in it and no
/// pipeline is a panic rather than a bind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SidedPipelines {
    /// [`CullMode::Back`]: every bucket whose material is single-sided, which is
    /// every bucket of every scene that does not use `doubleSided`.
    single: GraphicsPipelineHandle,
    /// [`CullMode::None`]: the buckets whose material carries
    /// [`GpuMaterial::DOUBLE_SIDED`](mesh::GpuMaterial::DOUBLE_SIDED), and
    /// [`None`] for a scene with no such bucket.
    double: Option<GraphicsPipelineHandle>,
}

impl SidedPipelines {
    /// Both halves, single-sided first, for a pass to hand
    /// [`ForwardRenderer::partitions`] — keyed by the
    /// [`DOUBLE_SIDED`](mesh::GpuMaterial::DOUBLE_SIDED) bit.
    fn by_side(self) -> [(u32, Option<GraphicsPipelineHandle>); 2] {
        [
            (0, Some(self.single)),
            (mesh::GpuMaterial::DOUBLE_SIDED, self.double),
        ]
    }

    /// Every pipeline this holds, for a release.
    fn handles(self) -> impl Iterator<Item = GraphicsPipelineHandle> {
        std::iter::once(self.single).chain(self.double)
    }
}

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

/// How many culls the shadow atlas needs: one per cascade and **one per shadowed
/// light**, whatever kind of light it is.
///
/// Topic 18's fourth decision, as a number. A point light's six faces share the
/// light's sphere — which is what a cull tests against — so they share one
/// [`DrawGen`] and its visible set, and the six draws differ in a matrix and a
/// viewport. Six generators per light would be six copies of
/// [`TileBuffers::group_state`], which is where the cost of one is written down.
const SHADOW_CULLS: usize = shadow::CASCADES + shadow::LIGHT_SLOTS;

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
const SHADOW_VIEWS: usize = shadow::CASCADES + shadow::LIGHT_SLOTS * shadow::POINT_FACES;

/// Cascade 0's view, which is the one the irradiance probes'
/// reflective shadow map is drawn through.
///
/// **A cascade is its own view index**, which is what `add_shadow_pass`'s view
/// list pushes; [`shadow_view`] numbers a *light slot's* faces and starts past
/// [`shadow::CASCADES`], so it is not the function to reach for here.
const CASCADE_ZERO_VIEW: usize = 0;

const _: () = assert!(
    CASCADE_ZERO_VIEW < shadow::CASCADES,
    "cascade 0's view has to be one of the cascades' own, not a light slot's"
);

/// Which view is face `face` of light slot `slot`.
const fn shadow_view(slot: usize, face: usize) -> usize {
    shadow::CASCADES + slot * shadow::POINT_FACES + face
}

/// Which cull light slot `slot` draws from.
const fn shadow_cull(slot: usize) -> usize {
    shadow::CASCADES + slot
}

/// One punctual shadow face this frame draws into the punctual reflective
/// shadow map, and everything both halves of the updater need of it.
///
/// The irradiance probes' punctual producer. It carries no
/// matrix and no visible set: a face's transform is already in the uniform block
/// [`ForwardRenderer::shadow_groups`] binds, and its draws are the ones its
/// slot's cull generated for the atlas — which is what makes this rung cost no
/// second cull and no second matrix.
#[derive(Clone, Copy, Debug)]
struct PunctualFace {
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
    producer: PunctualProducer,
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

/// What a partly-built [`ForwardRenderer`] has to give back.
///
/// `new` creates a dozen objects with `?` between them, and the seam's
/// `destroy_*` is explicit — so a failure half way through used to leak
/// everything created before it. The recorder's leak assertions cover the happy
/// path; this covers the other one.
#[derive(Debug, Default)]
struct Rollback {
    buffers: Vec<BufferHandle>,
    bind_groups: Vec<BindGroupHandle>,
    bind_group_layouts: Vec<BindGroupLayoutHandle>,
    pipeline_layouts: Vec<PipelineLayoutHandle>,
    pipelines: Vec<GraphicsPipelineHandle>,
    samplers: Vec<SamplerHandle>,
    /// The shadow atlas and its placeholder, which are created here rather than
    /// uploaded — so unlike [`Rollback::textures`] they are a plain handle each,
    /// with their views beside them.
    images: Vec<ImageHandle>,
    image_views: Vec<ImageViewHandle>,
    /// Uploaded images, which own a view each and so cannot be rolled back as
    /// one list of handles.
    textures: Vec<UploadedTexture>,
    /// The geometry pool, which owns two buffers, a semaphore and anything
    /// still staged — so it cannot be rolled back as a list of handles.
    pool: Option<MeshPool>,
    /// The instance pool, which owns one buffer per frame in flight.
    instances: Option<InstancePool>,
    /// The material table, which owns one buffer.
    materials: Option<MaterialTable>,
    /// The irradiance probe table, which owns one buffer.
    probes: Option<ProbeTable>,
    /// The irradiance probes' updater, which owns one pipeline,
    /// one layout and a ring of blocks — and only exists for a scene whose
    /// volume asked to be updated.
    probe_gather: Option<ProbeGather>,
    /// A view's cull and draw-argument passes, while [`View::build`] — which
    /// keeps a rollback of this type of its own — is still building the rest of
    /// that view. Only a view's rollback holds this one; the renderer's keeps
    /// its shadow culls' in [`shadow_draws`](Self::shadow_draws). They
    /// own a ring of buffers and dispatch
    /// [`draw_pipelines`](Self::draw_pipelines), and clean themselves up on
    /// their own failure path, so this only carries one that was built.
    draws: Option<DrawGen>,
    /// One more of the same per shadow-atlas tile — a `Vec` rather than an
    /// `Option`, because a failure part way through the tiles has to release the
    /// ones already built.
    shadow_draws: Vec<DrawGen>,
    /// The draw-generation pipelines every generator shares, released after
    /// all of them — see [`ForwardRenderer::draw_pipelines`].
    draw_pipelines: Option<Arc<DrawGenPipelines>>,
    /// The cluster buffers, which own three buffers and are built on the
    /// mesh-shader path alone.
    clusters: Option<ClusterPool>,
    /// Topic 18's light list and froxel grid, which own a pipeline and a ring of
    /// three buffers — and which clean themselves up on their own failure path,
    /// so this only carries one that was built.
    lights: Option<LightGrid>,
    /// Topic 03 §3.3's farthest-depth pyramid,
    /// which owns one pipeline, one layout and — once a frame culled — a chain
    /// of level images.
    occlusion_pyramid: Option<OcclusionPyramid>,
    /// Topic 47's reflection march, which owns one
    /// pipeline, one layout and a ring of blocks.
    ssr: Option<Ssr>,
    /// The march's layouts and pipelines while nothing else owns them — see
    /// [`SsrPipelines`]. In the renderer's rollback, from the mesh batch that
    /// compiled them until [`View::build`] takes them; in a view's, from
    /// [`View::build`]'s start — the set came from that batch or from
    /// [`ViewPipelines::new`] — until [`Ssr::new`] takes it.
    ssr_pipelines: Option<SsrPipelines>,
    /// The froxel volume, which owns three
    /// pipelines, two layouts and two rings of buffers.
    volumetric: Option<Volumetric>,
    /// The volume's layouts and pipelines, on [`Rollback::ssr_pipelines`]'
    /// terms.
    volumetric_pipelines: Option<VolumetricPipelines>,
    /// Topic 43 §6's auto-exposure, which owns three
    /// pipelines, one layout and three rings of buffers.
    exposure: Option<Exposure>,
    /// The background pass, which owns one pipeline, one layout and a ring of
    /// blocks and groups.
    sky_pass: Option<SkyPass>,
    /// The camera, once [`View::build`] has made it whole — released as one,
    /// by [`View::destroy`].
    primary: Option<View>,
}

impl Rollback {
    /// Releases everything, in the same dependency order as
    /// [`ForwardRenderer::destroy`].
    fn run(self, device: &dyn Device) {
        if let Some(view) = self.primary {
            view.destroy(device);
        }
        for texture in self.textures {
            texture.destroy(device);
        }
        for handle in self.samplers {
            device.destroy_sampler(handle);
        }
        for handle in self.image_views {
            device.destroy_image_view(handle);
        }
        for handle in self.images {
            device.destroy_image(handle);
        }
        for handle in self.pipelines {
            device.destroy_graphics_pipeline(handle);
        }
        for handle in self.pipeline_layouts {
            device.destroy_pipeline_layout(handle);
        }
        for handle in self.bind_groups {
            device.destroy_bind_group(handle);
        }
        for handle in self.bind_group_layouts {
            device.destroy_bind_group_layout(handle);
        }
        for handle in self.buffers {
            device.destroy_buffer(handle);
        }
        if let Some(clusters) = self.clusters {
            clusters.destroy(device);
        }
        for draws in self.shadow_draws {
            draws.destroy(device);
        }
        if let Some(lights) = self.lights {
            lights.destroy(device);
        }
        if let Some(sky_pass) = self.sky_pass {
            sky_pass.destroy(device);
        }
        if let Some(exposure) = self.exposure {
            exposure.destroy(device);
        }
        if let Some(volumetric) = self.volumetric {
            volumetric.destroy(device);
        }
        if let Some(pipelines) = self.volumetric_pipelines {
            pipelines.destroy(device);
        }
        if let Some(ssr) = self.ssr {
            ssr.destroy(device);
        }
        if let Some(pipelines) = self.ssr_pipelines {
            pipelines.destroy(device);
        }
        if let Some(occlusion_pyramid) = self.occlusion_pyramid {
            occlusion_pyramid.destroy(device);
        }
        if let Some(draws) = self.draws {
            draws.destroy(device);
        }
        // After every generator — the camera's above and each shadow cull's —
        // although the reference count would hold it until the last of them
        // anyway.
        if let Some(pipelines) = self.draw_pipelines {
            DrawGenPipelines::release(pipelines, device);
        }
        // Before the table, because its bind groups name that table's rows.
        if let Some(gather) = self.probe_gather {
            gather.destroy(device);
        }
        if let Some(table) = self.probes {
            table.destroy(device);
        }
        if let Some(table) = self.materials {
            table.destroy(device);
        }
        if let Some(pool) = self.instances {
            pool.destroy(device);
        }
        if let Some(pool) = self.pool {
            pool.destroy(device);
        }
    }
}

/// What every bind group of the mesh layout names identically.
///
/// Split from [`MeshGroup`] rather than folded into it because the split *is*
/// the claim: a resource here cannot differ between the colour pass's group and
/// a cascade's, and one there must be looked at.
struct SharedBindings<'a> {
    vertices: BufferHandle,
    draw_constants: BufferHandle,
    mesh_table: BufferHandle,
    materials: BufferHandle,
    /// Bindings [`BASE_COLOR_PAGE_BINDING`], [`NORMAL_PAGE_BINDING`],
    /// [`MRO_PAGE_BINDING`] and [`EMISSIVE_PAGE_BINDING`] — the four material
    /// pages, every one read through the sampler at [`PAGE_SAMPLER_BINDING`]
    /// beside them — as this frame slot names them, which is what
    /// [`ForwardRenderer::adopt_pages`] moves one slot at a time.
    pages: PageBindings,
    /// `Some` on [`GeometryPath::MeshShader`] and on no other path, which is
    /// what decides whether the mesh-only bindings exist at all.
    clusters: Option<&'a ClusterPool>,
    shadow_sampler: SamplerHandle,
    /// Bindings [`LIGHT_LIST_BINDING`] and [`LIGHT_GRID_BINDING`], this frame's
    /// slots of the light ring.
    ///
    /// Shared rather than per-group, unlike the instance array beside them, and
    /// that is the claim: **a cascade shades nothing**, so it reads the same
    /// list and the same grid the colour pass does — the depth-only pipeline
    /// simply never looks. Two buffers per pass would be two clustering
    /// dispatches for one camera.
    lights: BufferHandle,
    light_grid: BufferHandle,
    /// Binding [`PROBE_TABLE_BINDING`], **this frame's slot** of the irradiance
    /// grid's ring.
    ///
    /// Shared across the *groups of one frame* rather than across frames, which
    /// is the light list's arrangement exactly: a cascade shades nothing, so it
    /// reads the same rows the colour pass does and the depth-only pipeline
    /// simply never looks. What it is not is shared across the ring — see
    /// [`crate::probe`] for why the table is per-frame at all.
    probes: BufferHandle,
    /// Binding [`LEVEL_GROUP_TABLE_BINDING`], `DrawGen`'s packed table buffer.
    ///
    /// Shared rather than per-group for the probe grid's reason exactly: the
    /// regions are written when a mesh becomes resident and never per frame, so
    /// a cascade and the colour pass read the same words. What varies between
    /// them is the *budget* the mesh stage projects against, and that rides in
    /// each pass's own frame block.
    tables: BufferHandle,
    /// Binding [`SPECULAR_DFG_BINDING`], the split-sum `DFG` pair — see
    /// [`ForwardRenderer::specular_dfg`].
    ///
    /// Shared rather than per-group for the probe grid's reason and more
    /// strongly: it is cooked into the binary, uploaded once at build and
    /// identical for every view this engine will ever draw. A cascade names it
    /// and never looks.
    specular_dfg: ImageViewHandle,
    /// Binding [`LTC_TABLE_BINDING`], the area lights' fit — see
    /// [`ForwardRenderer::ltc_table`]. Shared for the table above it's reason.
    ltc_table: ImageViewHandle,
}

/// The half of a mesh-layout bind group that differs between the colour pass and
/// each shadow cascade.
///
/// One description for both, so the two cannot drift: a cascade's group is the
/// colour pass's with six resources swapped, and swapping the wrong five of them
/// is a shadow map rendered from the camera — which looks like a shadow map.
struct MeshGroup {
    /// Binding 0. The colour pass's frame block, or a cascade's copy whose
    /// `view_proj` is that cascade's matrix.
    uniforms: BufferHandle,
    /// Binding 2. This frame's slot of the instance ring.
    instances: BufferHandle,
    /// Binding 5. Whose survivors this group draws.
    runs: BufferHandle,
    /// Binding 12, on the mesh path: the same survivors' indirect arguments,
    /// read as data.
    args: BufferHandle,
    /// Binding 13, where there is an amplification stage: the frustum it culls
    /// clusters against.
    cull_params: BufferHandle,
    /// Binding 14, likewise: what it counts survivors into.
    cull_stats: BufferHandle,
    /// Binding 18, likewise: the cut the descent chose, one word per resident
    /// cluster. `None` exactly where there is no amplification stage, which is
    /// where the layout has no CLUSTER_SELECTION_BINDING either.
    ///
    /// **A buffer per pass**, not one shared: the colour pass is recorded last,
    /// so a cascade writing the camera's would leave nothing of its own to read.
    /// See [`ForwardRenderer::shadow_selection`].
    cluster_selection: Option<BufferHandle>,
    /// Binding 19, likewise: topic 25's hysteresis state, which the
    /// draw-argument pass wrote this frame and this one only reads.
    ///
    /// **A buffer per pass** as well, because the colour pass and a cascade
    /// judge the same groups under different budgets — see
    /// [`TileBuffers::group_state`].
    group_state: Option<BufferHandle>,
    /// Binding [`SHADOW_ATLAS_BINDING`]. The atlas for the pass that reads it,
    /// and the placeholder for the pass that writes it — see
    /// [`ForwardRenderer::shadow_placeholder`], which is where that is argued.
    shadow_map: ImageViewHandle,
    /// Binding [`AMBIENT_OCCLUSION_BINDING`]. The blurred occlusion channel for
    /// a forward pass that computed one, and the white placeholder everywhere
    /// else — see [`ForwardRenderer::ambient_occlusion_placeholder`].
    ///
    /// **Every group built at `build` names the placeholder**, including the
    /// camera's: the occlusion image may be a graph transient whose view exists
    /// only at execute time, so the camera's group is rebuilt against whatever
    /// the frame bound inside the forward pass and cached — the shape
    /// [`View::tonemap_groups`] already has.
    ambient_occlusion: ImageViewHandle,
    /// Binding [`CONTACT_SHADOW_BINDING`]. The contact-shadow channel for a
    /// forward pass that marched one, and the white placeholder everywhere else
    /// — see [`ForwardRenderer::contact_shadow_placeholder`].
    ///
    /// [`MeshGroup::ambient_occlusion`]'s terms exactly, including that every
    /// group built at `build` names the placeholder.
    contact_shadow: ImageViewHandle,
    /// Binding [`PROBE_VISIBILITY_BINDING`]. The captured per-probe visibility
    /// maps for the camera's pass, and the one-texel placeholder everywhere
    /// else — see [`ForwardRenderer::probe_visibility_placeholder`].
    ///
    /// [`MeshGroup::ambient_occlusion`]'s terms, with one difference: the image
    /// is not a graph transient but an ordinary uploaded texture, so what makes
    /// this a per-frame swap is the console switch and whether a capture has
    /// happened yet — neither of which is known at `build`.
    probe_visibility: ImageViewHandle,
}

impl MeshGroup {
    fn entries(&self, shared: &SharedBindings<'_>) -> Vec<BindGroupEntry> {
        let mut entries = vec![
            BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::whole_buffer(self.uniforms),
            },
            BindGroupEntry {
                binding: 1,
                array_index: 0,
                resource: BindingResource::whole_buffer(shared.vertices),
            },
            BindGroupEntry {
                binding: 2,
                array_index: 0,
                // **This frame's slot of the instance ring, not a shared
                // buffer.** Binding one buffer here for every group would undo
                // the ring and reintroduce the cross-submission
                // read-after-write hazard it exists to prevent.
                resource: BindingResource::whole_buffer(self.instances),
            },
            BindGroupEntry {
                binding: 3,
                array_index: 0,
                // **One block, not the whole buffer.** The binding is dynamic,
                // so the bind's offset is added on top of this one and both
                // Vulkan and WebGPU require `offset + dynamic + size` to stay
                // inside the buffer — bound whole, the very first non-zero
                // dynamic offset would be out of range.
                resource: BindingResource::Buffer {
                    buffer: shared.draw_constants,
                    offset: 0,
                    size: DRAW_CONSTANTS_BLOCK,
                },
            },
            BindGroupEntry {
                binding: 4,
                array_index: 0,
                // The same table in every group, unlike the instance array
                // above it: the pool writes an entry when a mesh is uploaded or
                // freed, neither of which happens between frames here.
                resource: BindingResource::whole_buffer(shared.mesh_table),
            },
            BindGroupEntry {
                binding: 5,
                array_index: 0,
                // Whose cull this group draws from. This is the binding a
                // cascade's group differs in most consequentially: it is what
                // makes the shadow pass draw what the *light* can see rather
                // than what the camera can.
                resource: BindingResource::whole_buffer(self.runs),
            },
            BindGroupEntry {
                binding: 6,
                array_index: 0,
                resource: BindingResource::whole_buffer(shared.materials),
            },
            BindGroupEntry {
                binding: BASE_COLOR_PAGE_BINDING,
                array_index: 0,
                // **One entry, `array_index: 0`**, because the page is one
                // image and the layer is chosen in the shader. A bindless array
                // would be one entry per texture at ascending array indices,
                // which is the write path `BindGroupEntry`'s own docs describe
                // and the one this pass does not take.
                resource: BindingResource::ImageView(
                    shared.pages.views[PageKind::BaseColor.index()],
                ),
            },
            BindGroupEntry {
                binding: PAGE_SAMPLER_BINDING,
                array_index: 0,
                resource: BindingResource::Sampler(shared.pages.sampler),
            },
        ];
        if let Some(clusters) = shared.clusters {
            entries.extend([
                BindGroupEntry {
                    binding: CLUSTERS_BINDING,
                    array_index: 0,
                    // The same three buffers in every group, on the mesh table's
                    // terms: clusters are written when the pool is built and
                    // never again.
                    resource: BindingResource::whole_buffer(clusters.clusters()),
                },
                BindGroupEntry {
                    binding: CLUSTER_VERTICES_BINDING,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(clusters.vertices()),
                },
                BindGroupEntry {
                    binding: CLUSTER_CORNERS_BINDING,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(clusters.corners()),
                },
                BindGroupEntry {
                    binding: CLUSTER_DRAW_ARGS_BINDING,
                    array_index: 0,
                    // **Arguments read as data.** The mesh path records no
                    // indirect draw at all; what it wants out of this buffer is
                    // the one word only the GPU knows — how many instances
                    // survived into each bucket.
                    resource: BindingResource::whole_buffer(self.args),
                },
            ]);
        }
        // Both mesh entry points retain these native buffer arguments even
        // when no amplification stage reads them.
        if shared.clusters.is_some() {
            entries.extend([
                BindGroupEntry {
                    binding: CLUSTER_CULL_BINDING,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(self.cull_params),
                },
                BindGroupEntry {
                    binding: CLUSTER_CULL_STATS_BINDING,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(self.cull_stats),
                },
            ]);
        }
        entries.push(BindGroupEntry {
            binding: SHADOW_ATLAS_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(self.shadow_map),
        });
        entries.push(BindGroupEntry {
            binding: SHADOW_SAMPLER_BINDING,
            array_index: 0,
            resource: BindingResource::Sampler(shared.shadow_sampler),
        });
        // Mesh-only buffers are sorted after the common fragment prefix below.
        if let Some(clusters) = shared.clusters {
            entries.push(BindGroupEntry {
                binding: CLUSTER_SELECT_BINDING,
                array_index: 0,
                // Bound with the geometry rather than with the cull, because
                // `vertex_base` *is* geometry: it is which level of a DAG a
                // cluster's vertices live in, and both mesh entry points resolve
                // a vertex through it.
                resource: BindingResource::whole_buffer(clusters.selection()),
            });
        }
        if let Some(selection) = self.cluster_selection {
            entries.push(BindGroupEntry {
                binding: CLUSTER_SELECTION_BINDING,
                array_index: 0,
                resource: BindingResource::whole_buffer(selection),
            });
        }
        if let Some(state) = self.group_state {
            entries.push(BindGroupEntry {
                binding: CLUSTER_GROUP_STATE_BINDING,
                array_index: 0,
                resource: BindingResource::whole_buffer(state),
            });
        }
        // Topic 18's pair, on every path and in every group — see the layout,
        // which has no configuration that omits them either.
        entries.push(BindGroupEntry {
            binding: LIGHT_LIST_BINDING,
            array_index: 0,
            resource: BindingResource::whole_buffer(shared.lights),
        });
        entries.push(BindGroupEntry {
            binding: LIGHT_GRID_BINDING,
            array_index: 0,
            resource: BindingResource::whole_buffer(shared.light_grid),
        });
        // Shared fragment textures and probes retain their raster bindings.
        entries.push(BindGroupEntry {
            binding: AMBIENT_OCCLUSION_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(self.ambient_occlusion),
        });
        // And the irradiance grid past it — see [`PROBE_TABLE_BINDING`].
        entries.push(BindGroupEntry {
            binding: PROBE_TABLE_BINDING,
            array_index: 0,
            resource: BindingResource::whole_buffer(shared.probes),
        });
        // Group records are present on both mesh paths, matching the layout.
        if shared.clusters.is_some() {
            entries.push(BindGroupEntry {
                binding: LEVEL_GROUP_TABLE_BINDING,
                array_index: 0,
                resource: BindingResource::whole_buffer(shared.tables),
            });
        }
        // The DFG texture is read by the fragment stage of every path.
        entries.push(BindGroupEntry {
            binding: SPECULAR_DFG_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(shared.specular_dfg),
        });
        // And §2's normal page above that, on the same ascending terms — see
        // [`NORMAL_PAGE_BINDING`]. Unconditional and `array_index: 0` for
        // binding 7's reason: one image, and the layer is chosen in the shader.
        entries.push(BindGroupEntry {
            binding: NORMAL_PAGE_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(shared.pages.views[PageKind::Normal.index()]),
        });
        // And the area lights' table above that, on the same ascending terms —
        // see [`LTC_TABLE_BINDING`].
        entries.push(BindGroupEntry {
            binding: LTC_TABLE_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(shared.ltc_table),
        });
        // And the contact-shadow channel above that, last of the set and on the
        // same ascending terms — see [`CONTACT_SHADOW_BINDING`].
        entries.push(BindGroupEntry {
            binding: CONTACT_SHADOW_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(self.contact_shadow),
        });
        // And the probe visibility maps above that, on the same ascending terms
        // — see [`PROBE_VISIBILITY_BINDING`].
        entries.push(BindGroupEntry {
            binding: PROBE_VISIBILITY_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(self.probe_visibility),
        });
        // And §2's other two pages above that, last of the set and on the same
        // ascending terms — see [`MRO_PAGE_BINDING`] and
        // [`EMISSIVE_PAGE_BINDING`]. Unconditional and `array_index: 0` for the
        // normal page's reason: one image apiece, and the layer is chosen in
        // the shader.
        entries.push(BindGroupEntry {
            binding: MRO_PAGE_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(
                shared.pages.views[PageKind::MetallicRoughnessOcclusion.index()],
            ),
        });
        entries.push(BindGroupEntry {
            binding: EMISSIVE_PAGE_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(shared.pages.views[PageKind::Emissive.index()]),
        });
        entries.sort_by_key(|entry| entry.binding);
        entries
    }
}

/// The two `ArrayPages` images every group of the mesh layout names, as the
/// graph knows them.
///
/// One value rather than two arguments because the two travel together
/// everywhere: every pass that declares one declares the other, and a pass
/// handed them the wrong way round would order a caller's copy into the wrong
/// image — which is a barrier bug, and therefore one that reproduces on one
/// backend and not the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MaterialPages {
    /// §3.2's base-colour page — [`ForwardRenderer::base_color_page_import`].
    base_color: ImageId,
    /// §2's normal page — [`ForwardRenderer::normal_page_import`].
    normal: ImageId,
    /// §2's metallic-roughness-occlusion page —
    /// [`ForwardRenderer::mro_page_import`].
    mro: ImageId,
    /// §2's emissive page — [`ForwardRenderer::emissive_page_import`].
    emissive: ImageId,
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
struct ShadowReads {
    /// The occlusion placeholder every cascade's group stands the real channel
    /// in for — [`ForwardRenderer::ambient_occlusion_placeholder`].
    occlusion_placeholder: ImageId,
    /// §3.2's and §2's pages, which the cascades name and never sample.
    pages: MaterialPages,
    /// The skinned vertex region, where a frame has one — the cascades pull the
    /// same geometry the colour pass does.
    skinned: Option<BufferId>,
    /// This frame's slot of the probe ring — see [`crate::probe`].
    probes: BufferId,
}

/// What the mesh pass's bind-group layout is called.
///
/// Named rather than written twice because a test asserts on it: the layout's
/// *binding numbers* are what `crcbl-mtl` turns into Metal argument-table
/// indices by counting, so `the_mesh_layout_declares_the_same_bindings_with_and_without_a_task_stage`
/// has to find this one layout among the recorder's.
const MESH_LAYOUT_LABEL: &str = "mesh frame";

/// Imports a buffer a pass both reads and writes, carried from one frame on
/// its slot to the next: it arrives in the state the previous frame that used
/// the slot left it in, and that is the state it is declared to leave in.
///
/// A record of the cut or a statistics sink, which a pass writes and the next
/// frame on the same slot writes again — a barrier naming `Undefined` as its
/// source would carry no source scope and order this frame's write against
/// nothing.
fn import_read_write(graph: &mut RenderGraph<'_>, label: &str, buffer: BufferHandle) -> BufferId {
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
fn read_draw_sources<'g, 'a>(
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
        // Topic 25's hysteresis state is read here and written by
        // the draw-argument pass a moment ago. Declaring it is what orders the
        // two — and what puts it back into `ShaderReadWrite` at the end of the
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

/// What one [`MeshDesc`](crate::scene::MeshDesc) became once it was resident.
///
/// One of these per description mesh, in description order — so a mesh's index
/// here is its index there, which is what lets the bucket table, the level
/// tables and the cluster pool all be filled in by walking one list.
struct ResidentMesh {
    /// This mesh's table ids, finest first: one entry for a flat mesh, one per
    /// level for a DAG. Never empty.
    ///
    /// Every level is its own vertex range and so its own table entry. Level 0's
    /// id is the one the *instance* carries and the one the cull pass reads a
    /// bounding box out of; the coarser ones are named by the bucket table on a
    /// path that takes a uniform cut, and by nothing at all on the mesh path,
    /// where a cluster reaches its own level through
    /// [`vertex_bases`](Self::vertex_bases) instead.
    levels: Vec<u32>,
    /// Per level, how far that level's vertices start past level 0's — so a flat
    /// mesh's single entry is zero.
    ///
    /// What [`crcbl_shaders::cluster_select::ClusterSelect::vertex_base`] holds,
    /// and the whole of what makes a DAG drawable from one instance: the mesh
    /// stage adds this to the instance's own `base_vertex`, so a cut spanning
    /// three levels reads three different vertex ranges out of one pool.
    vertex_bases: Vec<u32>,
    /// Level 0's pool handle, for a mesh that can be **skinned** — and [`None`]
    /// for a [`Geometry::Dag`].
    ///
    /// A DAG is refused because its coarser levels are separate vertex runs no
    /// skinning dispatch writes: an instance drawn out of a skinned region
    /// resolves every level through [`vertex_bases`](Self::vertex_bases) added
    /// to the region's base, which for anything but level 0 is memory the
    /// dispatch never touched.
    skinnable: Option<MeshHandle>,
}

impl ResidentMesh {
    /// The table id an instance of this mesh carries: **level 0's**, whatever
    /// the geometry path, because it is the entry `cull.slang` reads a bounding
    /// box out of and the coarser levels approximate the same surface inside the
    /// same box.
    fn id(&self) -> u32 {
        self.levels[0]
    }
}

/// One skinned object the renderer re-points every frame: the instance, and the
/// base vertex it draws out of under each parity.
///
/// The bases are copied out of the [`SkinnedMesh`] rather than borrowed from it,
/// so placing an object does not tie the renderer's lifetime to the caller's
/// reservation — the renderer never needs the region again, only the two
/// numbers.
#[derive(Clone, Copy, Debug)]
struct SkinnedInstance {
    handle: InstanceHandle,
    /// Indexed by parity, in [`crate::skinning::SkinnedRegion::base`]'s
    /// indexing — so the half a frame of parity `p` draws out of is
    /// `bases[p & 1]` and the half the frame before it filled is
    /// `bases[(p ^ 1) & 1]`, which is
    /// [`SkinnedRegion::previous_base`](crate::skinning::SkinnedRegion::previous_base)'s
    /// answer for the same `p`.
    bases: [u32; 2],
    /// Whether a frame has already pointed this entry at a half of the region
    /// it now names.
    ///
    /// **What makes the previous base meaningful.** The half a frame did not
    /// write holds whatever its reservation came with until a dispatch fills
    /// it, so an object's first frame out of a region has no previous
    /// deformation to point at — naming that half would give it a motion vector
    /// against undefined vertices. Such an entry is put at rest instead, which
    /// is the rule [`InstancePool::insert`](crate::instance_pool::InstancePool::insert)
    /// applies to `previous_transform` for the same reason: a spawn did not
    /// travel from anywhere.
    ///
    /// **Cleared again by a frame whose skinning cull skipped its region**,
    /// whose halves then hold poses from before the skip — see
    /// [`ForwardRenderer::cull_skinned_regions`]. So an object coming back
    /// into view is at rest for one frame, exactly as a fresh one is.
    pointed: bool,
}

/// [`SkinnedInstanceDesc::bounds`] as the record carries it: the
/// [`OWNS_BOUNDS`](mesh::GpuInstance::OWNS_BOUNDS) bit and the box's two
/// corners, or no bit and a zeroed box the culls do not read.
///
/// # Errors
///
/// [`InstancePoolError::InvalidBounds`] for a box with a non-finite corner or
/// with `min` past `max` on any axis — see [`SkinnedInstanceDesc::bounds`].
fn bounds_fields(bounds: Option<Aabb>) -> Result<(u32, [f32; 3], [f32; 3]), InstancePoolError> {
    let Some(bounds) = bounds else {
        return Ok((0, [0.0; 3], [0.0; 3]));
    };
    // `min <= max` is false for a NaN lane as well as for an inverted one, and
    // `is_finite` is what refuses an infinity, which orders but cannot be
    // carried through a transform without becoming one.
    if !(bounds.min.is_finite() && bounds.max.is_finite() && bounds.min.cmple(bounds.max).all()) {
        return Err(InstancePoolError::InvalidBounds {
            min: bounds.min.to_array(),
            max: bounds.max.to_array(),
        });
    }
    Ok((
        mesh::GpuInstance::OWNS_BOUNDS,
        bounds.min.to_array(),
        bounds.max.to_array(),
    ))
}

/// [`bounds_fields`] for [`ForwardRenderer::set_skinned_instance`], which has
/// no `Result` to return it through: the renderer's answer to a description it
/// cannot use is a panic naming it, as for a material index past the end of the
/// scene.
fn bounds_fields_or_panic(bounds: Option<Aabb>) -> (u32, [f32; 3], [f32; 3]) {
    bounds_fields(bounds).unwrap_or_else(|error| panic!("{error}"))
}

/// The two base vertices an object drawn out of `mesh` alternates between, in
/// [`SkinnedInstance::bases`]' indexing.
fn skinned_bases(mesh: &SkinnedMesh) -> [u32; 2] {
    mesh.region().halves()
}

/// One shadow cull's per-frame buffers, read out of its [`DrawGen`] before that
/// generator is handed to the rollback.
struct TileBuffers {
    runs: Vec<BufferHandle>,
    args: Vec<BufferHandle>,
    cull_params: Vec<BufferHandle>,
    cull_stats: Vec<BufferHandle>,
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
    group_state: BufferHandle,
}

impl ForwardRenderer {
    /// Builds both pipelines and makes [`scene::demo`] resident.
    ///
    /// [`ForwardRenderer::with_scene`] with the engine's own description, and
    /// nothing else — so the frame this draws is the one the golden suite has
    /// always compared, and every existing caller is untouched.
    ///
    /// `target_format` must be the format the tonemap pass will render into —
    /// dynamic rendering checks pipeline and attachment formats against each
    /// other at pass-begin time, not at creation.
    ///
    /// # Errors
    ///
    /// [`HalError`], on [`ForwardRenderer::with_scene`]'s terms.
    pub fn new(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
    ) -> Result<Self, HalError> {
        Self::with_scene(device, queue, target_format, &scene::demo())
    }

    /// Builds both pipelines and makes `scene` resident.
    ///
    /// Everything in the description is created here and never grows: the
    /// geometry pools, the cluster pool, the material table, the page, the
    /// instance array and the bucket table are all sized and filled once. See
    /// [`crate::scene`] for why that split is where the seam is, and for the
    /// four places a description's *order* decides what the frame looks like.
    ///
    /// `target_format` must be the format the tonemap pass will render into —
    /// dynamic rendering checks pipeline and attachment formats against each
    /// other at pass-begin time, not at creation.
    ///
    /// # No description is too small
    ///
    /// One mesh and one material row is a scene, and so is
    /// [`scene::demo`]'s four and three. Nothing on this type names a
    /// description entry by position any more — the five `set_*` demo wrappers
    /// that did are gone, and [`ForwardRenderer::add_instance`] takes the mesh
    /// and the row a caller wrote its **own** description in.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] if the description cannot be made
    /// resident as written: a page layer that is not its kind's extent's worth of
    /// RGBA8, a page kind holding layers at no extent, a material row naming a
    /// layer that kind's page has not got, a DAG carrying a vertex array for anything but each of its
    /// levels, a cluster array with a read outside itself in it (see
    /// [`MeshClusters::check`]), or more vertices, indices, mesh table entries or
    /// material rows than [`SceneDesc::capacities`] reserves — that last naming the pool, the
    /// capacity and what the description needs, because the answer to it is to
    /// raise the number. Every one of those is settled **before the first device
    /// object exists**, so a refusal leaks nothing.
    ///
    /// [`HalError`] otherwise, from any seam call — including the geometry a
    /// pool refuses for itself, such as vertex bytes that are not a whole number
    /// of vertices. A backend that cannot build a pipeline says so here rather
    /// than drawing nothing later, and a failure part-way through releases
    /// everything already created, so a caller that retries or exits leaves
    /// nothing behind.
    pub fn with_scene(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        scene: &SceneDesc<'_>,
    ) -> Result<Self, HalError> {
        Self::with_scene_serviced(device, queue, target_format, scene, &mut || {})
    }

    /// [`ForwardRenderer::with_scene`], calling `service` between the steps of
    /// the build so the thread running it can keep its window alive.
    ///
    /// # What it is for: a build on the thread that owns the window
    ///
    /// The build needs the device, so it runs on whichever thread holds it —
    /// for a game that is the loop thread, which also owns the window, and a
    /// desktop marks a window hung when its thread takes no message for a few
    /// seconds (see `crcbl_shell::Shell::keep_alive`). A game passes
    /// `&mut || shell.keep_alive()` here and the window keeps answering for the
    /// whole build.
    ///
    /// # Where it is called
    ///
    /// Where the time is, which was measured rather than guessed. With a cold
    /// driver shader cache — a player's first launch, or the first after a
    /// driver update — **pipeline creation is most of the build**. Measured in
    /// 2026-09 on an RX 7900 XTX, release, building one glTF scene: 2.2 to 2.4 s
    /// on Vulkan and 1.9 to 2.2 s on D3D12 cold against 0.25 s warm, while the
    /// mesh and page uploads took about 0.1 s either way. So `service` runs
    /// after every mesh upload (each level of a DAG), after every page layer's
    /// mip chain and each page's upload, after each of the camera's
    /// post-processing subsystems, before every round of the mesh-pass
    /// pipelines, and between the build's other phases. The water and grass
    /// passes are not built here: the first frame with a body or a field
    /// builds them, unless the caller builds them first under the same kind of
    /// `service` with [`prepare_content`](Self::prepare_content).
    ///
    /// **The longest gap left is about one pipeline**, and a pipeline cannot be
    /// split: on that scene, cold, it was the forward pass's colour pipeline
    /// at 0.31 s on Vulkan and 0.36 s on D3D12, where the build without calls
    /// had been one gap of 2 s. Warm, the longest was about 0.04 s. A machine
    /// eight times slower under contention still calls back inside the five
    /// seconds Windows allows.
    ///
    /// **One condition on that bound.** The mesh-pass pipelines are compiled
    /// as one batch on a device that can take them from several
    /// threads, in rounds of a small fixed number of pipelines with `service`
    /// on this thread before each — see `crate::pipeline_batch`. A driver that
    /// compiles side by side finishes a round in about its slowest compile, so
    /// the bound holds. One that serialises its compiles internally takes a
    /// whole round's worth between two calls, which is still bounded — the
    /// round is capped — but leaves about a quarter of the headroom above: a
    /// machine twice as slow rather than eight times. On a device that cannot take
    /// pipelines from several threads, `service` runs before each pipeline as
    /// it always did.
    ///
    /// `service` sees nothing of the build and cannot touch the renderer or the
    /// scene. Whatever reaches the window meanwhile — input, a resize, a close
    /// request — is the caller's to keep for later, as
    /// `crcbl_shell::Shell::keep_alive` does.
    ///
    /// # Errors
    ///
    /// [`ForwardRenderer::with_scene`]'s, on its terms: a failure part-way
    /// through releases everything already created.
    pub fn with_scene_serviced(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        scene: &SceneDesc<'_>,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        Self::build_on_path(
            device,
            queue,
            target_format,
            scene,
            device.preferred_geometry_path(),
            service,
        )
    }

    /// Builds exactly the requested geometry tail, independently of the device's
    /// performance preference. Capabilities remain available to other callers.
    ///
    /// # Errors
    ///
    /// Returns [`HalError::UnsupportedFeatures`] before creating device objects
    /// when the requested tail lacks its required feature. Other failures follow
    /// [`Self::with_scene`]'s rollback contract.
    pub fn with_scene_on_path(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        scene: &SceneDesc<'_>,
        geometry_path: GeometryPath,
    ) -> Result<Self, HalError> {
        Self::build_on_path(
            device,
            queue,
            target_format,
            scene,
            geometry_path,
            &mut || {},
        )
    }

    /// The body of [`Self::with_scene_on_path`] and
    /// [`Self::with_scene_serviced`], calling `service` where the latter
    /// documents.
    fn build_on_path(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        scene: &SceneDesc<'_>,
        geometry_path: GeometryPath,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        let required = match geometry_path {
            GeometryPath::MeshShader => crcbl_hal::Features::MESH_SHADER,
            GeometryPath::IndirectCount => crcbl_hal::Features::DRAW_INDIRECT_COUNT,
            GeometryPath::IndirectPerBatch => crcbl_hal::Features::empty(),
        };
        let missing = required.difference(device.caps().features);
        if !missing.is_empty() {
            return Err(HalError::UnsupportedFeatures { missing });
        }
        crcbl_frame::require_frame_queue(device, queue, "a forward renderer")?;
        let mut rollback = Rollback::default();
        // **One submission and no wait for the build's small uploads**: the
        // placeholders, the split-sum and area-light tables, and every view's
        // and shadow cull's start-up fills are recorded into this batch as they
        // are created, and submitted once the renderer is whole. Each used to
        // be its own submit and `wait_idle`, and on Mesa's ANV the first submit
        // on a fresh device costs several milliseconds and every later round
        // trip about half of one. The geometry pools, the pages and the probe
        // table still submit for themselves, all of them before this batch's
        // submission, and none of them reads anything it writes.
        //
        // The batch is submitted without a wait: every reader of what it
        // writes is a frame on this same queue, after it, which is all the
        // ordering the copies need — see `PendingUpload`. Its staging is
        // retired by the first `begin_frame` that finds its semaphore
        // signalled, or waited for by `destroy`.
        let mut uploads = UploadBatch::new(device, queue, "forward");
        match Self::build(
            device,
            &mut uploads,
            target_format,
            scene,
            geometry_path,
            &mut rollback,
            service,
        ) {
            // The submit is the build's last fallible step, so nothing can
            // fail between it and the renderer owning the upload: a failed
            // submit leaves nothing pending, and `destroy` finds an empty list.
            Ok(mut renderer) => match uploads.submit_deferred() {
                Ok(pending) => {
                    renderer.uploads_in_flight.push(pending);
                    Ok(renderer)
                }
                Err(error) => {
                    renderer.destroy(device);
                    Err(error)
                }
            },
            Err(error) => {
                // The batch first, so nothing it recorded is still pending when
                // the rollback destroys what it recorded into.
                drop(uploads);
                rollback.run(device);
                Err(error)
            }
        }
    }

    /// Releases every start-up upload the GPU is known to be past, without
    /// blocking — the first thing each `begin_frame` does.
    ///
    /// # Errors
    ///
    /// [`HalError`] from reading a semaphore — a lost device. What was not
    /// released stays in the list.
    fn retire_uploads(&mut self, device: &dyn Device) -> Result<(), HalError> {
        let mut index = 0;
        while index < self.uploads_in_flight.len() {
            if self.uploads_in_flight[index].poll(device)? {
                // Retired, so dropping it releases nothing and logs nothing.
                drop(self.uploads_in_flight.swap_remove(index));
            } else {
                index += 1;
            }
        }
        Ok(())
    }

    /// Blocks until every start-up upload has landed and releases them, before
    /// `caller` destroys anything their copies write.
    ///
    /// A failed wait is a lost device. What it would have released is leaked
    /// rather than freed under the GPU, and said so in the log; the caller goes
    /// on, as a destroy has nothing to hand an error to.
    fn wait_for_uploads(&mut self, device: &dyn Device, caller: &str) {
        for mut pending in self.uploads_in_flight.drain(..) {
            if let Err(error) = pending.wait(device) {
                crcbl_core::log::warn!(
                    "ForwardRenderer::{caller}: a start-up upload's wait failed ({error}); its \
                     staging buffers are leaked rather than freed under the GPU"
                );
                // Dropping it is the leak, and it logs one of its own.
            }
        }
    }

    /// Everything `build` needs to be true of a description, checked **before
    /// the first device object exists**.
    ///
    /// That placement is the whole design of this function. `build` hands the
    /// geometry pool and the material table to the rollback and creates a dozen
    /// objects with `?` between them; a check that ran part way down that list
    /// would be a new early exit on the wrong side of a handover, and a rejected
    /// description would leak two device-local buffers. Run from the top of
    /// `build`, a refusal costs nothing to unwind because nothing was made.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] naming the entry that is wrong and what
    /// is wrong with it.
    fn check_scene(scene: &SceneDesc<'_>) -> Result<(), HalError> {
        let refuse = |what: String| Err(HalError::InvalidDescriptor(what));
        // A renderer draws meshes, and every table below is sized from them:
        // with none, the mesh table's sizing has no level to take a maximum
        // of. A scene that draws only the sky is one with meshes and no
        // instances.
        if scene.meshes.is_empty() {
            return refuse(
                "a scene description needs at least one mesh; one with meshes and no \
                 instances draws only the sky"
                    .to_owned(),
            );
        }
        // Every layer's length against its own kind's extent, and layers at no
        // extent at all. Checked by the type that owns the page rather than
        // here, because that is where a page can be built wrong and where the
        // check can be made to fail; see `PageDesc::check`.
        scene.page.check()?;
        // The probe grid's counts against the rows it carries, which is what
        // bounds the shader's fetch. Checked by the type that owns the grid, on
        // `PageDesc::check`'s terms exactly — see `ProbeGrid::check`.
        scene.probes.check()?;
        // A row naming a layer the page does not have is an out-of-range sample,
        // which nothing below the seam reports.
        //
        // **A column carrying `NO_PAGE` is exempt**, and it is the only exempt
        // value: it is a sentinel rather than an index — `0xFFFF`, one past
        // `mesh::MAX_PAGE_LAYER`, so no page can grow to hold it — and the
        // fragment stage never reads a page for it. Exempting it here is what
        // lets a material name no texture without the page having to carry a
        // layer for it to point at — or, since row (d), having to exist at all.
        //
        // **Per kind**, because the kinds are separate images with separate
        // layer lists and separate extents: a row pointed at a base-colour layer
        // number would pass a check that only counted one of them and then
        // sample past the end of the other image.
        for (row, material) in scene.materials.iter().enumerate() {
            for kind in PageKind::ALL {
                let names = match kind {
                    PageKind::BaseColor => material.base_color_texture,
                    PageKind::Normal => material.normal_texture,
                    PageKind::MetallicRoughnessOcclusion => {
                        material.metallic_roughness_occlusion_texture
                    }
                    PageKind::Emissive => material.emissive_texture,
                };
                if names == mesh::GpuMaterial::NO_PAGE {
                    continue;
                }
                let have = scene.page.layers(kind).len();
                if names as usize >= have {
                    return refuse(format!(
                        "material row {row} samples {} page layer {names}, and that page \
                         has {have}",
                        kind.label()
                    ));
                }
            }
        }

        for (index, desc) in scene.meshes.iter().enumerate() {
            let Geometry::Dag { levels, dag, .. } = &desc.geometry else {
                continue;
            };
            // Zipped together at upload and again at
            // `ClusterDag::selection_records`, so a short list would silently
            // leave a level's clusters reading the level below's vertices.
            if levels.len() != dag.levels.len() {
                return refuse(format!(
                    "mesh {index} ({}) carries {} vertex array(s) for a DAG of {} level(s)",
                    desc.label,
                    levels.len(),
                    dag.levels.len()
                ));
            }
            for (depth, (bytes, level)) in levels.iter().zip(&dag.levels).enumerate() {
                let want = level.positions.len() * mesh::VERTEX_STRIDE;
                if bytes.len() != want {
                    return refuse(format!(
                        "mesh {index} ({}) level {depth} carries {} vertex byte(s) for {} \
                         position(s), which is {want}",
                        desc.label,
                        bytes.len(),
                        level.positions.len()
                    ));
                }
            }
        }

        // **Every read the mesh stage makes from a cluster array lands inside
        // it.** Checked by the type that owns the arrays, on `PageDesc::check`'s
        // terms exactly — see `MeshClusters::check`, which is where the reason
        // it cannot be checked below the seam is argued. Both variants carry
        // the same type beside a vertex count, so both are checked the same way.
        for (index, desc) in scene.meshes.iter().enumerate() {
            let levels: Vec<(usize, &MeshClusters)> = match &desc.geometry {
                Geometry::Flat {
                    vertices, clusters, ..
                } => vec![(vertices.len() / mesh::VERTEX_STRIDE, clusters)],
                Geometry::Dag { dag, .. } => dag
                    .levels
                    .iter()
                    .map(|level| (level.positions.len(), &level.clusters))
                    .collect(),
            };
            for (depth, (vertices, clusters)) in levels.into_iter().enumerate() {
                if let Err(fault) = clusters.check(vertices) {
                    return refuse(format!(
                        "mesh {index} ({}) level {depth} {fault}",
                        desc.label
                    ));
                }
            }
        }

        // **Capacity, summed over the whole description**, which is the one
        // refusal no pool can make for itself. `MeshPool` and `MaterialTable`
        // do refuse their own overflow, but they refuse it part way through
        // filling something that already exists, and the pair of numbers
        // [`MeshPoolError::PoolExhausted`](crate::mesh_pool::MeshPoolError::PoolExhausted)
        // carries to tell fragmentation from a full pool says nothing *here*:
        // the pool was created empty a few lines below, nothing has been freed
        // in it, so its free list is one block and the largest block and the
        // total are the same number. At build the answer is always "raise this
        // capacity", so it is said by name and before anything is created.
        let mut vertices: u64 = 0;
        let mut indices: u64 = 0;
        for desc in &scene.meshes {
            match &desc.geometry {
                Geometry::Flat {
                    vertices: bytes,
                    indices: list,
                    ..
                } => {
                    // Bytes that are not a whole number of vertices are the
                    // pool's to refuse, and it refuses before it allocates.
                    vertices += (bytes.len() / mesh::VERTEX_STRIDE) as u64;
                    indices += list.len() as u64;
                }
                Geometry::Dag { levels, dag, .. } => {
                    for bytes in levels {
                        vertices += (bytes.len() / mesh::VERTEX_STRIDE) as u64;
                    }
                    for level in &dag.levels {
                        // The call the upload itself makes, so the two cannot
                        // disagree about what a level costs.
                        indices += level.indices().len() as u64;
                    }
                }
            }
        }
        let entries: u64 = scene
            .meshes
            .iter()
            .map(|desc| desc.geometry.levels() as u64)
            .sum();
        for (pool, needed, capacity) in [
            ("vertex pool", vertices, scene.capacities.vertices),
            ("index pool", indices, scene.capacities.indices),
            ("mesh table", entries, scene.capacities.meshes),
            (
                "material table",
                scene.materials.len() as u64,
                scene.capacities.materials,
            ),
            (
                "probe table",
                scene.probes.probes.len() as u64,
                scene.capacities.probes,
            ),
        ] {
            if needed > u64::from(capacity) {
                return refuse(format!(
                    "the {pool} holds {capacity} and the description needs {needed}"
                ));
            }
        }
        Ok(())
    }

    /// The body of [`ForwardRenderer::with_scene`], recording what it has
    /// created into `rollback` as it goes and calling `service` where
    /// [`ForwardRenderer::with_scene_serviced`] documents.
    ///
    /// The small start-up uploads go into `uploads`, which the caller submits
    /// once this has returned the renderer — nothing here may read them on the
    /// GPU first. What still submits for itself takes the batch's queue.
    fn build(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        target_format: Format,
        scene: &SceneDesc<'_>,
        geometry_path: GeometryPath,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        // Before anything exists, so a refused description leaks nothing — see
        // `check_scene`, which is where that placement is argued.
        Self::check_scene(scene)?;
        let queue = uploads.queue();

        // Resolved before anything is created, because it decides the *shape*
        // of what is created — the bind group layout, which pipeline kind the
        // pass builds, and what a bucket's constant block says. A device on the
        // mesh path never builds the raster pipeline and a device on either
        // indirect tail never builds the mesh one, which is what makes "the
        // frame came out of the mesh stage" a fact about the object graph
        // rather than a claim about a branch.
        let emit = EmitTail::from_path(geometry_path);
        // And whether that tail draws a range of buckets per call, which only
        // changes what the passes record — the constant blocks carry the words
        // both shapes read — so it decides nothing about what is created.
        let range_limit = emit.range_limit(&device.caps());
        // **A second capability, asked separately.** `Features::TASK_SHADER` is
        // not implied by `MESH_SHADER`, so §3.5's per-cluster cull is an
        // amplification stage this renderer builds where the device has one and
        // leaves out where it does not — and a device without it keeps drawing
        // through `mesh_cluster.slang`'s un-amplified `meshMain`, which culls
        // nothing and emits every cluster. Same picture, more work.
        let culls_clusters = emit.is_mesh()
            && device
                .caps()
                .features
                .contains(crcbl_hal::Features::TASK_SHADER);

        let (pool, residents) = Self::build_geometry(device, queue, scene, service)?;
        // What an `InstanceDesc::mesh` index resolves through: one id per
        // description mesh, in description order, and each of them that mesh's
        // **level 0** whatever the path — because it is the entry the cull pass
        // reads a bounding box out of, and a DAG's coarser levels approximate
        // the same surface inside the same box.
        let mesh_ids: Vec<u32> = residents.iter().map(ResidentMesh::id).collect();
        // The scene's own triangles, kept for the probe-visibility capture and
        // for nothing else — and kept at all only when the description reserves
        // a probe, so a scene without one pays no memory for this rung. Taken
        // here because `scene` is the caller's and is read once.
        let probe_occluders = crate::probe_visibility::Occluders::from_scene(scene, &mesh_ids);
        // The same list one level down: what a caller reserving a skinned region
        // names its mesh with. Read here beside the ids rather than from
        // `residents` later, because the descriptions this came from are the
        // caller's and are read once.
        let skinnable_meshes: Vec<Option<MeshHandle>> =
            residents.iter().map(|mesh| mesh.skinnable).collect();
        // The handles are `Copy`, so they can be read out before the pool
        // becomes the rollback's — which it must be before the first `?` below,
        // or a failed pipeline would leak two device-local buffers. The index
        // pool is not named here at all: it is bound at draw time rather than
        // descriptor-written, so only the vertex pool and the mesh table reach a
        // bind group.
        let vertices = pool.vertex_buffer();
        let mesh_table = pool.table_buffer();
        rollback.pool = Some(pool);

        // §3.2's texture side, before the table that indexes it: a material row
        // is written with a layer number, so the layer has to exist to be named.
        //
        // **One loop over [`PageKind::ALL`]**, because the kinds differ only in
        // three answers the kind itself owns — its format, its mip filter and
        // its device label — and everything else about creating a page is the
        // same code. Two hand-written copies were what let the normal page be
        // created through the colour page's filter for as long as nobody
        // compared the two, and rung 3 adds two more kinds to get wrong.
        //
        // **`Rgba8UnormSrgb` on the base-colour page, `Rgba8Unorm` on the
        // normal page, and that is the colour-space decision.** A base-colour
        // description's texels are sRGB-encoded, which is what glTF defines a
        // base-colour texture to be, so the format is what makes the sampler
        // decode them — and `mesh.slang` then multiplies a linear texel by a
        // linear `base_color` and lights in linear, exactly as it did before
        // there was a texture. A normal texel is a *number* and nothing decodes
        // it. See `PageKind::format`, and topic 44's rung 2.
        //
        // Every layer's length against its kind's extent was settled by
        // `check_scene` above, before this device object existed.
        //
        // **Every layer goes up with its mip chain**, built here on the host by
        // [`crate::mip`] — topic 43's filtering rung.
        // The chain is what a trilinear sampler needs to stop shimmering on a
        // minified surface, and it is built at upload rather than by a compute
        // pass because the page's format is what decodes it and a host chain is
        // the same bytes on every backend.
        //
        // **A kind with no layers takes one texel.** `upload_texture_mip_layers`
        // refuses a zero-layer image and every bind group has to fill both page
        // bindings, so a page nothing names is created 1×1 in its own format
        // holding [`PAGE_PLACEHOLDER_TEXEL`] — which the shader never reads,
        // and which is magenta so that a frame says so if it ever does.
        //
        // The upload itself is [`upload_page`], shared with
        // [`ForwardRenderer::replace_page`] so a page reloaded under a running
        // renderer is built exactly as this one was. A layer's chain is host
        // work proportional to its texels, so a page of many large layers is
        // serviced one layer at a time.
        let mut pages: [Option<UploadedTexture>; PageKind::ALL.len()] = [None; PageKind::ALL.len()];
        let mut page_extents = [(1, 1); PageKind::ALL.len()];
        let mut page_layers = [0; PageKind::ALL.len()];
        for kind in PageKind::ALL {
            let layers = scene.page.layers(kind);
            let (page, extent) = upload_page(
                device,
                queue,
                kind,
                scene.page.extent(kind),
                layers,
                service,
            )?;
            rollback.textures.push(page);
            page_extents[kind.index()] = (extent, extent);
            page_layers[kind.index()] = layers.len();
            pages[kind.index()] = Some(page);
            service();
        }
        let [
            Some(base_color_page),
            Some(normal_page),
            Some(mro_page),
            Some(emissive_page),
        ] = pages
        else {
            unreachable!("the loop above fills a slot for every PageKind::ALL entry");
        };

        // The page's sampler at the device's default — see `create_page_sampler`
        // for what it filters, and `set_anisotropy` for how a caller moves it.
        let anisotropy = Self::anisotropy_for(&device.caps());
        let base_color_sampler = Self::create_page_sampler(device, anisotropy)?;
        rollback.samplers.push(base_color_sampler);
        // What every slot's groups are built naming, and what each moves off
        // only at its own frame — see `ForwardRenderer::adopt_pages`.
        let page_bindings = PageBindings {
            sampler: base_color_sampler,
            views: [
                base_color_page.view,
                normal_page.view,
                mro_page.view,
                emissive_page.view,
            ],
        };

        // The material table, before the instances: an instance is written with
        // the material id it carries, so the row has to exist to be named.
        let (materials, material_ids) = Self::build_materials(device, scene)?;
        let material_buffer = materials.buffer();
        rollback.materials = Some(materials);

        // Topic 50's irradiance grid: the table is created here once, and
        // `crate::probe_gather`'s compute pass rewrites its rows every frame —
        // see [`crate::probe`]. **Created even for a description with no probes**, because
        // every group of this layout has to fill [`PROBE_TABLE_BINDING`] and the
        // honest filler for "no probes were authored" is the zeroed row the
        // shader's clamp lands on.
        let probe_table = ProbeTable::new(
            device,
            queue,
            &ProbeTableDesc {
                label: Some("forward"),
                capacity: scene.capacities.probes,
                frames: FRAMES_IN_FLIGHT,
            },
        )?;
        // Into the rollback before it is filled, so a copy that fails releases
        // the buffers rather than leaking them.
        rollback.probes = Some(probe_table);
        let probe_table = rollback.probes.as_ref().expect("just stored");
        probe_table.fill(device, queue, &scene.probes.probes)?;
        // Read out here, like the instance ring's below and for the same
        // reason: the handles are `Copy`, and the loop that builds the bind
        // groups mutates the rollback the table now lives in.
        let probe_buffers: Vec<BufferHandle> = (0..FRAMES_IN_FLIGHT)
            .map(|frame| probe_table.buffer(frame))
            .collect();
        // The irradiance probes' updater, built **only** for a
        // description that asked for it. A volume left at
        // [`ProbeUpdate::Authored`] gets no pipeline, no buffers and no pass, so
        // the default really is the frame every scene drew before this landed.
        let probe_gather = match scene.probes.update {
            ProbeUpdate::Authored => None,
            ProbeUpdate::EveryFrame => Some(ProbeGather::new(
                device,
                &ProbeGatherDesc {
                    label: Some("forward probes"),
                    volume: scene.probes.volume,
                    probes: &probe_buffers,
                },
            )?),
        };
        rollback.probe_gather = probe_gather;
        let probe_gather = rollback.probe_gather.take();
        service();

        // **Empty.** Every object in the scene arrives through
        // [`ForwardRenderer::add_instance`], including the demo scene's cube: a
        // renderer that inserted one of its description's meshes here would put
        // an object in a caller's frame that the caller never asked for.
        let instances = InstancePool::new(
            device,
            &InstancePoolDesc {
                label: Some("forward instances"),
                capacity: scene.capacities.instances,
                frames_in_flight: FRAMES_IN_FLIGHT,
            },
        )?;
        // Same handle-then-hand-over dance as the geometry pool above: the
        // buffers are `Copy` and are read out before the pool becomes the
        // rollback's, which it must be before the first `?` below — after which
        // nothing needs the pool again until `begin_frame`.
        let instance_buffers: Vec<BufferHandle> = instances.buffers().to_vec();
        rollback.instances = Some(instances);

        // The two compute passes, and the buffers the draws come out of. Built
        // here rather than beside the pipelines below because the mesh bind
        // group names one of its buffers, so it has to exist first.
        //
        // The bucket table, and the one place its order is decided.
        //
        // **Built by walking the description**, which is what makes a duplicate
        // structurally impossible rather than refused: every bucket's mesh id is
        // the id of the description mesh it came from, and two description
        // meshes are two uploads with two table entries however alike their
        // geometry is. That matters because `draw_gen.slang`'s scatter takes the
        // *first* bucket whose mesh id matches, so a second bucket naming one
        // mesh would never draw anything at all.
        //
        // One bucket per mesh, except for two things. A DAG is one bucket where
        // an amplification stage picks its cut per cluster and one per level
        // where the cull pass picks a uniform one — see [`buckets_for`]. And the
        // whole run is repeated once per **material mode** the scene holds, so
        // an instance's mode picks a bucket exactly as its mesh does; see
        // [`ForwardRenderer::bucket_modes`].
        //
        // **Mode-major: every mesh's run for one mode, then the next mode's.**
        // A mode picks the pipeline a pass binds, so this makes each pipeline's
        // partition — [`ForwardRenderer::depth_partitions`] and
        // [`ForwardRenderer::sided_partitions`] — one contiguous run of
        // buckets, which a device with a draw index records as one ranged call
        // rather than a call per bucket — and which the mesh tail behind a
        // task stage must have, because it draws each partition as one flat
        // call of its run. `DEPTH_MODES` order makes a sided partition one run
        // too: opaque sits beside masked, and double-sided beside both.
        //
        // **Once per mode the scene holds, not once per mode that exists.** A
        // scene whose materials are all opaque gets exactly the table it always
        // had — same length, same order, same bytes — so the twin costs nothing
        // where nothing is masked, which is every demo and every golden here. A
        // bucket is not free: every pass records one indirect call per bucket
        // per view, and every generator holds its run start.
        let scene_modes: Vec<u32> = {
            let held: Vec<u32> = DEPTH_MODES
                .into_iter()
                .filter(|mode| {
                    scene
                        .materials
                        .iter()
                        .any(|material| material.mode() == *mode)
                })
                .collect();
            // A description with no materials at all still needs a bucket per
            // mesh, or nothing it holds can be drawn.
            if held.is_empty() {
                vec![DEPTH_MODES[0]]
            } else {
                held
            }
        };
        // One mode's run: every description mesh's levels, in description
        // order. `bucket_bases` is where each mesh starts within it, so the
        // tables below can be filled in mesh by mesh rather than by re-deriving
        // the arithmetic; mode slot `s` of the mesh is `s` runs further on.
        let mut mode_run: Vec<u32> = Vec::new();
        let mut bucket_bases: Vec<usize> = Vec::with_capacity(residents.len());
        for resident in &residents {
            bucket_bases.push(mode_run.len());
            mode_run
                .extend_from_slice(&resident.levels[..buckets_for(resident.levels.len(), emit)]);
        }
        let mut bucket_meshes: Vec<u32> = Vec::with_capacity(mode_run.len() * scene_modes.len());
        // The mode each of those buckets draws, in step with it.
        let mut bucket_modes: Vec<u32> = Vec::with_capacity(bucket_meshes.capacity());
        for mode in &scene_modes {
            bucket_meshes.extend_from_slice(&mode_run);
            bucket_modes.extend(std::iter::repeat_n(*mode, mode_run.len()));
        }
        let bucket_count = u32::try_from(bucket_meshes.len())
            .unwrap_or_else(|_| unreachable!("a table of a few buckets"));

        // Topic 25's selection tables, and the one thing that
        // decides whether `draw_gen.slang` takes a uniform cut at all.
        //
        // Every mesh id gets an entry, because the shader indexes this with
        // `GpuInstance::mesh` and an instance can name any of them; the default
        // is `MeshLevels::FLAT` pointing at a level run that is the mesh itself,
        // so a mesh with no hierarchy resolves back to itself with no branch.
        // **A DAG keeps that default on the mesh path**, which is how a device
        // already descending it per cluster avoids a second, coarser cut on top
        // of it — the suppression is data rather than a branch in the shader.
        //
        // **Sized by the mesh table's capacity, not by the meshes resident in
        // it**, because that is the invariant `draw_gen.slang`'s
        // `mesh_levels_of` states and indexes on: "every entry an instance can
        // name is filled". The read is unbounded and an instance's mesh id is a
        // bare table index, so a table sized to the description alone is an
        // out-of-range read of whatever the packer laid down next for any id the
        // description did not fill. What it finds there decides the frame: zeros
        // resolve to mesh 0 and draw another mesh's geometry, and a live
        // `group_count` sends `select_level`'s loop over a count no allocation
        // backs, which on radv is a hard GPU recovery rather than a wrong
        // picture. That is not a hypothetical: it is what a skinned instance
        // naming an alias entry did until 2026-08, before it learned to name its
        // source mesh instead.
        let table_len = usize::try_from(scene.capacities.meshes)
            .unwrap_or(usize::MAX)
            .max(
                usize::try_from(
                    residents
                        .iter()
                        .flat_map(|resident| resident.levels.iter().copied())
                        .max()
                        .unwrap_or_else(|| {
                            unreachable!("check_scene refused an empty description")
                        })
                        + 1,
                )
                .unwrap_or_else(|_| unreachable!("a table of a few meshes")),
            );
        let mut level_meshes: Vec<u32> = (0..table_len)
            .map(|id| u32::try_from(id).unwrap_or_else(|_| unreachable!("bounded by table_len")))
            .collect();
        let mut mesh_levels: Vec<level_select::MeshLevels> = level_meshes
            .iter()
            .map(|&id| level_select::MeshLevels {
                first_level: id,
                ..level_select::MeshLevels::FLAT
            })
            .collect();
        // Every DAG's groups end to end, in description order, and where each
        // one's run starts. `ClusterSelect` records name a group by its index in
        // *this* array — see `ClusterDag::selection_records`' `first_group` — so
        // several DAGs concatenate without `crcbl-shaders` knowing they did.
        let mut level_groups: Vec<level_select::LevelGroup> = Vec::new();
        let mut first_groups: Vec<u32> = Vec::with_capacity(residents.len());
        for (index, desc) in scene.meshes.iter().enumerate() {
            first_groups.push(
                u32::try_from(level_groups.len())
                    .unwrap_or_else(|_| unreachable!("a few dozen groups per DAG")),
            );
            let Geometry::Dag { dag, .. } = &desc.geometry else {
                continue;
            };
            let groups = dag.level_groups();
            let id = residents[index].id();
            mesh_levels[id as usize] = level_select::MeshLevels {
                first_group: first_groups[index],
                group_count: u32::try_from(groups.len())
                    .unwrap_or_else(|_| unreachable!("a DAG of a few dozen groups")),
                // **The mesh path suppresses the uniform cut with a top level of
                // zero, not with a group count of zero**, and the difference is
                // the hysteresis state: `draw_gen.slang` judges every group it is
                // given whatever level it answers, and the amplification stage
                // reads those answers. A record naming no groups would leave the
                // state untouched and every cluster of the patch collapsed. A
                // top level of zero makes the level loop's minimum unreachable,
                // so the instance routes to the mesh it already names — which is
                // level 0.
                first_level: if emit.is_mesh() {
                    id
                } else {
                    u32::try_from(level_meshes.len())
                        .unwrap_or_else(|_| unreachable!("a table of a few meshes"))
                },
                top_level: if emit.is_mesh() {
                    0
                } else {
                    u32::try_from(residents[index].levels.len() - 1)
                        .unwrap_or_else(|_| unreachable!("a DAG of a few levels"))
                },
            };
            level_groups.extend(groups);
            if !emit.is_mesh() {
                level_meshes.extend_from_slice(&residents[index].levels);
            }
        }

        // §3.5's clusters, on the path that reads them and on no other. The
        // records are `crcbl-shaders`' — cooked, because the builder is
        // `crcbl-scene`'s and the renderer must not depend on that crate — and
        // they arrive in bucket-mesh order so a bucket's range is its own
        // index. See `crate::cluster_pool`.
        //
        // Before the draw generation below rather than after it, because the
        // per-bucket cluster counts are the x extent of each bucket's mesh
        // dispatch and that pass writes the argument structure carrying them.
        let mut bucket_clusters = vec![0u32; bucket_meshes.len()];
        let mut bucket_cluster_bases = vec![0u32; bucket_meshes.len()];
        let mut mesh_clusters: Vec<ClusterRange> = Vec::new();
        if emit.is_mesh() {
            // A flat mesh is one pool entry and its clusters carry
            // `ClusterSelect::ALWAYS`, so the descent draws them from every
            // camera; a DAG is **one entry per level**, laid end to end.
            let mut cooked: Vec<PooledMesh> = Vec::with_capacity(residents.len());
            // Where each description mesh's entries start, on `bucket_bases`'
            // terms — the two differ exactly where a DAG's levels are one bucket
            // and several entries.
            let mut entry_bases: Vec<usize> = Vec::with_capacity(residents.len());
            for (index, desc) in scene.meshes.iter().enumerate() {
                entry_bases.push(cooked.len());
                match &desc.geometry {
                    Geometry::Flat { clusters, .. } => {
                        cooked.push(PooledMesh::without_lod(clusters.clone()));
                    }
                    Geometry::Dag { dag, .. } => {
                        let selection = dag
                            .selection_records(&residents[index].vertex_bases, first_groups[index]);
                        for (level, records) in dag.levels.iter().zip(selection) {
                            cooked.push(PooledMesh {
                                clusters: level.clusters.clone(),
                                selection: records,
                            });
                        }
                    }
                }
            }

            let clusters = ClusterPool::new(device, "forward", &cooked)?;
            let range = |entry: usize| {
                clusters
                    .range(entry)
                    .unwrap_or_else(|| unreachable!("one range per entry, in order"))
            };
            // **A DAG's levels are one run, not one per bucket.** `concatenate`
            // lays the entries down in the order it was given them, so the
            // levels are contiguous: the bucket starts where level 0 does and
            // reaches to the end of the last level. That is what lets one
            // dispatch cover a cut spanning several of them — and it is why a
            // flat mesh, whose one entry is the whole sum, needs no second case.
            mesh_clusters.reserve(residents.len());
            for (index, resident) in residents.iter().enumerate() {
                let entry = entry_bases[index];
                let base = range(entry).base;
                let count: u32 = (entry..entry + resident.levels.len())
                    .map(|entry| range(entry).count)
                    .sum();
                // **Every one of this mesh's buckets, not only the first.** A
                // mode twin draws the same geometry, so it dispatches over the
                // same clusters; a twin left at zero launches no workgroup and
                // its instances vanish from the frame. One bucket per mode here,
                // because the mesh path takes `buckets_for` of one, each a whole
                // mode's run past the one before.
                for slot in 0..scene_modes.len() {
                    let bucket = slot * mode_run.len() + bucket_bases[index];
                    bucket_cluster_bases[bucket] = base;
                    bucket_clusters[bucket] = count;
                }
                mesh_clusters.push(ClusterRange { base, count });
            }

            rollback.clusters = Some(clusters);
            service();
        }

        // One ring per shadow view, indexed `[view][frame]`: topic 25's
        // observable, one word per resident cluster holding the cut the descent
        // chose — see `ForwardRenderer::shadow_selection` for why a view cannot
        // share the camera's, which [`View::build`] allocates beside its cull.
        //
        // Allocated on the whole mesh path rather than only where there is an
        // amplification stage to write them, because the layout declares
        // CLUSTER_SELECTION_BINDING there — see the layout, which is where that is argued.
        let mut tile_selection: Vec<Vec<BufferHandle>> = Vec::new();
        if emit.is_mesh() {
            let count = rollback
                .clusters
                .as_ref()
                .unwrap_or_else(|| unreachable!("the mesh path implies a cluster pool"))
                .count();
            let mut ring = |label: &str| -> Result<Vec<BufferHandle>, HalError> {
                let mut buffers = Vec::with_capacity(instance_buffers.len());
                for frame in 0..instance_buffers.len() {
                    let buffer = device.create_buffer(&BufferDesc {
                        label: Some(&format!("{label} {frame}")),
                        size: u64::from(count) * 4,
                        usage: BufferUsage::STORAGE.union(BufferUsage::TRANSFER_SRC),
                        memory: MemoryLocation::DeviceLocal,
                    })?;
                    rollback.buffers.push(buffer);
                    buffers.push(buffer);
                }
                Ok(buffers)
            };
            for view in 0..SHADOW_VIEWS {
                tile_selection.push(ring(&format!("shadow selection {view}"))?);
            }
        }

        // --- the mesh pass ---
        //
        // No `BindingFlags` anywhere: this layout is legal on **both** tiers,
        // because a lit mesh is not a Tier A feature. The bindless shape — a
        // trailing `VARIABLE_COUNT | PARTIALLY_BOUND | UPDATE_AFTER_BIND`
        // texture array — is topic 03's, at P3.
        // **Which stage pulls the geometry**, and the only thing the two shapes
        // of this layout disagree about for bindings 0 to 8. `ShaderStages::MESH`
        // is outside `GRAPHICS` and `ALL`, so it is named rather than implied,
        // and every backend refuses a layout carrying it on a device without
        // `Features::MESH_SHADER` — which is exactly the device that never
        // reaches this arm.
        //
        // **`TASK` joins it when there is an amplification stage**, and the
        // union is deliberately over every binding rather than the eight
        // `taskMain` actually reads. Slang's Metal backend materialises every
        // global in every entry point of a module — the argument bindings 6 to
        // 8 already carry — so a layout that named only the task stage's own
        // reads would be a layout `msl/mesh_cluster.metal` disagrees with, on a
        // runner this team cannot debug on.
        let geometry = match (emit.is_mesh(), culls_clusters) {
            (true, true) => ShaderStages::MESH.union(ShaderStages::TASK),
            (true, false) => ShaderStages::MESH,
            (false, _) => ShaderStages::VERTEX,
        };
        let mut mesh_entries = vec![
            BindGroupLayoutEntry {
                binding: 0,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 1,
                // **Both stages, and here it is the FRAGMENT half that needs
                // saying** — binding 6 and 7 are the mirror image, where the
                // fragment stage plainly reads the row and the vertex half is
                // the one Slang forces. Slang's Metal backend materialises
                // every module global into every entry point, so
                // `msl/mesh.metal`'s `fragmentMain` takes this buffer whether
                // its body dereferences it or not — and Metal's debug layer
                // answers a declared-but-unbound fragment argument with
                // `missing Buffer binding at index N`, once per draw. Vulkan,
                // D3D12 and WebGPU all accept a visibility wider than the
                // shader's reads, so naming FRAGMENT costs them nothing but the
                // entry itself.
                //
                // **It does not cost a redundant bind on Metal either**, and
                // that is what makes it safe rather than a trade: `crcbl-mtl`
                // consults `MTLPipelineOption::BindingInfo` reflection and
                // issues the fragment-stage bind only where `MTLBinding::isUsed`
                // says the compiled function kept the argument. This entry is
                // the permission; the reflection is the decision.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The shader says `StructuredBuffer`, not
                    // `RWStructuredBuffer`, so this is the truth rather than a
                    // hint — and it is what lets the graph merge read-after-read.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 2,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // `StructuredBuffer` again: the vertex stage reads its
                    // instance and writes nothing. The *host* writes this one
                    // every frame, which is a mapped write rather than a shader
                    // one and does not make it read-write here.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::INSTANCE_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 3,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                // `dynamic: true`, and it is the whole mechanism: it is what
                // lets a draw say where its run of instances starts without
                // `draw_indexed`'s own base instance, which the module docs and
                // `mesh.slang`'s header explain the targets disagree about.
                // Same shape, for the same reason, as `crate::sprite_pass`'s.
                kind: BindingKind::UniformBuffer { dynamic: true },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 4,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The mesh table. `StructuredBuffer` again — the vertex
                    // stage looks its mesh up and writes nothing — and one
                    // buffer shared by every frame's group, because unlike the
                    // instance array nothing rewrites it between frames.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::MESH_ENTRY_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 5,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The per-bucket runs of surviving instances. Read-only
                    // here and written by the draw-argument pass, which is a
                    // different bind group and a different pass — the graph is
                    // what orders the two.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 6,
                // **Both stages, and the union is not belt-and-braces.** The
                // fragment stage is where `mesh.slang` now reads the table, so
                // it plainly needs it — a pipeline layout that leaves it out is
                // refused outright by wgpu and reported as
                // `VUID-VkGraphicsPipelineCreateInfo-layout-07988` by Vulkan.
                // The vertex half has to stay because Slang's Metal backend
                // materialises every global in every entry point: `vertexMain`
                // in `msl/mesh.metal` still takes `materials [[buffer(6)]]`
                // whether it reads it or not, so dropping VERTEX would break
                // Metal alone, on a runner this team cannot debug on.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The material table. One buffer in every frame's group,
                    // like the mesh table above and unlike the instance ring:
                    // a material is written when it is created, not per frame.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::MATERIAL_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: BASE_COLOR_PAGE_BINDING,
                // Both stages, for binding 6's reason exactly: the fragment
                // stage samples it, and Slang's Metal backend materialises
                // every global in every entry point — `vertexMain` in
                // `msl/mesh.metal` takes the texture whether it reads it or
                // not, so a layout without VERTEX would break Metal alone.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                // **`D2Array`, and the layout is where wgpu wants to hear it.**
                // The other three backends read the dimension off the bound
                // view and never consult this; WebGPU compares the two at
                // pipeline creation and refuses the pair, which is what a
                // layout claiming `D2` over an array view got — "expects
                // dimension = D2, but given a view with dimension = D2Array".
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Float,
                },
                // **`count: 1`, and this is the binding-model decision.** One
                // `D2Array` image whose *layers* the material rows index is
                // `BindingModel::ArrayPages`; an array of `count` descriptors
                // indexed per fragment would be `Bindless` and would need
                // `Features::DESCRIPTOR_INDEXING`, which `crcbl-mtl` withdraws.
                // So this layout is legal on every device, exactly as the six
                // buffers above are, and no `BindingFlags` appear anywhere in
                // this file yet.
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: PAGE_SAMPLER_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::Sampler { comparison: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ];
        if emit.is_mesh() {
            // §3.5's four extra reads, and only on the path that has them.
            // Adding them unconditionally would make every device declare four
            // buffers `mesh.slang` does not name — and WebGPU, which checks a
            // bind group against its layout entry for entry, would then need
            // four buffers created for a path that never reads them.
            //
            // `read_only: true` on all four, which is the truth rather than a
            // hint: the mesh stage indexes them and writes nothing, and it is
            // what lets the graph merge read-after-read.
            //
            // Four different element types, so four strides, in binding order:
            // the clusters (`Meshlet`), the cluster vertex and corner pools
            // (`uint` each), and the per-cluster draw arguments
            // (`DrawIndexedArgs`, the indirect layout every API agrees on).
            let cluster_strides = [
                crcbl_shaders::meshlet::MESHLET_STRIDE as u32,
                size_of::<u32>() as u32,
                size_of::<u32>() as u32,
                crcbl_hal::indirect::DRAW_INDEXED_ARGS_BYTES as u32,
            ];
            mesh_entries.extend(
                (CLUSTERS_BINDING..=CLUSTER_DRAW_ARGS_BINDING)
                    .zip(cluster_strides)
                    .map(|(binding, stride)| {
                        BindGroupLayoutEntry {
                            binding,
                            // **Not the fragment stage.** These four are the geometry
                            // stage's alone, and `mesh_cluster.slang` has no fragment entry
                            // point of its own to materialise them into — its fragment
                            // stage is `mesh.slang`'s, which does not declare mesh-only
                            // buffers.
                            visibility: geometry,
                            kind: BindingKind::StorageBuffer {
                                read_only: true,
                                dynamic: false,
                                stride,
                            },
                            count: 1,
                            flags: BindingFlags::empty(),
                        }
                    }),
            );
        }
        // Both mesh entry points retain these declarations. Omitting unused
        // task buffers would shift later native buffer indices on the plain
        // mesh path, so the layout includes them on both paths.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_CULL_BINDING,
                visibility: geometry,
                // **The same block the instance cull reads**, not a copy: one
                // camera, one frustum, and no way for the two rejections to
                // disagree about which. `dynamic: false` because there is one
                // block per frame rather than one per bucket.
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: BindingFlags::empty(),
            });
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_CULL_STATS_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // **The one writable binding this pass has.** The stage adds
                    // to a counter, so `read_only: false` is the truth rather
                    // than a hint, and it is what makes the graph order this
                    // write after the draw-argument pass's read of the same
                    // buffer.
                    read_only: false,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }
        // Topic 18's cascades, read by the fragment stage and declared last —
        // above `mesh_cluster.slang`'s range rather than inside it, for the
        // reason `SHADOW_ATLAS_BINDING` gives.
        //
        // Both carry `geometry` in their visibility beside `FRAGMENT`, for
        // binding 7's reason exactly: Slang's Metal backend materialises every
        // global into every entry point, and `msl/mesh.metal`'s `vertexMain`
        // takes `shadow_atlas [[texture(1)]]` and `shadow_sampler
        // [[sampler(1)]]` whether it reads them or not.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: SHADOW_ATLAS_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                // **`Depth`, and this is the field the seam grew for this
                // pass.** WebGPU will only bind a `D32Float` view through a
                // depth sample type, and its shader side agrees — the WGSL
                // artifact declares `texture_depth_2d`. The other three
                // backends take the interpretation off the view's format and
                // never read this.
                sample_type: SampleType::Depth,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        mesh_entries.push(BindGroupLayoutEntry {
            binding: SHADOW_SAMPLER_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            // The sampler-side twin of the line above: `sampler_comparison` in
            // the WGSL, `SamplerComparisonState` in the HLSL, and a
            // `compareEnable` on the Vulkan sampler object. The layout has to
            // say so on WebGPU and cannot on the other three.
            kind: BindingKind::Sampler { comparison: true },
            count: 1,
            flags: BindingFlags::empty(),
        });
        // DAG geometry and selection state, in the mesh-only binding range.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_SELECT_BINDING,
                visibility: geometry,
                // Read-only and read by **both** mesh entry points, unlike the
                // pair below: a cluster's `vertex_base` is which level of a DAG
                // its geometry lives in, which an un-amplified stage needs just
                // as much as an amplified one.
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::cluster_select::CLUSTER_SELECT_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }
        // Both on the whole mesh path, for the two above's reason exactly: the
        // amplification stage is the only writer and the only reader, and the
        // Metal argument table counts entries rather than reading binding
        // numbers.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_SELECTION_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // The second writable binding: the amplification stage
                    // records the cut it chose, one word per resident cluster.
                    read_only: false,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_GROUP_STATE_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // Topic 25's hysteresis state, and read-only
                    // here: the draw-argument pass is its only writer, which is
                    // what lets a stage with one workgroup per cluster use a
                    // decision that has to survive a frame.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        // The shared fragment light list and froxel grid are bound on every
        // path and in every group, unlike the four
        // conditional ranges above: `mesh.slang`'s fragment stage reads them
        // whatever geometry produced the primitive, so there is no configuration
        // in which the layout can omit them.
        //
        // `geometry` joins `FRAGMENT` in the visibility for binding 7's reason
        // exactly: Slang's Metal backend materialises every global into every
        // entry point, so the vertex and mesh stages take these buffers whether
        // they read them or not.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: LIGHT_LIST_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: crcbl_shaders::light::LIGHT_STRIDE as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        mesh_entries.push(BindGroupLayoutEntry {
            binding: LIGHT_GRID_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::StorageBuffer {
                // **Read-only here**, and written by the clustering pass through
                // a layout of its own. The graph is what orders the two.
                read_only: true,
                dynamic: false,
                stride: size_of::<u32>() as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        // Topic 46's occlusion channel, last of the set
        // — see [`AMBIENT_OCCLUSION_BINDING`] on why last is structural rather
        // than tidy.
        //
        // `geometry` beside `FRAGMENT` for binding 7's reason exactly, and
        // `msl/mesh.metal` is the proof rather than the theory: its `vertexMain`
        // takes `ambient_occlusion [[texture(2)]]` whether it reads it or not.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: AMBIENT_OCCLUSION_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                // **`Float`, unlike the shadow atlas above.** This one is an
                // ordinary `R8Unorm` colour image and the WGSL artifact declares
                // `texture_2d<f32>` for it; `Depth` here would be a layout
                // claiming a depth format the view does not have.
                sample_type: SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        // The irradiance grid, past the occlusion channel — see
        // [`PROBE_TABLE_BINDING`] on why the list only ever grows at its top.
        //
        // `geometry` beside `FRAGMENT` for binding 7's reason exactly, and
        // `msl/mesh.metal` is again the proof rather than the theory: its
        // `vertexMain` takes `probes [[buffer(9)]]` whether it reads it or not.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: PROBE_TABLE_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::StorageBuffer {
                // **Read-only, and it stays read-only when the updater lands.**
                // The rows are device-local now — see [`crate::probe`], which is
                // where that is argued — so the seam no longer forces this;
                // what forces it is that the shading path does not write a
                // probe and this layout has no headroom to pretend otherwise.
                // The raster path is at the WebGPU per-stage storage-buffer
                // ceiling already, which the check at the end of the layout
                // holds it to, so `read_only: false` here would buy a write
                // nothing performs at the price of a binding budget there is
                // none of. The irradiance probes' gather is a
                // compute pass with a layout of its own, and that is where the
                // writable binding of these rows belongs.
                read_only: true,
                dynamic: false,
                stride: crcbl_shaders::probe::PROBE_STRIDE as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        if emit.is_mesh() {
            // DAG group records follow the common buffer prefix; the
            // remaining mesh-only buffers are sorted after them below.
            //
            // **Conditional like the mesh-only bindings**, and not for tidiness:
            // the raster path's layout is at the WebGPU storage-buffer ceiling
            // already, so a row bound unconditionally would be a renderer that
            // cannot be built in a browser. The mesh path's own reads sit outside
            // that count because `ShaderStages::MESH` is not one of the three
            // stages it sums.
            mesh_entries.push(BindGroupLayoutEntry {
                binding: LEVEL_GROUP_TABLE_BINDING,
                // Only the geometry stage reads this table: the
                // heatmap's colour is chosen where the cluster is known, and
                // `mesh.slang`'s fragment stage — which is this pipeline's —
                // does not declare this buffer.
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // Read-only and read by **both** mesh entry points, like
                    // CLUSTER_SELECT_BINDING: an un-amplified stage draws through the same
                    // `emit_cluster`, so a row present for one and absent for the
                    // other is a descriptor read out of an empty slot.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        // The `DFG` table, above everything — see [`SPECULAR_DFG_BINDING`].
        //
        // `geometry` beside `FRAGMENT` for binding 7's reason exactly: Slang's
        // Metal backend materialises every global into every entry point, so
        // `msl/mesh.metal`'s `vertexMain` takes `specular_dfg [[texture(3)]]`
        // whether it reads it or not.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: SPECULAR_DFG_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                // `Float`, as the occlusion channel above: an `Rgba8Unorm`
                // colour image, declared `texture_2d<f32>` by the WGSL artifact.
                sample_type: SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });

        // §2's normal page, above everything — see [`NORMAL_PAGE_BINDING`].
        //
        // `geometry` beside `FRAGMENT` for binding 7's reason exactly: Slang's
        // Metal backend materialises every global into every entry point, so
        // `msl/mesh.metal`'s `vertexMain` takes the page whether it samples it
        // or not. **A sampled image and not a storage buffer**, which costs this
        // layout nothing at the WebGPU ceiling checked below — that limit counts
        // storage buffers, and this row is a texture.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: NORMAL_PAGE_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2Array,
                // `Float`: an `Rgba8Unorm` image, declared
                // `texture_2d_array<f32>` by the WGSL artifact — the same
                // sample type the sRGB base-colour page reports, since both
                // decode to floats.
                sample_type: SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        // The area lights' table, above the page — see [`LTC_TABLE_BINDING`].
        //
        // `geometry` beside `FRAGMENT` for the two rows above it's reason.
        // `Float` because `Rgba16Float` is a filterable sampled format on every
        // target this engine opens, and the WGSL artifact declares it
        // `texture_2d<f32>` — the shader only ever `Load`s it, but the layout
        // has to say what the module declared.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: LTC_TABLE_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                sample_type: SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        // Topic 45's contact-shadow channel, last of the set —
        // see [`CONTACT_SHADOW_BINDING`] on why last is structural rather than
        // tidy.
        //
        // `geometry` beside `FRAGMENT` and `Float` for the occlusion channel's
        // reasons exactly: it is the same `R8Unorm` shape, and Slang's Metal
        // backend materialises every global into every entry point whether that
        // stage reads it or not.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: CONTACT_SHADOW_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                sample_type: SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        // The irradiance probes' per-probe visibility maps, last
        // of the set — see [`PROBE_VISIBILITY_BINDING`] on why last is
        // structural.
        //
        // `D2Array` has to be *declared*, not merely bound: WebGPU compares the
        // dimension a layout entry claims against the view handed to it at
        // pipeline creation, which is the normal page's own note.
        // `UnfilterableFloat` for the same reason and measured the same way: the
        // image is `Rg32Float`, which is unfilterable without WebGPU's
        // `float32-filterable`, and this slot declared `Float` made Chromium
        // refuse the whole mesh bind group — "None of the supported sample types
        // (UnfilterableFloat) ... match the expected sample types (Float)" —
        // which took every 3D demo's frame to black. Reading it only with `Load`
        // does not lift that: the check is on the layout against the view's
        // format, not on how the shader gets at it.
        mesh_entries.push(BindGroupLayoutEntry {
            binding: PROBE_VISIBILITY_BINDING,
            visibility: geometry.union(ShaderStages::FRAGMENT),
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2Array,
                sample_type: SampleType::UnfilterableFloat,
            },
            count: 1,
            flags: BindingFlags::empty(),
        });
        // §2's other two pages, last of the set — see [`MRO_PAGE_BINDING`] and
        // [`EMISSIVE_PAGE_BINDING`] on why last is structural rather than tidy.
        //
        // `geometry` beside `FRAGMENT`, `D2Array` and `Float` are the normal
        // page's three answers exactly, and for its reasons: Slang's Metal
        // backend materialises every global into every entry point, WebGPU
        // compares the declared dimension against the bound view, and both
        // images are `Rgba8Unorm`-family formats that decode to filterable
        // floats.
        for binding in [MRO_PAGE_BINDING, EMISSIVE_PAGE_BINDING] {
            mesh_entries.push(BindGroupLayoutEntry {
                binding,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }
        mesh_entries.sort_by_key(|entry| entry.binding);
        let mesh_desc = BindGroupLayoutDesc {
            label: Some(MESH_LAYOUT_LABEL),
            entries: &mesh_entries,
        };
        // **This layout is at the guaranteed limit with no headroom on the
        // raster path, in both raster stages**: the vertex stage takes every
        // storage buffer a WebGPU device promises, and since bindings 1 to 5
        // gained FRAGMENT visibility for Metal's debug layer the fragment stage
        // takes the same number. A ninth in either is a renderer that cannot be
        // built in a browser or on SwiftShader, so it fails here rather than at
        // somebody else's `createPipelineLayout` — see
        // [`crcbl_hal::check_portable_storage_buffers`], which also says why the
        // mesh path's extra reads are outside the count.
        // `Some("mesh")`, which is the *pipeline* layout's label, not
        // `mesh_desc.label` — the error text reads "pipeline layout {label}
        // binds …", so naming the bind group layout there sends the reader to
        // the wrong object.
        check_portable_storage_buffers(Some("mesh"), &[&mesh_desc])?;
        let mesh_layout = device.create_bind_group_layout(&mesh_desc)?;
        rollback.bind_group_layouts.push(mesh_layout);

        // A dynamic offset must be a multiple of the device's alignment, and one
        // block has to fit inside one stride. Read from the device rather than
        // assumed, exactly as `crate::sprite_pass` does: 256 on WebGPU, 64 on a
        // typical desktop Vulkan driver.
        //
        // One stride for both blocks, sized for the larger — see
        // [`DRAW_CONSTANTS_BLOCK`]. Which of the two a bucket's block holds is
        // decided below.
        let alignment = device.caps().limits.min_uniform_buffer_offset_alignment;
        let draw_stride =
            u32::try_from(DRAW_CONSTANTS_BLOCK.next_multiple_of(alignment)).map_err(|_| {
                HalError::InvalidDescriptor(format!(
                    "min_uniform_buffer_offset_alignment is {alignment}, which no dynamic \
                         offset can express"
                ))
            })?;
        let draw_constants = device.create_buffer(&BufferDesc {
            label: Some("mesh draw constants"),
            // A block per bucket per draw region: a region's draws name their
            // own run starts, and the mesh path's block names the region's
            // argument structure. See `crcbl_shaders::draw_gen::DRAW_REGIONS`.
            size: u64::from(draw_stride)
                * u64::from(bucket_count)
                * u64::from(crcbl_shaders::draw_gen::DRAW_REGIONS),
            usage: BufferUsage::UNIFORM,
            memory: MemoryLocation::HostUpload,
        })?;
        rollback.buffers.push(draw_constants);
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

        // The occlusion placeholder, beside the shadow one and for the same
        // reason: every group of this layout has to fill
        // [`AMBIENT_OCCLUSION_BINDING`], and most of them are built before the
        // graph has an occlusion image to name.
        //
        // **Uploaded rather than cleared**, unlike the depth placeholder above,
        // and the four bytes are the whole point — see
        // [`AMBIENT_OCCLUSION_NONE`], which is where each of them is argued.
        // Left undefined this would be a random ambient scale *and* a random
        // direction to steer it along, on any frame that fell back to it.
        let ambient_occlusion_placeholder = uploads.texture(
            "ssao placeholder",
            Format::Rgba8Unorm,
            (1, 1),
            &[&[&AMBIENT_OCCLUSION_NONE]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(ambient_occlusion_placeholder);

        // The contact-shadow placeholder, beside the occlusion one and on its
        // terms exactly: every group of this layout has to fill
        // [`CONTACT_SHADOW_BINDING`], and most of them are built before the graph
        // has a contact-shadow image to name. `0xFF` is `1.0` through `R8Unorm`,
        // so a fragment that reads this one is a fragment the sun reaches
        // unobstructed.
        let contact_shadow_placeholder = uploads.texture(
            "contact shadow placeholder",
            Format::R8Unorm,
            (1, 1),
            &[&[&[CONTACT_SHADOW_NONE]]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(contact_shadow_placeholder);

        // The probe-visibility placeholder, on the two above it's terms: every
        // group of this layout has to fill [`PROBE_VISIBILITY_BINDING`], and
        // nothing has been captured when they are built. One texel of
        // [`probe_visibility_none`], which no surface is further away than, so a
        // probe read through it keeps all of its weight.
        let probe_visibility_placeholder = uploads.texture(
            "probe visibility placeholder",
            Format::Rg32Float,
            (1, 1),
            &[&[&probe_visibility_none()]],
            ImageViewType::D2Array,
        )?;
        rollback.textures.push(probe_visibility_placeholder);

        // The split-sum `DFG` table, uploaded once and read by every frame this
        // renderer will draw — `crcbl_shaders::dfg` is where it is integrated,
        // committed and encoded, and `SPECULAR_ALBEDO_BINDING` is where it lands.
        //
        // **Cooked bytes rather than a computed image**: the integrator
        // importance-samples a lobe, which is `sin`, `cos` and a `powf`, and this
        // engine's goldens are compared across four backends with no tolerance.
        // Baking here would be four slightly different tables.
        //
        // **Every view's reflection march reads this same image** for its own
        // split-sum scale and bias — see `Ssr::dfg` — rather than uploading a
        // second copy of the same bytes per view.
        let specular_dfg = uploads.texture(
            "dfg table",
            // Two bytes of fixed point per channel, high byte first — see
            // `crcbl_shaders::dfg::PAIR_TEXEL_BYTES`, which argues why this is
            // not the `Rg16Float` the format's own doc anticipated.
            Format::Rgba8Unorm,
            (DFG_SIZE_U32, DFG_SIZE_U32),
            &[&[&dfg::pair_texels()]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(specular_dfg);

        // The area lights' fit, beside it and on its terms — cooked bytes for
        // the same reason, and `Rgba16Float` rather than fixed point because
        // these are matrix entries rather than shares of arriving light.
        // `crcbl_shaders::ltc::LTC_TEXEL_BYTES` argues the format.
        let ltc_table = uploads.texture(
            "ltc table",
            Format::Rgba16Float,
            (LTC_SIZE_U32, LTC_SIZE_U32),
            &[&[&ltc::texels()]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(ltc_table);

        // The sky's prefiltered table, which only the views' reflection
        // marches and the water surface read — uploaded here rather than per
        // view, for the DFG table's reason above. Fixed point: see
        // `crcbl_shaders::sky_prefilter::PREFILTER_TEXEL_BYTES`.
        let sky_prefilter = uploads.texture(
            "sky prefilter table",
            Format::Rgba8Unorm,
            (SKY_PREFILTER_SIZE_U32, SKY_PREFILTER_SIZE_U32),
            &[&[&sky_prefilter::texels()]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(sky_prefilter);
        service();

        // **A comparison sampler, and that is the PCF.** Each
        // `SampleCmpLevelZero` returns the filtered fraction of four texels that
        // passed the test, so the shader's 3×3 kernel is nine hardware-bilinear
        // comparisons rather than nine raw fetches it averages itself.
        //
        // `Greater` for the engine's reversed-Z, exactly as the depth *test*
        // is: the receiver survives when it is nearer the light than whatever
        // the map stored. `SamplerDesc::compare` carries the same warning.
        //
        // Clamped on every axis so a receiver just outside a cascade's box
        // reads the edge rather than wrapping into the opposite corner — the
        // shader's own bounds check is what actually handles that case, and this
        // is the second line of defence one texel wide.
        let shadow_sampler = device.create_sampler(&SamplerDesc {
            label: Some("shadow comparison"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Nearest,
            address_mode: [SamplerAddressMode::ClampToEdge; 3],
            compare: Some(crcbl_hal::CompareOp::Greater),
            ..SamplerDesc::default()
        })?;
        rollback.samplers.push(shadow_sampler);

        // The pipelines every generator dispatches, the camera's and each
        // shadow cull's, compiled once here and shared — with the occlusion
        // phases, because every camera's generator is built for them.
        let draw_pipelines = rollback
            .draw_pipelines
            .insert(DrawGenPipelines::new(device, true, service)?);

        let mesh_set_layouts = [mesh_layout];
        let mesh_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("mesh"),
            bind_group_layouts: &mesh_set_layouts,
            // The camera goes in the uniform buffer above rather than here:
            // `Features::PUSH_CONSTANTS` is absent on Tier B and the seam is
            // explicit that the substitute is a data-layout decision. So this
            // file needs no tier branch at all — it has been on Tier B's shape
            // since P1, and `crate::ui_pass` is where the split actually bites.
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(mesh_pipeline_layout);

        // The colour pass's pipeline and its depth-only twin, out of one set of
        // modules — see [`MeshModules`], which is where the two shapes and the
        // reasons for them live. Both are created before either is unwrapped and
        // the modules are released between, so a failing creation leaks nothing.
        //
        // **Each shape has a twin per material side** — see
        // [`SidedPipelines`], which is where the cull modes and the reason for a
        // pipeline rather than a per-draw state live. The shadow tile clear is
        // the one exception: its triangle comes out of `SV_VertexID` and it
        // already culls nothing.
        //
        // Beside them: the cutout twin of the depth shape, which a frame whose
        // material table masks alpha is recorded with instead (see
        // [`MeshModules::depth_masked_pipeline`]); the one that resets a tile,
        // which the cadence rung needs and the attachment's load operation
        // cannot express ([`MeshModules::depth_clear_pipeline`]); and the
        // irradiance probes' reflective shadow map ([`MeshModules::rsm_pipeline`]).
        //
        // **Only what this scene can draw with is compiled.** The bucket table
        // above is final — nothing adds a material or changes a probe volume's
        // update after `build` — so `scene_modes` and the volume are the whole
        // of what any frame of this renderer will ask for. The single-sided
        // colour and depth shapes and the tile clear are built for every
        // scene; each `CullMode::None` twin only where a bucket is
        // double-sided, the cutout shape only where one masks, and the
        // reflective shadow map only where the probes are updated. An opaque,
        // single-sided scene without an updated volume, such as the demo
        // scene, compiles only those.
        //
        // **They are one [`pipeline_batch`], compiled side by side** where
        // the device allows it: on a cold driver cache each is a shader
        // compilation, and this is the build's longest run of them. `service`
        // runs before each round of the batch, or before each pipeline where the
        // batch is serial — see [`ForwardRenderer::with_scene_serviced`].
        //
        // **The camera's froxel volume and reflection march are members too**,
        // which is why this batch runs before the camera is built rather than
        // after it: each has one costly compile — the scatter pass and the
        // march — that `View::build` would otherwise make one after the other
        // beside nothing. Their layouts are created first and held by `pending`
        // until the batch has made every pipeline against them; the passes
        // themselves stay in the view, built eagerly — see
        // [`VolumetricPipelines`] and [`SsrPipelines`].
        let holds = |mode: u32| scene_modes.contains(&mode);
        // The single-sided shapes are built even where `DEPTH_MODES[0]` is not
        // held: they are the template the frame's draw lists are partitioned
        // from, and the rare scene with no opaque single-sided material pays a
        // compile each for them.
        let [_, masked, double, masked_double] = DEPTH_MODES;
        let any_double = holds(double) || holds(masked_double);
        let any_masked = holds(masked) || holds(masked_double);
        let updates_probes = scene.probes.update == ProbeUpdate::EveryFrame;
        let mut pending = Partial::new(device);
        let view_layouts = ViewPipelineLayouts::new(device, &mut pending)?;
        let modules = MeshModules::new(device, emit, culls_clusters)?;
        let layout = mesh_pipeline_layout;
        let [back, none] = MeshModules::SIDES;
        let raster = |made: Result<GraphicsPipelineHandle, HalError>| made.map(Pipeline::Graphics);
        let color = |cull| {
            raster(modules.color_pipeline(device, layout, PolygonMode::Fill, cull, "forward"))
        };
        let depth = |cull| raster(modules.depth_pipeline(device, layout, cull));
        let depth_masked = |cull| raster(modules.depth_masked_pipeline(device, layout, cull));
        let rsm = |cull| raster(modules.rsm_pipeline(device, layout, cull));
        // Each member beside whether this scene needs it, in one fixed order the
        // results are read back out of below.
        let members: [(bool, &pipeline_batch::Job<'_, _>); 9] = [
            (true, &|| color(back)),
            (any_double, &|| color(none)),
            (true, &|| depth(back)),
            (holds(double), &|| depth(none)),
            (any_masked, &|| depth_masked(back)),
            (holds(masked_double), &|| depth_masked(none)),
            (true, &|| {
                raster(modules.depth_clear_pipeline(device, layout))
            }),
            (updates_probes, &|| rsm(back)),
            (updates_probes && any_double, &|| rsm(none)),
        ];
        // The view passes' costly pair leads the batch, so it is in the first
        // round whatever a round's size, and the mesh pass's members follow it
        // into the earliest rounds left. Their other members, never timed alone
        // and taken to be cheap, trail every mesh member. A view made later
        // lists the same members alone — see [`ViewPipelineLayouts`].
        let leading = view_layouts.leading(device);
        let trailing = view_layouts.trailing(device);
        let jobs: Vec<&pipeline_batch::Job<'_, _>> = leading
            .iter()
            .map(|job| job as &pipeline_batch::Job<'_, _>)
            .chain(
                members
                    .iter()
                    .filter_map(|(needed, job)| needed.then_some(*job)),
            )
            .chain(
                trailing
                    .iter()
                    .map(|job| job as &pipeline_batch::Job<'_, _>),
            )
            .collect();
        let mut made = pipeline_batch::create_listed(device, service, &jobs).into_iter();
        let mut next = || {
            made.next()
                .unwrap_or_else(|| unreachable!("one result per job"))
        };
        let leading = leading.each_ref().map(|_| next());
        let results: [Option<Result<Pipeline, HalError>>; 9] =
            members.map(|(needed, _)| needed.then(&mut next));
        let trailing = trailing.each_ref().map(|_| next());
        modules.destroy(device);
        // Register every successful creation before propagating any error.
        // Results later in this batch may own pipelines even when the first
        // result failed; dropping an unvisited Result does not release a HAL
        // handle. The outer rollback owns the mesh pass's until build
        // succeeds, and `pending` the view passes' until each set is whole.
        for pipeline in results.iter().flatten().flatten() {
            rollback.pipelines.push(pipeline.graphics());
        }
        let ViewPipelines { volumetric, ssr } = view_layouts.finish(pending, leading, trailing)?;
        rollback.volumetric_pipelines = Some(volumetric);
        rollback.ssr_pipelines = Some(ssr);
        let [
            mesh_single,
            mesh_double,
            shadow_single,
            shadow_double,
            depth_masked_single,
            depth_masked_double,
            shadow_clear_pipeline,
            rsm_single,
            rsm_double,
        ] = results.map(|result| result.map(|made| made.map(Pipeline::graphics)).transpose());
        let built = |single: Option<GraphicsPipelineHandle>, double| {
            single.map(|single| SidedPipelines { single, double })
        };
        let mesh_pipeline = built(mesh_single?, mesh_double?).unwrap_or_else(|| {
            unreachable!("the colour pass's single-sided shape is always built")
        });
        let shadow_pipeline = built(shadow_single?, shadow_double?)
            .unwrap_or_else(|| unreachable!("the depth pass's single-sided shape is always built"));
        let depth_masked_pipeline = built(depth_masked_single?, depth_masked_double?);
        let shadow_clear_pipeline = shadow_clear_pipeline?
            .unwrap_or_else(|| unreachable!("the tile clear is always built"));
        let rsm_pipeline = built(rsm_single?, rsm_double?);

        // --- the camera ---
        //
        // Everything the camera's picture needs of its own, built against the
        // scene resources above — see [`view`], which is where the line between
        // the two is drawn. Into the rollback whole as soon as it exists, so a
        // failure further down releases it with everything else.
        let slot_pages = vec![page_bindings; instance_buffers.len()];
        rollback.primary = Some(View::build(
            device,
            uploads,
            &ViewInputs {
                id: ViewId::PRIMARY,
                effects: RenderEffects::all(),
                // What the first frame resolves to unless a caller moves the
                // request before it: the default request against the device
                // effects this build hands the renderer below.
                expected: EffectRequest::default().resolve(RenderEffects::all()),
                // A renderer is built at full render scale; a caller that lowers
                // it before the first frame — a saved setting — has that
                // frame build the upscale.
                expected_upscale: false,
                background: ViewBackground::Scene,
                lighting: ViewLighting::Scene,
                target_format,
                emit,
                instances: &instance_buffers,
                mesh_table,
                draw_pipelines,
                bucket_meshes: &bucket_meshes,
                bucket_modes: &bucket_modes,
                bucket_clusters: &bucket_clusters,
                bucket_cluster_bases: &bucket_cluster_bases,
                mesh_levels: &mesh_levels,
                level_groups: &level_groups,
                level_meshes: &level_meshes,
                instance_capacity: scene.capacities.instances,
                light_capacity: scene.capacities.lights,
                clusters: rollback.clusters.as_ref(),
                task_lanes: view::task_lanes(culls_clusters),
                mesh_layout,
                vertices,
                draw_constants,
                materials: material_buffer,
                pages: &slot_pages,
                probes: &probe_buffers,
                specular_dfg: specular_dfg.view,
                ltc_table: ltc_table.view,
                sky_prefilter: sky_prefilter.view,
                shadow_map: shadow_atlas_view,
                shadow_sampler,
                ambient_occlusion: ambient_occlusion_placeholder.view,
                contact_shadow: contact_shadow_placeholder.view,
                probe_visibility: probe_visibility_placeholder.view,
            },
            // Compiled in the mesh pass's batch above, and the view's from here.
            ViewPipelines {
                volumetric: rollback
                    .volumetric_pipelines
                    .take()
                    .unwrap_or_else(|| unreachable!("the mesh batch made the volume's set")),
                ssr: rollback
                    .ssr_pipelines
                    .take()
                    .unwrap_or_else(|| unreachable!("the mesh batch made the march's set")),
            },
            service,
        )?);
        let primary = rollback.primary.as_ref().expect("just stored");

        // Written here and never again: **which word holds** a bucket's run
        // start is fixed by the bucket table and the capacity, and both are
        // fixed at build. What varies per frame is where the run starts and how
        // much of it is filled, and the GPU writes both — the start into that
        // word, the count into the bucket's indirect arguments. See
        // `mesh.slang`'s header for why the block names a word rather than
        // carrying the start.
        //
        // Taken from the camera's generator and bound for every generator's
        // draws: the shadow culls and every secondary view are built from the
        // same table and the same capacity, so `bucket_start_word` answers the
        // same for all of them.
        let draws = &primary.draws;
        let mut bucket_constants = vec![0u32; bucket_meshes.len()];
        // **Every draw region's copy**, region 0's at the offsets
        // `bucket_constants` records and each further region a bucket count of
        // strides behind the one before: a region's draw reads its own run
        // start and — on the mesh path — its own argument structure, and the
        // two are the only words a region changes. See
        // `crcbl_shaders::draw_gen::DRAW_REGIONS`.
        for (region, (bucket, index)) in
            (0..crcbl_shaders::draw_gen::DRAW_REGIONS).flat_map(|region| {
                (0..bucket_count).map(move |bucket| (region, (bucket, bucket as usize)))
            })
        {
            let offset = (region * bucket_count + bucket) * draw_stride;
            if region == 0 {
                bucket_constants[index] = offset;
            }
            let start_at = draws.region_start_word(region, bucket);
            // The mesh path's block says three more things — where this
            // bucket's mesh's clusters are, how many it has, and which element
            // of the indirect arguments holds its instance count — because a
            // dispatch carries none of them and a `draw_indexed_indirect` does
            // not need them. All three are fixed when the bucket table is,
            // exactly like `start_at`.
            let block = if emit.is_mesh() {
                crcbl_shaders::meshlet::ClusterDrawConstants {
                    start_at,
                    cluster_base: bucket_cluster_bases[index],
                    cluster_count: bucket_clusters[index],
                    // The region's argument structure, which is where this
                    // region's instance count is.
                    bucket: region * bucket_count + bucket,
                    // The same number the draw-argument pass indexes the state
                    // with, taken from the object that owns the buffer rather
                    // than recomputed from the group table — the two indexing it
                    // differently is a cluster reading another instance's
                    // decision.
                    group_stride: draws.group_stride(),
                    // Where the group records are in the table buffer, from the
                    // object that packed it — the screen-error heatmap's one
                    // input that is not already in the frame block. Taken from
                    // `DrawGen` rather than recomputed here for `group_stride`'s
                    // reason: two spellings of one offset is an overlay reading
                    // another region's words as a group.
                    level_groups_at: draws.table_offsets().level_groups_at,
                    // The same two numbers again as words of that buffer,
                    // which is where a draw that is not the first of a ranged
                    // call reads them — `mesh_cluster.slang`'s "One call for
                    // a range of buckets". This bucket's, not the region's
                    // argument structure's: the tables hold one word a bucket.
                    cluster_base_at: draws.table_offsets().bucket_cluster_bases_at + bucket,
                    cluster_count_at: draws.table_offsets().bucket_clusters_at + bucket,
                    // Where this bucket's task chunks start in this region,
                    // and where the region's end: what a flat call binding
                    // this block searches between — `mesh_cluster.slang`'s
                    // `taskMain`.
                    chunk_starts_at: draws.chunk_start_word(region, bucket),
                    chunk_starts_end: draws.chunk_start_word(region, bucket_count),
                }
                .to_bytes()
                .to_vec()
            } else {
                // **The bucket's mesh, which is not always the drawn instance's.**
                // A uniform cut selects one of a DAG's levels and each level is
                // a mesh table entry of its own, so this is what says which
                // geometry the draw's index range belongs to; the instance goes
                // on naming level 0. See `mesh::DrawConstants::mesh`.
                mesh::DrawConstants {
                    start_at,
                    mesh: bucket_meshes[index],
                    mesh_at: draws.bucket_mesh_word(bucket),
                }
                .to_bytes()
                .to_vec()
            };
            device.write_buffer(draw_constants, u64::from(offset), &block)?;
        }

        let region_step = RegionStep {
            constants: bucket_count * draw_stride,
            args: draws.args_region_offset(1),
            counts: draws.counts_region_offset(1),
        };

        // §3.3's cull, once per cascade and once per shadowed light. Each gets
        // its own `DrawGen` and therefore its own frustum, survivor list and
        // indirect arguments — which is what "one cull dispatch per cascade
        // against the same instance/geometry pools" means, and why the instance
        // ring and the mesh table below are the same handles the camera's cull
        // was given.
        //
        // **One per light rather than one per tile**, which is topic 18's fourth
        // decision and what `SHADOW_CULLS` is: a point light's six faces cull
        // against the light's sphere once and draw that one visible set through
        // six matrices.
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
                    instances: &instance_buffers,
                    mesh_table,
                    bucket_meshes: &bucket_meshes,
                    bucket_modes: &bucket_modes,
                    bucket_clusters: &bucket_clusters,
                    bucket_cluster_bases: &bucket_cluster_bases,
                    mesh_levels: &mesh_levels,
                    level_groups: &level_groups,
                    level_meshes: &level_meshes,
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
        // camera's are above: the pool they came from is the rollback's now.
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
                    // `ForwardRenderer::shadow_selection`.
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

        // --- the tonemap pass ---
        let tonemap_entries = [
            BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 1,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::Sampler { comparison: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The exposure — see [`set_exposure`](Self::set_exposure). A uniform
            // buffer rather than a push constant, which is [`crate::ui_pass`]'s
            // decision restated: WebGPU has no push constants at all, so a range
            // here would split this pass into a tier A and a tier B form —
            // two layouts, two buffers and, because one Slang entry point reads
            // either a `[[vk::push_constant]]` block or a `[[vk::binding]]`ed
            // one and never both, a second copy of `tonemap.slang`. Four bytes
            // once a frame do not buy that.
            //
            // `FRAGMENT` alone, and the artifact agrees: `spirv/tonemap.spv`
            // lists `%params` in the fragment `OpEntryPoint`'s interface and not
            // in the vertex one, because the vertex stage generates three
            // corners out of `SV_VertexID` and reads nothing.
            BindGroupLayoutEntry {
                binding: 2,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The measured exposure — see [`crate::exposure`]. **Bound on every
            // frame, whether or not anything measured**, because a binding that
            // comes and goes is a second pipeline layout and a second group
            // cache keyed on which one is live, to save four bytes. The block
            // above carries the switch that decides whether the shader reads it.
            BindGroupLayoutEntry {
                binding: 3,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::StorageBuffer {
                    // Written by `exposure.slang`'s reduce and read here —
                    // `StructuredBuffer` in this shader, which is the truth
                    // rather than a hint.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ];
        let tonemap_desc = BindGroupLayoutDesc {
            label: Some("tonemap scene"),
            entries: &tonemap_entries,
        };
        check_portable_storage_buffers(Some("tonemap"), &[&tonemap_desc])?;
        let tonemap_layout = device.create_bind_group_layout(&tonemap_desc)?;
        rollback.bind_group_layouts.push(tonemap_layout);
        let tonemap_set_layouts = [tonemap_layout];
        let tonemap_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("tonemap"),
            bind_group_layouts: &tonemap_set_layouts,
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(tonemap_pipeline_layout);
        let tonemap_vertex = entry(&TONEMAP, Stage::Vertex)?;
        let tonemap_fragment = entry(&TONEMAP, Stage::Fragment)?;
        let tonemap_module = device.create_shader_module(&ShaderModuleDesc {
            label: Some("tonemap.slang"),
            spirv: TONEMAP.spirv(),
            wgsl: TONEMAP.wgsl(),
            msl: TONEMAP.msl(),
            // A container per entry point, for the reason the mesh module above
            // gives.
            dxil: &TONEMAP.dxil_containers(),
        })?;
        let tonemap_targets = [ColorTargetState::opaque(target_format)];
        let tonemap_pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("tonemap"),
            layout: tonemap_pipeline_layout,
            vertex: ShaderEntry {
                module: tonemap_module,
                entry_point: tonemap_vertex,
            },
            fragment: Some(ShaderEntry {
                module: tonemap_module,
                entry_point: tonemap_fragment,
            }),
            // The full-screen triangle is deliberately oversized, so two of its
            // vertices are outside the viewport and its winding is not worth
            // reasoning about. `CullMode::None` is the honest setting.
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &tonemap_targets,
        });
        device.destroy_shader_module(tonemap_module);
        let tonemap_pipeline = tonemap_pipeline?;
        rollback.pipelines.push(tonemap_pipeline);
        service();

        // Nearest, not linear: see `tonemap.slang` on why a 1:1 blit must not
        // leave a golden image depending on two rasterisers agreeing about
        // texel-centre arithmetic.
        let sampler = device.create_sampler(&SamplerDesc {
            label: Some("tonemap scene"),
            mag_filter: FilterMode::Nearest,
            min_filter: FilterMode::Nearest,
            mip_filter: FilterMode::Nearest,
            address_mode: [SamplerAddressMode::ClampToEdge; 3],
            ..SamplerDesc::default()
        })?;
        rollback.samplers.push(sampler);

        // No field, so no pass: the frame every caller of this type drew
        // before grass existed. The two calm wind layers are one texel each
        // and are what makes a field with no weather set still.
        //
        // **Before the literal below, not inside it**: the literal moves the
        // camera, the shared draw pipelines and the pools out of the rollback,
        // so a failure inside it would leak them. `GrassScene::new` releases
        // its own half on failure, and the literal then has nothing that can
        // fail.
        let grass = GrassScene::new(device, uploads, FRAMES_IN_FLIGHT)?;

        Ok(Self {
            pool: rollback
                .pool
                .take()
                .unwrap_or_else(|| unreachable!("the pool was placed in the rollback above")),
            bucket_constants,
            region_step,
            bucket_modes,
            instances: rollback
                .instances
                .take()
                .unwrap_or_else(|| unreachable!("the pool was placed in the rollback above")),
            mesh_ids,
            skinnable_meshes,
            skinned_instances: Vec::new(),
            materials: rollback
                .materials
                .take()
                .unwrap_or_else(|| unreachable!("the table was placed in the rollback above")),
            material_ids,
            probes: rollback
                .probes
                .take()
                .unwrap_or_else(|| unreachable!("the table was placed in the rollback above")),
            probe_volume: scene.probes.volume,
            base_color_page,
            normal_page,
            mro_page,
            emissive_page,
            page_extents,
            page_layers,
            base_color_sampler,
            anisotropy,
            // Every slot's groups were just built naming these.
            slot_pages: vec![page_bindings; FRAMES_IN_FLIGHT],
            retired_pages: Vec::new(),
            // No frame has been recorded yet, and the counters say so rather
            // than reporting the count a frame *would* have.
            recorded_draws: 0,
            emit,
            range_limit,
            clusters: rollback.clusters.take(),
            culls_clusters,
            draw_constants,
            mesh_clusters,
            // One entry per description mesh, each holding one bucket per level,
            // where the cull pass takes a uniform cut — and nothing at all where
            // the amplification stage takes a per-cluster one. Read off the
            // bucket table that was actually built rather than re-derived from
            // the path.
            mesh_level_buckets: if emit.is_mesh() {
                Vec::new()
            } else {
                residents
                    .iter()
                    .enumerate()
                    .map(|(index, resident)| {
                        let base = bucket_bases[index];
                        (base..base + resident.levels.len())
                            .map(|bucket| {
                                u32::try_from(bucket)
                                    .unwrap_or_else(|_| unreachable!("a table of a few buckets"))
                            })
                            .collect()
                    })
                    .collect()
            },
            lod_error_budget: LOD_ERROR_BUDGET,
            lod_hold_ratio: LOD_HOLD_RATIO,
            // Overwritten by the first `begin_frame`, which is the only thing
            // that can know the viewport.
            shadow_lod_params: [0.0, 0.0, 0.0],
            extra_lights: Vec::new(),
            primary: rollback
                .primary
                .take()
                .unwrap_or_else(|| unreachable!("the camera was placed in the rollback above")),
            draw_pipelines: rollback
                .draw_pipelines
                .take()
                .unwrap_or_else(|| unreachable!("built ahead of the camera")),
            views: Vec::new(),
            draw_tables: DrawTables {
                bucket_meshes,
                bucket_clusters,
                bucket_cluster_bases,
                mesh_levels,
                level_groups,
                level_meshes,
                instance_capacity: scene.capacities.instances,
                light_capacity: scene.capacities.lights,
            },
            frame_serial: 0,
            frame_scene: None,
            frame: 0,
            mesh_layout,
            mesh_pipeline_layout,
            mesh_pipeline,
            // Off, and unbuilt, on the ground grid's terms below: the wireframe
            // view is opt-in, so a caller that never asks for one draws the
            // frame it drew before `set_wireframe` existed.
            wireframe_pipeline: None,
            wireframe_on: false,
            occlusion_culling: OcclusionCulling::OFF,
            point_face_culls: true,
            skinning_culls: true,
            skin_shadow_reach: Vec::new(),
            skin_cull: skin_cull::SkinCull::default(),
            skinned_skipped: 0,
            shadow_view_tamper: None,
            // Off, on the line above's terms: the normals view is opt-in, so a
            // caller that never asks for one draws the frame it drew before
            // `set_normals_view` existed. It builds nothing, so there is no
            // second field here.
            normals_view: false,
            // Off on the same terms, and "off" here is a density of zero: the
            // shader's composite is exactly the identity there, so a caller who
            // never calls `set_fog` gets the frame byte for byte.
            fog: Fog::NONE,
            sky: Sky::NONE,
            atmosphere: None,
            sky_view: None,
            sky_view_build: None,
            lod_view: false,
            heatmap: false,
            occlusion_view: false,
            motion_view: false,
            bent_normal_view: false,
            cascade_view: false,
            atlas_view: false,
            // Following the camera, on the line above's terms: the selection eye
            // is the camera's until a caller pins it, so a renderer nobody calls
            // `set_frozen_selection_eye` on hands `begin_frame` exactly what it
            // handed before this field existed.
            frozen_selection_eye: None,
            shadow_atlas,
            shadow_atlas_view,
            shadow_placeholder,
            shadow_placeholder_view,
            shadow_sampler,
            shadow_pipeline,
            depth_masked_pipeline,
            shadow_clear_pipeline,
            rsm_pipeline,
            probe_gather,
            probe_update: scene.probes.update,
            // Overwritten by the first `begin_frame`, which is the only reader's
            // only source. Zero is the honest placeholder: no cascade has been
            // fitted yet, and a gather recorded against it would scale by zero
            // rather than by a number nobody chose.
            cascade_reach: 0.0,
            // Nothing has been fitted before the first `begin_frame`.
            rsm_cull_ready: false,
            sun_color: Vec3::ZERO,
            shadow_draws: std::mem::take(&mut rollback.shadow_draws),
            shadow_uniforms,
            shadow_prepare_views: Vec::new(),
            shadow_prepare_culls: Vec::new(),
            shadow_groups,
            shadow_selection,
            shadow_lights: shadow::Selection::default(),
            // Nothing has drawn the atlas, so the first frame draws every group
            // whatever it is asked for — which is also what gives the image a
            // defined content before anything samples it. A record is never
            // empty, so the first frame's is a change and takes every id past
            // the zero below it.
            shadow_group_inputs: vec![Vec::new(); SHADOW_CULLS],
            shadow_group_id: vec![0; SHADOW_CULLS],
            shadow_group_writes: vec![0; SHADOW_CULLS],
            shadow_footprints: Vec::new(),
            shadow_dag_elements: std::collections::BTreeSet::new(),
            shadow_written: Vec::new(),
            shadow_moved: Vec::new(),
            shadow_pass_id: 0,
            shadow_pass_ran: Arc::new(AtomicU64::new(0)),
            shadow_pending: None,
            // A reach of zero, so every centre on the first frame is further
            // from what the image holds than the nothing it holds reaches —
            // which is the reset that frame should be.
            shadow_group_held: vec![(0, Vec3::ZERO, 0.0); SHADOW_CULLS],
            shadow_group_redrawn: vec![false; SHADOW_CULLS],
            shadow_atlas_layout: None,
            shadow_atlas_cached: false,
            shadow_cadence_reset: false,
            shadow_faces_redrawn: 0,
            shadow_cadence_request: None,
            shadow_atlas_clears: true,
            shadow_frame: 0,
            // [`FRAMES_IN_FLIGHT`], the number every other ring here is sized
            // by, so a slot has been through the whole loop before it is read.
            // `culls_clusters` rather than the device's feature bits: what
            // decides whether the cluster word is a count is whether *this
            // renderer* built an amplification stage.
            cull_stats: CullStatsRing::new(device, FRAMES_IN_FLIGHT, culls_clusters),
            tonemap_layout,
            tonemap_pipeline_layout,
            tonemap_pipeline,
            sampler,
            // The value `tonemap.slang`'s `EXPOSURE` constant held, so a
            // renderer nobody has called `set_exposure` on writes the frame it
            // wrote before the block existed.
            exposure: tonemap::DEFAULT_EXPOSURE,
            exposure_adaptation: None,
            // And the filmic roll-off over it: this renderer shades in linear
            // HDR, so a view that has asked for nothing gets the operator that
            // range was shaded for.
            tonemap_curve: tonemap::TonemapCurve::Aces,
            target_format,
            ambient_occlusion_placeholder,
            contact_shadow_placeholder,
            probe_visibility_placeholder,
            // Nothing has been captured, so every frame drawn before
            // `capture_probe_visibility` reads the placeholder and weighs every
            // probe at one — which is the frame this renderer drew before the
            // maps existed.
            probe_visibility: None,
            probe_occluders,
            specular_dfg,
            ltc_table,
            sky_prefilter,
            shadow_group_entries,
            // Off, and unbuilt: the grid is opt-in, so a caller that never asks
            // for one draws the frame it drew before this module existed.
            ground_grid: None,
            ground_grid_on: false,
            // Empty, and unbuilt: nothing has appended a segment, so this
            // renderer records the frame it recorded before the layer existed.
            debug_draw: DebugDraw::default(),
            // Unbuilt: no frame has shown the atlas — see the field.
            atlas_viewer: None,
            frame_atlas_view: false,
            // Full resolution, which is the frame every caller of this type drew
            // before there was a knob — see [`Self::set_render_scale`].
            render_scale: 1.0,
            frame_render_scale: 1.0,
            // The default stack the view wants, no quality clamp and no
            // override, which resolves to every effect this device permits but
            // the lens one — the frame every caller of this type drew before
            // there were toggles. See [`RenderEffects::DEFAULT_STACK`].
            effect_request: EffectRequest::default(),
            device_effects: RenderEffects::all(),
            frame_effects: RenderEffects::DEFAULT_STACK,
            // What the switch says today, so a renderer built and never opened
            // still describes the frame it would draw. `begin_frame` reads it
            // again for the frame it opens.
            frame_ssao_blurs: crate::ssao::blur_passes(),
            // No frame has been recorded yet, on `recorded_draws`' terms.
            recorded_fullscreen: 0,
            // No frame has been recorded yet, on `recorded_fullscreen`'s terms.
            recorded_debug_draw: 0,
            recorded_tile_clears: 0,
            // No bodies, so no pass: the frame every caller of this type drew
            // before water existed. Nothing is allocated until a body is set.
            water: WaterBodies::new(FRAMES_IN_FLIGHT),
            recorded_water_draws: 0,
            grass,
            // No frame has begun.
            frame_grass: None,
            wind: crcbl_shaders::wind::WindParams::default(),
            recorded_grass_draws: 0,
            // The build's own batch joins once it is submitted, which is after
            // this returns — see `build_on_path`.
            uploads_in_flight: Vec::new(),
        })
    }

    /// Builds a full-screen-triangle pipeline out of `shader`'s vertex and
    /// fragment entry points.
    ///
    /// One helper because every post pass in this crate wants the same
    /// pipeline — the tonemap's, `ssao`'s, `ssao-blur`'s, `ssr`'s and the rest —
    /// differing in the module, the layout and the target format alone. The
    /// tonemap's stays written out where it is: it is the one that carries the
    /// *why* of the shape, and this is the shape repeated.
    ///
    /// The module is destroyed before the pipeline result is unwrapped, so a
    /// failing creation leaks nothing.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the manifest lookup, the module or the pipeline.
    fn build_fullscreen(
        device: &dyn Device,
        label: &str,
        shader: &crcbl_shaders::Shader,
        layout: PipelineLayoutHandle,
        color_targets: &[ColorTargetState],
    ) -> Result<GraphicsPipelineHandle, HalError> {
        Self::build_fullscreen_with(device, label, shader, layout, color_targets, None)
    }

    /// [`Self::build_fullscreen`] for a pass that **depth-tests** what it draws
    /// against an attachment it does not write.
    ///
    /// The state is [`DepthStencilState::equal_depth_read_only`], whose
    /// [`CompareOp::GreaterOrEqual`] is the reversed-Z pair for "the fragment's
    /// depth must equal what is already there". One caller, [`crate::sky_pass`],
    /// which emits its triangle at the far plane so that the test selects
    /// exactly the pixels no geometry covered — see that module.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the manifest lookup, the module or the pipeline.
    fn build_tested_fullscreen(
        device: &dyn Device,
        label: &str,
        shader: &crcbl_shaders::Shader,
        layout: PipelineLayoutHandle,
        color_targets: &[ColorTargetState],
        depth_format: Format,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        Self::build_fullscreen_with(
            device,
            label,
            shader,
            layout,
            color_targets,
            Some(DepthStencilState::equal_depth_read_only(depth_format)),
        )
    }

    /// The body of the two above, which differ in their depth state and in
    /// nothing else.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the manifest lookup, the module or the pipeline.
    fn build_fullscreen_with(
        device: &dyn Device,
        label: &str,
        shader: &crcbl_shaders::Shader,
        layout: PipelineLayoutHandle,
        color_targets: &[ColorTargetState],
        depth_stencil: Option<DepthStencilState>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let vertex = entry(shader, Stage::Vertex)?;
        let fragment = entry(shader, Stage::Fragment)?;
        let module = device.create_shader_module(&ShaderModuleDesc {
            label: Some(shader.source()),
            spirv: shader.spirv(),
            wgsl: shader.wgsl(),
            msl: shader.msl(),
            // A container per entry point, for the reason the mesh module gives.
            dxil: &shader.dxil_containers(),
        })?;
        let pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some(label),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: vertex,
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: fragment,
            }),
            // The triangle is deliberately oversized, so two of its vertices are
            // outside the viewport and its winding is not worth reasoning about.
            primitive: PrimitiveState::default(),
            depth_stencil,
            multisample: MultisampleState::default(),
            color_targets,
        });
        device.destroy_shader_module(module);
        pipeline
    }

    /// Builds a full-screen-triangle pipeline that writes a **depth**
    /// attachment and no colour one.
    ///
    /// [`Self::build_fullscreen`]'s shape with the two halves of that swapped:
    /// no colour target at all, and a depth state whose comparison always
    /// passes so every texel of the destination takes the value the fragment
    /// computed. The reversed-Z [`CompareOp::Greater`] every geometry pipeline
    /// in this file uses would be wrong here — this pass is not depth-testing
    /// anything, it is writing a reduction, and a test against the target's
    /// undefined contents would drop texels at random.
    ///
    /// Two callers, [`crate::hiz`] and [`crate::occlusion_cull`], and it stays
    /// a method rather than moving there because the module and the
    /// destroy-before-unwrap above are this file's, and both take it in exactly
    /// as `crate::ssao` takes the sibling.
    ///
    /// **The entry points are named**, unlike the sibling's: `hiz.slang` has a
    /// fragment stage per pyramid, and a stage looked up by kind would be
    /// ambiguous.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the module or the pipeline.
    fn build_depth_fullscreen(
        device: &dyn Device,
        label: &str,
        shader: &crcbl_shaders::Shader,
        vertex: &str,
        fragment: &str,
        layout: PipelineLayoutHandle,
        format: Format,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let module = device.create_shader_module(&ShaderModuleDesc {
            label: Some(shader.source()),
            spirv: shader.spirv(),
            wgsl: shader.wgsl(),
            msl: shader.msl(),
            dxil: &shader.dxil_containers(),
        })?;
        let pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some(label),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: vertex,
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: fragment,
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format,
                depth_write: true,
                depth_compare: CompareOp::Always,
                stencil: None,
                bias: DepthBias::default(),
            }),
            multisample: MultisampleState::default(),
            color_targets: &[],
        });
        device.destroy_shader_module(module);
        pipeline
    }

    /// Creates the geometry pool and makes every mesh of `scene` resident in it.
    ///
    /// Separate from [`ForwardRenderer::build`] because it is **self-cleaning**:
    /// the pool is not the rollback's until this has returned, so a failure
    /// between creating it and flushing the last upload releases it here.
    fn build_geometry(
        device: &dyn Device,
        queue: QueueHandle,
        scene: &SceneDesc<'_>,
        service: &mut dyn FnMut(),
    ) -> Result<(MeshPool, Vec<ResidentMesh>), HalError> {
        let mut pool = MeshPool::new(
            device,
            &MeshPoolDesc {
                label: Some("forward geometry"),
                vertex_capacity: scene.capacities.vertices,
                index_capacity: scene.capacities.indices,
                mesh_capacity: scene.capacities.meshes,
            },
        )?;
        match Self::residents(device, queue, &mut pool, scene, service) {
            Ok(residents) => Ok((pool, residents)),
            Err(error) => {
                pool.destroy(device);
                Err(error)
            }
        }
    }

    /// Creates the material table and fills it with `scene`'s rows, returning it
    /// and the id of each.
    ///
    /// Self-cleaning for the same reason [`ForwardRenderer::build_geometry`] is:
    /// the table is not the rollback's until this has returned.
    fn build_materials(
        device: &dyn Device,
        scene: &SceneDesc<'_>,
    ) -> Result<(MaterialTable, Vec<u32>), HalError> {
        let mut materials = MaterialTable::new(
            device,
            &MaterialTableDesc {
                label: Some("forward"),
                capacity: scene.capacities.materials,
            },
        )?;
        match Self::material_rows(device, &mut materials, &scene.materials) {
            Ok(ids) => Ok((materials, ids)),
            Err(error) => {
                materials.destroy(device);
                Err(error)
            }
        }
    }

    /// Inserts `rows` **in order** and returns the id of each.
    ///
    /// Split out of [`ForwardRenderer::build_materials`] only so the table can
    /// be released on a failure without the borrow that filling it takes, which
    /// is the same shape [`ForwardRenderer::residents`] has.
    ///
    /// **In order, because row 0 is not this function's to choose**: it is what
    /// [`mesh::GpuInstance::default`] names, so it is what an instance written
    /// without a material id shades with. Inserting a description's rows in any
    /// other order would move that row under every caller — see
    /// [`SceneDesc::materials`], which is where it is a caller's decision.
    fn material_rows(
        device: &dyn Device,
        materials: &mut MaterialTable,
        rows: &[mesh::GpuMaterial],
    ) -> Result<Vec<u32>, HalError> {
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            let handle = materials.insert(device, row)?;
            // The id is asked for rather than assumed, because the number an
            // instance carries is this one and nothing else knows it.
            ids.push(materials.index(handle).ok_or_else(|| {
                HalError::Backend(
                    "a material inserted into an empty table did not resolve".to_string(),
                )
            })?);
        }
        Ok(ids)
    }

    /// Uploads every mesh of `scene` and returns their mesh ids — **only** once
    /// the transfers have completed.
    ///
    /// The calls are §3.1's upload path in order: the copies are recorded and
    /// submitted against timeline values, [`MeshPool::flush`] is what makes those
    /// values pass, and [`MeshPool::mesh`] is what refuses to hand out a range
    /// before they have.
    ///
    /// **In description order**, which is what makes a mesh's table id a
    /// property of the description rather than of this loop — the second mesh
    /// uploaded is the pool's first resident at a non-zero base vertex, which is
    /// what the module docs call the one thing that can tell a working base
    /// vertex from a cancelled one.
    ///
    /// A DAG is **one upload per level**. Every level was decimated separately,
    /// so a coarser level's vertices are wherever the collapses put them and
    /// belong to no vertex of the level below — a DAG is several vertex ranges,
    /// and the pool suballocates in vertices, so several ranges means several
    /// uploads. Level 0 goes first, so every other level starts past it and the
    /// offsets a cluster carries are non-negative; that is checked rather than
    /// assumed, because the pool's free list makes no promise about where a mesh
    /// lands.
    fn residents(
        device: &dyn Device,
        queue: QueueHandle,
        pool: &mut MeshPool,
        scene: &SceneDesc<'_>,
        service: &mut dyn FnMut(),
    ) -> Result<Vec<ResidentMesh>, HalError> {
        let mut uploaded: Vec<Vec<crate::mesh_pool::MeshHandle>> =
            Vec::with_capacity(scene.meshes.len());
        for desc in &scene.meshes {
            match &desc.geometry {
                Geometry::Flat {
                    vertices,
                    indices,
                    uv_range,
                    flags,
                    ..
                } => {
                    uploaded.push(vec![pool.upload(
                        device,
                        queue,
                        &MeshUpload {
                            label: &desc.label,
                            vertices,
                            indices,
                            uv_range: *uv_range,
                            flags: *flags,
                        },
                    )?]);
                    service();
                }
                Geometry::Dag {
                    levels,
                    dag,
                    uv_range,
                    flags,
                } => {
                    let mut handles = Vec::with_capacity(levels.len());
                    for (depth, (vertices, level)) in levels.iter().zip(&dag.levels).enumerate() {
                        handles.push(pool.upload(
                            device,
                            queue,
                            &MeshUpload {
                                label: &format!("{} level {depth}", desc.label),
                                vertices,
                                indices: &level.indices(),
                                // Level 0's range for every level, which is the
                                // one the mesh path reads whichever level it
                                // draws — see `Geometry::Dag::uv_range`.
                                uv_range: *uv_range,
                                // And the description's flags for every level,
                                // for the same reason: the levels are one
                                // surface, so a tangent frame either describes
                                // all of them or none.
                                flags: *flags,
                            },
                        )?);
                        service();
                    }
                    uploaded.push(handles);
                }
            }
        }

        pool.flush(device)?;
        service();
        // The table index is the only number that leaves here — where the
        // geometry actually is reaches the GPU through the mesh table, and the
        // draw arguments are built from that table by a shader. `MeshPool::mesh`
        // is still asked, because it is the call that refuses a mesh whose
        // upload has not completed, and an id for a mesh that is not there yet
        // would be a draw of nothing.
        let resolve = |handle| match (pool.mesh(handle), pool.table_index(handle)) {
            (Some(_), Some(id)) => Ok(id),
            _ => Err(MeshPoolError::NotResident { handle }),
        };
        let base_vertex = |handle| match pool.mesh(handle) {
            Some(range) => Ok(range.base_vertex),
            None => Err(MeshPoolError::NotResident { handle }),
        };

        let mut residents = Vec::with_capacity(uploaded.len());
        for (desc, handles) in scene.meshes.iter().zip(&uploaded) {
            // **Relative to level 0's base**, because that is the base the
            // instance resolves through its mesh id and the one the stage adds
            // this on top of. A level that landed *below* level 0 would make the
            // sum wrap, so it is refused here rather than drawn as another
            // mesh's vertices. A flat mesh is one level and reads zero.
            let level_zero = base_vertex(handles[0])?;
            let mut vertex_bases = Vec::with_capacity(handles.len());
            for (depth, &handle) in handles.iter().enumerate() {
                let base = base_vertex(handle)?;
                vertex_bases.push(base.checked_sub(level_zero).ok_or_else(|| {
                    HalError::InvalidDescriptor(format!(
                        "{} level {depth} landed at vertex {base}, below level 0's \
                         {level_zero}, so its clusters cannot name their own geometry",
                        desc.label
                    ))
                })?);
            }
            residents.push(ResidentMesh {
                levels: handles
                    .iter()
                    .map(|&handle| resolve(handle))
                    .collect::<Result<_, _>>()?,
                vertex_bases,
                // Matched on the description rather than counted off `handles`,
                // so a DAG decimated to a single level is still refused: what
                // makes a mesh skinnable is that every draw of it reads one
                // vertex run, and that is a property of the geometry rather than
                // of how many levels it happened to arrive with.
                skinnable: matches!(desc.geometry, Geometry::Flat { .. }).then(|| handles[0]),
            });
        }
        Ok(residents)
    }

    /// Rotates to the next frame's uniform buffer and instance buffer, writes
    /// this frame's camera and light into the first, and uploads whatever
    /// changed into the second.
    ///
    /// Must be called once per frame, before [`ForwardRenderer::add_passes`].
    /// Separate from `add_passes` because the write happens on the CPU and the
    /// passes are recorded on the GPU timeline: fusing them would hide the ring
    /// rotation inside a function whose name says nothing about it.
    ///
    /// **It moves nothing.** Every object's transform is the caller's, written
    /// through [`ForwardRenderer::set_instance`] whenever it changes, so the
    /// transfer this records is [`InstancePool::begin_frame`]'s delta and a
    /// frame in which nothing moved uploads no instance bytes at all. The
    /// sandbox's spinning cube is one 80-byte write a frame because the sandbox
    /// spins it; a still scene is free.
    ///
    /// It also writes this frame's **cull parameters** — the camera's frustum,
    /// extracted from the very same view-projection the uniform block carries,
    /// so the pass that decides what is on screen and the pass that draws it
    /// cannot be looking at two different cameras — and zeroes the counters the
    /// two compute passes only ever add to. See [`crate::draw_gen`] on why those
    /// zeroes come from the host.
    ///
    /// # Errors
    ///
    /// [`HalError`] if the uniform buffer, the instance buffer or any of the
    /// draw-generation buffers could not be written.
    pub fn begin_frame(
        &mut self,
        device: &dyn Device,
        camera: &Camera,
        light: &DirectionalLight,
        extent: (u32, u32),
    ) -> Result<(), HalError> {
        // First, before anything this frame could release or rewrite.
        self.retire_uploads(device)?;
        // The instance pool owns the ring, so its slot is the frame index the
        // uniform buffer and the bind group below are picked with.
        self.frame = self.instances.rotate();
        self.instances.flush(device)?;
        self.begin_frame_body(device, camera, light, extent)
    }

    /// [`begin_frame`](Self::begin_frame) for a frame that **skins**: the same
    /// call with the skinning plan folded into it.
    ///
    /// It does four things in the one order that is correct, which is why it is
    /// a call and not a note in someone's docs:
    ///
    /// 1. rotates the instance ring, so the frame slot exists;
    /// 2. hands that slot and `ranges` to `skinning`, which validates them,
    ///    uploads the palettes and **moves the ping-pong** — the only place the
    ///    parity ever moves;
    /// 3. points every object placed by
    ///    [`add_skinned_instance`](Self::add_skinned_instance) at the half of its
    ///    region the parity now names;
    /// 4. uploads the instance delta, so those bases are the ones this frame
    ///    draws.
    ///
    /// Do those three and four in the other order and the objects carry the
    /// previous frame's half — a character posed one frame late, every frame,
    /// with nothing to report it. A caller never sees a parity or a table id, and
    /// so cannot get that wrong.
    ///
    /// Build `ranges` with [`SkinnedMesh::skin_range`], one per reserved region
    /// this frame animates. A frame with **no** skinned object still calls this
    /// with an empty slice — see [`Skinning::begin_frame`], whose slot would
    /// otherwise re-dispatch whichever frame last used it.
    ///
    /// [`add_skinned_passes`](Self::add_skinned_passes) is the other half, and
    /// the one that orders the dispatch before the draws.
    ///
    /// # Errors
    ///
    /// Whatever [`Skinning::begin_frame`] refuses — a joint index past its
    /// palette, a binding count that is not the region's vertex count, more than
    /// the pass was built for — and [`SkinningError::Hal`] for anything the seam
    /// refused, this renderer's own uniform and instance writes included.
    ///
    /// # Panics
    ///
    /// If `skinning` was not built with at least [`FRAMES_IN_FLIGHT`] frames:
    /// its rings are indexed by this renderer's frame slot, and
    /// [`Skinning::begin_frame`] refuses a slot it has no buffers for.
    pub fn begin_skinned_frame(
        &mut self,
        device: &dyn Device,
        skinning: &mut Skinning,
        ranges: &[SkinRange<'_>],
        camera: &Camera,
        light: &DirectionalLight,
        extent: (u32, u32),
    ) -> Result<(), SkinningError> {
        // First, on `begin_frame`'s terms.
        self.retire_uploads(device)?;
        self.frame = self.instances.rotate();
        skinning.begin_frame(device, self.frame, ranges)?;
        self.point_skinned_instances(skinning.parity());
        self.instances.flush(device)?;
        self.begin_frame_body(device, camera, light, extent)?;
        Ok(())
    }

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
    fn probe_update_runs(&self) -> bool {
        self.probe_update == ProbeUpdate::EveryFrame && rsm::enabled()
    }

    /// The six side-plane sets a point light's face culls test, or `None` for
    /// a light that is not a point — or with the face culls switched off, which
    /// is one cull against the light's box drawn into all six faces.
    ///
    /// `faces` are the light's face matrices in face order, the ones its tiles
    /// render through.
    fn point_face_planes(&self, light: &Light, faces: &[Mat4]) -> Option<crate::cull::FacePlanes> {
        if !self.point_face_culls || !matches!(light, Light::Point(_)) {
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
    fn punctual_faces(&self) -> Vec<PunctualFace> {
        if !self.probe_update_runs() {
            return Vec::new();
        }
        // A frame with the shadows switched off draws no atlas, so no group of
        // it is *redrawn* — and `begin_frame_body`'s `updater_drives_cascade_zero`
        // branch has still written every one of these views and dispatched every
        // one of these culls, for this pass to draw through.
        let updater_drives = !self.frame_effects.contains(RenderEffects::SHADOWS);
        let mut faces = Vec::new();
        for (slot, held) in self.shadow_lights.slots().iter().enumerate() {
            let Some(held) = *held else {
                continue;
            };
            if !updater_drives && !self.shadow_group_redrawn[shadow_cull(slot)] {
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

    /// Puts an object in the scene and returns the handle that names it.
    ///
    /// An instance in the pool **is** an object in the scene: the frame records
    /// a fixed number of draws and the cull pass decides which instances they
    /// walk, so adding one costs a slot in an array and not a command. It is
    /// drawn from the next [`ForwardRenderer::begin_frame`], which is what
    /// uploads it.
    ///
    /// # The index it lands at is not decoration
    ///
    /// `draw_gen.slang` keys topic 25's hysteresis state by the
    /// instance's **array index**, at `instance_index * group_stride`, and
    /// `mesh_cluster.slang`'s amplification stage reads the same address. So the
    /// record of which of a DAG's groups an object had expanded belongs to the
    /// *slot*, not to the object — and a slot that [`remove_instance`] freed is
    /// handed to the next `add_instance`, which inherits it. What that costs is
    /// one frame selected against a history that is not this object's, and the
    /// next frame's own judgement replaces it; it is never a wrong picture,
    /// because every group is judged afresh whatever the state said.
    ///
    /// That inheritance is inert while the scene holds **one** instance of a DAG
    /// mesh, which is every frame the engine has drawn so far — one instance's
    /// run has no previous occupant, and a flat mesh's
    /// [`MeshLevels`](level_select::MeshLevels) record names no groups at all, so
    /// nothing indexes the state for it. It stops being inert the moment an
    /// application places a second.
    ///
    /// [`remove_instance`]: ForwardRenderer::remove_instance
    ///
    /// # A DAG mesh needs a device that can choose a level
    ///
    /// One device shape cannot draw a [`Geometry::Dag`] mesh: a mesh stage with
    /// **no** amplification stage in front of it emits every cluster of the
    /// bucket, which for a DAG is every level at once — several overlapping
    /// copies of one surface. This does not refuse it, because it has no
    /// vocabulary for that refusal; a caller placing a DAG asks
    /// [`ForwardRenderer::selects_levels`] first, and places it only where that
    /// says yes. A flat mesh is unaffected on every path.
    ///
    /// # Errors
    ///
    /// [`InstancePoolError::PoolFull`] when the instance pool is full. It never
    /// grows — [`Capacities::instances`](crate::scene::Capacities::instances) is
    /// what a caller sizes it with.
    ///
    /// # Panics
    ///
    /// If [`InstanceDesc::mesh`] or [`InstanceDesc::material`] is past the end of
    /// the description this renderer was built from. Both are indices a caller
    /// wrote against a description it holds, so an out-of-range one is a mistake
    /// in the calling code rather than a condition the frame can be in — and the
    /// alternative is an object silently drawn as some other mesh, in some other
    /// colour.
    pub fn add_instance(
        &mut self,
        desc: &InstanceDesc,
    ) -> Result<InstanceHandle, InstancePoolError> {
        let instance = self.gpu_instance(desc);
        self.instances.insert(&instance)
    }

    /// Rewrites the object `handle` names — its mesh, its material and its
    /// transform, all three.
    ///
    /// A stale handle — one [`ForwardRenderer::remove_instance`] retired — writes
    /// nothing, rather than overwriting whatever took its slot.
    ///
    /// Takes effect at the next [`ForwardRenderer::begin_frame`], which uploads
    /// the element and nothing else: an object that did not move costs no
    /// transfer at all.
    ///
    /// # Panics
    ///
    /// On [`ForwardRenderer::add_instance`]'s terms, for the same reason.
    pub fn set_instance(&mut self, handle: InstanceHandle, desc: &InstanceDesc) {
        let mut instance = self.gpu_instance(desc);
        instance.flags |= self.kept_flags(handle);
        self.instances.set(handle, &instance);
    }

    /// The bits of `handle`'s record a rewrite of it keeps: its hidden views
    /// and whether it casts — see [`ForwardRenderer::set_instance_views`] and
    /// [`ForwardRenderer::set_instance_casts_shadow`]. Zero for a stale
    /// handle, whose rewrite writes nothing anyway.
    fn kept_flags(&self, handle: InstanceHandle) -> u32 {
        self.instances.get(handle).map_or(0, |record| {
            record.flags
                & (mesh::GpuInstance::HIDDEN_VIEWS_MASK | mesh::GpuInstance::CASTS_NO_SHADOW)
        })
    }

    /// Sets whether `handle` casts a shadow. Every instance starts casting.
    ///
    /// **Every shadow map and nothing else**: an instance that casts none is
    /// rejected by the cull of the sun's cascades and of every shadowed light,
    /// on every geometry path, so it lands in no tile of the atlas — and in no
    /// reflective shadow map, which draws those same culls' survivors, so it
    /// bounces no light into the probes either. Every camera still draws it,
    /// and it still receives the shadows the rest of the scene casts.
    ///
    /// What a model drawn for an icon wants, placed where the scene's sun can
    /// see it: see [`ViewBackground::Transparent`] and
    /// [`set_instance_views`](Self::set_instance_views).
    ///
    /// A change redraws every shadow map whose cull the instance could be kept
    /// by, because it is a write [`InstancePool::take_written`] names. Not a
    /// move, on
    /// [`set_instance_views`](Self::set_instance_views)' terms, and a stale
    /// handle is ignored.
    pub fn set_instance_casts_shadow(&mut self, handle: InstanceHandle, casts: bool) {
        if let Some(record) = self.instances.get(handle) {
            let flags = if casts {
                record.flags & !mesh::GpuInstance::CASTS_NO_SHADOW
            } else {
                record.flags | mesh::GpuInstance::CASTS_NO_SHADOW
            };
            self.instances.set_flags(handle, flags);
        }
    }

    /// Whether `handle` casts a shadow, or `None` for a stale handle.
    #[must_use]
    pub fn instance_casts_shadow(&self, handle: InstanceHandle) -> Option<bool> {
        self.instances
            .get(handle)
            .map(|record| record.flags & mesh::GpuInstance::CASTS_NO_SHADOW == 0)
    }

    /// Takes the object `handle` names back out of the scene, freeing its slot.
    ///
    /// **A removal is a cleared live bit, not a skipped draw**, because the frame
    /// no longer records a draw per object: `cull.slang` asks whether an instance
    /// is live before it reads anything else, so removing an object and culling
    /// it off screen take the same path out of the frame. An instance left in the
    /// pool would be drawn wherever its transform put it.
    ///
    /// A stale handle removes nothing. Takes effect at the next
    /// [`ForwardRenderer::begin_frame`], on
    /// [`ForwardRenderer::set_instance`]'s terms.
    pub fn remove_instance(&mut self, handle: InstanceHandle) {
        self.instances.remove(handle);
    }

    /// Captures a visibility map for every probe, from the static geometry
    /// standing in the scene right now.
    ///
    /// The probe visibility rung: each probe records how far
    /// away the nearest surface is in every direction, and `mesh.slang`'s
    /// `probe_irradiance` then weighs each of a fragment's eight probes by
    /// whether it can *see* that fragment — so a probe on the far side of a wall
    /// contributes nothing and a room stops lighting the room next door.
    /// This crate's own `probe_capture` module is the pass, `probe_visibility`
    /// is the geometry it draws, and [`crcbl_shaders::probe_visibility`] is the
    /// format.
    ///
    /// # Call it once, after the scene's walls are placed
    ///
    /// **A description carries no instances** — [`SceneDesc`] is meshes,
    /// materials, a page and the probe rows, and the objects arrive afterwards
    /// through [`ForwardRenderer::add_instance`] — so there is nothing for a
    /// capture inside [`ForwardRenderer::with_scene`] to be about. This is the
    /// call that has the room in it, and an application makes it once its static
    /// geometry is placed.
    ///
    /// A caller that never makes it draws exactly the frame this renderer drew
    /// before the maps existed: every group names the one-texel placeholder,
    /// which no surface is further away than, and every probe keeps all of its
    /// weight.
    ///
    /// **It is a capture of geometry and not a bake of light.** Nothing about
    /// the lights is recorded, every one of them still moves, and the rows the
    /// probes carry are untouched.
    ///
    /// # What it sees, and what it does not
    ///
    /// Every instance live in the pool when it is called, at the transform it
    /// then has, rasterised from its mesh's level-0 triangles into six 90°
    /// faces per probe. Objects that move
    /// afterwards keep the occlusion they had here, which is the accepted limit
    /// this technique has everywhere it is used — a probe volume is about the
    /// walls. Recapturing after a wall moves is this call again.
    ///
    /// **The device must be idle.** The previous capture's image is released
    /// here, and a frame in flight may still be reading it.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the capture. The previous maps are kept on the failing
    /// path, so a renderer that has captured once and then failed goes on
    /// drawing with what it had.
    pub fn capture_probe_visibility(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
    ) -> Result<(), HalError> {
        let placed: Vec<crate::probe_visibility::Occluder> = self
            .instances
            .live()
            .into_iter()
            .map(|record| crate::probe_visibility::Occluder {
                mesh: record.mesh,
                transform: Mat4::from_cols_array(&record.transform),
            })
            .collect();
        let Some(uploaded) = crate::probe_capture::capture(
            device,
            queue,
            &self.probe_volume,
            &self.probe_occluders,
            &placed,
        )?
        else {
            // No probes, or nothing placed for a map to be about. Leaving the
            // placeholder bound is the honest answer, and it is what a scene
            // with no probes has always read.
            return Ok(());
        };
        // The cached groups name the view this replaces, so they go before it
        // does — a bind group outliving the image it names is a validation
        // error on every backend that checks, and a use-after-free on the ones
        // that do not.
        for slot in &mut self.primary.screen_channel_groups {
            if let Some((_, stale)) = slot.take() {
                device.destroy_bind_group(stale);
            }
        }
        if let Some(previous) = self.probe_visibility.replace(uploaded) {
            previous.destroy(device);
        }
        Ok(())
    }

    /// Re-centres the irradiance clipmap on `point` by whole probe steps, and
    /// captures the probes the step exposed.
    ///
    /// The irradiance probes' scrolling: each level moves a whole
    /// number of its own probe spacings towards `point`, so the probes that stay
    /// inside it stand exactly where they stood and go on being addressed at the
    /// rows they already had — and only the slabs the step brought in are
    /// captured. Answers how many rows that was, which is **zero for the
    /// ordinary frame**: the point has to travel half a probe spacing before the
    /// nearest whole step changes at all.
    ///
    /// [`ProbeVolume::follow`](crcbl_shaders::probe::ProbeVolume::follow) is the
    /// rule and `exposed` beside it is the invalidation; this is the two of them
    /// plus the device work they imply — the visibility maps of the exposed
    /// rows, and the position table the reflective-shadow-map gather reads.
    ///
    /// # A volume authored to cover its whole world does not move
    ///
    /// The steps are the ones that centre a level on `point`, and a caller whose
    /// volume is already the world it is in wants none of them — so a caller
    /// passes the point it wants the *centre* at rather than the camera outright
    /// when the two differ. `apps/lantern` and `apps/shard` are that case and
    /// their own modules say so.
    ///
    /// # A step stalls, and a frame that does not step costs a comparison
    ///
    /// The recapture is [`ForwardRenderer::capture_probe_visibility`]'s pass
    /// over fewer rows, and it waits on [`Device::wait_idle`] exactly as that
    /// one does — so a step drains the device before it rewrites anything and
    /// leaves it drained. That is a stall, and it is why the probe records price a step
    /// separately from a frame. A call that steps nothing returns before the
    /// wait, so the ordinary frame pays a rounding per level and per axis and
    /// nothing else.
    ///
    /// It may therefore be called from a frame loop, but **not after**
    /// [`ForwardRenderer::begin_frame`] has been called for the frame being
    /// recorded: the header it moves is the one that frame's uniform block has
    /// already been written from.
    ///
    /// A renderer that has never captured re-centres the header and captures
    /// nothing: there is no image to write slabs into, every group still names
    /// the placeholder, and the first
    /// [`ForwardRenderer::capture_probe_visibility`] covers the scrolled volume
    /// whole.
    ///
    /// # It moves the geometry and not the light
    ///
    /// What a step re-captures is the *visibility* of the probes it exposed,
    /// which is what the maps are about. The **rows** are not touched, so under
    /// [`ProbeUpdate::Authored`] a probe
    /// that a step brought in keeps the irradiance the probe that left had —
    /// authored for somewhere else. A volume that scrolls therefore wants
    /// [`ProbeUpdate::EveryFrame`], whose
    /// gather refills every row from the scene each frame and has no such gap;
    /// `docs/backlog/rendering-probe-scroll-and-capture.md` carries what an
    /// authored one would need instead.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the recapture or from the position rewrite. The volume
    /// keeps the steps it had on either failing path, so a renderer that could
    /// not capture a slab does not go on drawing with rows about somewhere else.
    pub fn follow_probe_volume(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        point: [f32; 3],
    ) -> Result<u32, HalError> {
        let mut moved = self.probe_volume;
        let rows = moved.follow(point);
        if rows.is_empty() && moved.steps == self.probe_volume.steps {
            return Ok(0);
        }
        // **Before anything is written**, so a caller may make this call from
        // its frame loop: the layers the recapture rewrites and the position
        // table beside them are read by whatever frames are still in flight, and
        // neither is a ring. A frame that does not step never reaches this line,
        // which is what keeps the ordinary frame free of it.
        device.wait_idle()?;
        if let Some(captured) = &self.probe_visibility {
            let placed: Vec<crate::probe_visibility::Occluder> = self
                .instances
                .live()
                .into_iter()
                .map(|record| crate::probe_visibility::Occluder {
                    mesh: record.mesh,
                    transform: Mat4::from_cols_array(&record.transform),
                })
                .collect();
            crate::probe_capture::recapture(
                device,
                queue,
                &moved,
                &self.probe_occluders,
                &placed,
                &rows,
                captured.image,
            )?;
        }
        // After the capture, so a volume whose slabs could not be drawn keeps
        // the header its maps are about.
        if let Some(gather) = &self.probe_gather {
            gather.rewrite_positions(device, &moved)?;
        }
        self.probe_volume = moved;
        Ok(u32::try_from(rows.len()).unwrap_or(u32::MAX))
    }

    /// Where the irradiance clipmap stands right now — the header the frame
    /// block carries, [`ForwardRenderer::follow_probe_volume`]'s scroll
    /// included.
    #[must_use]
    pub const fn probe_volume(&self) -> crcbl_shaders::probe::ProbeVolume {
        self.probe_volume
    }

    /// `draws` split by the **whole** material mode, each partition under the
    /// depth-only pipeline that honours it — what the depth prepass and every
    /// shadow view record instead of one call list under one pipeline.
    ///
    /// Four pipelines for [`DEPTH_MODES`]' four values, which is what makes the
    /// split total: the opaque buckets are drawn with
    /// [`shadow_pipeline`](Self::shadow_pipeline) — `depthVertexMain` and no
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
    fn depth_partitions(&self, draws: &BucketDraws) -> Vec<BucketDraws> {
        self.partitions(
            draws,
            mesh::GpuMaterial::MODE_MASK,
            &[
                (DEPTH_MODES[0], Some(self.shadow_pipeline.single)),
                (
                    DEPTH_MODES[1],
                    self.depth_masked_pipeline.map(|masked| masked.single),
                ),
                (DEPTH_MODES[2], self.shadow_pipeline.double),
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
    fn sided_partitions(&self, draws: &BucketDraws, pipelines: SidedPipelines) -> Vec<BucketDraws> {
        self.partitions(draws, mesh::GpuMaterial::DOUBLE_SIDED, &pipelines.by_side())
    }

    /// Resolves a description's mesh and material indices into the table ids the
    /// GPU reads.
    ///
    /// The whole record every time, because [`InstancePool::set`] writes the
    /// whole record: an instance that lost either id would name entry 0 of that
    /// table, which is a mesh and a material rather than an absence.
    fn gpu_instance(&self, desc: &InstanceDesc) -> mesh::GpuInstance {
        mesh::GpuInstance {
            transform: desc.transform.to_cols_array(),
            mesh: self.mesh_ids[desc.mesh],
            material: self.material_ids[desc.material],
            flags: self.material_mode_bits(desc.material),
            ..mesh::GpuInstance::default()
        }
    }

    /// The material mode of description material `material`, in the bits an
    /// instance record carries it in.
    ///
    /// **Read out of the table rather than out of the description**, because the
    /// table is what a `set` would move and the row is what the shader shades
    /// through. It is the other half of the record's routing key: `draw_gen`
    /// buckets an instance by [`mesh`](mesh::GpuInstance::mesh) and by this,
    /// which is how a masked material costs a fragment stage in the depth passes
    /// for its own mesh alone.
    ///
    /// The mode is captured **here**, when the record is written — see
    /// [`GpuInstance::MATERIAL_MODE_SHIFT`](mesh::GpuInstance::MATERIAL_MODE_SHIFT)
    /// for what that means for a material rewritten afterwards.
    fn material_mode_bits(&self, material: usize) -> u32 {
        self.materials.mode(self.material_ids[material]) << mesh::GpuInstance::MATERIAL_MODE_SHIFT
    }

    // --- skinning: reserving the region, placing the object, ordering the
    // dispatch ---

    /// The vertex pool every mesh here is resident in — what
    /// [`SkinningDesc::vertices`](crate::skinning::SkinningDesc::vertices)
    /// takes.
    ///
    /// The skinning pass reads a bind pose out of this buffer and writes the
    /// deformed vertices back into another run of it, which is what makes a
    /// skinned draw an ordinary draw. It must be *this* pool's buffer: a
    /// [`Skinning`] built against any other writes vertices no draw here can
    /// reach.
    #[must_use]
    pub const fn vertex_buffer(&self) -> BufferHandle {
        self.pool.vertex_buffer()
    }

    /// Where that pool's **attribute** region begins, in words — what
    /// [`SkinningDesc::attribute_base`](crate::skinning::SkinningDesc::attribute_base)
    /// takes.
    ///
    /// The buffer holds two streams, so a pass that writes it needs the
    /// boundary as well as the handle; a [`Skinning`] built with the wrong one
    /// writes a mesh's attributes over another mesh's positions. See
    /// [`MeshPool::attribute_base`](crate::MeshPool::attribute_base).
    #[must_use]
    pub const fn attribute_base(&self) -> u32 {
        self.pool.attribute_base()
    }

    /// Reserves a skinned region for description mesh `mesh`.
    ///
    /// The whole of what a caller needs to skin something, in one value: hand
    /// [`SkinnedMesh::skin_range`] a palette and a set of bindings to get the
    /// frame's [`SkinRange`], hand the result to
    /// [`begin_skinned_frame`](Self::begin_skinned_frame), and place it with
    /// [`add_skinned_instance`](Self::add_skinned_instance). The bases and the
    /// parity never have to be spelled by the caller at all — see
    /// [`crate::skinning::SkinnedMesh`], where the ping-pong lives.
    ///
    /// **The mesh keeps its own entry and the region takes none**, so the same
    /// description mesh can be drawn skinned through this and in its bind pose
    /// through [`add_instance`](Self::add_instance) in the same frame, both
    /// resolving through the one table entry it already had.
    ///
    /// Give it back with [`release_skinned`](Self::release_skinned).
    ///
    /// # Errors
    ///
    /// Whatever [`SkinnedMesh::reserve`] refuses: a vertex pool with no room for
    /// both halves. **Two vertex runs per skinned primitive** is what a scene's
    /// [`Capacities`](crate::scene::Capacities) has to have been sized for.
    ///
    /// # Panics
    ///
    /// If `mesh` is past the end of the description this renderer was built
    /// from, on [`add_instance`](Self::add_instance)'s terms — and if it names a
    /// [`Geometry::Dag`], which cannot be drawn out of a skinned region at all.
    /// A DAG is refused rather than skinned wrongly: its coarser levels are
    /// separate vertex runs no dispatch writes, so a cut that descended past
    /// level 0 would draw whatever the pool happened to be holding there.
    pub fn reserve_skinned(&mut self, mesh: usize) -> Result<SkinnedMesh, MeshPoolError> {
        let source = self.skinnable_meshes[mesh].unwrap_or_else(|| {
            panic!(
                "description mesh {mesh} is a Geometry::Dag, whose coarser levels are vertex \
                 runs no skinning dispatch writes; only a flat mesh can be skinned"
            )
        });
        SkinnedMesh::reserve(&mut self.pool, source)
    }

    /// Gives `skinned`'s region back to the vertex pool.
    ///
    /// The device must not still be drawing it: this records no barrier, on
    /// [`SkinnedMesh::release`]'s terms. Objects placed through it are **not**
    /// removed — [`remove_instance`](Self::remove_instance) is what does that,
    /// and an instance left behind goes on drawing its source mesh's geometry
    /// out of vertices the pool has handed back. Remove the objects first.
    pub fn release_skinned(&mut self, skinned: SkinnedMesh) {
        skinned.release(&mut self.pool);
    }

    /// Places a skinned object in the scene.
    ///
    /// [`add_instance`](Self::add_instance) with a reserved region in place of a
    /// description mesh. The renderer keeps the object in a list of its own and
    /// **re-points it every [`begin_skinned_frame`](Self::begin_skinned_frame)**
    /// at the half of the region that frame's dispatch fills, so the parity is
    /// never something a caller writes.
    ///
    /// A skinned object driven by plain [`begin_frame`](Self::begin_frame) is
    /// therefore left pointing wherever it last was, which after the first frame
    /// is the pose of the frame before — the reason the two entry points are
    /// separate calls rather than a flag.
    ///
    /// # Errors
    ///
    /// [`InstancePoolError::PoolFull`], on
    /// [`add_instance`](Self::add_instance)'s terms, and
    /// [`InstancePoolError::InvalidBounds`] for a
    /// [`SkinnedInstanceDesc::bounds`] the culls could not read, before
    /// anything is written.
    ///
    /// # Panics
    ///
    /// If [`SkinnedInstanceDesc::material`] is past the end of the description
    /// this renderer was built from, on
    /// [`add_instance`](Self::add_instance)'s terms.
    pub fn add_skinned_instance(
        &mut self,
        desc: &SkinnedInstanceDesc<'_>,
    ) -> Result<InstanceHandle, InstancePoolError> {
        let bounds = bounds_fields(desc.bounds)?;
        // Parity zero, and it never reaches the GPU as such: the instance pool
        // uploads by delta at `begin_skinned_frame`, which re-points every entry
        // of the list below before it flushes. What this writes is the rest of
        // the record.
        let instance = self.skinned_gpu_instance(desc, bounds, 0);
        let handle = self.instances.insert(&instance)?;
        self.skinned_instances.push(SkinnedInstance {
            handle,
            bases: skinned_bases(desc.mesh),
            pointed: false,
        });
        Ok(handle)
    }

    /// Rewrites the skinned object `handle` names — its region, its material and
    /// its transform.
    ///
    /// [`set_instance`](Self::set_instance) for an object placed by
    /// [`add_skinned_instance`](Self::add_skinned_instance), and the call a
    /// character's transform changes through. A stale handle writes nothing.
    ///
    /// Passing a handle this renderer has never seen skinned adopts it: the
    /// object joins the re-pointed list from here on. That is what lets a caller
    /// swap a bind-pose instance over to a region without removing and replacing
    /// it.
    ///
    /// **The description's box replaces whatever box the object had**,
    /// including one [`set_skinned_bounds`](Self::set_skinned_bounds) wrote: the
    /// record is rebuilt from `desc`, and [`SkinnedInstanceDesc::bounds`] is
    /// part of it, so a `None` here takes the object's box away. A caller that
    /// both places an object and moves its box — a ragdoll — passes the box in
    /// this description, or calls `set_skinned_bounds` after this call.
    ///
    /// # Panics
    ///
    /// On [`add_skinned_instance`](Self::add_skinned_instance)'s terms, and on
    /// a [`SkinnedInstanceDesc::bounds`] that call would refuse with
    /// [`InstancePoolError::InvalidBounds`]: this call has no `Result`, so a
    /// description it cannot use is a panic naming it, as an out-of-range
    /// material is. A box that changes every frame belongs in
    /// [`set_skinned_bounds`](Self::set_skinned_bounds), which returns the
    /// refusal instead.
    pub fn set_skinned_instance(&mut self, handle: InstanceHandle, desc: &SkinnedInstanceDesc<'_>) {
        let bounds = bounds_fields_or_panic(desc.bounds);
        let mut instance = self.skinned_gpu_instance(desc, bounds, 0);
        instance.flags |= self.kept_flags(handle);
        if !self.instances.set(handle, &instance) {
            return;
        }
        let bases = skinned_bases(desc.mesh);
        match self
            .skinned_instances
            .iter_mut()
            .find(|entry| entry.handle == handle)
        {
            // **A different region is a fresh entry.** The half this object has
            // never been drawn out of holds whatever its reservation came with,
            // so the next pointing owes it rest rather than a previous
            // deformation — see [`SkinnedInstance::pointed`]. The pair of bases
            // is what "different" means here: two calls naming one region give
            // the same two runs, so rewriting an object's material or transform
            // is not a change of region.
            Some(entry) => {
                entry.pointed &= entry.bases == bases;
                entry.bases = bases;
            }
            None => self.skinned_instances.push(SkinnedInstance {
                handle,
                bases,
                pointed: false,
            }),
        }
    }

    /// A skinned object's record, at one parity — [`gpu_instance`](Self::gpu_instance)
    /// with the region's base vertex carried in the record and the bit that says
    /// to read it.
    ///
    /// The mesh id is the **source** mesh's, not a second entry's, so the bucket
    /// this instance is scattered into, the levels it selects through and the
    /// box it is culled against are the ones the undeformed mesh already had.
    ///
    /// `bounds` is [`bounds_fields`]' answer for `desc.bounds`, which the caller
    /// has already checked.
    fn skinned_gpu_instance(
        &self,
        desc: &SkinnedInstanceDesc<'_>,
        (bounds_flag, bounds_min, bounds_max): (u32, [f32; 3], [f32; 3]),
        parity: u32,
    ) -> mesh::GpuInstance {
        let base_vertex = desc.mesh.region().base(parity);
        mesh::GpuInstance {
            transform: desc.transform.to_cols_array(),
            mesh: desc.mesh.mesh_id(),
            material: self.material_ids[desc.material],
            // The override bit **and** the material mode: a skinned instance is
            // routed by the same key as a rigid one, so a skinned cutout lands
            // in its mesh's masked bucket rather than in the opaque twin.
            flags: mesh::GpuInstance::BASE_VERTEX_OVERRIDE
                | self.material_mode_bits(desc.material)
                | bounds_flag,
            base_vertex,
            // At rest, which is what a record this call writes has to be: the
            // object has not been drawn out of this region yet, so the other
            // half holds whatever its reservation came with. A frame that runs
            // [`point_skinned_instances`](Self::point_skinned_instances) is
            // what starts pointing this at the half before.
            previous_base_vertex: base_vertex,
            bounds_min,
            bounds_max,
            ..mesh::GpuInstance::default()
        }
    }

    /// Replaces the model-space box the skinned object `handle` names is culled
    /// by, and **nothing else** — see [`SkinnedInstanceDesc::bounds`], whose
    /// terms this writes on. `None` puts it back in every cull.
    ///
    /// The call a pose that travels makes once a frame: a ragdoll's bodies
    /// drift metres from the object's origin while its transform stays where it
    /// fell, and [`set_skinned_instance`](Self::set_skinned_instance) would
    /// rewrite the whole record as a move to change the box. This is not a
    /// move, on [`set_instance_views`](Self::set_instance_views)' terms: the
    /// transform history is left alone, so the motion target sees no travel the
    /// object did not make. It is still a write
    /// [`InstancePool::take_written`] names, so a shadow map the box reached
    /// before or after it is redrawn.
    ///
    /// Takes effect at the next [`begin_frame`](Self::begin_frame) or
    /// [`begin_skinned_frame`](Self::begin_skinned_frame), which uploads the
    /// element. A stale handle writes nothing and is not an error. On a rigid
    /// instance the box replaces its mesh's until the next
    /// [`set_instance`](Self::set_instance) rewrites the record.
    ///
    /// **A later [`set_skinned_instance`](Self::set_skinned_instance) replaces
    /// this box with its description's**, `None` included — the description
    /// is authoritative. Call this after placing the object, or pass the box in
    /// the description.
    ///
    /// # Errors
    ///
    /// [`InstancePoolError::InvalidBounds`] for a box with a non-finite corner
    /// or with `min` past `max` on any axis, and the record is left as it was.
    /// **An error rather than a panic**, unlike
    /// [`set_skinned_instance`](Self::set_skinned_instance)'s: this is the
    /// per-frame path a simulated pose's box takes, and a body that goes `NaN`
    /// for a frame is a condition a game can be in, not a mistake in its code.
    pub fn set_skinned_bounds(
        &mut self,
        handle: InstanceHandle,
        bounds: Option<Aabb>,
    ) -> Result<(), InstancePoolError> {
        let (flag, min, max) = bounds_fields(bounds)?;
        self.instances.set_bounds(handle, flag, min, max);
        Ok(())
    }

    /// Points every skinned object at the half of its region a frame of this
    /// parity fills **and at the half the frame before it filled**, and forgets
    /// the ones whose instance has gone.
    ///
    /// Called between the instance ring's rotation and its upload, which is the
    /// whole reason those two are separate calls — see
    /// [`InstancePool::rotate`](crate::instance_pool::InstancePool::rotate).
    ///
    /// The second base is what a skinned fragment's motion vector is subtracted
    /// against — see
    /// [`GpuInstance::previous_base_vertex`](mesh::GpuInstance::previous_base_vertex).
    /// **A region this frame's `ranges` left out was not skinned this frame**,
    /// so the half this points at as the current one already holds an earlier
    /// frame's pose. That is pre-existing — it is what a caller driving a
    /// skinned object through plain [`begin_frame`](Self::begin_frame) gets, and
    /// it predates this second base — and the previous half is then no worse off
    /// than the current one.
    ///
    /// # What the shadow cache reads from it
    ///
    /// **Every re-point is an instance write**, whether or not the entry's
    /// region was in this frame's `ranges`: the parity alternates on every
    /// skinned frame, so each entry draws out of the other half from the frame
    /// before, and a region left out of the plan holds an older pose there.
    /// [`InstancePool::take_written`] names each element, and
    /// [`note_caster_writes`](Self::note_caster_writes) turns it into a
    /// footprint, so a skinned caster's frame redraws every shadow group its box
    /// reaches before or after it — and every group when it has no box, whose
    /// footprint is [`shadow_inputs::CasterFootprint::Everywhere`]. **A
    /// conservative superset**, not the exact set: the footprint carries slack,
    /// a point light is tested against its whole-light box rather than per face,
    /// and the cadence can defer a group it marks to a later frame. That
    /// write is the whole of what keeps a held map from showing a pose the
    /// object has left, so a re-point that skipped an unchanged entry would
    /// have to be a shadow-cache decision too.
    fn point_skinned_instances(&mut self, parity: u32) {
        let Self {
            instances,
            skinned_instances,
            ..
        } = self;
        skinned_instances.retain_mut(|entry| {
            // `SkinnedRegion::base`'s indexing and `SkinnedRegion::previous_base`'s,
            // applied to the entry's own copy of the pair — see
            // [`SkinnedInstance::bases`].
            let base_vertex = entry.bases[(parity & 1) as usize];
            let previous_base_vertex = if entry.pointed {
                entry.bases[((parity ^ 1) & 1) as usize]
            } else {
                // Nothing has been written into the other half for this object,
                // so it is put at rest — see [`SkinnedInstance::pointed`].
                base_vertex
            };
            entry.pointed = true;
            // The two bases and nothing else: the transform, the material and
            // the mesh the caller last set survive, and so does the transform
            // the record moved *from* — which
            // [`InstancePool::set`](crate::instance_pool::InstancePool::set)
            // would overwrite with this frame's, leaving a skinned object's own
            // travel out of the motion target. See
            // [`InstancePool::set_bases`](crate::instance_pool::InstancePool::set_bases).
            // Its answer is also what says the instance is still there, so an
            // object a caller removed drops out of the list here.
            instances.set_bases(entry.handle, base_vertex, previous_base_vertex)
        });
    }

    /// The lights in the frame **beside the sun**, which
    /// [`begin_frame`](Self::begin_frame) still takes on its own.
    ///
    /// Topic 44's light list, minus its first row: the
    /// sun is row 0 of every frame's list and the ones set here follow it, in
    /// the order given. That order is the one a froxel keeps a prefix of when it
    /// runs out of budget — see [`ForwardRenderer::light_capacity`] and the
    /// overflow counter beside it — so it is a caller's lever and not an
    /// accident.
    ///
    /// The sun keeps a parameter of its own because it is the light that owns
    /// the ambient term and the shadow cascades, neither of which a [`Light`]
    /// has. What it stopped being is a special case in the *shader*, which is
    /// what the list bought.
    ///
    /// Takes effect at the next [`begin_frame`](Self::begin_frame), which is
    /// what uploads the rows.
    ///
    /// # Panics
    ///
    /// If there are more lights than [`ForwardRenderer::light_capacity`] leaves
    /// room for once the sun has its row. Refused rather than truncated: a light
    /// missing from the list is missing from every froxel, and **no counter in
    /// the frame would report it** — the overflow counter counts what a froxel's
    /// budget refused, which is a different number.
    pub fn set_lights(&mut self, lights: &[Light]) {
        assert!(
            lights.len() < self.primary.lights.capacity() as usize,
            "{} lights beside the sun, in a list of {}",
            lights.len(),
            self.primary.lights.capacity()
        );
        self.extra_lights.clear();
        self.extra_lights.extend_from_slice(lights);
    }

    /// Rows the light list holds, the sun's included.
    #[must_use]
    pub const fn light_capacity(&self) -> u32 {
        self.primary.lights.capacity()
    }

    /// This frame's froxel grid, as [`begin_frame`](Self::begin_frame) sized it
    /// from the viewport and the camera.
    ///
    /// Exposed for the reason [`lod_params`](Self::lod_params) is: a test that
    /// wants to know which froxel a point was shaded out of has to use the grid
    /// the frame really used, and re-deriving it would be a second copy of the
    /// arithmetic rather than a reading of the first.
    #[must_use]
    pub const fn grid(&self) -> Grid {
        self.primary.grid
    }

    /// `frame`'s froxel grid buffer, for a test copying out what the clustering
    /// pass decided.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    #[must_use]
    pub fn light_grid_buffer(&self, frame: usize) -> BufferHandle {
        self.primary.lights.grid(frame)
    }

    /// The pixel budget the descent compares a group's projected error against.
    ///
    /// One pixel until this is called — see the constant this crate keeps it
    /// in. Larger is coarser: a group
    /// projecting *over* the budget is expanded and its children are drawn, so
    /// raising it stops the descent higher up the DAG.
    ///
    /// Takes effect at the next [`begin_frame`](Self::begin_frame), which is
    /// what writes it into the frame block.
    pub const fn set_lod_error_budget(&mut self, budget: f32) {
        self.lod_error_budget = budget;
    }

    /// The budget this renderer selects under unless
    /// [`set_lod_error_budget`](Self::set_lod_error_budget) says otherwise, and
    /// the ratio the hold budget sits at below whichever one is in force.
    ///
    /// Public because a test that drives a camera across a level boundary has to
    /// know where the boundary is, and where it is depends on both numbers —
    /// re-deriving either in the test would be a second copy to drift.
    pub const LOD_ERROR_BUDGET: f32 = LOD_ERROR_BUDGET;
    /// See [`LOD_ERROR_BUDGET`](Self::LOD_ERROR_BUDGET).
    pub const LOD_HOLD_RATIO: f32 = LOD_HOLD_RATIO;

    /// How far below the budget an already-expanded group is held before it
    /// collapses again — topic 25's hysteresis, as a fraction of
    /// the budget.
    ///
    /// [`LOD_HOLD_RATIO`](Self::LOD_HOLD_RATIO) until this is called. **A ratio
    /// of one removes the band**, which makes the two budgets equal and the
    /// previous frame's answer stop mattering — the setting a test uses to show
    /// that the band is what stops a drifting camera flickering, on the same
    /// code path and one number apart.
    ///
    /// Takes effect at the next [`begin_frame`](Self::begin_frame), which is
    /// what writes it into the two params blocks.
    pub const fn set_lod_hold_ratio(&mut self, ratio: f32) {
        self.lod_hold_ratio = ratio;
    }

    /// What the last [`begin_frame`](Self::begin_frame) handed the descent:
    /// pixels per unit at one unit from the eye, and the pixel budget.
    ///
    /// Pixels per unit at one unit from the eye, the budget an unexpanded group
    /// starts expanding over, and the budget an expanded one is held down to.
    ///
    /// What `ClusterDag::expand` takes, so a caller reading
    /// [`cluster_selection`](Self::cluster_selection) back can run the same
    /// frames host-side rather than re-deriving the numbers from the camera and
    /// hoping they agree. `[0.0, 0.0, 0.0]` before the first frame.
    #[must_use]
    pub const fn lod_params(&self) -> [f32; 3] {
        self.primary.lod_params
    }

    /// The same three numbers the **shadow cascades** selected under, which is
    /// [`lod_params`](Self::lod_params) with both budgets multiplied by
    /// [`SHADOW_LOD_BIAS`] — topic 25's shadow LOD bias, as the
    /// parameters it actually reaches the GPU as.
    ///
    /// The pixels-per-unit is the camera's, unchanged, because the cascades
    /// select from the camera's eye at the camera's scale; see
    /// [`begin_frame`](Self::begin_frame). `[0.0, 0.0, 0.0]` before the first
    /// frame.
    #[must_use]
    pub const fn shadow_lod_params(&self) -> [f32; 3] {
        self.shadow_lod_params
    }

    /// Where description mesh `mesh`'s clusters are in the cluster pool — every
    /// level of it, as one run — or `None` off the mesh path, where there is no
    /// cluster pool at all.
    ///
    /// The base a reader adds a `(level, cluster)` to in order to index
    /// [`cluster_selection`](Self::cluster_selection): the levels are laid down
    /// finest first and contiguously, so level `d` cluster `c` is at
    /// `base + (clusters of levels below d) + c`. A flat mesh is one level, so
    /// its run is its clusters and `c` indexes it directly.
    ///
    /// # Panics
    ///
    /// If `mesh` is past the end of the description this renderer was built
    /// from, on [`add_instance`](Self::add_instance)'s terms.
    #[must_use]
    pub fn cluster_range(&self, mesh: usize) -> Option<ClusterRange> {
        (!self.mesh_clusters.is_empty()).then(|| self.mesh_clusters[mesh])
    }

    /// The buffer `frame`'s amplification stage recorded its chosen cut into:
    /// one `u32` per resident cluster, `1` where the cluster was drawn.
    ///
    /// `None` where there is no amplification stage, which is every device that
    /// reports no [`Features::TASK_SHADER`] and every non-mesh geometry path.
    ///
    /// **This is topic 25's observable and nothing in the frame
    /// reads it.** A frame whose every cluster came from one level is a
    /// plausible picture and matches any golden blessed from it, so a golden
    /// cannot show per-cluster selection happening at all; this can. It is
    /// `TRANSFER_SRC`, and copying it out is the caller's to record.
    ///
    /// [`Features::TASK_SHADER`]: crcbl_hal::Features::TASK_SHADER
    #[must_use]
    pub fn cluster_selection(&self, frame: usize) -> Option<BufferHandle> {
        self.primary.cluster_selection.get(frame).copied()
    }

    /// The same, for `cascade`'s shadow pass: the cut that cascade's
    /// amplification stage chose this frame.
    ///
    /// **The shadow LOD bias' observable.** A budget the cascades merely *were
    /// passed* is a parameter; the cut they reached under it is the behaviour,
    /// and this is the only thing that carries it out of a frame — the colour
    /// pass overwrites [`cluster_selection`](Self::cluster_selection) after the
    /// cascades have run. Indexed and read exactly as that buffer is, through
    /// [`cluster_range`](Self::cluster_range).
    ///
    /// `None` where there is no amplification stage, and where `cascade` is not
    /// one of [`shadow::CASCADES`].
    #[must_use]
    pub fn shadow_selection(&self, frame: usize, cascade: usize) -> Option<BufferHandle> {
        self.shadow_selection
            .get(frame)
            .and_then(|cascades| cascades.get(cascade))
            .copied()
    }

    /// The buckets description mesh `mesh`'s levels draw through, finest first —
    /// element `d` is level `d`'s bucket, and it is empty on the mesh path.
    ///
    /// **This is the uniform cut's observable**, and it is the indirect
    /// arguments rather than a buffer of its own: `draw_gen.slang` scatters an
    /// instance into the bucket for the level it selected, so exactly one of
    /// these buckets comes out of a frame with a non-zero instance count and
    /// which one it is *is* the chosen level. A reader takes
    /// [`DrawGen::args_offset`](crate::draw_gen::DrawGen::args_offset) of each
    /// and looks at
    /// [`DrawIndexedArgs::instance_count`](crcbl_shaders::draw_gen::DrawIndexedArgs::instance_count).
    ///
    /// Empty on [`GeometryPath::MeshShader`], where a mesh is one bucket and the
    /// level is chosen per cluster instead — see
    /// [`cluster_selection`](Self::cluster_selection), which is that path's
    /// observable.
    ///
    /// **These are the buckets of the scene's first material mode** — `OPAQUE`
    /// in any scene that has an opaque material, since the table is every
    /// mesh's levels once per mode the scene holds, mode by mode in
    /// `DEPTH_MODES` order. An instance of another mode selects the same level
    /// and lands in that level's bucket in its own mode's run, which this does
    /// not name; every scene in this tree that reads this accessor is all
    /// opaque, so "exactly one of these has a non-zero instance count" holds for
    /// them as it always did.
    ///
    /// # Panics
    ///
    /// If `mesh` is past the end of the description this renderer was built
    /// from, on [`add_instance`](Self::add_instance)'s terms.
    #[must_use]
    pub fn level_buckets(&self, mesh: usize) -> &[u32] {
        if self.mesh_level_buckets.is_empty() {
            return &[];
        }
        &self.mesh_level_buckets[mesh]
    }

    /// `frame`'s indirect draw arguments, [`crcbl_shaders::draw_gen::DRAW_ARGS_SIZE`]
    /// bytes per bucket — what a reader of
    /// [`level_buckets`](Self::level_buckets) copies out.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this renderer was built with.
    #[must_use]
    pub fn draw_args(&self, frame: usize) -> BufferHandle {
        self.primary.draws.args(frame)
    }

    /// `frame`'s survivor list for the primary camera and the culling
    /// statistics beside it — `cull.slang`'s entries, tags and all, in the first
    /// [`DrawGen::visible_capacity`](crate::DrawGen::visible_capacity) words of
    /// the first buffer, and their count in word
    /// [`INSTANCE_SURVIVOR_WORD`](crcbl_shaders::cull::INSTANCE_SURVIVOR_WORD)
    /// of the second — for a test holding the GPU's occlusion verdicts against
    /// [`crate::cull`]'s oracle. The first buffer holds the routes and runs
    /// behind the list; see [`crate::draw_gen`].
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this renderer was built with.
    #[must_use]
    pub fn camera_cull_buffers(&self, frame: usize) -> (BufferHandle, BufferHandle) {
        (
            self.primary.draws.visible(frame),
            self.primary.draws.visible_count(frame),
        )
    }

    /// What the primary camera's cull reads, as the oracle in [`crate::cull`]
    /// takes it: every instance slot the pool has handed out, and the whole mesh
    /// table — both decoded from the host's own copies of what was uploaded.
    #[must_use]
    pub fn cull_records(&self) -> (Vec<mesh::GpuInstance>, Vec<mesh::GpuMesh>) {
        (self.instances.records(), self.pool.table_entries())
    }

    /// The generator behind shadow cull `cull` — a cascade's below
    /// [`shadow::CASCADES`], a light slot's after —
    /// for a test reading back what a point light's face culls kept.
    ///
    /// # Panics
    ///
    /// If `cull` is not one of the renderer's shadow culls.
    #[must_use]
    pub fn shadow_generator(&self, cull: usize) -> &DrawGen {
        &self.shadow_draws[cull]
    }

    /// The primary camera's farthest-depth pyramid — every level's image, view
    /// and extent, level 1 first — or empty before a frame culled by occlusion.
    ///
    /// For a test reading a level back: the images carry `TRANSFER_SRC` for
    /// exactly that, and they hold the last frame's early depth once that frame
    /// has finished.
    #[must_use]
    pub fn occlusion_pyramid(&self) -> Vec<(crcbl_hal::ImageHandle, ImageViewHandle, (u32, u32))> {
        self.primary.occlusion_pyramid.level_images()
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
        let skinned = skinning.and_then(|skinning| {
            self.cull_skinned_regions(skinning.planned_regions(frame), views);
            let cull = &self.skin_cull;
            skinning.add_pass_where(graph, frame, |region| !cull.skips(region))
        });

        // The camera's cull dispatch and the draw-argument dispatch, and the
        // light clustering after them — before anything draws, and before the
        // shadow atlas, which is where they always ran. See [`View::add_cull`].
        let cull = self.primary.add_cull(graph, pool, frame, instance_count);

        // Topic 25's record of each cascade's cut. Each is written by
        // exactly one mesh pass, so what the graph orders here is this frame's
        // write against the next frame's use of the same slot. Each arrives in
        // the state the previous frame left it in, which is the one declared as
        // final.
        let tile_selection: Vec<BufferId> = self
            .shadow_selection
            .get(self.frame)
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

        // §3.2's base-colour page, in every bind group of `mesh_layout` and so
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
        // §2's normal page beside it, declared for exactly the reason above: it
        // is in every group of `mesh_layout` too, so a caller copying into one
        // of its layers needs the same edge against these draws.
        let normal_page = graph.import_image(Self::NORMAL_PAGE_LABEL, self.normal_page_import());
        // §2's other two pages beside them, declared for exactly the same
        // reason: both are in every group of `mesh_layout`, so a caller copying
        // into one of their layers needs the same edge against these draws.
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
        let water = self.water.frame(self.frame);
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
        let (shadow_atlas, shadow_draws, shadow_tile_clears, rsm_images) = self.add_shadow_pass(
            graph,
            pool,
            &tile_selection,
            ShadowReads {
                occlusion_placeholder,
                pages,
                skinned,
                probes: probe_table,
            },
        );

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
        self.recorded_debug_draw = u64::from(self.debug_draw.records_pass(self.frame));
        // The shadow pass's tile resets, on the same terms: one over-sized
        // triangle of one instance per tile it redrew, and none at all on a
        // frame that cleared the whole attachment — see
        // [`MeshModules::depth_clear_pipeline`].
        self.recorded_tile_clears = shadow_tile_clears;
        // One indexed draw per body the frame's water holds.
        self.recorded_water_draws = water
            .as_ref()
            .map_or(0, |water: &WaterFrame| water.draws.len() as u64);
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
        self.recorded_draws = shadow_draws
            + (camera_passes - 1) * calls(&prepass_partitions)
            + calls(&color_partitions)
            + self.recorded_grass_draws
            + self.direct_draws();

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
        let probe_visibility_view = match &self.probe_visibility {
            Some(captured) if crate::probe_visibility::enabled() => captured.view,
            _ => self.probe_visibility_placeholder.view,
        };
        let frame = self.frame;
        if let Some((gather, images)) = self.probe_gather.as_mut().zip(rsm_images) {
            gather.add_pass(graph, frame, images, probe_visibility_view, probe_table);
        }

        let passes = FramePasses {
            slot: frame,
            emit,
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
            probe_visibility: probe_visibility_view,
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
        };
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
        for (index, slot) in built.iter_mut().enumerate() {
            let Some((view_target, view_extent)) = secondary
                .iter()
                .find(|(view, _)| view.view.index() == index + 1)
            else {
                continue;
            };
            let view = slot
                .as_mut()
                .unwrap_or_else(|| unreachable!("checked against the built views above"));
            let view_cull = view.add_cull(graph, pool, frame, instance_count);
            view.add_passes(
                graph,
                &passes,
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

        // The statistics buffer's id, read before the cull moves into the pass
        // recording below: the copy that reads it is the frame's last pass.
        let stats_id = cull.generated.visible_count_id;
        let tonemapped = primary.add_passes(
            graph,
            &passes,
            cull,
            ViewOutput {
                target,
                target_extent,
                extent,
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
    /// Topic 45's static-caching rung. When
    /// [`ForwardRenderer::shadow_atlas_cached`] says the image already holds
    /// what this frame would draw, this adds **no cull and no pass**: the atlas
    /// is imported so the passes that sample it have an edge to the resource,
    /// and it keeps the contents an earlier frame left in it. That is why the
    /// image is a persistent one with a tracked ledger entry rather than a
    /// transient — nothing else in the frame can alias it, so what it holds is
    /// what the last pass to write it wrote.
    ///
    /// # Per group, and what pays for the tiles it keeps
    ///
    /// Topic 45's cadence rung. A **group** — a cascade, or a
    /// light slot's whole run of tiles — is redrawn or held on its own, and
    /// [`ForwardRenderer::shadow_group_redrawn`] is what says which. A frame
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
    fn add_shadow_pass(
        &self,
        graph: &mut RenderGraph<'_>,
        pool: &TransientPool,
        selection: &[BufferId],
        reads: ShadowReads,
    ) -> (ImageId, u64, u64, Option<RsmImages>) {
        let shadows = self.frame_effects.contains(RenderEffects::SHADOWS);
        let (atlas_width, atlas_height) = shadow::atlas_extent();
        let atlas = graph.import_image(
            "shadow-atlas",
            ImportedImage {
                image: self.shadow_atlas,
                view: self.shadow_atlas_view,
                format: Format::D32Float,
                extent: (atlas_width, atlas_height),
                // What the previous executed frame left it in — `Undefined` on
                // the first, which is what makes the graph give it a layout at
                // all.
                initial: imported_state(pool, self.shadow_atlas),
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
        if self.shadow_atlas_cached {
            // **And no reflective shadow map either**, which cannot happen while
            // the updater is on: `begin_frame` keeps cascade 0 off the hold in
            // exactly that case, so a frame reaching here has nothing to draw
            // the map from. See `probe_update_runs`.
            return (atlas, 0, 0, None);
        }
        let placeholder = graph.import_image(
            "shadow-placeholder",
            ImportedImage {
                image: self.shadow_placeholder,
                view: self.shadow_placeholder_view,
                format: Format::D32Float,
                extent: (1, 1),
                // **Its own ledger entry, not the atlas's.** The two move
                // together today — both are imported by this function on every
                // frame and both are handed back in `ShaderRead` — so one lookup
                // would answer both, and that is exactly the coincidence a
                // second declared state here stops depending on.
                initial: imported_state(pool, self.shadow_placeholder),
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
            .shadow_lights
            .slots()
            .iter()
            .enumerate()
            .filter(|_| shadows)
            .filter(|(slot, _)| self.shadow_group_redrawn[shadow_cull(*slot)])
            .filter_map(|(slot, held)| {
                let held = (*held)?;
                Some((slot, held, self.extra_lights.get(held.light)?))
            })
            .collect();

        // One cull dispatch per cascade and per occupied slot, before the pass
        // that draws from them — **not one per tile**, which is topic 18's
        // fourth decision: a point light's six faces draw one visible set.
        let cascades: Vec<usize> = if shadows {
            (0..shadow::CASCADES)
                .filter(|cascade| self.shadow_group_redrawn[*cascade])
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
        let rsm_only_cull = self.rsm_cull_ready && !cascades.contains(&0);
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
                    self.shadow_draws[cull].add_passes(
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
                    self.shadow_lights.atlas_rect(*cascade),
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
            let by_face = self.shadow_draws[shadow_cull(*slot)].frame_mode(self.frame)
                == crcbl_shaders::draw_gen::DrawMode::Faces;
            for face in 0..shadow::tile_span(light) {
                views.push((
                    shadow_view(*slot, face),
                    self.shadow_lights
                        .atlas_rect(shadow::light_tile(held.base + face)),
                    cascades.len() + index,
                    face_region(by_face, face),
                ));
            }
        }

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
                if self.shadow_atlas_clears {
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
            // writing. See `ForwardRenderer::shadow_placeholder`.
            .read_image(placeholder)
            // Likewise, and it is in every one of those groups too — see
            // `ForwardRenderer::ambient_occlusion_placeholder`. Nothing samples
            // it here either: the depth-only pipeline has no fragment stage.
            .read_image(reads.occlusion_placeholder)
            // And §3.2's page, which `mesh_layout` names in every group — a
            // cascade's included. See `ForwardRenderer::base_color_page_import`
            // for what the declaration buys a caller that writes the page.
            .read_image(reads.pages.base_color)
            // And §2's other three pages beside it, in those same groups and
            // sampled by no cascade — see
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
        // of its own — see `ForwardRenderer::shadow_selection`. Empty where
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

        let groups = self.shadow_groups[self.frame].clone();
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
                    let by_face = self.shadow_draws[face.cull].frame_mode(self.frame)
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
        let bucket_draws = BucketDraws {
            // Replaced per partition below; the field is what the tile clears
            // and the reflective shadow map inherit, and neither binds it.
            pipeline: self.shadow_pipeline.single,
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
        };
        // Kept back for the reflective shadow map below, which is the same
        // per-bucket call list under a different pipeline — the depth prepass
        // plays exactly this trick with the camera's. Cloned before the pass
        // body takes the original.
        let bucket_calls = bucket_draws.clone();
        // The atlas's own split by material mode: an opaque bucket's tile is
        // drawn with no fragment stage in a scene that has a cutout in it. Every
        // view draws every partition — one call per bucket, per range of
        // buckets, or behind a task stage one flat call, per view, under a
        // pipeline per mode.
        let tile_partitions = self.depth_partitions(&bucket_draws);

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
        let clears = if self.shadow_atlas_clears {
            0
        } else {
            views.len() as u64
        };

        // What the image will hold once this body has run, carried into it so
        // that *recording* the pass is not what claims the atlas was drawn — see
        // [`ForwardRenderer::shadow_atlas_drawn`].
        let ran = Arc::clone(&self.shadow_pass_ran);
        let pass_id = self.shadow_pass_id;
        // The tiles this pass redraws have to be reset before anything is drawn
        // into them, and on a frame that loaded the attachment there is nothing
        // else that will — see [`MeshModules::depth_clear_pipeline`]. A frame
        // that cleared has already had every tile reset by the attachment, so
        // this is `None` and the recording is the one that shipped.
        let clear = (!self.shadow_atlas_clears).then_some(self.shadow_clear_pipeline);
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
            (cascade_zero, self.rsm_pipeline)
        else {
            return (atlas, recorded, clears, None);
        };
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
        let rsm_partitions = self.sided_partitions(&bucket_calls, rsm_pipeline);
        let rsm_recorded: u64 = rsm_partitions.iter().map(BucketDraws::call_count).sum();
        rsm.execute(move |ctx| {
            let encoder = ctx.encoder();
            for partition in &rsm_partitions {
                partition.open(encoder);
                partition.record(encoder, cascade_group, &cascade_draws);
            }
        });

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
        for face in &punctual {
            if let Some(&buffer) = selection.get(face.view) {
                punctual_pass = punctual_pass.use_buffer(buffer, ResourceState::ShaderReadWrite);
            }
        }
        for draws in &punctual_sources {
            punctual_pass = read_draw_sources(punctual_pass, draws, self.emit);
        }
        let punctual_partitions = self.sided_partitions(&bucket_calls, rsm_pipeline);
        let punctual_recorded = punctual_views.len() as u64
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
                for (group, tile, draws, region) in &punctual_views {
                    set_shadow_tile(encoder, *tile);
                    partition.record_region(encoder, *group, draws, *region);
                }
            }
        });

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

    /// Which lights hold the atlas's light tiles this frame, and where each
    /// map was laid out.
    ///
    /// **The observable topic 45's priority rung otherwise has
    /// none for.** A map's *size* leaves no trace in the picture that a golden
    /// can hold anyone to: a light demoted to a quarter of a cell draws a
    /// slightly softer shadow, which is a perfectly plausible frame and one a
    /// re-bless accepts. [`Selection::atlas_rect`](crate::shadow::Selection)
    /// off this is what says which level the allocator actually handed out, and
    /// `crates/crcbl/tests/mesh_e2e/shadow_tiles.rs` is what reads it.
    ///
    /// Named for the selection's own subject rather than for its type, because
    /// [`Self::shadow_selection`] above is a *buffer* — the cut a cascade
    /// descended to — and two accessors of one name is a caller reaching for
    /// the wrong one.
    ///
    /// It is this frame's answer, written by [`Self::begin_frame`]: before the
    /// first frame every slot is free.
    /// Whether this frame took the shadow atlas as an earlier frame left it,
    /// rather than drawing it again.
    ///
    /// Topic 45's static-caching rung, read back. True means
    /// this frame recorded **no** shadow cull and no shadow pass, and every map
    /// sampled through [`Self::shadow_lights`]'s rectangles is the one the last
    /// frame that did draw put there — so a caller comparing two frames' pass
    /// lists, draw counts or GPU timings has to know which of them redrew.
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
        self.shadow_atlas_cached
    }

    /// Whether this frame redrew cascade `cascade`'s map, rather than keeping
    /// the one an earlier frame put there.
    ///
    /// Topic 45's cadence rung, read back. **The observable
    /// that rung otherwise has none for**: a held map draws a shadow lagging its
    /// caster by a frame or two, which is a perfectly plausible picture and one
    /// a golden accepts — so nothing but this distinguishes a cadence that is
    /// working from one that is not running at all.
    ///
    /// `false` for a `cascade` past [`shadow::CASCADES`] and before the first
    /// frame, which is the same answer for the same reason: no map was drawn
    /// there.
    #[must_use]
    pub fn shadow_cascade_redrawn(&self, cascade: usize) -> bool {
        cascade < shadow::CASCADES && self.shadow_group_redrawn[cascade]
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
        slot < shadow::LIGHT_SLOTS && self.shadow_group_redrawn[shadow_cull(slot)]
    }

    /// How many tiles of the atlas this frame redrew.
    ///
    /// What [`shadow::r_shadow_faces`] is spent in, read back — so a test can
    /// say the budget bound rather than that it was configured. A cascade costs
    /// one and a point light's cube costs [`shadow::POINT_FACES`].
    #[must_use]
    pub const fn shadow_faces_redrawn(&self) -> u32 {
        self.shadow_faces_redrawn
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
        self.shadow_cadence_request = cadence;
    }

    /// Whether this frame ignored the cadence for at least one map because the
    /// region that map covers had moved out from under it.
    ///
    /// Topic 45's "a moving light or camera cut resets it",
    /// made precise: a map is *reset* rather than merely out of date when the
    /// centre it is projected from has moved further than the map's own reach —
    /// a light further than its own radius, or a cascade's eye further than the
    /// sphere that cascade was fitted to. Holding such a map is not a shadow
    /// that lags; it is a shadow of somewhere else.
    ///
    /// A frame whose atlas was **relaid** — a light gained, lost or resized a
    /// tile, or shadows were switched on or off — answers `true` as well, and
    /// that frame redraws every map it has: the only clear this seam can make
    /// covers the whole image, so there is nothing left to hold.
    #[must_use]
    pub const fn shadow_cadence_reset(&self) -> bool {
        self.shadow_cadence_reset
    }

    #[must_use]
    pub const fn shadow_lights(&self) -> &shadow::Selection {
        &self.shadow_lights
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
        self.shadow_atlas
    }

    /// The view [`shadow_atlas`](Self::shadow_atlas) is bound and imported
    /// through, for a reader importing the atlas into a graph of its own.
    #[must_use]
    pub const fn shadow_atlas_view(&self) -> ImageViewHandle {
        self.shadow_atlas_view
    }

    /// The base-colour page every material row samples through
    /// [`GpuMaterial::base_color_texture`](crcbl_shaders::mesh::GpuMaterial::base_color_texture),
    /// as the image and the view [`crate::texture`] uploaded.
    ///
    /// **What a render-to-texture view copies into.** A second camera drawing
    /// into an image is only half of a monitor: the surface that *shows* it
    /// samples a page layer, and nothing above this crate can name the image
    /// that layer lives in.
    ///
    /// A caller that wants to *write* it wants
    /// [`base_color_page_import`](Self::base_color_page_import) instead: the
    /// graph can only order a copy against the draws that sample the page while
    /// both are declared, and the two declarations have to agree field for
    /// field. This one is the raw handles, for a caller that binds or reads them
    /// outside a graph.
    ///
    /// It is created with
    /// [`ImageUsage::TRANSFER_DST`](crcbl_hal::ImageUsage::TRANSFER_DST),
    /// because the upload that filled it is a copy, so a per-frame copy into it
    /// needs no new usage flag. Its extent is
    /// [`PageDesc::extent`](crate::scene::PageDesc::extent) of
    /// [`PageKind::BaseColor`] squared and it has one layer per
    /// [`PageDesc::layers`](crate::scene::PageDesc::layers) entry of that kind;
    /// the description is the caller's, so the caller already knows both. A
    /// description naming no base-colour layer gets a 1×1 placeholder instead —
    /// see this module's `PAGE_PLACEHOLDER_TEXEL`.
    #[must_use]
    pub const fn base_color_page(&self) -> UploadedTexture {
        self.base_color_page
    }

    /// What [`add_passes`](Self::add_passes) names the base-colour page in the
    /// graph.
    ///
    /// [`RenderGraph::import_image`] keeps the label of whichever import ran
    /// first, so a caller importing the page too passes this rather than a
    /// string of its own — otherwise every barrier record and
    /// [`dump`](crate::CompiledGraph::dump) line would name the page differently
    /// depending on which subsystem got there first.
    pub const BASE_COLOR_PAGE_LABEL: &'static str = "base-colour-page";

    /// The base-colour page **as this renderer declares it to a graph**.
    ///
    /// [`add_passes`](Self::add_passes) imports exactly this value under
    /// [`BASE_COLOR_PAGE_LABEL`](Self::BASE_COLOR_PAGE_LABEL) and declares a read
    /// of it on every pass whose bind group names the page, so a caller that
    /// writes the page — a render-to-texture view copied into one layer — gets
    /// the graph to order its write against those draws.
    ///
    /// **A caller that writes it imports this value rather than one of its
    /// own.** [`RenderGraph::import_image`] hands the second importer the id the
    /// first got, which is what puts the write and the reads on one state
    /// tracker, and it does that only while the two declarations agree in every
    /// field — a disagreement is [`GraphError::ImportDeclarationConflict`] at
    /// [`compile`](RenderGraph::compile). Reading the declaration off the
    /// renderer that owns the page is what makes them one answer instead of two
    /// constants that have to be kept equal by hand.
    ///
    /// [`InitialClaim::Tracked`] with [`ResourceState::ShaderRead`] both ways:
    /// [`crate::texture`] leaves an uploaded page in that state, and the
    /// trailing barrier the `final_state` asks for puts it back there at the end
    /// of every frame — so the pool's ledger and this declaration are the same
    /// answer, which is what `Tracked` has the graph check.
    ///
    /// [`GraphError::ImportDeclarationConflict`]: crate::graph::GraphError::ImportDeclarationConflict
    #[must_use]
    pub const fn base_color_page_import(&self) -> ImportedImage {
        ImportedImage {
            image: self.base_color_page.image,
            view: self.base_color_page.view,
            format: BASE_COLOR_PAGE_FORMAT,
            extent: self.page_extents[PageKind::BaseColor.index()],
            initial: ResourceState::ShaderRead,
            claim: InitialClaim::Tracked,
            final_state: ResourceState::ShaderRead,
        }
    }

    /// Topic 43 §2's **normal** page, the raw handles.
    ///
    /// [`base_color_page`](Self::base_color_page)'s counterpart, on every one of
    /// its terms: one `D2Array` image, one layer per
    /// [`PageDesc::layers`](crate::scene::PageDesc::layers) entry of
    /// [`PageKind::Normal`], at **that kind's own extent**, and created with
    /// [`ImageUsage::TRANSFER_DST`](crcbl_hal::ImageUsage::TRANSFER_DST) so a
    /// per-frame copy into a layer needs no new usage flag. What it is *not* is
    /// the same format: it is `Rgba8Unorm`, where the base-colour page is
    /// `Rgba8UnormSrgb`, and topic 44's rung 2 is where that
    /// is argued.
    #[must_use]
    pub const fn normal_page(&self) -> UploadedTexture {
        self.normal_page
    }

    /// What [`add_passes`](Self::add_passes) names the normal page in the graph,
    /// on [`BASE_COLOR_PAGE_LABEL`](Self::BASE_COLOR_PAGE_LABEL)'s terms.
    pub const NORMAL_PAGE_LABEL: &'static str = "normal-page";

    /// The normal page **as this renderer declares it to a graph**, on
    /// [`base_color_page_import`](Self::base_color_page_import)'s terms exactly
    /// — including that a caller writing a layer imports *this* value rather
    /// than one of its own, so the write and the draws land on one state
    /// tracker.
    #[must_use]
    pub const fn normal_page_import(&self) -> ImportedImage {
        ImportedImage {
            image: self.normal_page.image,
            view: self.normal_page.view,
            format: NORMAL_PAGE_FORMAT,
            extent: self.page_extents[PageKind::Normal.index()],
            initial: ResourceState::ShaderRead,
            claim: InitialClaim::Tracked,
            final_state: ResourceState::ShaderRead,
        }
    }

    /// Topic 43 §2's packed
    /// **metallic-roughness-occlusion** page, the raw handles.
    ///
    /// [`normal_page`](Self::normal_page)'s counterpart, on every one of its
    /// terms and at the same `Rgba8Unorm` format: a layer of it is glTF's
    /// occlusion, roughness and metallic in `r`, `g` and `b`, which are numbers
    /// rather than a colour — see this module's `MRO_PAGE_FORMAT`.
    #[must_use]
    pub const fn mro_page(&self) -> UploadedTexture {
        self.mro_page
    }

    /// What [`add_passes`](Self::add_passes) names the
    /// metallic-roughness-occlusion page in the graph, on
    /// [`BASE_COLOR_PAGE_LABEL`](Self::BASE_COLOR_PAGE_LABEL)'s terms.
    pub const MRO_PAGE_LABEL: &'static str = "metallic-roughness-occlusion-page";

    /// The metallic-roughness-occlusion page **as this renderer declares it to a
    /// graph**, on [`base_color_page_import`](Self::base_color_page_import)'s
    /// terms exactly.
    #[must_use]
    pub const fn mro_page_import(&self) -> ImportedImage {
        ImportedImage {
            image: self.mro_page.image,
            view: self.mro_page.view,
            format: MRO_PAGE_FORMAT,
            extent: self.page_extents[PageKind::MetallicRoughnessOcclusion.index()],
            initial: ResourceState::ShaderRead,
            claim: InitialClaim::Tracked,
            final_state: ResourceState::ShaderRead,
        }
    }

    /// Topic 43 §2's **emissive** page, the raw
    /// handles.
    ///
    /// [`base_color_page`](Self::base_color_page)'s counterpart down to the
    /// format: an emissive texel is a colour, so this image is
    /// `Rgba8UnormSrgb` and the sampler decodes it — see this module's
    /// `EMISSIVE_PAGE_FORMAT`.
    #[must_use]
    pub const fn emissive_page(&self) -> UploadedTexture {
        self.emissive_page
    }

    /// What [`add_passes`](Self::add_passes) names the emissive page in the
    /// graph, on [`BASE_COLOR_PAGE_LABEL`](Self::BASE_COLOR_PAGE_LABEL)'s terms.
    pub const EMISSIVE_PAGE_LABEL: &'static str = "emissive-page";

    /// The emissive page **as this renderer declares it to a graph**, on
    /// [`base_color_page_import`](Self::base_color_page_import)'s terms exactly.
    #[must_use]
    pub const fn emissive_page_import(&self) -> ImportedImage {
        ImportedImage {
            image: self.emissive_page.image,
            view: self.emissive_page.view,
            format: EMISSIVE_PAGE_FORMAT,
            extent: self.page_extents[PageKind::Emissive.index()],
            initial: ResourceState::ShaderRead,
            claim: InitialClaim::Tracked,
            final_state: ResourceState::ShaderRead,
        }
    }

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

    /// Switches the infinite ground grid on with `style`, or off with [`None`].
    ///
    /// **Off by default.** Every sample and every golden image predates the
    /// grid, so a renderer nobody has called this on records exactly the passes
    /// it always did — see [`crate::grid`] for what the pass is and
    /// [`add_passes`](Self::add_passes) for where in the frame it lands.
    ///
    /// The first `Some` builds the pipeline and the uniform ring; later calls
    /// only replace the style, and a `None` leaves both built. Releasing them
    /// here would mean releasing blocks the frames in flight may still be
    /// reading, so they are released by [`destroy`](Self::destroy) alone — the
    /// one call that already requires an idle device.
    ///
    /// # Errors
    ///
    /// [`HalError`] if the grid's pipeline or its blocks could not be created.
    /// Nothing is left switched on when that happens: the grid stays as it was.
    pub fn set_ground_grid(
        &mut self,
        device: &dyn Device,
        style: Option<GridStyle>,
    ) -> Result<(), HalError> {
        let Some(style) = style else {
            self.ground_grid_on = false;
            return Ok(());
        };
        let grid = match self.ground_grid.as_mut() {
            Some(grid) => grid,
            None => {
                // Built for the tonemap's target and the scene depth, because
                // those are the two attachments the pass is given — see
                // `add_passes`. Both are pipeline state, so a renderer whose
                // target format changed would need a new `Grid`; nothing in this
                // crate changes it after `build`, and `target_format` is kept
                // for exactly that reason.
                let grid = GroundGrid::new(
                    device,
                    self.primary.uniforms.len(),
                    self.target_format,
                    SCENE_DEPTH_FORMAT,
                )?;
                self.ground_grid.insert(grid)
            }
        };
        grid.set_style(style);
        self.ground_grid_on = true;
        Ok(())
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

    /// How the ground grid is drawn, or [`None`] where it is switched off.
    ///
    /// The read-back half of [`set_ground_grid`](Self::set_ground_grid), and the
    /// observable a test asking "is the grid on" wants: a renderer that built
    /// the grid and then switched it off answers [`None`], because what it draws
    /// is what the question is about.
    #[must_use]
    pub fn ground_grid(&self) -> Option<&GridStyle> {
        self.ground_grid
            .as_ref()
            .filter(|_| self.ground_grid_on)
            .map(GroundGrid::style)
    }

    /// Whether this frame adds [`crate::sky_pass`]'s background pass.
    ///
    /// [`Sky::NONE`] with no atmosphere is the value a renderer nobody called
    /// [`set_sky`](Self::set_sky) or
    /// [`set_atmosphere`](Self::set_atmosphere) on holds, and it is checked
    /// here rather than left to the shader for the reason [`crate::sky_pass`]
    /// gives: a black gradient drawn over [`SCENE_CLEAR`] would *change* those
    /// frames, where adding no pass leaves them exactly as they were.
    fn draws_sky(&self) -> bool {
        self.sky != Sky::NONE || self.atmosphere.is_some()
    }

    /// Brings [`Self::sky_view`] up to the sun this frame has, a stripe of rows
    /// per frame.
    ///
    /// Called once per [`Self::begin_frame`]. The comparison is on the
    /// normalised parameters rather than on the [`Atmosphere`] a caller handed
    /// over, so re-setting the same sun spelled a different length is not a
    /// rebuild — and a caller that sets the same value every frame, which is
    /// the ordinary shape of a scene's update, pays the comparison and nothing
    /// else.
    ///
    /// # The first LUT is marched whole; every later one is marched in stripes
    ///
    /// A renderer that has no LUT has no sky to draw, so the first march after
    /// [`set_atmosphere`](Self::set_atmosphere) runs to completion inside this
    /// call and a caller that draws a single frame gets that frame's sky. After
    /// that there is always a finished LUT to show, so a sun that moved starts
    /// a [`SkyViewBuild`] and this steps it [`SKY_VIEW_BUILD_ROWS`] rows per
    /// frame — the frames in between keep drawing the LUT the last completed
    /// march produced, and no frame pays the whole march.
    ///
    /// # A sun that moves again restarts the march rather than finishing it
    ///
    /// The build in flight is kept only while its own sun is still the one the
    /// caller wants; a sun that moved during it is a new build from row zero,
    /// because finishing the old one would swap in a LUT for a sun that is
    /// already wrong and then immediately start marching again. **A sun that
    /// moves every frame therefore never completes a build and goes on showing
    /// the last one it finished** — a sky frozen at the sun it last caught up
    /// with, rather than a sky that stutters at whatever the march last passed.
    /// That is the trade this makes: the frame cost is bounded and the sky
    /// lags, where the whole-march rebuild it replaced had the sky exact and
    /// the frame cost unbounded. A caller that wants the sky exact stops the
    /// sun on a value and leaves it there: the march then completes, and the
    /// frames it takes are `SKY_VIEW_HEIGHT` over [`SKY_VIEW_BUILD_ROWS`].
    ///
    /// **The aerial-perspective LUT is marched in the same steps** — see
    /// [`SkyViewBuild`] — so the air in front of the scene arrives on the same
    /// frame as the sky and lags the sun by the same frames, never a sun apart
    /// from it. A change of [`Atmosphere::km_per_unit`] alone is a new march
    /// on the same terms, since it is part of the parameters compared.
    fn refresh_sky_view(&mut self) {
        let Some(atmosphere) = self.atmosphere else {
            self.sky_view = None;
            self.sky_view_build = None;
            return;
        };
        let parameters = atmosphere.parameters();
        if self
            .sky_view
            .as_ref()
            .is_some_and(|presented| presented.parameters == parameters)
        {
            self.sky_view_build = None;
            return;
        }
        if self.sky_view.is_none() {
            self.sky_view_build = None;
            self.sky_view = Some(PresentedSky::new(parameters, SkyView::build(&parameters)));
            return;
        }
        let mut build = match self.sky_view_build.take() {
            Some(build) if build.atmosphere() == parameters => build,
            _ => SkyViewBuild::start(&parameters),
        };
        if build.step(SKY_VIEW_BUILD_ROWS) {
            self.sky_view = Some(PresentedSky::new(parameters, build.finish()));
        } else {
            self.sky_view_build = Some(build);
        }
    }

    /// Sets the multiplier the tonemap pass applies before its clamp, clamped
    /// into [`EXPOSURE_MIN`]`..=`[`EXPOSURE_MAX`].
    ///
    /// **The default is [`crcbl_shaders::tonemap::DEFAULT_EXPOSURE`]**, which is
    /// the value `tonemap.slang` held as a compile-time constant until this
    /// became a runtime one — so a renderer nobody calls this on draws the frame
    /// it always drew, and every golden image is untouched.
    ///
    /// It takes effect on the next
    /// [`begin_frame`](Self::begin_frame), which is what writes the block: a
    /// frame already recorded reads the value it was recorded with.
    ///
    /// **The clamp is here rather than at the call site** so that no caller can
    /// reach a picture it cannot get back from, and so that a control which
    /// steps by reading this back and setting a multiple of it — which is what
    /// [`exposure`](Self::exposure) is for — cannot wind up past the end and
    /// then need as many presses to come back.
    pub const fn set_exposure(&mut self, exposure: f32) {
        // `max` then `min` rather than `f32::clamp`: `clamp` propagates a NaN,
        // and a NaN reaching the block is a frame of NaN pixels with no key to
        // press to get out of it. `f32::max` returns the bound instead, so a NaN
        // lands on `EXPOSURE_MIN` — dark, and one press from being bright again.
        self.exposure = exposure.max(EXPOSURE_MIN).min(EXPOSURE_MAX);
    }

    /// How far auto-exposure may travel toward its measurement in one frame.
    ///
    /// **[`None`] is the whole distance**, which is what a renderer nobody
    /// calls this on does and what the pass did before adaptation existed — so
    /// no golden moved when this arrived. A view that wants the roll asks, and
    /// asks *every frame*, because [`ExposureAdaptation`] carries that frame's
    /// own delta: this crate has no clock, and the frame time lives where the
    /// frame loop is.
    ///
    /// It takes effect on the next [`begin_frame`](Self::begin_frame), which is
    /// what writes the block, and it does nothing at all on a frame that did not
    /// ask for [`RenderEffects::AUTO_EXPOSURE`] — the passes that read it are
    /// the ones that bit adds.
    pub const fn set_exposure_adaptation(&mut self, adaptation: Option<ExposureAdaptation>) {
        self.exposure_adaptation = adaptation;
    }

    /// What [`set_exposure_adaptation`](Self::set_exposure_adaptation) was last
    /// handed.
    #[must_use]
    pub const fn exposure_adaptation(&self) -> Option<ExposureAdaptation> {
        self.exposure_adaptation
    }

    /// Which operator the tonemap pass runs on the exposed scene colour.
    ///
    /// **The ACES fit by default**, because this renderer shades in linear HDR
    /// and the roll-off is what that range is for. What a caller asks *for* here
    /// is therefore usually the other one: `tonemap.slang`'s clamp is the
    /// identity on `0..=1`, so display-referred content reaches the swapchain
    /// exactly, and a fixture that predicts a code value from a host model of
    /// the shading needs the frame to stay scene-referred. Every 2D sample in
    /// this tree draws through `crate::sprite_pass` and `crate::ui_pass`
    /// instead, so none of them reaches this pass at all.
    ///
    /// It takes effect on the next [`begin_frame`](Self::begin_frame), for
    /// [`set_exposure`](Self::set_exposure)'s reason: the block is written
    /// there, and a frame already recorded reads the value it was recorded
    /// with.
    ///
    /// **There is nothing to refuse and no `supports_` probe beside it.** The
    /// selector is a lane of a uniform block read by a branch every device
    /// already runs, so unlike the wireframe there is no second pipeline for a
    /// device to decline to build.
    pub const fn set_tonemap_curve(&mut self, curve: tonemap::TonemapCurve) {
        self.tonemap_curve = curve;
    }

    /// The operator in force, on [`exposure`](Self::exposure)'s terms: the
    /// value the next frame will be drawn with.
    #[must_use]
    pub const fn tonemap_curve(&self) -> tonemap::TonemapCurve {
        self.tonemap_curve
    }

    /// How large the internal render target is as a fraction of the extent
    /// [`begin_frame`](Self::begin_frame) is handed, clamped to
    /// `MIN_RENDER_SCALE..=1.0`.
    ///
    /// **This is the largest performance knob this renderer has.** Every pass
    /// before the upscale costs what its extent costs, so a scale of `0.7` is
    /// roughly half the shading work of `1.0`; the UI is composited onto the
    /// target afterwards at native resolution, so text stays sharp while the 3D
    /// frame gets cheap. `docs/rendering.md` (_What the deleted
    /// 48-post-processing plan left behind_) is where that trade is written down.
    ///
    /// **`1.0` is not a special case with a fast path, it is the absence of the
    /// feature.** At full scale the internal extent *is* the caller's, the post
    /// chain writes the target directly, and no upscale pass is recorded — which
    /// is what makes a renderer nobody has called this on draw the frame it drew
    /// before the knob existed, bit for bit.
    ///
    /// **Above `1.0` is clamped away rather than supported.** Supersampling
    /// wants a box or Lanczos reduction and `upscale.slang` is a Catmull-Rom
    /// *reconstruction*; running it as a minification filter would alias, which
    /// is the opposite of what a caller asking for it wants. A non-finite scale
    /// is clamped to `1.0` for the same reason a `NaN` extent would be refused:
    /// the failure it produces is a zero-sized target somewhere downstream.
    ///
    /// Takes effect on the next [`begin_frame`](Self::begin_frame), on
    /// [`set_exposure`](Self::set_exposure)'s terms exactly — a frame already
    /// recorded is drawn at the scale it was recorded with.
    pub fn set_render_scale(&mut self, scale: f32) {
        self.render_scale = if scale.is_finite() {
            scale.clamp(MIN_RENDER_SCALE, 1.0)
        } else {
            1.0
        };
    }

    /// The render scale in force, after the clamp
    /// [`set_render_scale`](Self::set_render_scale) applied.
    ///
    /// The read-back half, on [`exposure`](Self::exposure)'s terms.
    #[must_use]
    pub const fn render_scale(&self) -> f32 {
        self.render_scale
    }

    /// The anisotropy the base-colour page is sampled with, in force from the
    /// next [`begin_frame`](Self::begin_frame).
    ///
    /// Topic 43's filtering rung, the player's half:
    /// [`anisotropy_for`](Self::anisotropy_for) is what a renderer nobody has
    /// called this on samples with, and this is what a settings row moves it
    /// to. Clamped to `1.0..=max_sampler_anisotropy` where the device was
    /// granted [`Features::SAMPLER_ANISOTROPY`] and to exactly `1.0` where it
    /// was not — the row can turn the filter off or push it to the device's
    /// ceiling, and nothing it asks reaches a `create_sampler` that would
    /// refuse it. A value that is not a number is the default, on
    /// [`set_render_scale`](Self::set_render_scale)'s terms.
    ///
    /// **A sampler is a resource a bind group holds by handle**, so a new
    /// anisotropy is a new sampler, and every group of the mesh layout has to
    /// be rebuilt to name it. That happens per frame slot, at the slot's own
    /// `begin_frame`, which is the moment the ring guarantees the slot's
    /// previous submission has retired — the guarantee every host write in
    /// that call already leans on — so a frame in flight goes on naming the
    /// sampler it was recorded with, and the replaced sampler is destroyed once
    /// no slot names it. This call creates the sampler and nothing else, and
    /// asking for the anisotropy already in force creates nothing.
    ///
    /// # Errors
    ///
    /// `create_sampler`'s, and the renderer is unchanged — the sampler in force
    /// stays in force.
    pub fn set_anisotropy(&mut self, device: &dyn Device, anisotropy: f32) -> Result<(), HalError> {
        let caps = device.caps();
        let ceiling = if caps.features.contains(Features::SAMPLER_ANISOTROPY) {
            caps.limits.max_sampler_anisotropy
        } else {
            1.0
        };
        let wanted = if anisotropy.is_finite() {
            anisotropy.clamp(1.0, ceiling)
        } else {
            Self::anisotropy_for(&caps)
        };
        // Bit-equal rather than within an epsilon: both sides came out of the
        // same clamp, and a row that lands on the value in force must not
        // rebuild every group for it.
        if wanted.to_bits() == self.anisotropy.to_bits() {
            return Ok(());
        }
        let sampler = Self::create_page_sampler(device, wanted)?;
        self.retired_pages
            .push(RetiredPage::Sampler(std::mem::replace(
                &mut self.base_color_sampler,
                sampler,
            )));
        self.anisotropy = wanted;
        Ok(())
    }

    /// The anisotropy in force, after the clamp
    /// [`set_anisotropy`](Self::set_anisotropy) applied.
    ///
    /// The read-back half, on [`render_scale`](Self::render_scale)'s terms.
    #[must_use]
    pub const fn anisotropy(&self) -> f32 {
        self.anisotropy
    }

    /// The anisotropy the base-colour page's sampler is created with on a
    /// device of `caps`: [`DEFAULT_ANISOTROPY`] clamped to
    /// [`Limits::max_sampler_anisotropy`](crcbl_hal::Limits) where
    /// [`Features::SAMPLER_ANISOTROPY`] was granted, and `1.0` where it was
    /// not.
    ///
    /// **Granted, not supported.** The feature is optional at every open site —
    /// [`Features::GPU_DRIVEN`] does not carry it — and a device opened without
    /// asking refuses a sampler above one even on hardware that has it, which
    /// is the shape every backend's `create_sampler` documents. So the question
    /// is what this device was opened *with*, and a caller that wants the
    /// default anisotropy has to name the feature beside the others it asks
    /// for. `crcbl-webgpu` withholds the feature and reports a ceiling of one,
    /// so through this function a browser samples isotropically
    /// (`docs/browser.md`, _Anisotropy: the limit says one, the replayer
    /// passes more through_).
    #[must_use]
    pub fn anisotropy_for(caps: &DeviceCaps) -> f32 {
        if caps.features.contains(Features::SAMPLER_ANISOTROPY) {
            DEFAULT_ANISOTROPY.min(caps.limits.max_sampler_anisotropy)
        } else {
            1.0
        }
    }

    /// The base-colour page's sampler at `anisotropy`, which the caller has
    /// already held to the device — [`anisotropy_for`](Self::anisotropy_for)
    /// at build, [`set_anisotropy`](Self::set_anisotropy)'s clamp after.
    ///
    /// **Trilinear over the whole chain, anisotropic where the device is** —
    /// topic 43's filtering rung: a minified surface
    /// reads the level its footprint matches instead of shimmering through
    /// level 0, a magnified one blends four texels instead of stepping between
    /// them, and a surface at a grazing angle keeps its detail along the long
    /// axis of its footprint rather than blurring to the short one. A second
    /// sampler object rather than sharing the tonemap's, so a capture names
    /// each for what it filters.
    ///
    /// **`Repeat`, not `ClampToEdge`**, and that is what `mesh.slang`'s
    /// `TILING_PHYSICAL` needs: a physical UV runs to `world_extent /
    /// tile_metres`, past `0..1` on any face wider than one tile, and only a
    /// wrapping address mode makes the page tile across it rather than
    /// smearing its edge row. `TILING_AUTHORED` is unaffected — its UV is the
    /// vertex's, which the meshes author inside `0..1`, so a wrapped and a
    /// clamped read return the same nearest texel for it.
    fn create_page_sampler(
        device: &dyn Device,
        anisotropy: f32,
    ) -> Result<SamplerHandle, HalError> {
        device.create_sampler(&SamplerDesc {
            label: Some("material base colour"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Linear,
            address_mode: [SamplerAddressMode::Repeat; 3],
            anisotropy,
            ..SamplerDesc::default()
        })
    }

    /// The extent the next frame handed `target` is actually drawn at, at the
    /// render scale in force.
    ///
    /// Test-only: a frame takes its extents at the scale its `begin_frame`
    /// froze, through [`scaled_extent`](Self::scaled_extent), and this is the
    /// prediction a test checks that against.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    fn internal_extent(&self, target: (u32, u32)) -> (u32, u32) {
        Self::scaled_extent(self.render_scale, target)
    }

    /// The extent a frame handed `target` is drawn at under `scale` — what a
    /// frame's own extents are taken at, with
    /// [`frame_render_scale`](Self::frame_render_scale).
    ///
    /// Rounds rather than truncates, and floors at one texel in each dimension:
    /// a zero here would reach a transient image description, and an image of
    /// zero extent is a device error rather than a small frame. A caller who
    /// minimised the window already hands a zero extent through, and that path
    /// is unchanged — `max(1)` on a zero is one either way.
    fn scaled_extent(scale: f32, target: (u32, u32)) -> (u32, u32) {
        if scale >= 1.0 {
            return target;
        }
        let scale = f64::from(scale);
        (
            ((f64::from(target.0) * scale).round() as u32).max(1),
            ((f64::from(target.1) * scale).round() as u32).max(1),
        )
    }

    /// The exposure in force, after the clamp
    /// [`set_exposure`](Self::set_exposure) applied.
    ///
    /// The read-back half, on [`ground_grid`](Self::ground_grid)'s terms: what a
    /// caller wants is the number the frame is drawn with, not the one it asked
    /// for — which is also what makes a multiplicative step land on the end of
    /// the range rather than run past it.
    #[must_use]
    pub const fn exposure(&self) -> f32 {
        self.exposure
    }

    /// Whether `device` can draw the wireframe view at all.
    ///
    /// The question [`set_wireframe`](Self::set_wireframe) answers with an
    /// error, asked **before** anything is switched on — so an application can
    /// tell its user that this device has no wireframe rather than binding a key
    /// that fails, and can say so once at start-up instead of on every press.
    /// WebGPU has no line fill mode at all, so the browser is the case this
    /// exists for and not a hypothetical.
    ///
    /// An associated function rather than a method: it is a fact about the
    /// device, and a caller wants it before it has decided anything.
    #[must_use]
    pub fn supports_wireframe(device: &dyn Device) -> bool {
        device.caps().supports(Features::POLYGON_MODE_LINE)
    }

    /// Asks every camera's cull to drop what is hidden or too small to see —
    /// topic 03 §3.3's occlusion cull and its
    /// small-feature test. See [`crate::occlusion_cull`].
    ///
    /// [`OcclusionCulling::occlusion`] **changes no pixel**: the first phase
    /// guesses from the previous frame's depth, the second tests every rejected
    /// instance against this frame's, and only the second's rejections are
    /// dropped. [`OcclusionCulling::small_feature_pixels`] does change pixels,
    /// and is off unless a threshold is named.
    ///
    /// Taken from the next [`begin_frame`](Self::begin_frame), and combined with
    /// the `r_occlusion_cull` and `r_small_feature_px` console switches — either
    /// side turning a cull on turns it on. A wireframe frame culls by the frustum
    /// alone, because a wireframe shows the edges a depth test would hide.
    pub fn set_occlusion_culling(&mut self, culling: OcclusionCulling) {
        self.occlusion_culling = culling;
    }

    /// Whether a skinned frame skips the dispatch of a region nothing this
    /// frame can draw — **on** by default.
    ///
    /// A region is skipped only when every object drawn out of it carries a
    /// [`SkinnedInstanceDesc::bounds`] box, and that box is outside the camera
    /// of every view the frame records and outside every shadow cull it
    /// redraws — a map the cadence holds draws nothing this frame — and every
    /// cull the probe updater draws through with shadows off.
    /// An object with no box keeps its region dispatched, and so does a region
    /// no object is drawn out of. The host asks the device cull's question with
    /// slack in the safe direction, so a skipped object is one no cull draws.
    ///
    /// **An object that comes back into view is at rest for one frame**: its
    /// region's halves hold the poses of the last frame that skinned it, so the
    /// frame it returns on writes its current half into both base lanes, as an
    /// object's first frame out of a region does. Its own travel is still
    /// reported. [`skinned_regions_skipped`](Self::skinned_regions_skipped)
    /// says how many regions a frame skipped.
    ///
    /// **Off is the opt-out for a caller that reads a region back**: a skipped
    /// region's halves keep an older pose, which nothing in this renderer reads,
    /// and which a readback of [`vertex_buffer`](Self::vertex_buffer) would. It
    /// is also the other half of a price. Both settings draw the same colour;
    /// the motion target differs on the frame a skipped object returns, which
    /// reads no deformation motion with the cull on and the motion its pose
    /// made since the frame before with it off.
    ///
    /// Read by the next call that records a frame's passes —
    /// [`add_skinned_passes`](Self::add_skinned_passes),
    /// [`add_skinned_passes_with_overlay`](Self::add_skinned_passes_with_overlay)
    /// or [`add_passes_with_views`](Self::add_passes_with_views) — and moot for
    /// one handed no [`Skinning`].
    pub fn set_skinning_culls(&mut self, on: bool) {
        self.skinning_culls = on;
    }

    /// Whether a point light's shadow cull tags each caster with the faces of
    /// its cube it reaches, so each face draws only those — **on** by default.
    ///
    /// Off is the cull this replaced: one test against the light's box, and
    /// every caster in it drawn into all six faces for the rasteriser to clip.
    /// The two write the same atlas, texel for texel — the six faces' pyramids
    /// tile the box, so a caster a face drops has no texel in that face's tile —
    /// and the switch exists so a test can hold them against each other and a
    /// price can be read off both.
    pub fn set_point_face_culls(&mut self, on: bool) {
        self.point_face_culls = on;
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
        self.shadow_view_tamper = tamper;
    }

    /// What [`set_occlusion_culling`](Self::set_occlusion_culling) last asked
    /// for, before the console switches and the wireframe are applied.
    #[must_use]
    pub const fn occlusion_culling(&self) -> OcclusionCulling {
        self.occlusion_culling
    }

    /// The culls the next frame runs: [`occlusion_culling`](Self::occlusion_culling)
    /// with the console switches applied, and nothing on a wireframe frame.
    #[must_use]
    pub fn resolved_occlusion_culling(&self) -> OcclusionCulling {
        if self.wireframe_on {
            return OcclusionCulling::OFF;
        }
        let console_pixels = crate::occlusion_cull::r_small_feature_px.get_f32();
        OcclusionCulling {
            occlusion: self.occlusion_culling.occlusion
                || crate::occlusion_cull::r_occlusion_cull.get_bool(),
            small_feature_pixels: self
                .occlusion_culling
                .small_feature_pixels
                .or((console_pixels > 0.0).then_some(console_pixels)),
        }
    }

    /// Draws the scene's triangles as lines, or goes back to filling them.
    ///
    /// **Off by default.** Every sample and every golden image predates the
    /// view, so a renderer nobody has called this on records exactly the frame
    /// it always did.
    ///
    /// # What it is, and what it is not
    ///
    /// The **colour pass** alone changes fill mode. The depth prepass and the
    /// shadow cascades keep drawing filled triangles, because they are what the
    /// occlusion pair and the shadow lookups read and depth drawn as lines is
    /// depth with holes in it. So a wireframe frame is the same geometry, the
    /// same shading and the same lights, rasterised as edges: what was inside a
    /// triangle becomes the clear colour, and what was on its edge stays lit.
    ///
    /// # It is built on the first `true`
    ///
    /// The pipeline is compiled here rather than beside the filled one at
    /// [`with_scene`](Self::with_scene), and that is the trade this
    /// call makes: one pipeline compile on the first press — a hitch, in a view
    /// the user just asked for — against a second compile in the start-up of
    /// every sample, golden run and headless test that never asks for one. Later
    /// calls only flip the switch, and a `false` leaves the pipeline built, for
    /// [`set_ground_grid`](Self::set_ground_grid)'s reason: releasing something
    /// the frames in flight may still be recording against is what
    /// [`destroy`](Self::destroy) — which already requires an idle device — is
    /// for.
    ///
    /// # Errors
    ///
    /// [`HalError::UnsupportedFeatures`] naming
    /// [`Features::POLYGON_MODE_LINE`](crcbl_hal::Features::POLYGON_MODE_LINE)
    /// when `on` is `true` on a device that has not got it — ask
    /// [`supports_wireframe`](Self::supports_wireframe) first. Refused rather
    /// than quietly filled: a caller who asked for a wireframe and got a solid
    /// frame back with no error has no way to tell that from a wireframe of a
    /// solid-looking model.
    ///
    /// [`HalError`] from the pipeline otherwise. **Nothing is left switched on
    /// when either happens**: the view stays as it was.
    pub fn set_wireframe(&mut self, device: &dyn Device, on: bool) -> Result<(), HalError> {
        if !on {
            self.wireframe_on = false;
            return Ok(());
        }
        if self.wireframe_pipeline.is_none() {
            if !Self::supports_wireframe(device) {
                return Err(HalError::UnsupportedFeatures {
                    missing: Features::POLYGON_MODE_LINE,
                });
            }
            let modules = MeshModules::new(device, self.emit, self.culls_clusters)?;
            let line = |cull| {
                modules.color_pipeline(
                    device,
                    self.mesh_pipeline_layout,
                    PolygonMode::Line,
                    cull,
                    "wireframe",
                )
            };
            let [back, none] = MeshModules::SIDES;
            // The twin only where the shaded pass has one — see
            // [`SidedPipelines`] — so a wireframe covers exactly the buckets
            // the shaded frame beside it draws.
            let single = line(back);
            let double = self.mesh_pipeline.double.map(|_| line(none)).transpose();
            modules.destroy(device);
            // **Both or neither.** A caller that got one twin back would draw a
            // frame missing every double-sided surface and nothing would say
            // so; released here rather than kept, because `destroy` is what
            // releases what this field holds and it holds nothing yet.
            let pipelines = match (single, double) {
                (Ok(single), Ok(double)) => SidedPipelines { single, double },
                (Ok(built), Err(error)) | (Err(error), Ok(Some(built))) => {
                    device.destroy_graphics_pipeline(built);
                    return Err(error);
                }
                (Err(error), Ok(None) | Err(_)) => return Err(error),
            };
            self.wireframe_pipeline = Some(pipelines);
        }
        self.wireframe_on = true;
        Ok(())
    }

    /// Whether the colour pass draws lines instead of filled triangles.
    ///
    /// The read-back half of [`set_wireframe`](Self::set_wireframe), and the
    /// observable a test asking "is this frame a wireframe" wants: a renderer
    /// that built the pipeline and then switched it off answers `false`, because
    /// what it draws is what the question is about.
    #[must_use]
    pub const fn wireframe(&self) -> bool {
        self.wireframe_on
    }

    /// Draws each surface's **world-space** normal instead of shading it, so a
    /// modeller can see whether the normals a document carries are sane.
    ///
    /// **Off by default**, on [`set_wireframe`](Self::set_wireframe)'s terms: it
    /// is a tool's view of a document, and every sample and every golden image
    /// predates it. It takes effect on the next
    /// [`begin_frame`](Self::begin_frame), which is what writes the block.
    ///
    /// # What the colours mean
    ///
    /// The conventional encoding, `n * 0.5 + 0.5` into RGB: +X reads red, +Y
    /// green, +Z blue, and a face whose winding was inverted reads the
    /// **complement** of the colour it should have. A missing or degenerate
    /// normal reads as whatever the vertex data actually holds rather than as the
    /// plausible shading a light would have given it, which is the point.
    ///
    /// # World space, not view space
    ///
    /// The two diagnose different things and this one is world space, so a face
    /// keeps its colour while the camera orbits: "is this face inverted" is then
    /// something a modeller *sees*, instead of inferring it from a picture that
    /// re-colours whenever they move. View-space normals answer the other
    /// question — is this normal smooth, is this seam split — by re-colouring on
    /// purpose, and they are not a thing this block could express anyway: it
    /// carries `view_proj` and no separate view matrix, so there is no rotation in
    /// the shader to take a normal into eye space with.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// Unlike the wireframe, which needs a second pipeline and so a device that
    /// can build one: this is one lane of the frame's uniform block — see
    /// [`FrameUniforms::NORMALS_VIEW_ON`] — read by a branch in the fragment
    /// stage every device already runs. There is nothing to refuse and nothing to
    /// release, which is why it cannot fail and there is no `supports_` probe
    /// beside it.
    ///
    /// The tonemap still applies: at
    /// [`DEFAULT_EXPOSURE`](crcbl_shaders::tonemap::DEFAULT_EXPOSURE) its operator
    /// is the identity on `0..=1` and the encoded normal reaches the swapchain
    /// exactly, and at any other exposure the picture is scaled per channel — so
    /// which channel dominates a face never changes, but a caller reading exact
    /// values wants [`set_exposure`](Self::set_exposure) left alone.
    ///
    /// [`FrameUniforms::NORMALS_VIEW_ON`]: crcbl_shaders::mesh::FrameUniforms::NORMALS_VIEW_ON
    pub const fn set_normals_view(&mut self, on: bool) {
        self.normals_view = on;
    }

    /// Sets the exponential height fog the colour pass composites over every
    /// shaded surface.
    ///
    /// Topic 43 §4's cheapest large win: distance
    /// reads as distance, a valley fills while a hilltop stays clear, and it
    /// costs four numbers in a block every pipeline already binds.
    ///
    /// # It adds no pass and cannot fail
    ///
    /// On [`set_normals_view`](Self::set_normals_view)'s terms exactly — two
    /// rows of the frame's uniform block, read by arithmetic in the fragment
    /// stage every device already runs. There is nothing to build, so there is
    /// nothing to refuse and no `supports_` probe beside it.
    ///
    /// # Off is exactly off
    ///
    /// [`Fog::NONE`] is the default and a zero density is an *exact* identity,
    /// not an approximate one: the optical depth is zero, its transmittance is
    /// exactly one, and `mesh.slang` composites as `lit * t + fog * (1 - t)`
    /// rather than as a `lerp`, which at `t == 1` would return
    /// `fog + (lit - fog)` and lose the low bits of an HDR radiance far from
    /// the fog colour. So this feature moves no frame it is not switched on
    /// for.
    ///
    /// # What it does not fog
    ///
    /// The screen-space reflections `ssr_blur.slang` adds **after** this pass,
    /// which arrive unfogged onto an already-fogged surface — see
    /// `docs/backlog/rendering-reflections-gaps.md`. Fog is applied where the
    /// radiance is finished, and the reflection composite is one pass later.
    pub const fn set_fog(&mut self, fog: Fog) {
        self.fog = fog;
    }

    /// Lights the scene with a gradient sky, on top of whatever ambient and
    /// irradiance grid it already has.
    ///
    /// Topic 43 §8's rung. [`Sky`] is three
    /// radiances — zenith, horizon, ground — and what reaches a surface is that
    /// gradient projected onto the L1 basis the probe grid already uses, so a
    /// surface facing up receives the sky and one facing down the ground's
    /// bounce. Three colours, no extra pass.
    ///
    /// # It adds no pass and cannot fail
    ///
    /// On [`set_fog`](Self::set_fog)'s terms exactly — three rows of the
    /// frame's uniform block and three dot products in a fragment stage every
    /// device already runs. Nothing to build, so nothing to refuse and no
    /// `supports_` probe beside it.
    ///
    /// # Off is exactly off
    ///
    /// [`Sky::NONE`] is the default and a black gradient projects to every
    /// coefficient zero — each is a product with a zero factor — so the
    /// fragment stage adds `max(0, 0)` and the ambient sum is the one it was
    /// before this existed, bit for bit.
    ///
    /// # What it does not do
    ///
    /// **Draw anything.** The background is still the scene target's clear
    /// colour, and a scene lit by a sky it cannot see is what this rung leaves
    /// behind until the pass that draws the gradient lands. The environment
    /// `ssr.slang` falls back to on a missed ray is still the probe grid's, so
    /// a mirror under a sky still reflects whatever the probes hold.
    pub const fn set_sky(&mut self, sky: Sky) {
        self.sky = sky;
    }

    /// Replaces the gradient with Hillaire's atmosphere, or `None` to put the
    /// gradient back.
    ///
    /// Topic 43 §8. A frame with an atmosphere takes
    /// it for all three of the things a sky is: the background the sky pass
    /// draws, the L1 ambient term `mesh.slang` adds, and the environment
    /// `ssr.slang` falls back to when a ray hits nothing. The
    /// [`Sky`] a caller may also have set is not read on those frames.
    ///
    /// # What it costs
    ///
    /// **A march on the host, not on the device.** The first
    /// [`begin_frame`](Self::begin_frame) after this is called marches
    /// [`crcbl_shaders::atmosphere::SkyView`] whole, which is tens of
    /// milliseconds of CPU — a renderer with no LUT has no sky, so that one is
    /// paid where it is asked for. Every later move of the sun is marched
    /// [`SKY_VIEW_BUILD_ROWS`] rows per frame with the last finished LUT still
    /// drawn, so no frame after the first pays the whole march;
    /// `refresh_sky_view` is where that is written down, including what a sun
    /// that moves *every* frame gets. A frame whose
    /// sun has not moved costs the comparison that finds nothing to do and
    /// nothing else: the LUT's two projections are cached beside it. The device
    /// pays four buffer loads and a blend, which is what the gradient pays.
    ///
    /// # Off is exactly off
    ///
    /// `None` is the default, and a renderer nobody calls this on writes the
    /// same block, adds the same passes and draws the same frame it did before
    /// this existed — `sky.slang`'s arm is
    /// [`crcbl_shaders::sky::ATMOSPHERE_OFF`], which is exactly zero.
    ///
    /// # What it does not do
    ///
    /// **Draw the sun.** The LUT holds the scattered sky and not the disc, as
    /// the paper's does; the sun itself is the [`DirectionalLight`] the forward
    /// pass already shades with, and pointing the two the same way is the
    /// caller's job.
    ///
    /// **Put the air in front of a surface.** That is the paper's third LUT and
    /// this engine's froxel column, and neither reads this.
    pub fn set_atmosphere(&mut self, atmosphere: Option<Atmosphere>) {
        self.atmosphere = atmosphere;
    }

    /// The bodies of water every view draws — `docs/plan/55-water.md`'s rung 1,
    /// and this crate's `water` module for how.
    ///
    /// Replaces whatever was set before. Each body is meshed here, by
    /// [`crcbl_water::surface_mesh`], and the result is uploaded to each frame
    /// slot as that slot next begins, so the call touches no device and a frame
    /// still in flight keeps the buffers it was submitted with. The first frame
    /// with a body builds each view's water passes — a hitch, cold, on that
    /// frame, which [`prepare_content`](Self::prepare_content) moves under a
    /// loading screen.
    ///
    /// # Off is exactly off
    ///
    /// An empty slice is the default, and a renderer with no bodies records no
    /// water pass at all: the frame it draws is the one it drew before this
    /// existed, bit for bit. Water is content, not a
    /// [`RenderEffects`] bit, on [`set_sky`](Self::set_sky)'s terms.
    ///
    /// # Errors
    ///
    /// [`crcbl_water::BodyError`] for the first body that cannot be meshed —
    /// too few points, a non-finite coordinate, an outline that crosses itself,
    /// a negative coefficient — and then **nothing is replaced**: the bodies set
    /// before this call go on drawing.
    pub fn set_water(
        &mut self,
        bodies: &[crcbl_water::WaterBody],
    ) -> Result<(), crcbl_water::BodyError> {
        self.water.set(bodies)
    }

    /// The bodies of water this renderer draws, as they were last set.
    #[must_use]
    pub fn water(&self) -> &[crcbl_water::WaterBody] {
        self.water.bodies()
    }

    /// The field of grass every view draws — `docs/plan/57-grass.md`'s rungs G1
    /// and G3, and this crate's `grass` module for how.
    ///
    /// Replaces whatever was set before. The field's ground, cover map, blade
    /// table and per-tile blocks are uploaded here, and the buffers a dispatch
    /// writes are created here; a field replaced while a frame is in flight
    /// leaves its resources alive until the ring has come round, so the call is
    /// safe at any point between frames. The field is drawn from the next
    /// [`begin_frame`](Self::begin_frame) on, which builds each view's grass
    /// passes the first time it sees one — a hitch, cold, on that frame, which
    /// [`prepare_content`](Self::prepare_content) moves under a loading screen.
    ///
    /// # Off is exactly off
    ///
    /// [`None`] is the default, and a renderer with no field records no grass
    /// pass at all: the frame it draws is the one it drew before this existed,
    /// bit for bit. Grass is content, not a [`RenderEffects`] bit, on
    /// [`set_water`](Self::set_water)'s terms.
    ///
    /// # Errors
    ///
    /// [`crate::grass::SetError::Field`] for a description the field itself
    /// refuses — no tiles, a zero texel scale, an empty blade table — and then
    /// **nothing is replaced**: the field set before this call goes on drawing.
    /// [`crate::grass::SetError::Hal`] for a seam call that failed, on the same
    /// terms.
    pub fn set_grass(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        field: Option<&crate::grass::GrassField>,
    ) -> Result<(), crate::grass::SetError> {
        self.grass.set(device, queue, field)
    }

    /// The field of grass this renderer draws, as it was last set.
    #[must_use]
    pub fn grass(&self) -> Option<&crate::grass::GrassField> {
        self.grass.field()
    }

    /// Builds every view's water and grass passes for the bodies and the field
    /// set now, so the first frame that draws them does not.
    ///
    /// **Optional, and for a loading screen.** Without it the first frame with
    /// a body or a field builds them — a hitch, cold, on that frame. Called
    /// after [`set_water`](Self::set_water) and
    /// [`set_grass`](Self::set_grass) while a game is still loading, it pays
    /// the same compiles with `service` between them, on
    /// [`with_scene_serviced`](Self::with_scene_serviced)'s terms. A view that
    /// holds a pass already keeps it, and a view made after this call builds
    /// its own on its first frame with them.
    ///
    /// Between frames, on [`create_view`](Self::create_view)'s terms: it
    /// creates objects and records nothing.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the device. The view that failed holds what it held
    /// before; the views before it keep what this call built them, which is
    /// what their next frame would have built.
    pub fn prepare_content(
        &mut self,
        device: &dyn Device,
        service: &mut dyn FnMut(),
    ) -> Result<(), HalError> {
        let water = !self.water.bodies().is_empty();
        let grass = self.grass.field().is_some();
        for view in std::iter::once(&mut self.primary).chain(self.views.iter_mut().flatten()) {
            view.build_content(device, water, grass, service)?;
        }
        Ok(())
    }

    /// The two buffers the grass generation pass writes, or [`None`] for a
    /// renderer with no field.
    ///
    /// What `crcbl`'s `render_e2e` copies back to check the placement blade by
    /// blade and to read each slot's instance count, on
    /// [`froxel_buffers`](Self::froxel_buffers)' terms — see
    /// [`crate::grass::GrassBuffers`] for the layout. They hold whatever the
    /// last frame that generated left there, which for a field nobody has drawn
    /// yet is undefined rather than empty.
    #[must_use]
    pub fn grass_buffers(&self) -> Option<crate::grass::GrassBuffers> {
        self.grass.buffers()
    }

    /// The two authored wind layers `docs/plan/56-wind.md`'s decision 1 names,
    /// as the GPU copy of the field samples them.
    ///
    /// [`None`] restores the calm placeholder: one texel of no deflection and
    /// one of zero intensity, which is what makes a field with no weather set
    /// stand still. A replaced pair waits for the ring exactly as a replaced
    /// field does, and like a field it is drawn from the next `begin_frame` on:
    /// the frame freezes its layers with its field.
    ///
    /// The new pair is uploaded in one batch that is **not waited for**, on
    /// the build's terms: `queue` must be the device's graphics queue, and
    /// the batch's staging is retired by a later `begin_frame`.
    ///
    /// # Errors
    ///
    /// [`crate::grass::WindLayerError`] for a layer that is not four bytes a
    /// texel of the grid it came with, a `queue` that is not the device's
    /// graphics queue, or a seam call that failed.
    pub fn set_wind_layers(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        layers: Option<&crate::grass::WindLayers>,
    ) -> Result<(), crate::grass::WindLayerError> {
        crcbl_frame::require_frame_queue(device, queue, "a forward renderer's wind layers")?;
        let pending = self.grass.set_wind_layers(device, queue, layers)?;
        self.uploads_in_flight.push(pending);
        Ok(())
    }

    /// The wind's uniform block for the frames from here on —
    /// `crcbl_wind::WindField::gpu_params`, which is where the authoritative
    /// `f64` formula is narrowed to `f32`.
    ///
    /// Everything in it is camera-relative or already wrapped, so a caller
    /// writes it once per frame from the field's own state and never from a
    /// world-scale coordinate. The default is a base speed of zero, which is
    /// calm.
    pub const fn set_wind(&mut self, params: crcbl_shaders::wind::WindParams) {
        self.wind = params;
    }

    /// The wind block this renderer writes, as it was last set.
    #[must_use]
    pub const fn wind(&self) -> crcbl_shaders::wind::WindParams {
        self.wind
    }

    /// The atmosphere this renderer draws, if it has one.
    #[must_use]
    pub const fn atmosphere(&self) -> Option<Atmosphere> {
        self.atmosphere
    }

    /// Draws each cluster tinted by the DAG level it was decimated to, instead
    /// of shading it.
    ///
    /// **The picture cluster LOD's whole claim rests on**: one mesh spanning
    /// several levels across its own surface is a statement a test can assert
    /// and nobody can see, and this is what makes it visible. The mesh path
    /// tints per cluster; the two indirect paths select one level per instance
    /// and have no per-cluster level at all, so they draw one flat grey — which
    /// is the comparison rather than a shortfall.
    ///
    /// Costs what [`set_normals_view`](Self::set_normals_view) costs: one lane
    /// of the frame's uniform block, read by a branch every device already runs.
    /// Nothing to build, nothing to refuse, nothing to release.
    ///
    /// **Wins over the normals view when both are on**, because the two share a
    /// lane and the fragment stage tests this one first.
    pub const fn set_lod_view(&mut self, on: bool) {
        self.lod_view = on;
    }

    /// Whether the colour pass tints clusters by their DAG level.
    ///
    /// **What was asked for, not what is drawn.** The three debug views share
    /// one lane and resolve in one order, so a renderer with this and
    /// [`set_heatmap`](Self::set_heatmap) both on draws the heatmap and still
    /// answers `true` here — the caller's setting is what a caller's toggle has
    /// to read back, and [`debug_view`](Self::debug_view) is what says which one
    /// the frame actually took.
    #[must_use]
    pub const fn lod_view(&self) -> bool {
        self.lod_view
    }

    /// Shades each cluster by the **projected screen-space error** the LOD
    /// selection judged it on, instead of shading it.
    ///
    /// The LOD tint's sibling, and the other half of topic 25's
    /// pair: [`set_lod_view`](Self::set_lod_view) answers "which level am I
    /// looking at", and this answers "how close to the budget is this, and where
    /// is the selection about to switch". The number is the one
    /// `draw_gen.slang`'s `group_is_expanded` compared against the budget — a
    /// cluster's *producing* group's error, projected from this frame's eye at
    /// this frame's pixels per unit.
    ///
    /// # What the colours mean
    ///
    /// A ramp that climbs in luminance from a cold floor to white, with a hue
    /// break at each of the two budgets: the hold budget where the hysteresis
    /// band starts, and the expand budget at the top, which is white. So the two
    /// budgets draw themselves as contour lines across the surface, and
    /// "brighter is closer to switching" reads even in a greyscale screenshot.
    /// `mesh_cluster.slang`'s `HEAT_UNDER_LOW` carries the ramp in full, and
    /// `crcbl_shaders`' `the_heatmap_ramp_climbs_in_luminance` is what holds it
    /// to being readable as an ordering.
    ///
    /// A cluster nothing simplified — the original surface, at the bottom of the
    /// DAG — costs exactly zero and takes the ramp's floor.
    ///
    /// # Mesh path only, and that is the capability rather than a shortfall
    ///
    /// A per-cluster error exists only where selection is per cluster.
    /// [`GeometryPath::IndirectCount`] and [`GeometryPath::IndirectPerBatch`]
    /// choose one level per *instance*, so there is no per-cluster number for
    /// them to shade by and `mesh.slang`'s vertex stage writes the same flat grey
    /// the LOD tint gets. Standing the two beside each other is the comparison.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly — plus one
    /// storage-buffer read in the mesh stage, which the mesh path's layout
    /// already carries. Nothing to build, nothing to refuse, nothing to release.
    ///
    /// **Wins over both the LOD tint and the normals view when several are on**;
    /// see [`debug_view`](Self::debug_view), which is that order stated once.
    ///
    /// [`GeometryPath::IndirectCount`]: crcbl_hal::GeometryPath::IndirectCount
    /// [`GeometryPath::IndirectPerBatch`]: crcbl_hal::GeometryPath::IndirectPerBatch
    pub const fn set_heatmap(&mut self, on: bool) {
        self.heatmap = on;
    }

    /// Whether the colour pass shades clusters by their projected error.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms.
    #[must_use]
    pub const fn heatmap(&self) -> bool {
        self.heatmap
    }

    /// Draws the ambient-occlusion channel alone, as grey, instead of shading.
    ///
    /// One is white and fully occluded is black — the buffer the forward pass
    /// multiplies its ambient term by, shown as itself. **This is how the AO
    /// ladder — GTAO against the eight-tap hemisphere — is compared at all:** a
    /// composited frame shows occlusion times albedo times ambient, and a
    /// difference in the first is not separable from a difference in the other
    /// two by looking at the result.
    ///
    /// # What it draws with occlusion switched off
    ///
    /// White, everywhere. A frame without
    /// [`RenderEffects::AMBIENT_OCCLUSION`] binds a 1×1 white image in place of
    /// a computed channel, and this view shows that image rather than pretending
    /// to a channel nothing computed — "no occlusion was computed" and "nothing
    /// occludes here" are the same value to the shading, and the view does not
    /// get to disagree with the shading about it.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly. Unlike the
    /// tint and the heatmap it needs nothing from the geometry stage, so it
    /// draws on every [`GeometryPath`] rather than on
    /// the mesh-shader one alone.
    ///
    /// **Wins over every other view when several are on**; see
    /// [`debug_view`](Self::debug_view), which is that order stated once.
    pub const fn set_occlusion_view(&mut self, on: bool) {
        self.occlusion_view = on;
    }

    /// Whether the colour pass draws the occlusion channel instead of shading.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms.
    #[must_use]
    pub const fn occlusion_view(&self) -> bool {
        self.occlusion_view
    }

    /// Draws each fragment's motion vector instead of shading it.
    ///
    /// The two components are stretched by
    /// [`MOTION_VIEW_SCALE`](crcbl_shaders::mesh::MOTION_VIEW_SCALE) and centred
    /// on grey, into red and green, with blue left at zero. A pixel at rest is
    /// grey in both channels to within one half-float step —
    /// [`MOTION_VIEW_SCALE`](crcbl_shaders::mesh::MOTION_VIEW_SCALE) says why
    /// not exactly — and a surface travelling right and down the screen
    /// brightens both.
    ///
    /// # It is the motion-vector target's only reader today
    ///
    /// The forward pass writes a motion vector into a third colour attachment on
    /// every frame — see [`crate::targets::motion`] — and no pass reads it
    /// yet; TAA (`docs/backlog/rendering-temporal-passes.md`) is the first that
    /// will. This view is therefore what says the subtraction behind it is the
    /// right one, which is why it exists ahead of a consumer.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly, and like
    /// the occlusion view it needs nothing from the geometry stage that a
    /// shaded frame does not already produce — so it draws on every
    /// [`GeometryPath`].
    ///
    /// **Wins over every other view when several are on**; see
    /// [`debug_view`](Self::debug_view), which is that order stated once.
    pub const fn set_motion_view(&mut self, on: bool) {
        self.motion_view = on;
    }

    /// Whether the colour pass draws the motion vector instead of shading.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms.
    #[must_use]
    pub const fn motion_view(&self) -> bool {
        self.motion_view
    }

    /// Draws the occlusion channel's **bent direction** instead of shading.
    ///
    /// The three channels beside the visibility scalar, passed through as the
    /// colour: the conventional `n * 0.5 + 0.5`, so +X reads red, +Y green and
    /// +Z blue, which is the mapping
    /// [`set_normals_view`](Self::set_normals_view) already uses for a surface
    /// normal. A fragment the occlusion pass had no direction for reads as the
    /// mid grey the zero sentinel encodes to.
    ///
    /// # What it is for
    ///
    /// The bent direction is what the ambient term is sampled *along*, and a
    /// composited frame cannot show it: ambient times albedo times a
    /// direction-dependent irradiance is one colour, and a direction that is
    /// subtly wrong looks like a lighting choice. This draws the direction
    /// alone, which is how a corner that leans the wrong way out of its own
    /// wall is a thing a reviewer sees rather than infers.
    ///
    /// # What it draws with occlusion switched off
    ///
    /// Mid grey, everywhere. A frame without
    /// [`RenderEffects::AMBIENT_OCCLUSION`] binds a 1×1 placeholder holding
    /// [`BENT_NORMAL_NONE`](crcbl_shaders::ssao::BENT_NORMAL_NONE) in those
    /// three channels, and this view shows that image rather than pretending to
    /// a direction nothing computed — which is the same answer the shading
    /// takes, since `mesh.slang` reads that sentinel as "use the shading
    /// normal".
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly, and like
    /// the occlusion view it needs nothing from the geometry stage — so it
    /// draws on every [`GeometryPath`].
    ///
    /// **Wins over every other view when several are on**; see
    /// [`debug_view`](Self::debug_view), which is that order stated once.
    pub const fn set_bent_normal_view(&mut self, on: bool) {
        self.bent_normal_view = on;
    }

    /// Whether the colour pass draws the bent direction instead of shading.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms.
    #[must_use]
    pub const fn bent_normal_view(&self) -> bool {
        self.bent_normal_view
    }

    /// Tints the shaded picture by the **cascade** each sun-lit fragment's
    /// shadow was sampled from.
    ///
    /// Topic 45's eighth decision made the cascade switch a
    /// band rather than a step, and this is the picture that band is judged in:
    /// each fragment's shading multiplied by
    /// [`CASCADE_TINTS`](crcbl_shaders::mesh::CASCADE_TINTS) of the cascade it
    /// selected, and inside the band by the *blend* of the two — the same weight
    /// the visibility itself was mixed with. So the boundary reads as a
    /// gradient, and a seam where two cascades disagree shows up as a step in
    /// the gradient rather than as a ring somebody has to already suspect.
    ///
    /// # It keeps the shaded picture, which is why it loses to every other view
    ///
    /// Every other view replaces the frame; this one multiplies it, so the geometry
    /// stays readable underneath and the shadow the cascades produced is still
    /// in the picture being coloured. That is also what puts it last in
    /// [`debug_view`](Self::debug_view)'s order: with a replacing view on there
    /// is no shading left for a tint to reach.
    ///
    /// # What it draws where no cascade covers a fragment
    ///
    /// Nothing at all —
    /// [`CASCADE_TINT_NONE`](crcbl_shaders::mesh::CASCADE_TINT_NONE) is white.
    /// A surface facing away from the sun and one past the last cascade's reach
    /// are both that, because neither was sampled through a cascade, and a
    /// frame drawn without [`RenderEffects::SHADOWS`](crate::RenderEffects::SHADOWS) is
    /// white everywhere for the same reason. Colouring those would be inventing
    /// a cascade for a pixel no map covers.
    ///
    /// # It builds nothing and adds no pass
    ///
    /// One lane of the frame's uniform block, on
    /// [`set_normals_view`](Self::set_normals_view)'s terms exactly, and like
    /// the occlusion view it needs nothing from the geometry stage — so it draws
    /// on every [`GeometryPath`].
    pub const fn set_cascade_view(&mut self, on: bool) {
        self.cascade_view = on;
    }

    /// Whether the colour pass tints the picture by the sun's cascades.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms — and here that gap is the usual
    /// case rather than the corner one: this view loses to every other one, so a
    /// renderer with any of them also on answers `true` here and draws that one.
    #[must_use]
    pub const fn cascade_view(&self) -> bool {
        self.cascade_view
    }

    /// Draws the **shadow atlas itself** over the finished frame: the
    /// `D32Float` image `crate::shadow` budgets, letterboxed at its own aspect,
    /// each texel's stored depth as a grey and a border round every occupied
    /// slot.
    ///
    /// Sundial's atlas viewer, and the answer to a
    /// question no other view can be asked: which slot holds which map, and
    /// which slots hold nothing. A tile that was never rendered into, or
    /// rendered at the wrong viewport, lights a scene *fully* — so the frame it
    /// produces is plausible and every golden blessed from it passes. Here it is
    /// a rectangle that is visibly empty.
    ///
    /// # It is a pass, and it is the only debug view that is
    ///
    /// Every other view rides in one lane of the frame's uniform block and is a
    /// branch in `mesh.slang`, because every other view is a function of the
    /// fragment being shaded. The atlas is not: it is one image the whole frame
    /// shares. So this switch adds `crate::atlas_view`'s full-screen pass to
    /// the frame instead — after the tonemap, in display space, for that
    /// module's reason — and the frame block is byte-identical either way.
    ///
    /// # Where it resolves, and what it costs when it is off
    ///
    /// Below every replacing view and above
    /// [`set_cascade_view`](Self::set_cascade_view)'s tint — see
    /// [`debug_view`](Self::debug_view), which is that order stated once. A
    /// frame that resolved anything else records **no pass**, no pipeline bind
    /// and no block read, which is what makes the off position bit-identical on
    /// `crate::sky_pass`'s terms.
    pub const fn set_atlas_view(&mut self, on: bool) {
        self.atlas_view = on;
    }

    /// Whether the frame draws the shadow atlas over the picture.
    ///
    /// **What was asked for, not what is drawn**, on
    /// [`lod_view`](Self::lod_view)'s terms: a renderer with a replacing view
    /// also on answers `true` here and draws that one.
    #[must_use]
    pub const fn atlas_view(&self) -> bool {
        self.atlas_view
    }

    /// Pins the eye topic 25's selection is projected from, so the
    /// cut stops following the camera.
    ///
    /// [`None`] is the default and means "the camera's own eye", which is what
    /// every frame before this existed did. `Some(eye)` selects detail for a
    /// viewer standing at `eye` while the frame is still drawn, culled and lit
    /// from wherever the camera actually is.
    ///
    /// # What it is for
    ///
    /// Per-cluster LOD is only checkable from somewhere other than the point
    /// that chose it. Looked at from the selecting eye, a cut that is far too
    /// coarse and a cut that is exactly right produce the same silhouette —
    /// that is what a screen-space error budget *means* — so the one viewpoint
    /// where a wrong cut cannot be seen is the viewpoint every unfrozen frame is
    /// judged from. Pin the eye and fly away from it, and the boundaries between
    /// levels become geometry a reviewer can walk up to and look at edge-on.
    ///
    /// # Only the selection freezes
    ///
    /// The frame has three places a viewer position is read, and this moves
    /// exactly one of them:
    ///
    /// * **the selection** — `draw_gen.slang`'s `select_level`, which reads
    ///   `DrawGenParams::camera_position` and is the only thing that decides the
    ///   cut. It writes the group hysteresis state that the mesh path's
    ///   amplification stage then descends, so freezing this one field freezes
    ///   the cut on the per-cluster path and the two indirect paths alike. This
    ///   is what moves.
    /// * **the frustum culls** — `cull.slang`'s instance test and
    ///   `mesh_cluster.slang`'s per-cluster one, whose planes are extracted from
    ///   the frame's own view-projection and never read a camera position at
    ///   all. Unaffected, and it has to be: a frame culled against a frustum the
    ///   reviewer has flown out of would draw nothing.
    /// * **the normal cone** — `mesh_cluster.slang`'s `cluster_survives`, which
    ///   reads [`FrameUniforms::camera_position`] and asks which way a cluster
    ///   faces *relative to the viewer*. That question is about the eye the
    ///   picture is drawn from, not the eye it was selected for; frozen, a
    ///   reviewer who flew round to the other side of the face would have every
    ///   cluster now facing them rejected for facing away from a viewpoint
    ///   nobody is standing at. It stays live.
    ///
    /// The split is not new. `DrawGenParams::camera_position` and
    /// [`FrameUniforms::camera_position`] are already separate fields carrying
    /// different values on a shadow cascade — that one holds the sun while this
    /// one stays the camera, because detail is denominated in the camera's
    /// pixels and facing is asked about the light. This freezes the same seam
    /// from the other side, and needs no new binding, no new shader input and no
    /// shader change of any kind.
    ///
    /// # It freezes the cascades' selection too
    ///
    /// [`begin_frame`](Self::begin_frame) hands the same eye to every shadow
    /// cascade's draw generator, because a cascade selects detail for the
    /// *camera* — see [`SHADOW_LOD_BIAS`]. A frozen camera cut over a live
    /// shadow cut would be a shadow silhouette sliding under a fixed one, which
    /// is a difference in the picture that belongs to neither.
    ///
    /// # The heatmap reads the live eye, and says so
    ///
    /// [`set_heatmap`](Self::set_heatmap) shades a cluster by its producing
    /// group's projected error, computed in the mesh stage from
    /// [`FrameUniforms::camera_position`] — the eye that stays live. So under a
    /// frozen selection the two overlays answer different questions: the cut is
    /// the one chosen at the pinned eye, and the heat is what the error would be
    /// if it were chosen from here now. That is readable — flying towards the
    /// face brightens the clusters the frozen cut is not refining, which is the
    /// selection's sensitivity made visible — but it does mean the ramp's
    /// contours stop coinciding with the level boundaries while frozen.
    /// [`set_lod_view`](Self::set_lod_view) is the overlay that composes
    /// unconditionally: a cluster's level is a property of the cut and of
    /// nothing else.
    ///
    /// Carrying the pinned eye into the mesh stage as well would need a second
    /// position in the frame block, which is a new shader input in every backend
    /// for one overlay's benefit, which has not been judged worth it.
    ///
    /// [`FrameUniforms::camera_position`]: crcbl_shaders::mesh::FrameUniforms::camera_position
    pub const fn set_frozen_selection_eye(&mut self, eye: Option<Vec3>) {
        self.frozen_selection_eye = eye;
    }

    /// Where the selection is pinned, or [`None`] while it follows the camera.
    ///
    /// The read-back half of
    /// [`set_frozen_selection_eye`](Self::set_frozen_selection_eye), and what a
    /// debug panel says "frozen at" out of — "frozen" without the position is a
    /// row nobody can act on.
    #[must_use]
    pub const fn frozen_selection_eye(&self) -> Option<Vec3> {
        self.frozen_selection_eye
    }

    /// Which of the debug views the next frame will actually draw.
    ///
    /// **The one place the precedence is decided**, and every other statement of
    /// it in this crate reads it back from here. The switches ride in one float
    /// lane of the frame block — see
    /// [`FrameUniforms::HEATMAP_VIEW_ON`](crcbl_shaders::mesh::FrameUniforms::HEATMAP_VIEW_ON)
    /// — and the shaders test the outermost threshold first, so a sentinel for
    /// an outer view clears every threshold below it. Resolving here rather than
    /// letting each caller guess is what stops "which view is on" being answered
    /// differently by a menu row, a debug panel and the picture.
    #[must_use]
    pub const fn debug_view(&self) -> DebugView {
        if self.bent_normal_view {
            DebugView::BentNormal
        } else if self.motion_view {
            DebugView::Motion
        } else if self.occlusion_view {
            DebugView::AmbientOcclusion
        } else if self.heatmap {
            DebugView::Heatmap
        } else if self.lod_view {
            DebugView::LodTint
        } else if self.normals_view {
            DebugView::Normals
        } else if self.atlas_view {
            // **Below every view above it, and above the tint below.**
            //
            // Below, because every branch before this one is a question about
            // the *picture* — a cluster's error, a surface's normal, the
            // occlusion channel — and this one is not a picture of the scene at
            // all. A caller who left the atlas up and then asked for normals has
            // asked to look at the frame again, and the frame is what the branch
            // above draws; the atlas is one keystroke away and is not lost by
            // being deferred to.
            //
            // Above, because the cascade tint multiplies the shaded picture and
            // this replaces it: a tint on a frame the atlas overwrote would be a
            // tint on the atlas, which is a colour standing for nothing.
            DebugView::ShadowAtlas
        } else if self.cascade_view {
            // **Innermost, and the only view that sits below the others rather
            // than above them.** Every branch before this one draws something
            // *instead of* the shaded picture and returns before the shading; a
            // cascade tint is a multiply on that shading, so there is nothing
            // for it to modulate while one of them is showing and a caller with
            // both on has asked for the picture the outer one draws. The lane
            // says the same thing from the other end — the cascade sentinel is
            // negative, so it clears none of the shaders' thresholds — and
            // `crcbl_shaders`'
            // `the_cascade_view_threshold_lies_below_every_replacing_view` is
            // what holds that half.
            DebugView::Cascades
        } else {
            DebugView::Shaded
        }
    }

    /// [`debug_view`](Self::debug_view) as the value the frame block's lane
    /// carries.
    const fn debug_view_lane(&self) -> f32 {
        match self.debug_view() {
            DebugView::BentNormal => mesh::FrameUniforms::BENT_NORMAL_VIEW_ON,
            DebugView::Motion => mesh::FrameUniforms::MOTION_VIEW_ON,
            DebugView::AmbientOcclusion => mesh::FrameUniforms::OCCLUSION_VIEW_ON,
            DebugView::Heatmap => mesh::FrameUniforms::HEATMAP_VIEW_ON,
            DebugView::LodTint => mesh::FrameUniforms::LOD_VIEW_ON,
            DebugView::Normals => mesh::FrameUniforms::NORMALS_VIEW_ON,
            DebugView::Cascades => mesh::FrameUniforms::CASCADE_VIEW_ON,
            // **The off sentinel, and it is not an omission.** This view is a
            // pass rather than a branch in `mesh.slang` — see
            // [`crate::atlas_view`] — so the colour pass draws exactly the
            // shaded picture it always drew and the pass afterwards replaces it.
            // A lane of its own would be a threshold no shader tests.
            DebugView::ShadowAtlas | DebugView::Shaded => mesh::FrameUniforms::NORMALS_VIEW_OFF,
        }
    }

    /// Whether the colour pass draws world-space normals instead of shading.
    ///
    /// The read-back half of [`set_normals_view`](Self::set_normals_view), on
    /// [`wireframe`](Self::wireframe)'s terms: what it draws is what the question
    /// is about.
    #[must_use]
    pub const fn normals_view(&self) -> bool {
        self.normals_view
    }

    /// The cull and draw-argument passes, and the buffers they produce.
    ///
    /// What a caller reads the culling statistics out of — topic 03 §3.6's
    /// delayed readback ring is [`DrawGen::visible_count`] — and what
    /// `crcbl-vk`'s end-to-end suite copies back to check the generated
    /// arguments against the draws this pass used to record itself.
    #[must_use]
    pub const fn draws(&self) -> &DrawGen {
        &self.primary.draws
    }

    /// `frame`'s auto-exposure measurement: the bins the histogram pass filled
    /// and the exposure the reduce wrote out of them.
    ///
    /// What `crcbl`'s `mesh_e2e` copies back to check the histogram bin by bin
    /// against `crcbl_shaders::exposure`, on [`draws`](Self::draws)' terms — see
    /// [`ExposureBuffers`]. Both hold whatever the last frame that measured left
    /// there, so a frame drawn without
    /// [`RenderEffects::AUTO_EXPOSURE`](crate::RenderEffects::AUTO_EXPOSURE)
    /// hands back the frame before it rather than nothing.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this renderer was built with.
    #[must_use]
    pub fn exposure_buffers(&self, frame: usize) -> ExposureBuffers {
        self.primary.auto_exposure.buffers(frame)
    }

    /// `frame`'s froxel column: the buffers the froxel volume's
    /// three passes write, and the block they read.
    ///
    /// What `crcbl`'s `mesh_e2e` copies back to check the column froxel by
    /// froxel against `crcbl_shaders::volumetric`, on
    /// [`draws`](Self::draws)' terms — see [`FroxelBuffers`].
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this renderer was built with.
    #[must_use]
    pub fn froxel_buffers(&self, frame: usize) -> FroxelBuffers {
        self.primary.volumetric.buffers(frame)
    }

    /// The three layers a caller supplies to the toggle resolution order — see
    /// [`crate::effects`].
    ///
    /// Read back rather than only written, so a caller changing one layer does
    /// not have to remember the other two: take this, edit the field it owns,
    /// hand it back to [`set_effect_request`](Self::set_effect_request).
    #[must_use]
    pub const fn effect_request(&self) -> EffectRequest {
        self.effect_request
    }

    /// Replaces all three requested layers, and resolves them at the next
    /// [`begin_frame`](Self::begin_frame).
    ///
    /// **The frame in flight does not move.** `begin_frame` freezes what it
    /// resolved and [`add_passes`](Self::add_passes) records that, because the
    /// two halves of a frame have to agree about which culls were parametrised:
    /// `begin_frame` skips a shadow cull's parameter write when shadows are off
    /// and `add_passes` skips its dispatch, and a request landing between the two
    /// would dispatch a cull against numbers nothing zeroed.
    pub const fn set_effect_request(&mut self, request: EffectRequest) {
        self.effect_request = request;
    }

    /// Replaces the **camera** layer with what `stack` asks for, and leaves the
    /// other three where they are.
    ///
    /// The file half of [`crate::stack`] reaching the renderer: a view that has
    /// a render stack writes it here, and the player's `[engine.video]` clamp,
    /// the antialiasing rung they picked and any programmatic override are
    /// untouched — which is the property that makes the four layers four rather
    /// than one. A caller that wants to move more than this layer builds an
    /// [`EffectRequest`] and uses
    /// [`set_effect_request`](Self::set_effect_request).
    ///
    /// **The frame in flight does not move**, on `set_effect_request`'s terms
    /// and for its reason: this writes the request and
    /// [`begin_frame`](Self::begin_frame) is what resolves it.
    pub const fn set_camera_stack(&mut self, stack: &CameraStack) {
        self.effect_request.camera = stack.compile();
    }

    /// What the frame the last [`begin_frame`](Self::begin_frame) opened draws.
    ///
    /// The resolved set, not a layer: every effect in it has survived the
    /// camera's stack, the player's quality clamp, any programmatic override and
    /// the device — which is the one question a test asking "did this frame have
    /// shadows in it" wants answered.
    ///
    /// [`RenderEffects::all`] before the first frame, which is what a renderer
    /// nobody has changed would draw.
    #[must_use]
    pub const fn effects(&self) -> RenderEffects {
        self.frame_effects
    }

    /// What a frame begun **now** would draw: the whole order applied to the
    /// current request.
    ///
    /// [`effects`](Self::effects)' question one frame earlier, and the one a
    /// caller reporting its own configuration wants — a debug panel built at
    /// startup has no frame behind it yet, and printing what the last one drew
    /// would print a default.
    ///
    /// **A debug view takes the antialiasing resolve off** — either tier of it
    /// — whatever the four layers said. Those views are readouts rather than
    /// pictures — a pixel's colour *is* the cluster's projected error or its
    /// DAG level, read back against a legend — and a filter that blends two
    /// clusters' shades invents a ramp position no cluster occupies.
    /// `apps/quarry`'s heatmap and LOD tests are the consumers that count a
    /// frame's distinct colours.
    #[must_use]
    pub fn resolved_effects(&self) -> RenderEffects {
        let resolved = self.effect_request.resolve(self.device_effects);
        if matches!(self.debug_view(), DebugView::Shaded) {
            resolved
        } else {
            // **Both tiers**, because the slot is what a readout cannot have
            // rather than one filter in particular.
            resolved.difference(RenderEffects::ANTIALIASING.union(RenderEffects::CMAA2))
        }
    }

    /// Which tonemap operator the next frame runs:
    /// [`tonemap_curve`](Self::tonemap_curve)'s answer for a shaded frame, and
    /// the clamp for a readout.
    ///
    /// **[`resolved_effects`](Self::resolved_effects)' argument, applied to the
    /// operator instead of to the resolve.** A debug view's pixels *are* data —
    /// an encoded normal, an occlusion channel, a cascade's colour code — and a
    /// curve is a monotone remapping of every one of them. `apps/alcove`'s
    /// `--bent-view` reads a normal back and compares it against the geometry's
    /// own, which under ACES is 49 code values out; the clamp is the identity on
    /// `0..=1`, so it is the operator that leaves a readout readable. A caller
    /// that wants a curved readout has none, deliberately: there is no reading
    /// it would make easier.
    #[must_use]
    pub const fn resolved_tonemap_curve(&self) -> tonemap::TonemapCurve {
        if matches!(self.debug_view(), DebugView::Shaded) {
            self.tonemap_curve
        } else {
            tonemap::TonemapCurve::Clamp
        }
    }

    /// Which effects this **device** permits, which is the fourth layer and
    /// clamps last.
    ///
    /// Every one of them today — see [`ForwardRenderer::device_effects`], which
    /// is where that is argued per effect rather than asserted.
    #[must_use]
    pub const fn device_effects(&self) -> RenderEffects {
        self.device_effects
    }

    /// Which [`GeometryPath`] this renderer was **built for** — not what the
    /// device reports, but what it actually built.
    ///
    /// The device may prefer a path below its capability ceiling when a higher
    /// one uses emulation. This reports the preference actually built, rather
    /// than the ceiling: [`GeometryPath::MeshShader`] here means
    /// `build` created a mesh pipeline out of `mesh_cluster.slang` and its
    /// cluster buffers, and created **no** raster pipeline for the pass to fall
    /// back to. So a frame this renderer drew came out of a mesh stage, and a
    /// silent degradation is not a state it has — which is the claim a golden
    /// image on its own could never make, because a fall-through draws the same
    /// picture.
    #[must_use]
    pub const fn geometry_path(&self) -> GeometryPath {
        match self.emit {
            EmitTail::Mesh => GeometryPath::MeshShader,
            EmitTail::Count => GeometryPath::IndirectCount,
            EmitTail::PerBatch => GeometryPath::IndirectPerBatch,
        }
    }

    /// Whether this renderer **built** §3.5's per-cluster cull — an
    /// amplification stage in front of the mesh stage, rejecting a surviving
    /// instance's back-facing and off-screen clusters.
    ///
    /// `false` on the two indirect tails, which draw index ranges and have no
    /// stage to put it in, and on a device with `Features::MESH_SHADER` and no
    /// `Features::TASK_SHADER` — a real and supported state, not a degradation:
    /// that device draws every cluster of every surviving instance and the
    /// picture is the same one.
    ///
    /// The instance cull runs on every path either way, and is unaffected by
    /// this.
    ///
    /// It is asked of the renderer rather than of the device for
    /// [`ForwardRenderer::geometry_path`]'s reason: this reports what was
    /// built, so `true` means
    /// [`DrawGen::visible_count`](crate::draw_gen::DrawGen::visible_count)'s
    /// cluster word is a number the frame produced rather than the zero the
    /// clearing pass left.
    #[must_use]
    pub const fn culls_clusters(&self) -> bool {
        self.culls_clusters
    }

    /// Whether this renderer can choose **which level** of a
    /// [`Geometry::Dag`] mesh an object is drawn at, and therefore whether
    /// [`ForwardRenderer::add_instance`] may be given one at all.
    ///
    /// Topic 25's selection happens in the amplification stage where
    /// there is one, and in the cull pass where the tail is indirect and a level
    /// is an ordinary index range. **One device shape has neither**: a mesh stage
    /// with [`Features::MESH_SHADER`](crcbl_hal::Features::MESH_SHADER) and no
    /// [`Features::TASK_SHADER`](crcbl_hal::Features::TASK_SHADER) draws through
    /// `mesh_cluster.slang`'s un-amplified `meshMain`, which emits every cluster
    /// of the bucket — and a DAG's bucket is every level end to end, so the frame
    /// is several overlapping copies of one surface. That is a real and supported
    /// device state rather than a degradation, so this reports it instead of
    /// refusing to build.
    ///
    /// A [`Geometry::Flat`] mesh is one level and is unaffected: its clusters
    /// carry [`ClusterSelect::ALWAYS`] and every path draws it from every camera,
    /// which is why this is asked only before placing a DAG.
    ///
    /// Asked of the renderer rather than of the device for
    /// [`ForwardRenderer::culls_clusters`]' reason: it reports what was built.
    ///
    /// [`ClusterSelect::ALWAYS`]: crcbl_shaders::cluster_select::ClusterSelect::ALWAYS
    #[must_use]
    pub const fn selects_levels(&self) -> bool {
        !self.emit.is_mesh() || self.culls_clusters
    }

    /// Which frame-in-flight slot the last [`ForwardRenderer::begin_frame`]
    /// rotated to, which is the slot every per-frame buffer is indexed by.
    #[must_use]
    pub const fn frame(&self) -> usize {
        self.frame
    }

    /// What the last [`add_passes`](Self::add_passes) recorded, and what it
    /// cannot know.
    ///
    /// Zero draws until a frame has been built: this reports what was recorded,
    /// not what a frame would record.
    ///
    /// # The triangles are [`None`] here, on every geometry path
    ///
    /// Every draw this renderer records except the full-screen passes' and the
    /// debug draw layer's is **indirect**:
    /// the instance count and the index range live in the argument buffer
    /// `draw_gen.slang` wrote, so the CPU records the call and learns nothing
    /// about what it covered. That is true of
    /// [`GeometryPath::MeshShader`] and of
    /// both indirect tails alike — the three differ in which call is recorded,
    /// not in who decides the counts — so
    /// [`FrameCounters::triangles`](crate::counters::FrameCounters::triangles)
    /// is [`None`] whatever the device supports. Nothing counts a triangle on
    /// the GPU either, and a cluster count times a nominal triangles-per-cluster
    /// would read as authoritative and be neither.
    ///
    /// # The instances drawn come back off the GPU, a few frames late
    ///
    /// [`FrameCounters::drawn`](crate::counters::FrameCounters::drawn) is
    /// `cull.slang`'s survivor count, off [`crate::cull_stats`]'s delayed ring,
    /// plus the frame's direct draws — the ones here whose instance the CPU
    /// knows about, and the ones that are also in
    /// [`instances`](crate::counters::FrameCounters::instances). So the pair is
    /// comparable: the same quantity submitted and kept.
    ///
    /// **The camera's cull alone.** The shadow culls test other frustums and
    /// their survivors are counted into buffers of their own; adding them here
    /// would give a "drawn" larger than "submitted" on any frame with a shadow
    /// in it.
    ///
    /// It is [`None`] — the row says `indirect` — for the first few frames of a
    /// renderer's life, while the ring has not come round, and for good on a
    /// device that would not give out a readback.
    /// [`cull_frame`](crate::counters::FrameCounters::cull_frame) is which frame
    /// the number is about whenever there is one.
    ///
    /// [`FrameCounters::instances`](crate::counters::FrameCounters::instances)
    /// is known and is the "submitted" half: the live instances
    /// [`add_passes`](Self::add_passes) hands the cull dispatches, plus the
    /// frame's direct draws — every full-screen pass's triangle and the debug
    /// draw layer's line list.
    #[must_use]
    pub fn counters(&self) -> FrameCounters {
        if self.recorded_draws == 0 {
            return FrameCounters::default();
        }
        let stats = self.cull_stats();
        let direct = self.direct_draws();
        FrameCounters {
            draws: self.recorded_draws,
            instances: self.instances.len() as u64 + direct,
            // Each direct draw is submitted and drawn, and none of them is in
            // the cull's count — they are draws of one instance, added on both
            // sides so the two halves of the row measure the same thing. Off the
            // frame that *was* recorded rather than off a constant, so a frame
            // with an effect switched off does not count a triangle it never
            // submitted.
            // Less what the occlusion cull's second phase rejected, which were
            // survivors of the frustum and were not drawn.
            drawn: stats
                .map(|stats| stats.instances.saturating_sub(stats.occlusion.late_rejects) + direct),
            triangles: None,
            // The survivors alone: the panel row is "clusters drawn", and the
            // frustum and cone rejection counts beside them are a different
            // question — `CullStats::clusters` carries all three for a caller
            // that wants the split, which `apps/quarry`'s own panel row is.
            clusters: stats
                .and_then(|stats| stats.clusters)
                .map(|cull| cull.survivors),
            cull_frame: stats.map(|stats| stats.frame),
        }
    }

    /// The draws this renderer records **directly** — the ones whose instance
    /// the CPU knows about, as opposed to the indirect calls whose counts live
    /// in a buffer a shader wrote.
    ///
    /// Every full-screen pass's over-sized triangle, plus the debug draw
    /// layer's line list on a frame that has one. One instance each, which is
    /// why [`counters`](Self::counters) adds this to both halves of its
    /// submitted/drawn pair.
    fn direct_draws(&self) -> u64 {
        self.recorded_fullscreen * FULLSCREEN_DRAWS
            + self.recorded_debug_draw
            + self.recorded_tile_clears
            + self.recorded_water_draws
    }

    /// What the camera's cull kept, on the frame the ring has reached.
    ///
    /// Topic 03 §3.6's one permitted readback, and [`None`] until it has come
    /// round — see [`crate::cull_stats`] for the latency and for what makes it
    /// free of any wait. [`counters`](Self::counters) is where this reaches the
    /// panel; it is exposed on its own because the frame number and the cluster
    /// word are both things a test asserts about directly.
    #[must_use]
    pub fn cull_stats(&self) -> Option<crate::cull_stats::CullStats> {
        self.cull_stats.as_ref().and_then(CullStatsRing::latest)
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

    /// Releases everything, in dependency order. The device must be idle.
    ///
    /// The start-up uploads are waited for first all the same: a renderer
    /// destroyed before any frame has a build batch nothing else has waited
    /// for, and its copies write the placeholders and fills released below.
    pub fn destroy(mut self, device: &dyn Device) {
        self.wait_for_uploads(device, "destroy");
        if let Some(stats) = self.cull_stats {
            stats.destroy(device);
        }
        // The cameras first: their groups name the scene's buffers, pages and
        // atlas below, and they own nothing the scene's groups name.
        for view in self.views.into_iter().flatten() {
            view.destroy(device);
        }
        self.primary.destroy(device);
        // After every view, whose grass and water groups name these buffers.
        self.grass.destroy(device);
        self.water.destroy(device);
        device.destroy_sampler(self.sampler);
        device.destroy_graphics_pipeline(self.tonemap_pipeline);
        device.destroy_pipeline_layout(self.tonemap_pipeline_layout);
        device.destroy_bind_group_layout(self.tonemap_layout);

        let depth_and_rsm = [
            Some(self.shadow_pipeline),
            self.depth_masked_pipeline,
            self.rsm_pipeline,
        ];
        for pipeline in depth_and_rsm
            .into_iter()
            .flatten()
            .flat_map(SidedPipelines::handles)
        {
            device.destroy_graphics_pipeline(pipeline);
        }
        device.destroy_graphics_pipeline(self.shadow_clear_pipeline);
        for groups in self.shadow_groups {
            for group in groups {
                device.destroy_bind_group(group);
            }
        }
        for buffers in self.shadow_uniforms {
            for buffer in buffers {
                device.destroy_buffer(buffer);
            }
        }
        for buffers in self.shadow_selection {
            for buffer in buffers {
                device.destroy_buffer(buffer);
            }
        }
        for draws in self.shadow_draws {
            draws.destroy(device);
        }
        // After every generator: the cameras' above and the shadow culls'.
        DrawGenPipelines::release(self.draw_pipelines, device);
        device.destroy_sampler(self.shadow_sampler);
        device.destroy_image_view(self.shadow_atlas_view);
        device.destroy_image(self.shadow_atlas);
        device.destroy_image_view(self.shadow_placeholder_view);
        device.destroy_image(self.shadow_placeholder);

        if let Some(grid) = self.ground_grid {
            grid.destroy(device);
        }
        // Nothing to release on a renderer nobody drew a segment through — see
        // [`crate::debug_draw`], whose pipeline is built on first use.
        self.debug_draw.destroy(device);
        if let Some(atlas_viewer) = self.atlas_viewer {
            atlas_viewer.destroy(device);
        }
        self.ambient_occlusion_placeholder.destroy(device);
        self.contact_shadow_placeholder.destroy(device);
        self.probe_visibility_placeholder.destroy(device);
        if let Some(captured) = self.probe_visibility {
            captured.destroy(device);
        }
        self.specular_dfg.destroy(device);
        self.ltc_table.destroy(device);
        self.sky_prefilter.destroy(device);
        self.normal_page.destroy(device);
        self.mro_page.destroy(device);
        self.emissive_page.destroy(device);

        // The wireframe pair is released here and nowhere else —
        // `set_wireframe(.., false)` deliberately is not, because this call is
        // the one that requires an idle device.
        let colour = [Some(self.mesh_pipeline), self.wireframe_pipeline];
        for pipeline in colour
            .into_iter()
            .flatten()
            .flat_map(SidedPipelines::handles)
        {
            device.destroy_graphics_pipeline(pipeline);
        }
        device.destroy_pipeline_layout(self.mesh_pipeline_layout);
        device.destroy_bind_group_layout(self.mesh_layout);
        self.base_color_page.destroy(device);
        device.destroy_sampler(self.base_color_sampler);
        for retired in self.retired_pages {
            retired.destroy(device);
        }
        device.destroy_buffer(self.draw_constants);
        if let Some(clusters) = self.clusters {
            clusters.destroy(device);
        }
        // Before the probe table, because its bind groups name that table's
        // rows — the same ordering the light grid is under above.
        if let Some(gather) = self.probe_gather {
            gather.destroy(device);
        }
        self.probes.destroy(device);
        self.materials.destroy(device);
        self.instances.destroy(device);
        self.pool.destroy(device);
    }
}

/// What the shadow pass a frame recorded would leave the image holding, held
/// until the frame after can say whether its body ran.
///
/// Topic 45's static-caching rung, per group: recording a pass
/// is not drawing one, so nothing here is believed until
/// [`ForwardRenderer::shadow_pass_ran`] carries this [`ShadowCommit::id`] back
/// out of the graph.
#[derive(Clone, Debug)]
struct ShadowCommit {
    /// The [`ForwardRenderer::shadow_pass_id`] the body publishes.
    id: u64,
    /// `[group]`: what the group's entry of
    /// [`ForwardRenderer::shadow_group_held`] becomes for every group the pass
    /// redraws, and [`None`] for the groups it holds.
    groups: Vec<Option<(u64, Vec3, f32)>>,
    /// The layout the pass draws under, where it clears the whole attachment —
    /// and [`None`] where it loads, because a loading pass leaves every tile it
    /// does not redraw exactly as it found it.
    layout: Option<Vec<shadow::TileRect>>,
}

/// The shader modules a mesh pipeline is built from, with its entry points
/// already resolved.
///
/// **A type rather than a run of locals in `build`** because there are now two
/// callers: `build`, which makes the colour pipeline and its depth-only twin,
/// and [`ForwardRenderer::set_wireframe`], which makes the colour pipeline again
/// in [`PolygonMode::Line`] long after `build` released its modules. The
/// alternative was a second copy of a descriptor that names two modules, their
/// entry points, the colour targets and a depth state — the pair that drifts.
///
/// Short-lived: created, used to build pipelines, and [`MeshModules::destroy`]ed
/// in the same function. A module is not needed once the pipeline exists.
struct MeshModules {
    /// `mesh.slang`'s module — the vertex stage on the indirect path, and the
    /// fragment stage on both.
    mesh: ShaderModuleHandle,
    /// `vertexMain`, unused on the mesh-shader path.
    vertex: &'static str,
    /// `depthVertexMain`, which [`MeshModules::depth_pipeline`] takes in
    /// [`MeshModules::vertex`]'s place: the same transform off stream 0 of the
    /// vertex pool and no attribute region at all. Unused on the mesh-shader
    /// path, where the geometry stage is `mesh_cluster.slang`'s either way.
    depth_vertex: &'static str,
    /// `depthClearVertexMain`, which [`MeshModules::depth_clear_pipeline`]
    /// builds the tile clear from: three corners off `SV_VertexID` and no input
    /// at all, so it resets one tile of the atlas without reading a vertex.
    ///
    /// **The same stage on every path**, unlike the two above: a device with a
    /// mesh stage still has a vertex stage, and a clear that produced no
    /// geometry is a primitive, not a cluster.
    depth_clear_vertex: &'static str,
    fragment: &'static str,
    /// `depthMaskedFragmentMain`, which [`MeshModules::depth_masked_pipeline`]
    /// puts *behind* [`MeshModules::vertex`] — the alpha mask and no target at
    /// all.
    ///
    /// **The same stage on both paths**, unlike the two vertex entry points
    /// above: it reads `mesh.slang`'s own `VertexOutput`, which is what
    /// `vertexMain` writes on the raster path and what `mesh_cluster.slang`'s
    /// mesh stage writes on the mesh one. So the cutout is one comparison in one
    /// place rather than one per geometry path.
    depth_masked_fragment: &'static str,
    /// `rsmFragmentMain`, which [`MeshModules::rsm_pipeline`] takes in
    /// [`MeshModules::fragment`]'s place: the same geometry stage, three targets
    /// describing the surface rather than shading it.
    ///
    /// **The reason the shaded stage above is looked up by name.** A module with
    /// two fragment entry points has no unambiguous one, which is what `entry`
    /// answers `None` for.
    rsm_fragment: &'static str,
    /// `mesh_cluster.slang`'s, on the mesh-shader path alone.
    cluster: Option<ClusterStages>,
}

/// The geometry half of a mesh-shader pipeline: `mesh_cluster.slang`'s module
/// and the stages taken out of it.
struct ClusterStages {
    /// The module the mesh stage is built from, and the one the task stage is,
    /// which are **two modules rather than one**.
    ///
    /// `mesh_cluster.slang` compiles to a combined module carrying every entry
    /// point and to one module per stage, and these are the per-stage ones. A
    /// module holding a task entry point and its mesh partner carries two
    /// `TaskPayloadWorkgroupEXT` variables — the task writes one, the mesh stage
    /// reads the other — and an NVIDIA driver then delivers a payload of zeroes,
    /// which draws cluster 0 of instance slot 0 of every bucket and nothing
    /// else. See `crcbl_shaders::EntryPoint`.
    mesh_module: ShaderModuleHandle,
    /// The task stage's own module, on the same terms. [`None`] exactly when
    /// [`task`](Self::task) is.
    task_module: Option<ShaderModuleHandle>,
    /// Which of the module's two mesh entry points this path builds — the
    /// amplified one where the device has a task stage to feed it.
    mesh: &'static str,
    /// §3.5's per-cluster cull, where the device has the stage to run it in.
    /// [`None`] is not a degradation: `meshMain` draws the same picture out of
    /// the same clusters, having rejected none of them, which is what a device
    /// with [`Features::MESH_SHADER`](crcbl_hal::Features::MESH_SHADER) and no
    /// [`Features::TASK_SHADER`](crcbl_hal::Features::TASK_SHADER) gets.
    task: Option<&'static str>,
}

impl MeshModules {
    /// **Three targets, one fragment stage.** `mesh.slang`'s `FragmentOutput`
    /// writes the shaded colour, then topic 47's
    /// reflectivity channel, then topic 43 §9's motion
    /// vector — and both pipeline shapes name that same entry point, so each
    /// target is one more element of this array and not a second pipeline, a
    /// second entry point or a new interpolant. The refusal the AO section
    /// records was about the depth prepass, which has no fragment stage and no
    /// colour target at all; it does not reach this array.
    ///
    /// Element order is `SV_Target` order, and each format is the one the
    /// matching `TransientImageDesc` creates: a pipeline built for a format the
    /// attachment is not in is a validation error on WebGPU and a silent
    /// reinterpretation elsewhere.
    const COLOR_TARGETS: [ColorTargetState; 3] = [
        ColorTargetState::opaque(Format::Rgba16Float),
        ColorTargetState::opaque(Format::Rgba8Unorm),
        ColorTargetState::opaque(MOTION_FORMAT),
    ];

    /// **Three targets again, and a different three.** `mesh.slang`'s
    /// `RsmOutput` writes the surface's diffuse albedo, its world normal encoded
    /// `n * 0.5 + 0.5`, and its world position with a coverage flag in `w` —
    /// which is what the irradiance probes' gather needs of a
    /// texel and nothing more.
    ///
    /// Element order is `SV_Target` order and each format is the one the
    /// matching description in [`crate::rsm`] creates: a pipeline built for a
    /// format the attachment is not in is a validation error on WebGPU and a
    /// silent reinterpretation elsewhere. `the_targets_carry_the_formats_the_shader_writes`
    /// in that module is the other half of the pair.
    const RSM_TARGETS: [ColorTargetState; 3] = [
        ColorTargetState::opaque(Format::Rgba16Float),
        ColorTargetState::opaque(Format::Rgba8Unorm),
        ColorTargetState::opaque(Format::Rgba32Float),
    ];

    /// Invocations per mesh workgroup, which is `mesh_cluster.slang`'s
    /// `[numthreads(THREADS, 1, 1)]` — and `THREADS` is
    /// `MAX_CLUSTER_VERTICES`, one lane per vertex a cluster can hold.
    ///
    /// Taken from the crate that owns the shader source rather than written
    /// out, as
    /// [`MeshPipelineDesc::mesh_workgroup_size`](crcbl_hal::MeshPipelineDesc::mesh_workgroup_size)
    /// requires: only Metal reads this field, so a literal that disagreed with
    /// the shader would launch the wrong number of threads on one backend and
    /// nowhere else.
    const MESH_WORKGROUP_SIZE: [u32; 3] =
        [crcbl_shaders::meshlet::MAX_CLUSTER_VERTICES as u32, 1, 1];

    /// Invocations per task workgroup: `taskMain` is
    /// `[numthreads(TASK_LANES, 1, 1)]`, one lane per (cluster, instance slot)
    /// pair of its chunk. Taken from the crate that owns the shader, on
    /// [`MESH_WORKGROUP_SIZE`](Self::MESH_WORKGROUP_SIZE)'s terms.
    const TASK_WORKGROUP_SIZE: [u32; 3] = [crcbl_shaders::meshlet::TASK_LANES, 1, 1];

    /// The two cull modes a sided shape is built with, in
    /// [`SidedPipelines`]' order: [`single`](SidedPipelines::single) culls
    /// back faces, [`double`](SidedPipelines::double) culls nothing.
    const SIDES: [CullMode; 2] = [CullMode::Back, CullMode::None];

    /// Loads whichever modules `emit` needs and resolves their entry points.
    ///
    /// # Errors
    ///
    /// [`HalError::ShaderCompilation`] if the committed manifest names no such
    /// entry point, and [`HalError`] from either module. A failure after the
    /// first module was created releases it rather than leaking it.
    fn new(device: &dyn Device, emit: EmitTail, culls_clusters: bool) -> Result<Self, HalError> {
        // Entry points resolved before the module exists: a manifest that
        // disagreed with the SPIR-V would otherwise fail inside the descriptor
        // literal, with the module already created and nothing holding it.
        //
        // **The vertex stage is named rather than looked up by stage**, for
        // `mesh_cluster.slang`'s reason below: since the depth-only stage landed
        // this module has two vertex entry points, and a stage lookup answers
        // `None` for two matches. Which of the two a pipeline names is the whole
        // of what the split-stream vertex pool bought.
        let vertex = named_entry(&MESH, "vertexMain", Stage::Vertex)?;
        let depth_vertex = named_entry(&MESH, "depthVertexMain", Stage::Vertex)?;
        let depth_clear_vertex = named_entry(&MESH, "depthClearVertexMain", Stage::Vertex)?;
        // **Named rather than looked up by stage, on the vertex entry points'
        // terms exactly.** Since the irradiance probes' updater
        // landed, this module has *two* fragment entry points — the shaded one
        // and `rsmFragmentMain` — and `entry` answers `None` for two matches, so
        // a stage lookup here refuses the build outright with "exposes no
        // unambiguous Fragment entry point".
        let fragment = named_entry(&MESH, "fragmentMain", Stage::Fragment)?;
        let depth_masked_fragment = named_entry(&MESH, "depthMaskedFragmentMain", Stage::Fragment)?;
        let rsm_fragment = named_entry(&MESH, "rsmFragmentMain", Stage::Fragment)?;
        // **Named rather than looked up by stage**, because the module has two
        // mesh entry points and a stage lookup would refuse an ambiguous one —
        // see `named_entry`. Which of the two this names is the whole of the
        // amplification decision.
        let cluster_stages = emit
            .is_mesh()
            .then(|| {
                let mesh = named_entry(
                    &MESH_CLUSTER,
                    if culls_clusters {
                        "amplifiedMeshMain"
                    } else {
                        "meshMain"
                    },
                    Stage::Mesh,
                )?;
                let task = culls_clusters
                    .then(|| named_entry(&MESH_CLUSTER, "taskMain", Stage::Task))
                    .transpose()?;
                Ok::<_, HalError>((mesh, task))
            })
            .transpose()?;

        let mesh = device.create_shader_module(&ShaderModuleDesc {
            label: Some("mesh.slang"),
            spirv: MESH.spirv(),
            wgsl: MESH.wgsl(),
            msl: MESH.msl(),
            // **Both containers, and still one module.** A DXIL container holds
            // exactly one entry point, so this is a list where its three
            // neighbours are single artifacts; the backend that consumes it
            // picks the container named by the stage it is building. Nothing
            // here branches on a backend, and the three that ignore DXIL see
            // the same module they always did.
            dxil: &MESH.dxil_containers(),
        })?;
        let cluster = match cluster_stages {
            None => None,
            Some((cluster_mesh, task)) => {
                // **The mesh stage's module is `mesh_cluster.slang`; the
                // fragment stage's is still `mesh.slang`'s.** A pipeline takes a
                // module per stage, so the shading — Lambert, the GGX lobe, the
                // material row, the page sample — is the same code both paths
                // run rather than a copy that agrees today.
                // `mesh_cluster.slang`'s header carries the argument, and its
                // `VertexOutput` is what the two agree through.
                // **One module per stage, each carrying that stage's own
                // SPIR-V.** Only the SPIR-V differs between them: MSL is one
                // artifact per source whatever the stage, and a DXIL container
                // is already per entry point, so both are handed over unchanged
                // and the backends that read them see what they always did.
                let stage_module = |entry_point: &str| {
                    device.create_shader_module(&ShaderModuleDesc {
                        label: Some("mesh_cluster.slang"),
                        // The combined module where this stage has none of its
                        // own, which is every stage of every other shader.
                        spirv: MESH_CLUSTER
                            .spirv_for(entry_point)
                            .unwrap_or_else(|| MESH_CLUSTER.spirv()),
                        // `None`, and it is the whole reason this is a second
                        // file: WGSL cannot express a mesh stage at all.
                        wgsl: MESH_CLUSTER.wgsl(),
                        msl: MESH_CLUSTER.msl(),
                        dxil: &MESH_CLUSTER.dxil_containers(),
                    })
                };
                let mesh_module = match stage_module(cluster_mesh) {
                    Ok(module) => module,
                    Err(error) => {
                        device.destroy_shader_module(mesh);
                        return Err(error);
                    }
                };
                let task_module = match task.map(stage_module).transpose() {
                    Ok(module) => module,
                    Err(error) => {
                        device.destroy_shader_module(mesh);
                        device.destroy_shader_module(mesh_module);
                        return Err(error);
                    }
                };
                Some(ClusterStages {
                    mesh_module,
                    task_module,
                    mesh: cluster_mesh,
                    task,
                })
            }
        };
        Ok(Self {
            mesh,
            vertex,
            depth_vertex,
            depth_clear_vertex,
            fragment,
            depth_masked_fragment,
            rsm_fragment,
            cluster,
        })
    }

    /// The rasteriser state every pipeline shape here shares, because the only
    /// things that differ between them are which stage produces the geometry and
    /// which side of it survives.
    ///
    /// [`CullMode::Back`] is what a single-sided bucket asks for, and it has
    /// been on from the first mesh. The cube's winding is asserted by
    /// `crcbl-shaders`' own tests, so a face that vanished would be a *test*
    /// failure rather than a debugging session — and a mesh drawn without
    /// culling would let a winding mistake survive into P7's geometry pool. The
    /// mesh stage emits its corner triples in the index buffer's own order, so
    /// the winding it produces is the same one.
    ///
    /// [`CullMode::None`] is what a double-sided bucket asks for — glTF 2.0
    /// §3.9.6's first half — and the twin built with it is the only way a back
    /// face reaches `mesh.slang` at all. See [`SidedPipelines`].
    fn primitive(polygon_mode: PolygonMode, cull_mode: CullMode) -> PrimitiveState {
        PrimitiveState {
            cull_mode,
            polygon_mode,
            ..PrimitiveState::default()
        }
    }

    /// What a pipeline built with `cull` adds to its label, so a capture and
    /// `crcbl_hal::null`'s recorder tell a [`SidedPipelines::double`] twin from
    /// the [`SidedPipelines::single`] it was built beside.
    ///
    /// Empty for the culling modes, because those pipelines' labels are the ones
    /// every existing capture and every test lookup already names.
    fn side_label(cull: CullMode) -> &'static str {
        match cull {
            CullMode::None => " double-sided",
            CullMode::Front | CullMode::Back => "",
        }
    }

    /// The depth test, and the seam's default is already reversed-Z:
    /// `Greater` against `D32Float`, writes on. The clear value that agrees with
    /// it comes from the graph (`PassBuilder::clear_depth`), and the projection
    /// matrix that agrees with **both** comes from [`crate::camera`].
    fn depth_stencil() -> Option<DepthStencilState> {
        Some(DepthStencilState::default())
    }

    /// The colour pass's depth state, which is not the same shape as
    /// [`MeshModules::depth_stencil`] because the depth prepass has already
    /// drawn this geometry.
    ///
    /// **Filled: [`DepthStencilState::equal_depth_read_only`], so the shading is
    /// paid for once per pixel.** The prepass runs the same draws through
    /// `depthVertexMain` — or, on the mesh path, through the very same geometry
    /// stage — so the depth already in the attachment is this pass's own answer,
    /// and a `GreaterOrEqual` test with writes off keeps exactly the fragments
    /// that would have won the write. What it removes is the clustered-forward
    /// shading of every fragment a nearer one goes on to cover.
    ///
    /// **Lines: the writing default, because a wireframe is not the geometry the
    /// prepass drew.** [`PolygonMode::Line`] rasterises the triangle's edges,
    /// and an edge pixel's depth is interpolated along the line rather than
    /// across the face, so testing it for equality against a filled prepass
    /// rejects most of the wireframe. That frame keeps the pass shape this pass
    /// had before the prepass existed — see the colour pass's depth attachment,
    /// which branches on the same condition.
    fn color_depth_stencil(polygon_mode: PolygonMode) -> Option<DepthStencilState> {
        match polygon_mode {
            PolygonMode::Fill => Some(DepthStencilState::equal_depth_read_only(Format::D32Float)),
            _ => Self::depth_stencil(),
        }
    }

    /// The colour pass's pipeline, filled or wireframe, culling back faces or
    /// nothing.
    ///
    /// `label` names the caller — `"forward"` for the frame's own, `"wireframe"`
    /// for [`ForwardRenderer::set_wireframe`]'s — and [`MeshModules::side_label`]
    /// names the side, so a capture tells all four apart.
    fn color_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
        polygon_mode: PolygonMode,
        cull: CullMode,
        label: &str,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let primitive = Self::primitive(polygon_mode, cull);
        let depth_stencil = Self::color_depth_stencil(polygon_mode);
        let side = Self::side_label(cull);
        let fragment = Some(ShaderEntry {
            module: self.mesh,
            entry_point: self.fragment,
        });
        match self.cluster.as_ref() {
            Some(cluster) => device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some(&format!("{label}{side} mesh cluster")),
                layout,
                task: cluster
                    .task
                    .zip(cluster.task_module)
                    .map(|(entry_point, module)| ShaderEntry {
                        module,
                        entry_point,
                    }),
                task_workgroup_size: Self::TASK_WORKGROUP_SIZE,
                mesh: ShaderEntry {
                    module: cluster.mesh_module,
                    entry_point: cluster.mesh,
                },
                mesh_workgroup_size: Self::MESH_WORKGROUP_SIZE,
                fragment,
                primitive,
                depth_stencil,
                multisample: MultisampleState::default(),
                color_targets: &Self::COLOR_TARGETS,
            }),
            None => device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(&format!("{label}{side} mesh")),
                layout,
                vertex: ShaderEntry {
                    module: self.mesh,
                    entry_point: self.vertex,
                },
                fragment,
                primitive,
                depth_stencil,
                multisample: MultisampleState::default(),
                color_targets: &Self::COLOR_TARGETS,
            }),
        }
    }

    /// The depth-only twin of [`MeshModules::color_pipeline`], built out of the
    /// same modules and the same layout: no fragment stage, no colour target,
    /// and a vertex stage that fetches stream 0 of the vertex pool alone.
    ///
    /// **The transform is identical and the fetch is not, which is the point.**
    /// Topic 18 asks for a shadow pass "identical on every `GeometryPath` —
    /// depth pass plus whatever emit tail the device selected", and what makes
    /// that work is a frame block whose `view_proj` is the cascade's matrix
    /// rather than a second transform path: a cascade that disagreed with the
    /// colour pass about where a vertex is would produce shadows that do not
    /// line up with their casters, which is indistinguishable from a bias
    /// problem. `depthVertexMain` is that same clip position written the same
    /// way, with everything the discarded varyings needed — the attribute
    /// region and the previous frame's position — left unread;
    /// topic 43 §2 split the pool for exactly this
    /// pass, and this is where it is spent.
    ///
    /// **The mesh-shader path still runs the colour pipeline's geometry
    /// stage.** `mesh_cluster.slang` emits one `VertexOutput`, so a depth-only
    /// mesh stage is a second entry point in that module and its own rung; a
    /// device with a mesh stage goes on reading whole vertices here.
    ///
    /// Always [`PolygonMode::Fill`]: it fills the shadow atlas and the depth
    /// prepass, and depth drawn as lines is depth with holes in it — which the
    /// occlusion pair would read as geometry that is not there.
    fn depth_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
        cull: CullMode,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let primitive = Self::primitive(PolygonMode::Fill, cull);
        let side = Self::side_label(cull);
        match self.cluster.as_ref() {
            Some(cluster) => device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some(&format!("shadow cascade{side} mesh cluster")),
                layout,
                task: cluster
                    .task
                    .zip(cluster.task_module)
                    .map(|(entry_point, module)| ShaderEntry {
                        module,
                        entry_point,
                    }),
                task_workgroup_size: Self::TASK_WORKGROUP_SIZE,
                mesh: ShaderEntry {
                    module: cluster.mesh_module,
                    entry_point: cluster.mesh,
                },
                mesh_workgroup_size: Self::MESH_WORKGROUP_SIZE,
                fragment: None,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &[],
            }),
            None => device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(&format!("shadow cascade{side}")),
                layout,
                vertex: ShaderEntry {
                    module: self.mesh,
                    entry_point: self.depth_vertex,
                },
                fragment: None,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &[],
            }),
        }
    }

    /// [`MeshModules::depth_pipeline`] with an alpha mask in it: the same depth
    /// state and the same absent colour targets, `depthMaskedFragmentMain`
    /// behind the geometry stage, and [`MeshModules::vertex`] in
    /// [`MeshModules::depth_vertex`]'s place.
    ///
    /// Topic 43 §3's cutout, in the two passes that
    /// write depth without shading. A masked instance drawn through the pipeline
    /// above writes its full silhouette: it occludes itself through the hole it
    /// can see through, and it casts the shadow of a leaf that has none.
    ///
    /// **The vertex stage is the colour pass's, and it has to be.** A cutout
    /// needs the UV, which lives in the attribute region `depthVertexMain`
    /// exists not to read — so this stage reads a whole vertex, exactly as
    /// [`MeshModules::rsm_pipeline`] does beside it and for the same reason.
    /// What that buys is one fragment entry point for both geometry paths: the
    /// mesh path already emits `mesh.slang`'s `VertexOutput`, so the mask is
    /// compared in one place rather than once per path.
    ///
    /// **Which draws are recorded with it is the bucket's own material mode**,
    /// not the frame's — see [`ForwardRenderer::depth_partitions`]. A scene that
    /// masks nothing has no bucket in this partition, records through the
    /// pipeline above with no fragment stage anywhere, and is never compiled
    /// this pipeline at all; a scene that masks one mesh pays the fragment stage
    /// for that mesh's draws alone.
    fn depth_masked_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
        cull: CullMode,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let primitive = Self::primitive(PolygonMode::Fill, cull);
        let side = Self::side_label(cull);
        let fragment = Some(ShaderEntry {
            module: self.mesh,
            entry_point: self.depth_masked_fragment,
        });
        match self.cluster.as_ref() {
            Some(cluster) => device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some(&format!("shadow cascade masked{side} mesh cluster")),
                layout,
                task: cluster
                    .task
                    .zip(cluster.task_module)
                    .map(|(entry_point, module)| ShaderEntry {
                        module,
                        entry_point,
                    }),
                task_workgroup_size: Self::TASK_WORKGROUP_SIZE,
                mesh: ShaderEntry {
                    module: cluster.mesh_module,
                    entry_point: cluster.mesh,
                },
                mesh_workgroup_size: Self::MESH_WORKGROUP_SIZE,
                fragment,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &[],
            }),
            None => device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(&format!("shadow cascade masked{side}")),
                layout,
                vertex: ShaderEntry {
                    module: self.mesh,
                    entry_point: self.vertex,
                },
                fragment,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &[],
            }),
        }
    }

    /// The reflective shadow map's pipeline: the colour pipeline's geometry
    /// stage, `rsmFragmentMain` in the shaded stage's place, and
    /// [`MeshModules::RSM_TARGETS`] in [`MeshModules::COLOR_TARGETS`]'s.
    ///
    /// The irradiance probes' updater draws the sun's near
    /// cascade a second time through this — see [`crate::rsm`], which owns the
    /// attachments, and `ForwardRenderer::add_shadow_pass`, which records the
    /// pass out of that cascade's own bind group and its own already-generated
    /// draws.
    ///
    /// **[`MeshModules::vertex`] and not [`MeshModules::depth_vertex`]**, unlike
    /// the cascade this rides beside: a fragment stage that writes a world
    /// position, a normal and an albedo needs the varyings `depthVertexMain`
    /// exists to leave unread. On the mesh path it is the very same geometry
    /// stage the colour pass runs, for the reason `depth_pipeline` gives.
    ///
    /// **Its own depth, written**, rather than the colour pass's read-only
    /// equality test: nothing has drawn this view's depth before it, and the
    /// pass is what decides which surface a texel of the map holds.
    fn rsm_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
        cull: CullMode,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let primitive = Self::primitive(PolygonMode::Fill, cull);
        let side = Self::side_label(cull);
        let fragment = Some(ShaderEntry {
            module: self.mesh,
            entry_point: self.rsm_fragment,
        });
        match self.cluster.as_ref() {
            Some(cluster) => device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some(&format!("rsm{side} mesh cluster")),
                layout,
                task: cluster
                    .task
                    .zip(cluster.task_module)
                    .map(|(entry_point, module)| ShaderEntry {
                        module,
                        entry_point,
                    }),
                task_workgroup_size: Self::TASK_WORKGROUP_SIZE,
                mesh: ShaderEntry {
                    module: cluster.mesh_module,
                    entry_point: cluster.mesh,
                },
                mesh_workgroup_size: Self::MESH_WORKGROUP_SIZE,
                fragment,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &Self::RSM_TARGETS,
            }),
            None => device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(&format!("rsm{side}")),
                layout,
                vertex: ShaderEntry {
                    module: self.mesh,
                    entry_point: self.vertex,
                },
                fragment,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &Self::RSM_TARGETS,
            }),
        }
    }

    /// The pipeline that resets one tile of the shadow atlas, so a pass can keep
    /// some tiles and redraw others.
    ///
    /// Topic 45's cadence rung needs a tile cleared on its own,
    /// and the attachment's [`LoadOp`] cannot do it — a clear there covers the
    /// whole image, and the region-bounded forms are not portable. This is the
    /// portable statement of the same thing: `mesh.slang`'s
    /// `depthClearVertexMain` covers the viewport the shadow pass has already
    /// set over the tile, and the depth state below writes
    /// [`depth::CLEAR`](crcbl_hal::depth) over whatever was there.
    ///
    /// **[`CompareOp::Always`] and writes on**, which is the pair that makes it a
    /// clear rather than a draw: the tile holds the previous frame's depths, and
    /// under the engine's [`CompareOp::Greater`] a clear value of zero would
    /// fail against every one of them and leave the tile exactly as it was.
    ///
    /// **[`CullMode::None`]**, unlike [`MeshModules::primitive`]: the triangle
    /// is generated from `SV_VertexID` rather than wound by an artist, so a
    /// culling rule meant for scene geometry would decide whether the clear
    /// happens at all.
    ///
    /// **A vertex pipeline on every path**, including the mesh-shader one: a
    /// device with a mesh stage still has a vertex stage, and the clear has no
    /// clusters to descend.
    fn depth_clear_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("shadow tile clear"),
            // The mesh layout, so binding this pipeline in the middle of the
            // shadow pass does not disturb the bind group the draws around it
            // are recorded with. The stage reads none of it.
            layout,
            vertex: ShaderEntry {
                module: self.mesh,
                entry_point: self.depth_clear_vertex,
            },
            fragment: None,
            primitive: PrimitiveState {
                cull_mode: CullMode::None,
                polygon_mode: PolygonMode::Fill,
                ..PrimitiveState::default()
            },
            depth_stencil: Some(DepthStencilState {
                depth_compare: CompareOp::Always,
                ..DepthStencilState::default()
            }),
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
    }

    /// Releases every module. The pipelines built from them stay valid.
    fn destroy(self, device: &dyn Device) {
        device.destroy_shader_module(self.mesh);
        if let Some(cluster) = self.cluster {
            device.destroy_shader_module(cluster.mesh_module);
            if let Some(task) = cluster.task_module {
                device.destroy_shader_module(task);
            }
        }
    }
}

/// The entry point for `stage`, or an error naming the shader.
///
/// Unreachable in practice — `crcbl-shaders`' own tests assert both modules
/// expose both stages — but the alternative is an `expect` in engine code.
fn entry(shader: &crcbl_shaders::Shader, stage: Stage) -> Result<&'static str, HalError> {
    shader.entry_point(stage).ok_or_else(|| {
        HalError::ShaderCompilation(format!(
            "{}.slang exposes no unambiguous {stage:?} entry point; the committed SPIR-V and its \
             manifest disagree, which crates/crcbl-shaders/tools/compile-shaders.sh would fix",
            shader.name()
        ))
    })
}

/// The entry point called `name`, checked to be `stage`'s.
///
/// [`entry`] cannot serve `mesh_cluster.slang`: it has **two** mesh entry
/// points — one behind the amplification stage and one without it — and a
/// lookup by stage answers `None` for two matches rather than picking one, for
/// the good reason that picking one would draw the wrong geometry.
///
/// The stage is still checked rather than taken on trust: a name that resolved
/// to the wrong stage would be a pipeline built with an amplification stage in
/// its mesh slot, and the failure would arrive as a driver error rather than as
/// this sentence.
pub(crate) fn named_entry(
    shader: &crcbl_shaders::Shader,
    name: &'static str,
    stage: Stage,
) -> Result<&'static str, HalError> {
    let found = shader
        .entry_points()
        .iter()
        .find(|entry| entry.name() == name && entry.stage() == stage);
    found.map(crcbl_shaders::EntryPoint::name).ok_or_else(|| {
        HalError::ShaderCompilation(format!(
            "{}.slang exposes no {stage:?} entry point called `{name}`; the committed SPIR-V and \
             its manifest disagree, which crates/crcbl-shaders/tools/compile-shaders.sh would fix",
            shader.name()
        ))
    })
}

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
