//! Where each shadow map looks, and how far: the sun's cascades, a spot light's
//! cone and a point light's six faces.
//!
//! The shadows (`docs/rendering.md`), arithmetic half. This module owns the
//! matrices and the tile budget; [`crate::forward`] owns the atlas, the
//! depth-only pipeline and the per-tile cull that fills them. The split is
//! where the testable part is: a cascade matrix is a pure function of a camera
//! and a light direction, a spot's is a pure function of the light, and the
//! tile budget is a pure function of the light list — so every claim below is
//! checked here without a device in the room.
//!
//! # One atlas, [`TILES`] slots, and an allocator behind them
//!
//! The maps live side by side in a single `D32Float` image rather than as layers
//! of an array. That is a consequence of the render graph, not a preference: a
//! [`crate::graph`] render pass attaches an *image*, and there is no way to
//! attach layer `i` of one. Tiles need nothing the graph does not already have —
//! the shadow pass sets a viewport over a tile and draws — so the tile count is
//! a constant either side of the seam and not a feature request.
//! `mesh.slang`'s `shadow_atlas` says the same from the sampling side.
//!
//! A **slot** is one map: an index into the frame block's matrices, and the
//! number a light's row carries. The split of them is the shadows plan's
//! (`docs/rendering.md`) 2026-08-13 decision: **the sun's cascades take the
//! first [`CASCADES`] slots and the rest are handed out one per shadowed spot
//! and [`POINT_FACES`] per shadowed point**, with [`LIGHT_TILES`] of them. A
//! light that gets no slots still lights and simply does not occlude, which is
//! what makes the budget a quality knob rather than a correctness cliff — see
//! [`Selection`].
//!
//! **Where a slot's map lives in the image is a separate question, and
//! [`AtlasAllocator`] answers it.** The atlas rung: the image is a quadtree
//! over [`ATLAS_COLUMNS`] by [`ATLAS_ROWS`] root cells of [`TILE`] texels, a
//! map takes a whole cell or a halving of one down to [`MIN_TILE`], and the
//! shader reads the rectangle it landed in — see [`Selection::atlas_rect`] and
//! `mesh.slang`'s `atlas_uv`.
//!
//! **What asks for a halving is the priority rung, and it is `coverage`**:
//! how much of the frame's height a light's map covers on screen decides both
//! which lights are worth a run of tiles and how large each of those tiles is.
//! A light covering less than `WHOLE_CELL_COVERAGE` takes a quarter of a cell,
//! and each halving of its coverage below that takes another —
//! `tile_level` is the ladder and `LEVEL_HOLD_RATIO` the band that stops a
//! light on a threshold halving and doubling its map every frame. A frame whose
//! lights all clear the top of the ladder lays out exactly as the fixed grid
//! did, cell for cell.
//!
//! # Two budgets, because they buy different things
//!
//! [`LIGHT_TILES`] is atlas space and [`LIGHT_SLOTS`] is *cull* space, and the
//! two stopped being one number the moment a light could own six tiles:
//!
//! * A tile is [`TILE`]² of `D32Float`, and the atlas is allocated once for the
//!   renderer's life. [`POINT_FACES`] of them is what a point light needs to be
//!   shadowable at all, since its faces have to fit in the region together, and
//!   [`LIGHT_TILES`] holds two such runs with two tiles over — so two cubes and
//!   two cones fit side by side.
//! * A slot is one shadowed *light*, and what it costs is a
//!   [`DrawGen`](crate::draw_gen::DrawGen) — roughly five megabytes, most of it
//!   per-instance LOD hysteresis state that is device-local and permanent. The
//!   shadows plan's fourth decision is that a point light gets **one** of these
//!   rather than one per face: the six faces' union is the light's sphere,
//!   which is what the cull tests against anyway, so one visible set feeds all
//!   six draws through six matrices into six tiles. A face draws what is behind
//!   it and the rasteriser discards it.
//!
//! So the light region holds two point lights *and* two spots, or [`LIGHT_SLOTS`]
//! spots, and a frame with more shadow-worthy lights than either budget covers
//! shadows the most influential ones it can fit and lights the rest without
//! occluding. A *third* point light is what no longer fits: three cubes are three
//! times [`POINT_FACES`] tiles and the region is not that long.
//!
//! # The 2026-08-26 re-tiling, which cost no memory
//!
//! The region held [`POINT_FACES`] tiles and one over until 2026-08-26, so
//! exactly one point light in any scene could occlude — and a rig with a light
//! either side of a walkway, which is an ordinary rig, had the torch that lost
//! the tie *re-lighting* the shadow its twin cast. Widening the grid by a column
//! and a row while shrinking [`TILE`] to match leaves [`atlas_extent`] where it
//! was to the texel, so the image, its `D32Float` format and its memory are
//! unchanged and the whole cost is per-tile resolution. What is *not* free is
//! [`LIGHT_SLOTS`]: a slot is a [`DrawGen`](crate::draw_gen::DrawGen), so the
//! culls this budget added are device-local memory the atlas did not ask for.
//!
//! # Which filter samples them, and the seam that shows two at once
//!
//! [`r_shadow_filter`] is the one knob here that reaches into `mesh.slang`'s
//! sampling rather than into this module's arithmetic: the shadow filter ladder
//! has three filter rungs and, until it existed, only the top one was in the
//! tree. [`Filter`] is the set, [`filter()`] is the near side of the comparison
//! and [`shipped_filter`] is the far one.
//!
//! **The seam is per pixel and not per pass**, which is what [`r_shadow_split`]
//! buys and what makes it unlike `crate::ssao::r_ssao_split`: the occlusion
//! gather is a full-screen pass, so its two sides are two recordings under two
//! scissors and cost one target's worth of fragments between them. The filter
//! lives in a scene draw, where a second recording is every triangle again — so
//! the two modes and the seam's column ride in
//! [`crcbl_shaders::mesh::FrameUniforms::shadow_filter`] and the fragment picks
//! its own side. `crate::split`'s header carries both shapes.
//!
//! **`pcss` is the default and is what every golden was blessed at**, and a
//! frame nobody has touched either variable on writes a row of zeroes — one
//! mode in both lanes and no column — which is the picture this engine drew
//! before the row existed.
//!
//! # Stability: a sphere around the eye, snapped to texels
//!
//! The classic cascade shimmer is a shadow edge crawling along a static surface
//! while the camera moves. It has two causes and this module removes both:
//!
//! * **The cascade's extent changing with the camera's orientation.** A box
//!   fitted to the split's view frustum is tight but rotates with the camera, so
//!   every frame resamples the same geometry at a different scale. [`Cascades`]
//!   uses a *sphere* instead, and its radius is [`Cascades::far`] — a number that
//!   depends on the split alone. Rotating the camera cannot change it.
//! * **The cascade's origin moving by a fraction of a texel.** Fixed by
//!   quantising the light-space origin to whole texels, which is what
//!   `snap_to_texel` does and what the ortho box below is built around.
//!
//! The cost of the sphere is resolution: a sphere of radius `r` centred on the
//! eye covers everything within `r`, including the half of it behind the camera
//! that will never be shaded. A frustum-fitted box would be roughly twice as
//! dense for the same tile. That is the trade, taken deliberately: the tight fit
//! is the version that has to branch on [`Projection`](crate::Projection) — an
//! orthographic camera has no field of view to build corners from — and a shadow
//! pass that is correct on one projection and wrong on the other is worse than
//! one that is uniformly coarser.

mod atlas;
mod cadence;
mod filter;
mod selection;
#[cfg(test)]
mod tests;

use glam::{Mat4, Vec3, Vec4Swizzles};

pub use atlas::{AtlasAllocator, MIN_TILE, TILE_LEVELS, Tile, TileRect};
pub use cadence::{Cadence, GROUPS, Group, r_shadow_cadence, r_shadow_faces};
#[cfg(test)]
pub(crate) use filter::FILTER_SWITCH;
pub use filter::{Filter, filter, r_shadow_filter, r_shadow_split, shipped_filter, split_at};
pub use selection::{Assignment, Selection};

use crate::camera::Camera;
use crate::cull::Frustum;
use crate::light::{Light, PointLight, SpotLight};

/// How many cascades the sun's shadow map is split into.
///
/// The shader's number, not a second one: `crcbl_shaders::mesh` is where it
/// lives and where it is checked against the `.slang` sources, because the
/// uniform block's layout depends on it.
pub const CASCADES: usize = crcbl_shaders::mesh::SHADOW_CASCADES;

/// How many **tiles** the atlas has for shadowed lights beside the cascades.
///
/// The shader's number for the same reason [`CASCADES`] is: the frame block
/// carries one matrix per light tile, so a block sized differently on the two
/// sides puts every member after it at the wrong offset.
pub const LIGHT_TILES: usize = crcbl_shaders::mesh::SHADOW_LIGHT_TILES;

/// Tiles one point light's shadow map is: the six faces of a cube.
///
/// The shader's number as well, because it is how far apart two of a light's
/// tiles are and `mesh.slang`'s `point_face` adds it to a row's base.
pub const POINT_FACES: usize = crcbl_shaders::mesh::SHADOW_POINT_FACES;

/// How many lights a frame can shadow at once.
///
/// **Not a shader number**, unlike [`LIGHT_TILES`], and the module docs say why:
/// nothing in a shader counts lights, and what this bounds is the number of
/// [`DrawGen`](crate::draw_gen::DrawGen)s the renderer holds — one cull per
/// shadowed light, whether that light is one tile or six.
///
/// Four, which is what the light region is sized for: two point lights' cubes
/// and two spots' maps beside them. A fifth shadowed light is refused here, and a
/// *third* point light is refused by [`Selection`] running out of tiles rather
/// than by a rule of its own — the two budgets bind in different places, which
/// is why they are two numbers.
pub const LIGHT_SLOTS: usize = 4;

/// The side of one **root cell** of the shadow atlas, in texels.
///
/// The largest map the allocator can hand out and the size of every cell of the
/// grid the quadtree's roots are laid out on — not the size of every map, which
/// is [`Assignment::level`]'s answer and varies with `coverage`.
///
/// **A host number, and no longer the shader's.** `mesh.slang` used to declare
/// it because every shadow bias there is denominated in the texels of the map
/// being sampled, and while every map was a whole cell the two were the same
/// number; since the priority rung they are not, and the shader reads each map's
/// own side out of its `shadow_atlas_rect` instead. What it sizes here is the
/// image — see [`atlas_extent`] — which is a fact about the resource the
/// renderer allocates and about nothing a shader can see.
pub const TILE: u32 = crcbl_shaders::mesh::SHADOW_TILE;

/// Tiles across the atlas.
///
/// At least [`CASCADES`], which is what keeps the cascades in the top row at the
/// origins they were blessed at — see [`tile_origin`].
pub const ATLAS_COLUMNS: u32 = crcbl_shaders::mesh::SHADOW_ATLAS_COLUMNS;

/// Tiles down it.
///
/// A grid rather than one row: a point light is [`POINT_FACES`] tiles of exactly
/// this kind, and a single row holding [`TILES`] of them beside the cascades
/// would be an image several times wider than it is tall, for no gain. The
/// addressing below is written in terms of both extents, and so is
/// `mesh.slang`'s.
pub const ATLAS_ROWS: u32 = crcbl_shaders::mesh::SHADOW_ATLAS_ROWS;

/// Tiles in the whole atlas: [`CASCADES`] for the sun and [`LIGHT_TILES`] for
/// the lights that fit.
pub const TILES: usize = (ATLAS_COLUMNS * ATLAS_ROWS) as usize;

const _: () = assert!(
    TILES == CASCADES + LIGHT_TILES,
    "every tile of the grid is either a cascade's or a light's; a grid with a \
     tile nothing owns is atlas nothing writes and nothing samples"
);

const _: () = assert!(
    LIGHT_SLOTS <= LIGHT_TILES,
    "a slot with no tile to render into is a cull dispatch whose result nothing \
     can sample"
);

/// The widest half-angle a spot can have and still be given a tile, in radians.
///
/// A spot's map is one perspective projection whose field of view is twice the
/// cone's outer half-angle, and a projection's field of view cannot reach 180°:
/// the tangent runs to infinity and the matrix stops being one. So a cone wider
/// than this is **refused a tile** rather than given a map that covers part of
/// it — [`Selection`] is where that happens, and the light then lights without
/// occluding, which is the same honest degradation as running out of tiles.
///
/// 80° leaves `tan` at under six, so the near plane's footprint stays a sane
/// multiple of the tile it is rendered into.
pub const MAX_SPOT_HALF_ANGLE: f32 = 80.0 * std::f32::consts::PI / 180.0;

/// A punctual light's near plane, in world units.
///
/// Everything nearer than this to the light is inside it and casts nothing. It
/// is the only knob a perspective shadow map's depth distribution really has —
/// under reversed-Z the precision piles up at the near plane, so this being
/// small is what makes a caster far from the light cheap in depth resolution and
/// not the other way round.
///
/// One number for a spot's cone and a point light's faces, because it is one
/// piece of knowledge: how close to a light something has to be before it stops
/// being a caster and starts being the light's own housing.
const PUNCTUAL_NEAR: f32 = 0.05;

/// How far from the eye the sun's shadows reach, in world units.
///
/// Past this every surface is lit: the last cascade's box ends, the sampling
/// code takes its out-of-bounds path, and a distant hillside is simply not
/// shadowed. That is the honest failure for a shadow map, and the alternative —
/// extending the last cascade to the far plane — spends the whole atlas on
/// geometry too far away to see the result on.
///
/// Not a field on [`DirectionalLight`](crate::DirectionalLight): it is a
/// property of how much shadow detail a *view* is willing to pay for, which
/// belongs on the per-camera stack when there is one to put it on.
pub const DISTANCE: f32 = 24.0;

/// How much of the practical split scheme is logarithmic rather than uniform.
///
/// The two extremes are both wrong in the usual way: a uniform split gives the
/// nearest cascade — the one filling most of the screen — almost no resolution,
/// and a fully logarithmic one gives the far cascades so little that their
/// texels are visible as steps. `0.7` is the conventional compromise and is
/// where every reference implementation of this scheme sits.
const SPLIT_LAMBDA: f32 = 0.7;

/// Distance in front of the light's near plane that still writes depth, in world
/// units.
///
/// A caster between the sun and the cascade's sphere is outside the sphere and
/// must still darken what is inside it, so the light's box is pulled back this
/// far and its near plane put at zero. Too small and a tall object stops casting
/// as the camera approaches its base; too large and the depth range stretches
/// for nothing.
///
/// **It used to set the size of a light leak, and no longer does.** The sun's
/// bias was denominated in shadow-clip depth, so its world meaning was this
/// number plus `2 * radius` — 88 m on the outer cascade, of which 40 was this —
/// and a bias of 0.0094 in clip was 0.83 m of world slack against walls 0.15 m
/// thick. [`DEPTH_BIAS_TEXELS`] is what removed the coupling; this is a caster
/// budget again.
///
/// **Taken from the shader rather than declared here**, because the sampling
/// side inverts the box this builds: `mesh.slang`'s `sun_penumbra_texels` reads
/// `2 * radius + SHADOW_CASTER_REACH` back out of a shadow-clip depth to get the
/// metres a penumbra is sized from. Two declarations would let the matrix and
/// its inverse drift apart.
const CASTER_REACH: f32 = crcbl_shaders::mesh::SHADOW_CASTER_REACH;

/// The constant part of the sun's shadow comparison bias, in **texels of the
/// cascade the fragment landed in**.
///
/// # Texels, because a texel is what acne is made of
///
/// Acne is the shadow map quantising a receiver's own depth away across one
/// texel, so what has to be covered is a world distance: the footprint of one
/// texel, times how fast the surface climbs across it. `sun_visibility` in
/// `shaders/mesh.slang` converts through `2 * radius / TILE` — the footprint of
/// one texel of a cascade of that radius — and offsets the world position
/// towards the light before projecting, exactly as `punctual_visibility` does
/// for a cone or a cube face. One denomination for both light types.
///
/// The number this replaced was denominated in shadow-clip depth, which for an
/// orthographic projection is linear and therefore looks like a world distance
/// — the argument the shader used to carry. What it actually scaled with was the
/// cascade's whole depth range, [`CASTER_REACH`] included, so it grew when a
/// scene needed more caster reach and shrank when it needed less. The visible
/// consequence was `apps/lantern`'s room: a lit strip 0.60 m wide along the foot
/// of a wall, and a band down the left of the back wall three times too bright.
///
/// # This is the term the offset cannot predict, and one scene sets it
///
/// Depth quantisation is not what it covers: a cascade's range is tens of metres
/// over a `D32Float`, so that error is micrometres, and what a texel's footprint
/// explains on the facet the fragment is actually on is
/// [`NORMAL_OFFSET_TEXELS`]' job — it walks the lookup sideways until it reads a
/// texel the receiver owns. What is left over is the **seam between two
/// facets**: adjacent triangles of a tessellated surface climb at different
/// rates, and the texel their shared edge falls in stores the steeper one's
/// depth wherever the lookup lands. No offset read off either facet predicts the
/// other's, and this is what covers the difference.
///
/// `crcbl_render::scene::demo`'s dunes patch is the surface that sets it — an
/// analytic height field sampled onto one-metre quads, so a facet's neighbours
/// are as far from it in slope as anything in the tree. Counting the pixels in
/// its lit valley floor that sit more than ten luma below the median of their
/// own neighbourhood, at [`NORMAL_OFFSET_TEXELS`] held at two, on radv at
/// 1280×960:
///
/// | Constant, in texels | Dark pixels in the valley |
/// | ------------------- | ------------------------- |
/// | 0                   | 173                       |
/// | 0.5                 | 45                        |
/// | 1 (shipped)         | 24                        |
/// | 1.5                 | 24                        |
/// | 2                   | 24                        |
/// | 3                   | 24                        |
///
/// One is where the count stops falling, and there is **no margin above it**:
/// what it covers is a bounded, understood quantity rather than a cover for an
/// unknown, so buying margin in it is buying `apps/lantern`'s wall-foot strip
/// back for nothing.
///
/// # Three was the number while the second term was a depth bias
///
/// It fell to one when [`NORMAL_OFFSET_TEXELS`] replaced a slope-scaled *depth*
/// bias — the same count, but moving the receiver towards the light rather than
/// across its own map. That term is what the wall-foot strip was made of:
/// `apps/lantern`'s floor lies at a slope of 3.17, so two texels per unit of
/// `tan` was six and a half texels of depth slack wherever the sun grazes, on
/// top of this constant's three.
///
/// Measured through `apps/lantern`'s 1280×960 review frame on radv, walking the
/// floor out from the `-x` wall at `room::SHADED_FLOOR`'s own line:
///
/// | Artefact                                | Depth-biased slope | Normal offset |
/// | --------------------------------------- | ------------------ | ------------- |
/// | Peak luma in the strip at the wall's foot | 140.3             | 51.0          |
/// | Lit strip's half-fall width             | 0.391 m            | none          |
/// | Cornice lift over the shadowed back wall | 78.3 luma          | 11.7 luma     |
/// | Dark pixels in the dunes' valley floor  | 60                 | 24            |
///
/// **51.0 is the shadowed floor's own value**, which is what makes the second
/// column say the leak is gone rather than narrowed: the profile never rises
/// above the shadow it is walking through, so there is no half-fall to measure.
/// `crcbl_render::scene::demo`'s dunes patch reads 5 dark pixels before and 3
/// after at the golden's own 256×192.
///
/// What it cost is recorded rather than hidden: the brass block's foot picks up
/// a scalloped fringe a couple of pixels deep, on the period of the shadow
/// texel, where the offset walks a receiver near a silhouette across the edge of
/// its own caster. It is the standard cost of this direction, it is bounded by
/// the offset itself, and it is a tenth the size of the strip it replaced.
///
/// # And a half back, when the filter grew a radius
///
/// One held while the filter was a 3×3 box, whose furthest tap is one texel out.
/// `mesh.slang`'s `SHADOW_FILTER_TEXELS` reaches two, and a tap two texels out
/// reads a depth two texels' worth of the receiver's own slope away — which this
/// constant, and not [`NORMAL_OFFSET_TEXELS`], is what covers: an offset along
/// the normal moves every tap together and cannot close a gap between them. The
/// dunes patch, counted as above with the disc filter at two texels:
///
/// | This constant | Dark pixels in the valley | Strip at the wall's foot |
/// | ------------- | ------------------------- | ------------------------ |
/// | 1             | 47                        | none                     |
/// | 1.5 (shipped) | 25                        | none                     |
/// | 2             | 24                        | 0.015 m                  |
///
/// A half-texel is where the count returns to what the box filter had and the
/// strip has not yet come back. Two buys one more dark pixel and 15 mm of lit
/// floor at the wall — a fortieth of the 0.391 m the seventh decision removed,
/// but the wrong direction — so 1.5 ships.
///
/// # The console reads the cell, not this constant
///
/// [`r_shadow_bias`] declares this value as its own default and
/// [`Cascades::params`] reads that variable, so the count a frame is drawn with
/// is whatever the console holds. It is there for
/// `apps/sundial`'s comparison: acne and peter-panning are pulled in opposite
/// directions by this number and a fixture is the only place that trade can be
/// looked at. The variable's range starts at zero, which is where the acne it
/// covers is read, and stops comfortably past 112 texels, which is where
/// `apps/sundial`'s plinth has lost its shadow over the whole strip that
/// fixture's camera can see — so nothing at the top of it draws anything the
/// walk has not already drawn.
const DEPTH_BIAS_TEXELS: f32 = 1.5;

/// How far along its own geometric normal a receiver is moved before the sun's
/// shadow lookup, per unit of `sin(acos(Ng·L))`, in the same texels.
///
/// `Ng` and not `N`: the offset is read off the rasterised facet, which is
/// `geometric_normal_of` in `shaders/mesh.slang` and its own reason. Why the
/// direction is the normal and not the light, and why a sine bounds it where the
/// tangent it replaced had to be clamped, is `shadow_normal_offset` in that file.
///
/// # What sets it, and what caps it
///
/// The dunes patch again, at [`DEPTH_BIAS_TEXELS`] held at one and the filter
/// still a 3×3 box, counted the same way, on radv at 1280×960:
///
/// | Offset, in texels | Dark pixels in the valley |
/// | ----------------- | ------------------------- |
/// | 0                 | 1159                      |
/// | 1                 | 74                        |
/// | 2 (shipped)       | 24                        |
/// | 3                 | 22                        |
/// | 4                 | 22                        |
///
/// Two is where the count reaches its floor — the last two rows are two pixels
/// apart, which is the noise in this measurement — and the ceiling above it is
/// **the thinnest wall in the tree**. An offset moves a receiver bodily, so one
/// larger than the geometry it stands against moves it through: at
/// [`DISTANCE`]'s outer cascade a texel is 62.5 mm of world, so two of them is
/// 125 mm and `apps/lantern`'s walls are a shell of `room::SHELL`, which is
/// 150 mm. Three would be 187.5 mm and past it. That bound is a property
/// of the scene rather than of this number, so it is the *reason* two is shipped
/// rather than three and not a claim that a leak was seen — none was.
///
/// # The console reads the cell here too
///
/// [`r_shadow_normal_offset`] declares this value as its default, on
/// [`DEPTH_BIAS_TEXELS`]' terms exactly and for its reason. **The ceiling is a
/// long way past the bound above**, and deliberately: two texels is what ships
/// because three would move a receiver through `apps/lantern`'s shell, and a
/// variable that stopped at the shipped count could not show what walking
/// through one looks like. It stops comfortably past 44 texels, which is where
/// `apps/sundial`'s plinth loses its whole shadow rather than only its contact —
/// that fixture's
/// `the_two_bias_counts_trade_acne_against_the_plinths_own_contact` is what
/// measured it.
const NORMAL_OFFSET_TEXELS: f32 = 2.0;

crcbl_console::convar! {
    /// The sun's constant shadow bias, in texels of the cascade a fragment
    /// landed in. Too little draws acne; too much lifts a shadow off its caster.
    pub static r_shadow_bias: f32 in 0.0 ..= 128.0 = DEPTH_BIAS_TEXELS;
}

crcbl_console::convar! {
    /// How far along its own normal a receiver moves before the sun's shadow
    /// lookup, in the same cascade texels.
    pub static r_shadow_normal_offset: f32 in 0.0 ..= 64.0 = NORMAL_OFFSET_TEXELS;
}

/// The cascade matrices a frame shades and culls with.
///
/// One [`Mat4`] per cascade plus the split distances the fragment stage selects
/// between them with. Everything here is what goes into
/// `crcbl_shaders::mesh::FrameUniforms`; nothing in it names a GPU resource.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cascades {
    /// World → cascade `i`'s shadow clip. Orthographic and **reversed-Z**, like
    /// every other projection in the engine.
    pub view_proj: [Mat4; CASCADES],
    /// How far from the eye cascade `i` reaches, in world units, and therefore
    /// the radius of the sphere it is fitted to.
    ///
    /// A `[f32; 4]` rather than a `[f32; CASCADES]` because that is the shape
    /// the uniform block's `float4` takes; components past [`CASCADES`] repeat
    /// the last real split, so an out-of-range read — which cannot happen —
    /// would select the widest cascade rather than a zero that shadows
    /// everything.
    pub far: [f32; 4],
}

impl Cascades {
    /// The cascade split distances, nearest first.
    ///
    /// The practical split scheme: a blend of a logarithmic and a uniform
    /// division of `near .. DISTANCE`, weighted by [`SPLIT_LAMBDA`].
    fn splits(near: f32) -> [f32; CASCADES] {
        let mut out = [DISTANCE; CASCADES];
        for (index, far) in out.iter_mut().enumerate() {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a cascade index is at most four"
            )]
            let ratio = (index + 1) as f32 / CASCADES as f32;
            let logarithmic = near * (DISTANCE / near).powf(ratio);
            let uniform = near.mul_add(1.0 - ratio, DISTANCE * ratio);
            *far = SPLIT_LAMBDA.mul_add(logarithmic, (1.0 - SPLIT_LAMBDA) * uniform);
        }
        out
    }

    /// Builds this frame's cascades for `camera` under a light shining *from*
    /// `to_light`.
    ///
    /// `to_light` is the same "towards the light" convention
    /// [`DirectionalLight::direction`](crate::DirectionalLight::direction) uses,
    /// and it does not have to be normalised.
    ///
    /// # Panics
    ///
    /// If `to_light` has no direction — a zero or non-finite vector — or if the
    /// camera is degenerate, on [`Camera::view`]'s terms. Both produce a matrix
    /// of `NaN`s that reaches the shader as an empty shadow map, which is the
    /// failure mode this whole slice can hide behind.
    #[must_use]
    pub fn new(camera: &Camera, to_light: Vec3) -> Self {
        let to_light = to_light.normalize_or_zero();
        assert!(
            to_light.length_squared() > 0.0,
            "the sun must point somewhere: {to_light:?} has no direction"
        );
        // Only the eye is read, so an orthographic camera needs no special case:
        // the sphere is centred on the eye whatever the projection is.
        let eye = camera.eye;
        assert!(eye.is_finite(), "the camera's eye is not finite: {eye:?}");

        let near = match camera.projection {
            crate::camera::Projection::Perspective { near, .. }
            | crate::camera::Projection::Orthographic { near, .. } => near.max(f32::MIN_POSITIVE),
        };
        let splits = Self::splits(near);

        let mut view_proj = [Mat4::IDENTITY; CASCADES];
        for (index, matrix) in view_proj.iter_mut().enumerate() {
            *matrix = cascade_matrix(eye, to_light, splits[index]);
        }
        // The last real split fills the unused components; see `far`.
        let mut far = [splits[CASCADES - 1]; 4];
        far[..CASCADES].copy_from_slice(&splits);
        Self { view_proj, far }
    }

    /// The `shadow_params` vector the fragment stage reads: the atlas's two
    /// texel sizes, then the constant and normal-offset biases — the biases in
    /// **cascade texels**, which is the unit this module's `DEPTH_BIAS_TEXELS`
    /// explains and `sun_visibility` in `shaders/mesh.slang` converts.
    ///
    /// **The two biases come from [`r_shadow_bias`] and
    /// [`r_shadow_normal_offset`] rather than from the constants**, whose values
    /// those variables declare as their defaults. This vector is rebuilt for
    /// every frame's block, so a cell moved between two frames reaches the second
    /// of them — which is what makes the pair a comparison a person can walk
    /// rather than a rebuild.
    ///
    /// **Both texel sizes, even where the grid is square and they are equal.**
    /// The shader's PCF kernel steps in *tile* space and scales by
    /// [`ATLAS_COLUMNS`] and [`ATLAS_ROWS`] to get back to one shadow-map texel,
    /// so a grid that is not square — which it stops being the moment a point
    /// light's six tiles arrive — needs the two apart. Deriving one from the
    /// other is how that kernel ends up sampling a rectangle.
    #[must_use]
    pub fn params() -> [f32; 4] {
        let (width, height) = atlas_extent();
        #[expect(
            clippy::cast_precision_loss,
            reason = "an atlas extent is a few thousand texels"
        )]
        let inverse = [1.0 / width as f32, 1.0 / height as f32];
        [
            inverse[0],
            inverse[1],
            r_shadow_bias.get_f32(),
            r_shadow_normal_offset.get_f32(),
        ]
    }
}

/// The shadow atlas's extent in texels: an [`ATLAS_COLUMNS`] by [`ATLAS_ROWS`]
/// grid of [`TILE`]-sided tiles.
#[must_use]
pub const fn atlas_extent() -> (u32, u32) {
    (TILE * ATLAS_COLUMNS, TILE * ATLAS_ROWS)
}

/// Where root cell `index` starts in the atlas, in texels.
///
/// Row-major, so the first cells are the top row while [`ATLAS_COLUMNS`] is at
/// least [`CASCADES`]. That is the arrangement the cascade goldens were blessed
/// under; the texels themselves move whenever [`TILE`] or [`ATLAS_COLUMNS`]
/// does, so a change to either is one those goldens have to be re-blessed
/// through.
///
/// **A cell, not a slot.** It is [`AtlasAllocator`]'s root order — where a
/// level-0 tile lands — and a slot's map is wherever the allocator put it, which
/// is [`Selection::atlas_rect`]. The two coincide while every map takes a whole
/// cell, which is what this rung shipped with.
#[must_use]
pub const fn tile_origin(index: usize) -> (u32, u32) {
    let index = index as u32;
    (
        TILE * (index % ATLAS_COLUMNS),
        TILE * (index / ATLAS_COLUMNS),
    )
}

/// Which atlas tile light tile `tile` of the light region is.
///
/// The one place the "cascades first, then the lights" split is written down.
/// Both the viewport the shadow pass sets and the tile `mesh.slang` samples come
/// through it — the shader's own `light_tile` is the same arithmetic, and
/// `crcbl_shaders::mesh`'s drift test is what holds the two together.
#[must_use]
pub const fn light_tile(tile: usize) -> usize {
    CASCADES + tile
}

/// How many light tiles `light` needs to be shadowed: [`POINT_FACES`] for a
/// point light, one for a spot.
///
/// The whole of what makes the light region a run allocator rather than an array
/// of slots, so it is one function both [`Selection`] and [`crate::forward`] ask
/// rather than a `match` each.
#[must_use]
pub const fn tile_span(light: &Light) -> usize {
    match light {
        Light::Point(_) => POINT_FACES,
        Light::Spot(_) => 1,
        // **No tiles, and never asked for any**: [`can_be_shadowed`] refuses a
        // rectangle before [`Selection`] reaches this, so the run allocator
        // never sees a zero-length run. The zero is what a rectangle's span
        // actually is rather than a placeholder — an area light has no single
        // view to render a map from, and giving it one is a rung of its own that
        // `docs/backlog/rendering-area-light-gaps.md` carries.
        Light::Rect(_) => 0,
    }
}

/// One cascade's world → shadow-clip matrix: an orthographic box around a
/// sphere of `radius` centred on `eye`, snapped to whole texels.
fn cascade_matrix(eye: Vec3, to_light: Vec3, radius: f32) -> Mat4 {
    // A basis that is not parallel to the light. `Vec3::Y` is the usual up and
    // is wrong for exactly one light — one straight overhead, which is the
    // commonest light there is — so the fallback is picked rather than asserted
    // against.
    let up = if to_light.dot(Vec3::Y).abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    // **The light's view is anchored at the world origin, not at the camera.**
    // That is what makes the snap below mean anything: a view built from the
    // eye moves whenever the eye does, so quantising a position *inside* it
    // quantises a coordinate whose own frame is already sliding — the matrix
    // changes for a sub-texel step and the shimmer the snap exists to remove is
    // still there. Anchored, the frame is a pure function of the light, and
    // every cascade of every frame measures against the same one.
    let view = glam::camera::rh::view::look_at_mat4(Vec3::ZERO, -to_light, up);

    // The snap. The sphere's centre is expressed in that fixed light frame and
    // quantised to whole texels, so a camera that moves by less than one
    // texel's worth of world produces a byte-identical matrix and the shadow
    // edges on a static surface do not move at all.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a tile is a few thousand texels"
    )]
    let texel = 2.0 * radius / TILE as f32;
    let centre = snap_to_texel((view * eye.extend(1.0)).xyz(), texel);

    // Right-handed view space looks down `-z`, so a light-space depth is `-z`.
    // The near end is pulled back past the sphere so a caster standing between
    // the sun and it still writes depth; the far end is the back of the sphere
    // and nothing beyond it can shadow anything inside.
    let farthest = radius - centre.z;
    let nearest = -centre.z - radius - CASTER_REACH;

    glam::camera::rh::proj::directx::orthographic(
        centre.x - radius,
        centre.x + radius,
        centre.y - radius,
        centre.y + radius,
        // **Swapped, and that is the whole reversal** — the same trick, for the
        // same reason, as `Projection::Orthographic`'s. The constructor maps its
        // fifth argument to depth 0 and its sixth to depth 1, so handing it the
        // far distance and then the near one puts 1.0 at the light. That is
        // reversed-Z, and it is what `CompareOp::Greater` everywhere else
        // expects.
        farthest,
        nearest,
    ) * view
}

/// A spot's world → shadow-clip matrix: a **perspective** projection down the
/// cone, reversed-Z, covering the cone exactly.
///
/// # Why there is no texel snap here
///
/// The cascades are snapped to whole texels because their box follows the
/// camera, so a sub-texel step of the eye would otherwise resample a static
/// surface at a new offset and crawl its shadow edges. Nothing about a spot's
/// map depends on the camera: it is a pure function of the light's own position,
/// axis and cone, so a still light produces a byte-identical matrix frame after
/// frame and there is nothing to quantise away. `a_still_spot_produces_the_same_matrix`
/// is the assertion, and it is the same guarantee the snap buys the sun rather
/// than a weaker one.
///
/// The snap could not transfer even if it were wanted: it works by quantising a
/// position in a *fixed light frame* whose texel size is constant across the
/// whole map, and a perspective map's texel covers a world footprint that grows
/// linearly with depth. There is no one step to round to.
///
/// # Panics
///
/// If the light's axis has no direction or its position is not finite. Both
/// produce a matrix of `NaN`s, which reaches the shader as a map that shadows
/// nothing — the failure this whole slice can hide behind.
#[must_use]
pub fn spot_matrix(spot: &SpotLight) -> Mat4 {
    let axis = spot.direction.normalize_or_zero();
    assert!(
        axis.length_squared() > 0.0,
        "a spot must point somewhere: {:?} has no direction",
        spot.direction
    );
    assert!(
        spot.position.is_finite(),
        "the spot's position is not finite: {:?}",
        spot.position
    );

    // A basis that is not parallel to the axis, on `cascade_matrix`'s terms and
    // for its reason: a spot pointing straight down is the commonest spot there
    // is, and it is exactly the one `Vec3::Y` cannot be the up vector of.
    let up = if axis.dot(Vec3::Y).abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let view = glam::camera::rh::view::look_at_mat4(spot.position, spot.position + axis, up);

    // The cone's outer half-angle is the projection's *half* field of view, so
    // the map covers the cone and no more: every texel of the tile is somewhere
    // the light can reach. `SpotLight::outer_angle` may be narrower than the
    // inner one on the way in — `Light::row` widens it rather than trusting it
    // — so the same widening happens here, or the map would be narrower than the
    // cone it is sampled for.
    let outer = spot.outer_angle.max(spot.inner_angle);
    let far = spot.radius.max(PUNCTUAL_NEAR * 2.0);

    glam::camera::rh::proj::directx::perspective(
        2.0 * outer,
        // Square: the tile is, and a cone has no other aspect ratio to have.
        1.0,
        // **Swapped, and that is the whole reversal** — the same trick, for the
        // same reason, as `cascade_matrix`'s orthographic pair and
        // `Projection::Perspective`'s. The constructor maps its third argument
        // to depth 0 and its fourth to depth 1, so handing it the far distance
        // and then the near one puts 1.0 at the light. That is reversed-Z, and
        // it is what `CompareOp::Greater` everywhere else expects.
        far,
        PUNCTUAL_NEAR,
    ) * view
}

/// The direction point-light face `face` looks along.
///
/// **The cube-map convention**: `+X, -X, +Y, -Y, +Z, -Z` as faces 0 to 5. It is a
/// convention rather than a derivation, and the only thing that has to agree with
/// it is `point_face` in `shaders/mesh.slang`, which picks a face out of the
/// largest component of the direction from the light. A shader selecting face 3
/// where the host built face 2's matrix samples a map of somewhere else, and
/// draws a frame that has shadows in it —
/// `every_face_of_a_point_light_covers_its_own_direction_and_no_other` is what
/// refuses that here, and `crcbl`'s `Scene::PointShadow` is what refuses it
/// through the shader.
///
/// # Panics
///
/// If `face` is not one of [`POINT_FACES`] faces.
#[must_use]
pub fn face_axis(face: usize) -> Vec3 {
    match face {
        0 => Vec3::X,
        1 => Vec3::NEG_X,
        2 => Vec3::Y,
        3 => Vec3::NEG_Y,
        4 => Vec3::Z,
        5 => Vec3::NEG_Z,
        _ => panic!("a point light has {POINT_FACES} faces, not a face {face}"),
    }
}

/// A point light's world → shadow-clip matrix for face `face`: a **90°
/// perspective** down that face's axis, reversed-Z.
///
/// The six of them tile the whole sphere exactly, which is what makes selecting
/// one by the major axis of the direction from the light correct rather than
/// approximate: at 90° with a square aspect the frustum's edge planes are the
/// diagonals `|x| = |z|` and `|y| = |z|`, and those are precisely where the major
/// axis changes.
///
/// # Why there is no texel snap here
///
/// [`spot_matrix`]'s reason exactly: nothing about the map depends on the camera,
/// so a still light produces a byte-identical matrix frame after frame and there
/// is nothing to quantise away.
///
/// # Panics
///
/// If the light's position is not finite, or if `face` is not one of
/// [`POINT_FACES`] faces. A non-finite position produces a matrix of `NaN`s,
/// which reaches the shader as a map that shadows nothing — the failure this
/// whole slice can hide behind.
#[must_use]
pub fn point_matrix(point: &PointLight, face: usize) -> Mat4 {
    assert!(
        point.position.is_finite(),
        "the point light's position is not finite: {:?}",
        point.position
    );
    let axis = face_axis(face);
    // A basis that is not parallel to the axis, on `cascade_matrix`'s terms. Two
    // of the six faces look along `Y`, so the fallback is picked rather than
    // asserted against — and *which* up vector a face takes only has to be
    // consistent, because both the matrix that renders the tile and the matrix
    // that samples it are this one. A cube map would have to match the API's own
    // per-face orientation; an atlas of six ordinary maps has no such obligation.
    let up = if axis.y == 0.0 { Vec3::Y } else { Vec3::Z };
    let view = glam::camera::rh::view::look_at_mat4(point.position, point.position + axis, up);

    let far = point.radius.max(PUNCTUAL_NEAR * 2.0);
    glam::camera::rh::proj::directx::perspective(
        // 90°, and it is the field of view that makes six faces a sphere: a
        // narrower one leaves a gap at every face's edge, a wider one overlaps
        // and wastes the tile.
        std::f32::consts::FRAC_PI_2,
        // Square: the tile is, and a cube face has no other aspect ratio.
        1.0,
        // **Swapped, and that is the whole reversal** — `spot_matrix`'s pair,
        // for its reason.
        far,
        PUNCTUAL_NEAR,
    ) * view
}

/// The frustum a point light's **one** cull runs against: the axis-aligned box
/// around its sphere of influence.
///
/// The shadows plan's fourth decision, in the only place it has arithmetic. A
/// cascade and a spot cull against `Frustum::from_view_projection` of the
/// matrix they render with, and a point light has six of those — so it culls
/// against what all six share instead, which is the sphere the light reaches at
/// all. Conservative against every face and against the sphere itself (a box is
/// larger), which is the safe direction: a caster wrongly kept costs vertex
/// work on one face, and one wrongly rejected is a missing shadow.
#[must_use]
pub fn point_frustum(point: &PointLight) -> Frustum {
    let (centre, radius) = (point.position, point.radius);
    // Inward normals, on `Frustum`'s convention: a point is inside a plane when
    // `normal · p + w >= 0`.
    Frustum {
        planes: [
            glam::Vec4::new(1.0, 0.0, 0.0, radius - centre.x),
            glam::Vec4::new(-1.0, 0.0, 0.0, radius + centre.x),
            glam::Vec4::new(0.0, 1.0, 0.0, radius - centre.y),
            glam::Vec4::new(0.0, -1.0, 0.0, radius + centre.y),
            glam::Vec4::new(0.0, 0.0, 1.0, radius - centre.z),
            glam::Vec4::new(0.0, 0.0, -1.0, radius + centre.z),
        ],
    }
}

/// Quantises a light-space position to whole `texel`-sized steps.
///
/// Separate from [`cascade_matrix`] because it is the half that is checkable on
/// its own: "the snapped value is a whole number of texels" is an assertion, and
/// "the shadow does not shimmer" is not.
///
/// All three components, not just the two across the map: the depth range is
/// derived from `z`, so leaving it unquantised would move the near and far
/// planes every frame and with them the depth a given caster stores — which is
/// the same shimmer one axis further in.
fn snap_to_texel(position: Vec3, texel: f32) -> Vec3 {
    if texel <= 0.0 || !texel.is_finite() {
        return position;
    }
    (position / texel).floor() * texel
}
