//! Core cube, dunes, sprite, and UI scene goldens, ring-pass stability,
//! odd extents, and per-scene frame assertions.

use crcbl::hal::{Features, GeometryPath};
use crcbl::screenshot::{OffscreenSetup, Scene};
use crcbl_golden::Image;

use super::{
    EXTENT, EXTENT_ODD, Offscreen, SUITE, block_brightness, channel_order, differ,
    draw_scene_and_match_its_golden,
};

/// The anti-vacuity floor for [`Scene::Cube`]: distinct RGBA colours the frame
/// must contain.
///
/// Two blank frames compare perfectly, so a tolerance alone cannot tell "the
/// same picture" from "no picture". Measured by that same gate on both ICDs at
/// both of its sizes: the cube scene has 44-49 distinct colours and
/// a cleared frame has one. This floor is that harness's own
/// `CRCBL_CROSS_MIN_COLORS_CUBE`, so losing the cube, the pyramid or the
/// tonemap trips it.
pub(super) const MIN_COLORS_CUBE: usize = 16;

/// The same, for [`Scene::Dunes`]: distinct RGBA colours that frame must hold.
///
/// A lit height field against a flat clear, so the count is dominated by shading
/// rather than by how many objects drew, and it runs into the hundreds — the
/// narrower strip
/// [`the_dunes_patch_fills_the_lower_frame_and_leaves_the_sky_alone`] measures
/// prints its own figure on every run. The floor sits far below that because
/// what it has to separate is a lit surface from the clear alone and from one
/// flat quad, both of which are a handful of colours; the golden is what holds
/// the picture itself.
///
/// [`the_dunes_patch_fills_the_lower_frame_and_leaves_the_sky_alone`]: fn@the_dunes_patch_fills_the_lower_frame_and_leaves_the_sky_alone
pub(super) const MIN_COLORS_DUNES: usize = 32;

/// The same, for [`Scene::Sprite`]: `CRCBL_CROSS_MIN_COLORS_SPRITE`.
///
/// That harness measured 17-24 distinct colours for this scene on both ICDs at
/// both sizes, and its floor sits just under the minimum — so losing one of the
/// three batches trips it.
pub(super) const MIN_COLORS_SPRITE: usize = 16;

/// The same, for [`Scene::Ui`]: `CRCBL_CROSS_MIN_COLORS_UI`.
///
/// The UI frame is the least colourful of the three — the clear, the panel, the
/// translucent bar over each of those, the outline and two text colours, which
/// that harness measured as 7 on both ICDs at both sizes. A floor of 16 would
/// fail a correct frame; this one fails a frame that lost an element.
pub(super) const MIN_COLORS_UI: usize = 6;

/// A lit cube and a pyramid, drawn by the engine's own renderer on the backend
/// `CRCBL_GPU` names, against the reference in `tests/golden/`.
///
/// See [`draw_scene_and_match_its_golden`] for what each assertion group is for.
/// This scene's anti-vacuity claim is [`the_cube_is_lit_against_an_unpainted_corner`].
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_cube_scene_draws_through_the_forward_renderer_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Cube,
        "cube",
        EXTENT,
        MIN_COLORS_CUBE,
        the_cube_scene_drew_its_geometry_and_every_material_column,
    );
}

/// [`Scene::Cube`]'s claims, in the order a failure would hit them: something
/// drew, each of the material row's columns did something visible, and the
/// clear behind the geometry did not leak into the occlusion along its edge.
pub(super) fn the_cube_scene_drew_its_geometry_and_every_material_column(image: &Image) {
    the_cube_is_lit_against_an_unpainted_corner(image);
    the_textured_pyramid_is_quartered_and_the_plain_one_is_flat(image);
    the_smooth_pyramid_holds_a_tighter_highlight_than_the_rough_one(image);
    the_clear_does_not_brighten_the_silhouette_in_front_of_it(image);
}

/// **A scene that does not move draws the same frame every time.**
///
/// Every other test in this suite draws **one** frame per device and compares it
/// against a golden or against another path's single frame. A frame that is
/// correct on its own and different from the frame before it passes all of them,
/// which is how lantern's window reveal flickering on the mesh path reached a
/// shipped tree: one face of a room drops out for a frame and comes back, with
/// the scene frozen, and nothing in the suite looks at two frames at once.
///
/// **What it asserts is that there is no second frame.** The pose is fixed —
/// `OffscreenSetup` draws at `t = 0` every time — the scene does not animate and
/// no input arrives, so every frame after the first is drawn from inputs
/// identical to its predecessor's. The comparison is on the readback bytes with
/// no tolerance, because there is no mechanism by which a still frame may differ
/// at all.
///
/// **Frame zero is excluded, and only frame zero.** The first frame of a run
/// fills caches the others inherit: the shadow atlas is drawn rather than reused,
/// and the culling-statistics ring has nothing in it yet. Everything from frame
/// one on is steady state.
///
/// **[`FRAMES`] passes of the ring, because the hazard is between frames rather
/// than inside one.** The renderer keeps `FRAMES_IN_FLIGHT` frames of state and
/// rotates through them, so a slot disagreeing with its neighbour only shows once
/// the ring has come round several times. At the time this was written the defect
/// reproduced on 16 of 63 frames, so this many is a wide margin and still well
/// under a second of GPU time.
///
/// **The two guards in front of the comparison are what stop it passing
/// vacuously.** This test asserts frames are *equal*, and a device that drew
/// nothing satisfies that perfectly — thirty-two identical blank frames are
/// thirty-two identical frames. So the frame is first shown to hold the scene,
/// with [`MIN_COLORS_CUBE`] and the inspector the golden test uses. And the run
/// is shown to have gone through the amplification stage, because that is where
/// the defect lives: on a device without [`Features::TASK_SHADER`] this scene
/// draws through a stage that selects and culls nothing, and a green run there
/// would be reporting on code the defect is not in. Forcing the same scene onto
/// [`GeometryPath::IndirectCount`] gave 0 differing frames against the mesh
/// path's 16, which is what makes that second guard the difference between a
/// test and a coin toss.
///
/// **Cannot-run and did-not-work are different answers, and this separates
/// them.** A device with no [`Features::TASK_SHADER`] declines above and says
/// so; failing it instead would red every backend whose hardware simply has no
/// amplification stage, which is what `dx12 e2e` on WARP and `mtl e2e` on the
/// macOS runner did for a day. What stays an assertion is the case that is
/// genuinely wrong: a device that *has* the stage and still drew another path.
/// So the skip is bounded by a capability rather than by a result, and it
/// cannot quietly widen to cover a real failure.
///
/// [`Scene::Cube`] rather than the DAG scene: it is the simplest scene that
/// reproduces, and on the mesh path its geometry goes through the same
/// per-cluster stage a larger one would.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_cube_scene_draws_the_same_frame_on_every_pass_of_the_ring() {
    crcbl_core::log::init_logging();

    /// Frames to draw, several passes of the frame ring.
    const FRAMES: usize = 32;

    // **The device is asked what it has before the tail is chosen**, exactly as
    // `draw_scene_on_every_geometry_path` asks it: `open_on_path` refuses a tail
    // the device cannot run, and a device with no amplification stage has to
    // decline rather than fail. It also keeps the run non-vacuous — the
    // unforced preference is the cheaper indirect tail even on a mesh device
    // (see `docs/metal-geometry-preference.md`), so a run that took the
    // preference would never reach the per-cluster stage this test is about.
    let mesh_stage = Features::MESH_SHADER.union(Features::TASK_SHADER);
    let features = OffscreenSetup::probe()
        .unwrap_or_else(|why| panic!("a GPU backend opens for the cube scene: {why}"))
        .caps
        .features;
    if !features.contains(mesh_stage) {
        eprintln!(
            "{SUITE}: no amplification stage on this device, so there is no per-cluster ring to \
             watch — that is every device without TASK_SHADER and every non-mesh path"
        );
        return;
    }

    let setup =
        OffscreenSetup::open_on_path(EXTENT.0, EXTENT.1, Scene::Cube, GeometryPath::MeshShader)
            .unwrap_or_else(|why| panic!("the cube scene opens on the mesh tail: {why}"));
    let mut setup = Offscreen::guard(SUITE, setup);
    let path = setup
        .geometry_path()
        .unwrap_or_else(|| setup.caps().geometry_path());
    let amplifies = features.contains(Features::TASK_SHADER);
    eprintln!(
        "crcbl render e2e: cube on {backend} adapter {adapter:?} — drew through {path:?}, \
         amplification stage: {amplifies}",
        backend = setup.backend(),
        adapter = setup.adapter().name,
    );

    let format = setup.format();
    let mut frames: Vec<Vec<u8>> = Vec::with_capacity(FRAMES);
    for index in 0..FRAMES {
        let ((width, height), pixels) = setup
            .draw_and_readback()
            .unwrap_or_else(|why| panic!("cube frame {index} renders on {path:?}: {why}"));
        assert_eq!(
            (width, height),
            EXTENT,
            "frame {index} drew a different extent"
        );
        frames.push(pixels);
    }
    // Before any assertion, on `draw_scene_on_every_geometry_path`'s terms: a
    // device lost mid-run, or a frame the validation layer refused, surfaces
    // here and nowhere else.
    setup.finish();

    // **And the run went through the stage the hazard is in.**
    //
    // A device *with* the stage that still drew another path is a fault worth
    // failing on — path selection is then disagreeing with the features it was
    // opened for. A device *without* it has already been skipped above, because
    // it could not have exercised this either way.
    assert!(
        path == GeometryPath::MeshShader,
        "this device has an amplification stage but drew through {path:?} — the per-cluster \
         stage this test is about was not the one that ran"
    );

    // **The order matters.** The equality is asserted first so that a run which
    // flickers reports the flicker; the two guards after it are what stop a
    // *passing* run being vacuous, and a run that reaches them has already shown
    // every frame identical, so whichever frame they inspect is every frame.
    let unstable: Vec<(usize, usize)> = frames
        .iter()
        .enumerate()
        .skip(2)
        .map(|(index, frame)| {
            (
                index,
                frame.iter().zip(&frames[1]).filter(|(a, b)| a != b).count(),
            )
        })
        .filter(|(_, differing)| *differing > 0)
        .collect();
    assert!(
        unstable.is_empty(),
        "{} of {} still frames differ from frame 1, as (frame, differing bytes of {}): \
         {unstable:?} — the pose, the scene and the effects are identical across all of \
         them, so geometry that comes and goes between passes of the ring is what this \
         reads as",
        unstable.len(),
        FRAMES - 2,
        frames[1].len(),
    );

    // **The frame holds the scene**, asserted on the very frame the equality
    // below rests on rather than on some other one.
    let baseline = Image::from_readback(EXTENT.0, EXTENT.1, &frames[1], channel_order(format))
        .expect("the readback is exactly one image");
    let colors = baseline.distinct_colors(MIN_COLORS_CUBE);
    assert!(
        colors >= MIN_COLORS_CUBE,
        "a cube frame with {colors} distinct colour(s) (counted to {MIN_COLORS_CUBE}) is not \
         evidence — blank frames are identical to one another, and this test would pass on \
         them"
    );
    the_cube_scene_drew_its_geometry_and_every_material_column(&baseline);
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_dunes_scene_draws_its_cluster_dag_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Dunes,
        "dunes",
        EXTENT,
        MIN_COLORS_DUNES,
        the_dunes_patch_fills_the_lower_frame_and_leaves_the_sky_alone,
    );
}

/// [`Scene::Dunes`]'s anti-vacuity claim: lit ground below the horizon, clear
/// sky above it, and shading that varies down the patch.
///
/// The three together are what a frame drawn from an empty bucket fails. A
/// selection that resolved to a level with no geometry leaves the whole frame at
/// the clear, which the first two catch; one that drew a single flat quad — or
/// the patch collapsed to its coarsest level with the camera on top of it —
/// passes those and fails the third, because the dunes are a height field and a
/// lit height field is not one colour.
pub(super) fn the_dunes_patch_fills_the_lower_frame_and_leaves_the_sky_alone(image: &Image) {
    // The camera looks along the patch from four units up, so the horizon sits
    // near the middle of the frame: a row a fifth of the way down is sky and one
    // four fifths down is ground, whichever level was selected.
    let sky = image.pixel(EXTENT.0 / 2, EXTENT.1 / 5).expect("inside");
    let ground = image.pixel(EXTENT.0 / 2, EXTENT.1 * 4 / 5).expect("inside");
    let clear = image.pixel(1, 1).expect("inside");
    assert!(
        !differ(sky, clear),
        "the sky at the top of the frame is {sky:?} against a clear of {clear:?} — the \
         patch is not where this camera puts it"
    );
    assert!(
        differ(ground, clear),
        "the ground at the bottom of the frame is still the clear {clear:?} (got \
         {ground:?}) — the selected level drew nothing"
    );
    // Down the middle of the patch, below the horizon. A height field lit by one
    // directional light shades every slope differently; a flat quad does not.
    let shades = distinct_colors_in(
        image,
        EXTENT.0 / 2 - 8..EXTENT.0 / 2 + 8,
        EXTENT.1 * 3 / 5..EXTENT.1,
    );
    eprintln!("crcbl render e2e: dunes — {shades} shade(s) down the patch's middle");
    assert!(
        shades >= 8,
        "the patch's middle holds {shades} distinct colour(s), which is a flat surface \
         rather than a lit height field"
    );
}

/// Four sprites over three batches and two sheets — `sprite.slang` — on the
/// backend `CRCBL_GPU` names, against the reference in `tests/golden/`.
///
/// This is the scene `SV_InstanceID` broke: the third batch starts at instance
/// 3, and a backend that reads the wrong lowering draws the last rectangle in
/// the first's place. [`every_sprite_slot_is_painted_and_the_gaps_are_not`] is
/// what makes that a failure here rather than only in the golden's numbers.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_sprite_scene_draws_through_the_sprite_renderer_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Sprite,
        "sprite",
        EXTENT,
        MIN_COLORS_SPRITE,
        every_sprite_slot_is_painted_and_the_gaps_are_not,
    );
}

/// Rectangles, an outline and glyph-atlas text — `ui.slang` — on the backend
/// `CRCBL_GPU` names, against the reference in `tests/golden/`.
///
/// See [`the_ui_panel_is_painted_and_the_bar_blends_over_two_backgrounds`] for
/// this scene's anti-vacuity claim, which is a blend rather than a lit centre:
/// the UI pass loads its target rather than clearing it, so "it composited"
/// is the thing worth asserting.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_ui_scene_draws_through_the_ui_renderer_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Ui,
        "ui",
        EXTENT,
        MIN_COLORS_UI,
        the_ui_panel_is_painted_and_the_bar_blends_over_two_backgrounds,
    );
}

/// The inspector the [`EXTENT_ODD`] tests pass, and it checks nothing.
///
/// **This is where the odd-size tests are weaker than their [`EXTENT`]
/// counterparts, stated rather than papered over.** Every per-scene inspector in
/// this file computes its sample points from [`EXTENT`] — fractions of it, or
/// pixel constants read off a frame of that size — because each was measured
/// against that frame. At [`EXTENT_ODD`] those coordinates address different
/// parts of a differently-proportioned picture, so running one here would assert
/// something nobody measured: it would pass or fail on where the arithmetic
/// happened to land, which is not evidence either way.
///
/// What keeps these tests from being vacuous is the other half of the
/// anti-vacuity pair — the `min_colors` floor, which is a property of the frame
/// rather than of any coordinate in it and so carries across sizes unchanged —
/// together with the golden, which is the whole picture at this extent. The
/// claim they drop is *where* the scene drew; the claims they keep are that it
/// drew and that it drew what was reviewed.
fn nothing_measured_at_this_extent(_image: &Image) {}

/// The cube at [`EXTENT_ODD`] — the row-pitch case, on `mesh.slang`.
///
/// The three tests here are what the vk-against-wgpu gate covered by rendering
/// every scene at a second, deliberately awkward size. Same scenes,
/// same floors, against goldens blessed at [`EXTENT_ODD`].
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_cube_scene_draws_at_an_odd_extent_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Cube,
        "cube_97x61",
        EXTENT_ODD,
        MIN_COLORS_CUBE,
        nothing_measured_at_this_extent,
    );
}

/// The sprite scene at [`EXTENT_ODD`] — the row-pitch case, on `sprite.slang`.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_sprite_scene_draws_at_an_odd_extent_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Sprite,
        "sprite_97x61",
        EXTENT_ODD,
        MIN_COLORS_SPRITE,
        nothing_measured_at_this_extent,
    );
}

/// The UI scene at [`EXTENT_ODD`] — the row-pitch case, on `ui.slang`.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_ui_scene_draws_at_an_odd_extent_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Ui,
        "ui_97x61",
        EXTENT_ODD,
        MIN_COLORS_UI,
        nothing_measured_at_this_extent,
    );
}

/// [`Scene::Cube`]'s anti-vacuity claim: a corner still holding the clear, and a
/// centre that is not it.
///
/// The bounds are absolute rather than relative to the corner because this
/// scene's clear is near-black and its cube is lit — "dark here, bright there"
/// is the claim, and it is the one a full-screen quad and a blank frame both
/// fail.
fn the_cube_is_lit_against_an_unpainted_corner(image: &Image) {
    let corner = image.pixel(1, 1).expect("inside");
    assert!(
        corner[0] < 40 && corner[1] < 40 && corner[2] < 50,
        "the corner must still be the clear colour, got {corner:?}"
    );
    let centre = image.pixel(EXTENT.0 / 2, EXTENT.1 / 2).expect("inside");
    assert!(
        u32::from(centre[0]) + u32::from(centre[1]) + u32::from(centre[2]) > 60,
        "the centre must be the cube, not the clear, got {centre:?}"
    );
}

/// The left-hand column of [`Scene::Cube`], in pixels: wide enough for a
/// pyramid, narrow enough to exclude the cube.
///
/// The pyramids sit at world `x = -1.05` spanning `±0.4`, which at this frame's
/// 4:3 aspect is `-0.94 ..= -0.42` in NDC — pixels 8 to 74. The cube starts at
/// NDC `-0.325`, pixel 86. Eighty is between them, so this band is the pyramids
/// and the clear behind them and nothing else.
pub(super) const PYRAMID_BAND: std::ops::Range<u32> = 0..80;

/// **The texture column of the material row, read off the frame.**
///
/// `Scene::Cube`'s left column holds two instances of one mesh at one
/// orientation whose materials differ in nothing but their base-colour page
/// column: the upper names no page, the lower a layer of four unequal texels. So
/// the upper pyramid's faces are flat — one lit colour each,
/// because the mesh has flat normals — and the lower one's are quartered.
///
/// Counting distinct colours is what tells those apart without knowing which
/// texel landed where. It is also the assertion that fails if the *UV* is
/// missing rather than the index: a fragment stage handed a constant texture
/// coordinate samples one texel over a whole face and produces a flat pyramid
/// in a different shade, which passes "the two differ" and fails this.
fn the_textured_pyramid_is_quartered_and_the_plain_one_is_flat(image: &Image) {
    let half = EXTENT.1 / 2;
    let plain = distinct_colors_in(image, PYRAMID_BAND, 0..half);
    let textured = distinct_colors_in(image, PYRAMID_BAND, half..EXTENT.1);
    eprintln!(
        "crcbl render e2e: pyramid column — {plain} colour(s) above, {textured} below \
         (the lower one samples a four-texel layer)"
    );
    // Each visible face of the plain pyramid is one flat colour; each face of
    // the textured one is up to four. Three faces are visible from this camera,
    // so the gap is several colours wide and not one.
    assert!(
        textured >= plain + 4,
        "the lower pyramid samples a four-texel layer and the upper one no page at all, \
         so it must hold several more distinct colours: {textured} below vs {plain} above"
    );
}

/// The frame row [`Scene::Cube`]'s two top pyramids both show their `+Z` face
/// on, and how far the four measured blocks reach either way.
///
/// Both faces run unbroken from row 56 to row 79 at every column the blocks
/// touch — the base's silhouette starts at 80 — so a block thirteen rows tall
/// centred here sits inside the face with several rows of margin above and
/// below. Wide enough for the same reason: a dozen columns average out a
/// rasteriser's edge pixels without either block reaching the other.
const PYRAMID_FACE_AT: u32 = 70;

/// The half-extents of each of those blocks.
const PYRAMID_FACE_BAND: (u32, u32) = (6, 6);

/// The **inner** end of the smooth pyramid's `+Z` face: the column nearest the
/// frame's centre, where the sun's mirror direction lands.
///
/// `DirectionalLight::default`'s sun comes from `+X`, and this is the pyramid at
/// `+X` — so of everything in this frame it is that face's inner edge that sits
/// at the reflection angle, and it is the only surface here a specular lobe
/// peaks on at all. See `crcbl_render`'s `PYRAMID_ROUGHNESS`.
const SMOOTH_HIGHLIGHT_AT: (u32, u32) = (208, PYRAMID_FACE_AT);

/// The **outer** end of the same face, a fifth of the frame further out.
///
/// Same face, same flat normal, same albedo and the same sun, so the only thing
/// that differs between this block and [`SMOOTH_HIGHLIGHT_AT`] is how far the
/// half-vector has swung off the mirror direction — which is exactly the axis a
/// lobe's width is measured along.
const SMOOTH_TAIL_AT: (u32, u32) = (248, PYRAMID_FACE_AT);

/// [`SMOOTH_HIGHLIGHT_AT`] mirrored onto the rough pyramid, which stands the
/// same distance the other side of the frame's centre.
const ROUGH_HIGHLIGHT_AT: (u32, u32) = (EXTENT.0 - SMOOTH_HIGHLIGHT_AT.0, PYRAMID_FACE_AT);

/// And [`SMOOTH_TAIL_AT`] mirrored the same way.
const ROUGH_TAIL_AT: (u32, u32) = (EXTENT.0 - SMOOTH_TAIL_AT.0, PYRAMID_FACE_AT);

/// How much more the smooth material's face must fall off across its width than
/// the rough one's.
///
/// **This number is the control, not a threshold on a picture.** Set both rows
/// to one roughness and the two faces measure 1.06 and 1.00 — the smooth
/// pyramid's small lead there is geometry, because its face is the one at the
/// mirror angle, and 1.2 sits above it. With the rows as the renderer writes
/// them the same measurement is 1.36 against 1.00. So the gap this refuses is
/// the one where nothing read the column, and the margin is about an eighth on
/// either side of the line.
const HIGHLIGHT_FALLOFF_RATIO: f32 = 1.20;

/// How far above the clear each of the four blocks must measure.
///
/// A frame that drew no pyramid measures the clear in all four, and a ratio
/// between two equal numbers satisfies any relation asked of it. The clear is
/// about 37 on this scale and the dimmest of the four blocks about 187, so this
/// sits between them with room either side.
const PYRAMID_FACE_LIT_FLOOR: f32 = 100.0;

/// **The shading column of the material row, read off the frame: a smooth
/// material's highlight falls off across a face and a rough one's does not.**
///
/// `Scene::Cube`'s two top pyramids are the same mesh at the same orientation
/// under the same sun, one either side of the frame's centre, and their rows
/// differ in a base-colour factor and in `crcbl_render`'s `PYRAMID_ROUGHNESS`.
/// Each turns the same `+Z` face at the camera, and the sun's mirror direction
/// lands on the inner edge of the right-hand one — so that face crosses the
/// specular lobe from its peak to its flank while the left-hand face sits well
/// off it.
///
/// The measurement is therefore a **falloff across one face**, taken on both
/// pyramids: inner block over outer block, on the same surface, with the
/// diffuse term constant across it because the normal and the light direction
/// are. A tight lobe leaves the inner end far brighter than the outer; a broad
/// one covers the whole face and leaves it flat.
///
/// **The rough pyramid is the control and it is what makes this a claim about
/// the material.** Its face is off the mirror direction, so its falloff is
/// ~1.00 whatever roughness it carries — and the smooth face's falloff is
/// ~1.06 when it carries the *same* roughness, because that much of the lead is
/// the geometry. [`HIGHLIGHT_FALLOFF_RATIO`] is set above that and below the
/// 1.36 the two rows actually produce, so the assertion is red on a shader that
/// ignored `GpuMaterial::roughness` and green on one that read it.
///
/// **No golden could make this claim.** A lobe of the wrong width draws a
/// perfectly plausible picture — that is what the Blinn constant this replaced
/// was — and the reference would simply have been blessed from it.
fn the_smooth_pyramid_holds_a_tighter_highlight_than_the_rough_one(image: &Image) {
    let measure = |at| block_brightness(image, at, PYRAMID_FACE_BAND);
    let smooth = [measure(SMOOTH_HIGHLIGHT_AT), measure(SMOOTH_TAIL_AT)];
    let rough = [measure(ROUGH_HIGHLIGHT_AT), measure(ROUGH_TAIL_AT)];
    let clear = block_brightness(image, (2, 2), (2, 2));
    eprintln!(
        "crcbl render e2e: cube — the smooth pyramid's face runs {:.1} to {:.1} across its width \
         and the rough one's {:.1} to {:.1}, against a clear of {clear:.1}",
        smooth[0], smooth[1], rough[0], rough[1],
    );

    for (name, blocks) in [("smooth", smooth), ("rough", rough)] {
        for (end, value) in ["inner", "outer"].into_iter().zip(blocks) {
            assert!(
                value > PYRAMID_FACE_LIT_FLOOR,
                "the {end} end of the {name} pyramid's face measures {value:.1} against a clear \
                 of {clear:.1}, so there is no lit face here for a highlight to be on"
            );
        }
    }

    let smooth_falloff = smooth[0] / smooth[1];
    let rough_falloff = rough[0] / rough[1];
    assert!(
        smooth_falloff > rough_falloff * HIGHLIGHT_FALLOFF_RATIO,
        "the smoother material's highlight must be the narrower one: its face falls off by \
         {smooth_falloff:.3} across its width against the rough pyramid's {rough_falloff:.3}, \
         and one lobe shading both would leave those within {HIGHLIGHT_FALLOFF_RATIO} of each \
         other"
    );
}

/// The half-extents of each band read off the plain pyramid's underside, in
/// pixels.
///
/// **That underside is a surface whose pixels are the occlusion channel and
/// nothing else.** `crcbl_shaders::mesh::pyramid_vertices` gives the base one
/// flat normal pointing straight down and one flat albedo, and
/// `DirectionalLight::default`'s sun is above it — so no direct term reaches it,
/// every pixel of it is the ambient term times that albedo, and `mesh.slang`
/// scales exactly that term by the blurred occlusion. Anything that varies
/// across it is occlusion.
///
/// Two rows tall because the whole base is six rows of frame, being seen almost
/// edge-on, and twenty columns placed where those rows are the base alone: the
/// teal side face intrudes to the right of them and the base's own sloping
/// silhouette climbs a row to the left of them.
const PYRAMID_UNDERSIDE_BAND: (u32, u32) = (10, 1);

/// The centre of the band on the last rows of that underside before the clear
/// behind it.
///
/// `ssao_blur.slang`'s kernel reaches two pixels down, so these two rows are
/// exactly the ones whose taps fall on the far plane, and the rows above them
/// are exactly the ones whose taps do not.
const PYRAMID_UNDERSIDE_RIM_AT: (u32, u32) = (54, 85);

/// And the same band two rows further in: same face, same albedo, same ambient,
/// and no tap of the blur's kernel on anything but the surface itself.
const PYRAMID_UNDERSIDE_INSIDE_AT: (u32, u32) = (54, 83);

/// How much brighter the rim band may be than the band inside it.
///
/// **This is the halo, in one number.** A blur that averages the far plane's
/// "nothing occludes here" into the pixels along a silhouette lifts the rim and
/// leaves the rows behind it alone; one that weights its taps by view-space
/// depth cannot, because a tap on the far plane weighs nothing. The frame this
/// was set against measures the rim about a fortieth over the band inside it
/// with `ssao_blur.slang`'s depth-weighted kernel and about a thirteenth over it
/// with a box, on lavapipe and on radv alike — so this sits between the two with
/// room on both sides rather than on a boundary two rasterisers could straddle.
const PYRAMID_HALO_RATIO: f32 = 1.04;

/// How far above the clear the underside must measure.
///
/// [`AO_LIT_FLOOR`]'s job on this scene: a frame that lost the pyramid measures
/// the clear in both bands, and a ratio between two equal numbers is not
/// evidence of anything.
const PYRAMID_UNDERSIDE_LIT_FLOOR: f32 = 10.0;

/// [`Scene::Cube`]'s claim about `ssao_blur.slang`: **the clear does not
/// brighten the silhouette standing in front of it.**
///
/// The far plane has no surface, so `ssao.slang` writes "fully unoccluded" over
/// every pixel the geometry never covered. A box blur then averages that value
/// into the occlusion of the pixels along a silhouette, which draws a bright
/// fringe exactly one kernel deep around everything in the frame — a halo. A
/// kernel weighted on view-space
/// depth gives those taps no weight, so the rim keeps its own occlusion.
///
/// **No golden could make this claim.** A halo is a plausible picture: a smooth,
/// symmetric, faintly brighter edge, and it sat in the reference for as long as
/// the box blur did. Only a relation between two bands of one flat surface can
/// say the edge is wrong, and only a surface with no direct light on it can say
/// the difference between them is occlusion rather than shading.
///
/// It is this scene and not [`Scene::Ao`], whose name suggests it: that camera
/// looks into a closed trough, so every pixel of that frame is geometry and the
/// frame holds no far plane to bleed and no silhouette to bleed across.
fn the_clear_does_not_brighten_the_silhouette_in_front_of_it(image: &Image) {
    let rim = block_brightness(image, PYRAMID_UNDERSIDE_RIM_AT, PYRAMID_UNDERSIDE_BAND);
    let inside = block_brightness(image, PYRAMID_UNDERSIDE_INSIDE_AT, PYRAMID_UNDERSIDE_BAND);
    let clear = block_brightness(image, (2, 2), (2, 2));
    eprintln!(
        "crcbl render e2e: cube — the pyramid's underside measures {rim:.1} along its silhouette \
         and {inside:.1} two rows in, against a clear of {clear:.1}"
    );
    assert!(
        inside > clear + PYRAMID_UNDERSIDE_LIT_FLOOR,
        "the band two rows inside the pyramid's silhouette measures {inside:.1} against a clear \
         of {clear:.1}, so there is no lit underside here for a halo to be a halo on"
    );
    assert!(
        rim < inside * PYRAMID_HALO_RATIO,
        "the pyramid's underside must not brighten along the edge the clear stands behind: \
         {rim:.1} on the last two rows against {inside:.1} two rows in — that is the far plane's \
         unoccluded 1.0 blurred into the rim"
    );
}

/// Distinct RGBA colours inside a rectangle of `image`.
///
/// [`Image::distinct_colors`] answers for the whole frame, which cannot separate
/// one object from another; this is the same question asked of a region.
fn distinct_colors_in(
    image: &Image,
    columns: std::ops::Range<u32>,
    rows: std::ops::Range<u32>,
) -> usize {
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        for column in columns.clone() {
            if let Some(pixel) = image.pixel(column, row) {
                seen.insert(pixel);
            }
        }
    }
    seen.len()
}

/// Where a point in [`Scene::Sprite`]'s world lands in this frame.
///
/// That scene is drawn with an orthographic camera down −Z with Y up and a fixed
/// half height in world units, so the half width is that times the frame's
/// aspect — `crcbl::screenshot`'s `SPRITE_HALF_HEIGHT` and `sprite_camera`,
/// both private to that module. This is therefore the one place the projection
/// is written down twice; a change to it moves the picture, and re-blessing the
/// golden is the step that will notice.
fn sprite_pixel(world_x: f32, world_y: f32) -> (u32, u32) {
    /// `crcbl::screenshot`'s `SPRITE_HALF_HEIGHT`.
    const HALF_HEIGHT: f32 = 100.0;

    let half_width = HALF_HEIGHT * EXTENT.0 as f32 / EXTENT.1 as f32;
    let x = (world_x / half_width + 1.0) / 2.0 * EXTENT.0 as f32;
    let y = (1.0 - world_y / HALF_HEIGHT) / 2.0 * EXTENT.1 as f32;
    (x as u32, y as u32)
}

/// [`Scene::Sprite`]'s anti-vacuity claim: all four rectangles drew, and the
/// background between them did not.
///
/// The clear is read off the frame's corner rather than written down here — the
/// sprite pass loads its target instead of clearing it, so the corner is the
/// scene's clear by construction and comparing against it needs no assumption
/// about sRGB encoding or channel order.
///
/// The four samples are a quarter of a rectangle in from each centre rather than
/// on it: every sprite is a 2x2 or 4x2 texel sheet, so the exact centre lands on
/// a texel boundary and which of the four colours it resolves to is the
/// sampler's business. A quarter in is squarely inside one texel whichever way
/// V runs.
///
/// **This is the `SV_InstanceID` detector.** Three batches over two sheets, the
/// third starting at instance 3: a backend that reads the wrong lowering draws
/// the last rectangle over the first and leaves its own slot at the clear, which
/// is a slot that fails here by name rather than a number in a summary line.
pub(super) fn every_sprite_slot_is_painted_and_the_gaps_are_not(image: &Image) {
    /// The world-space centres of `crcbl::screenshot`'s `SPRITE_RECTS`: four
    /// 40x40 rectangles on `y = 0`, ten units apart so no two of them touch.
    const SLOT_CENTRES: [f32; 4] = [-75.0, -25.0, 25.0, 75.0];
    /// Two of the three gaps between those rectangles, in world x. A quarter of
    /// the frame apart, and neither is the centre of a rectangle under any
    /// rotation of the batch order.
    const GAPS: [f32; 2] = [-50.0, 0.0];
    /// A quarter of a rectangle, in world units — see the sampling note above.
    const QUARTER: f32 = 10.0;

    let clear = image.pixel(1, 1).expect("inside");

    for (slot, centre) in SLOT_CENTRES.iter().enumerate() {
        let (x, y) = sprite_pixel(centre - QUARTER, QUARTER);
        let pixel = image.pixel(x, y).expect("inside");
        assert!(
            differ(pixel, clear),
            "sprite slot {slot} at ({x}, {y}) is still the clear {clear:?} (got {pixel:?}) — \
             that batch did not draw, or it drew somewhere else"
        );
    }

    for gap in GAPS {
        let (x, y) = sprite_pixel(gap, 0.0);
        let pixel = image.pixel(x, y).expect("inside");
        assert!(
            !differ(pixel, clear),
            "the gap between two sprites at ({x}, {y}) is painted {pixel:?} against a clear of \
             {clear:?} — the sprites are not rectangles where the scene puts them"
        );
    }
}

/// Where a fraction of the frame lands in pixels.
///
/// `crcbl::screenshot`'s `ui_draw_list` lays [`Scene::Ui`] out as fractions of
/// the extent, in the pass's Y-down screen pixels, so that the same picture
/// arrives at every `--size`. The samples below are written in the same
/// fractions its rectangles are.
fn ui_pixel(fraction_x: f32, fraction_y: f32) -> (u32, u32) {
    (
        (fraction_x * EXTENT.0 as f32) as u32,
        (fraction_y * EXTENT.1 as f32) as u32,
    )
}

/// [`Scene::Ui`]'s anti-vacuity claim: the panel drew, and the translucent bar
/// blended rather than replaced.
///
/// There is no lit centre to assert here and no useful "the middle is not the
/// clear" — the UI pass **loads** its target rather than clearing it, so what is
/// worth proving is that it composited onto what was already there. The bar
/// straddles the panel's bottom edge, so it covers two different backgrounds:
/// blending gives two different results and replacing gives one. That is a claim
/// a blank frame fails, a frame that lost the panel fails, and a frame whose
/// blend state came up as `Replace` also fails.
///
/// The three samples avoid the two lines of text by construction: both start at
/// 12% of the width, and the panel sample is far to the right of where the
/// longest of them can reach while the bar samples sit below the second line.
pub(super) fn the_ui_panel_is_painted_and_the_bar_blends_over_two_backgrounds(image: &Image) {
    let clear = image.pixel(1, 1).expect("inside");

    // Inside the panel (8%-92% across, 10%-62% down), outside the bar and
    // clear of the outline's band at the frame's edge.
    let (x, y) = ui_pixel(0.88, 0.25);
    let panel = image.pixel(x, y).expect("inside");
    assert!(
        differ(panel, clear),
        "the UI panel at ({x}, {y}) is still the clear {clear:?} (got {panel:?}) — nothing \
         filled it"
    );

    // The bar (30%-70% across, 45%-85% down) over the panel, then over the
    // clear below the panel's bottom edge.
    let (x, y) = ui_pixel(0.50, 0.50);
    let over_panel = image.pixel(x, y).expect("inside");
    let (x, y) = ui_pixel(0.62, 0.80);
    let over_clear = image.pixel(x, y).expect("inside");
    assert!(
        differ(over_panel, clear) && differ(over_clear, clear),
        "the translucent bar drew nothing: over the panel {over_panel:?}, over the clear \
         {over_clear:?}, against a clear of {clear:?}"
    );
    assert!(
        differ(over_panel, over_clear),
        "the bar is {over_panel:?} over the panel and {over_clear:?} over the clear — the same \
         colour on two backgrounds means the pass replaced rather than blended"
    );
    assert!(
        differ(over_panel, panel),
        "the bar over the panel is {over_panel:?} and the bare panel is {panel:?} — the bar did \
         not reach the panel at all"
    );
}
