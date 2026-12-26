//! The frame uniform block `mesh.slang` reads: its layout, shadow-atlas
//! constants and the view constants that ride in it.

use crate::probe::{PROBE_VOLUME_BYTES, ProbeVolume};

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
/// The shadows plan's third decision (`docs/rendering.md`, 2026-08-13): the
/// atlas is a fixed tile grid, the sun's cascades take the first tiles, and the
/// rest are handed out one per shadowed spot and six per shadowed point. A
/// light that gets no tiles still lights and simply does not occlude.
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
/// The shadows plan's first decision (`docs/rendering.md`): six atlas tiles
/// rather than a cube map, so one image, one sampler, one barrier story and one
/// allocator serve the sun, the spots and the points alike. The face order is
/// `+X, -X, +Y, -Y, +Z, -Z` — the cube-map convention — and
/// `crcbl_render::shadow::face_axis` is the one place it is written down on the
/// host, `point_face` in `shaders/mesh.slang` the one place on the device.
pub const SHADOW_POINT_FACES: usize = 6;

/// The side of one **root cell** of the shadow atlas, in texels.
///
/// The largest map `crcbl_render::shadow::AtlasAllocator` can hand out, and one
/// cell of the grid its quadtrees are rooted on — not the side of every map,
/// which, since lights are sized by priority, is whatever level a light's
/// coverage earned it.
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
/// * `pcss` — the shadows plan's (`docs/rendering.md`) ninth, tenth and
///   eleventh decisions together: a blocker search sizes the sun's rotated disc
///   per fragment, and a punctual map takes that disc at its fixed reach.
///   **What ships**, and what every golden in this workspace was blessed under.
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
/// `float4x4`, the irradiance clipmap's [`PROBE_VOLUME_BYTES`] header, the LOD and
/// fog rows, the sky's three spherical-harmonic rows, the previous frame's
/// `float4x4`, the vertex pool's `uint4`, [`SHADOW_ATLAS_TILES`] `float4` of
/// atlas rectangles and the shadow filter's closing `uint4`. Checked against the
/// `Offset` decorations `slangc` emits by this module's
/// `the_uniform_block_matches_the_offsets_slangc_emits`.
pub const FRAME_UNIFORMS_SIZE: usize = 96
    + 64 * SHADOW_CASCADES
    + 48
    + 64 * SHADOW_LIGHT_TILES
    + PROBE_VOLUME_BYTES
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
    192 + 64 * SHADOW_CASCADES + 64 * SHADOW_LIGHT_TILES + PROBE_VOLUME_BYTES;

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
    /// sun sat beside it here as a direction and a colour until the light list
    /// existed; it is [`GpuLight`](crate::light::GpuLight) row now, and the
    /// shader has no special case for it.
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
    /// This slot held the LOD selection numbers until the light list arrived,
    /// and **no shader had read them since hysteresis landed**: the projection
    /// moved into `draw_gen.slang`, which owns the state it needs, and
    /// `mesh_cluster.slang`'s amplification stage reads that pass's answer
    /// rather than the numbers. A dead vector in a block every pipeline binds
    /// is not somewhere to leave a value nothing reads.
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
    /// The irradiance-probe grid: where the probes are, how far apart, and how
    /// many.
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
    /// [`PROBE_VOLUME_BYTES`] and moved every member after it — and no golden
    /// moved anyway, because the offsets are a contract between this struct and
    /// `mesh.slang`'s block, and the two changed together.
    ///
    /// [`ProbeVolume::default`]: crate::probe::ProbeVolume::default
    pub probes: ProbeVolume,
    /// The LOD selection numbers, the same four lanes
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
    /// [`GpuInstance::previous_transform`](crate::mesh::GpuInstance::previous_transform).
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
    /// The vertex layout's two streams live in one buffer: the first
    /// [`POSITION_STRIDE`](crate::mesh::POSITION_STRIDE) bytes per vertex of
    /// positions, then [`ATTRIBUTE_STRIDE`](crate::mesh::ATTRIBUTE_STRIDE)
    /// bytes per vertex of attributes. A vertex `v`'s position is at word `3 v`
    /// and its attributes at word `x + 5 v`, which is the only thing a shader
    /// cannot derive for itself — the boundary is the pool's capacity, and a
    /// shader has never been told that.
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
    /// **This is what replaced a tile index into a fixed grid**, which is what
    /// the shadows plan's (`docs/rendering.md`) atlas allocator did: a slot's
    /// map used to be a cell of an [`SHADOW_ATLAS_COLUMNS`] by
    /// [`SHADOW_ATLAS_ROWS`] grid the shader derived from the index, so every
    /// map was one size and could only be that size. Reading the rectangle
    /// instead lets a far or small light take a halving of a cell with no
    /// second sampling path anywhere — `mesh.slang`'s `atlas_uv` and
    /// `atlas_step` are the whole of the reading side.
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
        bytes[at..at + PROBE_VOLUME_BYTES].copy_from_slice(&self.probes.to_bytes());
        at += PROBE_VOLUME_BYTES;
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
/// The shadows plan's eighth decision (`docs/rendering.md`): the cascade switch
/// is a band rather than a step, so over the last of this much of a cascade's
/// reach both cascades are sampled and their answers mixed by distance. The
/// shader's copy carries the sweep the tenth came out of.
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
/// 2019), and the paper's own value for the pixel filter's width. The lighting
/// plan (`docs/rendering.md`) argues for the specular antialiasing, and this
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
