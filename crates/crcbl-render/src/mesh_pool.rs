//! Global geometry pools: one vertex buffer, one index buffer, and a mesh that
//! is three integers.
//!
//! ```text
//! upload(vertices, indices) ──▶ suballocate both pools ──▶ staging ▸ copy ▸ submit
//!                                                                       │ signals
//!                                                                       ▼
//!                                                              timeline value N
//!                                                                       │
//!  mesh(handle) ─── None until the timeline has passed N ────────────────┘
//!                └── Some({base_vertex, base_index, index_count}) after
//! ```
//!
//! Topic 03 §3.1: "One large vertex pool + one
//! index pool (device-local, suballocated…). Meshes are
//! `{base_vertex, base_index, count}` ranges — a mesh handle is three integers."
//! Everything above this — instance data, GPU culling, indirect draws, meshlets
//! — assumes a mesh is a range rather than a buffer, and none of it is here.
//!
//! # The same three integers — and the mesh's box — where the GPU can read them
//!
//! There is a third buffer: the **mesh table**, one
//! [`crcbl_shaders::mesh::GpuMesh`] per slot this pool can hand out, kept in
//! step with the free lists by [`MeshPool::upload`] and [`MeshPool::free`].
//! [`MeshPool::table_index`] is the number that names an entry, and it is what
//! an instance's [`GpuInstance::mesh`](crcbl_shaders::mesh::GpuInstance::mesh)
//! carries.
//!
//! An entry carries a fourth thing the range's name does not suggest: the
//! mesh's **local-space bounding box**, computed here from the vertex positions
//! the caller uploaded. It lives in the same record rather than in a table of
//! its own because it has the same lifetime as the range — written by the same
//! call, cleared by the same call, indexed by the same id — and because §3.3's
//! cull pass reads the box and the range together. See
//! [`crate::cull`], which is what reads it.
//!
//! §3.3 is why it exists: a cull pass emits draws for the instances it keeps,
//! so the GPU has to be able to resolve an instance's geometry with no CPU in
//! the loop. It pays for itself before that pass is written, because a base
//! vertex resolved per *instance* lets one draw cover instances of different
//! meshes where a per-draw constant could not.
//!
//! **A freed mesh's entry is cleared**, so it reads as
//! [`GpuMesh::default`](crcbl_shaders::mesh::GpuMesh) — the empty range, whose
//! `index_count` is zero. An instance still naming it therefore resolves to no
//! geometry rather than to whatever mesh next lands in that space, which is the
//! defect a table left stale produces. What it cannot defend against is a slot
//! *reused*: an id is a bare `u32` with no generation in it, so an instance
//! holding the id of a freed mesh names the next mesh uploaded into that slot.
//! [`MeshHandle`] is generational and a mesh id is not, and only the handle can
//! tell those apart.
//!
//! # One pool means one vertex format
//!
//! The vertex pool is suballocated in **vertices**, not bytes, so
//! [`MeshRange::base_vertex`] is a vertex index the shader can add and no caller
//! divides anything. That only works because every mesh in the pool has the same
//! stride, which is §3.1's "vertex pulling everywhere" stated as a data layout:
//! [`crcbl_shaders::mesh::VERTEX_STRIDE`] is *the* vertex format, and a second
//! one means a second pool rather than a stride field on this one.
//!
//! Indices are `Uint32` for the same reason, and are stored **mesh-relative**,
//! so the bytes uploaded for a mesh do not depend on where in the pool it
//! landed and a mesh can be freed and re-uploaded at a different base without
//! being rewritten.
//!
//! **The base is not `draw_indexed`'s own `base_vertex` argument.** That is the
//! obvious place for it and it is where this pool's first consumer put it, until
//! the second resident showed what it does: the four shading languages disagree
//! about whether a draw's base vertex is folded into `SV_VertexID`, and Slang's
//! SPIR-V subtracts it back out. So [`crate::forward`] passes zero there and
//! hands this number to the shader as data instead — see that module and
//! `mesh.slang`'s header, which measure all four targets.
//!
//! # Fragmentation and exhaustion, which are not the same failure
//!
//! The suballocator is a first-fit free list that **coalesces on every free**,
//! so two neighbouring frees become one block. What it never does is move a
//! resident mesh: §3.1's risk section is explicit — "MVP: free-list + offline
//! compaction on load only. **No live defrag.**"
//!
//! The consequence is the case a naive free list gets wrong, and it is
//! documented behaviour rather than a bug: **a request no single free block can
//! satisfy fails even when the total free space would have been enough.**
//! [`MeshPoolError::PoolExhausted`] names both numbers so a caller can tell the
//! two apart — a largest block far below the total is fragmentation, and a total
//! below the request is a pool that is simply full. "Offline compaction" here
//! means freeing everything and uploading again, which is what a load-time asset
//! system does anyway.
//!
//! # The pools never grow
//!
//! Capacity is fixed by [`MeshPoolDesc`] and exhaustion is an error naming it.
//! Growing a device-local pool means allocating a larger buffer, copying, and
//! re-pointing every bind group that names the old one — the live-defrag cost
//! §3.1 rules out, paid under a different name and in the middle of a frame.
//! [`crcbl_core::FrameArena`] fixes its capacity for the same reason its docs
//! give: a bound that grows on demand is indistinguishable from a leak.
//!
//! # Residency is the point of the timeline
//!
//! §3.1: "renderer consumes meshes only after the timeline value passes". Each
//! upload's transfer submit signals a value on the pool's own timeline
//! semaphore, and [`MeshPool::mesh`] answers `None` until that value has been
//! observed to pass — so a caller cannot obtain a range for a mesh whose bytes
//! may not have landed. [`MeshPool::flush`] is what makes it pass, and it is
//! also what retires the staging buffers, because a staging buffer freed before
//! its copy has run is the same bug from the other end.
//!
//! The semaphore is this crate's, not [`crcbl_hal`]'s to invent: timeline
//! semaphores are the seam's one synchronisation primitive (see
//! [`crcbl_hal::SemaphoreKind`], whose docs name this staging path), and the
//! `wait_semaphores`-or-`wait_idle` fallback for a device without them is the
//! one `crcbl::GpuContext::retire_to` already uses to retire command buffers.
//!
//! # This is a start-up path
//!
//! Like [`crate::texture`] and for the same reason, [`MeshPool::upload`] records
//! its own barriers and [`MeshPool::flush`] blocks. Both are legal because there
//! is no graph in the room: uploads happen before the frame loop, and the crate
//! docs' "no manual barriers outside the graph" names exactly these. Streaming a
//! mesh in *during* a frame is P9's, and it is the reason residency is a query
//! rather than an assertion — the shape survives when `flush` becomes a poll.
//!
//! It is also why the mesh table is one host-visible buffer rather than a ring
//! like [`crate::instance_pool`]'s: nothing rewrites an entry between frames, so
//! there is no frame still reading the value a write would replace. The three
//! calls that write it — [`MeshPool::upload`] and [`MeshPool::free`] — each
//! write a given entry once, and both are the same calls the pools' own space
//! moves under. P9's streaming path is where that, the free lists and `flush`
//! all stop being start-up-only together.
//!
//! **Skinning does not disturb that**, even though it is the one thing in the
//! engine whose base vertex changes every frame:
//! [`crate::skinning::SkinnedRegion`] alternates halves, and what alternates is
//! a field of the *instance* — see
//! [`GpuInstance::base_vertex`](crcbl_shaders::mesh::GpuInstance::base_vertex).
//! Instances go through [`crate::instance_pool`], which **is** a ring, so no
//! entry of this table is ever rewritten between frames.

mod free_list;

use core::time::Duration;

use crcbl_core::{Handle, Pool};
use crcbl_hal::{
    Barriers, BufferBarrier, BufferCopy, BufferDesc, BufferHandle, BufferUsage,
    CommandBufferHandle, CommandEncoderDesc, Device, Features, HalError, MemoryLocation,
    QueueHandle, ResourceState, SemaphoreDesc, SemaphoreHandle, SemaphoreKind, SemaphoreSignal,
    SemaphoreWait, SubmitInfo,
};
use crcbl_shaders::mesh::{
    ATTRIBUTE_STRIDE, GpuMesh, MESH_ENTRY_STRIDE, POSITION_STRIDE, VERTEX_STRIDE,
};
use crcbl_shaders::vertex::UvRange;
use glam::Vec3;

use crate::cull::Aabb;
use free_list::FreeList;

/// Bytes per index. `Uint32` everywhere, so the index pool suballocates in
/// indices and [`MeshRange::base_index`] is `draw_indexed`'s own first-index.
const INDEX_STRIDE: u64 = 4;

/// How long [`MeshPool::flush`] waits for its transfers before calling the
/// device hung.
///
/// Not `u64::MAX`: a wait that cannot time out turns a lost device into a
/// process that never returns, and this one runs at start-up where there is
/// still a user watching. Long enough that a loaded CI machine running a
/// software rasteriser is not mistaken for one.
pub const UPLOAD_TIMEOUT: Duration = Duration::from_secs(10);

/// Marker type for [`MeshHandle`]. Uninhabited.
#[derive(Debug)]
pub enum Mesh {}

/// A mesh in a [`MeshPool`]. Generational, so a freed mesh's handle stops
/// resolving rather than naming whatever took its place.
pub type MeshHandle = Handle<Mesh>;

/// Where a mesh lives in the pools — §3.1's three integers — **and the box its
/// vertices fit in**.
///
/// Two of the three integers are `draw_indexed`'s own arguments — the draw is
/// `draw_indexed(base_index..base_index + index_count, 0, …)` — and
/// [`MeshRange::base_vertex`] is deliberately not the third. The
/// [module docs](self) say why it reaches the shader as data instead.
///
/// `PartialEq` but no longer `Eq`: [`MeshRange::bounds`] is floats, and total
/// equality over an `f32` is a claim `NaN` makes untrue.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshRange {
    /// First vertex of this mesh in the vertex pool. Added to every index the
    /// shader reads, which is why the indices themselves are mesh-relative.
    ///
    /// Never above `i32::MAX`: [`MeshPool::new`] refuses a vertex capacity that
    /// a draw's *signed* base vertex could not address, which is the width
    /// `VkDrawIndexedIndirectCommand::vertexOffset` and its D3D12 and WebGPU
    /// equivalents have — so a pool this rule allows is one §3.3's indirect
    /// draws can still address.
    pub base_vertex: u32,
    /// First index of this mesh in the index pool.
    pub base_index: u32,
    /// How many indices to draw.
    pub index_count: u32,
    /// The mesh's **local-space** bounds: the smallest axis-aligned box holding
    /// every vertex position [`MeshPool::upload`] was handed.
    ///
    /// Computed by the pool rather than supplied by the caller, because the
    /// pool has the vertex bytes and a caller that got this wrong would produce
    /// geometry culled while it is on screen — a hole in the picture with
    /// nothing to fail. It travels with the range for the reason the
    /// [module docs](self) give: same lifetime, same table entry, same write.
    pub bounds: Aabb,
    /// The scale and offset this mesh's `unorm16` UV lanes were quantised
    /// against, on its way to [`GpuMesh::uv_range`].
    ///
    /// Supplied by the caller rather than computed here, unlike
    /// [`bounds`](Self::bounds): the pool receives coordinates that are
    /// *already* lanes, so the float range they came from is the one thing
    /// about a mesh it cannot recover. `crcbl_shaders::vertex::UvRange::from_uvs`
    /// is what the caller builds it with, over every coordinate the mesh
    /// carries — and, for a DAG, over every coordinate every level carries.
    pub uv_range: UvRange,
    /// The mesh's own bits, on their way to [`GpuMesh::flags`] — today only
    /// [`GpuMesh::MESH_AUTHORED_TANGENTS`].
    ///
    /// Supplied by the caller for [`uv_range`](Self::uv_range)'s reason
    /// exactly, and more strongly: the pool receives a `snorm16x4` quaternion
    /// per vertex and every such quaternion is a valid frame, so whether the
    /// frame *means* anything for sampling a texture is the one thing about a
    /// mesh that cannot be read back out of its bytes. It is a claim, and only
    /// whoever built the vertices can make it.
    pub flags: u32,
}

/// One mesh as a caller hands it to [`MeshPool::upload`].
///
/// A description rather than six positional arguments, on
/// [`MeshPoolDesc`]'s terms: three of the five are slices whose order a caller
/// has no way to check at the call site, and `vertices` and `indices` swapped
/// is a mesh that uploads and draws nothing.
#[derive(Clone, Copy, Debug)]
pub struct MeshUpload<'a> {
    /// Debug name for the staging buffer and the command buffer this upload
    /// records into, so a capture says which mesh a copy belongs to.
    pub label: &'a str,
    /// `VERTEX_STRIDE`-strided vertex data — one
    /// [`MeshVertex::to_bytes`] record each, **interleaved**, which is not how
    /// the pool stores them: [`MeshPool::upload`] is where the two streams are
    /// separated, so a caller describes geometry once and the position region
    /// stays contiguous for the passes that read nothing else.
    ///
    /// [`MeshVertex::to_bytes`]: crcbl_shaders::mesh::MeshVertex::to_bytes
    pub vertices: &'a [u8],
    /// Triangle indices, **mesh-relative**: the base vertex reaches the GPU
    /// beside them rather than inside them, so a mesh's bytes never depend on
    /// where in the pool it landed. The [module docs](self) say by which route.
    pub indices: &'a [u32],
    /// The pair every UV lane in `vertices` was quantised against, on its way
    /// to [`MeshRange::uv_range`] and the mesh table.
    pub uv_range: UvRange,
    /// The mesh's own bits, on their way to [`MeshRange::flags`] — today only
    /// [`GpuMesh::MESH_AUTHORED_TANGENTS`].
    pub flags: u32,
}

/// What a [`MeshPool`] refuses to do.
#[derive(Debug, crcbl_error::Error)]
pub enum MeshPoolError {
    /// No single free block is large enough.
    ///
    /// `largest_free` well below `total_free` is fragmentation — see the
    /// [module docs](self) on why the pool does not compact to fix it. A
    /// `total_free` below `requested` is a pool that is simply too small.
    #[error(
        "the {pool} pool cannot fit {requested} more: the largest free block holds \
         {largest_free} and {total_free} are free in total, out of a capacity of {capacity}"
    )]
    PoolExhausted {
        /// `"vertex"` or `"index"`.
        pool: &'static str,
        /// What the allocation asked for, in elements.
        requested: u32,
        /// The largest single run the free list could offer.
        largest_free: u32,
        /// Everything free, summed across blocks.
        total_free: u32,
        /// The pool's fixed capacity, in elements.
        capacity: u32,
    },
    /// A vertex capacity no draw could address.
    ///
    /// `draw_indexed` takes its base vertex **signed** — Vulkan, D3D12 and
    /// WebGPU all do — so a pool larger than that could hand out a base the
    /// draw cannot express. Refused at creation, which is what lets
    /// [`MeshRange::base_vertex`] be an ordinary count everywhere else.
    #[error("a vertex capacity of {capacity} is past what a draw's signed base vertex can address")]
    VertexCapacityTooLarge {
        /// What was asked for.
        capacity: u32,
    },
    /// Every mesh-table entry is spoken for.
    ///
    /// The table is one entry per mesh the pool can hold at once, and it is
    /// fixed by [`MeshPoolDesc::mesh_capacity`] for the reason every other
    /// capacity here is: the buffer is created once and bound into every group
    /// that names it.
    #[error("the mesh table holds {capacity} meshes and {in_use} of them are in use")]
    MeshTableFull {
        /// The table's fixed capacity.
        capacity: u32,
        /// Entries that cannot be handed out — live meshes, plus any slot
        /// permanently withdrawn by generation exhaustion.
        in_use: u32,
    },
    /// A reservation of no vertices, which has no address to hand back.
    ///
    /// Its own variant rather than [`EmptyMesh`](Self::EmptyMesh): a
    /// [`reserve_vertices`](MeshPool::reserve_vertices) caller has no indices
    /// to have got wrong, and a message naming them would send the reader
    /// looking for a mistake that is not there.
    #[error("a reserved vertex run needs at least one vertex")]
    EmptyReservation,
    /// A mesh with no vertices or no indices.
    #[error("a mesh needs both vertices and indices; got {vertices} and {indices}")]
    EmptyMesh {
        /// Vertices offered.
        vertices: u32,
        /// Indices offered.
        indices: u32,
    },
    /// The vertex bytes are not a whole number of vertices.
    #[error(
        "{bytes} bytes of vertex data is not a whole number of {VERTEX_STRIDE}-byte vertices; \
         the pool holds one vertex format and this is not it"
    )]
    VertexStrideMismatch {
        /// What the caller offered.
        bytes: usize,
    },
    /// A mesh has no range to draw: unknown handle, freed handle, or an upload
    /// that has not completed.
    #[error(
        "mesh {handle:?} is not resident: it was never uploaded to this pool, it has been freed, \
         or its upload has not been flushed"
    )]
    NotResident {
        /// The handle that resolved to nothing.
        handle: MeshHandle,
    },
    /// The transfers did not complete within [`UPLOAD_TIMEOUT`].
    #[error("the mesh pool's uploads did not complete within {}s", timeout.as_secs())]
    UploadTimedOut {
        /// How long the wait was given.
        timeout: Duration,
    },
    /// Anything the seam refused.
    #[error(transparent)]
    Hal(#[from] HalError),
}

/// Flattens a pool error into the seam's, for callers whose constructors are
/// already `Result<_, HalError>`.
///
/// The seam has no vocabulary for "this pool is fragmented", so everything that
/// is not already a [`HalError`] arrives as
/// [`Backend`](HalError::Backend) — which renders verbatim, so the message
/// naming the numbers survives. Callers that want to *match* on exhaustion take
/// [`MeshPoolError`] instead.
impl From<MeshPoolError> for HalError {
    fn from(error: MeshPoolError) -> Self {
        match error {
            MeshPoolError::Hal(hal) => hal,
            other => Self::Backend(other.to_string()),
        }
    }
}

/// How large a [`MeshPool`]'s two buffers are, and what to call them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshPoolDesc<'a> {
    /// Debug name; the two buffers and the semaphore are named after it.
    pub label: Option<&'a str>,
    /// Vertices the pool can hold. Fixed — see the [module docs](self).
    pub vertex_capacity: u32,
    /// Indices the pool can hold.
    pub index_capacity: u32,
    /// Meshes the pool can hold at once, which is the length of the mesh table.
    ///
    /// Counted in meshes rather than in bytes, so it is the largest
    /// [`MeshPool::table_index`] plus one and the number an instance's mesh id
    /// must stay below.
    pub mesh_capacity: u32,
}

/// One suballocated mesh, and the timeline value its bytes arrive under.
#[derive(Clone, Copy, Debug)]
struct Resident {
    range: MeshRange,
    /// Kept so [`MeshPool::free`] can return the vertex range; the range itself
    /// only carries the *index* count, because that is all a draw needs.
    vertex_count: u32,
    /// The timeline value the upload's submit signals. The mesh is resident
    /// once [`MeshPool::completed`] has reached it.
    ready_at: u64,
}

/// A staging buffer and command buffer that cannot be released until the copy
/// using them has run.
#[derive(Clone, Copy, Debug)]
struct InFlight {
    staging: BufferHandle,
    commands: CommandBufferHandle,
}

/// One vertex pool and one index pool, with a free-list suballocator over each.
///
/// See the [module docs](self) for the fragmentation, growth and residency
/// policies, all three of which are decisions rather than accidents.
#[derive(Debug)]
pub struct MeshPool {
    vertices: BufferHandle,
    indices: BufferHandle,
    /// Vertices the pool can hold, which is also where its attribute region
    /// begins — see [`MeshPool::attribute_base`].
    vertex_capacity: u32,
    vertex_alloc: FreeList,
    index_alloc: FreeList,

    /// The mesh table: `table_capacity` [`GpuMesh`] entries, indexed by a
    /// mesh's slot. Host-visible and written in place — see the
    /// [module docs](self) on why it needs no ring.
    table: BufferHandle,
    table_capacity: u32,

    meshes: Pool<Resident>,

    /// `None` on a device without [`Features::TIMELINE_SEMAPHORE`], where
    /// [`MeshPool::flush`] falls back to `wait_idle` — the same fallback
    /// `crcbl::GpuContext::retire_to` takes.
    timeline: Option<SemaphoreHandle>,
    /// Highest value any upload has been submitted with.
    submitted: u64,
    /// Highest value observed to have passed. Meshes at or below it are
    /// resident.
    completed: u64,
    in_flight: Vec<InFlight>,
}

impl MeshPool {
    /// Creates both pools, empty.
    ///
    /// # Errors
    ///
    /// [`MeshPoolError::Hal`] from any seam call. A failure part-way through
    /// releases whatever was already created.
    pub fn new(device: &dyn Device, desc: &MeshPoolDesc<'_>) -> Result<Self, MeshPoolError> {
        if i32::try_from(desc.vertex_capacity).is_err() {
            return Err(MeshPoolError::VertexCapacityTooLarge {
                capacity: desc.vertex_capacity,
            });
        }
        let stem = desc.label.unwrap_or("mesh pool");
        let vertices = device.create_buffer(&BufferDesc {
            label: Some(&format!("{stem} vertices")),
            size: u64::from(desc.vertex_capacity) * VERTEX_STRIDE as u64,
            // **Two regions, not one interleaved array.** The first
            // `vertex_capacity * POSITION_STRIDE` bytes are every vertex's
            // position and the rest is every vertex's attributes, which is
            // topic 43 §2's split — see
            // `MeshPool::attribute_base`, the one number a shader cannot derive
            // for itself. The buffer is the same size either way.
            //
            // STORAGE, not a vertex buffer: §3.1's vertex pulling means the
            // vertex stage indexes this with `SV_VertexID` and there is no
            // vertex-input state anywhere in the engine.
            usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })?;
        let indices = match device.create_buffer(&BufferDesc {
            label: Some(&format!("{stem} indices")),
            size: u64::from(desc.index_capacity) * INDEX_STRIDE,
            usage: BufferUsage::INDEX | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        }) {
            Ok(indices) => indices,
            Err(error) => {
                device.destroy_buffer(vertices);
                return Err(error.into());
            }
        };

        let table = match Self::create_table(device, stem, desc.mesh_capacity) {
            Ok(table) => table,
            Err(error) => {
                device.destroy_buffer(indices);
                device.destroy_buffer(vertices);
                return Err(error);
            }
        };

        // The capability check rather than the error, so a device that simply
        // has no timeline semaphores takes the documented fallback and a device
        // that has them but failed to make one still reports why.
        let timeline = if device
            .caps()
            .features
            .contains(Features::TIMELINE_SEMAPHORE)
        {
            match device.create_semaphore(&SemaphoreDesc {
                label: Some(&format!("{stem} uploads")),
                kind: SemaphoreKind::Timeline { initial_value: 0 },
            }) {
                Ok(semaphore) => Some(semaphore),
                Err(error) => {
                    device.destroy_buffer(table);
                    device.destroy_buffer(indices);
                    device.destroy_buffer(vertices);
                    return Err(error.into());
                }
            }
        } else {
            crcbl_core::log::debug!(
                "mesh pool: no timeline semaphores; draining uploads with wait_idle"
            );
            None
        };

        Ok(Self {
            vertices,
            indices,
            vertex_capacity: desc.vertex_capacity,
            vertex_alloc: FreeList::new(desc.vertex_capacity),
            index_alloc: FreeList::new(desc.index_capacity),
            table,
            table_capacity: desc.mesh_capacity,
            meshes: Pool::new(),
            timeline,
            submitted: 0,
            completed: 0,
            in_flight: Vec::new(),
        })
    }

    /// Where the attribute region begins in the vertex pool, in **bytes**.
    ///
    /// Every position the pool can hold comes first, so the boundary is the
    /// capacity rather than anything about the meshes actually resident — which
    /// is what lets a mesh be freed and another uploaded at a different base
    /// with nothing else moving.
    const fn attribute_region(&self) -> u64 {
        self.vertex_capacity as u64 * POSITION_STRIDE as u64
    }

    /// The same boundary as a **word** index, which is what the shaders take.
    ///
    /// `FrameUniforms::vertex_pool`'s `x` lane and
    /// `crcbl_shaders::skinning::Params::attribute_base` are both this number:
    /// a vertex `v`'s position is at word `3 v` and its attributes at word
    /// `attribute_base() + 5 v`. It is the one thing about the split a shader
    /// cannot derive, because the pool's capacity has never been something a
    /// shader was told.
    ///
    /// [`MeshPool::new`] refuses a capacity above `i32::MAX`, so the product
    /// with `POSITION_STRIDE / 4` cannot overflow a `u32`: three times two
    /// billion is short of four.
    #[must_use]
    pub const fn attribute_base(&self) -> u32 {
        self.vertex_capacity * (POSITION_STRIDE / size_of::<u32>()) as u32
    }

    /// The vertex pool. Bound as a storage buffer; the vertex stage indexes it.
    #[must_use]
    pub const fn vertex_buffer(&self) -> BufferHandle {
        self.vertices
    }

    /// The index pool. Bound once, at offset zero, for every mesh in it.
    #[must_use]
    pub const fn index_buffer(&self) -> BufferHandle {
        self.indices
    }

    /// The mesh table. Bound as a read-only storage buffer; the vertex stage
    /// indexes it with an instance's mesh id.
    #[must_use]
    pub const fn table_buffer(&self) -> BufferHandle {
        self.table
    }

    /// The mesh table as the device holds it: every slot, a resident mesh's
    /// entry where one is and the cleared entry everywhere else.
    ///
    /// Built from the residents rather than mirrored, because the one place an
    /// entry is written writes exactly a resident's range — so this is what a
    /// readback of [`table_buffer`](Self::table_buffer) would decode to, without
    /// a buffer the device has to make readable. For `crate::cull`'s oracle,
    /// which indexes it by an instance's mesh id.
    #[must_use]
    pub fn table_entries(&self) -> Vec<GpuMesh> {
        let mut entries = vec![GpuMesh::default(); self.table_capacity as usize];
        for (handle, resident) in self.meshes.iter() {
            let range = resident.range;
            entries[handle.index() as usize] = GpuMesh {
                base_vertex: range.base_vertex,
                base_index: range.base_index,
                index_count: range.index_count,
                bounds_min: range.bounds.min.to_array(),
                bounds_max: range.bounds.max.to_array(),
                uv_range: range.uv_range,
                flags: range.flags,
            };
        }
        entries
    }

    /// How many meshes the table holds, which is the bound every mesh id is
    /// below.
    #[must_use]
    pub const fn mesh_capacity(&self) -> u32 {
        self.table_capacity
    }

    /// Creates the mesh table and clears it.
    ///
    /// Cleared rather than left as the driver handed it over: an entry no mesh
    /// occupies is read by any instance naming it, and "all zeroes is the empty
    /// range" is only a contract if it holds for the entries nothing has
    /// written yet as well as for the ones [`MeshPool::free`] clears.
    fn create_table(
        device: &dyn Device,
        stem: &str,
        capacity: u32,
    ) -> Result<BufferHandle, MeshPoolError> {
        let size = u64::from(capacity) * MESH_ENTRY_STRIDE as u64;
        let table = device.create_buffer(&BufferDesc {
            label: Some(&format!("{stem} mesh table")),
            size,
            // Host-visible, for the reason `crate::instance_pool`'s buffers
            // are: a write is then a `write_buffer` rather than a staging copy
            // needing a barrier. Unlike those there is no ring, because nothing
            // rewrites an entry between frames.
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })?;
        let cleared = vec![0u8; usize::try_from(size).unwrap_or(usize::MAX)];
        if let Err(error) = device.write_buffer(table, 0, &cleared) {
            device.destroy_buffer(table);
            return Err(error.into());
        }
        Ok(table)
    }

    /// Writes one mesh table entry, at the slot `index` names.
    ///
    /// The one place a [`MeshRange`] becomes the record the shader reads, so
    /// the two layouts have a single point of contact rather than a conversion
    /// per call site. A default range is the empty entry [`MeshPool::free`]
    /// clears a slot with.
    fn write_entry(
        &self,
        device: &dyn Device,
        index: u32,
        range: &MeshRange,
    ) -> Result<(), MeshPoolError> {
        let entry = GpuMesh {
            base_vertex: range.base_vertex,
            base_index: range.base_index,
            index_count: range.index_count,
            bounds_min: range.bounds.min.to_array(),
            bounds_max: range.bounds.max.to_array(),
            uv_range: range.uv_range,
            flags: range.flags,
        };
        let at = u64::from(index) * MESH_ENTRY_STRIDE as u64;
        device.write_buffer(self.table, at, &entry.to_bytes())?;
        Ok(())
    }

    /// Table slots that cannot be handed out: live meshes, plus any
    /// permanently withdrawn by generation exhaustion.
    ///
    /// Same shape and same reason as [`crate::instance_pool`]'s: [`Pool`] hands
    /// out a fresh index only when it has no vacant slot, so this is exactly
    /// the highest index it could be about to create.
    fn table_slots_in_use(&self) -> u32 {
        let used = self.meshes.len() + self.meshes.retired_slots();
        u32::try_from(used).unwrap_or(u32::MAX)
    }

    /// Suballocates room for a mesh and records a staging copy into it.
    ///
    /// The returned mesh is not resident until [`MeshPool::flush`] has run, and
    /// [`MeshPool::mesh`] says so.
    ///
    /// # Errors
    ///
    /// [`MeshPoolError::EmptyMesh`] or [`MeshPoolError::VertexStrideMismatch`]
    /// for data this pool cannot describe, [`MeshPoolError::PoolExhausted`] when
    /// either pool has no block large enough, [`MeshPoolError::MeshTableFull`]
    /// when the table has no entry left, and [`MeshPoolError::Hal`] from any
    /// seam call. Nothing is left allocated on any failing path: a vertex range
    /// taken before the index pool refused is given back.
    pub fn upload(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        mesh: &MeshUpload<'_>,
    ) -> Result<MeshHandle, MeshPoolError> {
        let MeshUpload {
            label,
            vertices,
            indices,
            uv_range,
            flags,
        } = *mesh;
        if !vertices.len().is_multiple_of(VERTEX_STRIDE) {
            return Err(MeshPoolError::VertexStrideMismatch {
                bytes: vertices.len(),
            });
        }
        let vertex_count = u32::try_from(vertices.len() / VERTEX_STRIDE).unwrap_or(u32::MAX);
        let index_count = u32::try_from(indices.len()).unwrap_or(u32::MAX);
        if vertex_count == 0 || index_count == 0 {
            return Err(MeshPoolError::EmptyMesh {
                vertices: vertex_count,
                indices: index_count,
            });
        }

        // Before either free list is touched, so a table that is full costs no
        // allocation to give back. Checked rather than left to the write below
        // running off the end of the buffer, which is the seam refusing an
        // out-of-range write and says nothing about meshes.
        let in_use = self.table_slots_in_use();
        if in_use >= self.table_capacity {
            return Err(MeshPoolError::MeshTableFull {
                capacity: self.table_capacity,
                in_use,
            });
        }

        let base_vertex = self
            .vertex_alloc
            .alloc(vertex_count)
            .ok_or_else(|| self.vertex_alloc.exhausted("vertex", vertex_count))?;
        let base_index = match self.index_alloc.alloc(index_count) {
            Some(base) => base,
            None => {
                // The vertex range is given back before the error leaves: a
                // failed upload that kept half its allocation would leak pool
                // space that nothing holds a handle to.
                self.vertex_alloc.free(base_vertex, vertex_count);
                return Err(self.index_alloc.exhausted("index", index_count));
            }
        };

        let range = MeshRange {
            base_vertex,
            base_index,
            index_count,
            // From the bytes the caller just handed over, which is the only
            // moment the pool ever sees them: the vertex pool is device-local
            // and nothing reads it back.
            bounds: local_bounds(vertices),
            uv_range,
            flags,
        };
        let ready_at = match self.record_upload(device, queue, label, vertices, indices, range) {
            Ok(ready_at) => ready_at,
            Err(error) => {
                self.vertex_alloc.free(base_vertex, vertex_count);
                self.index_alloc.free(base_index, index_count);
                return Err(error);
            }
        };
        let handle: MeshHandle = self
            .meshes
            .insert(Resident {
                range,
                vertex_count,
                ready_at,
            })
            .cast();
        // The slot the pool just handed out is the table entry this mesh owns,
        // and it is written now rather than at `flush`: the CPU-side residency
        // gate is `MeshPool::mesh`, so a draw for a mesh whose bytes have not
        // landed cannot be recorded whatever the table says.
        match self.write_entry(device, handle.index(), &range) {
            Ok(()) => Ok(handle),
            Err(error) => {
                // A mesh no shader can resolve is not a mesh, so the handle is
                // retired and the space goes back rather than being held by
                // something nothing can draw. The copy already submitted still
                // runs into that space — harmlessly, because the next upload's
                // own copy is submitted after it on the same queue and lands
                // second.
                self.meshes.remove(handle.cast());
                self.vertex_alloc.free(base_vertex, vertex_count);
                self.index_alloc.free(base_index, index_count);
                Err(error)
            }
        }
    }

    /// Stages both halves, records the copies and submits them, returning the
    /// timeline value the submit signals.
    ///
    /// The staging buffer and the command buffer are handed to
    /// [`MeshPool::in_flight`](Self::in_flight) rather than destroyed: the copy
    /// has been *submitted*, not run.
    fn record_upload(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        label: &str,
        vertices: &[u8],
        indices: &[u32],
        range: MeshRange,
    ) -> Result<u64, MeshPoolError> {
        // One staging buffer for every half, positions first: three copies out
        // of one allocation rather than three allocations, since they are
        // submitted together anyway.
        //
        // **The de-interleave happens here**, on the host and once per upload.
        // This is a start-up path — the [module docs](self) say so, and
        // `MeshPool::flush` blocks — so the copy costs a load, not a frame.
        let index_bytes: &[u8] = bytemuck::cast_slice(indices);
        let mut positions = Vec::with_capacity(vertices.len() / VERTEX_STRIDE * POSITION_STRIDE);
        let mut attributes = Vec::with_capacity(vertices.len() / VERTEX_STRIDE * ATTRIBUTE_STRIDE);
        for vertex in vertices.as_chunks::<VERTEX_STRIDE>().0 {
            positions.extend_from_slice(&vertex[..POSITION_STRIDE]);
            attributes.extend_from_slice(&vertex[POSITION_STRIDE..]);
        }
        let staging = device.create_buffer(&BufferDesc {
            label: Some(&format!("{label} staging")),
            size: (vertices.len() + index_bytes.len()) as u64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })?;
        let submitted = match self.write_and_submit(
            device,
            queue,
            label,
            Staged {
                staging,
                position_bytes: &positions,
                attribute_bytes: &attributes,
                index_bytes,
                range,
            },
        ) {
            Ok(submitted) => submitted,
            Err(error) => {
                device.destroy_buffer(staging);
                return Err(error);
            }
        };
        Ok(submitted)
    }

    /// The half of [`MeshPool::record_upload`] the staging buffer is live
    /// across, so the caller can release it on every failing path.
    fn write_and_submit(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        label: &str,
        staged: Staged<'_>,
    ) -> Result<u64, MeshPoolError> {
        let position_bytes = staged.position_bytes.len() as u64;
        let attribute_bytes = staged.attribute_bytes.len() as u64;
        device.write_buffer(staged.staging, 0, staged.position_bytes)?;
        device.write_buffer(staged.staging, position_bytes, staged.attribute_bytes)?;
        device.write_buffer(
            staged.staging,
            position_bytes + attribute_bytes,
            staged.index_bytes,
        )?;

        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some(&format!("{label} upload")),
            queue,
        });
        // Back to TransferDst first. The pools are long-lived and already being
        // read by the time a second mesh arrives, so unlike a freshly created
        // buffer they have a state to come *from* — leaving this out is the
        // hazard that only appears once the pool has more than one resident.
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                BufferBarrier::new(
                    self.vertices,
                    ResourceState::ShaderRead,
                    ResourceState::TransferDst,
                ),
                BufferBarrier::new(
                    self.indices,
                    ResourceState::IndexBuffer,
                    ResourceState::TransferDst,
                ),
            ],
            ..Barriers::default()
        });
        // Two copies into the vertex pool rather than one, which is the whole
        // of what the split costs at upload: the position region at the top of
        // the buffer and the attribute region past every position the pool can
        // hold.
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged.staging,
            src_offset: 0,
            dst: self.vertices,
            dst_offset: u64::from(staged.range.base_vertex) * POSITION_STRIDE as u64,
            size: position_bytes,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged.staging,
            src_offset: position_bytes,
            dst: self.vertices,
            dst_offset: self.attribute_region()
                + u64::from(staged.range.base_vertex) * ATTRIBUTE_STRIDE as u64,
            size: attribute_bytes,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged.staging,
            src_offset: position_bytes + attribute_bytes,
            dst: self.indices,
            dst_offset: u64::from(staged.range.base_index) * INDEX_STRIDE,
            size: staged.index_bytes.len() as u64,
        });
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                BufferBarrier::new(
                    self.vertices,
                    ResourceState::TransferDst,
                    ResourceState::ShaderRead,
                ),
                BufferBarrier::new(
                    self.indices,
                    ResourceState::TransferDst,
                    ResourceState::IndexBuffer,
                ),
            ],
            ..Barriers::default()
        });
        let commands = encoder.finish()?;

        let value = self.submitted + 1;
        let signals = self
            .timeline
            .map(|semaphore| SemaphoreSignal { semaphore, value });
        let submit = SubmitInfo {
            command_buffers: &[commands],
            waits: &[],
            signals: signals.as_slice(),
        };
        if let Err(error) = device.submit(queue, &submit) {
            device.destroy_command_buffer(commands);
            return Err(error.into());
        }
        self.submitted = value;
        self.in_flight.push(InFlight {
            staging: staged.staging,
            commands,
        });
        Ok(value)
    }

    /// Waits for every submitted upload, making its meshes resident, and
    /// releases the staging buffers they used.
    ///
    /// # Errors
    ///
    /// [`MeshPoolError::UploadTimedOut`] if the transfers have not completed
    /// within [`UPLOAD_TIMEOUT`], in which case nothing becomes resident and
    /// nothing is released — the staging buffers may still be being read.
    /// [`MeshPoolError::Hal`] if the wait itself failed.
    pub fn flush(&mut self, device: &dyn Device) -> Result<(), MeshPoolError> {
        if self.completed >= self.submitted {
            return Ok(());
        }
        match self.timeline {
            Some(semaphore) => {
                let wait = SemaphoreWait {
                    semaphore,
                    value: self.submitted,
                };
                let timeout = u64::try_from(UPLOAD_TIMEOUT.as_nanos()).unwrap_or(u64::MAX);
                if !device.wait_semaphores(&[wait], timeout)? {
                    return Err(MeshPoolError::UploadTimedOut {
                        timeout: UPLOAD_TIMEOUT,
                    });
                }
            }
            // The device-wide hammer, which is what a device with no timeline
            // has. Correct, and coarser than it needs to be.
            None => device.wait_idle()?,
        }
        self.completed = self.submitted;
        for entry in self.in_flight.drain(..) {
            device.destroy_command_buffer(entry.commands);
            device.destroy_buffer(entry.staging);
        }
        Ok(())
    }

    /// Where `handle`'s mesh is, or `None` if there is nothing safe to draw.
    ///
    /// `None` covers both halves of that: a handle this pool never issued or has
    /// since freed, and a mesh whose upload has not completed. A caller cannot
    /// obtain a range for a mesh the GPU may not have received yet, which is
    /// §3.1's "renderer consumes meshes only after the timeline value passes"
    /// expressed as a type rather than as a rule to remember.
    #[must_use]
    pub fn mesh(&self, handle: MeshHandle) -> Option<MeshRange> {
        self.resident(handle).map(|resident| resident.range)
    }

    /// Which entry of the mesh table `handle` is: the number an instance's
    /// [`GpuInstance::mesh`](crcbl_shaders::mesh::GpuInstance::mesh) carries.
    ///
    /// `None` on the same terms as [`MeshPool::mesh`], and for the same reason:
    /// handing out an id for a mesh whose bytes may not have landed would move
    /// §3.1's residency gate from "the caller cannot get one" to "the caller
    /// must remember not to ask".
    #[must_use]
    pub fn table_index(&self, handle: MeshHandle) -> Option<u32> {
        self.resident(handle).map(|_| handle.index())
    }

    /// `handle`'s mesh, if it is resident — the shared half of
    /// [`MeshPool::mesh`] and [`MeshPool::table_index`], so the two cannot come
    /// to disagree about what residency means.
    fn resident(&self, handle: MeshHandle) -> Option<&Resident> {
        self.meshes
            .get(handle.cast())
            .filter(|resident| resident.ready_at <= self.completed)
    }

    /// Clears a mesh's table entry and returns its space to both free lists.
    ///
    /// The space is reusable immediately, which is only true because uploads are
    /// drained by [`MeshPool::flush`] before anything draws — freeing a mesh a
    /// submitted-but-unfinished copy still writes into would be a hazard, and
    /// P9's streaming path is where that stops being free.
    ///
    /// **The entry is cleared before the space goes back**, which is why this
    /// needs a device at all: an entry that outlived its mesh would resolve an
    /// instance's mesh id to space some other mesh now owns. Cleared, it reads
    /// as the empty range — see the [module docs](self), which also name the
    /// case clearing cannot cover.
    ///
    /// Returns whether the handle named a live mesh; a second free of the same
    /// handle answers `false` rather than corrupting the free list, because the
    /// handle's generation has moved on.
    ///
    /// # Errors
    ///
    /// [`MeshPoolError::Hal`] if the entry could not be cleared, in which case
    /// **nothing is freed** — the mesh is still live and the caller can retry.
    pub fn free(&mut self, device: &dyn Device, handle: MeshHandle) -> Result<bool, MeshPoolError> {
        let Some(resident) = self.meshes.get(handle.cast()).copied() else {
            return Ok(false);
        };
        self.write_entry(device, handle.index(), &MeshRange::default())?;
        self.meshes.remove(handle.cast());
        self.vertex_alloc
            .free(resident.range.base_vertex, resident.vertex_count);
        self.index_alloc
            .free(resident.range.base_index, resident.range.index_count);
        Ok(true)
    }

    /// How many vertices `handle`'s mesh occupies in the vertex pool, or `None`
    /// on [`MeshPool::mesh`]'s terms.
    ///
    /// The fourth integer [`MeshRange`] deliberately does not carry, because a
    /// draw pulls through indices and needs none of it. A [`crate::skinning`]
    /// region does need it — a skinned run is exactly as long as the bind pose
    /// it deforms — and this is the only place the number exists.
    #[must_use]
    pub fn vertex_count(&self, handle: MeshHandle) -> Option<u32> {
        self.resident(handle).map(|resident| resident.vertex_count)
    }

    /// Takes `count` vertices of the pool for a run **no upload fills**, and
    /// returns where it starts.
    ///
    /// The same suballocator [`MeshPool::upload`] draws from, without the
    /// staging copy, the mesh-table entry or the residency gate — because the
    /// caller is not uploading a mesh. [`crate::skinning`]'s transient skinned
    /// region is what this exists for: a run of the pool a compute pass writes
    /// and the vertex stage then pulls, whose bytes never come from the host at
    /// all.
    ///
    /// Two consequences, both of them the point rather than gaps:
    ///
    /// * **The space is undefined until something writes it.** There is no
    ///   staging buffer and no copy, so a draw over a reserved run that no
    ///   dispatch has filled reads whatever the allocation came with.
    /// * **It is disjoint from every other live allocation**, which is what
    ///   makes the skinning kernel's precondition true rather than merely
    ///   asserted: the free list never hands out an address twice, so a range
    ///   reserved here cannot overlap the bind-pose range a mesh occupies.
    ///
    /// It comes back through
    /// [`release_vertices`](Self::release_vertices) rather than
    /// [`free`](Self::free): there is no handle, no table entry and no
    /// generation here, so nothing can tell a second release from a first.
    ///
    /// # Errors
    ///
    /// [`MeshPoolError::EmptyReservation`] for a zero-length request, which has
    /// no address to hand back, and [`MeshPoolError::PoolExhausted`] when no
    /// single free block is large enough — see the [module docs](self) on why
    /// that can happen with the space free in total.
    pub fn reserve_vertices(&mut self, count: u32) -> Result<u32, MeshPoolError> {
        if count == 0 {
            return Err(MeshPoolError::EmptyReservation);
        }
        self.vertex_alloc
            .alloc(count)
            .ok_or_else(|| self.vertex_alloc.exhausted("vertex", count))
    }

    /// Gives a run taken by [`reserve_vertices`](Self::reserve_vertices) back.
    ///
    /// `base` and `count` must be exactly what that call handed out and asked
    /// for. Releasing a run twice, or one that was never reserved, corrupts the
    /// free list — a debug build catches the overlap it produces, and a release
    /// build hands the same address out twice.
    pub fn release_vertices(&mut self, base: u32, count: u32) {
        self.vertex_alloc.free(base, count);
    }

    /// Vertices free, and the largest single run of them: the pair that tells
    /// fragmentation from a full pool. Indices in
    /// [`MeshPool::index_space`](Self::index_space).
    #[must_use]
    pub fn vertex_space(&self) -> (u32, u32) {
        (
            self.vertex_alloc.total_free(),
            self.vertex_alloc.largest_free(),
        )
    }

    /// Indices free, and the largest single run of them.
    #[must_use]
    pub fn index_space(&self) -> (u32, u32) {
        (
            self.index_alloc.total_free(),
            self.index_alloc.largest_free(),
        )
    }

    /// Releases both pools and everything still staged. The device must be idle.
    pub fn destroy(self, device: &dyn Device) {
        for entry in self.in_flight {
            device.destroy_command_buffer(entry.commands);
            device.destroy_buffer(entry.staging);
        }
        if let Some(semaphore) = self.timeline {
            device.destroy_semaphore(semaphore);
        }
        device.destroy_buffer(self.table);
        device.destroy_buffer(self.indices);
        device.destroy_buffer(self.vertices);
    }
}

/// The box holding every vertex position in `vertices`.
///
/// A zero box for no vertices, which [`MeshPool::upload`] has already refused by
/// name ([`MeshPoolError::EmptyMesh`]) before it gets here; the fallback exists
/// so this is total rather than panicking on a case its caller has excluded.
fn local_bounds(vertices: &[u8]) -> Aabb {
    Aabb::from_points(vertex_positions(vertices)).unwrap_or_default()
}

/// The position of each whole [`VERTEX_STRIDE`]-byte vertex in `vertices`; a
/// trailing partial vertex is not read.
///
/// The position is the first three floats of each vertex —
/// [`crcbl_shaders::mesh::MeshVertex::position`], whose `w` is unused — read
/// straight out of the bytes rather than through a decoded `MeshVertex`,
/// because the pool never builds one and a second decoder is a second thing
/// that can disagree with the layout.
pub(crate) fn vertex_positions(vertices: &[u8]) -> impl Iterator<Item = Vec3> + '_ {
    vertices
        .as_chunks::<VERTEX_STRIDE>()
        .0
        .iter()
        .map(|vertex| {
            let float_at = |offset: usize| {
                f32::from_le_bytes(
                    vertex[offset..offset + 4]
                        .try_into()
                        .unwrap_or_else(|_| unreachable!("four bytes inside one vertex")),
                )
            };
            Vec3::new(float_at(0), float_at(4), float_at(8))
        })
}

/// What [`MeshPool::write_and_submit`] needs that is not the device or the
/// queue — one struct rather than six positional arguments, two of which are
/// byte slices that would otherwise be swappable at the call site.
struct Staged<'a> {
    staging: BufferHandle,
    position_bytes: &'a [u8],
    attribute_bytes: &'a [u8],
    index_bytes: &'a [u8],
    range: MeshRange,
}

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
