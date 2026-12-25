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

use crate::probe::{PROBE_VOLUME_SIZE, ProbeVolume};
use crate::vertex::{QTangent, UvRange};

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

/// How many cascades the sun's shadow map is split into.
///
/// The shadow design this engine started from asked for 2–3 cascades.
/// The same number is `static const uint SHADOW_CASCADES` in
/// `shaders/mesh.slang` and `shaders/mesh_cluster.slang`, and this module's
/// `the_cascade_count_matches_the_one_the_shaders_declare` is what keeps the
/// three from drifting — a block whose array is shorter on one side than the
/// other puts every member after it at the wrong offset, which no compiler
/// anywhere sees.
///
/// **Four is the ceiling**, set by [`FrameUniforms::cascade_far`] being one
/// `float4`.
pub const SHADOW_CASCADES: usize = 2;

/// How many **tiles** the atlas has for shadowed lights, beside the cascades.
///
/// Topic 45's third decision (2026-08-13): the atlas is a fixed
/// tile grid, the sun's cascades take the first tiles, and the rest are handed
/// out one per shadowed spot and six per shadowed point. A light that gets no
/// tiles still lights and simply does not occlude.
///
/// **A tile, not a light**: a point light owns [`SHADOW_POINT_FACES`] of these
/// and a spot owns one, so this is not how many lights a frame can shadow —
/// `crcbl_render::shadow::LIGHT_SLOTS` is that number, and it is a host-side
/// budget because nothing in a shader counts lights.
///
/// Here rather than in `crcbl_render::shadow` for [`SHADOW_CASCADES`]'s reason
/// exactly: [`FrameUniforms::light_view_proj`] is an array of this length, so a
/// block sized differently on the two sides puts every member after it at the
/// wrong offset. The same drift test covers it.
///
/// **Two point cubes and two spots**, which is what the 2026-08-26 re-tiling of
/// the atlas bought: the grid gained a column and a row while [`SHADOW_TILE`]
/// shrank to keep their product where it was, so the atlas image did not change
/// size at all. What a scene gets for it is a *second* point light that
/// occludes — one cube is [`SHADOW_POINT_FACES`] tiles, and until then this
/// region was one tile past exactly one of them — paid for in shadow-map
/// resolution rather than in memory.
pub const SHADOW_LIGHT_TILES: usize = 14;

/// Tiles one point light's shadow map is: the six faces of a cube.
///
/// Topic 45's first decision: six atlas tiles rather than a cube map, so
/// one image, one sampler, one barrier story and one allocator serve the sun,
/// the spots and the points alike. The face order is `+X, -X, +Y, -Y, +Z, -Z`
/// — the cube-map convention — and `crcbl_render::shadow::face_axis` is the one
/// place it is written down on the host, `point_face` in `shaders/mesh.slang`
/// the one place on the device.
pub const SHADOW_POINT_FACES: usize = 6;

/// The side of one **root cell** of the shadow atlas, in texels.
///
/// The largest map `crcbl_render::shadow::AtlasAllocator` can hand out, and one
/// cell of the grid its quadtrees are rooted on — not the side of every map,
/// which since topic 45's priority rung is whatever level a
/// light's coverage earned it.
///
/// **A host number, and no longer the shader's.** Every shadow bias
/// `mesh.slang` applies — a cascade's as much as a cone's — is denominated in
/// the texels of the map being sampled, and that file reads each map's own side
/// out of its `shadow_atlas_rect` through `tile_texels`. See
/// `PUNCTUAL_DEPTH_BIAS_TEXELS` there, and `crcbl_render::shadow`'s
/// `DEPTH_BIAS_TEXELS` for the sun's.
///
/// Chosen with [`SHADOW_ATLAS_COLUMNS`] rather than on its own: the two multiply
/// to the atlas's extent, and the 2026-08-26 re-tiling picked the pair that
/// leaves that product where it was — so the widened grid costs no texels, no
/// `D32Float` memory and no allocation change, only per-tile resolution.
pub const SHADOW_TILE: u32 = 768;

/// Root cells across the shadow atlas.
///
/// At least [`SHADOW_CASCADES`], which is what keeps the cascades in the *top
/// row* — see `crcbl_render::shadow::tile_origin`, and the cascade goldens,
/// which are what say the arrangement survived a change to the grid's shape.
///
/// Their origins move whenever this or [`SHADOW_TILE`] does, so a change to
/// either is a change every golden of a shadowed scene has to be re-blessed
/// through; what the bound protects is the *arrangement*, not the texels.
///
/// **No shader reads it.** It sizes the image and it is the root order
/// `crcbl_render::shadow::AtlasAllocator` subdivides, both of which are host
/// facts; the sampling side reads a rectangle out of
/// [`FrameUniforms::shadow_atlas_rect`] and knows nothing about a grid. It lives
/// here beside [`SHADOW_TILE`], which the shader does read, because the two
/// multiply to the extent and picking one without the other is how the atlas
/// changes size by accident.
pub const SHADOW_ATLAS_COLUMNS: u32 = 4;

/// Root cells down it.
///
/// A grid rather than one row: a point light is [`SHADOW_POINT_FACES`] tiles of
/// exactly this kind, and a row long enough to hold them beside the cascades
/// would be an image wider than some devices' limit. Read by no shader, on
/// [`SHADOW_ATLAS_COLUMNS`]' terms.
pub const SHADOW_ATLAS_ROWS: u32 = 4;

/// Slots the shadow atlas has: [`SHADOW_CASCADES`] for the sun and
/// [`SHADOW_LIGHT_TILES`] for the lights that fit.
///
/// A **slot** is one map — one matrix of [`FrameUniforms::light_view_proj`] or
/// [`FrameUniforms::shadow_view_proj`], and one row of
/// [`FrameUniforms::shadow_atlas_rect`], which is what this sizes. Where that
/// map lives in the image is the rectangle rather than the index, which is what
/// lets one map be a different size from the next;
/// `crcbl_render::shadow::AtlasAllocator` is what decides it.
pub const SHADOW_ATLAS_TILES: usize = SHADOW_CASCADES + SHADOW_LIGHT_TILES;

/// The shadow filters [`FrameUniforms::shadow_filter`] selects between, in the
/// order the block's lanes number them: a mode is this array's index.
///
/// * `pcss` — topic 45's ninth, tenth and eleventh decisions
///   together: a blocker search sizes the sun's rotated disc per fragment, and
///   a punctual map takes that disc at its fixed reach. **What ships**, and
///   what every golden in this workspace was blessed under.
/// * `disc` — the same rotated disc at the fixed reach for the sun as well, so
///   no blocker search runs and no penumbra widens with its caster's height.
/// * `box` — the 3×3 hardware-PCF box the ninth decision replaced.
///
/// `mesh.slang` spells each name as a `SHADOW_FILTER_<NAME>` constant whose
/// value is that index, and `crcbl_render::shadow::Filter` spells them again
/// for the console. Two tests hold the three spellings together: this module's
/// `the_shader_names_a_constant_for_every_filter_this_module_lists` and that
/// module's `the_variable_names_are_the_filters_labels`.
pub const SHADOW_FILTERS: [&str; 3] = ["pcss", "disc", "box"];

/// How far in front of a cascade's near plane still writes depth, in world
/// units.
///
/// A caster standing between the sun and a cascade's sphere is outside the
/// sphere and must still darken what is inside it, so
/// `crcbl_render::shadow::cascade_matrix` pulls the light's box back this far —
/// which is where the number is spent, and that module's `CASTER_REACH` takes
/// it from here rather than declaring a second copy.
///
/// **The sampling side reads it too**, which is why it lives here rather than
/// there: a cascade of radius `r` is an orthographic box `2 r + this` deep, and
/// `mesh.slang`'s `sun_penumbra_texels` needs exactly that factor to turn a
/// difference of two shadow-clip depths back into the metres a penumbra is
/// measured in. Two copies of it would put the blocker search and the matrix it
/// is inverting on different numbers, and the picture that produces is a
/// penumbra scaled wrongly rather than anything that looks like a bug.
/// The depth one tile of the shadow atlas is reset to before it is redrawn.
///
/// The reversed-Z far plane — `crcbl_hal::depth::CLEAR` — and this crate
/// declares it because `mesh.slang`'s `depthClearVertexMain` writes it: a pass
/// that keeps some tiles and redraws others cannot clear one tile through the
/// attachment's load operation, so the tiles it does redraw are reset by a
/// primitive covering each of them. A clear quad and a load-operation clear that
/// disagreed would leave a held tile and a redrawn one answering differently
/// where nothing was drawn, which is a shadow that appears and disappears with
/// the cadence.
pub const SHADOW_ATLAS_CLEAR_DEPTH: f32 = 0.0;

pub const SHADOW_CASTER_REACH: f32 = 40.0;

/// Every descriptor binding `mesh.slang` declares in set 0, ascending.
///
/// **A list rather than a count, because the numbers are not contiguous** — the
/// shader leaves gaps where bindings were retired, and a consumer that assumed
/// `0..N` would cover descriptors the module does not declare and miss the ones
/// it does.
///
/// This exists because a *hand-written* copy of this table is a real thing in
/// the tree: `crcbl`'s `forward_e2e::depth_probe` drives the module directly
/// rather than through `ForwardRenderer`, so it builds the whole bind group
/// layout itself. Nothing held the two together, and on 2026-09-01 the
/// contact-shadow channel arrived at binding 28, the probe's table did not gain
/// it, and three of its tests **segfaulted** on lavapipe and WARP — the layout
/// left a declared descriptor uncovered, which is supposed to be refused at
/// pipeline creation and is not on a software adapter. Nothing named the
/// binding; nothing named anything.
///
/// The test below holds this constant to the shader, and the probe holds its
/// own table to this constant. So a binding added to `mesh.slang` and nowhere
/// else fails here first, under a plain `cargo test`, on a machine with no GPU.
pub const DECLARED_BINDINGS: [u32; 22] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 15, 16, 20, 21, 22, 23, 25, 26, 27, 28, 29, 30, 31,
];

const _: () = assert!(
    (SHADOW_ATLAS_COLUMNS * SHADOW_ATLAS_ROWS) as usize == SHADOW_ATLAS_TILES,
    "every root cell of the atlas is one slot's, and every slot has a cell to \
     take: an atlas short of a cell is a map the allocator cannot place, and one \
     over is texels nothing can ever write"
);

const _: () = assert!(
    SHADOW_ATLAS_COLUMNS as usize >= SHADOW_CASCADES,
    "the cascades are the first tiles and are in the top row; a grid narrower \
     than the cascade count wraps one of them onto the next row and moves the \
     texels every cascade golden was blessed from"
);

const _: () = assert!(
    SHADOW_LIGHT_TILES >= SHADOW_POINT_FACES,
    "a point light's six faces have to fit in the light region at all, or the \
     budget refuses every point light there can ever be"
);

/// Bytes in the frame uniform block.
///
/// One `float4x4` (64), two `float4` (16 each), [`SHADOW_CASCADES`] more
/// `float4x4`, two closing `float4`, a `uint4`, [`SHADOW_LIGHT_TILES`] more
/// `float4x4`, the irradiance clipmap's [`PROBE_VOLUME_SIZE`] header, the LOD and
/// fog rows, the sky's three spherical-harmonic rows, the previous frame's
/// `float4x4`, the vertex pool's `uint4`, [`SHADOW_ATLAS_TILES`] `float4` of
/// atlas rectangles and the shadow filter's closing `uint4`. Checked against the
/// `Offset` decorations `slangc` emits by this module's
/// `the_uniform_block_matches_the_offsets_slangc_emits`.
pub const FRAME_UNIFORMS_SIZE: usize = 96
    + 64 * SHADOW_CASCADES
    + 48
    + 64 * SHADOW_LIGHT_TILES
    + PROBE_VOLUME_SIZE
    + 16
    + 32
    + 48
    + 64
    + 16
    + 16 * SHADOW_ATLAS_TILES
    + 16;

/// Where [`FrameUniforms::sky_sh_r`] starts in the block
/// [`FrameUniforms::to_bytes`] writes, in bytes.
///
/// [`FRAME_UNIFORMS_SIZE`]'s own running sum, stopped at the sky's first row —
/// every member [`FrameUniforms::to_bytes`] writes ahead of `sky_sh_r`, in the
/// `std140` order that function walks.
///
/// Named because a second consumer arrived — `crcbl_render`'s
/// `an_atmosphere_writes_the_luts_own_ambient_term` reads these rows back out of
/// a frame block the renderer wrote — and a copy of the arithmetic in that
/// crate would be a second place for the layout to drift. Pinned against the
/// `Offset` decorations `slangc` emits by
/// `the_uniform_block_matches_the_offsets_slangc_emits`, which walks the whole
/// block and would report a gap either side of this row.
pub const SKY_SH_R_OFFSET: usize =
    192 + 64 * SHADOW_CASCADES + 64 * SHADOW_LIGHT_TILES + PROBE_VOLUME_SIZE;

/// Bytes per [`GpuInstance`], and the stride of the instance storage buffer.
///
/// Two `float4x4` (64 each), six `uint` (4 each), then the six scalar `float`s
/// of [`GpuInstance::bounds_min`] and [`GpuInstance::bounds_max`]. The fields
/// sum to a multiple of the transform's 16-byte alignment, which is what makes
/// the record the same size on all four targets: `std430`, WGSL and MSL round a
/// struct up to its alignment and DXIL's structured-buffer stride does not, so
/// a record whose fields stopped short of that multiple would need its tail
/// declared as padding. Checked against the `ArrayStride` and the `Offset`
/// decorations `slangc` emits by this module's
/// `the_instance_layout_matches_the_offsets_slangc_emits`.
pub const INSTANCE_STRIDE: usize = 176;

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

/// Bytes per [`GpuMaterial`], and the stride of the material-table storage
/// buffer.
///
/// One `float4` and then sixteen scalar words, no padding at all: eighty is
/// already a multiple of the `float4`'s sixteen. Checked against the
/// `ArrayStride` and the `Offset` decorations `slangc` emits by this module's
/// `the_material_layout_matches_the_offsets_slangc_emits`.
///
/// # Sixty-four was topic 43 §2's number, and the specular words are the rest
///
/// That section's table sizes the row at 64 bytes for "four page rows … plus
/// the alpha cutoff and flags", and the four page rows are what make the
/// arithmetic tight. Written as four separate `uint`s the row wants eighteen
/// words — 72, which `std430` rounds to 80 — so the four layer indices ride
/// **two per word**, sixteen bits each — `color_normal_pages` and
/// `mro_emissive_pages` as `shaders/mesh.slang` names them, four plain fields on
/// this side. A page layer index is bounded by the device's maximum array
/// layers, which no target this engine runs on reports above a few thousand, so
/// sixteen bits is not a limit anybody reaches — and it is the same trick the
/// vertex stream is built out of, with the same kind of unpack beside it in the
/// shader.
///
/// **The last sixteen bytes are glTF's dielectric specular**:
/// [`GpuMaterial::specular_f0`] and [`GpuMaterial::specular_f90`], which
/// `KHR_materials_specular` and `KHR_materials_ior` feed. The sixty-four were
/// spent, so they are **appended**, and every earlier member's offset is where
/// it was — a reader of the row that predates them reads the same bytes it
/// always did, one stride further apart.
pub const MATERIAL_STRIDE: usize = 80;

/// The largest page layer index [`GpuMaterial`] can carry, since the four
/// indices ride sixteen bits each — see [`MATERIAL_STRIDE`].
///
/// [`GpuMaterial::to_bytes`] saturates at this rather than truncating: a
/// truncated index names some *other* layer and shades a surface with a texture
/// nobody chose, where a saturated one names a layer the page almost certainly
/// does not have and is refused by
/// [`ForwardRenderer::with_scene`](https://docs.rs/crcbl-render), which checks
/// every row against the page's length.
///
/// **One short of what the half holds, and that one is
/// [`GpuMaterial::NO_PAGE`].** The saturation target has to be an index the
/// renderer's row check *refuses*, and `NO_PAGE` is the one value that check
/// exempts: were an out-of-range index to saturate onto it, a caller's mistake
/// would arrive at the device as "this material has no texture" and shade a
/// surface white instead of being reported. So the sentinel sits at the top of
/// the half and the largest real layer sits one below it.
pub const MAX_PAGE_LAYER: u32 = 0xFFFE;

/// The mask that recovers one page layer from the half of the word it rides in
/// — see [`MATERIAL_STRIDE`], which is where the pairing is argued.
///
/// Sixteen bits and **not** [`MAX_PAGE_LAYER`], which is one short of them: the
/// half has to give [`GpuMaterial::NO_PAGE`] back unchanged, and a mask of
/// `MAX_PAGE_LAYER` would clear the sentinel's low bit and decode every
/// untextured row as layer `0xFFFE`.
const PAGE_HALF_MASK: u32 = 0xFFFF;

/// Bytes in one draw's constant block.
///
/// One `uint` and three more of padding. `std140` requires a uniform block's
/// size to be a multiple of 16, and the padding is in the shader struct rather
/// than implied so that both sides write the same number — see
/// `DrawConstants` in `shaders/mesh.slang`.
pub const DRAW_CONSTANTS_SIZE: usize = 16;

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

/// The frame's non-geometry inputs, matching `struct FrameUniforms` in
/// `shaders/mesh.slang`.
///
/// Every matrix is stored the way [`glam::Mat4::to_cols_array`] produces it;
/// see that shader's header for why no transpose is needed on the way in.
///
/// [`glam::Mat4::to_cols_array`]: https://docs.rs/glam
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameUniforms {
    /// World → clip, column-major. Reversed-Z: `1.0` at the near plane, `0.0`
    /// at infinity.
    pub view_proj: [f32; 16],
    /// World-space eye position in `xyz`.
    pub camera_position: [f32; 4],
    /// Flat ambient term in `rgb`, and the normals view's switch in `w`.
    ///
    /// **Not a light and not a row.** It stands in for the bounces the direct
    /// terms do not carry, so it has no position, no froxel and no shadow. The
    /// sun sat beside it here as a direction and a colour until
    /// topic 44's light list existed; it is
    /// [`GpuLight`](crate::light::GpuLight) row now, and the shader has no
    /// special case for it.
    ///
    /// `w` is [`NORMALS_VIEW_OFF`](Self::NORMALS_VIEW_OFF) or
    /// [`NORMALS_VIEW_ON`](Self::NORMALS_VIEW_ON), and those two constants carry
    /// the account of why the switch rides in this lane rather than in one of its
    /// own.
    pub ambient: [f32; 4],
    /// World → cascade `i`'s shadow clip, column-major, one per cascade.
    ///
    /// Read by the **fragment** stage, to put a shaded point back into the
    /// shadow map's space. The shadow pass itself does not read it: it binds a
    /// second copy of this whole block whose [`view_proj`](Self::view_proj) *is*
    /// the cascade matrix, so the depth-only pipeline runs the same vertex and
    /// mesh stages as the colour pass rather than a second transform path that
    /// could disagree with it.
    pub shadow_view_proj: [[f32; 16]; SHADOW_CASCADES],
    /// Component `i` is how far from the eye cascade `i` reaches, in world
    /// units. Components past [`SHADOW_CASCADES`] are unread.
    pub cascade_far: [f32; 4],
    /// `x`, `y`: one shadow-atlas texel in `u` and in `v`. `z`: the constant
    /// depth bias the **cascades** compare with. `w`: the normal-offset
    /// coefficient beside it — how far along its own geometric normal a
    /// receiver is moved before the lookup, per unit of `sin(acos(Ng·L))`.
    ///
    /// Both texel sizes are carried even where the grid is square and they are
    /// equal: the shader's kernel steps in tile space and scales back by
    /// [`SHADOW_ATLAS_COLUMNS`] and [`SHADOW_ATLAS_ROWS`], and the grid stops
    /// being square the moment a point light's six tiles arrive.
    ///
    /// The two are the sun's alone. A spot's map is a perspective projection
    /// whose depth precision is distributed nothing like a cascade's, so it
    /// carries its own pair as shader constants — see `punctual_visibility` in
    /// `shaders/mesh.slang`, which is where that is argued.
    pub shadow_params: [f32; 4],
    /// The froxel grid's extent: `x` froxels across the screen, `y` down it, `z`
    /// depth slices, `w` unread padding `std140` aligns a vector to sixteen
    /// bytes with.
    ///
    /// Everything else about the split — the tile size, the slice count for a
    /// perspective camera, the depth range and the exponential distribution over
    /// it — is a constant [`crate::light`] and the two shaders each declare, so
    /// there is nothing here for them to disagree about. `z` is
    /// [`CLUSTER_DEPTH_SLICES`](crate::light::CLUSTER_DEPTH_SLICES) for a
    /// perspective camera and `1` for an orthographic one, which has no view
    /// depth to slice by.
    ///
    /// This slot held topic 25's selection numbers until the light
    /// list arrived, and **no shader had read them since hysteresis landed**:
    /// the projection moved into `draw_gen.slang`, which owns the state it
    /// needs, and `mesh_cluster.slang`'s amplification stage reads that pass's
    /// answer rather than the numbers. A dead vector in a block every pipeline
    /// binds is not somewhere to leave a value nothing reads.
    pub cluster_grid: [u32; 4],
    /// World → **light tile** `i`'s shadow clip, column-major, one per tile of
    /// the atlas's light region.
    ///
    /// Perspective and reversed-Z, unlike [`shadow_view_proj`](Self::shadow_view_proj)
    /// above: a spot is a cone and a cone is a frustum, and a point light's face
    /// is a 90° one.
    /// `crcbl_render::shadow::spot_matrix` and `point_matrix` build them and
    /// `crcbl_render::shadow::Selection` decides whose they are; a tile no light
    /// holds carries whatever was last written there and is read by nothing,
    /// because the rows that would name it carry
    /// [`NO_SHADOW_TILE`](crate::light::NO_SHADOW_TILE).
    ///
    /// **Indexed by tile rather than by light**, which is what lets one light own
    /// six of them: [`GpuLight::shadow_tile`](crate::light::GpuLight::shadow_tile)
    /// carries the *first* of a light's tiles and a point light's faces are the
    /// [`SHADOW_POINT_FACES`] entries from there.
    ///
    /// **Last in the block rather than beside the cascades**, so adding it moved
    /// no existing member's offset — which is what let the cascade goldens stay
    /// byte-identical across the change that introduced it.
    pub light_view_proj: [[f32; 16]; SHADOW_LIGHT_TILES],
    /// Topic 50's irradiance grid: where the probes
    /// are, how far apart, and how many.
    ///
    /// The rows themselves are a storage buffer of
    /// [`GpuProbe`](crate::probe::GpuProbe) — only the header rides here, on
    /// [`cluster_grid`](Self::cluster_grid)'s terms, because a fragment needs it
    /// before it knows which row to fetch.
    ///
    /// **[`ProbeVolume::default`] is a grid of nothing**, and the whole feature
    /// is additive: a scene with no probes evaluates to exactly zero and skips
    /// the gather using the volume's zero total. See [`crate::probe`].
    ///
    /// **The members after it were appended**, for
    /// [`light_view_proj`](Self::light_view_proj)'s reason exactly: no existing
    /// member's offset moved, so every golden blessed before each of them
    /// existed still matches. The clipmap is the one change that could not keep
    /// that discipline — this member grew from three `std140` rows to
    /// [`PROBE_VOLUME_SIZE`] and moved every member after it — and no golden
    /// moved anyway, because the offsets are a contract between this struct and
    /// `mesh.slang`'s block, and the two changed together.
    ///
    /// [`ProbeVolume::default`]: crate::probe::ProbeVolume::default
    pub probes: ProbeVolume,
    /// Topic 25's selection numbers, the same four lanes
    /// [`crate::draw_gen::Params::lod_params`] carries: `x` is how many pixels
    /// one unit of length subtends one unit from the eye, `y` is the budget an
    /// unexpanded group's projected error must exceed to expand, `z` is the
    /// budget an expanded one is held down to before it collapses again, and `w`
    /// is unread padding.
    ///
    /// **Written for the screen-error heatmap and read by that alone.**
    /// `mesh_cluster.slang`'s mesh stage projects a cluster's producing group's
    /// error itself under [`HEATMAP_VIEW_ON`](Self::HEATMAP_VIEW_ON) and anchors
    /// the ramp on the two budgets; `mesh.slang` declares the row and never
    /// reads it, because the two files are one buffer.
    ///
    /// This is the *same* pair `draw_gen.slang` judged the cut against, not a
    /// second derivation: `crcbl_render::ForwardRenderer` computes them once a
    /// frame and writes them into both blocks. An overlay drawn against numbers
    /// the selection did not use is one nobody can hold against the picture.
    ///
    /// **Last in the block**, for [`probes`](Self::probes)' reason exactly: no
    /// existing member's offset moves, so every golden blessed before this
    /// member existed still matches.
    pub lod_params: [f32; 4],
    /// Exponential height fog: `x` the density at the reference height, per
    /// world unit of travel; `y` the height over which that density falls by a
    /// factor of `e`; `z` the reference height itself, in world units; `w`
    /// unread padding.
    ///
    /// **Zero density is exactly no fog**, not nearly none. The optical depth
    /// is then exactly zero, [`crate::fog::transmittance`] of zero is exactly
    /// one, and `mesh.slang` composites as `lit * t + fog * (1 - t)` rather
    /// than as a `lerp` — which at `t = 1` is `lit + (fog - lit)` and is *not*
    /// `lit` for an HDR value far from the fog colour. So the feature's off
    /// value preserves the old frame exactly, on [`probes`](Self::probes)'
    /// terms, and every golden blessed before fog existed still matches.
    ///
    /// `crcbl_render::ForwardRenderer::set_fog` is what writes it, and
    /// [`crate::fog`] is the arithmetic both sides run.
    ///
    /// **Last in the block**, on [`lod_params`](Self::lod_params)' terms.
    pub fog_params: [f32; 4],
    /// The radiance fog scatters towards the eye, in `rgb`; `w` unread padding.
    ///
    /// Pre-tonemap and unclamped, like everything else this pass produces: it
    /// is a radiance and not a display colour, so a bright sky's fog is allowed
    /// to be above one and the bloom chain is allowed to see it.
    ///
    /// Read only through [`fog_params`](Self::fog_params)'s density, so its
    /// value is unobservable while that density is zero.
    pub fog_color: [f32; 4],
    /// The red channel of the sky's L1 irradiance, as
    /// [`GpuProbe::sh_r`](crate::probe::GpuProbe::sh_r) packs one: the linear
    /// band in `xyz` and the constant band in `w`, so the shader evaluates it
    /// as `dot(row, float4(N, 1))` with no shuffle.
    ///
    /// A distant environment reaches a diffuse surface in exactly this shape,
    /// which is why the sky and the irradiance grid share it — `mesh.slang`
    /// adds the two, rather than choosing between them.
    /// [`crate::sky::SkyGradient::irradiance`] is what produces the three rows
    /// and `crcbl_render::ForwardRenderer::set_sky` is what writes them.
    ///
    /// **Zero is exactly off**, on [`fog_params`](Self::fog_params)' terms: the
    /// three dot products are zero, so the sum the ambient term starts from is
    /// the one it was before a sky existed, bit for bit.
    ///
    /// **Last in the block**, on [`lod_params`](Self::lod_params)' terms.
    pub sky_sh_r: [f32; 4],
    /// The green channel of the same, on [`sky_sh_r`](Self::sky_sh_r)'s terms.
    pub sky_sh_g: [f32; 4],
    /// The blue channel of the same, on [`sky_sh_r`](Self::sky_sh_r)'s terms.
    pub sky_sh_b: [f32; 4],
    /// World → clip **as the previous frame's camera saw it**, column-major:
    /// the camera-side twin of
    /// [`GpuInstance::previous_transform`](GpuInstance::previous_transform).
    ///
    /// A rigid body's motion vector is made of exactly two things — where the
    /// object went and where the viewer went — and this is the second.
    /// `mesh.slang`'s `motion_vector` is what subtracts them, and its docs carry
    /// the convention the result is in.
    ///
    /// **`crcbl_render::ForwardRenderer` owns the advance**, once per frame at
    /// the boundary `crcbl_render::InstancePool::rotate` settles a transform's
    /// previous value on. The first frame carries its own
    /// [`view_proj`](Self::view_proj): a camera that has not moved yet has not
    /// moved, and a zero matrix here would put every pixel of the first frame in
    /// motion.
    ///
    /// **Last in the block**, on [`lod_params`](Self::lod_params)' terms.
    pub previous_view_proj: [f32; 16],
    /// Where the vertex pool's **attribute** region begins, as a `uint` index
    /// into the pool read as words; `yzw` unread padding `std140` aligns a
    /// vector to sixteen bytes with.
    ///
    /// Topic 43 §2's two streams live in one buffer:
    /// the first [`POSITION_STRIDE`] bytes per vertex of positions, then
    /// [`ATTRIBUTE_STRIDE`] bytes per vertex of attributes. A vertex `v`'s
    /// position is at word `3 v` and its attributes at word `x + 5 v`, which
    /// is the only thing a shader cannot derive for itself — the boundary is
    /// the pool's capacity, and a shader has never been told that.
    ///
    /// **One number for the whole pool, not one per mesh**, and that is what
    /// makes it right for a skinned instance too: `GpuInstance::base_vertex`
    /// overrides which vertices a draw reads, and both regions are addressed
    /// off the same override with no second field to keep in step.
    ///
    /// [`MeshPool::attribute_base`](https://docs.rs/crcbl-render) is what
    /// computes it, and the skinning dispatch is handed the same number through
    /// [`skinning::Params::attribute_base`](crate::skinning::Params::attribute_base)
    /// because that pass binds no frame block.
    ///
    /// **Last in the block**, on [`lod_params`](Self::lod_params)' terms: no
    /// existing member's offset moves.
    pub vertex_pool: [u32; 4],
    /// Where atlas slot `i`'s map is in the shadow atlas: a scale into the
    /// image in `xy` and an offset in `zw`, so a point `t` of that map's own
    /// `0..1` space is at `zw + t * xy`.
    ///
    /// **This is what replaced a tile index into a fixed grid**, which is
    /// topic 45's atlas rung: a slot's map used to be a cell of
    /// an [`SHADOW_ATLAS_COLUMNS`] by [`SHADOW_ATLAS_ROWS`] grid the shader
    /// derived from the index, so every map was one size and could only be that
    /// size. Reading the rectangle instead lets a far or small light take a
    /// halving of a cell with no second sampling path anywhere —
    /// `mesh.slang`'s `atlas_uv` and `atlas_step` are the whole of the reading
    /// side.
    ///
    /// Indexed by **slot** rather than by light, on
    /// [`light_view_proj`](Self::light_view_proj)'s terms exactly: the cascades
    /// are the first [`SHADOW_CASCADES`] rows and a light's tile index plus
    /// `SHADOW_CASCADES` is its own. `crcbl_render::shadow::Selection` fills
    /// them out of `crcbl_render::shadow::AtlasAllocator`.
    ///
    /// A slot no map was rendered into carries a **zero** rectangle, which
    /// nothing reads for `light_view_proj`'s reason — the rows that could name
    /// one carry [`NO_SHADOW_TILE`](crate::light::NO_SHADOW_TILE) — and which
    /// says "empty" plainly in a block dumped for debugging.
    ///
    /// **Last in the block**, on [`lod_params`](Self::lod_params)' terms.
    pub shadow_atlas_rect: [[f32; 4]; SHADOW_ATLAS_TILES],
    /// Which shadow filter each side of the comparison seam runs: `x` the near
    /// side's mode, `y` the far side's, `z` the seam's column in pixels and `w`
    /// unread padding.
    ///
    /// A mode is an index into [`SHADOW_FILTERS`] and `mesh.slang`'s
    /// `shadow_filter_mode` is the only reader — a fragment left of `z` takes
    /// `x` and one at or past it takes `y`.
    /// `crcbl_render::shadow::Filter` is the host's spelling of the set and
    /// `crcbl_render::split::halves` is what counts the column.
    ///
    /// **All zeroes is the frame that ships**: one mode in both lanes and a
    /// zero column is a frame comparing nothing, and mode zero is the filter
    /// every golden in this workspace was blessed under. So a writer that has
    /// never heard of this row draws the picture it drew before the row
    /// existed.
    ///
    /// **Last in the block**, on [`lod_params`](Self::lod_params)' terms.
    pub shadow_filter: [u32; 4],
}

impl FrameUniforms {
    /// [`ambient`](Self::ambient)`.w` for the shaded picture — the ordinary
    /// frame, and what every writer of this block carried before the normals
    /// view existed.
    ///
    /// **Zero is why the switch is in this lane.** `mesh.slang`'s fragment stage
    /// needed one spare scalar in a block that is already laid out, and the
    /// alternatives each cost something this does not:
    ///
    /// * [`camera_position`](Self::camera_position)`.w` is the other lane the
    ///   shader documents as unused, and every writer sets it to `1.0` — so a
    ///   switch there would have turned the debug view on for every frame the
    ///   engine has ever drawn.
    /// * A `float4` of its own at the end of the block moves no existing
    ///   member's offset, which is the precedent
    ///   [`light_view_proj`](Self::light_view_proj) and [`probes`](Self::probes)
    ///   set — but this struct is also built field-by-field, with no `..default`
    ///   spread, by `crates/crcbl/tests/forward_e2e/depth_probe.rs`, and a new
    ///   member stops that compiling.
    ///
    /// A lane every writer already leaves at exactly zero is the one change that
    /// costs nothing at either end.
    pub const NORMALS_VIEW_OFF: f32 = 0.0;

    /// [`ambient`](Self::ambient)`.w` for the normals view: `mesh.slang`'s
    /// fragment stage writes the **world-space** surface normal as
    /// `n * 0.5 + 0.5` instead of shading, so +X reads red, +Y green and +Z blue
    /// and an inverted face reads the complement of the colour it should have.
    ///
    /// The shader compares against half way between this and
    /// [`NORMALS_VIEW_OFF`](Self::NORMALS_VIEW_OFF) rather than for equality —
    /// see its `NORMALS_VIEW` — because a float lane is no place for an
    /// `==`. `crcbl_render::ForwardRenderer::set_normals_view` is what writes it.
    pub const NORMALS_VIEW_ON: f32 = 1.0;

    /// [`ambient`](Self::ambient)`.w` for the LOD view: `mesh_cluster.slang`'s
    /// mesh stage replaces each cluster's vertex colour with a hue chosen by the
    /// DAG level that cluster was decimated to, and `mesh.slang`'s fragment
    /// stage passes it through unshaded.
    ///
    /// **Two sentinels in one lane**, so the shader tests this threshold before
    /// the normals one — a `2.0` clears both. The two indirect paths have no
    /// per-cluster level at all and draw one flat grey, which is the difference
    /// this view exists to show: cluster LOD selects across a single mesh and
    /// per-instance LOD cannot.
    ///
    /// `crcbl_render::ForwardRenderer::set_lod_view` is what writes it.
    pub const LOD_VIEW_ON: f32 = 2.0;

    /// [`ambient`](Self::ambient)`.w` for the **screen-error heatmap**, the LOD
    /// tint's sibling: `mesh_cluster.slang`'s mesh stage replaces each cluster's
    /// vertex colour with a ramp position taken from the projected error the LOD
    /// selection judged that cluster's producing group on, and `mesh.slang`'s
    /// fragment stage passes it through unshaded exactly as it does the tint.
    ///
    /// **Three sentinels in one lane now**, and the shader tests them outermost
    /// first — a `3.0` clears all three thresholds, so the heatmap's has to win.
    /// `the_heatmap_view_threshold_lies_above_the_lod_view` is what holds the
    /// interleaving.
    ///
    /// The tint says which level a patch came from; this says how close that
    /// patch is to the budget that would change it. Both are mesh-path only, for
    /// the same reason: the two indirect paths select one level per *instance*
    /// and have no per-cluster number of either kind — `mesh.slang`'s vertex
    /// stage writes one flat grey and the difference is the comparison.
    ///
    /// `crcbl_render::ForwardRenderer::set_heatmap` is what writes it.
    pub const HEATMAP_VIEW_ON: f32 = 3.0;

    /// [`ambient`](Self::ambient)`.w` for the **occlusion view**: `mesh.slang`'s
    /// fragment stage draws the ambient-occlusion channel alone as grey instead
    /// of shading, one white and fully occluded black.
    ///
    /// **Four sentinels in one lane now**, and this is the outermost — a `4.0`
    /// clears every threshold below it, so the shader has to test this one
    /// first. `the_occlusion_view_threshold_lies_above_the_heatmap` holds the
    /// interleaving.
    ///
    /// Unlike the tint and the heatmap this is a **fragment**-stage view and
    /// costs the geometry stages nothing to produce, so it works on every
    /// `GeometryPath` rather than on the mesh-shader one alone. What it draws on
    /// a frame without `RenderEffects::AMBIENT_OCCLUSION` is white, because that
    /// is the 1×1 image the renderer binds in place of a computed channel — the
    /// shader's own branch says why that is the honest answer rather than a gap.
    ///
    /// `crcbl_render::ForwardRenderer::set_occlusion_view` is what writes it.
    pub const OCCLUSION_VIEW_ON: f32 = 4.0;

    /// [`ambient`](Self::ambient)`.w` for the **motion view**: `mesh.slang`'s
    /// fragment stage draws the motion vector it is about to write into its
    /// third target, stretched by [`MOTION_VIEW_SCALE`] and centred on grey,
    /// instead of shading.
    ///
    /// **It clears every threshold below it**, so the shader has to test it
    /// before all of them.
    /// `the_motion_view_threshold_lies_above_the_occlusion_view` holds the
    /// interleaving. It is no longer the outermost — see
    /// [`BENT_NORMAL_VIEW_ON`](Self::BENT_NORMAL_VIEW_ON).
    ///
    /// A **fragment**-stage view like the occlusion one, so it draws on every
    /// `GeometryPath` rather than on the mesh-shader path alone: both geometry
    /// stages emit the two clip positions the subtraction needs.
    ///
    /// **It is the motion-vector target's only observer today.** Nothing reads
    /// the attachment yet — TAA
    /// (`docs/backlog/rendering-temporal-passes.md`) is the first pass that
    /// will — so this view is what says the subtraction is the right one, and
    /// `crates/crcbl/tests/mesh_e2e/motion.rs` is what reads it.
    ///
    /// `crcbl_render::ForwardRenderer::set_motion_view` is what writes it.
    pub const MOTION_VIEW_ON: f32 = 5.0;

    /// [`ambient`](Self::ambient)`.w` for the **bent-normal view**:
    /// `mesh.slang`'s fragment stage draws the direction the occlusion channel
    /// carries beside its scalar, as `n * 0.5 + 0.5`, instead of shading.
    ///
    /// **The outermost sentinel now**, and this is the one the shader has to
    /// test first — it clears every threshold below it.
    /// `the_bent_normal_view_threshold_lies_above_the_motion_view` holds the
    /// interleaving.
    ///
    /// It draws the **channel** and not the shading's use of it, which is the
    /// occlusion view's rule: a fragment the gather had no direction for reads
    /// as the mid grey the zero sentinel encodes to, and a frame drawing
    /// without `RenderEffects::AMBIENT_OCCLUSION` is that grey everywhere,
    /// because the 1×1 image the renderer binds in place of a computed channel
    /// holds `crcbl_shaders::ssao::BENT_NORMAL_NONE` in all three of those
    /// channels.
    ///
    /// A **fragment**-stage view like the occlusion and motion ones, so it
    /// draws on every `GeometryPath`.
    ///
    /// `crcbl_render::ForwardRenderer::set_bent_normal_view` is what writes it.
    pub const BENT_NORMAL_VIEW_ON: f32 = 6.0;

    /// [`ambient`](Self::ambient)`.w` for the **cascade view**: `mesh.slang`'s
    /// fragment stage shades the picture as it always does and then multiplies
    /// it by [`CASCADE_TINTS`] of the cascade this fragment's sun shadow was
    /// sampled from, blended across the cross-fade band.
    ///
    /// **Negative, and that is the whole design.** Every sentinel above draws
    /// something *instead of* the shaded picture, so they ascend and the shader
    /// tests the outermost first; this one keeps the shaded picture, so it can
    /// have no place in that ladder — a value above
    /// [`BENT_NORMAL_VIEW_ON`](Self::BENT_NORMAL_VIEW_ON) would clear every
    /// threshold below it and be caught by whichever replacing branch is tested
    /// first. Going the other way from
    /// [`NORMALS_VIEW_OFF`](Self::NORMALS_VIEW_OFF) clears nothing: the five
    /// branches in `mesh.slang` and the two overlays in `mesh_cluster.slang` all
    /// compare `>=` against a positive threshold, so a `-1.0` is skipped by
    /// every one of them without a second condition anywhere, and the tint is
    /// applied where the radiance is finished.
    /// `the_cascade_view_threshold_lies_below_every_replacing_view` holds the
    /// interleaving.
    ///
    /// A **fragment**-stage view like the occlusion, motion and bent-normal
    /// ones, so it draws on every `GeometryPath`. What it draws on a frame
    /// without `RenderEffects::SHADOWS` is the shaded picture in
    /// [`CASCADE_TINT_NONE`]'s neutral — the sun is not sampled through a
    /// cascade at all — which is the same honesty the occlusion view's white
    /// has.
    ///
    /// `crcbl_render::ForwardRenderer::set_cascade_view` is what writes it.
    pub const CASCADE_VIEW_ON: f32 = -1.0;

    /// The bytes a uniform buffer holds, in `std140` order.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; FRAME_UNIFORMS_SIZE] {
        // A function rather than a closure capturing the cursor, because the
        // integer member below is written through the *same* cursor and a
        // closure holding it would not let anything else touch it. One writer,
        // one order, and a member that moved shows up as a `debug_assert` rather
        // than as a silently shifted offset.
        fn put(bytes: &mut [u8], at: &mut usize, values: &[f32]) {
            for value in values {
                bytes[*at..*at + 4].copy_from_slice(&value.to_le_bytes());
                *at += 4;
            }
        }

        let mut bytes = [0u8; FRAME_UNIFORMS_SIZE];
        let mut at = 0usize;
        put(&mut bytes, &mut at, &self.view_proj);
        put(&mut bytes, &mut at, &self.camera_position);
        put(&mut bytes, &mut at, &self.ambient);
        for matrix in &self.shadow_view_proj {
            put(&mut bytes, &mut at, matrix);
        }
        put(&mut bytes, &mut at, &self.cascade_far);
        put(&mut bytes, &mut at, &self.shadow_params);
        // The one integer member, and it is written through the same running
        // cursor rather than at a computed offset: `std140` puts a `uint4`
        // exactly where a `float4` would go, and a second writer here is a
        // second place for the layout to drift.
        for value in self.cluster_grid {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        for matrix in &self.light_view_proj {
            put(&mut bytes, &mut at, matrix);
        }
        // The grid header, written by the type that owns its layout rather than
        // unpacked here: it is three `std140` rows with two padding lanes in
        // them, and a second spelling of that is a second place for it to drift.
        bytes[at..at + PROBE_VOLUME_SIZE].copy_from_slice(&self.probes.to_bytes());
        at += PROBE_VOLUME_SIZE;
        put(&mut bytes, &mut at, &self.lod_params);
        put(&mut bytes, &mut at, &self.fog_params);
        put(&mut bytes, &mut at, &self.fog_color);
        put(&mut bytes, &mut at, &self.sky_sh_r);
        put(&mut bytes, &mut at, &self.sky_sh_g);
        put(&mut bytes, &mut at, &self.sky_sh_b);
        put(&mut bytes, &mut at, &self.previous_view_proj);
        for value in self.vertex_pool {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        for rect in &self.shadow_atlas_rect {
            put(&mut bytes, &mut at, rect);
        }
        for value in self.shadow_filter {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        debug_assert_eq!(at, FRAME_UNIFORMS_SIZE);
        bytes
    }
}

/// How far the motion view stretches a motion vector before centring it on
/// grey, and `static const float MOTION_VIEW_SCALE` in `mesh.slang`.
///
/// Declared on both sides because a test reading the encoded picture has to
/// undo the encoding, and the shader is where it is applied. A motion of
/// `0.5 / MOTION_VIEW_SCALE` of the frame in one frame lands on the end of the
/// ramp; the `Rgba16Float` scene target carries anything past that unclamped.
/// `the_motion_view_scale_is_the_one_the_host_declares` holds the two equal.
///
/// **A pixel at rest encodes to one half in both channels, give or take one
/// half-float step**: the subtraction behind it is two multiplication chains
/// over equal inputs, not one, so it lands a last bit either side of zero and
/// the colour export rounds that into the step below one half. The shader's
/// copy carries the account, and `crates/crcbl/tests/mesh_e2e/motion.rs`'s
/// `REST_TOLERANCE` is that step measured.
pub const MOTION_VIEW_SCALE: f32 = 8.0;

/// What the cascade view multiplies the shaded picture by, one colour per
/// cascade, nearest first — and `static const float3 CASCADE_TINTS` in
/// `mesh.slang`.
///
/// Declared on both sides on [`MOTION_VIEW_SCALE`]'s terms exactly: the shader
/// applies it and a test reading the picture has to know what it is looking for,
/// so `crates/crcbl/tests/forward_e2e/shadow.rs` names the cascade a pixel came
/// from out of this array. `the_cascade_tints_are_the_ones_the_host_declares`
/// holds the two equal, and holds the length to [`SHADOW_CASCADES`] — a table
/// short of a cascade is a cascade whose tint the shader reads out of bounds.
///
/// **Warm near, cool far, and they separate on a channel rather than on
/// brightness.** Which of red and blue dominates survives the tonemap and
/// survives a surface that is already dark, where a pair of greys would put the
/// cascade boundary on the same axis as the scene's own shading.
pub const CASCADE_TINTS: [[f32; 3]; SHADOW_CASCADES] = [[1.0, 0.35, 0.35], [0.35, 0.55, 1.0]];

/// The tint a fragment no cascade covers keeps — white, so the picture there is
/// the shaded picture unchanged — and `static const float3 CASCADE_TINT_NONE` in
/// `mesh.slang`.
///
/// The two cases are a fragment facing away from the sun and one past the last
/// cascade's reach, and neither has a cascade to name. See [`CASCADE_TINTS`].
pub const CASCADE_TINT_NONE: [f32; 3] = [1.0, 1.0, 1.0];

/// What fraction of a cascade's reach the fade into the next one takes up, and
/// `static const float CASCADE_FADE_FRACTION` in `mesh.slang`.
///
/// Topic 45's eighth decision: the cascade switch is a band
/// rather than a step, so over the last of this much of a cascade's reach both
/// cascades are sampled and their answers mixed by distance. The shader's copy
/// carries the sweep the tenth came out of.
///
/// Declared here on [`CASCADE_TINTS`]' terms — a test that wants to stand a
/// fragment *inside* the band has to know how wide it is, and
/// `crates/crcbl/tests/forward_e2e/shadow.rs` is the one that does.
/// `the_cascade_fade_grows_towards_the_outer_cascade` holds the two equal.
pub const CASCADE_FADE_FRACTION: f32 = 0.1;

/// The standard deviation, in pixels, of the screen-space filter
/// `mesh.slang`'s specular antialiasing convolves the normal field with, and
/// `static const float SPECULAR_AA_SIGMA_PX` there.
///
/// Tokuyoshi and Kaplanyan, "Improved Geometric Specular Antialiasing" (I3D
/// 2019), and the paper's own value for the pixel filter's width.
/// Topic 44's rung 4 is the argument for the rung, and this
/// module's `the_specular_antialiasing_kernel_is_spelled_the_same_way` is what
/// holds this number and the shader's to each other.
pub const SPECULAR_AA_SIGMA_PX: f32 = 0.5;

/// The ceiling the same paper puts on the variance that kernel may add to the
/// lobe, and `static const float SPECULAR_AA_KAPPA` in `mesh.slang`.
///
/// Unclamped, a silhouette — where the interpolated normal turns through most
/// of a hemisphere inside one quad — would widen a polished surface to a fully
/// rough one and read as a grey rim. The paper's own value.
pub const SPECULAR_AA_KAPPA: f32 = 0.18;

/// One drawable object, matching `struct GpuInstance` in `shaders/mesh.slang`.
///
/// Topic 03 §3.2's instance record: "transform,
/// mesh id, material id, flags", plus the sector id its 2026-07-27 correction
/// adds. [`crcbl_render::InstancePool`] is what writes these, one storage buffer
/// element per instance, by delta upload.
///
/// # One of the five fields is reserved, and that is deliberate
///
/// [`GpuInstance::transform`] and [`GpuInstance::mesh`] are read by the vertex
/// stage, [`GpuInstance::material`] by the fragment stage the vertex stage
/// hands it to, and [`GpuInstance::flags`] by the cull pass. [`GpuInstance::sector`] is here
/// because **changing this layout after a shader, a cull pass and a draw
/// generator all index it is the expensive path**, and adding a field is the
/// cheap one now. Its own docs say which slice consumes it; it is not working
/// camera-relative rendering and should not be read as evidence that one
/// exists.
///
/// The material id was the other one until 2026-08, and what moved it was the
/// table it names: see [`GpuMaterial`], which is §3.2's factors *and* the
/// base-colour texture layer they multiply.
///
/// [`crcbl_render::InstancePool`]: https://docs.rs/crcbl-render
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuInstance {
    /// Model → **sector**, column-major, the way [`glam::Mat4::to_cols_array`]
    /// produces it.
    ///
    /// **Any affine transform**: rotation, translation and scale, non-uniform
    /// scale included. There is no rigidity obligation on a caller, because the
    /// mesh shaders take a normal through this matrix's *cofactor* matrix
    /// rather than through its 3×3 part — `normal_basis`, declared in both
    /// `mesh.slang` and `mesh_cluster.slang` and held to one spelling by
    /// `every_shader_that_transforms_a_normal_builds_it_with_one_function` below.
    /// So a scaled instance shades with a normal that is still perpendicular to
    /// its surface.
    ///
    /// This field used to *require* rigidity, on the grounds that the shader
    /// transformed normals with the bare 3×3. Nothing enforced it and the
    /// engine's own scenes broke it — `crcbl::screenshot`'s `Scene::Ao` trough
    /// and `Scene::Probes` room are each an open box under a non-uniform scale
    /// — so the shader learned the transform a normal actually needs instead.
    ///
    /// Sector-local and `f32` rather than world-space and `f64` because that is
    /// what makes delta upload survive camera motion: an object that does not
    /// move has a transform that does not change, whatever the camera does.
    /// See [`GpuInstance::sector`] for the half of that which is not built.
    ///
    /// [`glam::Mat4::to_cols_array`]: https://docs.rs/glam
    pub transform: [f32; 16],
    /// Where this instance was **last frame**: [`transform`] one frame behind,
    /// so a fragment can say where it came from.
    ///
    /// [`InstancePool`](https://docs.rs/crcbl-render) owns this the way it owns
    /// [`GpuInstance::LIVE`] — it writes the value whatever a caller passed,
    /// because the pool is what already holds the record's previous contents
    /// and a caller keeping its own copy is a copy to drift. On the frame an
    /// instance moves it holds the transform the instance moved *from*; on
    /// every other frame it equals [`transform`], which is zero motion, and
    /// that includes the frame the instance is created because a spawn did not
    /// travel from anywhere.
    ///
    /// **Nothing reads it yet, and that is the point of it being here.**
    /// Topic 43 §9: temporal antialiasing, temporal
    /// reflections, temporal upscaling, per-object motion blur and screen-space
    /// global illumination all want a motion vector, and a motion vector wants
    /// this and a target to write itself into that no pass here has. Reserving
    /// the slot is smaller than any one of those and unblocks all of them,
    /// where widening the record later moves every offset below it in four
    /// shader copies and re-blesses every golden.
    ///
    /// [`transform`]: GpuInstance::transform
    pub previous_transform: [f32; 16],
    /// Which mesh to draw: an index into the mesh table, whose entries are
    /// [`GpuMesh`].
    ///
    /// The vertex stage resolves this instance's base vertex through it, so an
    /// instance's geometry is decided by data the GPU reads rather than by the
    /// draw call — which is what lets one draw cover instances of different
    /// meshes, and what §3.3's cull pass needs in order to emit draws at all.
    ///
    /// [`MeshPool`](https://docs.rs/crcbl-render) is what hands these out and
    /// what keeps the table in step with them; an id whose mesh has been freed
    /// resolves to an entry that is all zeroes, which is the empty range rather
    /// than another mesh's.
    pub mesh: u32,
    /// Which material to shade with: an index into the material table, whose
    /// rows are [`GpuMaterial`].
    ///
    /// The vertex stage passes it to the fragment stage as a flat varying, and
    /// the fragment stage multiplies that row's [`GpuMaterial::base_color`]
    /// into the interpolated albedo, so two instances of the same mesh
    /// differing only here are two colours in one draw — which is the whole of
    /// what an id that indexes a table buys, and what nothing could observe
    /// while this was reserved.
    ///
    /// [`MaterialTable`](https://docs.rs/crcbl-render) is what hands these out.
    /// A row nothing has written is all zeroes, which is a **black** material
    /// rather than a harmless one: unlike a mesh id, whose zero entry is the
    /// empty range and draws nothing, there is no material value that means
    /// "no material", so every instance names one it was given.
    pub material: u32,
    /// Which sector [`GpuInstance::transform`] is relative to.
    ///
    /// **Reserved and unconsumed — this is not camera-relative rendering.** The
    /// 2026-07-27 correction's other half is a per-frame f64 sector→camera
    /// offset table that the vertex and cull shaders add, and that table does
    /// not exist. Until it does, every instance is in sector 0 and `transform`
    /// is a plain model → world matrix. The field is here now because the
    /// format is cheap to extend today and expensive to extend once §3.3's
    /// shaders index it.
    pub sector: u32,
    /// Per-instance bits, low to high: [`GpuInstance::LIVE`],
    /// [`GpuInstance::BASE_VERTEX_OVERRIDE`], the two-bit material mode at
    /// [`GpuInstance::MATERIAL_MODE_SHIFT`] (with room left above it to
    /// widen), the hidden-views mask at [`GpuInstance::HIDDEN_VIEWS_SHIFT`],
    /// [`GpuInstance::CASTS_NO_SHADOW`] and [`GpuInstance::OWNS_BOUNDS`]. The
    /// bits past the last of those are reserved.
    ///
    /// A `u32` rather than a `bitflags` type, which is what
    /// [`crcbl_hal::Features`] would be the pattern to follow: this crate has
    /// **no dependencies at all**, deliberately — see its `Cargo.toml` — and
    /// `bitflags` would be the first. The field is the byte layout a shader
    /// reads either way, so the choice is about what the Rust side spells, and
    /// nothing here is willing to spend the crate's defining property on it.
    ///
    /// [`crcbl_hal::Features`]: https://docs.rs/crcbl-hal
    pub flags: u32,
    /// The pool vertex this instance's indices are relative to, read **instead
    /// of** the mesh table's when [`GpuInstance::BASE_VERTEX_OVERRIDE`] is set
    /// in [`GpuInstance::flags`] and ignored when it is not.
    ///
    /// What makes a deformed instance drawable: [`crate::skinning`]'s dispatch
    /// writes a skinned copy of a mesh's vertices into a run of the same pool,
    /// and this is how the instance drawn out of that run says where it is. The
    /// instance goes on naming its **source** mesh in [`GpuInstance::mesh`], so
    /// its bucket and level tables remain the source mesh's. Culling keeps an
    /// override instance's selected clusters because the source spheres and
    /// normal cones do not describe the deformed vertices, and keeps the
    /// instance itself unless [`GpuInstance::OWNS_BOUNDS`] gives it a box of
    /// its own — see [`GpuInstance::cull_bounds`].
    ///
    /// **The bucket stays authoritative without the bit**, which is what a
    /// `Geometry::Dag` needs: its level is chosen per instance on the GPU and
    /// the base belongs to the *selected* level, not to the entry the instance
    /// names.
    pub base_vertex: u32,
    /// The pool vertex the **previous frame's** deformation of this instance
    /// was written into, read only when [`GpuInstance::BASE_VERTEX_OVERRIDE`]
    /// is set in [`GpuInstance::flags`] and ignored when it is not.
    ///
    /// What makes a skinned instance's motion vector its own. The geometry
    /// stages take a fragment's previous clip position from
    /// [`previous_transform`](GpuInstance::previous_transform) applied to the
    /// vertex at this base; without it they apply that matrix to the vertex at
    /// [`base_vertex`](GpuInstance::base_vertex), which is the pose *this*
    /// frame's dispatch wrote — so a limb that swung reports the motion of the
    /// body it hangs off and nothing else.
    ///
    /// **It is a pool vertex and not a region half**: [`crate::skinning`]'s
    /// output region is two runs a frame alternates between, and this is
    /// whichever of them the frame before this one filled.
    /// `crcbl_render::ForwardRenderer::point_skinned_instances` is what writes
    /// it, beside the current base, and a rigid instance leaves both at zero
    /// along with the bit.
    pub previous_base_vertex: u32,
    /// Lowest corner of this instance's **own model-space** box, read only when
    /// [`GpuInstance::OWNS_BOUNDS`] is set in [`GpuInstance::flags`] and
    /// ignored when it is not.
    ///
    /// What lets a deformed instance be culled. Its mesh entry's box is the
    /// source mesh's bind pose, which says nothing about where a skinning
    /// dispatch moved the vertices, so without this the culls keep it
    /// everywhere — see [`GpuInstance::cull_bounds`]. A caller who knows a box
    /// around the pose — a character's animated bound, a ragdoll's bodies —
    /// hands it over in the space [`GpuInstance::transform`] carries into the
    /// world, and the culls test it exactly as they test a mesh's.
    ///
    /// Scalars rather than a `float3`, for [`POSITION_STRIDE`]'s reason: three
    /// scalars pack to twelve bytes on all four targets.
    pub bounds_min: [f32; 3],
    /// Highest corner of the same box, on [`GpuInstance::bounds_min`]'s terms.
    pub bounds_max: [f32; 3],
}

impl GpuInstance {
    /// [`GpuInstance::flags`] bit 0: this element is a **live instance**.
    ///
    /// Clear means the slot holds a removed instance's leftovers, and
    /// `cull.slang` rejects it before it reads anything else in the record —
    /// which is what makes an array walked from element zero safe to walk.
    /// [`InstancePool`](https://docs.rs/crcbl-render) owns the bit: it sets it
    /// on every write and clears it on removal, so a caller neither has to
    /// remember to set it nor can accidentally clear it.
    ///
    /// **A zeroed record is therefore dead**, which is the direction that fails
    /// safely: a slot nothing has written is a slot nothing draws.
    /// [`GpuInstance::default`] has no bit set for that reason.
    pub const LIVE: u32 = 1 << 0;

    /// [`GpuInstance::flags`] bit 1: read this record's
    /// [`base_vertex`](GpuInstance::base_vertex) instead of the base vertex of
    /// the mesh entry the draw resolved.
    ///
    /// **A bit rather than a sentinel in the field**, because zero is a legal
    /// base vertex — it is the pool's first run — so no in-range value is free
    /// to mean "no override". A sentinel would have to be [`u32::MAX`], which is
    /// not what a zeroed element holds, and a zeroed element reading as "draw
    /// out of vertex 0" is the direction that fails towards drawing something.
    /// The bit keeps [`GpuInstance::default`] all zeroes, which is the property
    /// [`GpuInstance::LIVE`] rests on.
    ///
    /// **And a bit rather than spare bits of an existing field.** Packing the
    /// base into what is left of `flags` or `sector` would cap the vertex pool
    /// at whatever those bits address, silently, at a size nothing in the code
    /// names. The record is one `uint` wider instead, which costs a whole
    /// 16-byte lane — see [`INSTANCE_STRIDE`].
    pub const BASE_VERTEX_OVERRIDE: u32 = 1 << 1;

    /// Where the **material mode** starts in [`GpuInstance::flags`]: bit 2.
    ///
    /// `draw_gen.slang`'s scatter routes an instance by mesh id *and* by this
    /// field, so a mesh drawn by an opaque material and by a cutout one lands in
    /// two buckets and the depth passes bind a pipeline per bucket. Without it
    /// the choice is per frame and every opaque mesh in a scene with one leaf
    /// pays a fragment stage in the depth prepass and the shadow atlas.
    ///
    /// **The value is [`GpuMaterial::mode`] of the row
    /// [`material`](GpuInstance::material) names, shifted here** — the material
    /// table is not one of that pass's bindings and cannot become one, because
    /// WebGPU guarantees eight storage buffers per stage and `draw_gen.slang`
    /// already merges five host tables into one to fit.
    ///
    /// # The precondition, which nothing enforces
    ///
    /// An instance's mode is captured when its record is written. A material
    /// rewritten afterwards does **not** re-key the instances that name it, so
    /// they keep drawing in the bucket their old mode chose. No public route
    /// does that today — `crcbl_render::ForwardRenderer` exposes no material
    /// insert or rewrite, so a scene's modes are fixed when it is built — and
    /// the shape of the fix if one appears is a `rekey_instances` over
    /// `InstancePool::live`, rewriting each record's mode from its row.
    pub const MATERIAL_MODE_SHIFT: u32 = 2;

    /// The material mode's bits in [`GpuInstance::flags`]: bits 2 and 3, two
    /// wide, and both of them are spoken for.
    ///
    /// [`GpuMaterial::MODE_MASK`](GpuMaterial::MODE_MASK) is the alpha-mask bit
    /// and the double-sided one, so this field carries the mode whole and a
    /// mode comparison in the scatter is a comparison of the whole field. A
    /// third mode would widen both, which is why they are documented as one
    /// pair.
    pub const MATERIAL_MODE_MASK: u32 = 0b11 << Self::MATERIAL_MODE_SHIFT;

    /// Where the **hidden-views mask** starts in [`GpuInstance::flags`]: bit 8.
    ///
    /// One bit per render view a renderer may draw — bit `8 + n` set means view
    /// `n` does not draw this instance. `cull.slang` rejects an instance whose
    /// bit for the cull's own view is set, before it tests a bound, so a hidden
    /// instance costs a view one flag test and no survivor slot.
    ///
    /// **Hidden, not visible**, so the all-zero record every other flag relies
    /// on draws in every view: an instance nobody said anything about is drawn
    /// by all of them, and a renderer that has only ever had one view writes
    /// exactly the record it wrote before the mask existed. A cull that is no
    /// view's — a shadow cascade's, a shadowed light's — tests
    /// [`CASTS_NO_SHADOW`](Self::CASTS_NO_SHADOW) instead of any of these, so
    /// what an instance hides from a camera still casts its shadow.
    ///
    /// Bits 4 to 7 are left free, so the material mode can widen without
    /// moving this field.
    pub const HIDDEN_VIEWS_SHIFT: u32 = 8;

    /// The hidden-views mask's bits in [`GpuInstance::flags`]: bits 8 to 15,
    /// one per view — see [`GpuInstance::HIDDEN_VIEWS_SHIFT`].
    pub const HIDDEN_VIEWS_MASK: u32 = 0xff << Self::HIDDEN_VIEWS_SHIFT;

    /// [`GpuInstance::flags`] bit 16: this instance **casts no shadow**.
    ///
    /// The shadow culls' own bit on the hidden-views mask's terms: every cull
    /// that is no view's — a cascade's and a shadowed light's — hands this as
    /// the bit it rejects on, so `cull.slang` drops the instance before it
    /// tests a bound and no shadow draw, on any geometry path, ever names it.
    /// A camera's cull tests its own view bit and not this one, so the
    /// instance is still drawn and still *receives* shadows.
    ///
    /// **Set, not clear, means the exception**, for
    /// [`HIDDEN_VIEWS_SHIFT`](Self::HIDDEN_VIEWS_SHIFT)'s reason: the all-zero
    /// record every other flag relies on casts, as every instance did before
    /// the bit existed. Past the hidden-views mask rather than in bits 4 to 7,
    /// which are the material mode's room to widen.
    pub const CASTS_NO_SHADOW: u32 = 1 << 16;

    /// [`GpuInstance::flags`] bit 17: the culls test this record's own
    /// [`bounds_min`](GpuInstance::bounds_min) and
    /// [`bounds_max`](GpuInstance::bounds_max) instead of its mesh entry's box.
    ///
    /// **Set, not clear, means the exception**, for
    /// [`HIDDEN_VIEWS_SHIFT`](Self::HIDDEN_VIEWS_SHIFT)'s reason: an all-zero
    /// box would be a point at the model origin, and a record nobody gave a box
    /// has to read as "use the mesh's" — or, for a
    /// [`BASE_VERTEX_OVERRIDE`](Self::BASE_VERTEX_OVERRIDE) instance, as "keep
    /// it everywhere", which is what every skinned instance got before the bit
    /// existed. [`GpuInstance::cull_bounds`] is the rule in one place.
    pub const OWNS_BOUNDS: u32 = 1 << 17;

    /// The model-space box every cull tests this instance against, as
    /// `(min, max)`, or `None` where no box describes its vertices and the
    /// culls keep it whole.
    ///
    /// [`GpuInstance::OWNS_BOUNDS`] picks the record's own box. Otherwise a
    /// [`BASE_VERTEX_OVERRIDE`](Self::BASE_VERTEX_OVERRIDE) instance has none —
    /// its mesh entry is the source mesh, whose box is the bind pose — and any
    /// other instance has its mesh entry's. The host twin of `cull.slang`'s
    /// `has_box`, and what `crcbl_render::cull`'s reference cull, its
    /// occlusion oracle and the shadow cache's footprints all ask.
    #[must_use]
    pub const fn cull_bounds(&self, mesh: &GpuMesh) -> Option<([f32; 3], [f32; 3])> {
        if self.flags & Self::OWNS_BOUNDS != 0 {
            Some((self.bounds_min, self.bounds_max))
        } else if self.flags & Self::BASE_VERTEX_OVERRIDE != 0 {
            None
        } else {
            Some((mesh.bounds_min, mesh.bounds_max))
        }
    }

    /// This instance's material mode, unpacked from
    /// [`flags`](GpuInstance::flags).
    ///
    /// The host twin of `draw_gen.slang`'s `instance_material_mode`, and what a
    /// reader compares against a bucket's own mode.
    #[must_use]
    pub const fn material_mode(&self) -> u32 {
        (self.flags & Self::MATERIAL_MODE_MASK) >> Self::MATERIAL_MODE_SHIFT
    }

    /// The bytes one storage-buffer element holds, in `std430` order.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; INSTANCE_STRIDE] {
        let mut bytes = [0u8; INSTANCE_STRIDE];
        let mut at = 0usize;
        for value in self.transform.iter().chain(&self.previous_transform) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        for value in [
            self.mesh,
            self.material,
            self.sector,
            self.flags,
            self.base_vertex,
            self.previous_base_vertex,
        ] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        for value in self.bounds_min.iter().chain(&self.bounds_max) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        debug_assert_eq!(at, INSTANCE_STRIDE, "every byte of the record is a field");
        bytes
    }

    /// The inverse of [`GpuInstance::to_bytes`].
    ///
    /// So a producer that keeps its instances packed the way the buffer holds
    /// them — which is what makes a dirty range one contiguous upload — can
    /// still read one back without keeping a second, drifting copy.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; INSTANCE_STRIDE]) -> Self {
        let float_at = |offset: usize| {
            f32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let uint_at = |offset: usize| {
            u32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let mut transform = [0.0f32; 16];
        for (index, value) in transform.iter_mut().enumerate() {
            *value = float_at(index * 4);
        }
        let mut previous_transform = [0.0f32; 16];
        for (index, value) in previous_transform.iter_mut().enumerate() {
            *value = float_at(64 + index * 4);
        }
        Self {
            transform,
            previous_transform,
            mesh: uint_at(128),
            material: uint_at(132),
            sector: uint_at(136),
            flags: uint_at(140),
            base_vertex: uint_at(144),
            previous_base_vertex: uint_at(148),
            bounds_min: [float_at(152), float_at(156), float_at(160)],
            bounds_max: [float_at(164), float_at(168), float_at(172)],
        }
    }
}

/// One resident mesh's range in the geometry pools and its local-space bounds,
/// matching `struct GpuMesh` in `shaders/mesh.slang`.
///
/// Topic 03 §3.1's three integers, in the buffer
/// the *GPU* resolves them out of: [`GpuInstance::mesh`] indexes an array of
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
    /// The scale and offset every [`MeshVertex::uv0`] lane of this mesh was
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
    /// [`MeshVertex::from_normal`]'s stand-in — so an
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

/// One material's shading factors and its base-colour texture, matching
/// `struct GpuMaterial` in `shaders/mesh.slang`.
///
/// Topic 03 §3.2's material table:
/// [`GpuInstance::material`] indexes an array of these and the fragment stage
/// multiplies [`GpuMaterial::base_color`] and the texel
/// [`GpuMaterial::base_color_texture`] selects into the vertex albedo, then
/// shades it with the one GGX lobe [`GpuMaterial::metallic`] and
/// [`GpuMaterial::roughness`] parameterise.
/// [`MaterialTable`](https://docs.rs/crcbl-render) is what writes them.
///
/// # The texture index is an `ArrayPages` layer, not a `Bindless` slot
///
/// §3.2 pairs the table with "a bindless texture array
/// ([`BindingModel::Bindless`]) or texture array pages ([`ArrayPages`])", and
/// says the table "holds texture indices + factors". The index here is the
/// second of those: `mesh.slang` binds **one** `Texture2DArray` and the number
/// selects a layer of it. A `Bindless` slot would be an index into a runtime
/// sized array *of descriptors*, which needs
/// `Features::DESCRIPTOR_INDEXING` — a feature `crcbl-mtl` withdraws — where a
/// layer index needs nothing at all. So one column serves every device, and
/// what a bindless device gains later is capacity, not a different field.
///
/// # A zeroed row is black, and there is no empty value
///
/// [`GpuMesh`] has one — `index_count == 0` is an entry naming no mesh — and
/// this record deliberately has nothing equivalent. Every RGBA factor is a
/// material somebody could want, including all zeroes, so "unwritten" and
/// "black" are the same bytes and nothing can tell them apart. The consequence
/// is a contract rather than a defect: an instance names a material it was
/// given, and a row nobody wrote shades black, which is visible immediately
/// rather than plausible. **The texture columns do not change that**: a
/// `default`-constructed row names [`NO_PAGE`](Self::NO_PAGE) on all four and
/// multiplies by `1.0`, and zero times one is still black.
///
/// # `default` is not the zeroed row any more
///
/// [`Default`] is written out rather than derived, because
/// [`NO_PAGE`](Self::NO_PAGE) is `0xFFFF` and the dielectric specular's neutral
/// is glTF's default reflectance rather than zero; every other field's neutral
/// is zero. So [`to_bytes`](Self::to_bytes) of a default row is `0xFFFF_FFFF`
/// in each of its two page words, the neutral specular in its last four, and
/// zero everywhere else, and the device's own
/// zero-filled *unwritten* row is no longer the same value: it decodes to layer
/// 0 on all four columns. That row is still black — its `base_color` is
/// `[0.0; 4]` — and nothing can name it, because a material id comes from a
/// table row somebody took; `MaterialTable::remove` clears a freed row by
/// writing this `default`, which under this constant means "no page" rather
/// than "layer 0".
///
/// The shading factors do not change it either, and they are worth being
/// precise about. A [`default`](Self::default) row is `metallic 0.0` with the
/// neutral dielectric specular, so its diffuse albedo is zero and its `F0` is
/// [`DIELECTRIC_F0`](Self::DIELECTRIC_F0) — black apart from a mirror-sharp
/// highlight where a light happens to reflect off it. The device's zero-filled
/// *unwritten* row goes further: its [`specular_f0`](Self::specular_f0) and
/// [`specular_f90`](Self::specular_f90) are zero too, so it reflects nothing and
/// is black outright. Neither is anything anyone would mistake for a material
/// they authored.
///
/// `PartialEq` but not `Eq`, for [`GpuMesh`]'s reason: several fields are floats.
///
/// [`BindingModel::Bindless`]: https://docs.rs/crcbl-hal
/// [`ArrayPages`]: https://docs.rs/crcbl-hal
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuMaterial {
    /// Linear RGBA factor multiplied into the vertex albedo and the texel.
    ///
    /// Linear, like every other colour that reaches the scene target: the
    /// tonemap pass and the swapchain's sRGB encode are what turn this into
    /// pixels, so `[1.0; 4]` is the material that changes nothing.
    pub base_color: [f32; 4],
    /// Which layer of the pass's base-colour page this material samples, or
    /// [`NO_PAGE`](Self::NO_PAGE) for a material that samples none.
    ///
    /// **The untextured value is out of band**, not layer 0: the fragment stage
    /// tests this column against [`NO_PAGE`](Self::NO_PAGE) and multiplies by
    /// the literal `float4(1, 1, 1, 1)` rather than by a texel, so no page owner
    /// has to fill a layer with white and no layer of a page is special.
    /// `base_color_texel` in `shaders/mesh.slang` is the one reader, and
    /// [`GpuMaterial::UNTINTED`] is the row that names no page.
    pub base_color_texture: u32,
    /// How metallic the surface is: `0.0` a dielectric, `1.0` a conductor.
    ///
    /// glTF's `pbrMetallicRoughness.metallicFactor` exactly, which is what lets
    /// [`crcbl_scene::gltf_import`](https://docs.rs/crcbl-scene) assign it with
    /// no conversion. `mesh.slang` reads it twice: it is what the specular
    /// lobe's `F0` interpolates between [`specular_f0`](Self::specular_f0) and
    /// the base colour on (and its `F90` between
    /// [`specular_f90`](Self::specular_f90) and one), and it is what scales the
    /// diffuse albedo *down* — a conductor has no diffuse lobe at all.
    ///
    /// **A factor over the page, not instead of it**: where
    /// [`metallic_roughness_occlusion_texture`](Self::metallic_roughness_occlusion_texture)
    /// names a layer, `mesh.slang`'s `metallic_of` multiplies this by that
    /// texel's `b`, which is glTF 2.0 §3.9.2's own product.
    ///
    /// **A metal has no ambient term either**, because ambient scales that same
    /// diffuse albedo. What it gets instead is a reflection: `ssr.slang` marches
    /// for one, and a march that finds nothing returns the irradiance probes as
    /// its environment, so a fully metallic surface out of every light's reach
    /// is the environment rather than black. It is black only under a zeroed
    /// probe volume with nothing on screen to reflect. That is the model being
    /// right rather than the shader being wrong — see topic 44's BRDF decision
    /// in `docs/rendering.md`.
    pub metallic: f32,
    /// How rough the surface is: `0.0` a mirror, `1.0` fully diffuse.
    ///
    /// glTF's `pbrMetallicRoughness.roughnessFactor`, on
    /// [`metallic`](Self::metallic)'s terms, the packed page's `g` included:
    /// `mesh.slang` squares the product into the GGX `alpha` — the usual
    /// perceptual parameterisation, so equal steps here are roughly equal steps
    /// in the look — and clamps it away from zero, which a normal distribution
    /// divides by.
    pub roughness: f32,
    /// How the base-colour texture's sampling UV is derived: which of
    /// [`GpuMaterial::TILING_AUTHORED`] or [`GpuMaterial::TILING_PHYSICAL`] the
    /// fragment stage takes.
    ///
    /// [`TILING_AUTHORED`](Self::TILING_AUTHORED) is `0`, so a row nobody wrote
    /// — and every material authored before this field existed, which spreads
    /// [`UNTINTED`](Self::UNTINTED) and leaves this at its `0` — samples the
    /// vertex UV exactly as it always did. [`TILING_PHYSICAL`](Self::TILING_PHYSICAL)
    /// instead derives the UV from the surface's world-space extent divided by
    /// [`tile_metres`](Self::tile_metres), so a texture cell measures one
    /// [`tile_metres`](Self::tile_metres) of surface however large the face is —
    /// which is what makes a greybox grid read as a metric ruler. See
    /// `physical_tile_uv` in `shaders/mesh.slang`.
    pub tiling: u32,
    /// How many world-space metres one repeat of the texture spans under
    /// [`TILING_PHYSICAL`](Self::TILING_PHYSICAL); unread under
    /// [`TILING_AUTHORED`](Self::TILING_AUTHORED).
    ///
    /// `1.0` is one texture cell per metre, so a 2 m face shows a 2×2 grid of
    /// the tile and a 1 m face shows one. [`UNTINTED`](Self::UNTINTED) carries
    /// `1.0` so a row spread from it and switched to physical tiling gets the
    /// one-metre default without naming it. The shader clamps it off zero before
    /// dividing, so a physical row that left it at [`default`](Self::default)'s
    /// `0.0` collapses the whole surface onto one texel rather than dividing by
    /// zero.
    pub tile_metres: f32,
    /// Linear radiance this surface emits, added to the shaded colour and
    /// scaled by nothing.
    ///
    /// **`[0.0; 3]` is a surface that emits nothing**, and that is what makes
    /// this additive in the strict sense: it landed in the three words the row
    /// already padded with, so no earlier member's offset moved, and zero added
    /// to a colour is that colour exactly on every target. Not one golden in the
    /// tree moved when it arrived.
    ///
    /// **A radiance, not a factor and a strength.** glTF splits it — an
    /// `emissiveFactor` in `0..=1` and `KHR_materials_emissive_strength`'s
    /// multiplier over it — and their product is what a shader wants. The scene
    /// target is `Rgba16Float`, so a value above one is representable and is
    /// what the bloom chain reads as a glow.
    ///
    /// **And a factor over the emissive page**, where
    /// [`emissive_texture`](Self::emissive_texture) names a layer: glTF 2.0
    /// §3.9.4 multiplies the two, and a row naming no page emits this alone.
    ///
    /// Three scalars on the shader side rather than a `float3`, for the reason
    /// `shaders/mesh.slang` gives on `GpuMaterial::emissive_r`: `std430` aligns
    /// a `float3` to sixteen and would have taken the row to 64 bytes.
    pub emissive: [f32; 3],
    /// Which layer of the pass's **normal** page this material samples, on
    /// [`base_color_texture`](Self::base_color_texture)'s terms exactly.
    ///
    /// **[`NO_PAGE`](Self::NO_PAGE) means "no normal map"**, and the fragment
    /// stage selects the interpolated surface normal outright rather than
    /// perturbing it. Nothing about layer 0 is neutral, and nothing needs to
    /// be: an 8-bit unorm cannot encode `0.5` exactly, so a neutral texel
    /// decodes to a tangent-space normal about `0.22°` off `(0, 0, 1)` and a
    /// page fetch would move every golden in the tree by a last bit even where
    /// the author wrote the neutral value.
    /// `a_neutral_normal_texel_is_not_exactly_flat` is that error measured, and
    /// it is why this column has always been tested rather than trusted to a
    /// texel.
    ///
    /// glTF's `normalTexture.index` reaches it through
    /// `crcbl_scene::gltf_render`, which is what turns a document's image into a
    /// page layer.
    pub normal_texture: u32,
    /// glTF's `normalTexture.scale`: how far the sampled normal is tilted off
    /// the surface.
    ///
    /// The specification defines it as scaling the **`x` and `y`** of the
    /// decoded tangent-space normal and leaving `z` alone —
    /// `normalize((<sampled> * 2 - 1) * vec3(scale, scale, 1))`, glTF 2.0
    /// §3.9.3 — so `1.0` is the texture as authored, `0.0` is a flat surface and
    /// a value above one exaggerates. [`UNTINTED`](Self::UNTINTED) carries
    /// `1.0`; a `default`-constructed row carries `0.0`, which is a flat surface
    /// and is what a row nobody wrote should be.
    ///
    /// Read only where [`normal_texture`](Self::normal_texture) is non-zero.
    pub normal_scale: f32,
    /// Which layer of the packed metallic-roughness-occlusion page this material
    /// samples, on [`base_color_texture`](Self::base_color_texture)'s terms
    /// exactly.
    ///
    /// **glTF's own channel assignment**: occlusion in `r`, roughness in `g`,
    /// metallic in `b`, `a` unread. `mesh.slang`'s `mro_texel` is the one
    /// reader and it multiplies rather than replaces —
    /// [`roughness`](Self::roughness) times `g` and [`metallic`](Self::metallic)
    /// times `b`, which is glTF 2.0 §3.9.2, and `r` onto the *indirect* terms
    /// alone, which is §3.9.5.
    ///
    /// **[`NO_PAGE`](Self::NO_PAGE) means no packed texture**, and the fragment
    /// stage multiplies by the literal `float4(1, 1, 1, 1)` — so a row naming no
    /// page shades bit for bit as it did before this page existed.
    ///
    /// **`occlusionTexture.strength` is not carried**, and the shader applies
    /// this channel at the glTF default strength of one. The factor has no field
    /// here and the importer that would fill it is §2's next half; see
    /// `docs/backlog/scene-gltf-import-gaps.md`.
    pub metallic_roughness_occlusion_texture: u32,
    /// Which layer of the emissive page this material samples, on
    /// [`metallic_roughness_occlusion_texture`](Self::metallic_roughness_occlusion_texture)'s
    /// terms.
    ///
    /// [`emissive`](Self::emissive) is the factor half and this is the texture
    /// half; `mesh.slang`'s `emissive_texel` multiplies them, which is glTF 2.0
    /// §3.9.4. The page is **sRGB-encoded**, unlike the packed one beside it,
    /// because an emissive texel is a colour — see
    /// `crcbl_render::forward::EMISSIVE_PAGE_FORMAT`. A row carrying
    /// [`NO_PAGE`](Self::NO_PAGE) emits its factor exactly as it always did.
    pub emissive_texture: u32,
    /// The alpha below which a masked material discards, glTF's
    /// `alphaCutoff`.
    ///
    /// **Read only where [`ALPHA_MODE_MASK`](Self::ALPHA_MODE_MASK) is set in
    /// [`flags`](Self::flags)** — a cutoff with no mode selecting it is a
    /// number, not a behaviour. Where the mode is set, a fragment whose alpha is
    /// *below* this is not there at all: `shaders/mesh.slang`'s `alpha_masked`
    /// is the comparison, and the three stages that make it are the shaded one,
    /// the depth-only masked one and the reflective shadow map's.
    ///
    /// The alpha compared against it is glTF's own product —
    /// [`base_color`](Self::base_color)'s `a`, the vertex colour's and the
    /// base-colour page's — so a page with no alpha channel authored masks
    /// nothing.
    pub alpha_cutoff: f32,
    /// Per-material bits: [`ALPHA_MODE_MASK`](Self::ALPHA_MODE_MASK) and
    /// [`DOUBLE_SIDED`](Self::DOUBLE_SIDED).
    ///
    /// The word §2's table names beside the alpha cutoff, and the home glTF's
    /// alpha modes take: `OPAQUE` is the absence of every bit, `MASK` is the
    /// first bit below, and `BLEND` has no bit because the renderer has no
    /// blended pass to honour one with — see
    /// topic 43 §3. `doubleSided` is the second, and
    /// it is a mode in its own right rather than an alpha mode.
    ///
    /// **Zero is the honest default**, exactly as [`GpuMesh::flags`] is: a
    /// material nobody marked is opaque, which is what every row written before
    /// this bit existed meant.
    pub flags: u32,
    /// The dielectric reflectance at normal incidence, linear RGB: the `F0` a
    /// non-metal's specular lobe starts from, and the end of the interpolation
    /// [`metallic`](Self::metallic) runs towards the base colour.
    ///
    /// **glTF's `dielectric_f0`, already reduced**: `KHR_materials_specular`
    /// defines it as `min(((ior - 1) / (ior + 1))^2 * specularColor, 1) *
    /// specular`, with the IOR from `KHR_materials_ior`, and every term of that
    /// is a per-material constant, so the importer multiplies it out once
    /// rather than the fragment stage doing it per pixel.
    /// [`DIELECTRIC_F0`](Self::DIELECTRIC_F0) on all three channels is what
    /// every extension's defaults reduce to, and it is the literal the lobe
    /// used before this column existed — so a row carrying it shades bit for
    /// bit as every row did before.
    ///
    /// **Also the diffuse lobe's weight**: the extension takes the diffuse
    /// term's share from what the specular layer reflects, and `mesh.slang`'s
    /// `dielectric_diffuse_weight` reads that share off this column.
    ///
    /// Three scalars on the shader side, for
    /// [`emissive`](Self::emissive)'s reason: a `float3` would be 16-aligned.
    pub specular_f0: [f32; 3],
    /// The dielectric reflectance at grazing incidence: the `F90` Schlick's
    /// Fresnel rises to, glTF's `dielectric_f90`.
    ///
    /// `KHR_materials_specular` sets it to `specularFactor`, so it is `1.0` —
    /// Schlick's own grazing limit, and what the lobe used before this column
    /// existed — unless a document turns the specular layer down, and `0.0`
    /// together with a zero [`specular_f0`](Self::specular_f0) is a surface with
    /// no specular reflection at all. A conductor's `F90` is one whatever this
    /// says: [`metallic`](Self::metallic) interpolates it there.
    pub specular_f90: f32,
}

impl Default for GpuMaterial {
    /// The black row a table holds until somebody writes it, naming
    /// [`NO_PAGE`](Self::NO_PAGE) on all four page columns.
    ///
    /// **Written out rather than derived**, and the four columns are why: every
    /// other field's neutral is zero, and `NO_PAGE` is not zero any more. The
    /// dielectric specular is not zero either — it is glTF's default
    /// reflectance, the one [`UNTINTED`](Self::UNTINTED) carries — so a black
    /// row still has the highlight a black row always had. A
    /// derived `Default` would name layer 0 on all four — a real layer of
    /// whatever the page happens to hold — where this row means "no texture",
    /// which is what a row nobody wrote has always meant. See the type's own
    /// docs for what that costs: the device's zero-filled unwritten row and this
    /// value are no longer the same bytes.
    fn default() -> Self {
        Self {
            base_color: [0.0; 4],
            base_color_texture: Self::NO_PAGE,
            metallic: 0.0,
            roughness: 0.0,
            tiling: Self::TILING_AUTHORED,
            tile_metres: 0.0,
            emissive: [0.0; 3],
            normal_texture: Self::NO_PAGE,
            normal_scale: 0.0,
            metallic_roughness_occlusion_texture: Self::NO_PAGE,
            emissive_texture: Self::NO_PAGE,
            alpha_cutoff: 0.0,
            flags: 0,
            specular_f0: Self::UNTINTED.specular_f0,
            specular_f90: Self::UNTINTED.specular_f90,
        }
    }
}

impl GpuMaterial {
    /// The material that tints nothing: a plain dielectric with a soft
    /// highlight, naming no page at all.
    ///
    /// **Not "every factor `1.0`" any more**, and the two that are not are the
    /// point. [`base_color`](Self::base_color) is still `[1.0; 4]`, because a
    /// factor of one is what a multiply into the vertex albedo has to be to
    /// change nothing. The shading factors have no such neutral value: a lobe is
    /// evaluated, not multiplied by, so *some* pair of numbers is what an
    /// instance shades with when nobody has asked. These are
    /// `metallic 0.0, roughness 0.5` — an ordinary painted surface, and roughly
    /// what the engine already looked like, since the Blinn exponent of 32 this
    /// row's lobe replaced sits near a GGX roughness of a half.
    ///
    /// Named for the same reason it always was: a table's rows are black until
    /// something writes them, and the numbers spelled at each such call site
    /// would be ones a reader has to recognise rather than read.
    /// The row's neutral: no page, on any of the four page columns.
    ///
    /// **Out of band**, and that is the whole of what it buys. It is
    /// `0xFFFF` — every bit of the sixteen a page column rides in, one past
    /// [`MAX_PAGE_LAYER`] — so it names no layer any page can have, and layer 0
    /// is an ordinary layer like every other. `shaders/mesh.slang` declares the
    /// same constant and every page read tests against it: a material naming no
    /// base colour multiplies by the literal `1.0` rather than by a white
    /// texel somebody had to remember to write, and one naming no normal map
    /// returns the interpolated surface normal, as it always did.
    ///
    /// The value in band was `0`, and what that cost was a burned layer per
    /// page — a full `extent² × 4` bytes of white on the colour page and of
    /// `(0.5, 0.5, 1.0)` on the normal one — plus an invariant every producer
    /// of a page had to keep and `crcbl_render`'s `PageDesc::check` had to
    /// police. See topic 43 §2's row (d).
    ///
    /// [`ForwardRenderer::with_scene`](https://docs.rs/crcbl-render) exempts a
    /// column carrying this from the row check it applies to every other, which
    /// is why [`MAX_PAGE_LAYER`] stops one short of it.
    pub const NO_PAGE: u32 = 0xFFFF;

    pub const UNTINTED: Self = Self {
        base_color: [1.0; 4],
        base_color_texture: Self::NO_PAGE,
        metallic: 0.0,
        roughness: 0.5,
        tiling: Self::TILING_AUTHORED,
        tile_metres: 1.0,
        emissive: [0.0; 3],
        normal_texture: Self::NO_PAGE,
        // The glTF default, and the factor that leaves an authored normal map
        // as it was authored — see `normal_scale`.
        normal_scale: 1.0,
        metallic_roughness_occlusion_texture: Self::NO_PAGE,
        emissive_texture: Self::NO_PAGE,
        // glTF's own `alphaCutoff` default, so a row spread out of this one and
        // marked `ALPHA_MODE_MASK` cuts where the specification says. Unread
        // until it is marked — see `alpha_cutoff`.
        alpha_cutoff: 0.5,
        // No bits, which is `OPAQUE`.
        flags: 0,
        // glTF's dielectric with every specular and IOR default, which is the
        // lobe this engine drew before the row carried one — see
        // `specular_f0`.
        specular_f0: [Self::DIELECTRIC_F0; 3],
        specular_f90: 1.0,
    };

    /// The dielectric reflectance at normal incidence that glTF's defaults
    /// reduce to — an IOR of `1.5`, `specularFactor` one and a white
    /// `specularColorFactor` — and the [`specular_f0`](Self::specular_f0)
    /// [`UNTINTED`](Self::UNTINTED) and [`default`](Self::default) carry.
    ///
    /// **Spelled as the literal, not computed from the IOR**, because the two
    /// are not the same `f32`: `((1.5 - 1) / (1.5 + 1))^2` evaluated in single
    /// precision rounds one step above it. This is the value `mesh.slang`
    /// shaded every dielectric with before the row carried one, and a default
    /// row reproduces those pictures bit for bit only if it carries exactly
    /// that value. `shaders/mesh.slang` declares the same constant for the
    /// diffuse weight it normalises by.
    pub const DIELECTRIC_F0: f32 = 0.04;

    /// [`tiling`](Self::tiling): sample the base-colour texture at the vertex's
    /// own UV, the way every material did before physical tiling existed.
    ///
    /// Zero, so it is what [`default`](Self::default) and every `..UNTINTED`
    /// spread that does not name a mode already carry — this mode is the added
    /// branch, not a replacement.
    pub const TILING_AUTHORED: u32 = 0;

    /// [`tiling`](Self::tiling): derive the UV from the surface's world-space
    /// extent, so the texture repeats once per [`tile_metres`](Self::tile_metres).
    ///
    /// See `physical_tile_uv` in `shaders/mesh.slang` for the projection.
    pub const TILING_PHYSICAL: u32 = 1;

    /// [`flags`](Self::flags) bit 0: glTF's `alphaMode: "MASK"`. A fragment
    /// whose alpha is below [`alpha_cutoff`](Self::alpha_cutoff) is discarded.
    ///
    /// **A cutout, not a fade**: there is no sorting, no blend state and no new
    /// pass — the surface is either there or it is not, which is what foliage,
    /// grates and chain-link want and is the whole of
    /// topic 43 §3's first step. `BLEND` has no
    /// constant beside this one because it has no pass to be drawn in; an
    /// importer that meets one records `OPAQUE` and says so.
    ///
    /// **The mask is honoured wherever the surface is drawn**, which is more
    /// than the shaded pass: `shaders/mesh.slang`'s `depthMaskedFragmentMain`
    /// carries it into the depth prepass and the shadow atlas, and
    /// `rsmFragmentMain` into the reflective shadow map. A cutout honoured in
    /// the colour pass alone casts a solid shadow and occludes itself through a
    /// hole it can see through, which is the failure this bit exists to avoid.
    pub const ALPHA_MODE_MASK: u32 = 1;

    /// [`flags`](Self::flags) bit 1: glTF's `doubleSided: true`. Back-face
    /// culling is off for this material, and a back face is shaded with its
    /// normals reversed.
    ///
    /// **Both halves, because either alone is a wrong picture** — glTF 2.0
    /// §3.9.6 states them together. Drawing the back face and shading it
    /// through the front face's normal lights a leaf card from behind as
    /// though the sun were on the other side of it, which reads as an unlit
    /// black surface under a key light; reversing the normal without drawing
    /// the face changes nothing at all. `crcbl_render::ForwardRenderer` routes
    /// the draw — the colour pass, both depth passes and the reflective shadow
    /// map each bind a `CullMode::None` twin for this mode's buckets — and
    /// `shaders/mesh.slang`'s `double_sided_normal` is the reversal.
    ///
    /// **It is a mode and `ALPHA_MODE_MASK` is a mode, so a material can carry
    /// both**: a cutout leaf card is the ordinary case, and it is the reason
    /// this bit is worth more than the mask on its own.
    pub const DOUBLE_SIDED: u32 = 1 << 1;

    /// The bits of [`flags`](Self::flags) that decide which draw **bucket** an
    /// instance of this material is routed into — the row's *mode*.
    ///
    /// [`ALPHA_MODE_MASK`](Self::ALPHA_MODE_MASK) and
    /// [`DOUBLE_SIDED`](Self::DOUBLE_SIDED), so a row's mode is one of four
    /// values and the field it travels in —
    /// [`GpuInstance::MATERIAL_MODE_MASK`](GpuInstance::MATERIAL_MODE_MASK),
    /// two bits — is exactly full. A scene emits a twin of every mesh's levels
    /// per mode **its own materials carry**, not per mode that exists, so two
    /// materials of two modes are two twins whichever two they are.
    ///
    /// A bit outside this mask is not a mode: it changes how a fragment shades
    /// and nothing about which draw the fragment arrived in.
    pub const MODE_MASK: u32 = Self::ALPHA_MODE_MASK | Self::DOUBLE_SIDED;

    /// This row's mode — the [`MODE_MASK`](Self::MODE_MASK) bits of
    /// [`flags`](Self::flags).
    ///
    /// What `crcbl_render::MaterialTable::mode` hands back, and what
    /// `crcbl_render::ForwardRenderer` shifts into an instance's
    /// [`GpuInstance::flags`] — see
    /// [`GpuInstance::MATERIAL_MODE_SHIFT`](GpuInstance::MATERIAL_MODE_SHIFT).
    #[must_use]
    pub const fn mode(&self) -> u32 {
        self.flags & Self::MODE_MASK
    }

    /// The four page layer indices as the two words the row carries them in:
    /// base colour in the low half of the first and the normal page in its
    /// high half, then metallic-roughness-occlusion and emissive the same way.
    ///
    /// Saturating rather than truncating at [`MAX_PAGE_LAYER`], for the reason
    /// that constant gives: an index that wrapped would name a real layer and
    /// shade a surface with somebody else's texture, where one that saturates
    /// names a layer the page does not have and is refused before a frame is
    /// drawn.
    #[must_use]
    fn page_words(&self) -> [u32; 2] {
        // `NO_PAGE` sits one past `MAX_PAGE_LAYER` and rides through untouched:
        // it is a sentinel rather than an index, and clamping it would turn
        // every untextured row into one naming the page's last layer.
        let clamp = |layer: u32| {
            if layer == Self::NO_PAGE {
                layer
            } else {
                layer.min(MAX_PAGE_LAYER)
            }
        };
        let pair = |low: u32, high: u32| clamp(low) | (clamp(high) << 16);
        [
            pair(self.base_color_texture, self.normal_texture),
            pair(
                self.metallic_roughness_occlusion_texture,
                self.emissive_texture,
            ),
        ]
    }

    /// The bytes one material-table element holds, in `std430` order.
    ///
    /// The row has no padding: eighty is a multiple of the `float4`'s
    /// alignment already, and every word after it is spent. Two of them are the
    /// four page indices packed in pairs — see [`MATERIAL_STRIDE`], which is
    /// where that arithmetic is argued, and `page_words`, which does it.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; MATERIAL_STRIDE] {
        let mut bytes = [0u8; MATERIAL_STRIDE];
        let mut at = 0usize;
        let pages = self.page_words();
        for value in &self.base_color {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&pages[0].to_le_bytes());
        at += 4;
        for value in [self.metallic, self.roughness] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&self.tiling.to_le_bytes());
        at += 4;
        bytes[at..at + 4].copy_from_slice(&self.tile_metres.to_le_bytes());
        at += 4;
        for value in &self.emissive {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&pages[1].to_le_bytes());
        at += 4;
        for value in [self.normal_scale, self.alpha_cutoff] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        bytes[at..at + 4].copy_from_slice(&self.flags.to_le_bytes());
        at += 4;
        for value in self.specular_f0.iter().chain([&self.specular_f90]) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        debug_assert_eq!(at, MATERIAL_STRIDE);
        bytes
    }

    /// The inverse of [`GpuMaterial::to_bytes`].
    ///
    /// So a test can decode what the table actually holds rather than trusting
    /// a host-side copy of it, which is the same reason
    /// [`GpuMesh::from_bytes`] exists.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; MATERIAL_STRIDE]) -> Self {
        let float_at = |offset: usize| {
            f32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let uint_at = |offset: usize| {
            u32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let low = |word: u32| word & PAGE_HALF_MASK;
        let high = |word: u32| word >> 16;
        Self {
            base_color: [float_at(0), float_at(4), float_at(8), float_at(12)],
            base_color_texture: low(uint_at(16)),
            metallic: float_at(20),
            roughness: float_at(24),
            tiling: uint_at(28),
            tile_metres: float_at(32),
            emissive: [float_at(36), float_at(40), float_at(44)],
            normal_texture: high(uint_at(16)),
            normal_scale: float_at(52),
            metallic_roughness_occlusion_texture: low(uint_at(48)),
            emissive_texture: high(uint_at(48)),
            alpha_cutoff: float_at(56),
            flags: uint_at(60),
            specular_f0: [float_at(64), float_at(68), float_at(72)],
            specular_f90: float_at(76),
        }
    }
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
    pub fn to_bytes(&self) -> [u8; DRAW_CONSTANTS_SIZE] {
        let mut bytes = [0u8; DRAW_CONSTANTS_SIZE];
        bytes[0..4].copy_from_slice(&self.start_at.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.mesh.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.mesh_at.to_le_bytes());
        // The trailing `uint` is padding and stays zero.
        bytes
    }
}

/// One face of the cube: an outward normal, an albedo, and its four corners in
/// counter-clockwise order **as seen from outside**.
///
/// The winding is the load-bearing part. `crcbl-render`'s forward pass draws
/// with [`CullMode::Back`] and [`FrontFace::Ccw`], so a face wound the other way
/// simply disappears — which is a far better failure than a face that renders
/// with its lighting inside out.
///
/// [`CullMode::Back`]: https://docs.rs/crcbl-hal
/// [`FrontFace::Ccw`]: https://docs.rs/crcbl-hal
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    /// Human-readable name, used in test failures.
    pub name: &'static str,
    /// Outward unit normal.
    pub normal: [f32; 3],
    /// Linear RGB albedo; alpha is always 1.
    pub color: [f32; 3],
    /// The four corners, counter-clockwise from outside.
    pub corners: [[f32; 3]; 4],
}

/// Half the cube's edge length, so it spans `[-0.5, 0.5]` on every axis.
///
/// A unit cube centred on the origin: the model matrix is then a pure rotation
/// and the mesh needs no normalisation anywhere.
const H: f32 = 0.5;

/// The six faces, each with a distinct hue.
///
/// The colours are diagnostic rather than decorative, exactly as
/// [`triangle::VERTICES`](crate::triangle::VERTICES)' are: no two faces share
/// one, and opposite faces are complementary, so a mirrored axis or a
/// transposed view matrix produces a *visibly different* picture rather than a
/// plausible one.
pub const FACES: [Face; 6] = [
    Face {
        name: "+X",
        normal: [1.0, 0.0, 0.0],
        color: [0.90, 0.20, 0.20],
        corners: [[H, -H, H], [H, -H, -H], [H, H, -H], [H, H, H]],
    },
    Face {
        name: "-X",
        normal: [-1.0, 0.0, 0.0],
        color: [0.20, 0.75, 0.80],
        corners: [[-H, -H, -H], [-H, -H, H], [-H, H, H], [-H, H, -H]],
    },
    Face {
        name: "+Y",
        normal: [0.0, 1.0, 0.0],
        color: [0.25, 0.80, 0.30],
        corners: [[-H, H, H], [H, H, H], [H, H, -H], [-H, H, -H]],
    },
    Face {
        name: "-Y",
        normal: [0.0, -1.0, 0.0],
        color: [0.85, 0.25, 0.75],
        corners: [[-H, -H, -H], [H, -H, -H], [H, -H, H], [-H, -H, H]],
    },
    Face {
        name: "+Z",
        normal: [0.0, 0.0, 1.0],
        color: [0.25, 0.35, 0.90],
        corners: [[-H, -H, H], [H, -H, H], [H, H, H], [-H, H, H]],
    },
    Face {
        name: "-Z",
        normal: [0.0, 0.0, -1.0],
        color: [0.90, 0.80, 0.20],
        corners: [[H, -H, -H], [-H, -H, -H], [-H, H, -H], [H, H, -H]],
    },
];

/// Vertices in the cube: four per face, so each face gets its own flat normal.
pub const CUBE_VERTEX_COUNT: usize = FACES.len() * 4;

/// Indices in the cube: two triangles per face.
pub const CUBE_INDEX_COUNT: usize = FACES.len() * 6;

/// The texture coordinates of a quad's four corners, in the order [`Face`]
/// declares them and [`cube_indices`] triangulates them.
///
/// One copy shared by the cube's faces and the pyramid's base, because both are
/// the same quad wound the same way — a second table would be a second thing to
/// get the corner order wrong in.
const QUAD_UV: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// The cube's vertices, in face order.
///
/// Every face carries the whole of the layer — `0..=1` in both axes — so each
/// of the six samples the material's page layer once over, which is what makes
/// a texture that differs per material differ over the whole silhouette rather
/// than in one corner.
#[must_use]
pub fn cube_vertices() -> Vec<MeshVertex> {
    let range = demo_uv_range();
    let mut vertices = Vec::with_capacity(CUBE_VERTEX_COUNT);
    for face in &FACES {
        for (corner, uv) in face.corners.iter().zip(&QUAD_UV) {
            vertices.push(MeshVertex::from_normal(
                *corner,
                face.normal,
                [face.color[0], face.color[1], face.color[2], 1.0],
                *uv,
                &range,
            ));
        }
    }
    vertices
}

/// The [`UvRange`] every mesh in this module quantises its coordinates against.
///
/// All three are authored on the unit square: the cube's and the pyramid's
/// coordinates are `QUAD_UV` and `TRIANGLE_UV` exactly, and the open box's
/// are `(column + corner) / OPEN_BOX_SUBDIVISIONS`, which reaches zero and one
/// and nothing outside either. Derived from those two tables rather than
/// written down, and `the_demo_meshes_are_authored_on_the_range_they_declare`
/// is what would fail if a mesh here grew a coordinate this range does not
/// cover.
///
/// A description carries it beside the vertex bytes — see `Geometry::Flat`'s
/// `uv_range` in `crcbl-render` — because a lane means nothing without the
/// scale and offset it was quantised against, and the pool writes the pair into
/// [`GpuMesh::uv_range`] for the shaders to read back through.
#[must_use]
pub fn demo_uv_range() -> UvRange {
    let mut uvs = Vec::with_capacity(QUAD_UV.len() + TRIANGLE_UV.len());
    uvs.extend_from_slice(&QUAD_UV);
    uvs.extend_from_slice(&TRIANGLE_UV);
    UvRange::from_uvs(&uvs)
}

/// The cube's indices: `0 1 2, 0 2 3` per face, preserving each face's
/// counter-clockwise corner order.
#[must_use]
pub fn cube_indices() -> Vec<u32> {
    let mut indices = Vec::with_capacity(CUBE_INDEX_COUNT);
    for face in 0..FACES.len() {
        let base = u32::try_from(face * 4).expect("six faces fit in a u32");
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    indices
}

/// [`cube_vertices`] as the bytes a storage buffer holds.
///
/// Little-endian `f32`s in declaration order, which is what `std430` means for
/// a struct of `float4`s and what every target this engine has is.
#[must_use]
pub fn cube_vertex_bytes() -> Vec<u8> {
    vertex_bytes(&cube_vertices())
}

/// [`cube_indices`] as the bytes an index buffer holds.
///
/// `u32` rather than `u16`: the seam's
/// [`IndexFormat`](https://docs.rs/crcbl-hal) has both, and a 24-vertex cube
/// would fit in `u16` — but P9's global index pool is one buffer for every mesh
/// in the world, which does not, and having the demo use the format the engine
/// actually ships avoids a conversion nobody would remember to remove.
#[must_use]
pub fn cube_index_bytes() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(CUBE_INDEX_COUNT * 4);
    for index in cube_indices() {
        bytes.extend_from_slice(&index.to_le_bytes());
    }
    bytes
}

// ---------------------------------------------------------------------------
// The second mesh
// ---------------------------------------------------------------------------

/// Half the pyramid's base edge, so its base spans `[-0.4, 0.4]` on X and Z.
const PYRAMID_HALF_BASE: f32 = 0.4;

/// How far the pyramid's base sits below the origin.
const PYRAMID_BASE_Y: f32 = -0.4;

/// How far its apex sits above the origin.
const PYRAMID_APEX_Y: f32 = 0.5;

/// The pyramid's base albedo, linear RGB.
///
/// No cube face shares it, and neither does any side below: the pyramid exists
/// to be told apart from the cube in a single frame, so the day it draws the
/// cube's vertices the picture is a *different* picture and not a subtly
/// misplaced one. See [`pyramid_vertices`].
pub const PYRAMID_BASE_COLOR: [f32; 3] = [0.95, 0.95, 0.90];

/// The four sides' albedos, in `+Z`-first order around the base.
pub const PYRAMID_SIDE_COLORS: [[f32; 3]; 4] = [
    [0.95, 0.55, 0.15],
    [0.15, 0.65, 0.55],
    [0.60, 0.30, 0.85],
    [0.65, 0.90, 0.25],
];

/// Vertices in the pyramid: four for the base, three for each side, so every
/// face gets its own flat normal exactly as the cube's do.
pub const PYRAMID_VERTEX_COUNT: usize = 4 + PYRAMID_SIDE_COLORS.len() * 3;

/// Indices in the pyramid: two triangles for the base, one per side.
pub const PYRAMID_INDEX_COUNT: usize = 6 + PYRAMID_SIDE_COLORS.len() * 3;

/// The second mesh: a square pyramid, and the reason it exists.
///
/// [`MeshPool`](https://docs.rs/crcbl-render) allocates a mesh wherever it fits,
/// so the *second* resident is the first one at a non-zero
/// `MeshRange::base_vertex` — and a base vertex is exactly what `mesh.slang`'s
/// header shows the four targets disagreeing about. A pool with one mesh in it
/// cannot exercise that at all: every index is already absolute. So this is
/// demo geometry in the same sense the cube is, and it is also the only thing
/// in the tree that can tell a working base vertex from a subtracted one.
///
/// It is deliberately **not** a second box. A mesh built from [`FACES`]' layout
/// would read the cube's own vertices when the base went missing and come out
/// looking like a cube, which is the failure that hid behind one resident in
/// the first place.
///
/// The base is wound counter-clockwise seen from below and each side
/// counter-clockwise seen from outside, so the pass's back-face culling is as
/// legal here as it is for the cube. Normals are computed from the triangles
/// rather than written down, because a hand-normalised vector is arithmetic a
/// reader cannot check.
#[must_use]
pub fn pyramid_vertices() -> Vec<MeshVertex> {
    let base = [
        [-PYRAMID_HALF_BASE, PYRAMID_BASE_Y, -PYRAMID_HALF_BASE],
        [PYRAMID_HALF_BASE, PYRAMID_BASE_Y, -PYRAMID_HALF_BASE],
        [PYRAMID_HALF_BASE, PYRAMID_BASE_Y, PYRAMID_HALF_BASE],
        [-PYRAMID_HALF_BASE, PYRAMID_BASE_Y, PYRAMID_HALF_BASE],
    ];
    let apex = [0.0, PYRAMID_APEX_Y, 0.0];

    let range = demo_uv_range();
    let mut vertices = Vec::with_capacity(PYRAMID_VERTEX_COUNT);
    // The base, in the same corner order as the cube's `-Y` face, so the
    // `0 1 2, 0 2 3` triangulation below is the one `cube_indices` uses — and
    // so is `QUAD_UV`, for the same reason.
    for (corner, uv) in base.iter().zip(&QUAD_UV) {
        vertices.push(MeshVertex::from_normal(
            *corner,
            [0.0, -1.0, 0.0],
            [
                PYRAMID_BASE_COLOR[0],
                PYRAMID_BASE_COLOR[1],
                PYRAMID_BASE_COLOR[2],
                1.0,
            ],
            *uv,
            &range,
        ));
    }
    // One triangle per side. Corner `i + 1` before corner `i` is what makes the
    // winding counter-clockwise from outside; taking them in the other order
    // would make every side vanish under back-face culling.
    for (side, color) in PYRAMID_SIDE_COLORS.iter().enumerate() {
        let corners = [base[(side + 1) % base.len()], base[side], apex];
        let normal = triangle_normal(corners[0], corners[1], corners[2]);
        for (corner, uv) in corners.iter().zip(&TRIANGLE_UV) {
            vertices.push(MeshVertex::from_normal(
                *corner,
                normal,
                [color[0], color[1], color[2], 1.0],
                *uv,
                &range,
            ));
        }
    }
    vertices
}

/// The texture coordinates of a pyramid side: the two base corners along the
/// bottom edge and the apex at the top middle.
///
/// In the order [`pyramid_vertices`] emits a side's corners — base `i + 1`,
/// base `i`, apex — so the layer is upright on every face rather than rotated a
/// quarter turn per side.
const TRIANGLE_UV: [[f32; 2]; 3] = [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]];

/// The unit normal of the triangle `a b c`, by the right-hand rule — so it
/// points outward exactly when the winding is counter-clockwise seen from
/// outside.
fn triangle_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let edge = |p: [f32; 3], q: [f32; 3]| [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    let (u, v) = (edge(a, b), edge(a, c));
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let length = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
    [cross[0] / length, cross[1] / length, cross[2] / length]
}

/// The pyramid's indices: the base as two triangles, then one per side.
#[must_use]
pub fn pyramid_indices() -> Vec<u32> {
    let mut indices = Vec::with_capacity(PYRAMID_INDEX_COUNT);
    indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    for side in 0..PYRAMID_SIDE_COLORS.len() {
        let base = u32::try_from(4 + side * 3).expect("four sides fit in a u32");
        indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
    indices
}

/// [`pyramid_vertices`] as the bytes a storage buffer holds, on the same terms
/// as [`cube_vertex_bytes`].
#[must_use]
pub fn pyramid_vertex_bytes() -> Vec<u8> {
    vertex_bytes(&pyramid_vertices())
}

// ---------------------------------------------------------------------------
// The third mesh
// ---------------------------------------------------------------------------

/// How many quads each face of the open box is divided into, per axis.
///
/// **This number is the whole reason the mesh exists.** A face is
/// `OPEN_BOX_SUBDIVISIONS²` quads of four vertices each, and at four that is
/// [`MAX_CLUSTER_VERTICES`](crate::meshlet::MAX_CLUSTER_VERTICES) exactly — so
/// `crcbl_scene::meshlet::build_meshlets` closes a cluster on every face
/// boundary and each cluster comes out as one flat face. The cube and the
/// pyramid are one cluster each, which makes per-cluster culling
/// indistinguishable from whole-mesh culling; this is the mesh that is several.
///
/// A smaller number would leave one cluster spanning two perpendicular faces,
/// whose normal cone is then wide enough to reject nothing. A larger one would
/// overrun the vertex bound part way through a face — a legal decomposition,
/// and one whose cluster boundaries no longer line up with anything a reader
/// can see.
pub const OPEN_BOX_SUBDIVISIONS: usize = 4;

/// Quads in one face of the open box.
pub const OPEN_BOX_QUADS_PER_FACE: usize = OPEN_BOX_SUBDIVISIONS * OPEN_BOX_SUBDIVISIONS;

// Four vertices per quad, none shared, is what makes a face exactly one
// cluster. The build fails here rather than in a golden image if either bound
// moves.
const _: () = assert!(OPEN_BOX_QUADS_PER_FACE * 4 == crate::meshlet::MAX_CLUSTER_VERTICES);
const _: () = assert!(OPEN_BOX_QUADS_PER_FACE * 2 <= crate::meshlet::MAX_CLUSTER_TRIANGLES);

/// The open box's five faces, wound counter-clockwise **seen from inside** —
/// which is the side each one's normal points, exactly as [`FACES`]' are.
///
/// A box with its `+Y` face missing, so the five that remain face *inward* and
/// a camera above it looks into the shape rather than at it. That is not
/// decoration either: cone culling can only reject a cluster whose whole cone
/// faces away, so a mesh worth culling needs a camera position from which every
/// cluster is front-facing — which a closed shape has none of, and the inside
/// of an open one has plenty.
///
/// The corners are the unit cube's own, the ones [`FACES`] is built from, and
/// every subdivision of them is a quarter of an edge — so each position, each
/// face centre and each bounding radius is exact in `f32`. No
/// trigonometry appears anywhere in this mesh for that reason: `sinf` and
/// `cosf` are the platform's, they differ in the last place between them, and
/// `crcbl-scene`'s pin test compares the cooked bounds for **equality**.
pub const OPEN_BOX_FACES: [Face; 5] = [
    Face {
        name: "floor",
        normal: [0.0, 1.0, 0.0],
        color: [0.75, 0.72, 0.68],
        corners: [[-H, -H, H], [H, -H, H], [H, -H, -H], [-H, -H, -H]],
    },
    Face {
        name: "-X wall",
        normal: [1.0, 0.0, 0.0],
        color: [0.85, 0.35, 0.30],
        corners: [[-H, -H, -H], [-H, H, -H], [-H, H, H], [-H, -H, H]],
    },
    Face {
        name: "+X wall",
        normal: [-1.0, 0.0, 0.0],
        color: [0.30, 0.70, 0.45],
        corners: [[H, -H, H], [H, H, H], [H, H, -H], [H, -H, -H]],
    },
    Face {
        name: "-Z wall",
        normal: [0.0, 0.0, 1.0],
        color: [0.35, 0.45, 0.85],
        corners: [[-H, -H, -H], [H, -H, -H], [H, H, -H], [-H, H, -H]],
    },
    Face {
        name: "+Z wall",
        normal: [0.0, 0.0, -1.0],
        color: [0.85, 0.70, 0.25],
        corners: [[H, -H, H], [-H, -H, H], [-H, H, H], [H, H, H]],
    },
];

/// Vertices in the open box: four per quad, none shared with its neighbours.
///
/// Sharing them would be smaller and would make a face fewer than
/// [`MAX_CLUSTER_VERTICES`](crate::meshlet::MAX_CLUSTER_VERTICES) vertices, so
/// a cluster would span more than one face — and it would give the shared
/// corners an averaged normal, which is the opposite of what flat faces and a
/// tight normal cone need.
pub const OPEN_BOX_VERTEX_COUNT: usize = OPEN_BOX_FACES.len() * OPEN_BOX_QUADS_PER_FACE * 4;

/// Indices in the open box: two triangles per quad.
pub const OPEN_BOX_INDEX_COUNT: usize = OPEN_BOX_FACES.len() * OPEN_BOX_QUADS_PER_FACE * 6;

/// A point on a quad, `s` of the way along the `corners[0] -> corners[1]` edge
/// and `t` of the way along `corners[0] -> corners[3]`.
///
/// Bilinear, so a point of a planar quad stays in its plane — which is what
/// gives every subdivided face one flat normal and therefore a normal cone of
/// zero half-angle. `a + (b - a) * s` rather than `a * (1 - s) + b * s`: both
/// are exact for the values here, and only the first is exactly `a` at `s = 0`
/// and exactly `b` at `s = 1`. Written out rather than through `f32::mul_add`,
/// because a fused multiply-add rounds once where this rounds twice and only
/// one of the two is what a reader checking these coordinates by hand does.
fn bilinear(corners: &[[f32; 3]; 4], s: f32, t: f32) -> [f32; 3] {
    let lerp = |a: [f32; 3], b: [f32; 3], u: f32| [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * u);
    lerp(
        lerp(corners[0], corners[1], s),
        lerp(corners[3], corners[2], s),
        t,
    )
}

/// The third mesh: a box with its lid off, every face divided into
/// [`OPEN_BOX_QUADS_PER_FACE`] quads.
///
/// The cube and the pyramid are one cluster each — 24 and 16 vertices against a
/// bound of 64 — so nothing in this crate's geometry could tell per-cluster
/// culling from whole-mesh culling, and no rendered frame exercised a cluster
/// at a non-zero `vertex_offset` *within* one mesh. This mesh is five clusters,
/// one per face, each facing a different way.
///
/// Quads are emitted a face at a time, rows first, and each carries the whole
/// of the material's page layer across the face it belongs to — [`FACES`]'
/// arrangement, so a texture that differs per material differs over each face
/// rather than over each quad.
#[must_use]
pub fn open_box_vertices() -> Vec<MeshVertex> {
    let range = demo_uv_range();
    let step = 1.0 / OPEN_BOX_SUBDIVISIONS as f32;
    let mut vertices = Vec::with_capacity(OPEN_BOX_VERTEX_COUNT);
    for face in &OPEN_BOX_FACES {
        for row in 0..OPEN_BOX_SUBDIVISIONS {
            for column in 0..OPEN_BOX_SUBDIVISIONS {
                // The quad's own corner order is `QUAD_UV`'s, so the winding it
                // inherits is the face's and the two triangles below are the
                // `0 1 2, 0 2 3` every other mesh here uses.
                for uv in &QUAD_UV {
                    let s = (column as f32 + uv[0]) * step;
                    let t = (row as f32 + uv[1]) * step;
                    let position = bilinear(&face.corners, s, t);
                    vertices.push(MeshVertex::from_normal(
                        position,
                        face.normal,
                        [face.color[0], face.color[1], face.color[2], 1.0],
                        [s, t],
                        &range,
                    ));
                }
            }
        }
    }
    vertices
}

/// The open box's indices: `0 1 2, 0 2 3` per quad, in the order
/// [`open_box_vertices`] emitted them.
#[must_use]
pub fn open_box_indices() -> Vec<u32> {
    let mut indices = Vec::with_capacity(OPEN_BOX_INDEX_COUNT);
    for quad in 0..OPEN_BOX_FACES.len() * OPEN_BOX_QUADS_PER_FACE {
        let base = u32::try_from(quad * 4).expect("a few hundred vertices fit in a u32");
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    indices
}

/// [`open_box_vertices`] as the bytes a storage buffer holds, on the same terms
/// as [`cube_vertex_bytes`].
#[must_use]
pub fn open_box_vertex_bytes() -> Vec<u8> {
    vertex_bytes(&open_box_vertices())
}

#[cfg(test)]
mod tests;
