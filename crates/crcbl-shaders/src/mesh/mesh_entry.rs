//! The mesh table entry `mesh.slang` reads: its layout, bounds and
//! tangent-frame flag.

use crate::vertex::UvRange;

/// Bytes per [`GpuMesh`], and the stride of the mesh-table storage buffer.
///
/// Three `uint`, then ten `float` — the box's two corners and then
/// [`GpuMesh::uv_range`]'s scale and offset — and then one closing `uint`,
/// [`GpuMesh::flags`], with no padding anywhere. Checked against the
/// `ArrayStride` and the `Offset` decorations `slangc` emits by this module's
/// `the_mesh_entry_layout_matches_the_offsets_slangc_emits` — which is the test
/// that says all three targets really did lay it out this way, since a `std430`
/// struct of scalars is one of the few whose stride an implementation could
/// round up without anything else noticing.
///
/// **Fifty-six, and the four bytes are [`GpuMesh::flags`]' — appended, never
/// inserted.** Every offset below it is where it was before the flags existed,
/// which is what let the normal-map slice widen this row without moving a
/// single field the cull and draw-argument passes read.
pub const MESH_ENTRY_STRIDE: usize = 56;

/// One resident mesh's range in the geometry pools and its local-space bounds,
/// matching `struct GpuMesh` in `shaders/mesh.slang`.
///
/// Topic 03 §3.1's three integers, in the buffer
/// the *GPU* resolves them out of: [`GpuInstance::mesh`](crate::mesh::GpuInstance::mesh) indexes an array of
/// these, and the vertex stage adds [`GpuMesh::base_vertex`] to every index it
/// reads. [`MeshPool`](https://docs.rs/crcbl-render) is what writes them.
///
/// [`GpuMesh::base_index`] and [`GpuMesh::index_count`] are read by nothing
/// today — the CPU still records the draws, and `draw_indexed` takes those two
/// numbers directly. They are in the record because §3.3's cull pass builds its
/// indirect draws out of exactly this range, and a table carrying only what the
/// vertex stage reads would have to change layout the day it does.
///
/// The bounds are the same §3.3's, and they live here rather than in a table of
/// their own because they share the range's lifetime exactly: written when a
/// mesh is suballocated, cleared when it is freed, in the same call. `cull.slang`
/// reads them — see [`crate::cull`] — and `mesh.slang` does not.
///
/// An entry naming no mesh is all zeroes, and [`GpuMesh::index_count`] is the
/// field that says so: a zero index count is a range with nothing to draw,
/// where a zero base vertex is an ordinary value the pool's first mesh has.
/// The all-zero bounds are a degenerate point box at the origin, which is
/// exactly why the cull pass rejects on the index count rather than on them.
///
/// `PartialEq` but **not** `Eq`, unlike the ids-only record it used to be: the
/// bounds are floats, and a type that claims total equality over an `f32` is
/// claiming something `NaN` makes untrue.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuMesh {
    /// The mesh's first vertex in the vertex pool. Added to every index a draw
    /// of it reads, which is what lets the pool store indices mesh-relative.
    pub base_vertex: u32,
    /// The mesh's first index in the index pool.
    pub base_index: u32,
    /// How many indices the mesh has; zero for an entry naming no mesh.
    pub index_count: u32,
    /// Lowest corner of the mesh's local-space axis-aligned bounding box.
    ///
    /// **Local space**: the box bounds the vertices as they sit in the pool,
    /// before any instance transform. One mesh drawn by a thousand instances
    /// has one of these, which is the whole reason it is a mesh-table field
    /// rather than an instance one.
    pub bounds_min: [f32; 3],
    /// Highest corner of the same box.
    pub bounds_max: [f32; 3],
    /// The scale and offset every [`MeshVertex::uv0`](crate::mesh::MeshVertex::uv0) lane of this mesh was
    /// quantised against, and the pair the shaders read a coordinate back
    /// through.
    ///
    /// **Per mesh, which is what buys the sixteen bits.** A mesh that tiles its
    /// texture forty times and one that does not would otherwise share a range
    /// forty times wider than either needs — see [`UvRange`], where that is
    /// argued in full.
    ///
    /// **A table field rather than a draw constant**, though
    /// topic 43 §2 says "the draw constants": the row
    /// is what both geometry paths already fetch to resolve a mesh's vertices,
    /// and the mesh path fetches it through `instance.mesh` where the raster
    /// path fetches it through the bucket's — so a pair carried in either
    /// pass's own constant block would be a second thing to keep in step for
    /// no gain. The row *is* this mesh's constants.
    ///
    /// **Every level of a DAG carries the same range**, because the mesh path
    /// reads level 0's row while drawing a coarser level's vertices. The caller
    /// that supplies a DAG's levels supplies one range for all of them.
    pub uv_range: UvRange,
    /// Per-mesh bits the raster stages read. Today there is one:
    /// [`MESH_AUTHORED_TANGENTS`](Self::MESH_AUTHORED_TANGENTS).
    ///
    /// **Zero is the honest default**, which is what makes a widened row safe:
    /// a mesh nobody marked has no authored tangent frame, and the shading takes
    /// the screen-space derivative frame for it rather than trusting eight bytes
    /// that agree with no UV parameterisation. Every one of the engine's own
    /// meshes is in that position — see
    /// [`MeshVertex::from_normal`](crate::mesh::MeshVertex::from_normal)'s stand-in — so an
    /// unwritten flags word describes them correctly.
    pub flags: u32,
}

impl GpuMesh {
    /// [`flags`](Self::flags) bit 0: this mesh's vertices carry a **real**
    /// tangent frame, one that agrees with its UV parameterisation.
    ///
    /// Set by whoever built the vertices out of a `TANGENT` accessor —
    /// `crcbl_scene::gltf_render` is the only such producer today — and clear
    /// for every mesh whose frame is
    /// [`orthonormal_basis`](crate::vertex::orthonormal_basis)' stand-in, which
    /// is arbitrary about the normal and therefore samples a normal map along
    /// an axis the author never chose.
    ///
    /// **What the bit selects is which frame the fragment stage perturbs in**:
    /// the interpolated vertex frame when it is set, and Schüler's cotangent
    /// frame from `ddx`/`ddy` of world position and UV when it is not. Both are
    /// in `shaders/mesh.slang`, and the selection is a branch on this bit —
    /// which is uniform across a primitive, so it costs nothing a per-pixel
    /// select would have saved.
    ///
    /// Topic 43 §2's rung 1: the vertex route is the
    /// one to take because only a stored tangent's `w` recovers the handedness
    /// a mirrored UV shell needs, and the derivative frame is what a mesh with
    /// no tangent gets until MikkTSpace fills one.
    pub const MESH_AUTHORED_TANGENTS: u32 = 1;

    /// The bytes one mesh-table element holds, in `std430` order.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; MESH_ENTRY_STRIDE] {
        let mut bytes = [0u8; MESH_ENTRY_STRIDE];
        let mut at = 0usize;
        for value in [self.base_vertex, self.base_index, self.index_count] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        for value in self
            .bounds_min
            .iter()
            .chain(&self.bounds_max)
            .chain(&self.uv_range.scale)
            .chain(&self.uv_range.offset)
        {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&self.flags.to_le_bytes());
        at += 4;
        debug_assert_eq!(at, MESH_ENTRY_STRIDE);
        bytes
    }

    /// The inverse of [`GpuMesh::to_bytes`].
    ///
    /// So a test — or §3.6's debug readback — can decode what the table
    /// actually holds rather than trusting a host-side copy of it.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; MESH_ENTRY_STRIDE]) -> Self {
        let uint_at = |offset: usize| {
            u32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let float_at = |offset: usize| {
            f32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        Self {
            base_vertex: uint_at(0),
            base_index: uint_at(4),
            index_count: uint_at(8),
            bounds_min: [float_at(12), float_at(16), float_at(20)],
            bounds_max: [float_at(24), float_at(28), float_at(32)],
            uv_range: UvRange {
                scale: [float_at(36), float_at(40)],
                offset: [float_at(44), float_at(48)],
            },
            flags: uint_at(52),
        }
    }
}
