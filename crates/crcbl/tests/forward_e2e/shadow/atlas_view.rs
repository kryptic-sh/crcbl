//! The atlas viewer.
//!
//! Sundial's milestone 1 owed one diagnostic after the
//! cascade overlay: the atlas *itself* on screen. Everything above this line
//! reads the atlas back on the CPU, which no reviewer can do while looking at a
//! live frame — so a tile that was never rendered into, or one a light was
//! refused, has only ever been visible to a test.
//!
//! `DebugView::ShadowAtlas` is that picture, and it is the one debug view that is
//! a pass rather than a branch in `mesh.slang`. The checks below therefore have
//! to hold two things a lane-reading assertion cannot: that the pass reaches the
//! frame at all, and that the grey it draws is a function of the depth the CPU
//! readback finds at the very texel the shader sampled — not of itself.

use super::harness::{
    BOX_AT, CUBE_AT, ShadowFrame, ShadowScene, difference, overhead_camera, render_scene,
    render_scenes, sun,
};
use crate::mesh_scene::MESH_EXTENT;
use crcbl::hal::Format;

/// The sun's scene, with the atlas viewer on or off.
///
/// The same open box and hanging cube every check above draws, because what is
/// being looked at is the atlas rather than the scene: the cascades are filled
/// by a caster and the light region is empty, which is exactly the pair of
/// states the picture has to tell apart.
fn render_atlas_view(on: bool) -> ShadowFrame {
    let prepare = move |renderer: &mut crcbl::render::ForwardRenderer| {
        crate::mesh_scene::place(
            renderer,
            crcbl::render::scene::DEMO_OPEN_BOX,
            crcbl::render::scene::DEMO_UNTINTED,
            crcbl::math::Mat4::from_translation(BOX_AT),
        );
        renderer.set_atlas_view(on);
    };
    render_scene(&ShadowScene {
        prepare: &prepare,
        camera: overhead_camera(),
        sun: crcbl::render::DirectionalLight {
            direction: sun(1.0),
            ..crcbl::render::DirectionalLight::default()
        },
        model: crcbl::math::Mat4::from_translation(CUBE_AT),
    })
}

/// Where the atlas is drawn in this frame, in pixels: `xy` the corner and `zw`
/// the size.
///
/// The renderer's own letterbox rather than a second one — `begin_frame` writes
/// the block with this function — so a change to how the atlas is fitted moves
/// the readings below with it instead of leaving them measuring whatever now
/// falls there. The rectangles are irrelevant to it and are passed empty.
fn atlas_on_screen() -> [f32; 4] {
    crcbl::shaders::atlas_view::AtlasViewParams::letterboxed(
        MESH_EXTENT,
        crcbl::render::shadow::atlas_extent(),
        [[0.0; 4]; crcbl::shaders::mesh::SHADOW_ATLAS_TILES],
    )
    .view
}

/// Where atlas root cell `cell` is drawn in the frame: `(x, y, width, height)`
/// in pixels, right and bottom exclusive.
///
/// **A choice of where to look, not a claim about the allocator.** What every
/// grey below is asserted against is the depth the readback holds at
/// [`atlas_texel_under`] of the pixel actually read, so a cell the allocator
/// subdivided changes which texel that is and not whether the reading means
/// anything. The one place the arrangement *is* assumed is the border check,
/// which asks whether the edge of this rectangle is drawn — and that is the
/// assumption `super::harness::tile` already makes.
fn cell_on_screen(cell: usize) -> (u32, u32, u32, u32) {
    let view = atlas_on_screen();
    let (origin_x, origin_y) = crcbl::render::shadow::tile_origin(cell);
    let (atlas_width, atlas_height) = crcbl::render::shadow::atlas_extent();
    let side = crcbl::render::shadow::TILE;
    #[expect(
        clippy::cast_precision_loss,
        reason = "an atlas extent is a few thousand texels, and a tile's origin \
                  and side are inside it"
    )]
    let (across, down) = (atlas_width as f32, atlas_height as f32);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a tile origin and side are inside that extent"
    )]
    let (origin, span) = (
        (origin_x as f32 / across, origin_y as f32 / down),
        (side as f32 / across, side as f32 / down),
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the assertion below is what says the result is a rectangle of this frame"
    )]
    let rect = (
        origin.0.mul_add(view[2], view[0]) as u32,
        origin.1.mul_add(view[3], view[1]) as u32,
        (span.0 * view[2]) as u32,
        (span.1 * view[3]) as u32,
    );
    assert!(
        rect.2 > 0
            && rect.3 > 0
            && rect.0 + rect.2 <= MESH_EXTENT.0
            && rect.1 + rect.3 <= MESH_EXTENT.1,
        "root cell {cell} lands at {rect:?}, which is not a rectangle of a {MESH_EXTENT:?} frame"
    );
    rect
}

/// The middle pixel of [`cell_on_screen`]'s rectangle.
fn cell_centre(cell: usize) -> (u32, u32) {
    let (x, y, width, height) = cell_on_screen(cell);
    (x + width / 2, y + height / 2)
}

/// The pixels of `cell`'s rectangle whose texel the readback says something was
/// drawn into, in scan order.
///
/// **A cascade is mostly empty and that is not a defect.** Its map covers the
/// whole of the camera's near range, and the scene standing in it is one box and
/// one cube — so the middle of the cell is the clear value, and a check that
/// read there would be comparing two empty tiles and passing. This is what picks
/// a pixel that is over a caster: the rule is stated, the readback decides, and
/// the count is what says the cascade drew anything at all.
fn drawn_pixels_of(atlas: &[f32], cell: usize) -> Vec<(u32, u32)> {
    let (x, y, width, height) = cell_on_screen(cell);
    let (atlas_width, _) = crcbl::render::shadow::atlas_extent();
    let mut found = Vec::new();
    for row in y..y + height {
        for column in x..x + width {
            let (tx, ty) = atlas_texel_under((column, row));
            if atlas[(ty * atlas_width + tx) as usize] > crcbl::shaders::atlas_view::DEPTH_CLEAR {
                found.push((column, row));
            }
        }
    }
    found
}

/// Which atlas texel `atlas_view.slang` reads for the pixel at `at`.
///
/// The shader's own arithmetic — a pixel *centre* mapped through the letterbox
/// and floored — so the depth compared below is the depth the fragment that drew
/// this pixel loaded, rather than the depth of a texel nearby.
fn atlas_texel_under(at: (u32, u32)) -> (u32, u32) {
    let view = atlas_on_screen();
    let (width, height) = crcbl::render::shadow::atlas_extent();
    #[expect(
        clippy::cast_precision_loss,
        reason = "a frame extent is a few hundred pixels and an atlas a few thousand texels"
    )]
    let inside = ((at.0 as f32 + 0.5) - view[0], (at.1 as f32 + 0.5) - view[1]);
    assert!(
        inside.0 >= 0.0 && inside.0 < view[2] && inside.1 >= 0.0 && inside.1 < view[3],
        "pixel {at:?} is outside the atlas's rectangle {view:?}"
    );
    #[expect(
        clippy::cast_precision_loss,
        reason = "an atlas extent is a few thousand texels"
    )]
    let extent = (width as f32, height as f32);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the product is inside the extent by the bound asserted above"
    )]
    let texel = (
        (inside.0 / view[2] * extent.0) as u32,
        (inside.1 / view[3] * extent.1) as u32,
    );
    (texel.0.min(width - 1), texel.1.min(height - 1))
}

/// The grey the viewer draws for a texel holding `depth`, as a readback level.
///
/// `atlas_view.slang`'s mapping, then the swapchain's own encode — see
/// [`crcbl_golden::srgb_encode`], and the field on [`ShadowFrame`] that
/// says which of the two happened.
fn expected_level(depth: f32, format: Format) -> f32 {
    use crcbl::shaders::atlas_view::{DEPTH_CLEAR, EMPTY_GREY, OCCUPIED_FLOOR};
    let grey = if depth > DEPTH_CLEAR {
        OCCUPIED_FLOOR + depth * (1.0 - OCCUPIED_FLOOR)
    } else {
        EMPTY_GREY
    };
    let encoded = match format {
        Format::Rgba8UnormSrgb | Format::Bgra8UnormSrgb => crcbl_golden::srgb_encode(grey),
        _ => grey,
    };
    encoded * 255.0
}

/// The red channel at `at`, which is the grey where the viewer drew one.
fn level_at(image: &crcbl_golden::Image, at: (u32, u32)) -> f32 {
    f32::from(image.pixel(at.0, at.1).expect("inside the frame")[0])
}

/// How far red leads blue at `at`, in levels — the reading that separates the
/// tile borders from every grey in the picture.
fn tint_at(image: &crcbl_golden::Image, at: (u32, u32)) -> f32 {
    let pixel = image.pixel(at.0, at.1).expect("inside the frame");
    f32::from(pixel[0]) - f32::from(pixel[2])
}

/// Which root cell the sun's near cascade is drawn into, and which one nothing
/// is.
///
/// The sun's scene lights no punctual light at all, so every slot of the atlas's
/// light region is free — [`EMPTY_CELL`] is one of them, chosen away from the
/// top row so a reading there cannot be a cascade the allocator moved.
const CASCADE_CELL: usize = 0;

/// See [`CASCADE_CELL`].
const EMPTY_CELL: usize = 5;

/// How many of the near cascade's pixels have to be over a texel a caster wrote.
///
/// **Swept before it was fixed**, with the rest of this check's constants; the
/// table is beside [`ATLAS_GREY_LEVELS`]. It is the anti-vacuity floor under
/// [`drawn_pixels_of`]'s pick: one such pixel would let a cascade that drew a
/// single stray texel satisfy every reading below, and the box and the cube
/// standing in this cascade cover far more of it than that. Floored at roughly
/// half the measured count.
const CASCADE_DRAWN_PIXELS: usize = 32;

/// How far apart an occupied texel's grey and an empty one's have to be, in
/// levels.
///
/// **Swept before it was fixed**, on both Vulkan adapters this workspace runs
/// locally — radv on an RX 7900 XTX and lavapipe — over the frame this test
/// draws, into an `Rgba8UnormSrgb` swapchain:
///
/// | reading                            | radv        | lavapipe    |
/// | ---------------------------------- | ----------- | ----------- |
/// | pixels of cell 0 over a caster     | `77`        | `77`        |
/// | depth at the pixel picked          | `0.0413146` | `0.0413142` |
/// | grey drawn there / depth predicts  | `155.0` / `155.2` | `155.0` / `155.2` |
/// | grey over the empty slot / predicts | `69.0` / `69.3` | `69.0` / `69.3` |
/// | border's red over blue             | `147.0`     | `147.0`     |
/// | either grey's red over blue        | `0.0`       | `0.0`       |
/// | the surround                       | `0.0`       | `0.0`       |
///
/// so the gap this constant floors is `86.0` on both, and the two adapters agree
/// to the level everywhere. Floored at roughly half of it: margin for a driver
/// that rounds an encode differently, and nowhere near enough for a viewer that
/// drew every texel at one grey, which moves the gap to zero.
const ATLAS_GREY_LEVELS: f32 = 40.0;

/// How close the grey the picture drew has to be to the grey the readback's own
/// depth predicts, in levels.
///
/// The tolerance on the *cross-check* rather than on the comparison above, and
/// it is what holds the mapping to the real depth: a viewer whose grey ignored
/// the depth entirely would still open a gap against an empty tile and would
/// land nowhere near the value this predicts. The sweep above measured `0.2` and
/// `0.3`; two levels is the rounding of one 8-bit quantisation and one transfer
/// function, and a tenth of the gap the mapping actually spans.
const ATLAS_LEVEL_TOLERANCE: f32 = 2.0;

/// How far red must lead blue for a pixel to be one of the tile borders.
///
/// `BORDER_TINT` is amber and every other texel of the picture is a grey, so the
/// two are not on one axis at all — the sweep above measured `147.0` on the
/// border and `0.0` on both greys. Floored at roughly half the lead, which is
/// still far above anything a grey can produce.
///
/// [`the_atlas_view_borders_a_subdivided_slot_at_its_own_size`] reads a
/// quarter-cell's edges through this same constant and measured the same pair on
/// both adapters — `147.0` on the border it asserts and `0.0` at every pixel it
/// asserts clear of one — so the two frames put the same distance between the
/// tint and the greys whatever size the tile is. So does
/// [`the_atlas_view_borders_two_maps_of_one_root_cell_at_their_own_rungs`], with
/// two tiles of different sizes inside one cell: the same pair again on both
/// adapters, which says the distance is a fact about the tint rather than about
/// how much of the picture one map takes. And so does
/// [`the_atlas_view_borders_the_quarter_a_released_tile_merged_back_into`] with
/// one *pixel* read in two frames — `147.0` where a released map's edge was and
/// `0.0` at that same pixel once the tile came back, on both adapters and three
/// runs each.
const ATLAS_BORDER_LEVELS: f32 = 70.0;

/// **The atlas viewer draws each atlas texel's stored depth, borders the slots
/// that hold a map, and leaves the frame alone when it is off.**
///
/// The claim sundial's milestone 1 has had no observer
/// for. Four readings, each placed from the atlas's own geometry rather than
/// found by looking:
///
/// * the middle of the near cascade's cell, whose texel the readback says a
///   caster wrote — a grey the mapping predicts from that very depth;
/// * the middle of a cell in the light region, which this scene lights nothing
///   into, so its texels are still the reversed-Z clear;
/// * a pixel on the cascade cell's own edge, which has to be the border tint and
///   therefore off the grey axis entirely;
/// * a pixel outside the letterbox, which is the surround.
///
/// **Anti-vacuity.** The two greys are compared against each other *and* against
/// what the readback's depth predicts, so a viewer that drew one flat grey fails
/// the first and one that drew a plausible ramp of its own fails the second; the
/// border is asserted on a channel difference no grey can produce; and the same
/// frame with the view off must come back byte for byte, or the pass is reaching
/// frames nobody asked it to.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_atlas_view_draws_the_stored_depth_and_borders_the_slots_that_hold_a_map() {
    let viewed = render_atlas_view(true);
    let Some(atlas) = viewed.atlas() else {
        return;
    };
    let (atlas_width, _) = crcbl::render::shadow::atlas_extent();

    let depth_under = |at: (u32, u32)| {
        let (x, y) = atlas_texel_under(at);
        atlas[(y * atlas_width + x) as usize]
    };

    let drawn = drawn_pixels_of(atlas, CASCADE_CELL);
    let occupied_at = *drawn.first().unwrap_or_else(|| {
        panic!(
            "no pixel of root cell {CASCADE_CELL} is over a texel a caster wrote, so the near \
             cascade drew nothing this frame and there is no occupied tile to look at"
        )
    });
    assert!(
        drawn.len() >= CASCADE_DRAWN_PIXELS,
        "only {} of root cell {CASCADE_CELL}'s pixels are over a caster, which is fewer than \
         the {CASCADE_DRAWN_PIXELS} this scene draws — the reading below would be a single \
         texel's accident",
        drawn.len()
    );
    let empty_at = cell_centre(EMPTY_CELL);
    assert!(
        drawn_pixels_of(atlas, EMPTY_CELL).is_empty(),
        "root cell {EMPTY_CELL} holds a map, so this scene is not the two-state fixture this \
         check needs"
    );
    let (occupied_depth, empty_depth) = (depth_under(occupied_at), depth_under(empty_at));
    eprintln!(
        "{suite}: shadow — the atlas is drawn at {view:?}; {drawn} of root cell {CASCADE_CELL}'s \
         pixels are over a caster, the first at {occupied_at:?} over texel {occupied_texel:?} \
         holding depth {occupied_depth}; cell {EMPTY_CELL} is pixel {empty_at:?} over texel \
         {empty_texel:?} holding depth {empty_depth}",
        suite = crate::SUITE,
        view = atlas_on_screen(),
        drawn = drawn.len(),
        occupied_texel = atlas_texel_under(occupied_at),
        empty_texel = atlas_texel_under(empty_at),
    );
    assert_eq!(
        empty_depth,
        crcbl::shaders::atlas_view::DEPTH_CLEAR,
        "a slot in the light region holds a depth, so this scene is not the two-state fixture \
         this check needs"
    );

    let (occupied, empty) = (
        level_at(&viewed.image, occupied_at),
        level_at(&viewed.image, empty_at),
    );
    let (cascade_x, cascade_y, cascade_width, _) = cell_on_screen(CASCADE_CELL);
    let border_at = (cascade_x + cascade_width / 2, cascade_y);
    let surround_at = (0, MESH_EXTENT.1 / 2);
    eprintln!(
        "{suite}: shadow — the viewer drew {occupied:.1} over the caster (the depth predicts \
         {want_occupied:.1}) and {empty:.1} over the empty slot (predicting {want_empty:.1}); \
         the border at {border_at:?} leads red over blue by {border:.1}, the two greys by \
         {occupied_tint:.1} and {empty_tint:.1}, and the surround at {surround_at:?} is \
         {surround:.1}",
        suite = crate::SUITE,
        want_occupied = expected_level(occupied_depth, viewed.format),
        want_empty = expected_level(empty_depth, viewed.format),
        border = tint_at(&viewed.image, border_at),
        occupied_tint = tint_at(&viewed.image, occupied_at),
        empty_tint = tint_at(&viewed.image, empty_at),
        surround = level_at(&viewed.image, surround_at),
    );

    assert!(
        occupied - empty > ATLAS_GREY_LEVELS,
        "the caster's texel drew {occupied:.1} and the empty slot's {empty:.1}, which is not \
         {ATLAS_GREY_LEVELS} levels apart — so the picture cannot tell a tile that holds a map \
         from one that does not"
    );
    // And the grey is the one the depth in the atlas predicts, which is what
    // holds the mapping to the evidence rather than to itself.
    for (name, at, depth, drawn) in [
        ("the caster's", occupied_at, occupied_depth, occupied),
        ("the empty slot's", empty_at, empty_depth, empty),
    ] {
        let want = expected_level(depth, viewed.format);
        assert!(
            (drawn - want).abs() <= ATLAS_LEVEL_TOLERANCE,
            "{name} texel at {at:?} holds depth {depth}, which the viewer's mapping draws as \
             {want:.1}, and the picture has {drawn:.1}"
        );
    }

    // The tile grid, on the edge of the cell the cascade was drawn into.
    assert!(
        tint_at(&viewed.image, border_at) > ATLAS_BORDER_LEVELS,
        "the edge of the occupied cell is not the border tint, so the picture has no tile grid \
         and slot assignment is as unreadable as it was"
    );
    for (name, at) in [
        ("the caster's", occupied_at),
        ("the empty slot's", empty_at),
    ] {
        assert!(
            tint_at(&viewed.image, at).abs() < ATLAS_BORDER_LEVELS,
            "{name} texel is on the border's own colour axis, so the reading above cannot say \
             which of the two it found"
        );
    }
    assert_eq!(
        level_at(&viewed.image, surround_at),
        0.0,
        "the frame outside the atlas's rectangle is not the surround, so the letterbox is not \
         where this check thinks it is"
    );

    // And switching the view off puts the frame back exactly, not nearly.
    let shaded = render_atlas_view(false);
    let toggled = {
        let prepare = |renderer: &mut crcbl::render::ForwardRenderer| {
            crate::mesh_scene::place(
                renderer,
                crcbl::render::scene::DEMO_OPEN_BOX,
                crcbl::render::scene::DEMO_UNTINTED,
                crcbl::math::Mat4::from_translation(BOX_AT),
            );
            renderer.set_atlas_view(true);
            renderer.set_atlas_view(false);
        };
        render_scene(&ShadowScene {
            prepare: &prepare,
            camera: overhead_camera(),
            sun: crcbl::render::DirectionalLight {
                direction: sun(1.0),
                ..crcbl::render::DirectionalLight::default()
            },
            model: crcbl::math::Mat4::from_translation(CUBE_AT),
        })
    };
    assert_eq!(
        difference(&shaded.image, &toggled.image),
        (0, 0),
        "a renderer the atlas view was switched on and off again does not draw the frame it \
         drew before, so every golden blessed without the viewer is at risk of moving"
    );
}

// ---------------------------------------------------------------------------
// The atlas viewer over a cell the allocator subdivided
// ---------------------------------------------------------------------------
//
// Every map in the frame above takes a whole root cell, so every border in that
// picture sits on `tile_origin`'s grid — and a viewer that read no rectangle at
// all, drawing the grid it can derive from `atlas_extent` and `TILE` alone,
// would satisfy each of its readings unchanged.
//
// Topic 45's atlas rung is what makes that a distinction: since
// it, a map takes a quarter of a cell or a sixteenth whenever
// `shadow::tile_level` says its coverage does not earn a whole one, and
// `atlas_view.slang`'s border loop reads each slot's own
// `FrameUniforms::shadow_atlas_rect` so the border lands on that map's real
// edges. The scene below is the first in this module to lay one out, and it
// lays one out at every rung of `atlas::TILE_LEVELS`' ladder below a whole
// cell rather than at the first of them.

/// Where the spot that earns a subdivided tile hangs: over the box, aimed
/// straight down at its floor.
///
/// Inside the scene rather than out beside the camera, so the map in the
/// subdivided cell is a map of this box. What demotes it is the **camera's**
/// distance, which is the term `shadow::coverage` divides by.
const SUBDIVIDED_SPOT_AT: crcbl::math::Vec3 = crcbl::math::Vec3::new(0.0, 1.2, 0.0);

/// How far above the box that scene's camera stands to halve the spot's tile
/// exactly once — the ladder's first rung below a whole cell, and the anchor
/// [`subdivided_camera_up`] derives every other rung from.
///
/// **Swept before it was fixed.** A light's coverage is its map's extent over
/// its distance from the eye, so with the cone below fixed this height alone
/// decides which rung of `shadow::tile_level`'s ladder the spot lands on. The
/// level is host arithmetic — no adapter is in it — so the sweep is a walk of
/// the height with `Selection::atlas_rect` read at each step, and these are the
/// bands it answered with for this scene's light:
///
/// | height             | the tile the spot is given |
/// | ------------------ | -------------------------- |
/// | below `10.646`     | a whole root cell          |
/// | `10.646`–`20.085`  | its side halved            |
/// | `20.085`–`38.969`  | halved again               |
/// | `38.969` and above | `atlas::MIN_TILE`          |
///
/// **Every boundary is twice the one before it**, which is the whole of
/// [`subdivided_camera_up`]'s argument: a rung is a halving of the coverage a
/// map must reach, and coverage divides by this distance. This height stands at
/// the geometric middle of the first band, which is where the margin either way
/// is equal.
const SUBDIVIDED_CAMERA_UP: f32 = 14.5;

/// How far above the box the camera stands to land the spot on `level` of
/// `shadow::tile_level`'s ladder.
///
/// Derived from [`SUBDIVIDED_CAMERA_UP`] rather than swept once per level, and
/// that constant's own sweep is the evidence the derivation is the ladder's:
/// doubling the eye's distance from the light halves the coverage, which is
/// exactly one rung. The anchor sits at the middle of its band, so scaling its
/// distance by the same powers of two lands in the middle of every other band —
/// and the check below reads the rung the allocator actually gave back rather
/// than trusting this, so a height that came out on the wrong one is refused
/// instead of read as that rung's evidence.
///
/// The eye is straight above [`SUBDIVIDED_SPOT_AT`], so the height and the
/// distance differ by the light's own, and it is the distance that scales.
fn subdivided_camera_up(level: usize) -> f32 {
    let rungs = i32::try_from(level).expect("a ladder of TILE_LEVELS rungs counts in an i32");
    SUBDIVIDED_SPOT_AT.y + (SUBDIVIDED_CAMERA_UP - SUBDIVIDED_SPOT_AT.y) * 2.0f32.powi(rungs - 1)
}

/// The cone [`SUBDIVIDED_CAMERA_UP`] demotes.
///
/// Its own numbers rather than `super::spot::spot_light`'s, and deliberately: what this
/// fixture needs is a map whose extent puts it on a known rung of the ladder,
/// and a light shared with the spot checks below would move this one's tile size
/// whenever those were re-aimed.
fn subdivided_spot() -> crcbl::render::Light {
    crcbl::render::Light::Spot(crcbl::render::SpotLight {
        position: SUBDIVIDED_SPOT_AT,
        radius: 3.4,
        color: crcbl::math::Vec3::new(1.0, 0.95, 0.85) * 5.0,
        direction: -crcbl::math::Vec3::Y,
        inner_angle: 0.18,
        outer_angle: 0.28,
        fill: false,
    })
}

/// A camera straight down over the box from [`subdivided_camera_up`] of `level`.
///
/// Not [`overhead_camera`] lifted: that one keeps `up` at `+Y` while looking
/// very nearly down `-Y`, which is a basis two parallel vectors cannot span once
/// the eye is this far off the floor. `+Z` is the up every straight-down camera
/// in this module takes — see `super::spot::spot_camera`.
fn subdivided_camera(level: usize) -> crcbl::render::Camera {
    crcbl::render::Camera {
        eye: BOX_AT + crcbl::math::Vec3::new(0.0, subdivided_camera_up(level), 0.0),
        target: BOX_AT,
        up: crcbl::math::Vec3::Z,
        projection: crcbl::render::Projection::default(),
    }
}

/// The atlas viewer over a frame whose one shadowed light was given `level` of
/// the ladder's tile — a halving of a root cell's side per level.
fn render_subdivided_atlas_view(level: usize) -> ShadowFrame {
    let prepare = |renderer: &mut crcbl::render::ForwardRenderer| {
        crate::mesh_scene::place(
            renderer,
            crcbl::render::scene::DEMO_OPEN_BOX,
            crcbl::render::scene::DEMO_UNTINTED,
            crcbl::math::Mat4::from_translation(BOX_AT),
        );
        renderer.set_lights(&[subdivided_spot()]);
        renderer.set_atlas_view(true);
    };
    render_scene(&ShadowScene {
        prepare: &prepare,
        camera: subdivided_camera(level),
        sun: crcbl::render::DirectionalLight {
            direction: sun(1.0),
            ..crcbl::render::DirectionalLight::default()
        },
        model: crcbl::math::Mat4::from_translation(CUBE_AT),
    })
}

/// The map at `rect` back in atlas texels: the side of it on each axis.
///
/// `TileRect::to_uv`'s divide run backwards, and a texel count rather than the
/// fraction the block carries because a texel count **names the rung**: level
/// `n` of the ladder is `TILE` halved `n` times, so a map that landed a rung
/// either side of the one its camera height was derived for reads as a
/// different number here rather than as one more small fraction. That is what
/// the anti-vacuity assertion below compares, and deriving it rather than
/// writing it down is what keeps it true when `TILE` or `atlas_extent` moves.
///
/// Two axes even though a tile is square in texels, because the *atlas* need
/// not be and the rectangle carries a fraction of each: a pair that disagrees
/// is a rectangle no allocation could have produced.
fn tile_side(rect: [f32; 4]) -> (u32, u32) {
    let (width, height) = crcbl::render::shadow::atlas_extent();
    #[expect(
        clippy::cast_precision_loss,
        reason = "an atlas extent is a few thousand texels"
    )]
    let extent = (width as f32, height as f32);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a fraction of the atlas back in texels is a count inside that extent"
    )]
    let side = (
        (rect[0] * extent.0).round() as u32,
        (rect[1] * extent.1).round() as u32,
    );
    side
}

/// Which root cell of the grid the map at `rect` was subdivided out of: the one
/// [`tile_origin`] puts the rectangle's corner in.
///
/// A quadtree's roots are those cells, so this is where a viewer that borders
/// whole cells would draw instead — which is why the check below reads this
/// cell's own far edges and holds them clear of the tint.
fn root_cell_of(rect: [f32; 4]) -> usize {
    let (atlas_width, atlas_height) = crcbl::render::shadow::atlas_extent();
    #[expect(
        clippy::cast_precision_loss,
        reason = "an atlas extent is a few thousand texels"
    )]
    let extent = (atlas_width as f32, atlas_height as f32);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the rectangle is inside the atlas, so its corner is inside the grid"
    )]
    let (column, row) = {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a tile's side is a few hundred texels"
        )]
        let side = crcbl::render::shadow::TILE as f32;
        (
            (rect[2] * extent.0 / side) as usize,
            (rect[3] * extent.1 / side) as usize,
        )
    };
    row * crcbl::render::shadow::ATLAS_COLUMNS as usize + column
}

/// Where the map whose rectangle is `rect` is drawn in the frame:
/// `(x, y, width, height)` in pixels, right and bottom exclusive.
///
/// `atlas_view.slang`'s own arithmetic on the rectangle the uniform block
/// carries — `rect.zw * view.zw` for the corner and `rect.xy * view.zw` for the
/// size — so a reading placed from this is placed where the shader was told the
/// map is. That is the whole difference from [`cell_on_screen`], which takes the
/// grid's own cell and knows nothing about what the allocator did inside it.
fn slot_on_screen(rect: [f32; 4]) -> (u32, u32, u32, u32) {
    let view = atlas_on_screen();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the assertion below is what says the result is a rectangle of this frame"
    )]
    let at = (
        rect[2].mul_add(view[2], view[0]) as u32,
        rect[3].mul_add(view[3], view[1]) as u32,
        (rect[0] * view[2]) as u32,
        (rect[1] * view[3]) as u32,
    );
    assert!(
        at.2 > 0 && at.3 > 0 && at.0 + at.2 <= MESH_EXTENT.0 && at.1 + at.3 <= MESH_EXTENT.1,
        "the map at {rect:?} lands at {at:?}, which is not a rectangle of a {MESH_EXTENT:?} frame"
    );
    at
}

/// Which slot's rectangle covers the frame pixel at `at`, if any.
///
/// `atlas_view.slang`'s own containment test, run over the whole block — the
/// same one whose `continue` decides which slot's border a pixel may be. What it
/// is for is the readings that assert **no** border: a pixel some other map was
/// laid out under would draw that map's border, and "no border here" would then
/// be a claim about the fixture rather than about the viewer.
fn slot_covering(
    rects: &[[f32; 4]; crcbl::render::shadow::TILES],
    at: (u32, u32),
) -> Option<usize> {
    let view = atlas_on_screen();
    #[expect(
        clippy::cast_precision_loss,
        reason = "a frame extent is a few hundred pixels"
    )]
    let inside = ((at.0 as f32 + 0.5) - view[0], (at.1 as f32 + 0.5) - view[1]);
    rects.iter().position(|rect| {
        if rect[0] <= 0.0 || rect[1] <= 0.0 {
            return false;
        }
        let min = (rect[2] * view[2], rect[3] * view[3]);
        let max = (min.0 + rect[0] * view[2], min.1 + rect[1] * view[3]);
        inside.0 >= min.0 && inside.0 < max.0 && inside.1 >= min.1 && inside.1 < max.1
    })
}

/// **The viewer borders a map the allocator subdivided at the map's own size,
/// not at its root cell's — at every size the ladder hands out.**
///
/// [`the_atlas_view_draws_the_stored_depth_and_borders_the_slots_that_hold_a_map`]
/// reads two whole root cells, so every border it looks at falls on
/// [`tile_origin`]'s grid and a viewer that never read
/// `FrameUniforms::shadow_atlas_rect` would pass it. This is the check that
/// tells the two apart, and it draws **a frame per rung of `atlas::TILE_LEVELS`'
/// ladder below a whole cell**: the spot stands at [`subdivided_camera_up`] of
/// the level, so its map is bordered inside a cell rather than around one, at a
/// side halved once, halved again, and down to `atlas::MIN_TILE`.
///
/// Every reading is placed off the rectangle [`ShadowFrame::rects`] carries:
///
/// * the map's far edges, which lie in the *middle* of its root cell, must be
///   the border tint;
/// * its own centre must not be, or a viewer that filled the tile amber would
///   answer the first reading too;
/// * a pixel past its far edge must not be, which is what says the border stops
///   where the rectangle does;
/// * and the root cell's own far edges must not be — that is the reading a
///   viewer bordering whole cells draws, and this one may not.
///
/// **Anti-vacuity.** The rectangle's side in atlas texels is asserted to be the
/// one this level names before anything is read through it, so a frame whose
/// maps all took whole cells fails here rather than passing by reading a cell's
/// edge under another name — and so does one that landed a rung either side of
/// the height it was drawn for, which no "smaller than a cell" comparison could
/// tell from the rung that was asked for. The tile is asserted wider than the
/// border it draws on both sides, so the centre reading is a pixel the border
/// does not reach; and each pixel asserted clear of the tint outside the map is
/// asserted to lie in no slot's rectangle at all, so it cannot be a
/// neighbouring map's border read as this one's absence.
///
/// **No rung is held back for being too small to read.** At [`MESH_EXTENT`]
/// every one of them clears that width guard — the finest by the least margin
/// the guard admits, its centre pixel half a pixel clear of the border — and
/// the run prints each level's size in frame pixels beside its readings. A
/// smaller frame or a deeper ladder would put the finest rung under the guard,
/// and it is the guard that would refuse the level rather than the level that
/// loosens the guard.
///
/// **A red run prints every rung.** The readings are collected as faults per
/// level and asserted once at the end, so the first level that fails is not one
/// that hides what the levels after it did.
///
/// **No atlas readback.** What this check reads is the rectangle the block
/// carries and the pixels the pass drew, neither of which is a depth — so unlike
/// every other check in this section it also runs on a backend that declares
/// [`Capability::DepthImageCopy`] absent.
///
/// # How it was shown to fail
///
/// **By the viewer itself**, which is the only thing that can red the last
/// reading: `atlas_view.slang`'s border loop was given a second test that tints
/// the edges of the root cell a rectangle sits in, the artifacts regenerated,
/// and the run read on radv
///
/// > the root cell's right edge at (175, 24) carries the border tint, and no
/// > map was laid out there — so the viewer is drawing the grid's own cells
/// > rather than the rectangles the block carries
///
/// with every reading before it still green, since that viewer borders the
/// map's own edges too. The rest went red from the test's side: the camera
/// lowered until the spot earned a whole cell, the border read at the root
/// cell's rectangle, the centre and the outside readings moved onto and off the
/// map, and a second shadowed light in the scene, each refused by the guard
/// written for it.
///
/// **Each rung reds on its own axis**, and both sabotages were run on radv with
/// the loop in place, which is what says the per-level faults are collected
/// rather than the first of them ending the run. [`subdivided_camera_up`] made
/// to answer level 0's height whatever level it is asked for:
///
/// > level 1: slot 2's rectangle [0.25, 0.25, 0.5, 0.0] is (768, 768) texels a
/// > side where this rung of the ladder is 384 — so the spot was not demoted
/// > the way subdivided_camera_up derives, and every reading below would be
/// > reading another rung under this one's name
///
/// with the same line for levels 2 and 3 against `192` and `96`. And the two
/// border readings moved onto the root cell's rectangle, which is the reading
/// a viewer that borders whole cells would satisfy:
///
/// > level 3: the map's right edge at (175, 24) is not the border tint, so the
/// > viewer is not bordering the rectangle the block carries — this pixel is in
/// > the middle of root cell 2, which a grid drawn on whole cells leaves grey
///
/// again on every level and on both of the map's edges, six lines in one panic.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_atlas_view_borders_a_subdivided_slot_at_its_own_size() {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the border is a couple of pixels wide"
    )]
    let border = crcbl::shaders::atlas_view::BORDER_PIXELS as u32;

    let mut faults = Vec::new();
    // Level 0 is a whole root cell, which the check above already reads at two
    // of them; what this one is for is every rung under it.
    for level in 1..crcbl::render::shadow::TILE_LEVELS {
        let viewed = render_subdivided_atlas_view(level);

        // The light region's occupied slots. This scene lights one shadowable
        // light, so there is one — and finding it here rather than naming a slot
        // is what keeps the check on the allocator's answer instead of on a
        // guess at it.
        let held: Vec<usize> = (crcbl::render::shadow::CASCADES..crcbl::render::shadow::TILES)
            .filter(|slot| viewed.rects[*slot][0] > 0.0)
            .collect();
        if held.len() != 1 {
            faults.push(format!(
                "level {level}: {count} slots of the light region hold a map, and this check is \
                 written for the one this scene's spot earns: {rects:?}",
                count = held.len(),
                rects = viewed.rects,
            ));
            continue;
        }
        let slot = held[0];
        let rect = viewed.rects[slot];
        let side = tile_side(rect);
        let wanted = crcbl::render::shadow::TILE >> level;
        if side != (wanted, wanted) {
            faults.push(format!(
                "level {level}: slot {slot}'s rectangle {rect:?} is {side:?} texels a side where \
                 this rung of the ladder is {wanted} — so the spot was not demoted the way \
                 subdivided_camera_up derives, and every reading below would be reading another \
                 rung under this one's name"
            ));
            continue;
        }

        let (x, y, width, height) = slot_on_screen(rect);
        let root = root_cell_of(rect);
        let (cell_x, cell_y, cell_width, cell_height) = cell_on_screen(root);

        if width <= 2 * border || height <= 2 * border {
            faults.push(format!(
                "level {level}: the subdivided map is {width}x{height} pixels of the frame, \
                 which the border drawn on both of its sides covers entirely — the centre \
                 reading below would be a border pixel and could not say the tile is not simply \
                 filled"
            ));
            continue;
        }

        let bordered = [
            ("the map's right edge", (x + width - 1, y + height / 2)),
            ("the map's bottom edge", (x + width / 2, y + height - 1)),
        ];
        let centre = (x + width / 2, y + height / 2);
        let outside = [
            (
                "just past the map's right edge",
                (x + width + border, y + height / 2),
            ),
            (
                "the root cell's right edge",
                (cell_x + cell_width - 1, cell_y + cell_height / 2),
            ),
            (
                "the root cell's bottom edge",
                (cell_x + cell_width / 2, cell_y + cell_height - 1),
            ),
        ];
        eprintln!(
            "{suite}: shadow — the atlas is drawn at {view:?}; at level {level} slot {slot} holds \
             {rect:?}, which is {width}x{height} pixels at ({x}, {y}) inside root cell {root}'s \
             {cell:?}. The map's edges lead red over blue by {right:.1} at {right_at:?} and \
             {bottom:.1} at {bottom_at:?}; its centre {centre:?} by {middle:.1}, and {outside:?}",
            suite = crate::SUITE,
            view = atlas_on_screen(),
            cell = (cell_x, cell_y, cell_width, cell_height),
            right = tint_at(&viewed.image, bordered[0].1),
            right_at = bordered[0].1,
            bottom = tint_at(&viewed.image, bordered[1].1),
            bottom_at = bordered[1].1,
            middle = tint_at(&viewed.image, centre),
            outside = outside.map(|(name, at)| (name, at, tint_at(&viewed.image, at))),
        );

        for (name, at) in bordered {
            if tint_at(&viewed.image, at) <= ATLAS_BORDER_LEVELS {
                faults.push(format!(
                    "level {level}: {name} at {at:?} is not the border tint, so the viewer is \
                     not bordering the rectangle the block carries — this pixel is in the middle \
                     of root cell {root}, which a grid drawn on whole cells leaves grey"
                ));
            }
        }
        if slot_covering(&viewed.rects, centre) == Some(slot) {
            if tint_at(&viewed.image, centre).abs() >= ATLAS_BORDER_LEVELS {
                faults.push(format!(
                    "level {level}: the middle of the subdivided map at {centre:?} carries the \
                     border tint, so the viewer filled the tile rather than bordering it and the \
                     edge readings above say nothing"
                ));
            }
        } else {
            faults.push(format!(
                "level {level}: the centre reading at {centre:?} is not inside slot {slot}'s own \
                 rectangle, so it cannot say whether the viewer filled the tile"
            ));
        }
        for (name, at) in outside {
            if slot_covering(&viewed.rects, at).is_some() {
                faults.push(format!(
                    "level {level}: {name} at {at:?} is inside a slot's rectangle, so this scene \
                     is not the fixture the reading below needs: {rects:?}",
                    rects = viewed.rects,
                ));
                continue;
            }
            if tint_at(&viewed.image, at).abs() >= ATLAS_BORDER_LEVELS {
                faults.push(format!(
                    "level {level}: {name} at {at:?} carries the border tint, and no map was \
                     laid out there — so the viewer is drawing the grid's own cells rather than \
                     the rectangles the block carries, which is exactly the picture a subdivided \
                     cell must not produce"
                ));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

// ---------------------------------------------------------------------------
// The atlas viewer over two rungs of one root cell
// ---------------------------------------------------------------------------
//
// Every frame the ladder above draws lights one shadowable light, so the map it
// borders is the only one inside its root cell and the neighbours
// `slot_covering` rules out are the cascades and empty space.
// `AtlasAllocator::free_node` hands out an arrangement that picture never
// contains: a level-1 request against an empty atlas splits the lowest free
// root and takes its first quarter, and a level-2 request behind it finds the
// lowest free *quarter* — that same root's second one — and splits it in turn.
// Two maps of two rungs then sit in one cell with their borders a pixel apart,
// and which of the two a border belongs to is exactly what
// `atlas_view.slang`'s per-slot containment test decides.

/// The rung the paired frame's first cone lands on.
///
/// [`subdivided_spot`] under [`subdivided_camera`] of this level, which is the
/// height [`SUBDIVIDED_CAMERA_UP`]'s sweep measured — so the coarse half of the
/// pair is the same light on the same rung the ladder above already reads, and
/// what is new here is only what stands beside it.
const PAIRED_COARSE_LEVEL: usize = 1;

/// The rung its second cone lands on: one halving finer, which is the smallest
/// difference between two maps a root cell can hold at once.
///
/// One rung apart rather than two, deliberately. The containment test the frame
/// is for runs over slots in order and a border belongs to the first slot whose
/// rectangle covers it, so the arrangement that can catch it out is the one
/// where the two rectangles are closest together — a finer map cut out of the
/// quarter next to the coarse one, its own border abutting that map's.
const PAIRED_FINE_LEVEL: usize = PAIRED_COARSE_LEVEL + 1;

/// What share of [`subdivided_spot`]'s radius the paired frame's second cone
/// carries.
///
/// **A halving, because that is one rung**, and it is the same halving
/// [`subdivided_camera_up`] gets by doubling the eye's distance: `shadow`'s
/// `coverage` is a light's `map_extent` over that distance, and a spot's
/// `map_extent` is `2 * radius * tan(outer_angle)` — linear in the radius. So a
/// cone of half the radius beside the anchor's cone, under the anchor's camera,
/// has half its coverage, and [`SUBDIVIDED_CAMERA_UP`]'s sweep is the evidence:
/// that constant sits at the geometric middle of level 1's band and the bands
/// are halvings, so half of it sits at the middle of level 2's.
///
/// A radius rather than a second camera because there is one camera here. The
/// two lights are in one frame, so the only terms left to separate their
/// coverage are the ones the lights carry themselves.
const PAIRED_FINE_RADIUS_SHARE: f32 = 0.5;

/// How far beside [`SUBDIVIDED_SPOT_AT`] that second cone hangs, in world units.
///
/// Far enough that the two are distinct lights over distinct floor and near
/// enough that the offset is not a term in the coverage: the eye is more than
/// ten units up, so moving a light this far across it changes its distance by
/// well under a percent against bands that are a factor of two wide.
const PAIRED_FINE_SPOT_ACROSS: f32 = 0.6;

/// [`subdivided_spot`]'s cone at [`PAIRED_FINE_RADIUS_SHARE`] of its radius,
/// hung [`PAIRED_FINE_SPOT_ACROSS`] beside it.
///
/// Built from that light rather than written out again, so a re-aim of the
/// anchor moves both halves of the pair together and the rung between them
/// stays one halving.
fn paired_fine_spot() -> crcbl::render::Light {
    let crcbl::render::Light::Spot(spot) = subdivided_spot() else {
        unreachable!("subdivided_spot builds a spot light")
    };
    crcbl::render::Light::Spot(crcbl::render::SpotLight {
        position: spot.position + crcbl::math::Vec3::X * PAIRED_FINE_SPOT_ACROSS,
        radius: spot.radius * PAIRED_FINE_RADIUS_SHARE,
        ..spot
    })
}

/// What [`paired_scene`] puts in the frame: the box, the two cones, and the
/// atlas viewer on.
fn paired_prepare(renderer: &mut crcbl::render::ForwardRenderer) {
    crate::mesh_scene::place(
        renderer,
        crcbl::render::scene::DEMO_OPEN_BOX,
        crcbl::render::scene::DEMO_UNTINTED,
        crcbl::math::Mat4::from_translation(BOX_AT),
    );
    renderer.set_lights(&[subdivided_spot(), paired_fine_spot()]);
    renderer.set_atlas_view(true);
}

/// The frame whose two shadowed lights earn two different rungs of the ladder.
///
/// [`render_subdivided_atlas_view`]'s scene with a second cone in it, and the
/// camera left at [`PAIRED_COARSE_LEVEL`]'s height: what moves the second light
/// down a rung is its own radius, not a second eye.
///
/// A scene of its own rather than a literal inside the one caller it had,
/// because there are two now: [`render_released_atlas_views`] draws this very
/// frame and then a second one through the same renderer, and a scene written
/// out twice is two frames that drift apart while both go on calling themselves
/// the paired one.
fn paired_scene() -> ShadowScene<'static> {
    ShadowScene {
        prepare: &paired_prepare,
        camera: subdivided_camera(PAIRED_COARSE_LEVEL),
        sun: crcbl::render::DirectionalLight {
            direction: sun(1.0),
            ..crcbl::render::DirectionalLight::default()
        },
        model: crcbl::math::Mat4::from_translation(CUBE_AT),
    }
}

/// The atlas viewer over [`paired_scene`].
fn render_paired_atlas_view() -> ShadowFrame {
    render_scene(&paired_scene())
}

/// **The viewer borders each of two maps the allocator cut out of one root cell
/// at that map's own rung**, and leaves the cell around them alone.
///
/// [`the_atlas_view_borders_a_subdivided_slot_at_its_own_size`] reads a rung at
/// a time with one map in the frame, so `atlas_view.slang`'s per-slot
/// containment test is exercised there against empty slots and the cascades and
/// never against a second subdivided map a few pixels away. This is the frame
/// that puts one there: two shadowable spots, one on [`PAIRED_COARSE_LEVEL`]
/// and one on [`PAIRED_FINE_LEVEL`], which `AtlasAllocator::free_node` lays out
/// inside a single root — the coarse request splits the lowest free root and
/// takes its first quarter, and the finer one behind it splits the quarter next
/// to it.
///
/// Every reading is placed off the rectangle [`ShadowFrame::rects`] carries for
/// the map it names:
///
/// * each map's far edges, which lie *inside* the root cell, must be the border
///   tint — the finer map's twice over, since both of its far edges are in the
///   middle of a quarter that is itself in the middle of a cell;
/// * each map's own centre must not be, or a viewer that filled a tile amber
///   would answer the readings above;
/// * a pixel just past each map's far edges must not be, which is what says a
///   border stops where its own rectangle does rather than running on into its
///   neighbour;
/// * the quarter of the root cell neither map was cut from, and the sixteenth
///   beside the finer map, must not be — those are pixels *inside* the cell
///   that belong to no map at all, which is the case a single-map frame has
///   none of;
/// * and the root cell's own far edges must not be, which is the reading a
///   viewer bordering whole cells draws.
///
/// **Anti-vacuity.** The frame is refused unless it actually got what the check
/// is about: exactly two occupied light slots, one map whose side in atlas
/// texels is [`PAIRED_COARSE_LEVEL`]'s and one whose side is
/// [`PAIRED_FINE_LEVEL`]'s — so a pair that landed on one rung, or on a rung
/// either side of the one it was built for, panics naming what it wanted rather
/// than reading a border under the wrong name — and both of them in the *same*
/// root cell, without which every reading below would be about two ordinary
/// neighbours. Each map is asserted wider than the border drawn on both of its
/// sides before its centre is read, and every pixel asserted clear of the tint
/// is asserted first to lie in no slot's rectangle at all, so "no border here"
/// cannot be a claim about the fixture.
///
/// **Where a reading is deliberately not taken.** There is no pixel just past
/// the coarse map's right edge at the *middle* of that edge which could be
/// clear: the finer map's left edge is against it, and
/// [`crcbl::shaders::atlas_view::BORDER_PIXELS`] of that map's own border with
/// it. That is the arrangement this whole check exists for, so the reading is
/// taken three quarters of the way down the coarse map's right edge instead,
/// below the finer map entirely — and the containment guard is what says so
/// rather than this paragraph.
///
/// **No atlas readback.** Like the ladder above, what this reads is the
/// rectangles the block carries and the pixels the pass drew, so it also runs
/// on a backend that declares [`Capability::DepthImageCopy`] absent.
///
/// # How it was shown to fail
///
/// Four sabotages, each on a different axis and each run on radv with
/// everything else in place. **The fixture's own two halves first.** The second
/// cone dropped from `render_paired_atlas_view`'s light list:
///
/// > 1 slots of the light region hold a map, and this check is written for the
/// > two this scene's spots earn — one on level 1 of the ladder and one on
/// > level 2
///
/// and [`PAIRED_FINE_RADIUS_SHARE`] raised to `1.0`, which lands both cones on
/// the same rung:
///
/// > 2 of the frame's maps are 384 texels a side, where this check wants the
/// > one light whose coverage puts it on level 1 of the ladder — the sides it
/// > got are [(384, 384), (384, 384)] in slots [2, 3], so the pair was not
/// > demoted the way PAIRED_FINE_RADIUS_SHARE derives
///
/// So a frame that lost the second map, or that never split the rungs, is
/// refused rather than read.
///
/// **Then the readings, taken through the wrong rectangle.** The two maps'
/// rectangles swapped after the rungs were identified, so each map's pixels are
/// placed off the other's:
///
/// > the level-1 map's centre reading at (158, 6) is not inside slot 2's own
/// > rectangle, so it cannot say whether the viewer filled that tile
///
/// with the same line for the level-2 map at (140, 12) and slot 3 — both in one
/// panic, which is what says the faults are collected rather than the first of
/// them ending the run. The border readings alone cannot red under that swap,
/// and deliberately so: both maps' far edges *are* tinted, which is the whole
/// point of the frame. What separates them is which rectangle each pixel came
/// from, and that is what the containment guard reads.
///
/// And both maps' far edges moved onto the root cell's rectangle, which is the
/// picture a viewer that borders whole cells draws:
///
/// > the level-1 map's right edge at (175, 24) is not the border tint, so the
/// > viewer is not bordering the rectangle the block carries — this pixel is in
/// > the middle of root cell 2, which a grid drawn on whole cells leaves grey
///
/// again on both maps and on both of their edges, four lines in one panic.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_atlas_view_borders_two_maps_of_one_root_cell_at_their_own_rungs() {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the border is a couple of pixels wide"
    )]
    let border = crcbl::shaders::atlas_view::BORDER_PIXELS as u32;

    let viewed = render_paired_atlas_view();

    let held: Vec<usize> = (crcbl::render::shadow::CASCADES..crcbl::render::shadow::TILES)
        .filter(|slot| viewed.rects[*slot][0] > 0.0)
        .collect();
    let sides: Vec<(u32, u32)> = held
        .iter()
        .map(|slot| tile_side(viewed.rects[*slot]))
        .collect();
    assert_eq!(
        held.len(),
        2,
        "{count} slots of the light region hold a map, and this check is written for the two \
         this scene's spots earn — one on level {PAIRED_COARSE_LEVEL} of the ladder and one on \
         level {PAIRED_FINE_LEVEL}: {rects:?}",
        count = held.len(),
        rects = viewed.rects,
    );

    // Which slot holds which rung, found by the side the allocator actually
    // gave rather than by slot order: a level names a texel count, so a map
    // that landed a rung either side of the one this fixture derives is a slot
    // this loop cannot find at all.
    let maps = [PAIRED_COARSE_LEVEL, PAIRED_FINE_LEVEL].map(|level| {
        let wanted = crcbl::render::shadow::TILE >> level;
        let found: Vec<usize> = held
            .iter()
            .copied()
            .filter(|slot| tile_side(viewed.rects[*slot]) == (wanted, wanted))
            .collect();
        assert_eq!(
            found.len(),
            1,
            "{count} of the frame's maps are {wanted} texels a side, where this check wants the \
             one light whose coverage puts it on level {level} of the ladder — the sides it got \
             are {sides:?} in slots {held:?}, so the pair was not demoted the way \
             PAIRED_FINE_RADIUS_SHARE derives",
            count = found.len(),
        );
        (level, found[0], viewed.rects[found[0]])
    });

    let root = root_cell_of(maps[0].2);
    assert_eq!(
        root,
        root_cell_of(maps[1].2),
        "the level-{coarse} map is in root cell {root} and the level-{fine} map in root cell \
         {other} — this check is written for two rungs the allocator cut out of ONE cell, and \
         two maps in two cells are the neighbours the ladder above already reads",
        coarse = maps[0].0,
        fine = maps[1].0,
        other = root_cell_of(maps[1].2),
    );
    let (cell_x, cell_y, cell_width, cell_height) = cell_on_screen(root);

    let mut faults = Vec::new();
    // The pixels asserted clear of the tint, gathered as the maps are read and
    // spent once below, so each of them goes through the same containment
    // guard whether it came from a map's own edge or from the cell around them.
    let mut clear: Vec<(String, (u32, u32))> = Vec::new();

    for &(level, slot, rect) in &maps {
        let (x, y, width, height) = slot_on_screen(rect);
        if width <= 2 * border || height <= 2 * border {
            faults.push(format!(
                "the level-{level} map is {width}x{height} pixels of the frame, which the border \
                 drawn on both of its sides covers entirely — its centre reading would be a \
                 border pixel and could not say the tile is not simply filled"
            ));
            continue;
        }

        let bordered = [
            (
                format!("the level-{level} map's right edge"),
                (x + width - 1, y + height / 2),
            ),
            (
                format!("the level-{level} map's bottom edge"),
                (x + width / 2, y + height - 1),
            ),
        ];
        let centre = (x + width / 2, y + height / 2);
        eprintln!(
            "{suite}: shadow — the atlas is drawn at {view:?}; the level-{level} map is slot \
             {slot}'s {rect:?}, which is {width}x{height} pixels at ({x}, {y}) inside root cell \
             {root}'s {cell:?}. Its edges lead red over blue by {right:.1} at {right_at:?} and \
             {bottom:.1} at {bottom_at:?}, and its centre {centre:?} by {middle:.1}",
            suite = crate::SUITE,
            view = atlas_on_screen(),
            cell = (cell_x, cell_y, cell_width, cell_height),
            right = tint_at(&viewed.image, bordered[0].1),
            right_at = bordered[0].1,
            bottom = tint_at(&viewed.image, bordered[1].1),
            bottom_at = bordered[1].1,
            middle = tint_at(&viewed.image, centre),
        );

        for (name, at) in bordered {
            if tint_at(&viewed.image, at) <= ATLAS_BORDER_LEVELS {
                faults.push(format!(
                    "{name} at {at:?} is not the border tint, so the viewer is not bordering the \
                     rectangle the block carries — this pixel is in the middle of root cell \
                     {root}, which a grid drawn on whole cells leaves grey"
                ));
            }
        }
        if slot_covering(&viewed.rects, centre) == Some(slot) {
            if tint_at(&viewed.image, centre).abs() >= ATLAS_BORDER_LEVELS {
                faults.push(format!(
                    "the middle of the level-{level} map at {centre:?} carries the border tint, \
                     so the viewer filled that tile rather than bordering it and its edge \
                     readings say nothing"
                ));
            }
        } else {
            faults.push(format!(
                "the level-{level} map's centre reading at {centre:?} is not inside slot \
                 {slot}'s own rectangle, so it cannot say whether the viewer filled that tile"
            ));
        }

        clear.push((
            format!("just past the level-{level} map's bottom edge"),
            (x + width / 2, y + height + border),
        ));
        // Three quarters down that edge rather than the middle of it: the
        // coarse map's right edge has the finer map against it, and the whole
        // point of this frame is that it does.
        clear.push((
            format!("just past the level-{level} map's right edge"),
            (x + width + border, y + height * 3 / 4),
        ));
    }

    let (fine_x, fine_y, fine_width, fine_height) = slot_on_screen(maps[1].2);
    clear.extend([
        (
            "the quarter of the root cell neither map was cut from".to_owned(),
            (
                cell_x + cell_width / 4,
                cell_y + cell_height - cell_height / 4,
            ),
        ),
        (
            "the sixteenth beside the finer map".to_owned(),
            (
                fine_x + fine_width + fine_width / 2,
                fine_y + fine_height / 2,
            ),
        ),
        (
            "the root cell's right edge".to_owned(),
            (cell_x + cell_width - 1, cell_y + cell_height / 2),
        ),
        (
            "the root cell's bottom edge".to_owned(),
            (cell_x + cell_width / 2, cell_y + cell_height - 1),
        ),
    ]);

    eprintln!(
        "{suite}: shadow — the pixels held clear of a border read {clear:?}",
        suite = crate::SUITE,
        clear = clear
            .iter()
            .map(|(name, at)| (name, at, tint_at(&viewed.image, *at)))
            .collect::<Vec<_>>(),
    );
    for (name, at) in &clear {
        if let Some(covering) = slot_covering(&viewed.rects, *at) {
            faults.push(format!(
                "{name} at {at:?} is inside slot {covering}'s rectangle, so this scene is not \
                 the fixture the reading below needs: {rects:?}",
                rects = viewed.rects,
            ));
            continue;
        }
        if tint_at(&viewed.image, *at).abs() >= ATLAS_BORDER_LEVELS {
            faults.push(format!(
                "{name} at {at:?} carries the border tint, and no map was laid out there — so \
                 the viewer is bordering something other than the rectangles the block carries, \
                 which inside a cell holding two of them is the whole question"
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

// ---------------------------------------------------------------------------
// The atlas viewer over a tile that was given back
// ---------------------------------------------------------------------------
//
// Every frame above is drawn on a device of its own, so each one lays its atlas
// out against an allocator that has never handed anything out and
// `Selection::lay_out`'s release loop has nothing to release. What that leaves
// unread is the half of `AtlasAllocator::release` a picture can show: a slot
// whose map has changed size gives its tile back, the four quarters of the node
// that tile came from merge into their parent, and the next request of the
// parent's size is answered with that parent rather than with the next free
// quarter of the cell. `render_scenes` is what puts two frames on one device,
// and the pair below is the smallest scene in which the merge decides where a
// border is drawn.

/// [`paired_fine_spot`]'s cone at [`subdivided_spot`]'s own radius, still hung
/// [`PAIRED_FINE_SPOT_ACROSS`] beside it.
///
/// The second frame lights this in the finer cone's place, and the radius is the
/// only term that moves — [`PAIRED_FINE_RADIUS_SHARE`]'s argument run backwards:
/// `shadow`'s `coverage` is linear in a spot's radius, so the light that earned
/// [`PAIRED_FINE_LEVEL`] earns [`PAIRED_COARSE_LEVEL`] under the camera and at
/// the position where they were. A slot whose map wants a size other than the
/// one it holds is what `Selection::lay_out` gives a tile back for, and re-sizing
/// one cone is the smallest change to a scene that can ask for it.
fn paired_regrown_spot() -> crcbl::render::Light {
    let crcbl::render::Light::Spot(fine) = paired_fine_spot() else {
        unreachable!("paired_fine_spot builds a spot light")
    };
    let crcbl::render::Light::Spot(coarse) = subdivided_spot() else {
        unreachable!("subdivided_spot builds a spot light")
    };
    crcbl::render::Light::Spot(crcbl::render::SpotLight {
        radius: coarse.radius,
        ..fine
    })
}

/// [`render_paired_atlas_view`]'s frame, and then a second frame through the
/// same renderer with [`paired_regrown_spot`] in the finer cone's place.
///
/// The scene is [`paired_scene`] in both, so the first of the two is the frame
/// [`the_atlas_view_borders_two_maps_of_one_root_cell_at_their_own_rungs`]
/// already reads and the only thing this fixture adds is what happens to it.
fn render_released_atlas_views() -> [ShadowFrame; 2] {
    let regrow = |renderer: &mut crcbl::render::ForwardRenderer| {
        renderer.set_lights(&[subdivided_spot(), paired_regrown_spot()]);
    };
    render_scenes(&paired_scene(), &regrow)
}

/// The map at `rect` back in atlas texels: where its corner is.
///
/// [`tile_side`]'s other half, on the `zw` of the same rectangle and for the
/// same reason — a corner in texels **names a node** of the quadtree, where the
/// fraction the block carries is one more small number. A node's corner and its
/// side are together the whole of what the allocator decided, which is what the
/// check below compares against the node it says the merge must free.
fn tile_at(rect: [f32; 4]) -> (u32, u32) {
    let (width, height) = crcbl::render::shadow::atlas_extent();
    #[expect(
        clippy::cast_precision_loss,
        reason = "an atlas extent is a few thousand texels"
    )]
    let extent = (width as f32, height as f32);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a fraction of the atlas back in texels is a count inside that extent"
    )]
    let at = (
        (rect[2] * extent.0).round() as u32,
        (rect[3] * extent.1).round() as u32,
    );
    at
}

/// **A tile given back is a tile the next request of its parent's size is
/// answered with, and the viewer's border moves onto that parent.**
///
/// The claim every frame above is structurally unable to make. Each of them
/// opens a device of its own, so its `AtlasAllocator` starts empty and
/// `Selection::lay_out` releases nothing — the coalescing half of
/// `AtlasAllocator::release` is read by `crcbl_render::shadow`'s own unit tests
/// and by no picture at all. This check draws **two frames on one device** through
/// [`render_scenes`] and moves one light between them.
///
/// # The two layouts, and why the second one is the merge
///
/// The first frame is [`render_paired_atlas_view`]'s, whole: the coarse cone on
/// [`PAIRED_COARSE_LEVEL`] takes the first quarter of the lowest free root, and
/// [`paired_fine_spot`] on [`PAIRED_FINE_LEVEL`] splits the quarter beside it
/// and takes that quarter's first sixteenth. The second frame lights
/// [`paired_regrown_spot`] in the finer cone's place, which wants a quarter
/// where it holds a sixteenth — so `Selection::lay_out` hands the sixteenth back
/// before it spends the frame's requests, its three siblings are free, and they
/// merge into the quarter they were cut from. The re-issued request is then
/// answered with **that quarter**, because `AtlasAllocator::free_node` takes the
/// lowest free node of the level it is asked for and the merge is what put this
/// one back on that list.
///
/// That is the assertion the picture is read through, and it is the one a
/// release without a merge fails: a release that freed the node and stopped
/// leaves the parent `Split`, and the lowest free quarter of the cell is then
/// the one *below* the coarse map rather than the one beside it. Both are legal
/// rectangles, both would be bordered, and they are different pixels.
///
/// # What the second frame's picture has to show
///
/// * the released map's own far edges, which carried the border tint in the
///   first frame, must not carry it in the second — and must lie **inside** the
///   re-issued map's rectangle there, so "the border is gone" cannot be "the map
///   went away";
/// * the re-issued map's far edges must carry it, at the quarter's size rather
///   than the sixteenth's, and its centre must not;
/// * the neighbour that was never released — the coarse map — must still carry
///   it on its own far edges, from the *same texels*: `Selection::lay_out` keeps
///   a slot that wants the size it holds, and the check refuses the frame if
///   that rectangle moved at all;
/// * and the half of the root cell neither map is in, and the cell's own far
///   edges, must not.
///
/// **Anti-vacuity.** Every layout the readings depend on is asserted before a
/// pixel is read: the first frame's two rungs in one root cell, the second
/// frame's two maps in the *same slots* at the coarse rung, the neighbour's
/// rectangle unmoved, and the re-issued rectangle equal to the released tile's
/// parent node. Each pixel asserted clear of the tint is asserted first to lie
/// in no slot's rectangle at all, and each "the border is gone" pixel is
/// asserted to have carried the tint in the first frame — a reading that was
/// never tinted says nothing about a release.
///
/// **Where a reading is deliberately not taken.** Nothing just past the coarse
/// map's right edge can be clear in the second frame: the re-issued map is a
/// quarter of the same size directly beside it, with
/// [`crcbl::shaders::atlas_view::BORDER_PIXELS`] of its own border there. That
/// abutment is what the merge produced, so the pixels past that edge are read
/// only as the re-issued map's own border, and the containment guard is what
/// says which rectangle they came from.
///
/// **No atlas readback.** Like the two checks above, what this reads is the
/// rectangles the blocks carry and the pixels the pass drew, so it also runs on
/// a backend that declares [`Capability::DepthImageCopy`] absent.
///
/// # How it was shown to fail
///
/// Four sabotages, each on a different axis and each run on radv with
/// everything else in place. **The release first**, which the whole check is
/// about: the second frame given [`paired_fine_spot`] again in place of
/// [`paired_regrown_spot`], so the slot wants the size it already holds and
/// keeps its tile:
///
/// > slot 3 holds a map (192, 192) texels a side in the second frame, where the
/// > regrown cone's coverage puts it on level 1 at 384. A slot that wants the
/// > size it already holds keeps its tile, so nothing was given back and there
/// > is no merge to read
///
/// **Then the merge**, with the expectation pointed at the rectangle a release
/// that freed the node and stopped hands out — the next free quarter of the
/// cell, which is a legal allocation, is bordered exactly as well, and is
/// different pixels:
///
/// > the released sixteenth was at (1920, 0) in atlas texels, so the quarter it
/// > was cut from is at (1536, 384) — and the second frame's re-issued map is at
/// > (1920, 0) instead
///
/// The two answers really are two, and the allocator gives the merged one.
///
/// **Then the border that has to be gone**, read out of the *first* frame's
/// picture rather than the second's, which is that pixel as it would be if the
/// map were still there:
///
/// > the released map's right edge at (163, 6) still carries the border tint in
/// > the second frame, where slot 3's rectangle now has its edges elsewhere — so
/// > the viewer is bordering a map the allocator took back
///
/// with the same line for the bottom edge at (158, 11), both in one panic, which
/// is what says the faults are collected rather than the first of them ending
/// the run.
///
/// **And the containment guard**, with the reading held clear of the tint below
/// the merged quarter moved up into it:
///
/// > the quarter of the root cell under the merged one at (164, 12) is inside
/// > slot 3's rectangle in the second frame, so this scene is not the fixture
/// > the reading below needs
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_atlas_view_borders_the_quarter_a_released_tile_merged_back_into() {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the border is a couple of pixels wide"
    )]
    let border = crcbl::shaders::atlas_view::BORDER_PIXELS as u32;

    let [before, after] = render_released_atlas_views();
    let held = |frame: &ShadowFrame| -> Vec<usize> {
        (crcbl::render::shadow::CASCADES..crcbl::render::shadow::TILES)
            .filter(|slot| frame.rects[*slot][0] > 0.0)
            .collect()
    };

    // The first frame is the paired layout, identified the way that check
    // identifies it — by the side the allocator actually gave, so a pair that
    // landed on one rung is a slot this search cannot find at all.
    let occupied = held(&before);
    assert_eq!(
        occupied.len(),
        2,
        "{count} slots of the light region hold a map in the first frame, and the release below \
         is written for the two this scene's spots earn — one on level {PAIRED_COARSE_LEVEL} of \
         the ladder and one on level {PAIRED_FINE_LEVEL}: {rects:?}",
        count = occupied.len(),
        rects = before.rects,
    );
    let [coarse_slot, fine_slot] = [PAIRED_COARSE_LEVEL, PAIRED_FINE_LEVEL].map(|level| {
        let wanted = crcbl::render::shadow::TILE >> level;
        let found: Vec<usize> = occupied
            .iter()
            .copied()
            .filter(|slot| tile_side(before.rects[*slot]) == (wanted, wanted))
            .collect();
        assert_eq!(
            found.len(),
            1,
            "{count} of the first frame's maps are {wanted} texels a side, where this check wants \
             the one light whose coverage puts it on level {level} of the ladder — the sides it \
             got are {sides:?} in slots {occupied:?}, so the pair was not demoted the way \
             PAIRED_FINE_RADIUS_SHARE derives and there is no sixteenth to release",
            count = found.len(),
            sides = occupied
                .iter()
                .map(|slot| tile_side(before.rects[*slot]))
                .collect::<Vec<_>>(),
        );
        found[0]
    });
    let root = root_cell_of(before.rects[coarse_slot]);
    assert_eq!(
        root,
        root_cell_of(before.rects[fine_slot]),
        "the level-{PAIRED_COARSE_LEVEL} map is in root cell {root} and the \
         level-{PAIRED_FINE_LEVEL} map in root cell {other} — the merge below is a quarter of ONE \
         cell coming back, and two maps in two cells never shared a parent to merge into",
        other = root_cell_of(before.rects[fine_slot]),
    );

    // What the second frame has to have done with the tile the first one held:
    // released it, merged its three free siblings into the quarter they were cut
    // from, and answered the regrown cone's request with that quarter.
    let quarter = crcbl::render::shadow::TILE >> PAIRED_COARSE_LEVEL;
    assert_eq!(
        held(&after),
        occupied,
        "the second frame's occupied light slots are {after_held:?} where the first frame's are \
         {occupied:?}. Both frames light the same two spots, so a slot that changed hands is a \
         selection this check has not accounted for and every reading below would be about \
         another light's map: {rects:?}",
        after_held = held(&after),
        rects = after.rects,
    );
    assert_eq!(
        tile_side(after.rects[fine_slot]),
        (quarter, quarter),
        "slot {fine_slot} holds a map {side:?} texels a side in the second frame, where the \
         regrown cone's coverage puts it on level {PAIRED_COARSE_LEVEL} at {quarter}. A slot that \
         wants the size it already holds keeps its tile, so nothing was given back and there is \
         no merge to read",
        side = tile_side(after.rects[fine_slot]),
    );
    assert_eq!(
        after.rects[coarse_slot],
        before.rects[coarse_slot],
        "the level-{PAIRED_COARSE_LEVEL} map is {before_rect:?} in the first frame and \
         {after_rect:?} in the second. It wants the size it holds in both, which is exactly what \
         Selection::lay_out keeps a tile for — a neighbour that moved is a different map, and \
         'its border is still where it was' would be a claim about that one",
        before_rect = before.rects[coarse_slot],
        after_rect = after.rects[coarse_slot],
    );

    // A node of the quadtree sits on a grid of its own side and its parent on a
    // grid of twice it, so the parent's corner is this one's rounded down. The
    // merge is what puts that parent back on the free list; without it the
    // parent stays split and the lowest free quarter of the cell is a different
    // rectangle entirely.
    let released = tile_at(before.rects[fine_slot]);
    let merged = (
        released.0 - released.0 % quarter,
        released.1 - released.1 % quarter,
    );
    assert_eq!(
        tile_at(after.rects[fine_slot]),
        merged,
        "the released sixteenth was at {released:?} in atlas texels, so the quarter it was cut \
         from is at {merged:?} — and the second frame's re-issued map is at {reissued:?} instead. \
         That is the rectangle a release which freed the node and stopped hands out: the parent \
         is still Split, and AtlasAllocator::free_node answers with the next free quarter of root \
         cell {root} rather than with the one that came back",
        reissued = tile_at(after.rects[fine_slot]),
    );

    let (cell_x, cell_y, cell_width, cell_height) = cell_on_screen(root);
    let (released_x, released_y, released_width, released_height) =
        slot_on_screen(before.rects[fine_slot]);
    let mut faults = Vec::new();
    // The pixels asserted clear of the tint in the second frame, gathered as the
    // maps are read and spent once below so each goes through the same
    // containment guard.
    let mut clear: Vec<(String, (u32, u32))> = Vec::new();

    // The border that has to be gone: the released map's own far edges, which
    // the first frame drew the tint on.
    let gone = [
        (
            "the released map's right edge",
            (
                released_x + released_width - 1,
                released_y + released_height / 2,
            ),
        ),
        (
            "the released map's bottom edge",
            (
                released_x + released_width / 2,
                released_y + released_height - 1,
            ),
        ),
    ];
    eprintln!(
        "{suite}: shadow — the atlas is drawn at {view:?}; the released map was slot {fine_slot}'s \
         {rect:?}, {released_width}x{released_height} pixels at ({released_x}, {released_y}) \
         inside root cell {root}'s {cell:?}. Its edges lead red over blue by {gone:?} in the \
         first frame and {after_gone:?} in the second",
        suite = crate::SUITE,
        view = atlas_on_screen(),
        rect = before.rects[fine_slot],
        cell = (cell_x, cell_y, cell_width, cell_height),
        gone = gone.map(|(name, at)| (name, at, tint_at(&before.image, at))),
        after_gone = gone.map(|(name, at)| (name, at, tint_at(&after.image, at))),
    );
    for (name, at) in gone {
        if tint_at(&before.image, at) <= ATLAS_BORDER_LEVELS {
            faults.push(format!(
                "{name} at {at:?} did not carry the border tint in the FIRST frame either, so \
                 whatever the second frame draws there says nothing about a tile being given \
                 back"
            ));
            continue;
        }
        match slot_covering(&after.rects, at) {
            Some(slot) if slot == fine_slot => {}
            covering => {
                faults.push(format!(
                    "{name} at {at:?} is inside {covering:?} in the second frame, where this \
                     reading needs it inside slot {fine_slot}'s re-issued rectangle — a pixel \
                     that fell outside every map would be clear because nothing is there rather \
                     than because the released tile's border is gone"
                ));
                continue;
            }
        }
        if tint_at(&after.image, at).abs() >= ATLAS_BORDER_LEVELS {
            faults.push(format!(
                "{name} at {at:?} still carries the border tint in the second frame, where slot \
                 {fine_slot}'s rectangle now has its edges elsewhere — so the viewer is bordering \
                 a map the allocator took back"
            ));
        }
    }

    // The two maps of the second frame: the neighbour that kept its tile and the
    // one that was handed the merged quarter.
    for (what, slot) in [
        (
            format!("the level-{PAIRED_COARSE_LEVEL} neighbour"),
            coarse_slot,
        ),
        ("the re-issued map".to_owned(), fine_slot),
    ] {
        let rect = after.rects[slot];
        let (x, y, width, height) = slot_on_screen(rect);
        if width <= 2 * border || height <= 2 * border {
            faults.push(format!(
                "{what} is {width}x{height} pixels of the frame, which the border drawn on both \
                 of its sides covers entirely — its centre reading would be a border pixel and \
                 could not say the tile is not simply filled"
            ));
            continue;
        }
        let bordered = [
            (
                format!("{what}'s right edge"),
                (x + width - 1, y + height / 2),
            ),
            (
                format!("{what}'s bottom edge"),
                (x + width / 2, y + height - 1),
            ),
        ];
        let centre = (x + width / 2, y + height / 2);
        eprintln!(
            "{suite}: shadow — in the second frame {what} is slot {slot}'s {rect:?}, which is \
             {width}x{height} pixels at ({x}, {y}). Its edges lead red over blue by {right:.1} at \
             {right_at:?} and {bottom:.1} at {bottom_at:?}, and its centre {centre:?} by \
             {middle:.1}",
            suite = crate::SUITE,
            right = tint_at(&after.image, bordered[0].1),
            right_at = bordered[0].1,
            bottom = tint_at(&after.image, bordered[1].1),
            bottom_at = bordered[1].1,
            middle = tint_at(&after.image, centre),
        );
        for (name, at) in bordered {
            if tint_at(&after.image, at) <= ATLAS_BORDER_LEVELS {
                faults.push(format!(
                    "{name} at {at:?} is not the border tint, so the viewer is not bordering the \
                     rectangle the second frame's block carries — this pixel is in the middle of \
                     root cell {root}, which a grid drawn on whole cells leaves grey"
                ));
            }
        }
        if slot_covering(&after.rects, centre) == Some(slot) {
            if tint_at(&after.image, centre).abs() >= ATLAS_BORDER_LEVELS {
                faults.push(format!(
                    "the middle of {what} at {centre:?} carries the border tint, so the viewer \
                     filled that tile rather than bordering it and its edge readings say nothing"
                ));
            }
        } else {
            faults.push(format!(
                "{what}'s centre reading at {centre:?} is not inside slot {slot}'s own \
                 rectangle, so it cannot say whether the viewer filled that tile"
            ));
        }
        clear.push((
            format!("just past {what}'s bottom edge"),
            (x + width / 2, y + height + border),
        ));
    }

    clear.extend([
        (
            "the quarter of the root cell under the neighbour".to_owned(),
            (
                cell_x + cell_width / 4,
                cell_y + cell_height - cell_height / 4,
            ),
        ),
        (
            "the quarter of the root cell under the merged one".to_owned(),
            (
                cell_x + cell_width - cell_width / 4,
                cell_y + cell_height - cell_height / 4,
            ),
        ),
        (
            "the root cell's right edge".to_owned(),
            (cell_x + cell_width - 1, cell_y + cell_height / 2),
        ),
        (
            "the root cell's bottom edge".to_owned(),
            (cell_x + cell_width / 2, cell_y + cell_height - 1),
        ),
    ]);
    eprintln!(
        "{suite}: shadow — the second frame's pixels held clear of a border read {clear:?}",
        suite = crate::SUITE,
        clear = clear
            .iter()
            .map(|(name, at)| (name, at, tint_at(&after.image, *at)))
            .collect::<Vec<_>>(),
    );
    for (name, at) in &clear {
        if let Some(covering) = slot_covering(&after.rects, *at) {
            faults.push(format!(
                "{name} at {at:?} is inside slot {covering}'s rectangle in the second frame, so \
                 this scene is not the fixture the reading below needs: {rects:?}",
                rects = after.rects,
            ));
            continue;
        }
        if tint_at(&after.image, *at).abs() >= ATLAS_BORDER_LEVELS {
            faults.push(format!(
                "{name} at {at:?} carries the border tint, and no map was laid out there — so \
                 the viewer is bordering something other than the rectangles the block carries, \
                 which in a cell one of whose quarters has just come back is the whole question"
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
