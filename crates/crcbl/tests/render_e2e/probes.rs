//! Irradiance probe grid, leak prevention, bounce, clipmap fade, and
//! scroll scenes.

use crcbl::screenshot::{OffscreenSetup, Scene};
use crcbl_golden::{Image, srgb_decode, srgb_encode};
use crcbl_render::RenderEffects;

use super::{
    ClaimFrame, EXTENT, Offscreen, SUITE, block_channel, block_pixels, channel_order,
    draw_scene_and_match_its_golden_measuring, draw_scene_on_every_geometry_path_measuring,
    scene_referred,
};

/// The anti-vacuity floor for [`Scene::Probes`].
///
/// The fixture deliberately has broad flat regions, so colour count only rejects
/// an unpainted frame. The probe-only colour ratios and absolute Rust-mirror
/// comparison below are the checks that prove the binding and evaluation.
const MIN_COLORS_PROBES: usize = 16;

/// How many pixels of the frame one world unit of [`Scene::Probes`]' floor is.
///
/// [`POINT_PIXELS_PER_UNIT`]'s arithmetic through `screenshot`'s own
/// [`PROBE_CAMERA_UP`](crcbl::screenshot::PROBE_CAMERA_UP): the frame's short
/// half-axis covers `up * tan(30°)` of floor and a pixel is that over half the
/// frame's height. Read from that constant rather than written out again,
/// because this scene inverts the mapping as well as using it and the two copies
/// would agree only until somebody moved the camera.
const PROBE_PIXELS_PER_UNIT: f32 =
    (EXTENT.1 as f32 / 2.0) / (crcbl::screenshot::PROBE_CAMERA_UP * 0.577_350_3);

/// Where a point on [`Scene::Probes`]' floor lands in the frame.
///
/// [`point_pixel`]'s flip for [`point_pixel`]'s reason: the camera looks down
/// `-Y` with `+Z` up, so world `+X` is the frame's left and world `+Z` is its
/// top.
pub(super) fn probe_pixel(x: f32, z: f32) -> (u32, u32) {
    let column = EXTENT.0 as f32 / 2.0 - x * PROBE_PIXELS_PER_UNIT;
    let row = EXTENT.1 as f32 / 2.0 - z * PROBE_PIXELS_PER_UNIT;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "both bands below are inside the frame, which the block reader asserts"
    )]
    (column as u32, row as u32)
}

/// The world position on the floor that a pixel's **centre** sees — the inverse
/// of [`probe_pixel`], and the thing the mirror comparison is evaluated at.
///
/// An inverse exists in closed form only because the camera looks straight down
/// at the plane `y = 0`: the projection of that plane is then linear in `x` and
/// `z`, so this is a subtraction and a division rather than an unprojection
/// through the frame's matrices. `+ 0.5` because a fragment is shaded at its
/// pixel's centre and the field this evaluates has a gradient across it: the
/// bright band moves about three quarters of a level per pixel, so getting the
/// convention wrong would spend a third of [`PROBE_MIRROR_LEVELS`] on nothing.
fn probe_world(column: u32, row: u32) -> [f32; 3] {
    let x = (EXTENT.0 as f32 / 2.0 - (column as f32 + 0.5)) / PROBE_PIXELS_PER_UNIT;
    let z = (EXTENT.1 as f32 / 2.0 - (row as f32 + 0.5)) / PROBE_PIXELS_PER_UNIT;
    [x, 0.0, z]
}

/// The half-extent of each band [`Scene::Probes`] is measured over, in pixels.
///
/// [`AO_BAND`]'s size, and it fits for a reason of its own: the probe field
/// varies across the block, so every pixel of it is predicted separately and the
/// block is an average of a gradient rather than of one value. Wide enough that
/// `ssao.slang`'s 4×4 rotation tile and the box blur over it have averaged out,
/// narrow enough to be a small fraction of [`PROBE_BAND_AT`]'s clearance from
/// the nearest wall.
pub(super) const PROBE_BAND: (u32, u32) = (5, 5);

/// How far from the frame's centre the two bands sit, in world units.
///
/// **The same distance on both sides, and that is the whole claim.** The camera
/// looks straight down, the floor is one flat quad of one albedo, the sun's
/// contribution to it is exactly zero — see `screenshot`'s `probe_sun` — and the
/// occlusion at this distance from every wall is one. Two points at `±x` on that
/// floor therefore differ in exactly one thing: which way the probe grid says the
/// light at them arrives from.
///
/// A unit clear of the `±X` walls at `PROBE_ROOM_WIDTH / 2`, which is twice
/// `crcbl_render::ForwardRenderer`'s occlusion radius — so the bands are outside
/// the darkening, not merely near its edge.
pub(super) const PROBE_BAND_AT: f32 = 0.6;

/// The second sample in each clamped region, nearer the central blend interval.
///
/// Its blocks remain clear of the interval and the SSAO reach. Comparing it to
/// [`PROBE_BAND_AT`] distinguishes broad endpoint regions from the reverted
/// full-floor gradient without relying on the golden.
const PROBE_FLAT_INNER_AT: f32 = 0.4;

/// How much more of its own colour each end of the floor must carry than the
/// other end does.
///
/// [`AO_RATIO`]'s shape and, like it, a number set under what the frame measures
/// rather than at it: the run that blessed the golden reads about `1.99` on red
/// and `1.96` on blue, both after the sRGB encode has compressed a linear ratio
/// of over four. This is a floor with margin under those and far over the
/// two-level drift `crcbl_golden::Tolerance::RASTERISER` allows.
///
/// **What it separates is the linear band of the spherical harmonic, alone.**
/// The two probes hold identical *constant* bands — see `screenshot`'s
/// `probe_grid`, which is built that way on purpose — so a shader that evaluated
/// `sh.w` and dropped the three dot products draws a uniform floor and lands at
/// exactly `1.00`, as does a zeroed linear band, as does a flat ambient in place
/// of the grid.
const PROBE_RATIO: f32 = 1.5;

/// Maximum per-channel difference between two blocks in either clamped region.
///
/// This pins the fixture's defining replacement for the reverted full-frame
/// gradient: points well outside the central blend interval must evaluate the
/// same endpoint probe. A regenerated golden cannot hide the interval expanding
/// back across the floor because these within-frame comparisons would diverge.
const PROBE_FLAT_DELTA: f32 = 0.5;

/// Minimum distance in levels from each clamped endpoint at the blend centre.
///
/// The centre must observe both probe rows rather than merely select an endpoint;
/// the Rust mirror below checks the interpolated value itself.
const PROBE_INTERPOLATION_DELTA: f32 = 5.0;

/// How far the frame may sit from what
/// [`crcbl_shaders::probe::irradiance_at`](crcbl::shaders::probe::irradiance_at)
/// predicts for it, in levels of 255.
///
/// **This is the number the probe row owed from the start.** The Rust mirror
/// and `mesh.slang`'s `probe_irradiance` are two implementations of one
/// evaluation, and until this scene existed nothing had ever compared them: the
/// literature tests bind the mirror, every golden in the tree was drawn with a
/// volume of zeroes, and `x + 0 == x` says nothing about the arithmetic on
/// either side.
///
/// A rendered pixel has been through the whole shading chain, so the comparison
/// is only worth making because this scene takes that chain apart — every step
/// between the two is either exact or absent:
///
/// * `lit = diffuse_albedo * (irradiance * occluded + direct) + gloss`, and
///   `direct` and `gloss` are **exactly zero** on this floor because the sun is
///   horizontal and the floor's normal is `+Y`.
/// * `occluded` is **exactly one**: `ssao.slang` finds nothing within its radius
///   of a band this far from every wall, and `blocked == 0` gives `1.0` rather
///   than something near it.
/// * `diffuse_albedo` is the floor face's own colour out of
///   `crcbl_shaders::mesh::OPEN_BOX_FACES` — the material row is untinted, its
///   page layer is the white one and its metallic is zero.
/// * `tonemap.slang` is `saturate(color * 1.0)`, the identity below one, and the
///   scene's radiances are chosen so the brightest floor pixel stays under it.
/// * The swapchain is sRGB, so the only remaining step is the standard transfer
///   function, which [`srgb_encode`] is.
///
/// So what is left for this tolerance to cover is 8-bit rounding, the sRGB
/// encode's own precision, half a pixel of disagreement about where a fragment
/// centre is, and — since the visibility weighting arrived — the divide by a
/// summed weight the two sides each compute in their own float order. Measured
/// over six channel/band pairs at **0.20 levels at worst on radv** and **0.80 on
/// lavapipe**, which is the whole of the headroom the software rasteriser has
/// left: the weighting cost this comparison the margin it used to carry, and a
/// backend noisier than llvmpipe would need this budget raised rather than the
/// disagreement explained away.
///
/// **What it can and cannot catch was measured too**, by scaling the mirror's
/// result and watching this go red: a systematic error of 2% moves the worst
/// pair by 1.64 levels and fails, and one of 1% would move it by about 0.8 and
/// would not. So the honest statement is that this catches a disagreement of
/// roughly a per cent and a half or more — which is every shape of transcription
/// slip the two implementations can have, since a permuted lane, a dropped band
/// or a transfer coefficient off by a factor moves the bright band by tens of
/// levels.
///
/// **It is also the anti-vacuity claim**, and a stronger one than a floor: it
/// asserts a *value*, so an unpainted frame misses it by the whole of the value.
const PROBE_MIRROR_LEVELS: f32 = 1.0;

/// The open box's face called `name`, read out of the mesh the room is made of.
///
/// Read rather than written down: a face's albedo and its normal are the two
/// numbers in the forward models below that belong to somebody else, and a copy
/// of either here would be a second place that has to change when the open box
/// is recoloured or re-cut.
pub(super) fn probe_face(name: &str) -> crcbl::shaders::mesh::Face {
    *crcbl::shaders::mesh::OPEN_BOX_FACES
        .iter()
        .find(|face| face.name == name)
        .expect("the open box has the named face")
}

/// The floor's albedo.
fn probe_floor_albedo() -> [f32; 3] {
    probe_face("floor").color
}

/// What the Rust mirror says one channel of one block of a probe-lit floor
/// should measure, in the frame's own levels.
///
/// The forward model [`PROBE_MIRROR_LEVELS`] justifies: the irradiance the mirror
/// gives the floor's normal at each pixel's own world position, times the floor's
/// albedo, through the sRGB encode. Per pixel and then averaged, in the same
/// order and over the same pixels [`block_channel`] reads, because the field has
/// a gradient across the block and the encode is not linear — evaluating the
/// centre and encoding once is a different number.
///
/// **The mirror is evaluated against
/// `crcbl_shaders::probe_visibility::ProbeVisibility::NONE`, the map that
/// occludes nothing**, so what comes back is the *plain trilinear blend* of the
/// rows the grid holds. Each caller says why that is the right prediction for
/// its own fixture — for one of them because no corner is occluded, and for the
/// other because every corner is.
fn predicted_block_channel(
    grid: &crcbl::render::scene::ProbeGrid,
    centre: (u32, u32),
    half: (u32, u32),
    index: usize,
) -> f32 {
    let albedo = probe_floor_albedo();
    let mut total = 0.0f32;
    let mut count = 0u32;
    for (x, y) in block_pixels(centre, half) {
        let irradiance = crcbl::shaders::probe::irradiance_at(
            &grid.volume,
            &grid.probes,
            &crcbl::shaders::probe_visibility::ProbeVisibility::NONE,
            probe_world(x, y),
            [0.0, 1.0, 0.0],
        );
        let lit = (albedo[index] * irradiance[index]).min(1.0);
        total += srgb_encode(lit) * 255.0;
        count += 1;
    }
    assert!(count > 0, "an empty block predicts nothing");
    total / count as f32
}

/// How many times brighter the `-X` band must be with the wall taken away.
///
/// **A ratio, so no uniform change can satisfy it**, and a floor set under what
/// the pair measures rather than at it: the run that landed this reads `0.00`
/// levels with the wall and about `123` without, which is every level the probe
/// had. Four is a floor with room for every backend's own arithmetic and still
/// far above the two levels `crcbl_golden::Tolerance::RASTERISER` allows two
/// frames of one scene to differ by.
const LEAK_RATIO: f32 = 4.0;

/// The least the `+X` band must **gain** when the wall is added, in levels.
///
/// The other half of the opposite-directions claim, and a number rather than a
/// bare inequality because the band is bright and 8-bit rounding alone can move
/// it by a level: the run that landed this reads about 205 open and 233 walled,
/// which is a gain of nearly thirty. Ten is a floor well under that and well
/// over the two levels `crcbl_golden::Tolerance::RASTERISER` allows.
const LEAK_MIN_GAIN: f32 = 10.0;

/// The least the unobstructed `-X` band must measure, in levels of 255.
///
/// The anti-vacuity half: without it a fixture that drew a black frame both ways
/// would satisfy every ratio below by dividing nothing by nothing. Set well under
/// the level the fixture is built to reach — see
/// `crcbl::screenshot::probe_leak_grid`, whose radiance is chosen so the
/// brightest band stays inside the swapchain.
const LEAK_MIN_LEVELS: f32 = 40.0;

/// **Probe visibility's claim, on the device: a probe on the far side of a wall
/// lights nothing through it.**
///
/// One room drawn twice, differing in a single instance — the divider on the
/// plane `x = 0`. `crcbl::screenshot::probe_leak_forward` is the fixture, and its
/// grid holds one black probe at `-X` and one lit probe at `+X`, so the only
/// light in the frame starts on the far side of that wall from the `-X` band.
///
/// **The two bands move in opposite directions, and that is what nothing else
/// can fake.** Anything that darkened the frame — a wall's own occlusion, a
/// shadow, an exposure change — moves both bands the same way.
///
/// * The `-X` band **loses** its light, because the wall now stands between it
///   and the only probe that has any.
/// * The `+X` band **gains**, because the same wall stands between it and the
///   *black* probe, whose quarter of the blend was dragging it down.
///
/// A frame in which the visibility test did nothing draws both bands identically
/// with the wall and without it, and fails both.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_probe_behind_a_wall_lights_nothing_through_it() {
    crcbl_core::log::init_logging();

    let frame = |wall: bool| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                crcbl::screenshot::probe_leak_forward(device, queue, format, wall)
            })
            .unwrap_or_else(|why| panic!("a GPU backend opens for the probe leak scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let walled = frame(true);
    let open = frame(false);
    // The green channel: the lit probe holds a neutral environment, so all three
    // carry the measurement and one of them is enough. Green is the channel a
    // tint anywhere in the chain would be least likely to spare.
    let band = |image: &Image, x: f32| block_channel(image, probe_pixel(x, 0.0), PROBE_BAND, 1);
    let at = crcbl::screenshot::LEAK_BAND_AT;
    let (near_walled, near_open) = (band(&walled, -at), band(&open, -at));
    let (far_walled, far_open) = (band(&walled, at), band(&open, at));
    eprintln!(
        "crcbl render e2e: probe leak — -X band {near_walled:.2} walled against \
         {near_open:.2} open; +X band {far_walled:.2} against {far_open:.2}"
    );

    assert!(
        near_open >= LEAK_MIN_LEVELS,
        "with nothing in the way the -X band must carry the lit probe's quarter of the \
         blend, and it measures {near_open:.2} of the {LEAK_MIN_LEVELS} this fixture is \
         built to reach — the probe term is not in this frame at all"
    );
    assert!(
        near_walled * LEAK_RATIO < near_open,
        "the -X band must lose the probe the wall now hides: {near_walled:.2} walled \
         against {near_open:.2} open, which is not the {LEAK_RATIO}× drop a probe on the \
         far side of a wall costs — light is leaking through it"
    );
    assert!(
        far_open + LEAK_MIN_GAIN < far_walled,
        "and the +X band must *gain* by at least {LEAK_MIN_GAIN} level(s), because the same \
         wall hides the black probe that was a quarter of its blend: {far_walled:.2} walled \
         against {far_open:.2} open — two bands moving the same way is one thing dimming the \
         room, not a visibility test"
    );
}

/// How many times more the unobstructed `-X` reflection must carry than the
/// walled one.
///
/// [`LEAK_RATIO`]'s shape and its reason — a ratio, so nothing uniform can
/// satisfy it. The run that landed this reads **0.00 levels walled against 71.10
/// open on radv and 0.00 against 71.20 on lavapipe**: the wall takes the whole
/// of the reflected probe, so the divisor is what it is set against rather than
/// what it measures. Four leaves every backend room and is still far above the
/// two levels `crcbl_golden::Tolerance::RASTERISER` allows.
const LEAK_MIRROR_RATIO: f32 = 4.0;

/// The least the `+X` reflection must **gain** when the wall is added, in levels.
///
/// The opposite-directions half. Measured at **17.5 levels on both radv and
/// lavapipe** — 138.00 walled against 120.50 open on each — and set at well
/// under a third of that, which is the same headroom [`LEAK_MIN_GAIN`] carries
/// over the band it guards.
const LEAK_MIRROR_MIN_GAIN: f32 = 5.0;

/// The least the unobstructed `-X` reflection must measure, in levels of 255.
///
/// [`LEAK_MIN_LEVELS`]'s anti-vacuity claim on the specular path: without it a
/// fixture whose reflection pass wrote nothing would satisfy the ratio by
/// dividing nothing by nothing. Measured at **71.10 levels on radv and 71.20 on
/// lavapipe**; set at a third of that.
const LEAK_MIRROR_MIN_LEVELS: f32 = 25.0;

/// **The same claim on the specular path: a probe on the far side of a wall
/// reflects nothing through it.**
///
/// [`a_probe_behind_a_wall_lights_nothing_through_it`]'s fixture through a
/// mirror — `crcbl::screenshot::probe_leak_reflection_forward` is the same room,
/// the same two probes and the same divider, with the room shaded as a metal at
/// roughness zero so `ssr.slang` marches it. Every ray the bands reflect leaves
/// the floor upward and outward, finds nothing in the depth buffer, and falls
/// back to the probe grid — which until probe visibility read those eight rows
/// with no visibility term at all, so the reflection leaked where the diffuse
/// term had stopped.
///
/// **What is measured is the reflection pass and nothing else**: each arm is
/// drawn twice, with the pair and without it, and the difference is what
/// `ssr_blur.slang` added. So the divider's own shadow, its occlusion and the
/// diffuse probe term all cancel before a single assertion runs.
///
/// **The two bands move in opposite directions**, which is what nothing uniform
/// can fake — [`a_probe_behind_a_wall_lights_nothing_through_it`] argues it in
/// full, and the argument is the same one with a mirror ray in place of a
/// hemisphere: the `-X` band loses the only lit probe to the wall, and the `+X`
/// band gains because the same wall hides the *black* probe that was dragging
/// its blend down.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_probe_behind_a_wall_reflects_nothing_through_it() {
    crcbl_core::log::init_logging();

    let frame = |wall: bool, effects| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                crcbl::screenshot::probe_leak_reflection_forward(
                    device, queue, format, wall, effects,
                )
            })
            .unwrap_or_else(|why| panic!("a GPU backend opens for the probe leak mirror: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let with_reflections = RenderEffects::DEFAULT_STACK;
    let without = RenderEffects::DEFAULT_STACK.difference(RenderEffects::REFLECTIONS);
    let at = crcbl::screenshot::LEAK_BAND_AT;
    // The green channel, on the diffuse test's terms: the lit probe holds a
    // neutral environment, so one channel carries the whole measurement.
    let contribution = |wall: bool, x: f32| {
        let band =
            |effects| block_channel(&frame(wall, effects), probe_pixel(x, 0.0), PROBE_BAND, 1);
        band(with_reflections) - band(without)
    };
    let near_walled = contribution(true, -at);
    let near_open = contribution(false, -at);
    let far_walled = contribution(true, at);
    let far_open = contribution(false, at);
    eprintln!(
        "crcbl render e2e: probe leak mirror — -X band {near_walled:.2} walled against \
         {near_open:.2} open; +X band {far_walled:.2} against {far_open:.2}"
    );

    assert!(
        near_open >= LEAK_MIRROR_MIN_LEVELS,
        "with nothing in the way the -X band's reflection must carry the lit probe's quarter \
         of the blend, and it measures {near_open:.2} of the {LEAK_MIRROR_MIN_LEVELS} this \
         fixture is built to reach — the probe fallback is not in this reflection at all"
    );
    assert!(
        near_walled * LEAK_MIRROR_RATIO < near_open,
        "the -X band's reflection must lose the probe the wall now hides: {near_walled:.2} \
         walled against {near_open:.2} open, which is not the {LEAK_MIRROR_RATIO}× drop a \
         probe on the far side of a wall costs — light is leaking through it into the mirror"
    );
    assert!(
        far_open + LEAK_MIRROR_MIN_GAIN < far_walled,
        "and the +X band's reflection must *gain* by at least {LEAK_MIRROR_MIN_GAIN} level(s), \
         because the same wall hides the black probe that was a quarter of its blend: \
         {far_walled:.2} walled against {far_open:.2} open — two bands moving the same way is \
         one thing dimming the room, not a visibility test"
    );
}

/// The least the wall face must measure in red once the divider is gone, in
/// levels of 255.
///
/// **The anti-vacuity half, and here it is a strong one**: nothing but the
/// updater lights this face — the sun is turned away from it, the fixture's sun
/// carries no ambient and its sky is off — so a gather that never ran leaves it
/// black rather than merely dimmer. Measured at **101.59 levels on radv and
/// 101.00 on lavapipe**, and at **0.00 on both with the dispatch removed**, so
/// this is set at well under half of what the fixture reaches and an order of
/// magnitude above what the failure it guards leaves behind.
const BOUNCE_MIN_LEVELS: f32 = 40.0;

/// How much redder, in red-to-blue, the wall face must read with the divider
/// gone than with it in place.
///
/// **A ratio of ratios, so nothing that changes the room's brightness can
/// satisfy it** — the same shape [`LEAK_RATIO`] carries, and for the same
/// reason. The walled arm is not neutral and is not meant to be: the `-X` probe
/// still gathers its own half of a room lit by a warm sun, which is what the
/// 1.97 below is. What the divider takes from it is the red panel across the
/// room.
///
/// Measured at **3.078 open against 1.966 walled on radv** and **3.061 against
/// 1.966 on lavapipe**, which is a little over 1.56× either way. With
/// `probe_chebyshev` forced to one the walled arm reads **3.465** — it gathers
/// the panel through the divider — against 3.206 open, so the sabotage lands at
/// 0.93× and misses this by the whole of the distance rather than by a margin.
const BOUNCE_REDDER: f32 = 1.25;

/// **The updater's claim on the device: a probe gathers the sunlit surfaces it
/// can see, and nothing through a wall.**
///
/// `crcbl::screenshot::probe_bounce_forward` is the fixture — the divider room
/// with a red panel against its `+X` wall, a low white sun from `-X`, and two
/// probes whose rows the reflective shadow map fills every frame. Drawn twice,
/// with the divider and without it, exactly as
/// [`a_probe_behind_a_wall_lights_nothing_through_it`] draws its authored rows.
///
/// **What is measured is the probe term alone.** The camera looks straight at
/// the `-X` wall's inner face, which is turned away from the sun and reaches no
/// ambient — the fixture's sun carries none and its sky is off — so every level
/// in the block is irradiance the updater put in a row.
///
/// **The two channels move in opposite directions**, which is what nothing
/// uniform can fake. Taking the divider away hands the `-X` probe the red panel
/// across the room and takes away the divider's own sunlit `-X` face, which was
/// white: so red rises, blue falls, and the face's red-to-blue opens up. A
/// gather that ignored `probe_chebyshev` reads the red panel in **both** arms
/// and flattens that ratio; a dispatch that never ran leaves both arms' rows at
/// zero, and this face — which has no other light on it — goes black and misses
/// the floor below.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_updater_gathers_what_a_probe_can_see_and_nothing_through_a_wall() {
    crcbl_core::log::init_logging();

    let frame = |wall: bool| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                crcbl::screenshot::probe_bounce_forward(device, queue, format, wall)
            })
            .unwrap_or_else(|why| panic!("a GPU backend opens for the probe updater scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        // **The second frame, not the first.** The rows this reads are written
        // by the frame that reads them, but the visibility capture and the
        // instance uploads land on the first one, and a fixture that measured
        // the frame those share would be measuring the build as much as the
        // updater.
        let _build = setup.draw_and_readback().expect("the frame renders");
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let walled = frame(true);
    let open = frame(false);
    // The frame's middle, which is the `-X` wall's inner face and nothing else:
    // `crcbl::screenshot::probe_bounce_forward` aims the camera straight at it,
    // so this measurement inverts no projection.
    let middle = (EXTENT.0 / 2, EXTENT.1 / 2);
    let band = |image: &Image, channel| block_channel(image, middle, PROBE_BAND, channel);
    let (red_walled, red_open) = (band(&walled, 0), band(&open, 0));
    let (blue_walled, blue_open) = (band(&walled, 2), band(&open, 2));
    let walled_redness = red_walled / blue_walled;
    let open_redness = red_open / blue_open;
    eprintln!(
        "crcbl render e2e: probe updater — wall face red {red_walled:.2} walled against \
         {red_open:.2} open, blue {blue_walled:.2} against {blue_open:.2}, red-to-blue \
         {walled_redness:.3} against {open_redness:.3}"
    );

    assert!(
        red_open >= BOUNCE_MIN_LEVELS,
        "with the divider gone the wall face must carry the red panel's bounce, and it \
         measures {red_open:.2} of the {BOUNCE_MIN_LEVELS} this fixture is built to reach — \
         nothing but the updater lights this face, so a face this dark is a row the gather \
         never wrote"
    );
    assert!(
        open_redness > walled_redness * BOUNCE_REDDER,
        "and the face must read {BOUNCE_REDDER}× redder with the divider gone: a red-to-blue \
         of {open_redness:.3} against {walled_redness:.3} walled ({red_walled:.2}/\
         {blue_walled:.2} against {red_open:.2}/{blue_open:.2}) — the probe beside this face \
         is gathering the red panel through the wall"
    );
}

/// The least the mirror arm's wall face must measure in red, in levels of 255.
///
/// **The anti-vacuity half.** Nothing but the updater lights this face — the sun
/// is turned away from it, the fixture's sun carries no ambient and its sky is
/// off — so a gather that never ran leaves both arms black and the comparison
/// below passes on two dark frames. Measured at **175.00 levels on radv and
/// 175.00 on lavapipe**; a frame that gathered the room's white walls and not
/// the red quad reads 65.00 on both, which is what the reversal sabotage leaves
/// the double-sided arm at. This sits between the two, so it separates "the
/// quad's bounce arrived" from "some light arrived" rather than from nothing at
/// all.
const DOUBLE_BOUNCE_MIN_LEVELS: f32 = 120.0;

/// The least red-to-blue the mirror arm's wall face must read.
///
/// **The second anti-vacuity half, and it is the one that makes the comparison
/// about the quad.** The room's own walls are white and sunlit, so a face that
/// gathered them and nothing else still measures tens of levels of red; the quad
/// is the only red surface in the room, and a ratio is what separates the two
/// without depending on how bright the room is. Measured at **5.210 on radv and
/// 5.269 on lavapipe**, against **1.935 and 1.957** for a face with no quad in
/// its rows — set between the two and clear of both.
const DOUBLE_BOUNCE_MIN_REDNESS: f32 = 3.0;

/// How far apart, in levels of 255, the two arms' channels may read.
///
/// **Measured at exactly 0.00 on both drivers**, and not by luck: the two arms
/// are the same square in the same place under the same sun, so once the
/// reversal has put the recorded normal the same way round the reflective shadow
/// map's texels are the same numbers and the gather sums them in the same order.
/// The sweep behind this figure moved the measured block ±5 pixels in both axes
/// — twenty-five positions — and every one of them read the two arms equal, with
/// the blocks themselves ranging over 33.00–34.00 levels of blue on radv and
/// 33.00–33.84 on lavapipe as the block slid across the wall's gradient.
///
/// The budget is not zero because the two arms wind their quad opposite ways,
/// and a rasteriser's fill rule may one day disagree about a map texel on the
/// silhouette. It is four levels against a sabotage that misses by **110** —
/// red 65.00 against 175.00 on both drivers with `rsmFragmentMain` writing
/// `vertex_normal` — so the margin is more than a factor of twenty-five.
const DOUBLE_BOUNCE_LEVELS: f32 = 4.0;

/// **`rsmFragmentMain`'s back-face reversal, as a picture.**
///
/// `crcbl::screenshot::double_bounce_forward` is the fixture: one red square
/// against the `+X` wall of the updater's room, standing either back to the sun
/// with `GpuMaterial::DOUBLE_SIDED` set or face to it as an ordinary
/// single-sided surface, and two probes the reflective shadow map fills every
/// frame. The camera reads the `-X` wall's inner face, which nothing but a probe
/// row lights.
///
/// **What it holds.** `mesh.slang`'s reflective shadow map stage records
/// `double_sided_normal(material, vertex_normal, front_facing)`, and
/// `probe_gather.slang`'s `gather_patch` drops a patch whose recorded normal
/// faces away from the probe before it weighs it at all. So a build that wrote
/// the unreversed normal records this quad facing into the wall, every probe
/// drops it, and the only red in the room never reaches the measured face —
/// while the mirror arm, whose quad faces the sun and needs no reversal, is
/// untouched. `crcbl_shaders::mesh::both_shaded_stages_reverse_a_double_sided_back_face`
/// holds the call as text; this is the frame it makes.
///
/// **The comparison is arm against arm and not against a number**, which is what
/// makes it a claim about the reversal rather than about a driver's arithmetic:
/// the two arms are the same square in the same place under the same sun, so
/// every term of the gather is the same number on both sides once the normal
/// agrees.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_double_sided_back_face_bounces_what_its_mirror_bounces() {
    crcbl_core::log::init_logging();

    let frame = |mirror: bool| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                crcbl::screenshot::double_bounce_forward(device, queue, format, mirror)
            })
            .unwrap_or_else(|why| {
                panic!("a GPU backend opens for the double-sided updater scene: {why}")
            });
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        // The second frame, on the updater test's terms exactly: the visibility
        // capture and the instance uploads land on the first one.
        let _build = setup.draw_and_readback().expect("the frame renders");
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let double = frame(false);
    let mirror = frame(true);
    // The frame's middle, which is the `-X` wall's inner face and nothing else:
    // `crcbl::screenshot::double_bounce_forward` aims the camera straight at it,
    // so this measurement inverts no projection.
    let middle = (EXTENT.0 / 2, EXTENT.1 / 2);
    let band = |image: &Image, channel| block_channel(image, middle, PROBE_BAND, channel);
    let (red_double, red_mirror) = (band(&double, 0), band(&mirror, 0));
    let (blue_double, blue_mirror) = (band(&double, 2), band(&mirror, 2));
    let mirror_redness = red_mirror / blue_mirror;
    let double_redness = red_double / blue_double;
    eprintln!(
        "crcbl render e2e: double-sided bounce — wall face red {red_double:.2} double-sided \
         against {red_mirror:.2} mirrored, blue {blue_double:.2} against {blue_mirror:.2}, \
         red-to-blue {double_redness:.3} against {mirror_redness:.3}"
    );

    assert!(
        red_mirror >= DOUBLE_BOUNCE_MIN_LEVELS,
        "the mirror arm's wall face must carry the quad's bounce, and it measures \
         {red_mirror:.2} of the {DOUBLE_BOUNCE_MIN_LEVELS} this fixture is built to reach — \
         nothing but the updater lights this face, so a face this dark is a row the gather \
         never wrote and the comparison below would pass on two dark frames"
    );
    assert!(
        mirror_redness >= DOUBLE_BOUNCE_MIN_REDNESS,
        "and it must read {DOUBLE_BOUNCE_MIN_REDNESS} red-to-blue, not {mirror_redness:.3} — \
         the room's own walls are white, so a face this neutral gathered them and not the \
         only red surface in the room"
    );
    for (channel, back, front) in [
        ("red", red_double, red_mirror),
        ("blue", blue_double, blue_mirror),
    ] {
        assert!(
            (back - front).abs() <= DOUBLE_BOUNCE_LEVELS,
            "the double-sided quad's back face must bounce what its mirror's front face \
             bounces: {channel} reads {back:.2} against {front:.2}, which is past the \
             {DOUBLE_BOUNCE_LEVELS} levels this fixture allows — the reflective shadow map \
             recorded the quad facing away from the probes that can see it"
        );
    }
}

/// How far along `x` the clipmap profile is read, in world units.
///
/// Level 0's boundary is one [`crcbl::screenshot::probe_clipmap_grid`] spacing
/// from the centre and its band opens a quarter of that inside, so a sweep this
/// long carries the flat interior, the whole band and a stretch of pure level 1
/// past it. It stops well short of the `+X` wall: what is left between them is
/// more than `crcbl_render::ForwardRenderer`'s occlusion radius, so the
/// occlusion over every pixel read here is one rather than merely near it —
/// the same condition [`PROBE_BAND_AT`] is chosen under.
const CLIPMAP_SWEEP_TO: f32 = 1.1;

/// The half-height of the column each sample of the profile averages, in
/// pixels.
///
/// The field is a function of `x` alone, so averaging *down* the frame costs no
/// gradient at all and takes the 8-bit rounding out of a per-pixel difference —
/// which is the quantity this profile is measured in. **One column wide**, and
/// that is not an oversight: a sample two columns wide would share a column
/// with the sample beside it and halve the very step this measures. Narrow
/// enough on `z` to stay in the floor's flat middle, far from both `±Z` walls.
const CLIPMAP_COLUMN: u32 = 5;

/// How much steeper than an even ramp one step of the profile may be, in linear
/// light.
///
/// **The number the band blend is held to.** Level 0's band is
/// `crcbl_shaders::probe::LEVEL_BAND` of its half-extent, which this fixture
/// puts about fifteen pixels of the profile inside; the share therefore moves a
/// fifteenth per pixel and — *in linear light* — so does the value, while a
/// level **switch** moves all of it in one step. The measurement is taken in
/// linear light rather than in the frame's levels for exactly that reason: the
/// sRGB curve is three times steeper near black than a straight line is, so a
/// perfectly even blend still shows a threefold step in levels and the ceiling
/// would have to be loosened to a number that no longer separates the two
/// cases. The run that landed this measures a worst step of **1.07 times** the
/// even ramp on both radv and lavapipe, and a level switch — the whole 0.82 of
/// travel in one sample against a ramp of 0.054 — misses this ceiling by more
/// than a factor of seven.
const CLIPMAP_STEP_RAMPS: f32 = 2.0;

/// The least the profile must travel end to end, in linear light.
///
/// The anti-vacuity half, and it is what makes the step assertion above a check
/// rather than a formality: a frame that read one level the whole way is flat,
/// takes no step anywhere, and would satisfy any ceiling. The two levels are a
/// red and a blue constant environment of
/// `crcbl::screenshot::probe_clipmap_grid`'s radiance, so each channel travels
/// the whole way from that environment's reflected radiance to nothing — which
/// is `π · radiance · albedo`, and this is well under it.
const CLIPMAP_MIN_TRAVEL: f32 = 0.4;

/// How far the profile may sit from what
/// [`crcbl_shaders::probe::irradiance_at`](crcbl::shaders::probe::irradiance_at)
/// predicts for it, in levels of 255.
///
/// [`PROBE_MIRROR_LEVELS`]' forward model exactly — the same floor, the same
/// camera, the same sun with its direct and ambient terms at zero, the same
/// reflection refusal — so the same list of exactly-zero and exactly-one steps
/// applies and what is left to cover is 8-bit rounding, the sRGB encode's
/// precision and half a pixel of disagreement about where a fragment centre is.
///
/// **It is the check on the level pick itself.** The mirror decides which level
/// a point reads and in what share, so a shader that picked a different level,
/// or ramped over a different band, disagrees by tens of levels across the
/// blend rather than by a fraction of one. Measured over the whole profile at
/// **0.66 levels at worst on radv** and **0.67 on lavapipe**; the budget is a
/// little wider than `PROBE_MIRROR_LEVELS`' because this profile is read one
/// column at a time where the field has a steep gradient, so half a pixel of
/// disagreement about a fragment's centre is worth more of a level here and
/// there is no block average to take the 8-bit rounding out along `x`.
const CLIPMAP_MIRROR_LEVELS: f32 = 1.5;

/// **The clipmap's claim, on the device: a fragment crossing a level boundary
/// fades rather than steps, and it fades the way the host says it does.**
///
/// The irradiance probes' layered density.
/// `crcbl::screenshot::probe_clipmap_forward` is the fixture: one room, one
/// flat floor, and a volume of two levels whose rows are a red constant
/// environment and a blue one. Every row of a level is identical, so the
/// trilinear gather inside a level is flat and the **only** thing that can move
/// a pixel along the floor is which level it read and in what share.
///
/// Two things are measured over one profile across the boundary:
///
/// * **It does not step.** The largest difference between neighbouring samples,
///   in linear light, is held under [`CLIPMAP_STEP_RAMPS`] times what an even
///   ramp across the band would take — a level *change* puts the whole travel
///   into one sample and misses it by a factor of five.
/// * **It is the profile the host predicts.** Every sample is compared against
///   `crcbl_shaders::probe::irradiance_at` over the rows the device was given,
///   which is what holds `mesh.slang`'s level pick and band to the mirror
///   rather than merely to smoothness — a shader that faded over the wrong
///   width, or into the wrong level, is smooth and wrong.
///
/// The two together fail in both directions: a flat frame misses
/// [`CLIPMAP_MIN_TRAVEL`], a switching one misses the step ceiling, and one
/// that fades over its own band misses the mirror.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_fragment_crossing_a_clipmap_level_fades_into_it() {
    crcbl_core::log::init_logging();

    let setup = OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, |device, queue, format| {
        crcbl::screenshot::probe_clipmap_forward(device, queue, format).map(scene_referred)
    })
    .unwrap_or_else(|why| panic!("a GPU backend opens for the probe clipmap scene: {why}"));
    let mut setup = Offscreen::guard(SUITE, setup);
    let format = setup.format();
    let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
    setup.finish();
    let image =
        Image::from_readback(width, height, &pixels, channel_order(format)).expect("one image");

    // The profile: every column of the frame from the room's centre out to
    // `CLIPMAP_SWEEP_TO`, each averaged down a short strip of the floor.
    let grid = crcbl::screenshot::probe_clipmap_grid();
    let albedo = probe_floor_albedo();
    let centre = probe_pixel(0.0, 0.0);
    let outer = probe_pixel(CLIPMAP_SWEEP_TO, 0.0);
    assert!(
        outer.0 < centre.0,
        "world +X must be the frame's left, which is what `probe_pixel` says"
    );
    let rows =
        || centre.1.saturating_sub(CLIPMAP_COLUMN)..(centre.1 + CLIPMAP_COLUMN).min(EXTENT.1);

    let mut measured: Vec<[f32; 3]> = Vec::new();
    let mut predicted: Vec<[f32; 3]> = Vec::new();
    for column in outer.0..=centre.0 {
        let mut got = [0.0f32; 3];
        let mut want = [0.0f32; 3];
        let mut count = 0u32;
        for y in rows() {
            let pixel = image.pixel(column, y).expect("inside the frame");
            // The same pixels, through `predicted_block_channel`'s forward
            // model — evaluated per pixel because the field has a gradient
            // across the strip and the sRGB encode is not linear, so the mean
            // of the encodes is not the encode of the mean.
            let irradiance = crcbl::shaders::probe::irradiance_at(
                &grid.volume,
                &grid.probes,
                // Every probe of every level stands in open air inside the room
                // — which is what `probe_clipmap_grid`'s spacing is chosen for
                // — so the capture this fixture runs must leave every corner
                // its whole weight, and this comparison is what says so.
                &crcbl::shaders::probe_visibility::ProbeVisibility::NONE,
                probe_world(column, y),
                [0.0, 1.0, 0.0],
            );
            for channel in 0..3 {
                got[channel] += f32::from(pixel[channel]);
                want[channel] +=
                    srgb_encode((albedo[channel] * irradiance[channel]).min(1.0)) * 255.0;
            }
            count += 1;
        }
        assert!(count > 0, "an empty column measures nothing");
        measured.push(got.map(|sum| sum / count as f32));
        predicted.push(want.map(|sum| sum / count as f32));
    }
    assert!(
        measured.len() > 2,
        "a profile of {} sample(s) has no neighbouring pair to compare",
        measured.len()
    );

    let apart = |a: [f32; 3], b: [f32; 3]| {
        (0..3).fold(0.0f32, |worst, channel| {
            worst.max((a[channel] - b[channel]).abs())
        })
    };
    // The travel and the step in linear light, where a blend is even; the
    // mirror comparison stays in the frame's own levels, which is the unit
    // `PROBE_MIRROR_LEVELS` is written in.
    let linear: Vec<[f32; 3]> = measured
        .iter()
        .map(|sample| sample.map(|level| srgb_decode(level / 255.0)))
        .collect();
    let travel = apart(linear[0], linear[linear.len() - 1]);
    let step = linear
        .windows(2)
        .fold(0.0f32, |worst, pair| worst.max(apart(pair[0], pair[1])));
    let miss = measured
        .iter()
        .zip(&predicted)
        .fold(0.0f32, |worst, (got, want)| worst.max(apart(*got, *want)));

    // What an even ramp across the band would take per sample, which is the
    // unit the step is judged in. The band is `LEVEL_BAND` of level 0's
    // half-extent, read out of the volume rather than written down again.
    let half_extent = 0.5 * (grid.volume.counts[0] - 1) as f32 * grid.volume.level_spacing(0)[0];
    let band_samples = crcbl::shaders::probe::LEVEL_BAND * half_extent * PROBE_PIXELS_PER_UNIT;
    let ramp = travel / band_samples;
    eprintln!(
        "crcbl render e2e: probe clipmap — {} samples travel {travel:.4} in linear light, \
         the worst step is {step:.4} against a {ramp:.4} ramp, and the mirror misses by \
         {miss:.2} level(s)",
        measured.len()
    );

    assert!(
        travel >= CLIPMAP_MIN_TRAVEL,
        "the profile must cross from one level to the other: it travelled {travel:.4} of \
         the {CLIPMAP_MIN_TRAVEL} this fixture is built to, which is a frame that read one \
         level the whole way"
    );
    assert!(
        step <= CLIPMAP_STEP_RAMPS * ramp,
        "one sample of the profile moved {step:.4}, past the {:.4} that is \
         {CLIPMAP_STEP_RAMPS} times an even ramp across the band — the read changed level \
         rather than fading into it",
        CLIPMAP_STEP_RAMPS * ramp
    );
    assert!(
        miss <= CLIPMAP_MIRROR_LEVELS,
        "the frame and `crcbl_shaders::probe::irradiance_at` disagree by {miss:.2} \
         level(s), past the {CLIPMAP_MIRROR_LEVELS} this comparison allows — the shader \
         picks a level, or fades into it, differently from the host that decides both"
    );
}

/// The whole-probe steps `a_scrolled_volume_reads_the_rows_the_mirror_does`
/// sweeps the level through.
///
/// **Every residue of [`crcbl::screenshot::SCROLL_COUNT`] exactly once**, from
/// inputs that are negative, zero and past a whole level in turn — so what the
/// sweep covers is the wrap itself and not one convenient offset of it. A
/// shader that dropped the wrap draws the authored order at every one of them
/// except the offset of zero.
const SCROLL_STEPS: [i32; 4] = [-1, 0, 1, 2];

/// Where along the floor that sweep is measured, in world units on `x`.
///
/// Spread across the level rather than gathered at its centre, and each of them
/// clear of the room's `±X` walls by more than
/// `crcbl_render::ForwardRenderer`'s occlusion radius — the same clearance
/// [`PROBE_BAND_AT`] is chosen under, so the forward model
/// [`predicted_block_channel`] applies is the one this measures.
const SCROLL_BANDS: [f32; 5] = [-1.2, -0.6, 0.0, 0.6, 1.2];

/// How far a scrolled band may sit from the Rust mirror's prediction, in levels
/// of 255.
///
/// [`PROBE_MIRROR_LEVELS`]' forward model exactly — the same room, camera, sun
/// and reflection refusal — so what is left to cover is 8-bit rounding, the
/// sRGB encode's precision and half a pixel of disagreement about where a
/// fragment centre is. **Measured rather than chosen**: over the four offsets
/// and five bands of this sweep the run of 2026-09-05 reads a worst miss of
/// 0.30 levels on radv and 0.40 on lavapipe, and this is set with room over
/// both and far under the level at which a misread row would show — the rows
/// differ from one another by tens of levels, which is what makes a wrap that
/// is off by one a miss of that size rather than of this one.
const SCROLL_MIRROR_LEVELS: f32 = 2.0;

/// **A scrolled level reads the rows the host says it does, at every offset of
/// the wrap.**
///
/// The irradiance probes' toroidal addressing on the device.
/// `crcbl_shaders::probe::ProbeVolume::row` and `mesh.slang`'s `probe_row` are
/// two spellings of one rule — add the level's scroll offset to the cell and
/// bring it back inside the counts — and nothing about a compile, a golden or
/// any other test in this suite says they agree: an unscrolled volume has an
/// offset of zero and the wrap is the identity, which is every scene this engine
/// ships.
///
/// So the fixture's four rows hold four *different* constant environments and
/// the level is swept through every offset it has. At each of them the floor is
/// measured at five places and compared against
/// `crcbl_shaders::probe::irradiance_at` over the same header — absolutely
/// rather than in proportion, on
/// [`the_shader_and_the_rust_mirror_agree_about_the_irradiance`]'s terms.
///
/// **The failure names the offset and the band**, because that is the thing a
/// wrap gets wrong: a shader that dropped the modulo agrees at the offset of
/// zero and disagrees at every other, and one that is off by one disagrees at
/// the band nearest the level's far face.
///
/// # How it was shown to fail
///
/// By deleting the compare from `mesh.slang`'s `probe_wrap` — `return at;` —
/// regenerating the artifacts and running this on radv, which reported
///
/// > at a step of -1 the band at x = -1.2 measures 230.00 on green and the Rust
/// > mirror of `probe_irradiance` predicts 166.08, a miss of 63.92 level(s)
/// > against a budget of 2 — the shader wraps a scrolled cell onto a different
/// > row than `ProbeVolume::row` does
///
/// and by weakening it to `at > count`, the off-by-one that leaves one cell of
/// every axis reading its neighbour's row, which reported the same band and the
/// same miss. Both were restored and the artifacts regenerated.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_scrolled_volume_reads_the_rows_the_mirror_does() {
    crcbl_core::log::init_logging();

    let mut worst = 0.0f32;
    let mut worst_at = (0, 0.0f32);
    for steps in SCROLL_STEPS {
        let setup = OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, |device, queue, format| {
            crcbl::screenshot::probe_scroll_forward(device, queue, format, steps)
                .map(scene_referred)
        })
        .unwrap_or_else(|why| panic!("a GPU backend opens for the probe scroll scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        let image =
            Image::from_readback(width, height, &pixels, channel_order(format)).expect("one image");

        let grid = crcbl::screenshot::probe_scroll_grid(steps);
        assert_eq!(
            grid.volume.level_offset(0)[0],
            steps.rem_euclid(crcbl::screenshot::SCROLL_COUNT as i32) as u32,
            "the fixture must carry the offset this sweep is about"
        );
        for x in SCROLL_BANDS {
            let at = probe_pixel(x, 0.0);
            for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
                let measured = block_channel(&image, at, PROBE_BAND, channel);
                let predicted = predicted_block_channel(&grid, at, PROBE_BAND, channel);
                let miss = (measured - predicted).abs();
                if miss > worst {
                    worst = miss;
                    worst_at = (steps, x);
                }
                assert!(
                    miss <= SCROLL_MIRROR_LEVELS,
                    "at a step of {steps} the band at x = {x} measures {measured:.2} on {name} \
                     and the Rust mirror of `probe_irradiance` predicts {predicted:.2}, a miss of \
                     {miss:.2} level(s) against a budget of {SCROLL_MIRROR_LEVELS} — the shader \
                     wraps a scrolled cell onto a different row than `ProbeVolume::row` does"
                );
            }
        }
    }
    // Anti-vacuity: the offsets really do draw different frames, so the
    // agreement above is not four readings of one picture. The rows differ from
    // one another by tens of levels and the mirror tracks the device through
    // every one of them.
    let spread = {
        let flat = crcbl::screenshot::probe_scroll_grid(0);
        let rolled = crcbl::screenshot::probe_scroll_grid(1);
        let mut apart = 0.0f32;
        for x in SCROLL_BANDS {
            let at = probe_pixel(x, 0.0);
            for channel in 0..3 {
                let a = predicted_block_channel(&flat, at, PROBE_BAND, channel);
                let b = predicted_block_channel(&rolled, at, PROBE_BAND, channel);
                apart = apart.max((a - b).abs());
            }
        }
        apart
    };
    assert!(
        spread > 10.0 * SCROLL_MIRROR_LEVELS,
        "one step of this fixture's level moves a band by {spread:.2} level(s), which is not \
         enough for the agreement above to be about the wrap at all"
    );
    eprintln!(
        "crcbl render e2e: probe scroll — the shader and the Rust mirror agree to {worst:.2} \
         level(s) at worst, at a step of {} and x = {}, over {} offsets × {} bands × 3 channels, \
         where one step moves a band by {spread:.2}",
        worst_at.0,
        worst_at.1,
        SCROLL_STEPS.len(),
        SCROLL_BANDS.len()
    );
}

/// How many pixels of the frame one world unit of
/// [`crcbl::screenshot::probe_slab_forward`]'s floor is.
///
/// [`PROBE_PIXELS_PER_UNIT`]'s arithmetic against that fixture's own higher
/// camera, read from the constant rather than written out again.
const SLAB_PIXELS_PER_UNIT: f32 =
    (EXTENT.1 as f32 / 2.0) / (crcbl::screenshot::SLAB_CAMERA_UP * 0.577_350_3);

/// Where a point on that fixture's floor lands in the frame — [`probe_pixel`]'s
/// mapping at [`SLAB_PIXELS_PER_UNIT`].
fn slab_pixel(x: f32, z: f32) -> (u32, u32) {
    let column = EXTENT.0 as f32 / 2.0 - x * SLAB_PIXELS_PER_UNIT;
    let row = EXTENT.1 as f32 / 2.0 - z * SLAB_PIXELS_PER_UNIT;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "every band below is inside the frame, which the block reader asserts"
    )]
    (column as u32, row as u32)
}

/// Where the `+X` band of the slab fixture is measured, in world units.
///
/// Past the divider by more than `crcbl_render::ForwardRenderer`'s occlusion
/// radius, so the ambient-occlusion pass is not what darkens it — and inside the
/// cell the arrived probe is a corner of, so most of its blend is that probe's.
const SLAB_BAND_AT: f32 = 0.6;

/// The most red the `+X` band may carry once the arrived probe's map has been
/// re-captured, in levels of 255.
///
/// The arrived probe is the only red in the room and the divider stands between
/// it and this band, so the honest answer is zero and what this covers is 8-bit
/// rounding and the floor `crcbl_shaders::probe_visibility::OCCLUDED_WEIGHT`
/// leaves. **Measured**: the run of 2026-09-05 reads 1.00 levels on radv and
/// 1.00 on lavapipe with the recapture, against 199.50 with the recapture made
/// a no-op — so this sits four levels over what the fixture measures and two
/// hundred under what a missing recapture reads.
const SLAB_LEAK_LEVELS: f32 = 8.0;

/// The least red the band under the arrived probe must carry, in levels of 255.
///
/// The anti-vacuity half: without it a frame with no red anywhere satisfies the
/// leak bound perfectly. **Measured**: the same run reads 234.00 on radv and
/// 234.00 on lavapipe, and this is a floor well under that and far over
/// [`SLAB_LEAK_LEVELS`].
const SLAB_MIN_LEVELS: f32 = 60.0;

/// Where the band over the probe that **stayed** is read, in world units on `x`.
///
/// Just inside that probe rather than over it, and the level's own edges are
/// what decide the difference: the retained probe is the level's *near* corner
/// before the step and its *far* corner after, so the floor beyond it reads the
/// other probe on one side of the step and clamps on the other. Inside it both
/// arms take their whole blend from the retained row — before the step by
/// clamping onto it, after the step because the only other corner is the
/// arrived probe with the divider in the way — which is the comparison this
/// band is for.
const SLAB_KEPT_AT: f32 = 2.4;

/// How far the band over the probe that **stayed** may move across the step, in
/// levels of 255.
///
/// It should not move at all: that probe stands at the same world position
/// before and after, in the same row, with the same map, and the band over it
/// takes its whole blend from that one corner either way — which is the claim
/// that makes a scroll a slab rather than a level. **Measured**: the run of
/// 2026-09-05 reads a worst channel move of 0.00 levels on radv and 0.00 on
/// lavapipe, the recapture sabotage included. Two is `crcbl_golden::Tolerance::RASTERISER`'s allowance, which is
/// the least this may be without asserting bit-equality across a re-capture.
const SLAB_KEPT_LEVELS: f32 = 2.0;

/// **The slab a scroll exposes is re-captured, and the probes it did not expose
/// are left where they were.**
///
/// The irradiance probes' recapture on the device. The fixture
/// captures two probes on the `+X` side of a divider and then takes one whole
/// probe step back, which stands the red probe a quarter unit from the divider's
/// far face and leaves the green one exactly where it was.
///
/// Three readings, and no two of them can be satisfied by the same mistake:
///
/// * The floor **under** the arrived probe carries its red, which says the step
///   happened and that row's map is one the fragment can be lit through.
/// * The band **past the divider** carries none of that red, which says the map
///   was taken again where the probe now stands. The map it held until then was
///   captured three units further out with nothing in the way, and reports open
///   space in exactly this direction — so a scroll that did not re-capture
///   lights this band through a wall.
/// * The band over the probe that **stayed** reads the same as it did before the
///   step, which says the step moved one slab rather than the level.
///
/// # How it was shown to fail
///
/// By making `crcbl_render::probe_capture::recapture` return `Ok(())` before it
/// records anything — the scroll without its slab — and running this on radv,
/// which reported
///
/// > the band past the divider carries 199.50 level(s) of the arrived probe's
/// > red, past the 8 this allows — the row the step exposed is holding the map
/// > it was captured with three units further out, which sees no wall in this
/// > direction
///
/// with the other two readings still green, since the arrived probe lights the
/// floor beneath it either way and the probe that stayed was never touched.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_scroll_recaptures_the_slab_it_exposed_and_nothing_else() {
    crcbl_core::log::init_logging();

    // What the step is about, asserted on the host first: one row exposed out of
    // two, and the other standing where it stood. A fixture whose follow moved
    // the level whole would satisfy every reading below for the wrong reason.
    let volume = crcbl::screenshot::probe_slab_grid().volume;
    let mut moved = volume;
    let exposed = moved.follow(crcbl::screenshot::slab_follow_point());
    assert_eq!(
        exposed,
        vec![1],
        "the fixture's step must expose row 1 alone, which is the red probe"
    );
    assert_eq!(
        moved.position(0, [1, 0, 0]),
        volume.position(0, [0, 0, 0]),
        "the probe that stayed must stand where it stood"
    );
    assert_eq!(moved.row(0, [1, 0, 0]), volume.row(0, [0, 0, 0]));

    let draw = |follow: bool| {
        let setup = OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, |device, queue, format| {
            crcbl::screenshot::probe_slab_forward(device, queue, format, follow).map(scene_referred)
        })
        .unwrap_or_else(|why| panic!("a GPU backend opens for the probe slab scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format)).expect("one image")
    };
    let before = draw(false);
    let after = draw(true);

    let arrived = slab_pixel(crcbl::screenshot::SLAB_ARRIVED_AT, 0.0);
    let across = slab_pixel(SLAB_BAND_AT, 0.0);
    let stayed = slab_pixel(SLAB_KEPT_AT, 0.0);

    let lit = block_channel(&after, arrived, PROBE_BAND, 0);
    let leaked = block_channel(&after, across, PROBE_BAND, 0);
    let kept = (0..3).fold(0.0f32, |worst, channel| {
        worst.max(
            (block_channel(&after, stayed, PROBE_BAND, channel)
                - block_channel(&before, stayed, PROBE_BAND, channel))
            .abs(),
        )
    });
    eprintln!(
        "crcbl render e2e: probe slab — the floor under the arrived probe carries {lit:.2} \
         level(s) of its red, the band past the divider carries {leaked:.2}, and the band over \
         the probe that stayed moved {kept:.2}"
    );

    assert!(
        lit >= SLAB_MIN_LEVELS,
        "the floor under the arrived probe carries {lit:.2} level(s) of red, under the \
         {SLAB_MIN_LEVELS} this fixture is built to reach — the step did not happen, or the row \
         it exposed was captured somewhere it cannot light this floor from"
    );
    assert!(
        leaked <= SLAB_LEAK_LEVELS,
        "the band past the divider carries {leaked:.2} level(s) of the arrived probe's red, past \
         the {SLAB_LEAK_LEVELS} this allows — the row the step exposed is holding the map it was \
         captured with three units further out, which sees no wall in this direction"
    );
    assert!(
        kept <= SLAB_KEPT_LEVELS,
        "the band over the probe that stayed moved {kept:.2} level(s) across the step, past the \
         {SLAB_KEPT_LEVELS} this allows — a scroll re-captured or re-addressed a probe it was \
         supposed to leave alone"
    );
}

/// How far the sealed band may sit from the plain trilinear read, in levels of
/// 255.
///
/// [`PROBE_MIRROR_LEVELS`]' forward model exactly — the same floor, the same
/// camera, the same sun with its direct and ambient terms at zero, the same
/// reflection refusal, and a band chosen under the same clearance from every
/// surface — so the same list of exactly-zero and exactly-one steps applies and
/// what is left to cover is 8-bit rounding, the sRGB encode's precision and half
/// a pixel of disagreement about where a fragment centre is.
///
/// Measured over all three channels at **0.20 levels at worst on radv and 0.20
/// on lavapipe**, and set at [`PROBE_MIRROR_LEVELS`]' own budget — a band this
/// far from every surface, read as a block average, is the same measurement that
/// constant was set under.
const SEALED_MIRROR_LEVELS: f32 = 1.0;

/// The least the half-sealed band must carry over the plain trilinear read, in
/// levels of 255.
///
/// **The claim that the vaults occlude anything at all**, which is the one thing
/// the sealed arm cannot say on its own: a cell whose every corner is weighed out
/// draws the same picture as a cell whose every corner is whole, so without this
/// a fixture whose vaults leaked would satisfy the comparison below by agreeing
/// with the mirror for the wrong reason. With only the black `-X` probe sealed
/// its three quarters of the blend are weighed out and the band jumps to nearly
/// the whole of the lit probe.
///
/// The run that landed this reads **103.90 levels of gain at worst over the
/// three channels on radv and 103.90 on lavapipe** — 224.00 against a plain
/// blend of 120.10 on blue, the narrowest of them. Set at well under half of
/// that, and far over the two levels `crcbl_golden::Tolerance::RASTERISER`
/// allows two frames of one scene to differ by.
const SEALED_UNSEALED_GAIN: f32 = 40.0;

/// The least the sealed band must measure, in levels of 255.
///
/// The anti-vacuity half, and here it is also the finiteness claim: the case
/// this fixture puts on a device is the one where the gather's divisor would be
/// a sum of zeroes without `PROBE_OCCLUDED_WEIGHT`, and a fragment that divided
/// by nothing reaches the swapchain as a hole rather than as a floor.
///
/// Measured at **119.90 levels at worst over the three channels on radv and
/// 119.90 on lavapipe**; set at half of that.
const SEALED_MIN_LEVELS: f32 = 60.0;

/// **The floor under the gather's divisor, on the device: a cell hidden on every
/// side keeps the light it had rather than becoming a hole.**
///
/// `mesh.slang`'s `probe_irradiance` divides its weighted sum of eight corners
/// by the sum of their weights, and `crcbl_shaders::probe_visibility`'s
/// `OCCLUDED_WEIGHT` is the floor under each of those weights. No other probe
/// test here reaches the case it exists for — [`Scene::Probes`] hides none of a
/// band's corners and the divider fixtures hide some — and it is the only
/// arrangement in which that floor is what decides the pixel: until this test
/// existed nothing in the tree put a shaded point where every corner was
/// occluded, so the constant could be deleted with every golden and every
/// assertion still green.
///
/// `crcbl::screenshot::probe_sealed_forward` is the fixture: two probes, the
/// `-X` one black and the `+X` one a constant environment, with a closed vault
/// of its own around each. One arm seals both probes and one seals only the
/// black one, and the pair is what makes this a measurement:
///
/// * **Seal only the black probe** and its three quarters of the blend are
///   weighed out, so the band must carry nearly the whole of the lit probe —
///   [`SEALED_UNSEALED_GAIN`] over the quarter the plain blend would give it.
///   That is the proof the vaults occlude anything at all.
/// * **Seal both** and every corner is at the floor, which divides straight back
///   out: the band must be the plain trilinear read to within
///   [`SEALED_MIRROR_LEVELS`], evaluated by
///   `crcbl_shaders::probe::irradiance_at` over the rows the device was given.
///
/// **The mirror comparison is the one the floor holds up.** Delete the floor
/// from `probe_weight` in `mesh.slang` and the sealed arm's two corners keep raw
/// Chebyshev bounds instead — bounds that differ between a probe in a tight vault
/// and one in a roomy vault by orders of magnitude, which is what
/// `crcbl::screenshot`'s two vault half-widths are sized for — so the weighted
/// mean stops being the plain one and this band moves by tens of levels.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_probe_cell_sealed_on_every_side_keeps_the_plain_blend() {
    crcbl_core::log::init_logging();

    let frame = |both: bool| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                crcbl::screenshot::probe_sealed_forward(device, queue, format, both)
                    .map(scene_referred)
            })
            .unwrap_or_else(|why| panic!("a GPU backend opens for the sealed probe scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let sealed = frame(true);
    let half = frame(false);
    // **Every corner occluded, which is why the plain blend is the prediction
    // here.** `ProbeVisibility::NONE` gives every corner its whole weight and
    // `OCCLUDED_WEIGHT` gives every corner the same share of one; both are a
    // weighted mean whose weights are equal, so both are the unweighted
    // trilinear blend. That equality is the property this test is about, and it
    // is what makes a mirror that knows nothing about the vaults the right
    // thing to compare the sealed arm against.
    let grid = crcbl::screenshot::probe_sealed_grid();
    let at = probe_pixel(
        crcbl::screenshot::SEALED_BAND_X,
        crcbl::screenshot::SEALED_BAND_Z,
    );
    let mut worst = 0.0f32;
    for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
        let predicted = predicted_block_channel(&grid, at, PROBE_BAND, channel);
        let measured = block_channel(&sealed, at, PROBE_BAND, channel);
        let unsealed = block_channel(&half, at, PROBE_BAND, channel);
        let miss = (measured - predicted).abs();
        worst = worst.max(miss);
        eprintln!(
            "crcbl render e2e: sealed cell — {name} band {measured:.2} sealed against \
             {unsealed:.2} with only the black probe sealed, and a plain blend of \
             {predicted:.2}"
        );

        assert!(
            measured >= SEALED_MIN_LEVELS,
            "the sealed band's {name} channel measures {measured:.2} of the \
             {SEALED_MIN_LEVELS} this fixture is built to reach — a cell hidden on every \
             side has become a hole in the floor rather than keeping the light it had"
        );
        assert!(
            unsealed >= predicted + SEALED_UNSEALED_GAIN,
            "with only the black probe sealed the {name} band must lose that probe's three \
             quarters of the blend and carry nearly the whole of the lit one: it measures \
             {unsealed:.2} against a plain blend of {predicted:.2}, which is not the \
             {SEALED_UNSEALED_GAIN} level(s) of gain a weighed-out corner costs — these \
             vaults are not occluding anything, and the comparison below would then agree \
             with the mirror for the wrong reason"
        );
        assert!(
            miss <= SEALED_MIRROR_LEVELS,
            "the sealed band's {name} channel measures {measured:.2} and the plain trilinear \
             blend of the same rows is {predicted:.2}, a miss of {miss:.2} level(s) against a \
             budget of {SEALED_MIRROR_LEVELS} — a cell whose every corner is at \
             `crcbl_shaders::probe_visibility::OCCLUDED_WEIGHT` must divide that constant \
             straight back out, so a band that moved is a gather weighing its corners by \
             something the floor no longer holds equal"
        );
    }
    eprintln!(
        "crcbl render e2e: sealed cell — the sealed band and the plain blend agree to \
         {worst:.2} level(s) at worst over all three channels"
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_probes_scene_lights_its_room_and_matches_its_golden() {
    draw_scene_and_match_its_golden_measuring(
        Scene::Probes,
        "probes",
        EXTENT,
        MIN_COLORS_PROBES,
        the_probe_grid_lights_each_end_of_the_room_in_its_own_colour,
        ClaimFrame::ASecondOneUnderTheClamp,
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_probes_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path_measuring(
        Scene::Probes,
        "probes",
        MIN_COLORS_PROBES,
        the_probe_grid_lights_each_end_of_the_room_in_its_own_colour,
        ClaimFrame::ASecondOneUnderTheClamp,
    );
}

/// [`Scene::Probes`]' claim: **the two ends of one flat floor carry opposite
/// colours, and the frame is the irradiance the Rust mirror computes.**
///
/// **The golden cannot make either claim.** A probe volume that evaluated to its
/// constant band alone draws a flat lit floor, which is a perfectly plausible
/// picture of a room under an even sky and would be blessed without comment; so
/// would a volume whose linear band was zero, and so would a flat ambient with no
/// probes in it at all. Every one of those is a *uniform* change, and the first
/// claim here is a ratio between two bands of one frame, which no uniform change
/// can move.
///
/// Two bands, both on the floor, both [`PROBE_BAND_AT`] from the frame's centre:
///
/// * `-X`, nearest the probe whose red source is overhead. It must be
///   unmistakably the redder of the two.
/// * `+X`, nearest the probe whose blue source is overhead. It must be
///   unmistakably the bluer.
///
/// **The two ratios run in opposite directions, and that is what nothing else can
/// fake.** Anything that brightens or darkens one side of the frame — a vignette,
/// a light nobody meant to leave on, an occlusion field that is not symmetric —
/// moves red and blue *together* and satisfies neither ratio. Only a field whose
/// linear band changes sign across the room moves them apart.
///
/// Then the second claim: [`the_shader_and_the_rust_mirror_agree_about_the_irradiance`],
/// which is what closes the gap the probe row first left open.
///
/// [`the_shader_and_the_rust_mirror_agree_about_the_irradiance`]: fn@the_shader_and_the_rust_mirror_agree_about_the_irradiance
fn the_probe_grid_lights_each_end_of_the_room_in_its_own_colour(image: &Image) {
    let band =
        |x: f32, channel: usize| block_channel(image, probe_pixel(x, 0.0), PROBE_BAND, channel);
    let red = (band(-PROBE_BAND_AT, 0), band(PROBE_BAND_AT, 0));
    let blue = (band(-PROBE_BAND_AT, 2), band(PROBE_BAND_AT, 2));
    eprintln!(
        "crcbl render e2e: probes — red {:.1} at -X against {:.1} at +X; \
         blue {:.1} against {:.1}",
        red.0, red.1, blue.0, blue.1
    );
    assert!(
        red.1 * PROBE_RATIO < red.0,
        "the -X end of the floor must carry unmistakably more red than the +X end, at the same \
         distance from the eye, on the same surface, under the same albedo and with no direct \
         light on either: {:.1} against {:.1} — the probes' linear band is not in this frame",
        red.0,
        red.1
    );
    assert!(
        blue.0 * PROBE_RATIO < blue.1,
        "and the +X end must carry unmistakably more blue than the -X end: {:.1} against {:.1} \
         — a frame that leads in red *and* in blue at the same end is one thing brightening a \
         side of the room, not two probes disagreeing about where the light comes from",
        blue.1,
        blue.0
    );
    for (side, sign) in [("-X", -1.0), ("+X", 1.0)] {
        for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
            let outer = band(sign * PROBE_BAND_AT, channel);
            let inner = band(sign * PROBE_FLAT_INNER_AT, channel);
            let delta = (outer - inner).abs();
            assert!(
                delta <= PROBE_FLAT_DELTA,
                "the {side} endpoint region must stay flat in {name}: its outer block measures \
                 {outer:.2} and its inner block {inner:.2}, a {delta:.2}-level change against \
                 {PROBE_FLAT_DELTA}; the probe blend has spread back across the floor"
            );
        }
    }
    for (name, channel) in [("red", 0), ("blue", 2)] {
        let minus = band(-PROBE_BAND_AT, channel);
        let centre = band(0.0, channel);
        let plus = band(PROBE_BAND_AT, channel);
        let lower = minus.min(plus);
        let upper = minus.max(plus);
        assert!(
            lower + PROBE_INTERPOLATION_DELTA < centre
                && centre + PROBE_INTERPOLATION_DELTA < upper,
            "the centre must interpolate the probe rows in {name}: {centre:.2} must sit at least \
             {PROBE_INTERPOLATION_DELTA} level(s) inside its endpoints {minus:.2} and {plus:.2}"
        );
    }
    the_shader_and_the_rust_mirror_agree_about_the_irradiance(image);
}

/// [`Scene::Probes`]' second claim, and the one this scene exists for: **the
/// device's `probe_irradiance` computes what
/// [`crcbl_shaders::probe::irradiance_at`](crcbl::shaders::probe::irradiance_at)
/// computes.**
///
/// The probe row landed as two implementations of one evaluation — a Slang
/// function and a Rust mirror of it — checked against the literature on the host
/// side and against nothing at all on the device side, because no scene had a
/// probe in it and an additive term that is everywhere zero moves no golden. This
/// is the comparison that was owed.
///
/// Every channel of both endpoint regions plus the centre, absolutely rather
/// than in proportion, because this scene is built so the whole chain between
/// the two is exact — see [`PROBE_MIRROR_LEVELS`], which is where each step of it
/// is named. The red and blue channels exercise the constant and Y-linear bands
/// in opposite directions, the green channel exercises the constant band, and
/// the centre exercises interpolation between probe rows.
///
/// The floor normal cannot observe the X/Z bands; the host-side literature tests
/// cover those lanes. This fixture's narrower contract is the device path used by
/// this room, not every coefficient a probe can hold.
///
/// **A wrong tolerance here would be the worst kind of green light**, so the
/// number is measured rather than chosen; the printed line is what a later run
/// checks it against.
fn the_shader_and_the_rust_mirror_agree_about_the_irradiance(image: &Image) {
    // **Every probe fully visible, and that is a claim rather than a
    // convenience.** The fixture's two probes stand in open air over a flat
    // floor with nothing between them and it, so the visibility capture
    // `SceneState` runs for this scene must give every corner its whole weight —
    // and if it does not, the device's frame and the plain trilinear prediction
    // part company and this comparison is what says so.
    let grid = crcbl::screenshot::probe_grid();
    let mut worst = 0.0f32;
    for (side, x) in [
        ("-X", -PROBE_BAND_AT),
        ("centre", 0.0),
        ("+X", PROBE_BAND_AT),
    ] {
        let at = probe_pixel(x, 0.0);
        for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
            let measured = block_channel(image, at, PROBE_BAND, channel);
            let predicted = predicted_block_channel(&grid, at, PROBE_BAND, channel);
            let miss = (measured - predicted).abs();
            worst = worst.max(miss);
            assert!(
                miss <= PROBE_MIRROR_LEVELS,
                "the {side} band's {name} channel measures {measured:.2} and the Rust mirror of \
                 `probe_irradiance` predicts {predicted:.2} for it, a miss of {miss:.2} level(s) \
                 against a budget of {PROBE_MIRROR_LEVELS} — the shader and the host disagree \
                 about the same coefficients, or this frame did not reach the swapchain through \
                 the sRGB encode this model assumes"
            );
        }
    }
    eprintln!(
        "crcbl render e2e: probes — the shader and the Rust mirror agree to {worst:.2} level(s) \
         at worst over both endpoints, the centre and all three channels"
    );
}
