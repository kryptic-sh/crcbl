//! The geometry and the uniform block `mesh.slang` reads, in the byte layouts
//! that shader declares.
//!
//! Same argument as [`triangle`](crate::triangle): `struct MeshVertex`,
//! `struct FrameUniforms` and `struct GpuInstance` in `shaders/mesh.slang` fix
//! a memory layout, and any producer of those bytes has to agree with it
//! exactly. Keeping them in the
//! crate that owns the source means there is one place to change rather than one
//! per consumer — and there are already three consumers (the sandbox,
//! `crcbl-render`'s forward pass, and `crcbl-vk`'s golden-image suite), which is
//! the number at which a duplicated layout silently stops matching.
//!
//! # This is demo geometry, and the plan expects some
//!
//! Stage 2's ladder puts a "hardcoded cube/sphere" at
//! rung 3, and a cube is the honest choice: six flat faces with distinct normals
//! make a directional light *visible* in a way a sphere's smooth shading does
//! not, and six distinct face colours make an orientation mistake a different
//! picture rather than a plausible one. Real meshes arrive from assets at P9 and
//! are ranges in a global pool (topic 03 §3.1).
//!
//! # Indexed, unlike the triangle
//!
//! The cube is 24 vertices and 36 indices rather than 36 loose vertices. Vertex
//! pulling and the index buffer are orthogonal — the shader still indexes a
//! storage buffer with `SV_VertexID`, which for an indexed draw is the value
//! read out of the index buffer — and this is the first thing in the engine to
//! exercise [`bind_index_buffer`] and `draw_indexed` at all.
//!
//! [`bind_index_buffer`]: https://docs.rs/crcbl-hal

use crate::vertex::{QTangent, UvRange};

mod frame_uniforms;
mod instance;
mod material;
mod mesh_entry;
mod shapes;

pub use frame_uniforms::{
    CASCADE_FADE_FRACTION, CASCADE_TINT_NONE, CASCADE_TINTS, DECLARED_BINDINGS,
    FRAME_UNIFORMS_SIZE, FrameUniforms, MOTION_VIEW_SCALE, SHADOW_ATLAS_CLEAR_DEPTH,
    SHADOW_ATLAS_COLUMNS, SHADOW_ATLAS_ROWS, SHADOW_ATLAS_TILES, SHADOW_CASCADES,
    SHADOW_CASTER_REACH, SHADOW_FILTERS, SHADOW_LIGHT_TILES, SHADOW_POINT_FACES, SHADOW_TILE,
    SKY_SH_R_OFFSET, SPECULAR_AA_KAPPA, SPECULAR_AA_SIGMA_PX,
};
pub use instance::{GpuInstance, INSTANCE_STRIDE};
pub use material::{GpuMaterial, MATERIAL_STRIDE, MAX_PAGE_LAYER};
pub use mesh_entry::{GpuMesh, MESH_ENTRY_STRIDE};
pub use shapes::{
    CUBE_INDEX_COUNT, CUBE_VERTEX_COUNT, FACES, Face, OPEN_BOX_FACES, OPEN_BOX_INDEX_COUNT,
    OPEN_BOX_QUADS_PER_FACE, OPEN_BOX_SUBDIVISIONS, OPEN_BOX_VERTEX_COUNT, PYRAMID_BASE_COLOR,
    PYRAMID_INDEX_COUNT, PYRAMID_SIDE_COLORS, PYRAMID_VERTEX_COUNT, cube_index_bytes, cube_indices,
    cube_vertex_bytes, cube_vertices, demo_uv_range, open_box_indices, open_box_vertex_bytes,
    open_box_vertices, pyramid_indices, pyramid_vertex_bytes, pyramid_vertices,
};

/// Bytes one vertex spends in the **position** stream: a `float3`, no padding.
///
/// Topic 43 §2's 2026-08-30 layout, stream 0. This is
/// the whole of what a depth prepass or a shadow cascade has to fetch, and it
/// is why the pool keeps the two streams in regions of their own rather than
/// interleaved — see [`MeshVertex`], whose docs carry the arithmetic.
///
/// A struct of three scalar `float`s rather than a `float3`: `std430` gives a
/// `float3` an alignment of sixteen and would round the record up to it, where
/// three scalars pack to twelve on all four targets. [`MESH_ENTRY_STRIDE`] is
/// the same trick and `the_mesh_entry_layout_matches_the_offsets_slangc_emits`
/// is what says the targets really do lay it out that way.
pub const POSITION_STRIDE: usize = 12;

/// Bytes one vertex spends in the **attribute** stream: five `uint`s, no
/// padding.
///
/// §2's stream 1, in the order [`MeshVertex::attribute_bytes`] writes them: two
/// words of `snorm16x4` tangent frame, one of `unorm16x2` for each UV set, and
/// one of `rgba8`.
///
/// **Twenty, where the plan's table says thirty-two.** The table's own rows add
/// to twenty — 8 + 4 + 4 + 4 — and the prose beside it carried the wider figure
/// from an earlier draft. The arithmetic is what this constant follows; padding
/// up to a round number would be four bytes a vertex that nothing reads.
pub const ATTRIBUTE_STRIDE: usize = 20;

/// Bytes one vertex costs a caller's description, both streams together.
///
/// A description hands the renderer one array of [`MeshVertex`] records — see
/// [`MeshVertex::to_bytes`] — and [`MeshPool`](https://docs.rs/crcbl-render) is
/// what splits them into the two regions the shaders read. So this is the
/// stride of the *description*, and [`POSITION_STRIDE`] and
/// [`ATTRIBUTE_STRIDE`] are the strides of the two pool regions.
pub const VERTEX_STRIDE: usize = POSITION_STRIDE + ATTRIBUTE_STRIDE;

/// Bytes in one draw's constant block.
///
/// One `uint` and three more of padding. `std140` requires a uniform block's
/// size to be a multiple of 16, and the padding is in the shader struct rather
/// than implied so that both sides write the same number — see
/// `DrawConstants` in `shaders/mesh.slang`.
pub const DRAW_CONSTANTS_BYTES: usize = 16;

/// One vertex in the two-stream layout topic 43 §2
/// decided on 2026-08-30.
///
/// # Two streams, one record
///
/// A caller describes geometry as an array of these, [`VERTEX_STRIDE`] bytes
/// each — [`to_bytes`](Self::to_bytes), which is the position first and the
/// attributes after it. What reaches the device is *not* that array:
/// [`MeshPool`](https://docs.rs/crcbl-render) splits it, so the pool's buffer
/// is [`POSITION_STRIDE`] bytes per vertex of positions followed by
/// [`ATTRIBUTE_STRIDE`] bytes per vertex of attributes, and a pass that wants
/// geometry alone reads a contiguous run of [`POSITION_STRIDE`] instead of
/// striding over [`VERTEX_STRIDE`] and discarding most of every fetch. That is
/// the whole point of the split; the depth-only entry point that spends it is a
/// later rung.
///
/// **One buffer, two regions, and that is forced.** The obvious spelling is two
/// storage buffers, one bound per stream. The raster path's bind group layout
/// already binds [`PORTABLE_STORAGE_BUFFERS_PER_STAGE`] storage buffers in its
/// vertex stage — every one a WebGPU device guarantees — so a ninth is a
/// renderer that cannot be built in a browser. Two regions of one binding costs
/// nothing a separate buffer would have saved: the memory system sees the same
/// two contiguous runs either way.
///
/// [`PORTABLE_STORAGE_BUFFERS_PER_STAGE`]: https://docs.rs/crcbl-hal
///
/// # Every attribute is quantised, and [`crate::vertex`] is the arithmetic
///
/// The normal and the tangent are one [`QTangent`], each UV pair is `unorm16x2`
/// over the mesh's own [`UvRange`], and the colour is `rgba8`. Nothing here
/// re-derives any of that: [`from_normal`](Self::from_normal) is what every
/// constructor in the tree calls, and it calls that module.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshVertex {
    /// Object-space position — the whole of stream 0.
    pub position: [f32; 3],
    /// The tangent frame as a `snorm16x4` quaternion, handedness in the sign of
    /// `w`. Replaces the normal *and* the tangent.
    pub qtangent: QTangent,
    /// Base-colour texture coordinates, quantised onto the mesh's
    /// [`GpuMesh::uv_range`].
    pub uv0: [u16; 2],
    /// The second UV set's lanes, on the same range.
    ///
    /// **Nothing fills them and nothing reads them yet.** `crcbl_scene`'s
    /// importer reads `TEXCOORD_0` alone and reports a material sampling
    /// `TEXCOORD_1` as skipped, so every constructor in this workspace writes
    /// zero here and no shader declares a second coordinate. The lanes are in
    /// the layout because §2 decided the layout once and every golden in the
    /// tree re-blesses when it changes; they are not a working second UV set,
    /// and the importer that fills them is
    /// `docs/backlog/rendering-material-pages-gaps.md`'s.
    pub uv1: [u16; 2],
    /// Linear RGBA albedo as `rgba8`.
    pub color: [u8; 4],
}

impl MeshVertex {
    /// A vertex whose frame is [`orthonormal_basis`]' stand-in for `normal` —
    /// what a mesh that ships no tangent gets.
    ///
    /// The engine's own meshes take this arm — greybox faces, the demo scenes,
    /// every procedural quad — because they are authored as positions, normals
    /// and UVs and have no tangent to carry. A primitive whose glTF accessor
    /// list holds `TANGENT` goes through [`from_frame`](Self::from_frame)
    /// instead, with that accessor's `w` deciding the handedness; the importer
    /// marks the difference on the mesh with
    /// [`GpuMesh::MESH_AUTHORED_TANGENTS`], and a mesh without it takes the
    /// fragment stage's screen-space frame rather than the stand-in encoded
    /// here.
    ///
    /// `range` is the mesh's, not this vertex's: a UV lane means nothing
    /// without the scale and offset it was quantised against, and that pair
    /// rides in [`GpuMesh::uv_range`] for the whole mesh. Compute it with
    /// [`UvRange::from_uvs`] over every coordinate the mesh carries, before
    /// building any vertex.
    ///
    /// [`orthonormal_basis`]: crate::vertex::orthonormal_basis
    #[must_use]
    pub fn from_normal(
        position: [f32; 3],
        normal: [f32; 3],
        color: [f32; 4],
        uv: [f32; 2],
        range: &UvRange,
    ) -> Self {
        let (tangent, bitangent) = crate::vertex::orthonormal_basis(normal);
        Self::from_frame(
            position,
            crate::vertex::TangentFrame {
                tangent,
                bitangent,
                normal,
            },
            color,
            uv,
            range,
        )
    }

    /// The same vertex from a frame the caller already has.
    #[must_use]
    pub fn from_frame(
        position: [f32; 3],
        frame: crate::vertex::TangentFrame,
        color: [f32; 4],
        uv: [f32; 2],
        range: &UvRange,
    ) -> Self {
        Self {
            position,
            qtangent: QTangent::encode(frame),
            uv0: range.encode(uv),
            uv1: [0; 2],
            color: crate::vertex::encode_rgba8(color),
        }
    }

    /// The record a description holds: [`position_bytes`](Self::position_bytes)
    /// then [`attribute_bytes`](Self::attribute_bytes).
    ///
    /// Little-endian throughout, which is what `std430` means on every target
    /// this engine has.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; VERTEX_STRIDE] {
        let mut bytes = [0u8; VERTEX_STRIDE];
        bytes[..POSITION_STRIDE].copy_from_slice(&self.position_bytes());
        bytes[POSITION_STRIDE..].copy_from_slice(&self.attribute_bytes());
        bytes
    }

    /// The inverse of [`to_bytes`](Self::to_bytes).
    #[must_use]
    pub fn from_bytes(bytes: &[u8; VERTEX_STRIDE]) -> Self {
        let word = |at: usize| {
            u32::from_le_bytes(
                bytes[at..at + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let halves = |at: usize| [word(at) as u16, (word(at) >> 16) as u16];
        let qtangent = [halves(POSITION_STRIDE), halves(POSITION_STRIDE + 4)];
        Self {
            position: [
                f32::from_bits(word(0)),
                f32::from_bits(word(4)),
                f32::from_bits(word(8)),
            ],
            qtangent: QTangent([
                qtangent[0][0] as i16,
                qtangent[0][1] as i16,
                qtangent[1][0] as i16,
                qtangent[1][1] as i16,
            ]),
            uv0: halves(POSITION_STRIDE + 8),
            uv1: halves(POSITION_STRIDE + 12),
            color: word(POSITION_STRIDE + 16).to_le_bytes(),
        }
    }

    /// This vertex's [`POSITION_STRIDE`] bytes of stream 0.
    #[must_use]
    pub fn position_bytes(&self) -> [u8; POSITION_STRIDE] {
        let mut bytes = [0u8; POSITION_STRIDE];
        for (lane, value) in self.position.iter().enumerate() {
            bytes[lane * 4..lane * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    /// This vertex's [`ATTRIBUTE_STRIDE`] bytes of stream 1, as the `uint`s the
    /// shaders unpack.
    ///
    /// Each pair of sixteen-bit lanes rides in one word, low lane first — which
    /// is what a little-endian `uint` load and a `snorm16x2`/`unorm16x2` vertex
    /// fetch both mean by "first".
    #[must_use]
    pub fn attribute_bytes(&self) -> [u8; ATTRIBUTE_STRIDE] {
        let pair = |low: u16, high: u16| u32::from(low) | (u32::from(high) << 16);
        let lanes = self.qtangent.0;
        let words = [
            pair(lanes[0] as u16, lanes[1] as u16),
            pair(lanes[2] as u16, lanes[3] as u16),
            pair(self.uv0[0], self.uv0[1]),
            pair(self.uv1[0], self.uv1[1]),
            u32::from_le_bytes(self.color),
        ];
        let mut bytes = [0u8; ATTRIBUTE_STRIDE];
        for (index, word) in words.iter().enumerate() {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }
}

/// A run of vertices as the bytes a description carries — [`VERTEX_STRIDE`]
/// each, in order.
#[must_use]
pub fn vertex_bytes(vertices: &[MeshVertex]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vertices.len() * VERTEX_STRIDE);
    for vertex in vertices {
        bytes.extend_from_slice(&vertex.to_bytes());
    }
    bytes
}

/// Where to find one draw call's run of visible instances and what geometry it
/// draws, matching `struct DrawConstants` in `shaders/mesh.slang`.
///
/// **The run's start would be `draw_indexed`'s own base instance if the four
/// targets agreed about what that does to `SV_InstanceID`, and they do not.**
/// That shader's header measures the disagreement on all four; the consequence
/// for a producer of these bytes is that every draw passes zero for its own
/// bases, and the instance is looked up rather than named.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawConstants {
    /// The word of the buffer `draw_gen.slang` scatters surviving instances into
    /// that holds where this draw's bucket's run starts **this frame** —
    /// [`draw_gen::run_start_word`](crate::draw_gen::run_start_word).
    ///
    /// A word rather than the start, because the start is a per-frame number
    /// the GPU decides and this block is written once, at build — see
    /// `mesh.slang`'s header. The vertex stage reads the start out of that
    /// word, and `SV_InstanceID` counts from zero within the draw and indexes
    /// the run from there.
    pub start_at: u32,
    /// The bucket's mesh, as an index into the mesh table — where the vertex
    /// stage takes [`GpuMesh::base_vertex`] from.
    ///
    /// **The bucket's, not the drawn instance's.** They name the same geometry
    /// for every instance a bucket can hold, because an indexed draw has one
    /// index range and `draw_gen.slang` takes it from this same entry. What the
    /// distinction buys is topic 25's uniform cut: a DAG's levels
    /// are mesh table entries of their own and a bucket is one of them, while
    /// the instance goes on naming level 0 — the entry the cull pass reads a
    /// bounding box out of.
    pub mesh: u32,
    /// The word of the same buffer [`start_at`](Self::start_at) names that
    /// holds [`mesh`](Self::mesh) —
    /// [`draw_gen::bucket_mesh_word`](crate::draw_gen::bucket_mesh_word),
    /// which `draw_gen.slang`'s `binMain` fills every frame.
    ///
    /// **What the SPIR-V vertex stages read the mesh from**, so that one block
    /// can stand for a whole range of consecutive buckets drawn by one
    /// multi-draw call: draw `d` of that call reads the word `d` past this one,
    /// as it reads the start `d` past `start_at`. See `mesh.slang`'s "One call
    /// for a range of buckets".
    pub mesh_at: u32,
}

impl DrawConstants {
    /// The bytes one draw's block holds, in `std140` order.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; DRAW_CONSTANTS_BYTES] {
        let mut bytes = [0u8; DRAW_CONSTANTS_BYTES];
        bytes[0..4].copy_from_slice(&self.start_at.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.mesh.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.mesh_at.to_le_bytes());
        // The trailing `uint` is padding and stays zero.
        bytes
    }
}

#[cfg(test)]
mod tests;
