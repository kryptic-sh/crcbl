//! Atmosphere LUT, sun disc, sky ambient, and sky/gradient mirror
//! scenes.

use crcbl::screenshot::{OffscreenSetup, Scene};
use crcbl::shaders::tonemap::TonemapCurve;
use crcbl_golden::{Image, srgb_decode, srgb_encode};

use super::probes::{PROBE_BAND, PROBE_BAND_AT, probe_face, probe_pixel};
use super::{
    ClaimFrame, EXTENT, Offscreen, SUITE, atmosphere_ray, block_channel, block_pixels,
    channel_order, draw_scene_and_match_its_golden, draw_scene_and_match_its_golden_measuring,
    scene_referred,
};

/// The anti-vacuity colour count for [`Scene::AtmosphereMirror`].
///
/// [`MIN_COLORS_SSR`]'s job on a frame that is two smooth gradients — the sky
/// above the horizon and its reflection below it — so a frame that drew neither
/// is far under this, and a frame that drew one flat colour is at one.
const MIN_COLORS_ATMOSPHERE_MIRROR: usize = 32;

/// The half-extent of each band [`Scene::AtmosphereMirror`] is measured over.
///
/// [`ATMOSPHERE_BAND`]'s size, and it has the same job here: the sky is smooth,
/// so what a block buys is not an average over structure but an average over
/// the last-place differences two rasterisers make of one ray.
const ATMOSPHERE_MIRROR_BAND: (u32, u32) = (3, 3);

/// How far in from the left edge [`Scene::AtmosphereMirror`]'s anti-solar band
/// sits, and — mirrored — how far in from the right its limb band does.
///
/// **The two blocks have to be exact reflections of each other**, because the
/// gradient's own prediction for them being *equal* is the whole claim. With
/// [`block_pixels`]' half-open span, a block centred on `c` covers
/// `c - half ..= c + half - 1`, so the mirror of that block about the frame's
/// centre is the one centred on `EXTENT.0 - c` — which is what
/// [`atmosphere_mirror_columns`] returns and what this is the smaller half of.
///
/// Far enough in that neither block, nor `ssr_blur.slang`'s kernel around it,
/// reaches the frame edge; near enough that the two are most of the frame's
/// azimuth apart.
const ATMOSPHERE_MIRROR_ASIDE: u32 = 13;

/// The row both of [`Scene::AtmosphereMirror`]'s floor bands sit on.
///
/// **One row for both, and the claim rests on it.** The camera is level, so a
/// view ray's elevation is a function of its row and of `|ndc.x|`, and two
/// mirrored columns of one row therefore look down at exactly the same angle.
/// Everything a reflection is multiplied by follows that elevation and so is
/// equal at the two; so is the three-band gradient. Only the LUT's azimuth is
/// left.
///
/// Well below the horizon — which is row 96 of [`EXTENT`], the camera being
/// level — so the blocks are floor with margin, and high enough that the
/// reflected elevation is about fifteen degrees, inside the aureole of a sun
/// eleven degrees up. Swept over `±5` rows before it was fixed; see
/// [`ATMOSPHERE_MIRROR_RATIO`].
const ATMOSPHERE_MIRROR_ROW: u32 = 149;

/// The row [`Scene::AtmosphereMirror`]'s anti-vacuity band reads the drawn sky
/// on.
///
/// Just above the horizon at row 96, where the background is the brightest the
/// LUT holds and unmistakably not what a mirror at
/// [`ATMOSPHERE_MIRROR_ROW`] shows.
const ATMOSPHERE_MIRROR_SKY_ROW: u32 = 92;

/// Which channel [`Scene::AtmosphereMirror`]'s bands are read on: **red**.
///
/// The limb beside a low sun is where Rayleigh's `λ⁻⁴` has been taken out of
/// the direct beam and Mie has put the rest back, so red is the channel the two
/// azimuths differ in most — the frame this was set against separates the bands
/// by 1.640 in red against 1.473 in green and 1.309 in blue.
const ATMOSPHERE_MIRROR_CHANNEL: usize = 0;

/// How much brighter [`Scene::AtmosphereMirror`]'s reflected limb must be than
/// its reflected anti-solar band, in [`ATMOSPHERE_MIRROR_CHANNEL`].
///
/// **A ratio the three-band gradient cannot produce, and that is a checked fact
/// rather than a claim**: [`an_atmosphere_mirror_reflects_the_luts_limb`]
/// evaluates `crcbl_shaders::sky_prefilter`'s convolution at both bands and
/// asserts it answers them *identically* before it reads the frame. A gradient
/// has no azimuth in it, the two bands are at one elevation, and one is
/// therefore exactly the other.
///
/// Swept over `±10` rows about [`ATMOSPHERE_MIRROR_ROW`] before it was fixed,
/// on radv: the measured ratio runs 1.687, 1.671, 1.640, 1.613, 1.583 at rows
/// 139, 144, 149, 154 and 159, and lavapipe answers the middle three 1.670,
/// 1.642 and 1.611. This sits under the whole of that range with room, and a
/// mile over the 1.0 the gradient answers.
const ATMOSPHERE_MIRROR_RATIO: f32 = 1.35;

/// How far a [`Scene::AtmosphereMirror`] band may sit from the host's own
/// prediction of it, in levels.
///
/// [`ATMOSPHERE_MIRROR_LEVELS`] is this budget for a **drawn** sky pixel; this
/// is the one for a **reflected** one, and it is larger because the chain is
/// longer: the same two matrix products, then a normal the march reconstructs
/// from three depth taps rather than reads off the geometry, then
/// `ssr_blur.slang`'s sixteen-tap kernel over a field this model evaluates
/// unfiltered. None of that costs much here: the worst miss over both bands is
/// **0.05** levels on radv and **0.09** on lavapipe.
///
/// **The headroom over that is for the rasterisers nobody has run this on.**
/// `run-render-e2e.sh` drives this suite on `dx12`, `mtl` and `wgpu` as well,
/// and none of those has been measured against this fixture — where
/// [`ATMOSPHERE_MIRROR_LEVELS`] has years of frames behind it. It costs the
/// assertion nothing: the sabotage that turns it red misses by 23 levels.
const ATMOSPHERE_MIRROR_BAND_LEVELS: f32 = 2.0;

/// How far the drawn sky above the horizon must sit from the reflection below
/// it, in levels of [`ATMOSPHERE_MIRROR_CHANNEL`].
///
/// The anti-vacuity half that the colour count cannot cover: a frame whose
/// floor never drew is a frame the background pass filled instead, and the
/// bands would then be reading the sky. They are not — the sky at
/// [`ATMOSPHERE_MIRROR_SKY_ROW`] measures 117.14 on radv where the limb band
/// measures 59.81.
const ATMOSPHERE_MIRROR_SKY_APART: f32 = 25.0;

/// The two columns [`Scene::AtmosphereMirror`]'s floor bands are centred on:
/// the limb band first, the anti-solar band second.
///
/// Exact mirrors of each other about the frame's centre — see
/// [`ATMOSPHERE_MIRROR_ASIDE`], which is what makes the gradient's prediction
/// for them equal rather than merely close.
const fn atmosphere_mirror_columns() -> (u32, u32) {
    (EXTENT.0 - ATMOSPHERE_MIRROR_ASIDE, ATMOSPHERE_MIRROR_ASIDE)
}

/// The roughness `ssr.slang` reloads the mirror plate at.
///
/// `crcbl::screenshot::ATMOSPHERE_MIRROR_ROUGHNESS` through the reflectivity
/// attachment's own store, which is the whole of what that attachment does to
/// the authored value — see that constant, which is authored above
/// `mesh.slang`'s `MIN_ROUGHNESS` so the reload is this function and not a
/// shader constant with no Rust mirror.
///
/// Every fixture that stands on the plate reads it, which is why it is here
/// rather than spelled at each of them.
fn mirror_roughness() -> f32 {
    crcbl::shaders::ssr::stored_roughness(crcbl::screenshot::ATMOSPHERE_MIRROR_ROUGHNESS)
}

/// What the host says a mirror-floor block at `centre` reads on `channel` when
/// the environment its rays gather is `radiance`, in the frame's own levels.
///
/// The chain is short because [`Scene::AtmosphereMirror`] made it short — that
/// variant lists what it left out — and it is a function of its own because the
/// plate is no longer one fixture's. What is left is one reflected direction, the
/// split-sum's `f0 · scale + bias` at `f0 = 1`, and the tonemap's identity and
/// encode. Per pixel and then averaged, in that order, for
/// [`predicted_atmosphere_channel`]'s reason: the encode is not linear.
///
/// **The reflected direction is the view ray with its `y` turned over**, which
/// is `reflect` about a `+Y` normal written out: the floor is one plane at
/// `y = 0` and the march reconstructs exactly that normal from its depth taps.
///
/// `radiance` is the one thing a frame with an atmosphere and a frame without
/// one disagree about, because it is the one thing `ssr.slang`'s
/// `sky_environment` does differently between them: under an atmosphere it
/// blends the sky-view LUT over the three bands, and without one it returns the
/// bands before it touches the LUT at all.
fn mirror_block_levels(
    camera: &crcbl::render::Camera,
    centre: (u32, u32),
    channel: usize,
    radiance: impl Fn([f32; 3]) -> [f32; 3],
) -> f32 {
    let roughness = mirror_roughness();
    let mut total = 0.0f32;
    let mut count = 0u32;
    for (x, y) in block_pixels(centre, ATMOSPHERE_MIRROR_BAND) {
        let towards = atmosphere_ray(camera, x, y);
        let reflected = [towards[0], -towards[1], towards[2]];
        // `f0` is one in every channel — the floor is a white conductor — so
        // the split-sum's second half is the table's own pair summed.
        let pair = crcbl::shaders::dfg::sample(-towards[1], roughness);
        let brdf = pair[0] + pair[1];
        total += srgb_encode((radiance(reflected)[channel] * brdf).min(1.0)) * 255.0;
        count += 1;
    }
    assert!(count > 0, "an empty block predicts nothing");
    total / count as f32
}

/// What the host says a [`Scene::AtmosphereMirror`] block at `centre` should
/// read on `channel`, and what the **three-band gradient alone** would have
/// said.
///
/// [`mirror_block_levels`] twice over the two environments `sky_environment`
/// chooses between: its blend of the LUT and the bands, which is the frame, and
/// the bands on their own, which is what the pass answered before the LUT
/// reached it.
fn predicted_mirror_channels(
    sky: &crcbl::shaders::atmosphere::SkyView,
    camera: &crcbl::render::Camera,
    centre: (u32, u32),
    channel: usize,
) -> (f32, f32) {
    // `ssr.slang`'s `sharpness_of`, which is also the share of the environment
    // the LUT speaks for — see that shader's `sky_environment`.
    let share = (1.0 - mirror_roughness() / crcbl::shaders::ssr::ROUGHNESS_CUTOFF).clamp(0.0, 1.0);
    let gradient = sky.gradient_fit();
    let bands = |reflected| {
        crcbl::shaders::sky_prefilter::prefiltered_radiance(
            &gradient,
            reflected,
            mirror_roughness(),
        )
    };
    let blended = mirror_block_levels(camera, centre, channel, |reflected| {
        let bands = bands(reflected);
        let lut = sky.radiance(reflected);
        [0, 1, 2].map(|index| bands[index] * (1.0 - share) + lut[index] * share)
    });
    (blended, mirror_block_levels(camera, centre, channel, bands))
}

/// Half-extents of the block each atmosphere band is read over, in pixels.
///
/// Small, where the probe bands are five square: the sky is a gradient with a
/// real slope across it, so a wide block averages a curve and the prediction
/// has to average the same curve back. Three square is nine pixels, enough to
/// take the readback's own noise out and narrow enough that the curve inside it
/// is nearly a plane.
const ATMOSPHERE_BAND: (u32, u32) = (3, 3);

/// Where in the frame the atmosphere bands are read, in fractions of the
/// extent.
///
/// Spread across both axes on purpose. The rows walk from just under the
/// horizon at the bottom to the deep sky at the top, which is the LUT's `v`
/// axis; the columns walk left to right, which is its `u` axis whenever the sun
/// is not straight overhead. A band at the exact centre of a frame would
/// exercise one texel of each.
const ATMOSPHERE_BANDS: [(f32, f32); 9] = [
    (0.15, 0.12),
    (0.50, 0.12),
    (0.85, 0.12),
    (0.15, 0.45),
    (0.50, 0.45),
    (0.85, 0.45),
    (0.15, 0.85),
    (0.50, 0.85),
    (0.85, 0.85),
];

/// Levels of 255 the device's atmosphere may sit from the host's.
///
/// **Swept on both local adapters before it was fixed**, the way
/// [`PROBE_MIRROR_LEVELS`] was. Over three suns × nine bands × three channels
/// the worst miss measured 0.29 levels on the discrete adapter (radv, an
/// RX 7900 XTX) and the same 0.29 on the software one (lavapipe) — the same
/// number to four figures, which is itself the finding: what is left between
/// the two sides is the frame's own eight-bit quantisation against a
/// prediction that has none, and not anything either rasteriser did. This is
/// three times it.
///
/// The rest of the gap could only be arithmetic. The host and the shader read
/// the *same* LUT rows — the buffer holds the `f32`s the march produced, so
/// there is no texel format between them — through the same clamped bilinear,
/// and the only floats the two do not agree about bit for bit are the ray,
/// which comes out of two matrix products the GPU is free to contract into
/// fused multiply-adds, and the blend weights derived from it.
///
/// **What this budget is worth in physical terms** is what
/// [`ATMOSPHERE_SENSITIVITY_SCALE`] says, and it is not flattering to sRGB: an
/// encoded level is a compressed view of a radiance, so a band this dark moves
/// by well under a level for a per-cent change in the sky. The test prints
/// both figures side by side rather than letting the budget read as tighter
/// than it is.
const ATMOSPHERE_MIRROR_LEVELS: f32 = 0.9;

/// How much brighter the sky is made in
/// [`an_atmosphere_frame_is_the_host_lut`]'s anti-vacuity check.
///
/// Ten per cent, which is the smallest round figure whose level shift clears
/// [`ATMOSPHERE_MIRROR_LEVELS`] by the margin that check asserts. It is a
/// statement about the sRGB encode rather than about this test: at the
/// radiances an atmosphere puts on a frame, one per cent of sky is a third of
/// a level.
const ATMOSPHERE_SENSITIVITY_SCALE: f32 = 1.10;

/// What the host says the block at `centre` should read on `channel`.
///
/// Per pixel and then averaged, in that order, for
/// [`predicted_block_channel`]'s reason: the encode below is not linear and the
/// sky has a slope across the block, so averaging the radiances first and
/// encoding once would predict a different number than the frame contains.
///
/// The chain is short because the fixture made it short. Nothing is lit, so
/// there is no shading; the tonemap is
/// `crcbl_shaders::tonemap::DEFAULT_EXPOSURE` and a clamp, which is the
/// identity below one; the target is sRGB, so the encode is the last step.
///
/// **`drawn_radiance` and not `radiance`**, which is the whole of what this
/// model has to say about the sun's disc: `sky.slang` draws the scattered LUT
/// *plus* the disc, so a band that lands on the sun is predicted rather than
/// excused. None of [`ATMOSPHERE_BANDS`] does at the moment, and this is what
/// keeps that from being a thing anybody has to check by hand when a band or a
/// sun moves.
fn predicted_atmosphere_channel(
    sky: &crcbl::shaders::atmosphere::SkyView,
    camera: &crcbl::render::Camera,
    centre: (u32, u32),
    channel: usize,
) -> f32 {
    predicted_drawn_channel(sky, camera, centre, ATMOSPHERE_BAND, channel)
}

/// [`predicted_atmosphere_channel`] over a block of any size — what
/// [`a_sun_disc_is_drawn_where_the_host_puts_it`] reads its own bands through.
fn predicted_drawn_channel(
    sky: &crcbl::shaders::atmosphere::SkyView,
    camera: &crcbl::render::Camera,
    centre: (u32, u32),
    half: (u32, u32),
    channel: usize,
) -> f32 {
    let mut total = 0.0f32;
    let mut count = 0u32;
    for (x, y) in block_pixels(centre, half) {
        let radiance = sky.drawn_radiance(atmosphere_ray(camera, x, y));
        total += srgb_encode(radiance[channel].min(1.0)) * 255.0;
        count += 1;
    }
    assert!(count > 0, "an empty block predicts nothing");
    total / count as f32
}

/// A mirror under an atmosphere reflects the **sky-view LUT**, not the three
/// bands that stand in for it.
///
/// The sky's reflection half (`docs/rendering.md`), and the fixture is arranged
/// so that the two answers are distinguishable in one frame:
/// [`Scene::AtmosphereMirror`] looks level across a metallic floor with the sun
/// about 45° to the right, and the two bands sit at mirrored columns of one
/// row. Three things follow, and each is an assertion below.
///
/// 1. **The gradient answers the two bands identically.** Not asserted in
///    prose — the test evaluates `crcbl_shaders::sky_prefilter`'s convolution at
///    both blocks and fails if it does not, because every claim after this one
///    rests on it.
/// 2. **The frame does not.** The limb band measures
///    [`ATMOSPHERE_MIRROR_RATIO`] times the anti-solar one at least, which the
///    gradient could only produce by not being a gradient.
/// 3. **And it measures what the host's own `SkyView` says**, through
///    `ssr.slang`'s blend of the LUT and the bands — so the ratio is the right
///    ratio for the right reason rather than an azimuth read backwards.
///
/// The anti-vacuity clause is the fourth: the drawn sky just above the horizon
/// is [`ATMOSPHERE_MIRROR_SKY_APART`] levels away from the reflection just
/// below it, so these blocks are floor rather than a background that filled in
/// where a floor failed to draw.
///
/// **Shown red by sabotage** (2026-09-06). Both were made in `ssr.slang`, the
/// artifacts recompiled, and the file restored and recompiled afterwards.
///
/// * `sky_environment` returning `bands` unconditionally — the behaviour the
///   sky-view reflection replaced — reported `the reflected limb measures 79.69
///   and the anti-solar band 79.67, a ratio of 1.000 against a floor of 1.35`.
///   The two bands are the gradient's own answer, and it is the same answer
///   twice.
/// * `atmosphere_radiance` reading `-cosine`, which reflects the LUT's azimuth
///   about the sun's meridian, reported `the reflected limb measures 41.86 and
///   the anti-solar band 35.97, a ratio of 1.164 against a floor of 1.35` —
///   and, with the ratio clause held open so the second could be reached, `the
///   limb band at (243, 149) measures 41.86 on red and the host predicts
///   59.85, a miss of 17.99 level(s) against a budget of 2`.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn an_atmosphere_mirror_reflects_the_luts_limb() {
    crcbl_core::log::init_logging();

    let camera = crcbl::screenshot::atmosphere_mirror_camera();
    let sky = crcbl::screenshot::atmosphere_mirror_view();
    let (limb_column, anti_column) = atmosphere_mirror_columns();
    let limb_at = (limb_column, ATMOSPHERE_MIRROR_ROW);
    let anti_at = (anti_column, ATMOSPHERE_MIRROR_ROW);

    // The premise, before the frame is drawn: the sky the pass used to reflect
    // an atmosphere with cannot tell these two blocks apart. Every assertion
    // below is a statement about the difference between them, and none of them
    // would mean anything if the gradient had a difference of its own here.
    let (limb_predicted, limb_gradient) =
        predicted_mirror_channels(&sky, &camera, limb_at, ATMOSPHERE_MIRROR_CHANNEL);
    let (anti_predicted, anti_gradient) =
        predicted_mirror_channels(&sky, &camera, anti_at, ATMOSPHERE_MIRROR_CHANNEL);
    assert_eq!(
        limb_gradient, anti_gradient,
        "the three-band gradient answers {limb_at:?} with {limb_gradient} and {anti_at:?} with \
         {anti_gradient}, so these two blocks are no longer at one elevation and the ratio \
         below would be a claim about the camera rather than about the sky-view LUT"
    );

    let setup = OffscreenSetup::open(EXTENT.0, EXTENT.1, Scene::AtmosphereMirror)
        .unwrap_or_else(|why| panic!("a GPU backend opens for the atmosphere mirror scene: {why}"));
    let mut setup = Offscreen::guard(SUITE, setup);
    // The limb is compared against the host's own LUT, so the frame has to stay
    // scene-referred — see `scene_referred`. The golden this scene also has is
    // blessed under the default and is not drawn here.
    assert!(
        setup.set_tonemap_curve(TonemapCurve::Clamp),
        "the atmosphere mirror is a forward scene, so the pin has to reach a renderer"
    );
    let format = setup.format();
    let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
    setup.finish();
    let image =
        Image::from_readback(width, height, &pixels, channel_order(format)).expect("one image");

    let limb = block_channel(
        &image,
        limb_at,
        ATMOSPHERE_MIRROR_BAND,
        ATMOSPHERE_MIRROR_CHANNEL,
    );
    let anti = block_channel(
        &image,
        anti_at,
        ATMOSPHERE_MIRROR_BAND,
        ATMOSPHERE_MIRROR_CHANNEL,
    );
    let above = block_channel(
        &image,
        (limb_column, ATMOSPHERE_MIRROR_SKY_ROW),
        ATMOSPHERE_MIRROR_BAND,
        ATMOSPHERE_MIRROR_CHANNEL,
    );

    assert!(
        limb > anti * ATMOSPHERE_MIRROR_RATIO,
        "the reflected limb measures {limb:.2} and the anti-solar band {anti:.2}, a ratio of \
         {:.3} against a floor of {ATMOSPHERE_MIRROR_RATIO} — the two blocks are one elevation \
         apart in azimuth alone, so a reflection reading the three-band gradient answers them \
         equally and this is what says the sky-view LUT reached the march",
        limb / anti,
    );

    for (name, at, measured, predicted) in [
        ("limb", limb_at, limb, limb_predicted),
        ("anti-solar", anti_at, anti, anti_predicted),
    ] {
        let miss = (measured - predicted).abs();
        assert!(
            miss <= ATMOSPHERE_MIRROR_BAND_LEVELS,
            "the {name} band at {at:?} measures {measured:.2} on red and the host predicts \
             {predicted:.2}, a miss of {miss:.2} level(s) against a budget of \
             {ATMOSPHERE_MIRROR_BAND_LEVELS} — the shader and the host are reflecting the LUT \
             along different directions, or blending it over the bands by different shares"
        );
    }

    assert!(
        (above - limb).abs() > ATMOSPHERE_MIRROR_SKY_APART,
        "the drawn sky at row {ATMOSPHERE_MIRROR_SKY_ROW} measures {above:.2} and the \
         reflection under it {limb:.2}, {:.2} level(s) apart — these blocks are supposed to be \
         floor, and a frame whose floor never drew is one the background pass filled instead",
        (above - limb).abs(),
    );

    eprintln!(
        "crcbl render e2e: atmosphere mirror — the limb reflects {limb:.2} against the \
         anti-solar band's {anti:.2}, a ratio of {:.3} where the three bands answer both \
         {limb_gradient:.2}; the host predicts {limb_predicted:.2} and {anti_predicted:.2}, \
         missing by {:.2} and {:.2} level(s); the sky above the horizon reads {above:.2}",
        limb / anti,
        (limb - limb_predicted).abs(),
        (anti - anti_predicted).abs(),
    );
}

/// [`Scene::AtmosphereMirror`] drawn, against the reference in `tests/golden/`.
///
/// The golden is the picture that was reviewed and it cannot be the evidence: a
/// mirror reflecting the azimuthal mean of the sky and one reflecting the sky
/// are both a bright plate under a bright sky, and a reader cannot tell them
/// apart by looking. [`an_atmosphere_mirror_reflects_the_luts_limb`] is what
/// tells them apart.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_atmosphere_mirror_scene_reflects_its_sky_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::AtmosphereMirror,
        "atmosphere_mirror",
        EXTENT,
        MIN_COLORS_ATMOSPHERE_MIRROR,
        |_| {},
    );
}

/// The anti-vacuity colour count for [`Scene::GradientMirror`].
///
/// [`MIN_COLORS_ATMOSPHERE_MIRROR`]'s job on a frame of the same shape: two
/// smooth gradients meeting at the horizon, so a frame that drew neither is far
/// under this and a frame of one flat colour is at one.
const MIN_COLORS_GRADIENT_MIRROR: usize = 32;

/// The column every [`Scene::GradientMirror`] band sits on: the frame's centre.
///
/// A gradient has no azimuth in it, so unlike [`Scene::AtmosphereMirror`] this
/// fixture has nothing to say about a column — the centre is simply the one
/// furthest from the edges and from `ssr_blur.slang`'s kernel reaching past
/// them.
const GRADIENT_MIRROR_COLUMN: u32 = EXTENT.0 / 2;

/// The rows [`Scene::GradientMirror`]'s floor bands sit on.
///
/// **The spread between them is the claim.** What a gradient sky puts in this
/// frame is a slope: the reflected elevation rises with the row,
/// so these read three different points of
/// `crcbl_shaders::sky_prefilter`'s convolution, and a pass that answered the
/// whole environment with one colour would satisfy a single band. That the
/// three really are three measurements is asserted rather than described —
/// see [`GRADIENT_MIRROR_SLOPE`].
///
/// All well below the horizon, which is the middle row of [`EXTENT`] because
/// the camera is level, so each block is floor with margin; and the deepest is
/// clear of the frame's bottom edge and of the blur kernel around it.
const GRADIENT_MIRROR_ROWS: [u32; 3] = [110, 140, 170];

/// The least the bands at [`GRADIENT_MIRROR_ROWS`]' ends must predict apart,
/// in levels of 255.
///
/// **The premise that makes three bands three measurements**, and it is
/// checked on the host before the frame is read, on
/// [`an_atmosphere_mirror_reflects_the_luts_limb`]'s terms: every claim about
/// this plate would hold just as well over one band if the three were the same
/// number.
///
/// It is asserted in **two channels running opposite ways** — red falls down
/// the plate as the reflected ray leaves the warm horizon, blue rises as it
/// climbs towards the zenith — because that is the shape no exposure, no
/// tonemap and no uniform scale of the environment can produce. A floor of five
/// levels sits well under both: the run that landed this reads a fall of 24.33
/// in red and a rise of 6.97 in blue.
const GRADIENT_MIRROR_SLOPE: f32 = 5.0;

/// How far a [`Scene::GradientMirror`] band may sit from the host's own
/// prediction of it, in levels of 255.
///
/// [`ATMOSPHERE_MIRROR_BAND_LEVELS`]' budget for the same plate, the same
/// camera and the same reflected direction — what differs is only which sky
/// `sky_environment` returned — so the chain this covers is that constant's
/// exactly, and so is the headroom it carries for the rasterisers this fixture
/// has not been run on. Measured over three bands × three channels at
/// **0.21 levels at worst on radv** and **0.22 on lavapipe**.
///
/// It costs the assertion nothing: removing `sky_environment`'s early return
/// misses by tens of levels, because a near-mirror's share of a zeroed LUT is
/// nearly all of the environment.
const GRADIENT_MIRROR_BAND_LEVELS: f32 = 2.0;

/// How far the deepest [`Scene::GradientMirror`] band's prediction must sit
/// from what the **background** would have drawn at the same pixels, in levels
/// of blue.
///
/// **The anti-vacuity clause, and it is a premise rather than a reading.** A
/// frame whose floor never drew is one the sky pass filled instead, and below
/// the horizon that pass draws the gradient blended towards its ground band. In
/// red and green the two are within a level or two of each other — the picture
/// is very nearly symmetric about the horizon, which is what a mirror under a
/// gradient looks like — so the channel that separates them is blue, where the
/// reflection climbs towards the zenith while the background falls away from
/// it: 96.43 against 77.25 at [`GRADIENT_MIRROR_ROWS`]' deepest.
///
/// Asserting it on the host rather than reading a second block is what makes
/// the absolute comparison above the anti-vacuity check as well: an unpainted
/// floor is not merely dark here, it is a *different* number, and the budget is
/// [`GRADIENT_MIRROR_BAND_LEVELS`].
const GRADIENT_MIRROR_BACKGROUND_APART: f32 = 12.0;

/// [`Scene::GradientMirror`]'s claim: **a mirror under a gradient sky reflects
/// that gradient, and `ssr.slang` never reaches the sky-view LUT to get it.**
///
/// `sky_environment` returns `sky_prefiltered`'s three bands before it touches
/// the LUT whenever `camera.atmosphere.w` is
/// `crcbl_shaders::sky::ATMOSPHERE_OFF`, and until this fixture that return was
/// held by reading alone. Nothing could measure it: the tree's only other
/// reflective scene without an atmosphere is [`Scene::Ssr`], whose sky is
/// `Sky::NONE` — its bands are zero, the unwritten LUT buffer is zero, and the
/// blend of two zeroes is the same zero whichever branch runs. Removing the
/// return and regenerating the artifacts left
/// [`the_ssr_scene_reflects_its_pyramid_and_matches_its_golden`] at zero pixels
/// differing, which is what made this fixture owed.
///
/// This scene is the one that separates the branches: bands worth reflecting
/// and no atmosphere to reflect. The plate is a near-mirror, so `sharpness_of`
/// leaves the bands only a sliver of the environment — a `sky_environment` that
/// read the LUT anyway keeps that sliver and drops the rest.
///
/// **The golden cannot make the claim and this is what does.** Three bands down
/// the plate, each predicted absolutely from
/// [`GRADIENT_MIRROR_SKY`](crcbl::screenshot::GRADIENT_MIRROR_SKY) through the
/// host's own convolution and the split-sum's pair, on all three channels; then
/// [`GRADIENT_MIRROR_BACKGROUND_APART`], which is what says a floor that never
/// drew fails them.
///
/// **Shown red by sabotage** (2026-09-06, radv). `sky_environment`'s
/// `if (camera.atmosphere.w <= 0.0) return bands;` was deleted, the artifacts
/// recompiled, and the file restored and recompiled afterwards. This reported
/// `the band at (128, 110) measures 48.17 on red and the host predicts 147.54,
/// a miss of 99.38 level(s) against a budget of 2`; with this inspector held
/// open so the comparison after it could be reached, the golden failed at
/// 24320 pixels differing (49.4792%) and an ssim of 0.763488 — half the frame,
/// which is the plate. The same run left
/// [`the_ssr_scene_reflects_its_pyramid_and_matches_its_golden`] at zero pixels
/// differing, which is the whole reason this fixture exists.
///
/// [`the_ssr_scene_reflects_its_pyramid_and_matches_its_golden`]: fn@the_ssr_scene_reflects_its_pyramid_and_matches_its_golden
fn the_mirror_reflects_its_gradients_own_bands(image: &Image) {
    let camera = crcbl::screenshot::atmosphere_mirror_camera();
    let sky = &crcbl::screenshot::GRADIENT_MIRROR_SKY;
    let bands = |reflected| {
        crcbl::shaders::sky_prefilter::prefiltered_radiance(sky, reflected, mirror_roughness())
    };

    // The premise, before a pixel is read: the three rows are three different
    // points of the convolution, and the two channels that say so run opposite
    // ways.
    let at_row = |row| (GRADIENT_MIRROR_COLUMN, row);
    let predict = |row, channel| mirror_block_levels(&camera, at_row(row), channel, bands);
    let (first, last) = (
        GRADIENT_MIRROR_ROWS[0],
        GRADIENT_MIRROR_ROWS[GRADIENT_MIRROR_ROWS.len() - 1],
    );
    let red_falls = predict(first, 0) - predict(last, 0);
    let blue_rises = predict(last, 2) - predict(first, 2);
    assert!(
        red_falls > GRADIENT_MIRROR_SLOPE && blue_rises > GRADIENT_MIRROR_SLOPE,
        "down the plate the host predicts red to fall by {red_falls:.2} and blue to rise by \
         {blue_rises:.2}, against a floor of {GRADIENT_MIRROR_SLOPE} for each — the three rows \
         are supposed to reflect three different elevations of this sky, and if they do not \
         then the comparisons below are one measurement made three times"
    );

    let mut worst = 0.0f32;
    for row in GRADIENT_MIRROR_ROWS {
        let at = at_row(row);
        for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
            let measured = block_channel(image, at, ATMOSPHERE_MIRROR_BAND, channel);
            let predicted = predict(row, channel);
            let miss = (measured - predicted).abs();
            worst = worst.max(miss);
            assert!(
                miss <= GRADIENT_MIRROR_BAND_LEVELS,
                "the band at {at:?} measures {measured:.2} on {name} and the host predicts \
                 {predicted:.2}, a miss of {miss:.2} level(s) against a budget of \
                 {GRADIENT_MIRROR_BAND_LEVELS} — `sky_environment` is not returning \
                 `sky_prefiltered`'s bands on a frame with no atmosphere, or it is reflecting \
                 them along a direction the host does not agree about"
            );
        }
    }

    // The anti-vacuity premise: at the deepest band the background's own answer
    // is a different number in blue, so the comparison above is a claim about a
    // floor rather than about whatever filled the pixels.
    let deepest = at_row(last);
    let blue = 2;
    let reflected = predict(last, blue);
    let background = {
        let mut total = 0.0f32;
        let mut count = 0u32;
        for (x, y) in block_pixels(deepest, ATMOSPHERE_MIRROR_BAND) {
            let towards = atmosphere_ray(&camera, x, y);
            total += srgb_encode(sky.radiance(towards)[blue].min(1.0)) * 255.0;
            count += 1;
        }
        assert!(count > 0, "an empty block predicts nothing");
        total / count as f32
    };
    let apart = (reflected - background).abs();
    assert!(
        apart > GRADIENT_MIRROR_BACKGROUND_APART,
        "the reflection at {deepest:?} predicts {reflected:.2} in blue and the background this \
         fixture's own sky would draw there {background:.2}, {apart:.2} level(s) apart against \
         {GRADIENT_MIRROR_BACKGROUND_APART} — these two have to differ by more than the band \
         budget or a frame whose floor never drew would satisfy the comparison above"
    );

    eprintln!(
        "crcbl render e2e: gradient mirror — the frame and the host's own three bands agree to \
         {worst:.2} level(s) at worst over {} rows × 3 channels; down the plate red falls by \
         {red_falls:.2} and blue rises by {blue_rises:.2}; at row {last} the reflection \
         predicts {reflected:.2} in blue where the background would draw {background:.2}",
        GRADIENT_MIRROR_ROWS.len(),
    );
}

/// [`Scene::GradientMirror`] drawn, against the reference in `tests/golden/`.
///
/// The golden is the picture that was reviewed, and here it is evidence as well
/// as a review aid: this scene's whole subject is that a frame with no
/// atmosphere draws exactly what it drew before the sky-view LUT existed, and a
/// byte comparison is the shape of that claim. What it cannot say is *which*
/// sky the reflection carries, because a plate reflecting a gradient and a
/// plate reflecting anything else of the same brightness are both a bright
/// plate — [`the_mirror_reflects_its_gradients_own_bands`] is what says.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_gradient_mirror_scene_reflects_its_bands_and_matches_its_golden() {
    draw_scene_and_match_its_golden_measuring(
        Scene::GradientMirror,
        "gradient_mirror",
        EXTENT,
        MIN_COLORS_GRADIENT_MIRROR,
        the_mirror_reflects_its_gradients_own_bands,
        ClaimFrame::ASecondOneUnderTheClamp,
    );
}

/// The frame drawn under an atmosphere is the sky-view LUT the host marched.
///
/// The sky's device half (`docs/rendering.md`). The fixture puts no geometry in
/// the frame, so every pixel is `sky.slang`'s background arm; this unprojects
/// each band's pixels into world rays, reads the same LUT through
/// `crcbl_shaders::atmosphere::SkyView::radiance`, and holds the two together.
///
/// **What makes it a test of the shader rather than of the host**: the host
/// spelling and the shader spelling of the LUT read are separate source — Slang
/// has no `#include` — and the sun's frame, the azimuth cosine, both
/// coordinate maps and the clamped bilinear are each written twice. A
/// disagreement in any of them lands here as a band that is the wrong colour.
///
/// **Shown red by sabotage** (2026-09-05, radv): `sky.slang`'s
/// `atmosphere_radiance` was changed to read its row from `-direction.y`,
/// which turns the sky upside down, the artifacts were recompiled, and this
/// reported `sun 0, band (38, 23), red measures 76.47 and the host LUT
/// predicts 26.65, a miss of 49.82 level(s) against a budget of 0.9`. Restored,
/// recompiled, and the re-run agreed to 0.29 levels.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn an_atmosphere_frame_is_the_host_lut() {
    crcbl_core::log::init_logging();

    let camera = crcbl::screenshot::atmosphere_camera();
    let mut worst = 0.0f32;
    let mut worst_at = (0usize, (0u32, 0u32), 0usize);
    for sun in 0..crcbl::screenshot::ATMOSPHERE_SUNS.len() {
        let setup = OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, |device, queue, format| {
            crcbl::screenshot::atmosphere_forward(device, queue, format, sun).map(scene_referred)
        })
        .unwrap_or_else(|why| panic!("a GPU backend opens for the atmosphere scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        let image =
            Image::from_readback(width, height, &pixels, channel_order(format)).expect("one image");

        let sky = crcbl::screenshot::atmosphere_view(sun);
        for (across, down) in ATMOSPHERE_BANDS {
            let at = (
                (across * EXTENT.0 as f32) as u32,
                (down * EXTENT.1 as f32) as u32,
            );
            for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
                let measured = block_channel(&image, at, ATMOSPHERE_BAND, channel);
                let predicted = predicted_atmosphere_channel(&sky, &camera, at, channel);
                let miss = (measured - predicted).abs();
                if miss > worst {
                    worst = miss;
                    worst_at = (sun, at, channel);
                }
                assert!(
                    miss <= ATMOSPHERE_MIRROR_LEVELS,
                    "sun {sun}, band {at:?}, {name} measures {measured:.2} and the host LUT \
                     predicts {predicted:.2}, a miss of {miss:.2} level(s) against a budget of \
                     {ATMOSPHERE_MIRROR_LEVELS} — the shader and the host are reading the LUT \
                     differently, or this frame did not reach the swapchain through the sRGB \
                     encode this model assumes"
                );
            }
        }
    }

    // Anti-vacuity in two parts. The first is that this fixture draws a sky
    // with structure in it rather than a flat field, which is what makes nine
    // bands nine measurements; the second is that a brighter sky is a frame
    // this comparison rejects, so the agreement is about the sky rather than
    // about both sides being dark.
    let spread = {
        let sky = crcbl::screenshot::atmosphere_view(1);
        let mut lowest = f32::INFINITY;
        let mut highest = f32::NEG_INFINITY;
        for (across, down) in ATMOSPHERE_BANDS {
            let at = (
                (across * EXTENT.0 as f32) as u32,
                (down * EXTENT.1 as f32) as u32,
            );
            for channel in 0..3 {
                let level = predicted_atmosphere_channel(&sky, &camera, at, channel);
                lowest = lowest.min(level);
                highest = highest.max(level);
            }
        }
        highest - lowest
    };
    assert!(
        spread > 20.0 * ATMOSPHERE_MIRROR_LEVELS,
        "the brightest and dimmest of this fixture's bands are {spread:.2} level(s) apart, which \
         is not a sky with anything in it to agree about"
    );
    let sensitivity = {
        let sky = crcbl::screenshot::atmosphere_view(1);
        let mut apart = 0.0f32;
        for (across, down) in ATMOSPHERE_BANDS {
            let at = (
                (across * EXTENT.0 as f32) as u32,
                (down * EXTENT.1 as f32) as u32,
            );
            for channel in 0..3 {
                let level = predicted_atmosphere_channel(&sky, &camera, at, channel);
                let scaled = srgb_encode(
                    (srgb_decode(level / 255.0) * ATMOSPHERE_SENSITIVITY_SCALE).min(1.0),
                ) * 255.0;
                apart = apart.max((scaled - level).abs());
            }
        }
        apart
    };
    assert!(
        sensitivity > 3.0 * ATMOSPHERE_MIRROR_LEVELS,
        "a sky {ATMOSPHERE_SENSITIVITY_SCALE}× as bright moves a band by {sensitivity:.2} \
         level(s), which is not enough for the agreement above to be a claim about the sky at all"
    );
    eprintln!(
        "crcbl render e2e: atmosphere — the shader and the host LUT agree to {worst:.2} level(s) \
         at worst, at sun {} band {:?} channel {}, over {} suns × {} bands × 3 channels; the \
         bands span {spread:.2} level(s) and a {ATMOSPHERE_SENSITIVITY_SCALE}× sky would move \
         one by {sensitivity:.2}",
        worst_at.0,
        worst_at.1,
        worst_at.2,
        crcbl::screenshot::ATMOSPHERE_SUNS.len(),
        ATMOSPHERE_BANDS.len(),
    );
}

/// The disc's radial coordinate at pixel `at`: zero at the sun's centre, one at
/// its limb.
///
/// `crcbl_shaders::atmosphere::SkyView::disc_radiance`'s own coordinate, formed
/// the same way — the versine between the ray and the sun over
/// `SUN_ANGULAR_RADIUS_VERSINE`, with no angle anywhere in it. The test below
/// reads it to say where its bands are rather than carrying pixel offsets whose
/// meaning depends on a field of view somewhere else.
fn sun_disc_radius(camera: &crcbl::render::Camera, sun: [f32; 3], at: (u32, u32)) -> f32 {
    let ray = atmosphere_ray(camera, at.0, at.1);
    let apart = [ray[0] - sun[0], ray[1] - sun[1], ray[2] - sun[2]];
    let versine = 0.5 * (apart[0] * apart[0] + apart[1] * apart[1] + apart[2] * apart[2]);
    (versine / crcbl::shaders::atmosphere::SUN_ANGULAR_RADIUS_VERSINE).sqrt()
}

/// The block the sun's disc is read through, as a half-extent in pixels.
///
/// Smaller than [`ATMOSPHERE_BAND`], because the field it sits on is not flat:
/// the disc's profile falls from its centre to its limb over a few dozen pixels
/// at this lens, so a block only a few across is one the prediction and the
/// frame average over the same slope.
const SUN_DISC_BAND: (u32, u32) = (2, 2);

/// How far off the sun's centre the ring bands are read, in pixels.
///
/// About seven tenths of the disc's radius — [`the_bands_sit_where_the_disc_is`]
/// is what says so rather than this sentence. Far enough out that the limb has
/// visibly darkened the profile and well short of the edge, where the curve is
/// steepest and a ray that differs in its last place moves a level.
const SUN_DISC_RING: u32 = 18;

/// How far off the sun's centre the off-disc band is read, in pixels.
///
/// Comfortably past the limb, so it is the scattered LUT with no disc in it at
/// all — the aureole, which at this fixture's illuminance is a level or two.
const SUN_DISC_OFF: u32 = 40;

/// How far a sun-disc band may sit from the host's own prediction of it, in
/// levels of 255.
///
/// **Swept on both local adapters before it was fixed**, over six bands × three
/// channels: the worst miss measured **0.28** levels on the discrete adapter
/// (radv, an RX 7900 XTX) and **0.34** on the software one (lavapipe). It is
/// the same figure [`ATMOSPHERE_MIRROR_LEVELS`] carries and for the same
/// reason — what is left between the two sides is the frame's own eight-bit
/// quantisation against a prediction that has none — and the two adapters
/// differing in the second digit where the flat-sky fixture had them agreeing
/// to four is the field: this one falls by about two levels per pixel at the
/// ring, so the last place the two matrix products differ in is worth more
/// here than it is on a sky.
const SUN_DISC_LEVELS: f32 = 0.9;

/// The least the disc's centre must sit above its ring, in levels of red.
///
/// Anti-vacuity, and it is Hillaire's limb darkening specifically: a disc drawn
/// as a flat bright circle predicts and measures the same number at both bands
/// and would pass every comparison above. **Swept**: the frame reads the two
/// 14.12 levels apart on both adapters, and a flat disc reads them zero
/// apart.
const SUN_DISC_LIMB_APART: f32 = 8.0;

/// The least the disc must sit above the sky beside it, in levels of red.
///
/// The other anti-vacuity clause, and the one the disc is actually about: a
/// pass that drew no disc leaves the sun's own pixels reading the scattered
/// aureole, which at this illuminance rounds to nothing at all. **Swept**: the
/// frame reads 233.00 levels between the two on both adapters, and the
/// sabotage in this test's own doc read them zero apart.
const SUN_DISC_SKY_APART: f32 = 100.0;

/// The bands sit where [`a_sun_disc_is_drawn_where_the_host_puts_it`] says they
/// do — the geometry its assertions rest on, checked rather than described.
fn the_bands_sit_where_the_disc_is(camera: &crcbl::render::Camera, sun: [f32; 3]) {
    let centre = (EXTENT.0 / 2, EXTENT.1 / 2);
    let radius = |at| sun_disc_radius(camera, sun, at);
    assert!(
        radius(centre) < 0.1,
        "the frame's middle sits {} of the way to the disc's limb, so this camera is not \
         looking at the sun",
        radius(centre)
    );
    for at in sun_disc_ring(centre) {
        let ring = radius(at);
        assert!(
            (0.6..0.85).contains(&ring),
            "the ring band at {at:?} sits at {ring} of the disc's radius, which is not the \
             shoulder of the profile this fixture reads"
        );
    }
    let off = radius((centre.0, centre.1 - SUN_DISC_OFF));
    assert!(
        off > 1.2,
        "the off-disc band sits at {off} of the disc's radius, which is not off the disc"
    );
}

/// The four ring bands, one on each side of the sun's centre.
const fn sun_disc_ring(centre: (u32, u32)) -> [(u32, u32); 4] {
    [
        (centre.0 - SUN_DISC_RING, centre.1),
        (centre.0 + SUN_DISC_RING, centre.1),
        (centre.0, centre.1 - SUN_DISC_RING),
        (centre.0, centre.1 + SUN_DISC_RING),
    ]
}

/// **The sun's own disc is drawn, and it is the disc the host predicts.**
///
/// The sky's last piece. The sky-view LUT holds the air's scattered light and
/// nothing else — the sun is a quarter of a degree across against texels
/// several degrees wide — so until `sky.slang` drew a disc, the brightest thing
/// in a real sky was missing from every frame that had one, and the pixels it
/// should have covered read the aureole around it.
///
/// `crcbl::screenshot::sun_disc_forward` frames the sun through a two-degree
/// lens, so the disc is about a quarter of the frame's height and the profile
/// is picture rather than a pixel. Four claims, in order:
///
/// 1. **Six bands agree with the host** — the disc's centre, four on its
///    shoulder and one off it — on all three channels, through
///    `SkyView::drawn_radiance`, which is the scattered LUT plus the disc. That
///    is the claim about the shader: the fit's coefficients, the versine
///    comparison and the four square roots are each written twice, in Slang and
///    in Rust, and a disagreement in any of them lands here.
/// 2. **The disc darkens towards its limb** by at least
///    [`SUN_DISC_LIMB_APART`], which a flat bright circle does not.
/// 3. **It stands over the sky beside it** by at least
///    [`SUN_DISC_SKY_APART`], which is what a pass that drew no disc fails.
/// 4. **And it is reddened**: the sun's illuminance is white and the disc is
///    not, because it is seen through ten degrees' worth of air.
///
/// **Shown red before it was green** (2026-09-06, radv): with
/// `crcbl_render::sky_pass`'s block writing a disc radiance of zero — the frame
/// the pass drew before it had a disc, which is the scattered LUT alone — all
/// fifteen readings inside the disc failed and the first read `band (128, 96),
/// red measures 0.00 and the host predicts 232.72, a miss of 232.72 level(s)
/// against a budget of 0.9`. The off-disc band passed in the same run, which is
/// what says the sabotage removed the sun and not the sky.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_sun_disc_is_drawn_where_the_host_puts_it() {
    crcbl_core::log::init_logging();

    let camera = crcbl::screenshot::sun_disc_camera();
    let sky = crcbl::screenshot::sun_disc_view();
    let sun = sky.sun_direction();
    the_bands_sit_where_the_disc_is(&camera, sun);

    let setup = OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, |device, queue, format| {
        crcbl::screenshot::sun_disc_forward(device, queue, format).map(scene_referred)
    })
    .unwrap_or_else(|why| panic!("a GPU backend opens for the sun disc scene: {why}"));
    let mut setup = Offscreen::guard(SUITE, setup);
    let format = setup.format();
    let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
    setup.finish();
    let image =
        Image::from_readback(width, height, &pixels, channel_order(format)).expect("one image");

    let centre = (EXTENT.0 / 2, EXTENT.1 / 2);
    let off = (centre.0, centre.1 - SUN_DISC_OFF);
    let mut worst = 0.0f32;
    let mut worst_at = (centre, 0usize);
    let mut faults = Vec::new();
    for at in std::iter::once(centre)
        .chain(sun_disc_ring(centre))
        .chain(std::iter::once(off))
    {
        for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
            let measured = block_channel(&image, at, SUN_DISC_BAND, channel);
            let predicted = predicted_drawn_channel(&sky, &camera, at, SUN_DISC_BAND, channel);
            let miss = (measured - predicted).abs();
            if miss > worst {
                worst = miss;
                worst_at = (at, channel);
            }
            if miss > SUN_DISC_LEVELS {
                faults.push(format!(
                    "band {at:?}, {name} measures {measured:.2} and the host predicts \
                     {predicted:.2}, a miss of {miss:.2} level(s) against a budget of \
                     {SUN_DISC_LEVELS}"
                ));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));

    let red = 0;
    let middle = block_channel(&image, centre, SUN_DISC_BAND, red);
    let shoulder = sun_disc_ring(centre)
        .into_iter()
        .map(|at| block_channel(&image, at, SUN_DISC_BAND, red))
        .fold(f32::NEG_INFINITY, f32::max);
    let darkening = middle - shoulder;
    assert!(
        darkening > SUN_DISC_LIMB_APART,
        "the disc's centre measures {middle:.2} on red and its brightest shoulder band \
         {shoulder:.2}, {darkening:.2} level(s) apart against a floor of \
         {SUN_DISC_LIMB_APART} — a disc drawn as a flat circle answers both bands with one \
         number, and Hillaire's limb darkening is what this fixture is reading"
    );

    let beside = block_channel(&image, off, SUN_DISC_BAND, red);
    let over = middle - beside;
    assert!(
        over > SUN_DISC_SKY_APART,
        "the disc measures {middle:.2} on red and the sky {SUN_DISC_OFF} pixels off it \
         {beside:.2}, {over:.2} level(s) apart against a floor of {SUN_DISC_SKY_APART} — a \
         pass that draws no disc leaves the sun's own pixels reading the aureole, which is \
         what these two numbers being close means"
    );

    let [middle_red, middle_green, middle_blue] =
        [0, 1, 2].map(|channel| block_channel(&image, centre, SUN_DISC_BAND, channel));
    assert!(
        middle_red > middle_green && middle_green > middle_blue,
        "the disc's centre measures {middle_red:.2}/{middle_green:.2}/{middle_blue:.2}, which \
         is not a white sun reddened by the air it is seen through"
    );

    eprintln!(
        "crcbl render e2e: sun disc — the shader and the host agree to {worst:.2} level(s) at \
         worst, at band {:?} channel {}, over 6 bands × 3 channels; the centre reads \
         {middle_red:.2}/{middle_green:.2}/{middle_blue:.2}, its shoulder {shoulder:.2} on red \
         and the sky beside it {beside:.2}",
        worst_at.0, worst_at.1,
    );
}

/// Which of `crcbl::screenshot::ATMOSPHERE_SUNS` the sky-ambient fixture is
/// drawn under: the first, straight overhead.
///
/// **Chosen for the gap between the two projections, which is what makes the
/// comparison below a claim about *which* one reached the block.** Over the
/// three suns the fixture could have used, this is the one whose L1 rows and
/// whose three-band fit's rows are furthest apart in *every* channel: the
/// predicted floor levels are 62.7, 79.9 and 103.9 against the fit's 94.4,
/// 104.4 and 115.8, so the smallest separation is 12.0 levels of blue. The low
/// suns beat it on red and collapse on blue — the sun at
/// `ATMOSPHERE_SUNS[2]` separates by only 2.2 there — and a channel that cannot
/// tell the two apart is a channel the swap would pass.
const SKY_AMBIENT_SUN: usize = 0;

/// How far a sky-lit floor band may sit from the host's own prediction of it,
/// in levels of 255.
///
/// [`PROBE_MIRROR_LEVELS`]' forward model with the probe grid's term replaced
/// by the sky's, and every step between the two is the same one it names: the
/// sun is horizontal and colourless so `direct` and `gloss` are exactly zero,
/// the bands are far enough from every wall that `occluded` is exactly one, the
/// albedo is the floor face's own, `tonemap.slang` is the identity below one
/// and the swapchain applies the sRGB encode. What is left for this to cover is
/// 8-bit rounding and the encode's own precision — there is no interpolation
/// here at all, because `sky_irradiance` reads the normal and this floor has
/// one.
///
/// **Swept on both local adapters before it was fixed**, over three bands ×
/// three channels: the worst miss measured 0.27 levels on radv and 0.27 on
/// lavapipe. [`an_atmospheres_ambient_rows_light_a_wall`] reads its own bands
/// against this budget and against the same model, with a wall's albedo and
/// normal in the floor's place; that sweep measured 0.49 levels on radv and
/// 0.49 on lavapipe.
const SKY_AMBIENT_LEVELS: f32 = 1.0;

/// The least the LUT's own L1 projection and the three-band fit's may predict
/// apart, in levels.
///
/// **The premise the whole test rests on**, and the same one
/// `crcbl-render`'s `an_atmosphere_writes_the_luts_own_ambient_term` asserts
/// on the block's bytes: `PresentedSky::new` handing
/// `view.gradient_fit().irradiance()` in place of `view.irradiance()` is the
/// swap that passed every suite in the tree, and a comparison against a
/// prediction the fit also satisfies would go on passing it. See
/// [`SKY_AMBIENT_SUN`] for the measured separations; this is a floor well under
/// the smallest of them and a long way over [`SKY_AMBIENT_LEVELS`].
const SKY_AMBIENT_FIT_APART: f32 = 8.0;

/// The most a band of the control frame — the same room with no atmosphere —
/// may measure, in levels of 255.
///
/// Nothing lights that frame at all: no sky, an ambient of zero, a sun of zero
/// and no probes, so every floor pixel is a linear zero and the encode of zero
/// is zero. One level is 8-bit rounding and nothing else.
const SKY_AMBIENT_DARK: f32 = 1.0;

/// What the host says a sky-lit block of `face` should measure on `channel`, in
/// the frame's own levels.
///
/// `mesh.slang`'s `sky_irradiance` is
/// [`crcbl_shaders::probe::GpuProbe::irradiance`](crcbl::shaders::probe::GpuProbe::irradiance)
/// — the same three dot products against `float4(N, 1)` and the same clamp at
/// zero — so the mirror is that function of the rows the frame block carries,
/// times the face's own albedo, through the sRGB encode.
///
/// **The face's own normal is the one the fragment stage shades with**, because
/// `screenshot`'s `probe_room` scales the open box along the axes its faces are
/// aligned to: a diagonal scale leaves an axis-aligned normal pointing where it
/// already pointed, whichever way round the shader builds its normal matrix.
///
/// **One number for the whole block**, unlike [`predicted_block_channel`], and
/// that is a property of the field rather than a shortcut: this term reads the
/// normal and nothing else, and a face is one flat quad. So there is no
/// gradient across a block for the encode's non-linearity to bite on, and the
/// bands each test reads all predict the same number — which is itself the
/// claim that the sky lights a plane flatly.
fn predicted_sky_ambient_channel(
    rows: &crcbl::shaders::probe::GpuProbe,
    face: &crcbl::shaders::mesh::Face,
    channel: usize,
) -> f32 {
    let irradiance = rows.irradiance(face.normal);
    srgb_encode((face.color[channel] * irradiance[channel]).min(1.0)) * 255.0
}

/// **The sky's ambient term lights a surface on a device, and what it lights it
/// with is `SkyView::irradiance` of the LUT this frame marched.**
///
/// The sky's third half. The projection reaching the frame block is held by
/// `crcbl-render`'s `an_atmosphere_writes_the_luts_own_ambient_term`, which
/// reads the rows back out of the bytes `begin_frame` wrote; what those rows
/// are *for* was held by nothing, because no frame in the tree shaded a surface
/// through them: `crcbl::screenshot::atmosphere_forward`'s scene has no
/// geometry in it at all, and `Scene::AtmosphereMirror`'s floor is a conductor,
/// whose diffuse albedo is exactly zero.
///
/// `crcbl::screenshot::sky_ambient_forward` is the fixture: `Scene::Probes`'
/// room with no probes in it, a sun with no colour and no ambient, and the
/// reflection pair refused — so `mesh.slang`'s ambient sum is
/// `0 + sky_irradiance(N) + 0` and a floor pixel is the sky's L1 rows evaluated
/// at `+Y`, times the floor's albedo, and nothing else.
///
/// Three claims, in the order they are asserted:
///
/// 1. **The two projections disagree**, by [`SKY_AMBIENT_FIT_APART`] at least,
///    on the host and before a frame is drawn. Without it the comparison below
///    would pass under the swap it exists to catch.
/// 2. **The frame is the LUT's projection**, absolutely, at three bands on
///    three channels. An absolute comparison is also the anti-vacuity claim,
///    and a stronger one than a floor: a frame that drew no floor misses it by
///    the whole of the value.
/// 3. **And the same room with no atmosphere is black.** The control is what
///    says the term arrived from the sky rather than from anything else the
///    fixture happens to have in it.
///
/// What it does *not* say is anything about the row's two horizontal lanes:
/// every pixel it measures faces `+Y`, which multiplies both by zero.
/// [`an_atmospheres_ambient_rows_light_a_wall`] is the band that does.
///
/// **Shown red by sabotage** (2026-09-06, radv). `crcbl_render::forward`'s
/// `PresentedSky::new` was changed to take `view.gradient_fit().irradiance()`
/// in place of `view.irradiance()` — the swap that once passed every suite in
/// the tree — and this reported `the band at (173, 96) measures 94.00 on red
/// and the host's own SkyView::irradiance predicts 62.73, a miss of 31.27
/// level(s) against a budget of 1`. Restored, and the re-run agreed to 0.27
/// levels.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn an_atmospheres_ambient_rows_light_a_floor() {
    crcbl_core::log::init_logging();

    let floor = probe_face("floor");
    let view = crcbl::screenshot::atmosphere_view(SKY_AMBIENT_SUN);
    let marched = view.irradiance();
    let fitted = view.gradient_fit().irradiance();
    for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
        let predicted = predicted_sky_ambient_channel(&marched, &floor, channel);
        let alternative = predicted_sky_ambient_channel(&fitted, &floor, channel);
        let apart = (predicted - alternative).abs();
        assert!(
            apart > SKY_AMBIENT_FIT_APART,
            "this sun's LUT predicts {predicted:.2} on {name} and its three-band fit \
             {alternative:.2}, {apart:.2} level(s) apart against {SKY_AMBIENT_FIT_APART} — a \
             frame carrying either would satisfy the comparison below, and the projection the \
             block carries is exactly what it is meant to be about"
        );
    }

    let frame = |atmosphere| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                crcbl::screenshot::sky_ambient_forward(device, queue, format, atmosphere)
                    .map(scene_referred)
            })
            .unwrap_or_else(|why| panic!("a GPU backend opens for the sky-ambient scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let lit = frame(Some(crcbl::screenshot::atmosphere_sky(SKY_AMBIENT_SUN)));
    let unlit = frame(None);

    let mut worst = 0.0f32;
    let mut darkest = 0.0f32;
    for x in [-PROBE_BAND_AT, 0.0, PROBE_BAND_AT] {
        let at = probe_pixel(x, 0.0);
        for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
            let measured = block_channel(&lit, at, PROBE_BAND, channel);
            let predicted = predicted_sky_ambient_channel(&marched, &floor, channel);
            let miss = (measured - predicted).abs();
            worst = worst.max(miss);
            assert!(
                miss <= SKY_AMBIENT_LEVELS,
                "the band at {at:?} measures {measured:.2} on {name} and the host's own \
                 `SkyView::irradiance` predicts {predicted:.2}, a miss of {miss:.2} level(s) \
                 against a budget of {SKY_AMBIENT_LEVELS} — `mesh.slang`'s `sky_irradiance` and \
                 the rows it evaluates are not this LUT's projection, or this frame did not \
                 reach the swapchain through the sRGB encode this model assumes"
            );

            let dark = block_channel(&unlit, at, PROBE_BAND, channel);
            darkest = darkest.max(dark);
            assert!(
                dark <= SKY_AMBIENT_DARK,
                "the same band of the same room with no atmosphere measures {dark:.2} on \
                 {name} against {SKY_AMBIENT_DARK} — something other than the sky is lighting \
                 this floor, and the agreement above is not about the sky's rows at all"
            );
        }
    }

    eprintln!(
        "crcbl render e2e: sky ambient — the frame and `SkyView::irradiance` agree to \
         {worst:.2} level(s) at worst over three bands and all three channels, where the \
         three-band fit would predict {:.2}, {:.2} and {:.2} against the LUT's {:.2}, {:.2} \
         and {:.2}; with no atmosphere the brightest of the same bands reads {darkest:.2}",
        predicted_sky_ambient_channel(&fitted, &floor, 0),
        predicted_sky_ambient_channel(&fitted, &floor, 1),
        predicted_sky_ambient_channel(&fitted, &floor, 2),
        predicted_sky_ambient_channel(&marched, &floor, 0),
        predicted_sky_ambient_channel(&marched, &floor, 1),
        predicted_sky_ambient_channel(&marched, &floor, 2),
    );
}

/// Which of `crcbl::screenshot::ATMOSPHERE_SUNS` the wall band is read under:
/// the third, low and behind the frame's centre.
///
/// **Chosen for the size of the `z` lane, which is the whole of what this test
/// adds.** [`SKY_AMBIENT_SUN`]'s sun is straight overhead, where the sky is
/// azimuthally symmetric: its row's `z` lane comes back exactly zero and its
/// `x` lane at two parts in ten billion, so a wall lit by it predicts what a
/// wall lit by the constant band and the `y` lane alone would and the
/// comparison below would hold under a shader that read neither. Of the two
/// suns that are not overhead, this one opens the wider gap on the face the
/// fixture faces: zeroing the `z` lane moves the band by 10.88, 5.51 and 3.02
/// levels in red, green and blue, against 8.15, 3.37 and 2.01 for
/// `ATMOSPHERE_SUNS[1]`'s `x` lane on the `-X` wall.
const SKY_AMBIENT_WALL_SUN: usize = 2;

/// The least the wall band's prediction may move when the row's two horizontal
/// lanes are zeroed, in levels of 255.
///
/// **The premise this test rests on**, and [`SKY_AMBIENT_FIT_APART`]'s shape: a
/// band whose prediction does not move when `x` and `z` go to zero is a band
/// that observes neither, which is what
/// [`an_atmospheres_ambient_rows_light_a_floor`] already had and the reason its
/// pose could not close the gap. A swapped lane is the same thing here — this
/// sun's `x` lane is zero, so a device reading `z` out of it is reading a zero
/// — which is the sabotage the doc below records.
///
/// See [`SKY_AMBIENT_WALL_SUN`] for the three measured separations; this is
/// under the smallest of them and over [`SKY_AMBIENT_LEVELS`]. The margin is
/// narrower than [`SKY_AMBIENT_FIT_APART`]'s, blue being the tight channel of
/// the three. The `x` lane is unheld on a device
/// (`docs/backlog/rendering-atmosphere-gaps.md`).
const SKY_AMBIENT_LANE_APART: f32 = 2.5;

/// Where the wall bands are read, in fractions of the frame's extent.
///
/// Three columns across the frame's middle row, [`ATMOSPHERE_BANDS`]' shape
/// without its rows: the wall is one flat quad of one albedo under a term that
/// reads the normal and nothing else, so all three predict the same number, and
/// what spreading them buys is that a frame lit unevenly — by any of the things
/// this fixture refuses — misses at one band even where it happened to be right
/// at another.
const SKY_AMBIENT_WALL_BANDS: [(f32, f32); 3] = [(0.25, 0.5), (0.5, 0.5), (0.75, 0.5)];

/// **The sky's ambient row lights a surface whose normal is not the floor's**,
/// which is what puts one of the row's horizontal lanes in front of a
/// measurement for the first time on a device.
///
/// [`an_atmospheres_ambient_rows_light_a_floor`]'s claim at a second normal.
/// Every pixel that test measures faces `+Y`, so `sky_irradiance`'s
/// `dot(sh, float4(N, 1))` multiplies the row's `x` and `z` lanes by zero and
/// only the `y` lane and the constant band reach the frame.
/// `crcbl::screenshot::sky_ambient_wall_forward` is the same room, the same
/// refusals and the same colourless sun from a pose that fills the frame with
/// `crcbl::screenshot::SKY_AMBIENT_WALL_FACE` instead, whose normal is `+Z` —
/// so the band's prediction is a lane the floor could not move.
///
/// Three claims, in the order they are asserted:
///
/// 1. **The lane is observable**: zeroing the row's two horizontal lanes moves
///    the host's own prediction of this band by [`SKY_AMBIENT_LANE_APART`] at
///    least, in every channel, on the host and before a frame is drawn.
///    Without it the comparison below would pass on a device that never read
///    them, which is exactly what the floor pose does.
/// 2. **The frame is the LUT's projection at that normal**, absolutely, at
///    [`SKY_AMBIENT_WALL_BANDS`] on three channels and to
///    [`SKY_AMBIENT_LEVELS`] — the same forward model, with the wall's albedo
///    and normal where the floor's were.
/// 3. **And the same room with no atmosphere is black**, on
///    [`SKY_AMBIENT_DARK`]'s terms, which is what says the term arrived from
///    the sky.
///
/// **Shown red by sabotage** (2026-09-06, radv). `crcbl_render::forward`'s
/// `PresentedSky::new` was changed to swap lanes `x` and `z` of every band of
/// `view.irradiance()` before storing it — this sun's `x` lane is zero, so the
/// swap is what a device that read the wrong horizontal lane would draw — and
/// this reported `the wall band at (64, 96) measures 35.00 on red and the
/// host's own SkyView::irradiance at this face's normal predicts 24.49, a miss
/// of 10.51 level(s) against a budget of 1`. The same run of
/// [`an_atmospheres_ambient_rows_light_a_floor`] stayed green at its usual 0.27
/// levels, which is the half of the sabotage that says this band observes a
/// lane the floor's could not. Restored, and the re-run agreed to 0.49 levels.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn an_atmospheres_ambient_rows_light_a_wall() {
    crcbl_core::log::init_logging();

    let wall = probe_face(crcbl::screenshot::SKY_AMBIENT_WALL_FACE);
    let view = crcbl::screenshot::atmosphere_view(SKY_AMBIENT_WALL_SUN);
    let marched = view.irradiance();
    // The same rows with the horizontal lanes gone: what the frame would
    // predict if `sky_irradiance` reached neither, which is what every band of
    // the floor fixture measures.
    let mut upright = marched;
    for band in [&mut upright.sh_r, &mut upright.sh_g, &mut upright.sh_b] {
        band[0] = 0.0;
        band[2] = 0.0;
    }
    for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
        let predicted = predicted_sky_ambient_channel(&marched, &wall, channel);
        let flattened = predicted_sky_ambient_channel(&upright, &wall, channel);
        let apart = (predicted - flattened).abs();
        assert!(
            apart > SKY_AMBIENT_LANE_APART,
            "this sun's LUT predicts {predicted:.2} on {name} at this wall and its own row with \
             the `x` and `z` lanes zeroed {flattened:.2}, {apart:.2} level(s) apart against \
             {SKY_AMBIENT_LANE_APART} — a band this close together is a band a device that \
             never read a horizontal lane would satisfy, and reading one is what this fixture \
             is for"
        );
    }

    let frame = |atmosphere| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                crcbl::screenshot::sky_ambient_wall_forward(device, queue, format, atmosphere)
                    .map(scene_referred)
            })
            .unwrap_or_else(|why| {
                panic!("a GPU backend opens for the sky-ambient wall scene: {why}")
            });
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let lit = frame(Some(crcbl::screenshot::atmosphere_sky(
        SKY_AMBIENT_WALL_SUN,
    )));
    let unlit = frame(None);

    let mut worst = 0.0f32;
    let mut darkest = 0.0f32;
    for (across, down) in SKY_AMBIENT_WALL_BANDS {
        let at = (
            (across * EXTENT.0 as f32) as u32,
            (down * EXTENT.1 as f32) as u32,
        );
        for (name, channel) in [("red", 0), ("green", 1), ("blue", 2)] {
            let measured = block_channel(&lit, at, PROBE_BAND, channel);
            let predicted = predicted_sky_ambient_channel(&marched, &wall, channel);
            let miss = (measured - predicted).abs();
            worst = worst.max(miss);
            assert!(
                miss <= SKY_AMBIENT_LEVELS,
                "the wall band at {at:?} measures {measured:.2} on {name} and the host's own \
                 `SkyView::irradiance` at this face's normal predicts {predicted:.2}, a miss of \
                 {miss:.2} level(s) against a budget of {SKY_AMBIENT_LEVELS} — the horizontal \
                 lanes of the row the frame block carries are not this LUT's, or this frame \
                 drew something other than the wall here"
            );

            let dark = block_channel(&unlit, at, PROBE_BAND, channel);
            darkest = darkest.max(dark);
            assert!(
                dark <= SKY_AMBIENT_DARK,
                "the same band of the same room with no atmosphere measures {dark:.2} on \
                 {name} against {SKY_AMBIENT_DARK} — something other than the sky is lighting \
                 this wall, and the agreement above is not about the sky's rows at all"
            );
        }
    }

    eprintln!(
        "crcbl render e2e: sky ambient wall — the frame and `SkyView::irradiance` at the {} \
         agree to {worst:.2} level(s) at worst over {} bands and all three channels, where the \
         same row with its `x` and `z` lanes zeroed would predict {:.2}, {:.2} and {:.2} \
         against the LUT's {:.2}, {:.2} and {:.2}; with no atmosphere the brightest of the same \
         bands reads {darkest:.2}",
        wall.name,
        SKY_AMBIENT_WALL_BANDS.len(),
        predicted_sky_ambient_channel(&upright, &wall, 0),
        predicted_sky_ambient_channel(&upright, &wall, 1),
        predicted_sky_ambient_channel(&upright, &wall, 2),
        predicted_sky_ambient_channel(&marched, &wall, 0),
        predicted_sky_ambient_channel(&marched, &wall, 1),
        predicted_sky_ambient_channel(&marched, &wall, 2),
    );
}
