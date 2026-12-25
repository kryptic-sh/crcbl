//! GPU draw generation: the cull dispatch, the draw-argument dispatch, and the
//! buffers between them.
//!
//! ```text
//!  begin_frame ──▶ cull params (this frame's frustum)
//!
//!  add_passes ──┬─ compute "clear-counters" ──▶ cull stats, draw args,
//!               │                             counts+mesh args
//!               │                                        │ graph barrier
//!               ├─ compute "cull"      instances ──▶ survivors | · | · | ·
//!               │                                 ──▶ cull stats
//!               │                                        │ graph barrier
//!               └─ compute "draw-args"
//!                    bin      survivors ──▶ · | routes | · | ·
//!                                       ──▶ draw args, counts+mesh args
//!                    starts   counts    ──▶ · | · | · | run starts
//!                    scatter  routes    ──▶ · | · | bucket runs | ·
//!                                       ──▶ draw args
//!                                                        │ graph barrier
//!                        the caller's render pass ◀──────┘  IndirectArgument
//! ```
//!
//! `a | b` is one buffer with regions; the passes below say which is which.
//!
//! Topic 03 §3.3, both halves: "compute pass:
//! frustum cull against instance AABBs → compacted visible instance list →
//! `draw_indexed_indirect` records + count buffer". The first dispatch is
//! `cull.slang` and the second is `draw_gen.slang`, with `clear_counters.slang`
//! ahead of both; **there is not one hand-written barrier here** — the three
//! passes declare what they touch and [`crate::graph`] computes the
//! transitions, including the one into [`ResourceState::IndirectArgument`] that
//! the seam calls the single most important barrier in a GPU-driven frame.
//!
//! # Buckets, and why the CPU still records a draw at all
//!
//! A draw's instances have to be addressable by the vertex stage, and
//! `mesh.slang`'s header measures the only number the four shader targets agree
//! about: `SV_InstanceID`, and only while the draw's first instance is zero. So
//! the arguments cannot be one per visible instance distinguished by a first
//! instance — that reaches the shader as the instance index on two targets and
//! as zero on the other two.
//!
//! What they are instead is §3.3's 2026-07-27 correction: **a fixed bucket
//! table**, one argument structure per bucket, with an instance count the GPU
//! writes and a contiguous run of surviving instance indices the vertex stage
//! walks. The caller records one indirect call per bucket — a number decided
//! when the table is built and independent of what the scene holds, which is the
//! property the whole stage is for.
//!
//! Today a bucket is one resident mesh, because the index range in an argument
//! structure is per draw and instances of two meshes cannot share one. The
//! `(material template, permutation, pass)` bucket the correction describes is
//! the same table with a longer key.
//!
//! # The counters a dispatch zeroes, and why it is a dispatch
//!
//! Both shaders only ever *add*: the cull pass's survivor counter, each bucket's
//! instance count and the y extent of its mesh dispatch are atomics, and an
//! argument buffer left holding last frame's totals would draw last frame's
//! scene twice over. Something has to zero them.
//!
//! The run starts and the routes are **not** among them, and need not be: the
//! draw-argument pass writes every start and every route it later reads in the
//! same frame, before it reads them. Only a counter reads what it adds to.
//!
//! The seam has a fill for exactly this — `CommandEncoder::fill_buffer`, "the
//! idiomatic way to zero an indirect count buffer" — and it is unusable here
//! twice over. A fill is legal only *outside* a pass, and a render-graph frame
//! is passes end to end; and `crcbl-dx12` refuses one outright — a deliberate
//! non-fix argued at its `fill_buffer`, D3D12's fill being
//! `ClearUnorderedAccessViewUint` over a descriptor from a shader-visible heap.
//! The first reason is the one that binds here regardless of what any backend
//! decides: a frame of passes has nowhere to put a fill.
//!
//! So the zero is a dispatch of its own, `clear_counters.slang`, scheduled
//! ahead of the cull pass by [`DrawGen::add_passes`] like any other producer —
//! and the barrier between its write and the cull pass's first atomic is the
//! graph's, computed from what the two declare. Every backend that can run the
//! two passes this zeroes for can run this one, which a fill is not true of.
//!
//! **Every buffer here a shader writes is therefore
//! [`MemoryLocation::DeviceLocal`]**, which is not a tidiness point: D3D12 has
//! no unordered-access view of an upload-heap resource at all — the flag is
//! rejected at creation and the heap pins the resource to `GENERIC_READ` for
//! its lifetime — so the counters being host-visible and bound writable is what
//! took its device down. That rule is about the *binding*, not the frequency:
//! topic 25's hysteresis state is written once a frame by
//! `draw_gen.slang` and is device-local for the same reason the counters are,
//! even though nothing zeroes it per frame. What does zero it is a start-up
//! copy, on [`crate::mesh_pool`]'s and [`crate::texture`]'s terms — see
//! [`DrawGen::group_state`] for why zeroing it twice would be worse than not
//! zeroing it at all. Read-only bindings are untouched by any of this, and the
//! tables beside it stay host-visible.
//!
//! The ones the clearing pass owns carry [`BufferUsage::TRANSFER_DST`] as well
//! as `TRANSFER_SRC`, and for the same reason: a buffer only ever written by a
//! shader is one nothing can poison, and a test that cannot poison a counter
//! cannot tell a zero this pass wrote from the zero the allocation came with.
//! `crcbl-vk`'s `draw_gen` end-to-end fills them with a sentinel before the
//! frame.
//!
//! # The overflow is visible, and it is not silent
//!
//! `cull.slang`'s counter is the *true* survivor count and can exceed the
//! visible list's capacity; `draw_gen.slang` clamps before it indexes anything
//! and generates draws for the prefix that fit. [`DrawGen::visible_capacity`] is
//! what a caller sizes against, and the counter is where a scene that outgrew it
//! says so.
//!
//! # The runs share one region, so a run's start is decided per frame
//!
//! **A bucket's run is not a region of its own.** Every bucket used to reserve a
//! whole [`DrawGenDesc::instance_capacity`] of `u32`, which can never overflow
//! and made the survivors-and-runs buffer `capacity * (1 + buckets)` words — per
//! frame in flight, per generator, and a renderer holds a generator per camera,
//! cascade, shadow light slot and secondary view. In a game scene of 17219
//! instances and 938 buckets that was 61.7 MiB a buffer and about 864 MiB a
//! renderer, and it ran a 2 GiB device out of memory.
//!
//! A survivor lands in exactly one bucket, so the runs between them hold what the
//! survivor list does, and the buffer is now **one capacity of runs** beside the
//! list — plus a capacity of routes and a word per bucket, for the reasons below.
//! [`draw_gen::runs_at`] has the table, and [`draw_gen::runs_words`] is the size;
//! `tests::the_measured_scene_pays_a_word_per_bucket_rather_than_a_capacity`
//! works the same scene through both formulas.
//!
//! What that costs is that where a run starts depends on how many survivors the
//! buckets in front of it took, which the GPU learns only once every survivor is
//! counted. So `draw_gen.slang` is three entry points dispatched in turn inside
//! the one `draw-args` pass — route and count each survivor, prefix-sum the
//! counts into starts, scatter each survivor at its bucket's start — and that
//! shader's header argues each. The **routes** are the capacity the buffer grew
//! by: a parallel scatter reads each survivor's bucket while writing the runs,
//! so the two cannot be one region.
//!
//! **And the geometry stages read the start rather than being told it.** The
//! `DrawConstants` block a draw binds is written once at build, and the draw's
//! first instance is the one number the four shader targets disagree about, so
//! neither can carry a per-frame start; the vertex stage's storage bindings are
//! spent. So the starts are a region of the buffer the stages already read, and
//! the block names **the word** a bucket's start is in —
//! [`DrawGen::bucket_start_word`], fixed at build. `mesh.slang`'s header is where
//! that is argued in full.
//!
//! # Buffers here are shared, and the accessors are views rather than allocations
//!
//! **The draw-argument pass binds eight storage buffers**, which is what a
//! WebGPU device guarantees per shader stage — see `shaders/draw_gen.slang`'s
//! header, which is where the merges and their costs are argued. It bound
//! fourteen until 2026-08 and could therefore not be created on a browser at the
//! default limits, nor on SwiftShader, which is every CI runner without a GPU.
//!
//! The consequence for a caller is that several of the accessors below **hand
//! back the same buffer**:
//!
//! * [`DrawGen::visible`] and [`DrawGen::runs`] are one buffer. The survivor
//!   list is at offset zero, and bucket `b`'s run starts at the word this frame
//!   wrote into word [`DrawGen::bucket_start_word`]`(b)` of it — an absolute
//!   word index, so a reader multiplies that by four too.
//! * [`DrawGen::counts`] and [`DrawGen::mesh_args`] are one buffer. The counts
//!   are at offset zero and bucket `b`'s dispatch extents at
//!   [`DrawGen::mesh_args_offset`]`(b)`.
//! * Every host-written table — the bucket table, its per-bucket material
//!   modes, the per-bucket cluster counts, topic 25's three
//!   selection tables and the `(mesh, mode) → bucket` lookup built from the
//!   first two — is one buffer, packed by
//!   [`crcbl_shaders::draw_gen::pack_tables`].
//!
//! So a reader that copies a region back must take its offset from the accessor
//! that names it. Reading at zero because a region used to be its own allocation
//! reads the region in front of it, and the words it finds there are plausible
//! `u32`s.
//!
//! [`BufferUsage::TRANSFER_DST`]: crcbl_hal::BufferUsage::TRANSFER_DST
//! [`MemoryLocation::DeviceLocal`]: crcbl_hal::MemoryLocation::DeviceLocal
//! [`ResourceState::IndirectArgument`]: crcbl_hal::ResourceState::IndirectArgument

mod build;
mod layout;
mod pipelines;
mod record;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crcbl_hal::{BindGroupHandle, BufferHandle, Device, HalError};
use crcbl_shaders::draw_gen::DrawMode;
use crcbl_shaders::{cull as cull_shader, draw_gen};
use glam::Mat4;

use crate::cull::{FacePlanes, Frustum};
use crate::graph::{BufferId, ImageId};

pub(crate) use crate::compute::{
    bound, compute_pipeline, compute_pipeline_entry, compute_pipeline_entry_with_workgroup,
};
pub(crate) use crate::layout_entry::{UINT_STRIDE, storage, uniform};
pub use pipelines::DrawGenPipelines;

// `startsMain` is one workgroup of this size on every device, so it has to fit
// the smallest workgroup any backend promises.
const _: () = assert!(
    draw_gen::STARTS_WORKGROUP_SIZE
        <= crcbl_hal::Limits::minimum().max_compute_invocations_per_workgroup
        && draw_gen::STARTS_WORKGROUP_SIZE
            <= crcbl_hal::Limits::minimum().max_compute_workgroup_size[0]
);

/// How large a [`DrawGen`] is, and what it draws.
#[derive(Clone, Copy, Debug)]
pub struct DrawGenDesc<'a> {
    /// Debug name; every buffer is named after it.
    pub label: Option<&'a str>,
    /// The instance array, one buffer per frame in flight — the ring
    /// [`crate::instance_pool::InstancePool::buffers`] hands out. Its length is
    /// how many frames this keeps state for.
    pub instances: &'a [BufferHandle],
    /// The mesh table both dispatches resolve ranges and bounds out of.
    pub mesh_table: BufferHandle,
    /// Which mesh each bucket draws, as an index into the mesh table, in bucket
    /// order. One entry per indirect call the caller will record.
    pub bucket_meshes: &'a [u32],
    /// Which material **mode** each bucket draws, in the same order — the other
    /// half of a bucket's routing key.
    ///
    /// [`GpuMaterial::mode`](crcbl_shaders::mesh::GpuMaterial::mode) of the rows
    /// the scene holds, and the scatter sends an instance to the bucket matching
    /// its mesh *and* the mode its own record carries. So one mesh drawn by an
    /// opaque material and by a cutout one is two buckets, and the depth prepass
    /// and the shadow atlas bind a pipeline per bucket instead of one per frame.
    ///
    /// The same length as [`bucket_meshes`](Self::bucket_meshes). All zeroes for
    /// a scene whose materials are all opaque, which is every demo in this tree:
    /// one bucket per mesh, and the region costs one word each.
    pub bucket_modes: &'a [u32],
    /// How many clusters each bucket's mesh has, in the same order — the x
    /// extent of that bucket's mesh dispatch, and the only word of the
    /// mesh-dispatch arguments — see [`DrawGen::mesh_args`] — the GPU does not
    /// decide.
    ///
    /// **Zero on every geometry path with no mesh stage**, where nothing reads
    /// those arguments. It is still the same length as
    /// [`bucket_meshes`](Self::bucket_meshes): the pass writes one structure
    /// per bucket whatever the path, exactly as it writes one draw argument
    /// per bucket.
    pub bucket_clusters: &'a [u32],
    /// Where each bucket's mesh's clusters start in the cluster pool, in the
    /// same order — [`TableOffsets::bucket_cluster_bases_at`]'s region, which
    /// this pass packs and never reads.
    ///
    /// **Zero on every geometry path with no mesh stage**, like
    /// [`bucket_clusters`](Self::bucket_clusters), and the same length as
    /// [`bucket_meshes`](Self::bucket_meshes).
    ///
    /// [`TableOffsets::bucket_cluster_bases_at`]: draw_gen::TableOffsets::bucket_cluster_bases_at
    pub bucket_cluster_bases: &'a [u32],
    /// Where each mesh's cluster DAG is, **indexed by mesh id** — so this is
    /// parallel to the mesh table and long enough for every id an instance can
    /// name, not one entry per bucket.
    ///
    /// [`MeshLevels::FLAT`](crcbl_shaders::level_select::MeshLevels::FLAT) with
    /// its `first_level` filled in is what an entry
    /// for a mesh with no hierarchy holds, and it is also what a caller whose
    /// geometry path selects per cluster hands over for every mesh — see
    /// `crcbl_shaders::level_select`, which is where that arrangement is written
    /// down.
    pub mesh_levels: &'a [crcbl_shaders::level_select::MeshLevels],
    /// Every mesh's DAG groups end to end, in the order `mesh_levels` points
    /// into. Empty where nothing has a hierarchy.
    pub level_groups: &'a [crcbl_shaders::level_select::LevelGroup],
    /// Which mesh draws which level: element `first_level + d` of a mesh's run
    /// is the mesh id of its level `d`.
    pub level_meshes: &'a [u32],
    /// Instances the pool this culls can hold.
    ///
    /// Sizes the visible list, its routes, and the one run region every bucket
    /// shares, which is what makes a bucket unable to overflow: at most this
    /// many instances survive, and they are spread across the buckets rather
    /// than duplicated into each — see the module docs.
    ///
    /// It also sizes topic 25's hysteresis state, which is one word
    /// per (instance slot, group) — see [`DrawGen::group_state`].
    pub instance_capacity: u32,
    /// The [`GpuInstance::flags`](crcbl_shaders::mesh::GpuInstance::flags) bit
    /// that removes an instance from this cull, written into every frame's cull
    /// parameters.
    ///
    /// One bit of
    /// [`GpuInstance::HIDDEN_VIEWS_MASK`](crcbl_shaders::mesh::GpuInstance::HIDDEN_VIEWS_MASK)
    /// for a generator that culls for a camera, and
    /// [`GpuInstance::CASTS_NO_SHADOW`](crcbl_shaders::mesh::GpuInstance::CASTS_NO_SHADOW)
    /// for one that culls for no view — a shadow cascade's or a shadowed
    /// light's — so an instance a camera hides still casts its shadow and one
    /// told not to cast does not. Zero rejects nothing on it.
    pub hidden_view: u32,
    /// The most a frame of this generator may ask for, which decides what it
    /// allocates: [`DrawMode::Plain`] is region 0 alone, as every generator was;
    /// [`DrawMode::Occlusion`] adds the two occlusion regions and dispatches the
    /// occlusion pipelines, which its [`DrawGenPipelines`] must carry;
    /// [`DrawMode::Faces`] adds six face regions and six capacities of face
    /// runs.
    ///
    /// A frame may always run [`DrawMode::Plain`] instead — see
    /// [`DrawGen::begin_frame_with`].
    pub mode: DrawMode,
    /// How many (cluster, instance slot) pairs one task workgroup of the mesh
    /// tail decides — [`draw_gen::Params::task_lanes`].
    ///
    /// [`TASK_LANES`](crcbl_shaders::meshlet::TASK_LANES) for a caller drawing
    /// behind `mesh_cluster.slang`'s amplification stage, which then reads
    /// each bucket's mesh-dispatch extents as
    /// [`task_extents`](crcbl_shaders::meshlet::task_extents). **Zero for every
    /// other caller**, including a mesh path with no task stage: its
    /// `meshMain` launches one workgroup per pair from the
    /// `(clusters, instances, 1)` extents zero leaves in place.
    pub task_lanes: u32,
}

/// [`DrawGen::frame_modes`]' word for a frame that dispatches the occlusion
/// entry point for its small-feature test alone and scatters plainly — past
/// every [`DrawMode`] word.
pub(super) const SMALL_FEATURE_ONLY: u32 = 3;

/// The eye and the budgets a frame's level of detail is selected under — the two
/// numbers [`DrawGen::begin_frame`] takes beside the frustum, as one value for
/// [`DrawGen::begin_frame_with`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection {
    /// The eye, in world space — [`draw_gen::Params::camera_position`].
    pub camera_position: [f32; 3],
    /// Pixels per unit and the two budgets — [`draw_gen::Params::lod_params`].
    pub lod_params: [f32; 3],
}

/// What one frame's cull does beyond the frustum — handed to
/// [`DrawGen::begin_frame_with`].
#[derive(Clone, Copy, Debug)]
pub enum FrameCull<'a> {
    /// The frustum and nothing else, into region 0.
    Plain,
    /// A point light's cull: the frustum is the light's box, and each survivor
    /// is tagged with the faces whose side planes it reaches and scattered into
    /// each of those faces' regions. Needs a [`DrawMode::Faces`] generator.
    Faces(&'a FacePlanes),
    /// The camera's two-phase occlusion and small-feature culls. Needs a
    /// [`DrawMode::Occlusion`] generator.
    Occlusion(OcclusionFrame),
}

/// The camera's half of an occlusion frame — see [`FrameCull::Occlusion`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OcclusionFrame {
    /// This frame's world → clip.
    pub view_projection: Mat4,
    /// The previous frame's, which the first phase reprojects through.
    pub previous_view_projection: Mat4,
    /// The depth prepass's extent, which is level 0 of the pyramid.
    pub target: (u32, u32),
    /// Levels of the farthest-depth pyramid, from
    /// [`occlusion_cull::levels_for`](crate::occlusion_cull::levels_for).
    pub pyramid_levels: u32,
    /// Whether the two phases run at all. With this off the frame is
    /// [`DrawMode::Plain`] and only the small-feature test is added.
    pub occlusion: bool,
    /// Whether the pyramid holds the previous frame at this extent, so the first
    /// phase may test against it. Off, every survivor is drawn early.
    pub history: bool,
    /// The small-feature threshold in pixels, or `None` where it is off.
    pub small_feature_pixels: Option<f32>,
}

/// The farthest-depth pyramid a frame's occlusion passes read — see
/// [`DrawGen::add_occlusion_passes`].
#[derive(Clone, Copy, Debug)]
pub struct PyramidInputs<'p> {
    /// Every distinct level image, as the graph knows it, so the two culls can
    /// declare their reads and the reduction passes their writes.
    pub levels: &'p [ImageId],
    /// The group naming those images at the slots `cull.slang` declares in set
    /// 1, built against [`DrawGen::occlusion_layout`].
    pub group: BindGroupHandle,
}

/// What one frame's generated draws live in.
///
/// Returned by [`DrawGen::add_passes`] and consumed by the caller's render
/// pass, which needs both halves: the [`BufferId`]s to declare its reads with,
/// so the graph transitions them, and the handles to name in the indirect call
/// itself.
#[derive(Clone, Copy, Debug)]
pub struct GeneratedDraws {
    /// The indirect arguments, [`draw_gen::DRAW_INDEXED_ARGS_BYTES`] bytes per bucket.
    ///
    /// **A buffer of its own**, unlike the counts and dispatch extents below,
    /// and for the one reason that survives the storage-buffer squeeze the module
    /// docs describe: the mesh path reads these as a shader read in the same pass
    /// that executes those as indirect arguments, and a resource is in one state
    /// at a time.
    pub args: BufferHandle,
    /// The same buffer as the graph knows it. Declare it in
    /// [`ResourceState::IndirectArgument`](crcbl_hal::ResourceState::IndirectArgument), or as a shader read on the mesh path.
    pub args_id: BufferId,
    /// The per-bucket draw counts **and** the per-bucket mesh-dispatch
    /// arguments, in that order, in one buffer.
    ///
    /// At [`DrawGen::count_offset`]`(b)` is bucket `b`'s `u32` draw count: `1`
    /// for a bucket with something in it and `0` for one without, which is what
    /// [`GeometryPath::IndirectCount`](crcbl_hal::GeometryPath::IndirectCount)'s
    /// call reads. At [`DrawGen::mesh_args_offset`]`(b)` are its
    /// [`draw_gen::MESH_ARGS_BYTES`] bytes of `(clusters, surviving instances,
    /// 1)` — or, where [`DrawGenDesc::task_lanes`] is non-zero,
    /// [`task_extents`](crcbl_shaders::meshlet::task_extents) of those two —
    /// which is what
    /// [`CommandEncoder::draw_mesh_tasks_indirect`](crcbl_hal::CommandEncoder::draw_mesh_tasks_indirect)
    /// reads on
    /// [`GeometryPath::MeshShader`](crcbl_hal::GeometryPath::MeshShader).
    ///
    /// One buffer because no pass reads both: the two indirect tails execute the
    /// counts and the mesh path executes the extents, so it is in
    /// [`ResourceState::IndirectArgument`](crcbl_hal::ResourceState::IndirectArgument) either way and never in two states at
    /// once.
    pub counts: BufferHandle,
    /// The same buffer as the graph knows it. Declare it in
    /// [`ResourceState::IndirectArgument`](crcbl_hal::ResourceState::IndirectArgument) — **once**, whichever region the
    /// pass reads.
    pub counts_id: BufferId,
    /// Byte offset in [`counts`](Self::counts) of region 0's first flat task
    /// dispatch: behind every region this generator allocates, one
    /// [`draw_gen::MESH_ARGS_BYTES`] structure per
    /// [flat segment](draw_gen::flat_segment) a region, which is where a flat
    /// call's arguments are — see [`DrawGen::flat_args_offset`]. Per generator
    /// rather than per renderer, because it sits behind however many regions
    /// the generator was built with.
    pub flat_args_offset: u64,
    /// `cull.slang`'s survivor list, each survivor's route, the per-bucket runs
    /// of surviving instance indices the vertex stage reads, and where each run
    /// starts this frame, in that order, in one buffer. Declare it as a shader
    /// read.
    ///
    /// A pass that draws reads only the starts and the runs: bucket `b`'s start
    /// at word [`DrawGen::bucket_start_word`]`(b)` — which is the number
    /// [`DrawConstants::start_at`](crcbl_shaders::mesh::DrawConstants::start_at)
    /// carries — and then the run from the word that start names.
    pub runs_id: BufferId,
    /// Topic 25's hysteresis state, as the graph knows it.
    ///
    /// Here because a caller whose geometry path has an amplification stage
    /// **reads** it: `mesh_cluster.slang` looks up the two groups a cluster
    /// names, so the pass that runs it declares [`ResourceState::ShaderRead`](crcbl_hal::ResourceState::ShaderRead) on
    /// this id and the graph orders that read after the draw-argument pass's
    /// write. A caller on a path with no amplification stage declares nothing,
    /// and the state is then written and read by that pass alone.
    pub group_state_id: BufferId,
    /// The frame's culling statistics, as the graph knows them — the buffer
    /// [`DrawGen::visible_count`] hands out.
    ///
    /// Here because §3.5's amplification stage **writes** it: it counts
    /// surviving clusters into
    /// [`CLUSTER_SURVIVOR_WORD`](crcbl_shaders::cull::CLUSTER_SURVIVOR_WORD),
    /// so the pass that runs it declares
    /// [`ResourceState::ShaderReadWrite`](crcbl_hal::ResourceState::ShaderReadWrite) on this id and the graph orders that
    /// write after the draw-argument pass's read. A caller on a geometry path
    /// with no amplification stage declares nothing and the counter keeps the
    /// zero the clearing pass wrote.
    pub visible_count_id: BufferId,
}

/// The cull and draw-argument dispatches, and everything they need.
#[derive(Debug)]
pub struct DrawGen {
    /// Every host-written table `draw_gen.slang` reads, in one buffer: the
    /// bucket table, the per-bucket cluster counts and topic 25's
    /// three selection tables.
    ///
    /// **Written once**, which is what makes the merge sound rather than merely
    /// convenient: all five are decided when a mesh becomes resident and none is
    /// rewritten per frame, so they change together or not at all.
    /// [`crcbl_shaders::draw_gen::pack_tables`] is what lays them out and
    /// [`table_offsets`](Self::table_offsets) is where each region starts.
    pub(super) tables: BufferHandle,
    /// Where each region of [`tables`](Self::tables) begins, as the four words
    /// [`draw_gen::Params`] carries into the shader.
    pub(super) table_offsets: draw_gen::TableOffsets,
    /// The two buffer lengths the clearing dispatch zeroes. Shared by every
    /// frame's group, because both are fixed when the bucket table is built.
    pub(super) clear_params: BufferHandle,
    /// Topic 25's hysteresis state: one word per (instance slot,
    /// group), holding whether that instance had that group expanded.
    ///
    /// **One buffer, deliberately not a ring**, and `draw_gen.slang`'s own
    /// declaration is where that is argued: a frame reads what the last frame
    /// wrote, an instance the frustum rejected writes nothing at all, and a
    /// per-frame slot would hand such an instance a state that is neither its
    /// own nor monotone — which is a crack rather than a stale level. Frames are
    /// ordered against each other by the graph instead, out of the
    /// `ShaderReadWrite` both the writing and the reading pass declare on it.
    ///
    /// Zeroed at build and never again, which is where the monotonicity
    /// induction starts — by the start-up copy [`DrawGen::new`] records into
    /// its caller's [`UploadBatch`](crate::texture::UploadBatch),
    /// because a shader writes this and a buffer a shader writes cannot be
    /// host-visible. A second zero anywhere would erase the history rather than
    /// establish it, so there is deliberately no per-frame clear of it.
    pub(super) group_state: BufferHandle,
    /// How many groups one instance's run of [`group_state`](Self::group_state)
    /// holds — every resident mesh's group count summed, and at least one so the
    /// buffer is never zero-length.
    pub(super) group_stride: u32,

    // One per frame in flight, indexed by the caller's frame slot.
    /// The block naming the bucket count, the two capacities and this frame's
    /// selection camera.
    ///
    /// **Ringed since the uniform cut arrived**, where it used to be one shared
    /// buffer: the camera and the pixel budget change every frame, and a frame
    /// still in flight is a frame still reading them.
    pub(super) gen_params: Vec<BufferHandle>,
    pub(super) cull_params: Vec<BufferHandle>,
    pub(super) visible_count: Vec<BufferHandle>,
    /// `cull.slang`'s survivor list, its routes, the per-bucket runs and their
    /// starts — see the module docs, and [`DrawGen::bucket_start_word`] for where
    /// a bucket's start is.
    pub(super) runs: Vec<BufferHandle>,
    pub(super) args: Vec<BufferHandle>,
    /// The per-bucket draw counts, then the per-bucket mesh-dispatch extents.
    pub(super) counts: Vec<BufferHandle>,
    pub(super) clear_groups: Vec<BindGroupHandle>,
    pub(super) cull_groups: Vec<BindGroupHandle>,
    pub(super) gen_groups: Vec<BindGroupHandle>,

    /// The layouts and pipelines every generator of a renderer shares — this
    /// one's reference to them, released by [`destroy`](Self::destroy).
    pub(super) pipelines: Arc<DrawGenPipelines>,

    pub(super) bucket_count: u32,
    pub(super) capacity: u32,
    /// Words in each frame's [`runs`](Self::runs) buffer —
    /// [`draw_gen::runs_words`], checked once at build.
    pub(super) runs_words: u32,
    pub(super) hidden_view: u32,
    /// [`DrawGenDesc::task_lanes`], written into every frame's block.
    pub(super) task_lanes: u32,
    /// What [`DrawGenDesc::mode`] built this for.
    pub(super) mode: DrawMode,
    /// `[frame]`: the mode [`DrawGen::begin_frame_with`] last wrote, as its
    /// word, so the passes a frame records cannot disagree with the block its
    /// dispatches read.
    pub(super) frame_modes: Vec<AtomicU32>,
}

impl DrawGen {
    /// Writes `frame`'s cull parameters — this frame's frustum, how much of the
    /// instance array to test, and the camera topic 25's uniform
    /// cut selects a level from.
    ///
    /// The three counters both dispatches add to are **not** zeroed here: that
    /// is the clearing pass [`DrawGen::add_passes`] schedules, and the module
    /// docs say why it has to be a dispatch inside the frame rather than a host
    /// write before it.
    ///
    /// Call once per frame, before [`DrawGen::add_passes`], against the frame
    /// slot the instance pool rotated to — the buffer written here is the one
    /// that slot's bind groups name.
    ///
    /// `instance_count` is how many elements of the instance array the cull
    /// dispatch tests, which is
    /// [`InstancePool::slot_count`](crate::instance_pool::InstancePool::slot_count)
    /// and **not** its live count: an array with a hole in it still has live
    /// instances above the hole.
    ///
    /// # Errors
    ///
    /// [`HalError`] if the write failed.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    /// `camera_position` and `lod_params` are the two the drawing pass writes
    /// into [`FrameUniforms`](crcbl_shaders::mesh::FrameUniforms) — passed in
    /// rather than re-derived here for the reason the frustum is: a pass that
    /// selects detail against one camera while another draws is a difference
    /// nothing in a frame can see.
    ///
    /// **Which is why the one caller allowed to break that is a deliberate
    /// setting rather than an accident of what was in scope.**
    /// [`ForwardRenderer::set_frozen_selection_eye`] hands this a pinned eye
    /// while the frame block keeps the live camera, so the cut a reviewer is
    /// looking at is the one chosen for somewhere they are no longer standing —
    /// which is the only vantage point a cut can be judged from.
    ///
    /// [`ForwardRenderer::set_frozen_selection_eye`]: crate::ForwardRenderer::set_frozen_selection_eye
    pub fn begin_frame(
        &self,
        device: &dyn Device,
        frame: usize,
        frustum: &Frustum,
        instance_count: u32,
        camera_position: [f32; 3],
        lod_params: [f32; 3],
    ) -> Result<(), HalError> {
        self.begin_frame_with(
            device,
            frame,
            frustum,
            instance_count,
            Selection {
                camera_position,
                lod_params,
            },
            &FrameCull::Plain,
        )
    }

    /// [`begin_frame`](Self::begin_frame), with what the cull does beyond the
    /// frustum this frame.
    ///
    /// The mode written here is what [`add_passes`](Self::add_passes) and
    /// [`add_occlusion_passes`](Self::add_occlusion_passes) check against, so a
    /// frame whose passes disagree with the block its dispatches read is a panic
    /// rather than a frame that scatters into regions nothing draws.
    ///
    /// # Errors
    ///
    /// [`HalError`] if a write failed.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with, or `cull` asks for a mode
    /// this generator was not built for.
    pub fn begin_frame_with(
        &self,
        device: &dyn Device,
        frame: usize,
        frustum: &Frustum,
        instance_count: u32,
        selection: Selection,
        cull: &FrameCull<'_>,
    ) -> Result<(), HalError> {
        let Selection {
            camera_position,
            lod_params,
        } = selection;
        let mut params = cull_shader::Params {
            planes: frustum.planes.map(|plane| plane.to_array()),
            instance_count,
            capacity: self.capacity,
            hidden_view: self.hidden_view,
            ..cull_shader::Params::default()
        };
        let mode = match cull {
            FrameCull::Plain => DrawMode::Plain,
            FrameCull::Faces(faces) => {
                assert_eq!(
                    self.mode,
                    DrawMode::Faces,
                    "a point light's face culls need a generator built with its face regions"
                );
                params.features = cull_shader::Features::FACES;
                for (face, planes) in faces.iter().enumerate() {
                    for (plane, value) in planes.iter().enumerate() {
                        params.face_planes[face * cull_shader::FACE_PLANES + plane] =
                            value.to_array();
                    }
                }
                DrawMode::Faces
            }
            FrameCull::Occlusion(occlusion) => {
                assert_eq!(
                    self.mode,
                    DrawMode::Occlusion,
                    "the occlusion culls need a generator built with the occlusion regions"
                );
                let mut features = cull_shader::Features::NONE;
                if occlusion.occlusion && occlusion.history {
                    features = features.union(cull_shader::Features::OCCLUSION_HISTORY);
                }
                if occlusion.small_feature_pixels.is_some() {
                    features = features.union(cull_shader::Features::SMALL_FEATURE);
                }
                params.features = features;
                params.view_proj = occlusion.view_projection.to_cols_array();
                params.previous_view_proj = occlusion.previous_view_projection.to_cols_array();
                params.target_extent = [occlusion.target.0, occlusion.target.1];
                params.pyramid_levels = occlusion
                    .pyramid_levels
                    .min(cull_shader::OCCLUSION_MAX_LEVELS);
                params.small_feature_pixels = occlusion.small_feature_pixels.unwrap_or(0.0);
                if occlusion.occlusion {
                    DrawMode::Occlusion
                } else {
                    DrawMode::Plain
                }
            }
        };
        device.write_buffer(
            self.gen_params[frame],
            0,
            &draw_gen::Params {
                bucket_count: self.bucket_count,
                visible_capacity: self.capacity,
                group_stride: self.group_stride,
                bucket_modes_at: self.table_offsets.bucket_modes_at,
                bucket_clusters_at: self.table_offsets.bucket_clusters_at,
                mesh_levels_at: self.table_offsets.mesh_levels_at,
                level_groups_at: self.table_offsets.level_groups_at,
                level_meshes_at: self.table_offsets.level_meshes_at,
                camera_position,
                lod_params,
                mode,
                draw_regions: self.mode.regions(),
                face_runs_at: draw_gen::face_runs_at(self.capacity, self.bucket_count),
                bucket_lookup_at: self.table_offsets.bucket_lookup_at,
                task_lanes: self.task_lanes,
                flat_segments_at: self.table_offsets.flat_segments_at,
            }
            .to_bytes(),
        )?;
        device.write_buffer(self.cull_params[frame], 0, &params.to_bytes())?;
        // A frame whose occlusion culls are off but whose small-feature test is
        // on still dispatches the occlusion entry point — it is where that test
        // lives — and scatters plainly.
        let cull_word = match cull {
            FrameCull::Occlusion(occlusion)
                if !occlusion.occlusion && occlusion.small_feature_pixels.is_some() =>
            {
                SMALL_FEATURE_ONLY
            }
            _ => mode.word(),
        };
        self.frame_modes[frame].store(cull_word, Ordering::Relaxed);
        Ok(())
    }
}

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::texture::UploadBatch;
    use crcbl_hal::null::{NullInstance, Recorder};
    use crcbl_hal::{
        BufferDesc, BufferUsage, DeviceDesc, Instance, MemoryLocation, QueueHandle, QueueKind,
    };
    use crcbl_shaders::level_select::MeshLevels;

    fn open() -> (Recorder, Box<dyn Device>, QueueHandle) {
        let recorder = Recorder::new();
        let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
        let adapter = instance.adapters().remove(0);
        let device = instance
            .create_device(&DeviceDesc::for_adapter(adapter.id))
            .expect("the null backend always opens");
        let queue = device.queue(QueueKind::Graphics).expect("always present");
        (recorder, device, queue)
    }

    /// A generator over `buckets` buckets of `capacity` instances, every bucket
    /// drawing its own flat mesh — the smallest table that is still a table of
    /// that length.
    fn generator(device: &dyn Device, queue: QueueHandle, capacity: u32, buckets: u32) -> DrawGen {
        generator_in(device, queue, capacity, buckets, DrawMode::Plain)
    }

    /// [`generator`], built for `mode`.
    fn generator_in(
        device: &dyn Device,
        queue: QueueHandle,
        capacity: u32,
        buckets: u32,
        mode: DrawMode,
    ) -> DrawGen {
        let storage = |label: &str, size: u64| {
            device
                .create_buffer(&BufferDesc {
                    label: Some(label),
                    size,
                    usage: BufferUsage::STORAGE,
                    memory: MemoryLocation::HostUpload,
                })
                .expect("a storage buffer")
        };
        let instances = [storage("instances", 4)];
        let mesh_table = storage("mesh table", 4);
        let bucket_meshes: Vec<u32> = (0..buckets).collect();
        let zeroes = vec![0u32; bucket_meshes.len()];
        let mesh_levels: Vec<MeshLevels> = bucket_meshes
            .iter()
            .map(|mesh| MeshLevels {
                first_level: *mesh,
                ..MeshLevels::FLAT
            })
            .collect();
        let mut uploads = UploadBatch::new(device, queue, "draw gen test");
        let pipelines = DrawGenPipelines::new(device, mode == DrawMode::Occlusion, &mut || {})
            .expect("the null backend builds the pipelines");
        let draws = DrawGen::new(
            device,
            &mut uploads,
            &pipelines,
            &DrawGenDesc {
                label: Some("draw gen test"),
                instances: &instances,
                mesh_table,
                bucket_meshes: &bucket_meshes,
                bucket_modes: &zeroes,
                bucket_clusters: &zeroes,
                bucket_cluster_bases: &zeroes,
                mesh_levels: &mesh_levels,
                level_groups: &[],
                level_meshes: &bucket_meshes,
                instance_capacity: capacity,
                hidden_view: 0,
                mode,
                task_lanes: 0,
            },
        )
        .expect("the null backend builds a generator");
        uploads.submit().expect("the hysteresis state fills");
        // The generator holds the only reference now, so its own `destroy`
        // releases the set.
        DrawGenPipelines::release(pipelines, device);
        draws
    }

    /// **The runs buffer costs two words per bucket per draw region — its run
    /// start and its task chunks' start — and one for the bucket's mesh, not a
    /// capacity per bucket.**
    ///
    /// Two generators of one capacity and very different bucket counts, and the
    /// size the device was actually asked for — read off the allocation rather
    /// than off [`DrawGen::runs_size`], which a build that sized the buffer some
    /// other way would still answer correctly. When each bucket reserved its own
    /// run this difference was `capacity` words a bucket, so the second
    /// generator's buffer was sixty-four times the first's.
    #[test]
    fn the_runs_buffer_grows_by_a_word_per_bucket() {
        const CAPACITY: u32 = 1000;
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let few = generator(device, queue, CAPACITY, 1);
        let many = generator(device, queue, CAPACITY, 64);
        let size = |draws: &DrawGen| {
            recorder
                .buffer_size(draws.runs(0))
                .expect("the runs buffer is live")
        };

        let regions = u64::from(draw_gen::DRAW_REGIONS);
        assert_eq!(
            size(&many) - size(&few),
            u64::from(many.bucket_count() - few.bucket_count()) * (2 * regions + 1) * 4,
            "sixty-three more buckets cost sixty-three more words of run start and of chunk \
             start a region, and of mesh, and nothing else"
        );
        assert_eq!(
            size(&few),
            (3 * u64::from(CAPACITY) + regions + 1 + 2 * regions) * 4,
            "one bucket's generator holds the survivors, their routes, one capacity of runs, \
             one start per region, its mesh, and its chunk start and the region's end per region"
        );
        for draws in [&few, &many] {
            assert_eq!(
                draws.runs_size(),
                size(draws),
                "and the accessor a reader sizes a copy by is the size that was allocated"
            );
        }

        few.destroy(device);
        many.destroy(device);
        recorder.assert_valid();
    }

    /// **Every start word is past the runs and inside the buffer**, and bucket
    /// zero's run opens the run region.
    ///
    /// The words a constant block names are fixed at build and read by the
    /// geometry stages every frame, so two buckets sharing one would draw one
    /// bucket's run twice, and a word past the end is a read of nothing. The
    /// last region's chunk end, behind every start, mesh and chunk start, is
    /// the buffer's last.
    #[test]
    fn every_bucket_start_is_a_word_of_its_own_behind_the_runs() {
        const CAPACITY: u32 = 100;
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let draws = generator(device, queue, CAPACITY, 5);

        assert_eq!(
            draws.runs_at(),
            2 * CAPACITY,
            "past the survivors and their routes"
        );
        let starts: Vec<u32> = (0..draws.bucket_count())
            .map(|bucket| draws.bucket_start_word(bucket))
            .collect();
        assert_eq!(
            starts,
            (0..5)
                .map(|bucket| 3 * CAPACITY + bucket)
                .collect::<Vec<_>>(),
            "one word per bucket, in bucket order, behind one capacity of runs"
        );
        assert_eq!(
            draws.region_start_word(1, 0),
            starts[starts.len() - 1] + 1,
            "region 1's starts directly behind region 0's"
        );
        assert_eq!(
            draws.bucket_mesh_word(0),
            draws.region_start_word(draw_gen::DRAW_REGIONS - 1, draws.bucket_count() - 1) + 1,
            "the buckets' meshes directly behind the last region's starts"
        );
        assert_eq!(
            draws.chunk_start_word(0, 0),
            draws.bucket_mesh_word(draws.bucket_count() - 1) + 1,
            "the chunk starts directly behind the last bucket's mesh"
        );
        assert_eq!(
            draws.chunk_start_word(1, 0),
            draws.chunk_start_word(0, draws.bucket_count()) + 1,
            "each region's chunk starts, its end word included, directly behind the one before"
        );
        assert_eq!(
            u64::from(draws.chunk_start_word(draw_gen::DRAW_REGIONS - 1, draws.bucket_count()) + 1)
                * 4,
            draws.runs_size(),
            "and the last region's chunk end is the buffer's last word"
        );

        draws.destroy(device);
        recorder.assert_valid();
    }

    /// **The scene that ran a 2 GiB device out of memory**, through the layout
    /// each bucket used to reserve and through the one it has now.
    ///
    /// 17219 instances and 938 buckets are the measured `ew` scene
    /// `docs/backlog/rendering-occlusion-cull-gaps.md` records; the numbers
    /// here are its
    /// byte sizes, asserted rather than written into a comment, so the module
    /// docs' claim moves with the formula.
    #[test]
    fn the_measured_scene_pays_a_word_per_bucket_rather_than_a_capacity() {
        const CAPACITY: u32 = 17219;
        const BUCKETS: u32 = 938;
        let per_bucket_runs = u64::from(CAPACITY) * (1 + u64::from(BUCKETS)) * 4;
        let shared_runs = u64::from(
            draw_gen::runs_words(CAPACITY, BUCKETS, false).expect("the scene's layout addresses"),
        ) * 4;
        assert_eq!(
            per_bucket_runs, 64_674_564,
            "61.7 MiB a buffer, as measured"
        );
        assert_eq!(
            shared_runs, 262_936,
            "256.8 KiB a buffer, with a run start and a chunk start per bucket for every draw \
             region, a chunk end per region, and a mesh word per bucket"
        );
    }

    /// **What the draw regions cost one frame in flight**, per generator and per
    /// renderer, in the measured scene of
    /// [`the_measured_scene_pays_a_word_per_bucket_rather_than_a_capacity`] —
    /// read off the allocations the device was asked for, so the figures a
    /// report quotes are these assertions' and not arithmetic beside them.
    ///
    /// A renderer holds a camera generator built for [`DrawMode::Occlusion`],
    /// [`crate::shadow::CASCADES`] built for [`DrawMode::Plain`] and
    /// [`crate::shadow::LIGHT_SLOTS`] built for [`DrawMode::Faces`] — the point
    /// light's face culls, whose face runs are most of the cost.
    #[test]
    fn the_regions_cost_what_their_layout_says_in_the_measured_scene() {
        const CAPACITY: u32 = 17219;
        const BUCKETS: u32 = 938;
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let size = |buffer| recorder.buffer_size(buffer).expect("live");
        let per_frame = |mode| {
            let draws = generator_in(device, queue, CAPACITY, BUCKETS, mode);
            let bytes = size(draws.runs(0)) + size(draws.args(0)) + size(draws.counts(0));
            draws.destroy(device);
            bytes
        };
        let [plain, occlusion, faces] =
            [DrawMode::Plain, DrawMode::Occlusion, DrawMode::Faces].map(per_frame);
        assert_eq!(
            plain, 296_776,
            "runs, one region of arguments and one of counts, and its flat dispatches"
        );
        assert_eq!(
            occlusion, 364_456,
            "three regions of arguments, counts and flat dispatches"
        );
        assert_eq!(
            faces, 913_076,
            "seven regions and six capacities of face runs"
        );
        // What a generator cost before there were regions: the runs with one
        // start per bucket, one argument structure and one count region.
        let before = (3 * u64::from(CAPACITY) + u64::from(BUCKETS)) * 4
            + u64::from(BUCKETS) * (draw_gen::DRAW_INDEXED_ARGS_BYTES as u64 + 16);
        assert_eq!(before, 244_148);
        let cascades = crate::shadow::CASCADES as u64;
        let slots = crate::shadow::LIGHT_SLOTS as u64;
        let renderer_before = before * (1 + cascades + slots);
        let renderer_after = occlusion + plain * cascades + faces * slots;
        assert_eq!(renderer_before, 1_709_036);
        assert_eq!(
            renderer_after, 4_610_312,
            "4.40 MiB a frame in flight, against 1.63 MiB before"
        );
        recorder.assert_valid();
    }

    /// Every creation failing in turn leaves nothing behind, for the shared
    /// pipeline set and for a generator built against it.
    #[test]
    fn a_build_failing_at_any_creation_leaks_nothing() {
        let (recorder, device, queue) = open();
        let device = device.as_ref();

        let before = recorder.total_live_objects();
        let mut failed = 0;
        for creates in 0.. {
            recorder.fail_create_after(creates);
            match DrawGenPipelines::new(device, true, &mut || {}) {
                Err(error) => {
                    assert!(
                        !recorder.create_failure_pending(),
                        "the pipeline set failed before reaching creation {creates}: {error}"
                    );
                    assert!(
                        matches!(error, HalError::OutOfDeviceMemory),
                        "the pipeline set did not propagate the injected failure at creation \
                         {creates}: {error}"
                    );
                    assert_eq!(
                        recorder.total_live_objects(),
                        before,
                        "the pipeline set leaked when creation {creates} failed"
                    );
                    failed += 1;
                }
                Ok(pipelines) => {
                    assert!(
                        recorder.create_failure_pending(),
                        "the pipeline set succeeded through its injected failure at creation \
                         {creates}"
                    );
                    recorder.cancel_create_failure();
                    DrawGenPipelines::release(pipelines, device);
                    assert_eq!(
                        recorder.total_live_objects(),
                        before,
                        "the pipeline set leaked on the success path"
                    );
                    break;
                }
            }
        }
        assert!(
            failed > 0,
            "the pipeline set created nothing, so this checked nothing"
        );

        let storage = |label: &str, size: u64| {
            device
                .create_buffer(&BufferDesc {
                    label: Some(label),
                    size,
                    usage: BufferUsage::STORAGE,
                    memory: MemoryLocation::HostUpload,
                })
                .expect("a storage buffer")
        };
        let instances = [storage("instances", 4)];
        let mesh_table = storage("mesh table", 4);
        let bucket_meshes = vec![0u32];
        let zeroes = vec![0u32];
        let mesh_levels = vec![MeshLevels {
            first_level: 0,
            ..MeshLevels::FLAT
        }];
        let pipelines = DrawGenPipelines::new(device, false, &mut || {})
            .expect("the null backend builds the pipelines");
        let desc = DrawGenDesc {
            label: Some("draw gen test"),
            instances: &instances,
            mesh_table,
            bucket_meshes: &bucket_meshes,
            bucket_modes: &zeroes,
            bucket_clusters: &zeroes,
            bucket_cluster_bases: &zeroes,
            mesh_levels: &mesh_levels,
            level_groups: &[],
            level_meshes: &bucket_meshes,
            instance_capacity: 8,
            hidden_view: 0,
            mode: DrawMode::Plain,
            task_lanes: 0,
        };
        let before = recorder.total_live_objects();
        let mut failed = 0;
        for creates in 0.. {
            let mut uploads = UploadBatch::new(device, queue, "draw gen test");
            recorder.fail_create_after(creates);
            match DrawGen::new(device, &mut uploads, &pipelines, &desc) {
                Err(error) => {
                    assert!(
                        !recorder.create_failure_pending(),
                        "the generator failed before reaching creation {creates}: {error}"
                    );
                    assert!(
                        matches!(error, HalError::OutOfDeviceMemory),
                        "the generator did not propagate the injected failure at creation \
                         {creates}: {error}"
                    );
                    drop(uploads);
                    assert_eq!(
                        recorder.total_live_objects(),
                        before,
                        "the generator leaked when creation {creates} failed"
                    );
                    failed += 1;
                }
                Ok(draws) => {
                    assert!(
                        recorder.create_failure_pending(),
                        "the generator succeeded through its injected failure at creation \
                         {creates}"
                    );
                    recorder.cancel_create_failure();
                    uploads.submit().expect("the hysteresis state fills");
                    draws.destroy(device);
                    assert_eq!(
                        recorder.total_live_objects(),
                        before,
                        "the generator leaked on the success path"
                    );
                    break;
                }
            }
        }
        assert!(
            failed > 0,
            "the generator created nothing, so this checked nothing"
        );
        DrawGenPipelines::release(pipelines, device);
        device.destroy_buffer(mesh_table);
        device.destroy_buffer(instances[0]);
        assert_eq!(recorder.total_live_objects(), 0);
        recorder.assert_valid();
    }
}
