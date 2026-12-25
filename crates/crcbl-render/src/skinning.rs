//! The skinning prepass: joint palettes and bind-pose vertices in, skinned
//! vertices written back into a transient region of the same vertex pool.
//!
//! ```text
//!  MeshPool ──reserve_vertices ×2──▶ SkinnedRegion { prev, current }
//!
//!  begin_frame ──▶ palettes[frame]      (one buffer, every range end to end)
//!              ──▶ bindings[frame]      (one buffer, every range end to end,
//!                                         rewritten only when they change)
//!              ──▶ params[frame][slot]  (one uniform block per range)
//!
//!  add_pass ──── compute "skinning"  vertex pool ──▶ vertex pool
//!                                         │ graph barrier
//!                    the caller's mesh pass ◀┘  ShaderRead
//! ```
//!
//! GPU skinning as the rules in `docs/simulation.md` (_What the deleted
//! 17-animation plan left behind_) set it out, and the host side of
//! `crates/crcbl-shaders/shaders/skinning.slang`. The kernel is that file's;
//! everything here is what it cannot do for itself — allocate the region it
//! writes into, upload the palette it blends onto, and refuse the inputs it has
//! no way to reject.
//!
//! # What the pass writes is what the vertex stage pulls
//!
//! The one sentence the whole design hangs off, and the shader's header carries
//! it in full: a skinned draw is an ordinary draw whose base vertex names the
//! region this pass filled. That is why [`SkinnedRegion`] is a range of
//! [`crate::mesh_pool`]'s pool rather than a buffer of its own.
//!
//! Where the base comes from is **one branch, in the raster stages**: an
//! instance carrying
//! [`GpuInstance::BASE_VERTEX_OVERRIDE`](crcbl_shaders::mesh::GpuInstance::BASE_VERTEX_OVERRIDE)
//! takes it from its own record instead of from the mesh entry the draw
//! resolved. A skinned instance still names its **source** mesh for bucket
//! scattering and level selection. Cluster culling keeps every selected cluster
//! of a deforming instance, because the source spheres and normal cones no
//! longer describe the vertices that the skinning pass writes. Instance culling
//! keeps the whole instance too, unless its record carries a box of its own —
//! [`SkinnedInstanceDesc::bounds`](crate::SkinnedInstanceDesc::bounds) — which
//! the culls then test in place of the source mesh's. The renderer drops this
//! pass's dispatch for a region whose every object such a box puts out of
//! everything the frame draws — see
//! [`ForwardRenderer::set_skinning_culls`](crate::ForwardRenderer::set_skinning_culls).
//!
//! # The region is double-buffered, and the motion-vector pass reads the other half
//!
//! The animation plan's 2026-07-27 correction: "TAA motion vectors for
//! skinned meshes need previous-frame skinned **positions**, not just a previous
//! transform… the skinned-output pool region is double-buffered (prev/current
//! ping-pong) from day one — a pool-layout decision that is nearly free now and
//! a skinning-pipeline rewrite later."
//!
//! So [`SkinnedRegion`] reserves **two** runs and [`Skinning::begin_frame`]
//! alternates which one a frame writes. **What reads the other one is the
//! motion-vector pass**:
//! [`ForwardRenderer::point_skinned_instances`](crate::forward::ForwardRenderer)
//! writes its base into
//! [`GpuInstance::previous_base_vertex`](crcbl_shaders::mesh::GpuInstance::previous_base_vertex)
//! every frame, beside the current half's, and `mesh.slang`'s vertex stage and
//! `mesh_cluster.slang`'s `emit_cluster` take a fragment's previous clip
//! position from the vertex there. Subtracting the *current* deformed vertex
//! instead — which is what a record with no previous base leaves them doing —
//! gives a swinging limb the motion of the body it hangs off.
//!
//! The correction was followed ahead of that reader, and the alternative it
//! avoided was shipping a pass whose output has one home and then re-pointing
//! every bind group, every barrier and every draw that names it.
//!
//! # One dispatch per range, one bind group per range
//!
//! [`crcbl_shaders::skinning::Params`] describes exactly one contiguous run of
//! vertices, so a frame with three animated characters is three dispatches. Each
//! needs its own uniform block, so [`Skinning`] holds one params buffer and one
//! bind group per (frame, range) slot and [`SkinningDesc::ranges`] is how many
//! of those exist. The palette buffer, the skin-binding buffer and the vertex
//! pool are shared by all of them, and a range names its own start in each.
//!
//! The GPU-driven form — one dispatch over a table of ranges — is what §3.3's
//! other passes look like and is deliberately not here. It needs a range table
//! the shader can index, which is a second layout to pin against `slangc`, and
//! the kernel as committed reads one block.
//!
//! # Where a bad joint index is refused
//!
//! In [`Skinning::begin_frame`], by name, before anything is uploaded. The
//! shader clamps every index against the palette length, so a malformed asset
//! draws wrongly rather than reading past a storage buffer — but a clamp is a
//! containment, not a diagnosis, and `docs/backlog/skinning-prepass-gaps.md`
//! records that `crcbl-scene` cannot do better because a glTF primitive does
//! not know its skin at import time. This call does: it is handed the palette
//! and the bindings together, and it is the last place either is a Rust value.
//! See [`SkinningError::JointOutOfRange`].
//!
//! Every joint is checked when the bindings change. A frame handing over the
//! same bindings as the one before tests each range's palette length against
//! the highest joint that range was found to name, which refuses exactly what
//! the full scan would — and the scan then runs to name the vertex.
//!
//! # The oracle
//!
//! [`skin_vertex`] is this module's [`crate::cull::visible_instances`]: ordinary
//! Rust that computes what `computeMain` computes, so a test that reads the
//! pool back has something to compare against. Nothing in a frame calls it, and
//! that is the point of an oracle.
//!
//! **Nothing in this workspace executes the kernel yet.** `crcbl-render` depends
//! on `crcbl-hal` and no backend, so its own tests run against the null backend,
//! which records a dispatch and never runs one. The readback that proves the
//! kernel belongs beside the cull one in `crates/crcbl-vk/tests/vk_e2e/`, which
//! is where `crcbl_render::cull`'s oracle is already used that way.

mod cpu;

pub use cpu::{blend, normal_basis, skin_vertex};

use crcbl_hal::{
    BindGroupDesc, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutHandle, BufferDesc,
    BufferHandle, BufferUsage, ComputePipelineHandle, Device, HalError, MemoryLocation,
    PipelineLayoutDesc, PipelineLayoutHandle, ResourceState, ShaderStages,
    check_portable_storage_buffers,
};
use crcbl_shaders::skinning::{
    JOINT_STRIDE, PARAMS_BYTES, Params, SKIN_BINDING_STRIDE, SkinBinding, WORKGROUP_SIZE,
};
use glam::Mat4;

use crate::draw_gen::{UINT_STRIDE, bound, compute_pipeline, storage, uniform};
use crate::graph::{BufferId, ImportedBuffer, RenderGraph};
use crate::mesh_pool::{MeshHandle, MeshPool, MeshPoolError};

/// A skinned mesh's transient region of the vertex pool: two runs of the same
/// length, one written per frame and one holding the frame before it.
///
/// Reserved with [`SkinnedRegion::reserve`] and given back with
/// [`SkinnedRegion::release`]. Neither [`Clone`] nor [`Copy`], because a copy
/// is a second thing that would try to release the same two runs.
///
/// See the [module docs](self) for what each of the two runs is for.
#[derive(Debug)]
pub struct SkinnedRegion {
    /// The two runs' first vertices, indexed by a frame's parity.
    bases: [u32; 2],
    vertex_count: u32,
}

impl SkinnedRegion {
    /// Reserves both halves from `pool`.
    ///
    /// Two separate reservations rather than one run of `2 * vertex_count`: a
    /// fragmented pool can hold two halves where it has no single block for the
    /// pair, and nothing here needs the two to be adjacent.
    ///
    /// # Errors
    ///
    /// Whatever [`MeshPool::reserve_vertices`] refuses. A failure on the second
    /// half gives the first one back before it returns, so a refused
    /// reservation leaks no pool space.
    pub fn reserve(pool: &mut MeshPool, vertex_count: u32) -> Result<Self, MeshPoolError> {
        let first = pool.reserve_vertices(vertex_count)?;
        let second = match pool.reserve_vertices(vertex_count) {
            Ok(second) => second,
            Err(error) => {
                pool.release_vertices(first, vertex_count);
                return Err(error);
            }
        };
        Ok(Self {
            bases: [first, second],
            vertex_count,
        })
    }

    /// Gives both halves back to `pool`.
    ///
    /// The device must not be reading either of them: this is pool bookkeeping
    /// and records no barrier, exactly like [`MeshPool::free`].
    pub fn release(self, pool: &mut MeshPool) {
        for base in self.bases {
            pool.release_vertices(base, self.vertex_count);
        }
    }

    /// Vertices in each half, which is also the skinned mesh's vertex count.
    #[must_use]
    pub const fn vertex_count(&self) -> u32 {
        self.vertex_count
    }

    /// The half a frame of this parity writes — the run a draw of this mesh
    /// takes its base vertex from.
    ///
    /// `parity` is [`Skinning::parity`], the alternating bit of the frame most
    /// recently begun.
    #[must_use]
    pub const fn base(&self, parity: u32) -> u32 {
        self.bases[(parity & 1) as usize]
    }

    /// The other half: what the frame before this one skinned.
    ///
    /// **The half a motion vector is subtracted against** — see the
    /// [module docs](self).
    /// [`ForwardRenderer::point_skinned_instances`](crate::forward::ForwardRenderer)
    /// puts this number in every skinned instance's
    /// [`GpuInstance::previous_base_vertex`](crcbl_shaders::mesh::GpuInstance::previous_base_vertex),
    /// off its own copy of the two bases rather than through this call, because
    /// a placed object keeps the pair and not the region; this is where that
    /// indexing is defined and what a test compares against.
    #[must_use]
    pub const fn previous_base(&self, parity: u32) -> u32 {
        self.bases[((parity ^ 1) & 1) as usize]
    }

    /// Both halves' first vertices, in parity order: what tells two live
    /// regions apart, since the pool hands a run out again only once the
    /// region holding it has been released.
    #[must_use]
    pub(crate) const fn halves(&self) -> [u32; 2] {
        self.bases
    }
}

/// A resident mesh a draw can be pointed at the skinned output of: a
/// [`SkinnedRegion`], the mesh it was deformed from, and that mesh's own first
/// vertex.
///
/// ```text
///  source mesh ─┬─ region half 0   drawn on even frames
///               └─ region half 1   drawn on odd frames
/// ```
///
/// # The parity rides on the instance, not on the mesh table
///
/// [`SkinnedRegion::base`] alternates every frame, and an instance drawn out of
/// a region carries that base itself — see
/// [`GpuInstance::base_vertex`](crcbl_shaders::mesh::GpuInstance::base_vertex),
/// which the raster stages read in place of the mesh entry's when
/// [`GpuInstance::BASE_VERTEX_OVERRIDE`](crcbl_shaders::mesh::GpuInstance::BASE_VERTEX_OVERRIDE)
/// is set. So a frame's ping-pong is a write to the instance array, which
/// [`crate::instance_pool`] rings, and **no mesh-table entry is rewritten
/// between frames** — the property [`crate::mesh_pool`]'s module docs rest that
/// table's lack of a ring on.
///
/// [`mesh_id`](Self::mesh_id) is therefore the **source** mesh's id, one entry
/// and not two: the bucket `draw_gen.slang` scatters the instance into and the
/// level tables it indexes still belong to the source mesh. Culling must not
/// reject the deformed vertices using that mesh's undeformed bounds.
///
/// # It does not own the mesh
///
/// `source`'s vertices, indices and table entry are still the pool's. Freeing
/// that mesh while one of these is live leaves an instance naming an entry that
/// reads as the empty range, which draws nothing.
#[derive(Debug)]
pub struct SkinnedMesh {
    region: SkinnedRegion,
    /// The source mesh's table id: what
    /// [`GpuInstance::mesh`](crcbl_shaders::mesh::GpuInstance::mesh) holds for
    /// every instance drawn out of this region, under either parity.
    mesh: u32,
    /// The bind pose's first vertex — what [`SkinRange::input_base`] wants, kept
    /// here so the one call that needs it cannot be handed the skinned base by
    /// mistake.
    input_base: u32,
}

impl SkinnedMesh {
    /// Reserves a region as long as `source`'s vertex run.
    ///
    /// Nothing writes the region: it holds whatever its allocation came with
    /// until a [`Skinning`] dispatch fills it, exactly as
    /// [`MeshPool::reserve_vertices`] says. A draw out of it before that has
    /// happened is a draw of undefined vertices, which is what
    /// [`crate::forward::ForwardRenderer::add_skinned_passes`] exists to make
    /// impossible to record.
    ///
    /// # Errors
    ///
    /// [`MeshPoolError::NotResident`] if `source` is not a resident mesh of this
    /// pool, and whatever [`SkinnedRegion::reserve`] refuses — a pool with no
    /// room for both halves. **A failure gives back everything the earlier steps
    /// took**, so a refused reservation leaks no pool space.
    pub fn reserve(pool: &mut MeshPool, source: MeshHandle) -> Result<Self, MeshPoolError> {
        let range = pool
            .mesh(source)
            .ok_or(MeshPoolError::NotResident { handle: source })?;
        let vertex_count = pool
            .vertex_count(source)
            .ok_or(MeshPoolError::NotResident { handle: source })?;
        let region = SkinnedRegion::reserve(pool, vertex_count)?;
        Ok(Self {
            region,
            mesh: source.index(),
            input_base: range.base_vertex,
        })
    }

    /// Gives the region back.
    ///
    /// The device must not be reading either half: this records no barrier, on
    /// [`SkinnedRegion::release`]'s terms. It takes no table entry back, because
    /// it never took one — the source mesh's entry is the pool's and outlives
    /// this.
    pub fn release(self, pool: &mut MeshPool) {
        self.region.release(pool);
    }

    /// The region the dispatch writes and the draws read.
    #[must_use]
    pub const fn region(&self) -> &SkinnedRegion {
        &self.region
    }

    /// Vertices in each half, which is the bind pose's vertex count.
    #[must_use]
    pub const fn vertex_count(&self) -> u32 {
        self.region.vertex_count()
    }

    /// The bind pose's first vertex: [`SkinRange::input_base`].
    #[must_use]
    pub const fn input_base(&self) -> u32 {
        self.input_base
    }

    /// The mesh-table id an instance drawn out of this region carries — what
    /// [`GpuInstance::mesh`](crcbl_shaders::mesh::GpuInstance::mesh) holds.
    ///
    /// The **source** mesh's, and the same under either parity: what changes
    /// per frame is
    /// [`GpuInstance::base_vertex`](crcbl_shaders::mesh::GpuInstance::base_vertex),
    /// which [`SkinnedRegion::base`] answers for.
    #[must_use]
    pub const fn mesh_id(&self) -> u32 {
        self.mesh
    }

    /// This mesh's [`SkinRange`] for one frame, given the palette and the
    /// bindings.
    ///
    /// The only way to build one where `input_base` and `region` can disagree
    /// about which mesh they belong to, which is the mistake that would skin one
    /// primitive's vertices into another's region.
    #[must_use]
    pub const fn skin_range<'a>(
        &'a self,
        palette: &'a [Mat4],
        bindings: &'a [SkinBinding],
    ) -> SkinRange<'a> {
        SkinRange {
            input_base: self.input_base,
            region: &self.region,
            palette,
            bindings,
        }
    }
}

/// What a [`Skinning`] refuses to do.
#[derive(Debug, crcbl_error::Error)]
pub enum SkinningError {
    /// A skin binding names a joint the range's palette has not got.
    ///
    /// **The check `crcbl-scene` could not make.** A glTF primitive's
    /// `JOINTS_0` is validated at import against the attribute lengths and
    /// against nothing else, because a primitive does not know which skin will
    /// be applied to it; this call is handed the palette and the bindings
    /// together and can say. The shader clamps such an index rather than
    /// reading past the palette, so the containment is real either way — but a
    /// clamped index is a mesh that deforms wrongly with nothing to look at,
    /// and this names the vertex.
    #[error(
        "range {range}'s vertex {vertex} is bound to joint {joint} in slot {slot}, and its \
         palette holds {palette} — the shader would clamp it and the mesh would deform wrongly"
    )]
    JointOutOfRange {
        /// Which of the frame's ranges, in the order they were handed over.
        range: usize,
        /// The vertex within that range.
        vertex: usize,
        /// Which of the four joint slots of that vertex.
        slot: usize,
        /// The index it named.
        joint: u32,
        /// Matrices the range's palette actually holds.
        palette: usize,
    },
    /// A range's palette is empty.
    ///
    /// Refused here rather than left to
    /// [`Params::to_bytes`](crcbl_shaders::skinning::Params::to_bytes), which
    /// panics: the shader clamps against `joint_count - 1`, so an empty palette
    /// is every index in the buffer.
    #[error("range {range} has an empty joint palette, which the shader's index clamp would wrap")]
    EmptyPalette {
        /// Which of the frame's ranges.
        range: usize,
    },
    /// A range's skin bindings are not one per vertex of its region.
    ///
    /// They are parallel arrays — binding `i` describes bind-pose vertex `i` —
    /// so a short list would leave the tail of the mesh reading another range's
    /// bindings, and a long one is a caller that has the wrong region.
    #[error(
        "range {range} covers {vertices} vertices and was given {bindings} skin bindings; they \
         are parallel runs and must be the same length"
    )]
    BindingCountMismatch {
        /// Which of the frame's ranges.
        range: usize,
        /// Vertices in the range's region.
        vertices: u32,
        /// Bindings offered.
        bindings: usize,
    },
    /// More ranges, palette matrices or skin bindings than this pass was built
    /// for.
    ///
    /// Refused rather than truncated, for [`crate::light_grid`]'s reason: a
    /// character silently missing from the frame is what the capacity exists to
    /// prevent, and nothing downstream would report it.
    #[error(
        "this skinning pass holds {capacity} {what} and the frame asked for {asked}; raise \
         the renderer's skinning capacity rather than dropping a character, which no counter \
         would report"
    )]
    OverCapacity {
        /// `"ranges"`, `"palette matrices"` or `"skin bindings"`.
        what: &'static str,
        /// What the pass was built with.
        capacity: u32,
        /// What the frame needed.
        asked: u64,
    },
    /// Anything the seam refused.
    #[error(transparent)]
    Hal(#[from] HalError),
}

/// How large a [`Skinning`] is, and what it writes into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkinningDesc<'a> {
    /// Debug name; every buffer, group and pipeline is named after it.
    pub label: Option<&'a str>,
    /// How many frames in flight, and so how long every ring here is.
    pub frames: usize,
    /// Skinned ranges one frame can dispatch — one animated primitive each.
    ///
    /// A params buffer and a bind group exist per (frame, range), so this is a
    /// capacity rather than a hint.
    pub ranges: u32,
    /// Palette matrices the joint buffer holds, summed across every range of
    /// one frame.
    pub joints: u32,
    /// Skin bindings the binding buffer holds, likewise — which is the total
    /// **skinned** vertex count, not the vertex pool's capacity. See
    /// [`Params::binding_base`](crcbl_shaders::skinning::Params::binding_base).
    pub bindings: u32,
    /// The vertex pool this pass reads the bind pose from and writes the
    /// skinned vertices into: [`MeshPool::vertex_buffer`].
    ///
    /// One binding, read at one base and written at another — WebGPU forbids
    /// the same range appearing as a writable storage buffer and as anything
    /// else in one usage scope, so the two-view spelling is a
    /// `createBindGroup` failure in the browser rather than a matter of taste.
    pub vertices: BufferHandle,
    /// Where that pool's **attribute** region begins, in words:
    /// [`MeshPool::attribute_base`].
    ///
    /// The dispatch reads and writes both streams, and the boundary is the
    /// pool's capacity — which is why it arrives here rather than being derived:
    /// see `crcbl_shaders::skinning::Params::attribute_base`, the block lane it
    /// ends up in.
    ///
    /// [`MeshPool::attribute_base`]: crate::MeshPool::attribute_base
    pub attribute_base: u32,
}

/// One range the caller asks to be skinned this frame: one animated
/// primitive's bind pose, its region, its palette and its per-vertex bindings.
#[derive(Clone, Copy, Debug)]
pub struct SkinRange<'a> {
    /// First vertex of the **bind-pose** run in the pool —
    /// [`MeshRange::base_vertex`](crate::mesh_pool::MeshRange::base_vertex).
    pub input_base: u32,
    /// Where the skinned vertices go. Its
    /// [`vertex_count`](SkinnedRegion::vertex_count) is the dispatch's extent.
    pub region: &'a SkinnedRegion,
    /// This instance's joint palette — what
    /// [`crcbl_anim::Palette::matrices`] hands out: each joint's global
    /// transform times its inverse bind matrix, with the skinned node's own
    /// transform deliberately absent.
    ///
    /// [`crcbl_anim::Palette::matrices`]: https://docs.rs/crcbl-anim
    pub palette: &'a [Mat4],
    /// One entry per vertex of the bind-pose run, in the same order.
    pub bindings: &'a [SkinBinding],
}

/// The palette buffer, the skin-binding buffer, the per-range uniform blocks
/// and the compute pass over them.
#[derive(Debug)]
pub struct Skinning {
    /// `[frame]` — every range's palette, end to end.
    palettes: Vec<BufferHandle>,
    /// `[frame]` — every range's skin bindings, end to end.
    bindings: Vec<BufferHandle>,
    /// `[frame][range]` — one uniform block each.
    params: Vec<Vec<BufferHandle>>,
    /// `[frame][range]`, in the same order.
    groups: Vec<Vec<BindGroupHandle>>,
    /// `[frame]` — each range [`Skinning::begin_frame`] was last handed for
    /// that slot, in range order: its group count and the region it writes.
    active: Vec<Vec<Planned>>,
    layout: BindGroupLayoutHandle,
    pipeline_layout: PipelineLayoutHandle,
    pipeline: ComputePipelineHandle,
    vertices: BufferHandle,
    /// [`SkinningDesc::attribute_base`], carried into every block this pass
    /// writes.
    attribute_base: u32,
    range_capacity: u32,
    joint_capacity: u32,
    binding_capacity: u32,
    /// Frames [`Skinning::begin_frame`] has accepted. Its low bit is the
    /// ping-pong.
    frames_begun: u64,
    /// The skin bindings most recently passed validation, end to end, and what
    /// each range of them was checked to name — see [`Bindings`]. Kept even if
    /// a device write later fails that frame: they were valid, and the slots'
    /// generations say which of them still need writing.
    latest: Bindings,
    /// `[frame]` — the [`Bindings::generation`] that slot's binding buffer
    /// holds, or [`None`] for one it is not known to hold.
    uploaded: Vec<Option<u64>>,
}

/// One range of a slot's plan: what [`Skinning::add_pass`] dispatches for it.
#[derive(Clone, Copy, Debug)]
struct Planned {
    /// Workgroups the dispatch covers.
    groups: u32,
    /// The region it writes, as [`SkinnedRegion::halves`] names it.
    region: [u32; 2],
}

/// The skin bindings a [`Skinning`] last accepted, kept so a frame handing over
/// the same ones again is neither re-checked nor re-uploaded.
///
/// Bindings are a mesh's own vertex data and do not move from one frame to the
/// next, where the palette does. Comparing against this copy is one read of
/// each; what it saves is the joint scan, the serialisation and the write into
/// host-visible memory, every frame.
#[derive(Debug, Default)]
struct Bindings {
    /// Every range's bindings, end to end, in the order they were handed over.
    all: Vec<SkinBinding>,
    /// Per range: how many of `all` it covers, and the highest joint index any
    /// slot of them names — what [`SkinningError::JointOutOfRange`] tests a
    /// palette against, so an unchanged range is checked in one comparison.
    ranges: Vec<(usize, u32)>,
    /// Bumped whenever `all` changes; a slot whose
    /// [`Skinning::uploaded`] entry differs is re-uploaded.
    generation: u64,
}

impl Bindings {
    /// Whether `ranges` hand over exactly these bindings, range for range.
    fn matches(&self, ranges: &[SkinRange<'_>]) -> bool {
        if self.ranges.len() != ranges.len() {
            return false;
        }
        let mut at = 0;
        for (range, &(len, _)) in ranges.iter().zip(&self.ranges) {
            if range.bindings.len() != len || !same_bits(range.bindings, &self.all[at..at + len]) {
                return false;
            }
            at += len;
        }
        true
    }
}

/// Whether two binding runs are the same **bits**, which is what the buffer
/// holds — `f32`'s `==` calls `-0.0` and `0.0` equal and a `NaN` unequal to
/// itself, which would skip an upload that changes the buffer and repeat one
/// that does not.
fn same_bits(a: &[SkinBinding], b: &[SkinBinding]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.joints == b.joints && a.weights.map(f32::to_bits) == b.weights.map(f32::to_bits)
        })
}

/// The highest joint index any slot of `range`'s bindings names, or the first
/// one past its palette, refused by name.
///
/// **The check the shader cannot make and `crcbl-scene` could not make
/// either** — see [`SkinningError::JointOutOfRange`]. Every slot of every
/// vertex, including the ones carrying zero weight: the shader reads all four
/// matrices before it scales any of them, so a weightless slot naming a joint
/// past the palette is the same clamped read as a weighted one.
fn highest_joint(index: usize, range: &SkinRange<'_>) -> Result<u32, SkinningError> {
    let mut highest = 0;
    for (vertex, binding) in range.bindings.iter().enumerate() {
        for (slot, joint) in binding.joints.iter().enumerate() {
            if *joint as usize >= range.palette.len() {
                return Err(SkinningError::JointOutOfRange {
                    range: index,
                    vertex,
                    slot,
                    joint: *joint,
                    palette: range.palette.len(),
                });
            }
            highest = highest.max(*joint);
        }
    }
    Ok(highest)
}

impl Skinning {
    /// Builds every buffer, every bind group and the skinning pipeline.
    ///
    /// # Errors
    ///
    /// [`SkinningError::Hal`] if a resource could not be created, and
    /// [`HalError::InvalidDescriptor`] through it for a descriptor asking for
    /// no frames, no ranges, no joints or no bindings — a buffer of zero bytes
    /// is not a buffer on any backend the engine targets.
    pub fn new(device: &dyn Device, desc: &SkinningDesc<'_>) -> Result<Self, SkinningError> {
        if desc.frames == 0 || desc.ranges == 0 || desc.joints == 0 || desc.bindings == 0 {
            return Err(HalError::InvalidDescriptor(
                "a skinning pass needs at least one frame in flight, one range, one palette \
                 matrix and one skin binding"
                    .to_string(),
            )
            .into());
        }
        let label = desc.label.unwrap_or("skinning");

        let mut rollback = Rollback::default();
        let result = Self::build(device, desc, label, &mut rollback);
        if result.is_err() {
            rollback.run(device);
        }
        result
    }

    fn build(
        device: &dyn Device,
        desc: &SkinningDesc<'_>,
        label: &str,
        rollback: &mut Rollback,
    ) -> Result<Self, SkinningError> {
        // `skinning.slang`'s declaration order, which
        // `crcbl_shaders::skinning`'s bind-group table records and
        // `crcbl_shaders::declaration_order` holds the shader to. The vertex
        // pool is the one writable entry.
        let entries = [
            uniform(0, ShaderStages::COMPUTE, false),
            storage(
                1,
                ShaderStages::COMPUTE,
                true,
                crcbl_shaders::skinning::JOINT_STRIDE as u32,
            ),
            storage(
                2,
                ShaderStages::COMPUTE,
                true,
                crcbl_shaders::skinning::SKIN_BINDING_STRIDE as u32,
            ),
            storage(3, ShaderStages::COMPUTE, false, UINT_STRIDE),
        ];
        let layout_desc = BindGroupLayoutDesc {
            label: Some(label),
            entries: &entries,
        };
        check_portable_storage_buffers(Some(label), &[&layout_desc])?;
        let layout = device.create_bind_group_layout(&layout_desc)?;
        rollback.layouts.push(layout);
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some(label),
            bind_group_layouts: &[layout],
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(pipeline_layout);
        let pipeline = compute_pipeline(
            device,
            label,
            &crcbl_shaders::SKINNING,
            pipeline_layout,
            WORKGROUP_SIZE,
        )?;
        rollback.pipelines.push(pipeline);

        let mut palettes = Vec::with_capacity(desc.frames);
        let mut bindings = Vec::with_capacity(desc.frames);
        let mut params = Vec::with_capacity(desc.frames);
        let mut groups = Vec::with_capacity(desc.frames);
        for frame in 0..desc.frames {
            let mut buffer = |name: &str, size: u64, usage| {
                let handle = device.create_buffer(&BufferDesc {
                    label: Some(&format!("{label} {name} {frame}")),
                    size,
                    usage,
                    // Host-uploaded and bound **read-only**, which is what keeps
                    // them off `crate::draw_gen`'s device-local rule: D3D12
                    // refuses an unordered-access view of an upload heap, not a
                    // shader resource view of one. The one buffer a shader
                    // writes here is the vertex pool, and `crate::mesh_pool`
                    // already makes that device-local.
                    memory: MemoryLocation::HostUpload,
                })?;
                rollback.buffers.push(handle);
                Ok::<_, HalError>(handle)
            };
            let palette = buffer(
                "palette",
                u64::from(desc.joints) * JOINT_STRIDE as u64,
                BufferUsage::STORAGE,
            )?;
            let skin = buffer(
                "bindings",
                u64::from(desc.bindings) * SKIN_BINDING_STRIDE as u64,
                BufferUsage::STORAGE,
            )?;

            let mut frame_params = Vec::with_capacity(desc.ranges as usize);
            let mut frame_groups = Vec::with_capacity(desc.ranges as usize);
            for range in 0..desc.ranges {
                let block = buffer(
                    &format!("params {range}"),
                    PARAMS_BYTES as u64,
                    BufferUsage::UNIFORM,
                )?;
                let group = device.create_bind_group(&BindGroupDesc {
                    label: Some(&format!("{label} {frame} {range}")),
                    layout,
                    entries: &[
                        bound(0, block),
                        bound(1, palette),
                        bound(2, skin),
                        bound(3, desc.vertices),
                    ],
                    // No binding here is an array, so nothing has a runtime
                    // length to declare.
                    variable_count: None,
                })?;
                rollback.groups.push(group);
                frame_params.push(block);
                frame_groups.push(group);
            }

            palettes.push(palette);
            bindings.push(skin);
            params.push(frame_params);
            groups.push(frame_groups);
        }

        Ok(Self {
            palettes,
            bindings,
            params,
            groups,
            active: vec![Vec::new(); desc.frames],
            layout,
            pipeline_layout,
            pipeline,
            vertices: desc.vertices,
            attribute_base: desc.attribute_base,
            range_capacity: desc.ranges,
            joint_capacity: desc.joints,
            binding_capacity: desc.bindings,
            frames_begun: 0,
            latest: Bindings::default(),
            uploaded: vec![None; desc.frames],
        })
    }

    /// Ranges one frame can dispatch.
    #[must_use]
    pub const fn range_capacity(&self) -> u32 {
        self.range_capacity
    }

    /// Palette matrices one frame's joint buffer holds, across every range.
    #[must_use]
    pub const fn joint_capacity(&self) -> u32 {
        self.joint_capacity
    }

    /// Skin bindings one frame's binding buffer holds, across every range.
    #[must_use]
    pub const fn binding_capacity(&self) -> u32 {
        self.binding_capacity
    }

    /// Which half of every [`SkinnedRegion`] the frame most recently begun
    /// writes.
    ///
    /// Zero before the first [`begin_frame`](Self::begin_frame), which names a
    /// half no dispatch has filled — there is nothing to draw yet either way.
    #[must_use]
    pub const fn parity(&self) -> u32 {
        (self.frames_begun % 2) as u32
    }

    /// Validates `ranges`, alternates the ping-pong, and uploads the palette,
    /// one uniform block per range, and the skin bindings **if this slot does
    /// not already hold them**.
    ///
    /// Call once per frame, before [`Skinning::add_pass`], against the frame
    /// slot the instance pool rotated to. A frame with no skinned meshes calls
    /// it with an empty slice, which clears the slot's plan — otherwise the
    /// pass would re-dispatch the ranges of whichever frame last used it.
    ///
    /// # The bindings are uploaded when they change, into every slot
    ///
    /// A mesh's bindings are its own vertex data, so a frame normally hands
    /// over the very ones the frame before it did. This keeps the last
    /// accepted set and compares against it: an unchanged set is neither
    /// re-checked joint by joint nor re-written. A changed one is checked in
    /// full and given a new generation, and each slot's binding buffer is
    /// rewritten the next time that slot begins a frame — once per slot, so
    /// every frame in flight reads the set it was handed, whichever slot it
    /// landed in.
    ///
    /// # Errors
    ///
    /// [`SkinningError::JointOutOfRange`], [`SkinningError::EmptyPalette`],
    /// [`SkinningError::BindingCountMismatch`] and
    /// [`SkinningError::OverCapacity`] for inputs the dispatch could not be
    /// built from, all of them checked **before** anything is written, so a
    /// refused frame leaves the slot's buffers alone; and
    /// [`SkinningError::Hal`] if a write failed, after which the slot
    /// dispatches nothing until a later frame succeeds on it.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub fn begin_frame(
        &mut self,
        device: &dyn Device,
        frame: usize,
        ranges: &[SkinRange<'_>],
    ) -> Result<(), SkinningError> {
        if let Some(shapes) = self.check(ranges)? {
            let latest = &mut self.latest;
            latest.all.clear();
            for range in ranges {
                latest.all.extend_from_slice(range.bindings);
            }
            latest.ranges = shapes;
            latest.generation = latest.generation.wrapping_add(1);
        }

        // Cleared before anything is written rather than replaced after: a
        // write that fails part-way would otherwise leave this slot dispatching
        // the *previous* frame's plan against uniform blocks half of which have
        // already been overwritten, which is a mesh skinned onto another
        // instance's palette. Nothing dispatched is the honest outcome.
        self.active[frame].clear();

        // The ping-pong, and the only place it moves: one step per frame that
        // was accepted, so `parity` alternates and the half a frame did not
        // write is the half the frame before it did.
        self.frames_begun = self.frames_begun.wrapping_add(1);
        let parity = self.parity();

        let joints: usize = ranges.iter().map(|range| range.palette.len()).sum();
        let mut palette_bytes = Vec::with_capacity(joints * JOINT_STRIDE);
        let mut binding_base = 0u32;
        let mut plan = Vec::with_capacity(ranges.len());
        for (slot, range) in ranges.iter().enumerate() {
            let vertex_count = range.region.vertex_count();
            let block = Params {
                vertex_count,
                input_base: range.input_base,
                output_base: range.region.base(parity),
                binding_base,
                joint_base: (palette_bytes.len() / JOINT_STRIDE) as u32,
                joint_count: range.palette.len() as u32,
                attribute_base: self.attribute_base,
            };
            // `to_bytes` panics on an overlap and on an empty palette. Neither
            // can happen here: `check` refused the empty palette by name, and
            // the two runs are separate `MeshPool` allocations, which the free
            // list never hands out twice. It is the backstop, not the check.
            device.write_buffer(self.params[frame][slot], 0, &block.to_bytes())?;

            write_palette(&mut palette_bytes, range.palette);
            // `check` held the total to the binding capacity, which is a `u32`.
            binding_base += vertex_count;
            plan.push(Planned {
                groups: vertex_count.div_ceil(WORKGROUP_SIZE),
                region: range.region.halves(),
            });
        }

        if !palette_bytes.is_empty() {
            device.write_buffer(self.palettes[frame], 0, &palette_bytes)?;
        }
        let generation = self.latest.generation;
        if self.uploaded[frame] != Some(generation) {
            // Forgotten first, so a write that fails leaves the slot due for
            // another rather than claiming bytes it may only half hold.
            self.uploaded[frame] = None;
            if !self.latest.all.is_empty() {
                let bytes: Vec<u8> = self
                    .latest
                    .all
                    .iter()
                    .flat_map(SkinBinding::to_bytes)
                    .collect();
                device.write_buffer(self.bindings[frame], 0, &bytes)?;
            }
            self.uploaded[frame] = Some(generation);
        }
        self.active[frame] = plan;
        Ok(())
    }

    /// Everything [`begin_frame`](Self::begin_frame) refuses, checked before it
    /// writes anything.
    ///
    /// Returns each range's binding count and highest joint when the bindings
    /// differ from [`Skinning::latest`], and [`None`] when they are the same —
    /// whose joints were checked when they were accepted, so only the palette
    /// lengths, which do move, are tested against them again.
    fn check(&self, ranges: &[SkinRange<'_>]) -> Result<Option<Vec<(usize, u32)>>, SkinningError> {
        let over = |what, capacity, asked| SkinningError::OverCapacity {
            what,
            capacity,
            asked,
        };
        if ranges.len() as u64 > u64::from(self.range_capacity) {
            return Err(over("ranges", self.range_capacity, ranges.len() as u64));
        }

        let mut shapes = (!self.latest.matches(ranges)).then(|| Vec::with_capacity(ranges.len()));
        let mut joints = 0u64;
        let mut bindings = 0u64;
        for (index, range) in ranges.iter().enumerate() {
            if range.palette.is_empty() {
                return Err(SkinningError::EmptyPalette { range: index });
            }
            let vertices = range.region.vertex_count();
            if range.bindings.len() as u64 != u64::from(vertices) {
                return Err(SkinningError::BindingCountMismatch {
                    range: index,
                    vertices,
                    bindings: range.bindings.len(),
                });
            }
            match shapes.as_mut() {
                Some(shapes) => shapes.push((range.bindings.len(), highest_joint(index, range)?)),
                // The same bindings with a shorter palette still have to be
                // refused, and by name: the scan that names the vertex runs
                // only once the one comparison says it will find one.
                None if self.latest.ranges[index].1 as usize >= range.palette.len() => {
                    highest_joint(index, range)?;
                }
                None => {}
            }
            joints += range.palette.len() as u64;
            bindings += range.bindings.len() as u64;
        }
        if joints > u64::from(self.joint_capacity) {
            return Err(over("palette matrices", self.joint_capacity, joints));
        }
        if bindings > u64::from(self.binding_capacity) {
            return Err(over("skin bindings", self.binding_capacity, bindings));
        }
        Ok(shapes)
    }

    /// How many passes [`add_pass`](Self::add_pass) adds to a frame.
    ///
    /// **At most one**, not exactly one: a frame whose
    /// [`begin_frame`](Self::begin_frame) was handed no ranges adds nothing,
    /// because a pass with an empty body would still cost the vertex pool two
    /// barriers it has no use for.
    pub const MAX_PASSES: u32 = 1;

    /// Adds the skinning pass to `graph` and returns the vertex pool's id, or
    /// [`None`] when this frame has nothing to skin.
    ///
    /// The id is what a caller declaring its own read of the pool must use: the
    /// graph orders this pass against a mesh pass only when both name the
    /// **same** buffer node, and importing the pool twice would be two
    /// resources it cannot order against each other. So a mesh pass drawing
    /// skinned geometry passes this id to
    /// [`PassBuilder::read_buffer`](crate::graph::PassBuilder::read_buffer),
    /// and must be added after this.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub fn add_pass(&self, graph: &mut RenderGraph<'_>, frame: usize) -> Option<BufferId> {
        self.add_pass_where(graph, frame, |_| true)
    }

    /// The regions slot `frame`'s plan writes, in range order, each as
    /// [`SkinnedRegion::halves`] names it.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub(crate) fn planned_regions(&self, frame: usize) -> impl Iterator<Item = [u32; 2]> + '_ {
        self.active[frame].iter().map(|planned| planned.region)
    }

    /// [`add_pass`](Self::add_pass) dispatching only the ranges whose region
    /// `keep` answers `true` for — the renderer's skinning cull, see
    /// `ForwardRenderer::cull_skinned_regions`. A plan `keep` empties adds no
    /// pass and returns [`None`], on `add_pass`'s terms.
    ///
    /// **The plan is left as it is**: the palettes and blocks were uploaded by
    /// [`begin_frame`](Self::begin_frame), the parity has moved, and a range
    /// dropped here leaves both halves of its region holding what they held.
    /// What a draw out of such a region then reads is the caller's to make
    /// impossible.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub(crate) fn add_pass_where(
        &self,
        graph: &mut RenderGraph<'_>,
        frame: usize,
        keep: impl Fn([u32; 2]) -> bool,
    ) -> Option<BufferId> {
        let dispatches: Vec<(BindGroupHandle, u32)> = self.active[frame]
            .iter()
            .enumerate()
            .filter(|(_, planned)| keep(planned.region))
            .map(|(slot, planned)| (self.groups[frame][slot], planned.groups))
            .collect();
        if dispatches.is_empty() {
            return None;
        }

        // The pool arrives in the state `MeshPool::upload` left it in and the
        // state every mesh pass reads it in, which are the same one.
        let pool = graph.import_buffer(
            "vertex-pool",
            ImportedBuffer {
                buffer: self.vertices,
                initial: ResourceState::ShaderRead,
                final_state: ResourceState::ShaderRead,
            },
        );
        let pipeline = self.pipeline;
        let layout = self.pipeline_layout;
        graph
            .add_compute_pass("skinning")
            // One declaration for one binding: the bind pose is read and the
            // skinned run is written through the same descriptor, so there is
            // no read-only half to declare separately.
            .use_buffer(pool, ResourceState::ShaderReadWrite)
            .execute(move |ctx| {
                let encoder = ctx.encoder();
                encoder.bind_compute_pipeline(pipeline);
                for (group, groups) in dispatches {
                    encoder.bind_group(0, group, &[], layout);
                    encoder.dispatch(groups, 1, 1);
                }
            });
        Some(pool)
    }

    /// Releases everything, in dependency order. The device must be idle.
    ///
    /// The vertex pool is **not** released here: it is
    /// [`crate::mesh_pool`]'s, and this pass only ever borrowed the handle.
    pub fn destroy(self, device: &dyn Device) {
        device.destroy_compute_pipeline(self.pipeline);
        device.destroy_pipeline_layout(self.pipeline_layout);
        for group in self.groups.into_iter().flatten() {
            device.destroy_bind_group(group);
        }
        device.destroy_bind_group_layout(self.layout);
        for buffer in self
            .palettes
            .into_iter()
            .chain(self.bindings)
            .chain(self.params.into_iter().flatten())
        {
            device.destroy_buffer(buffer);
        }
    }
}

/// What a failed [`Skinning::new`] has to give back, in the order it must.
#[derive(Default)]
struct Rollback {
    pipelines: Vec<ComputePipelineHandle>,
    pipeline_layouts: Vec<PipelineLayoutHandle>,
    groups: Vec<BindGroupHandle>,
    layouts: Vec<BindGroupLayoutHandle>,
    buffers: Vec<BufferHandle>,
}

impl Rollback {
    fn run(self, device: &dyn Device) {
        for pipeline in self.pipelines {
            device.destroy_compute_pipeline(pipeline);
        }
        for layout in self.pipeline_layouts {
            device.destroy_pipeline_layout(layout);
        }
        for group in self.groups {
            device.destroy_bind_group(group);
        }
        for layout in self.layouts {
            device.destroy_bind_group_layout(layout);
        }
        for buffer in self.buffers {
            device.destroy_buffer(buffer);
        }
    }
}

/// Appends `palette` to `out` as the shader reads it: each matrix's columns,
/// one after another, every `f32` little-endian.
///
/// A little-endian target's native bytes already are that, so each matrix
/// goes in as one slice rather than a float at a time; a big-endian target
/// swaps each float explicitly.
fn write_palette(out: &mut Vec<u8>, palette: &[Mat4]) {
    for matrix in palette {
        let columns = matrix.to_cols_array();
        #[cfg(target_endian = "little")]
        out.extend_from_slice(bytemuck::cast_slice(&columns));
        #[cfg(target_endian = "big")]
        for value in columns {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
}

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
