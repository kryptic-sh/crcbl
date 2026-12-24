//! Screen-space reflection scenes and sky fallback on missed rays,
//! held to their goldens and cross-path parity.

use crcbl::screenshot::{OffscreenSetup, Scene};
use crcbl_golden::Image;
use crcbl_render::RenderEffects;

use super::{
    EXTENT, Offscreen, SUITE, block_channel, channel_order, draw_scene_and_match_its_golden,
    draw_scene_on_every_geometry_path,
};

/// The anti-vacuity floor for [`Scene::Ssr`].
///
/// The frame is one flat floor, one flat-faced pyramid and the clear behind
/// them, so most of its colours are the two shading gradients — comfortably past
/// this, and far enough past that a smoother gradient will not walk into it. What
/// it separates is a frame in which nothing drew.
const MIN_COLORS_SSR: usize = 32;

/// The half-extent of each band [`Scene::Ssr`] is measured over, in pixels.
///
/// [`AO_BAND`]'s size, and it has to fit inside the reflection: the reflected
/// pyramid is foreshortened to a wedge about forty-five pixels wide where
/// [`SSR_BAND_ROW`] cuts it, so a ten-pixel block centred on the frame's axis has
/// most of twenty pixels of margin on each side.
const SSR_BAND: (u32, u32) = (5, 5);

/// The row every band of [`Scene::Ssr`] sits on.
///
/// **One row for all three, and that is what the claim rests on.** The camera
/// looks along the plane `x = 0` at a floor whose normal is `+Y`, so three points
/// on one row of that floor are at the same view depth, carry the same normal,
/// and — `screenshot`'s `ssr_sun` having no X component — take exactly the same
/// direct light, the same ambient and the same specular sheen. The reflection is
/// the only term left that can separate the middle of the row from its ends.
///
/// A few rows below the pyramid's base, which lands near row 121: far enough that
/// the block is clear of the contact edge and of the occlusion pass's own
/// darkening, near enough that the reflection is still most of its own width.
const SSR_BAND_ROW: u32 = 128;

/// How far to each side of the frame's axis the two control bands sit, in pixels.
///
/// Past the reflection's own edge at [`SSR_BAND_ROW`] — which is about
/// twenty-three pixels out — by more than the band's own half-width, so no pixel
/// of a control band is a pixel of the reflection.
const SSR_ASIDE: u32 = 40;

/// Which channel [`Scene::Ssr`]'s bands are read on: **red**.
///
/// The floor is the cube's green `+Y` face through the tinted material row, whose
/// factor is `[0.15, 0.45, 1.0]` — so the floor has very little red — and the
/// pyramid it reflects is bright in every channel. Reading red is therefore
/// reading how much of the pyramid is in the floor, where the mean of three
/// channels reads that diluted by two the floor already owns.
///
/// It is the same claim either way and this is the sharper instrument: the frame
/// this was set against measures the mean a fourteenth up under the pyramid and
/// the red channel a third up.
const SSR_CHANNEL: usize = 0;

/// How much redder the floor under the pyramid must be than the floor beside it.
///
/// [`AO_RATIO`]'s shape, and a larger number because the effect is larger: a
/// reflection replaces a share of what a surface shows with the colour of
/// something else, where occlusion scales one term of it. The frame this was set
/// against measures about `1.34`, so this is a floor with margin over it and far
/// over the single-digit drift `crcbl_golden::Tolerance::RASTERISER` was measured
/// for.
///
/// What it separates is real, and it is the list the design asks a fixture to
/// fail: a pass that wrote nothing, one that wrote a constant, and one whose ray
/// direction is inverted all leave the three bands equal — the last because a ray
/// turned into the surface crosses it at the first tap and reflects every floor
/// pixel into itself, which brightens the whole floor and moves no ratio.
const SSR_RATIO: f32 = 1.15;

/// How far above the clear the control bands must measure, on the red channel.
///
/// [`AO_LIT_FLOOR`]'s job in [`SSR_CHANNEL`]'s units: a frame that drew nothing
/// has every band equal to the clear, and a ratio between equal numbers says
/// nothing. Smaller than that constant because the floor is deliberately poor in
/// red — it measures about `64` against a clear of `29`.
const SSR_LIT_FLOOR: f32 = 10.0;

/// The rows of [`Scene::Ssr`] the stepping is measured down, and the half-width
/// of the row averaged at each of them.
///
/// Inside the reflected pyramid at every one of them: it starts a few rows under
/// the base, where [`SSR_BAND_ROW`] already sits, and ends before the wedge
/// narrows past this width. Ten pixels either side of the axis rather than
/// [`SSR_BAND`]'s five, because what is measured here is a difference *between*
/// rows and a wider row is a quieter estimate of each.
const SSR_STEP_ROWS: std::ops::Range<u32> = 122..150;

/// The half-width of each of those rows — see [`SSR_STEP_ROWS`].
const SSR_STEP_HALF: u32 = 10;

/// How much the reflection may bend from one row of [`SSR_STEP_ROWS`] to the
/// next, in levels of [`SSR_CHANNEL`], averaged down the band.
///
/// **The march's stepping, in one number.** A ray's crossing lands on whichever
/// tap the walk happened to reach, so the reflected colour quantises and the
/// band alternates by several levels from one row to the next — visible in the
/// review frame, and the artefact `ssr_blur.slang` exists to remove. The
/// measurement is a *second* difference along the column, so a reflection that
/// merely fades down the band scores zero and only the alternation counts.
///
/// The frame this was set against measures 2.8 with the kernel as it stands and
/// 17.7 with the kernel cut down to its centre tap — which is the same composite
/// with no filter in it, and is the picture the slice before this one drew. At
/// the review extent the same pair reads 3.5 against 13.2. This sits between
/// them with room on both sides at either extent.
const SSR_STEP_LIMIT: f32 = 8.0;

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_ssr_scene_reflects_its_pyramid_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Ssr,
        "ssr",
        EXTENT,
        MIN_COLORS_SSR,
        the_floor_reflects_the_pyramid_and_only_under_it,
    );
}

/// **Every reduced march still reflects the pyramid, and only under it** —
/// at each share a quality tier writes below full resolution.
///
/// The golden above holds the full-resolution frame. Below it a working pixel
/// stands for a block of the floor, and the composite rebuilds the frame from
/// the smaller image; what has to survive that is the scene's one claim, read
/// by the same check. Each frame must also differ from the full-resolution
/// one, or the share never reached the march and the check proved nothing
/// about it.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn every_reduced_march_still_reflects_the_pyramid_and_only_under_it() {
    crcbl_core::log::init_logging();
    let frame = |share: f32| {
        crcbl::render::r_ssr_resolution
            .set(&crcbl::console::Value::Float(share))
            .expect("every tier's share is in the variable's range");
        let setup = OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, |device, queue, format| {
            crcbl::screenshot::ssr_forward(
                device,
                queue,
                format,
                crcbl::render::Sky::NONE,
                RenderEffects::DEFAULT_STACK,
            )
        })
        .unwrap_or_else(|why| panic!("a GPU backend opens for the ssr scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let full = frame(1.0);
    for share in [0.75, 0.5, 0.25] {
        let reduced = frame(share);
        eprintln!("crcbl render e2e: ssr at a march share of {share}");
        the_floor_reflects_the_pyramid_and_only_under_it(&reduced);
        assert_ne!(
            reduced.pixels(),
            full.pixels(),
            "a march at {share} drew the full-resolution frame, so the share never reached it"
        );
    }
}

/// How bright the pole this test lights its sky with is.
///
/// Large, and in red alone. The reflection reaches the floor through a Fresnel
/// term that is a fraction even at this scene's grazing angle, and the floor is
/// deliberately poor in red — [`SSR_CHANNEL`] says why — so a modest sky would
/// arrive as a level or two and be indistinguishable from the rasteriser's own
/// drift. Red alone for the same reason the fog tests scatter red: it puts the
/// whole of the effect in the channel every other constant here is measured on.
const SKY_POLE: f32 = 12.0;

/// How many levels of [`SSR_CHANNEL`] the sky must add to a missed ray before
/// this test believes the fallback reached it.
///
/// The run this was set against measures **12.0** with a sky bright above, and
/// **0.0** both with no sky and with the same sky turned upside down — so this
/// sits at half the effect with the two ways of being wrong pinned at zero. It
/// is also well above `crcbl_golden::Tolerance::RASTERISER`'s single-digit
/// drift, which is what a difference between two frames of one scene has to
/// clear to mean anything.
const SKY_FALLBACK_FLOOR: f32 = 6.0;

/// How much a **missed** ray may move when there is no environment for it to
/// fall back to.
///
/// The march finds nothing off the floor beside the pyramid, the probe volume
/// in this scene is empty, and a black sky adds nothing to an empty volume — so
/// switching the reflection pass on and off must leave those bands where they
/// are. `RASTERISER`'s drift is what this allows and nothing more; the run this
/// was set against measures exactly zero.
const SKY_UNTOUCHED: f32 = 2.0;

/// The least a sky lit only **below** the horizon may add to a **fully rough**
/// floor whose rays leave it upward.
///
/// The mirror floor's rays see next to none of that sky — its row of
/// `crcbl_shaders::sky_prefilter`'s table gives the opposite pole a share
/// under a hundredth at the band — and the roughest row gives it an eighth.
/// Half of the 17.1 on radv and 17.0 on lavapipe the sweep of 2026-08-29
/// measured, so a rasteriser's own drift cannot cross it, while every wrong
/// reading of the sky table — its mirror row, its axes swapped, the one
/// mirror direction — lands at the mirror floor's own single digits.
const ROUGH_SKY_BELOW_FLOOR: f32 = 8.0;

/// The most that same sky may add to the rough floor, which is the `DFG`
/// pair's claim: `f0 · scale + bias` at the band's grazing `N·V` on the
/// roughest row is under a third of Schlick along the one reflected
/// direction, and the environment scaled by Schlick measured 74.1 on radv and
/// 73.9 on lavapipe before the pair replaced it. Twice the pair's own
/// measurement and under half of Schlick's, so the split-sum's second half
/// being dropped for Schlick — or the pair read at roughness zero, whose row
/// is Schlick — fails here while the sky half stays untouched.
const ROUGH_SKY_BELOW_CEILING: f32 = 35.0;

/// **The sky is the environment a missed ray falls back to**, and it is read
/// along the ray rather than applied as a constant.
///
/// Topic 43 §8 ranks a sky above scenery for exactly
/// this: the environment SSR falls back to and the ambient a metal needs are
/// one term. The ambient half landed first; this is the reflection half.
///
/// **The comparison is between the pass being on and off, not between two
/// skies.** A sky lights the ambient term as well, and this floor's normal
/// points the same way its reflected rays go, so switching a sky on brightens
/// it twice over for two unrelated reasons. Inside one pair the ambient is
/// identical and cancels, and what is left is the reflection alone.
///
/// Three pairs, and each answers a different way of being wrong:
///
/// * **No sky.** A missed ray has nothing to fall back to here — the probe
///   volume is empty — so the pass must move these bands by nothing. A
///   fallback that returned a constant, or read uninitialised rows, fails here
///   and nowhere else.
/// * **Bright above.** The floor's rays leave it upward, so the fallback must
///   arrive. A block that declared the rows and never read them fails here.
/// * **Bright below.** The same radiance, pointed where these rays do not
///   look. A `sky_prefiltered` that collapsed the gradient to an average of
///   its bands, or took the two poles in the wrong order, brightens this pair
///   instead of leaving it alone; both were run against its predecessor
///   `sky_radiance` and both fail here.
///
/// **A fourth pair, on a fully rough floor, is what sees the lobe.** The
/// fallback reads the sky through `crcbl_shaders::sky_prefilter`'s table at the
/// surface's roughness, and a mirror reads the gradient itself — so the three
/// pairs above pass on a fallback that ignored roughness altogether. The rough
/// floor under the sky lit *below* is where the two differ in kind: the
/// mirror's upward rays see nothing of it, and the roughest lobe, which
/// reaches across the horizon, does. A table read at the wrong axis, at
/// roughness zero, or not at all fails here and nowhere else.
///
/// **The same pair has a ceiling, and that is the `DFG` half.** What the rough
/// floor takes of that sky is the prefiltered gradient scaled by
/// `f0 · scale + bias` at its grazing `N·V`, and on the roughest row that pair
/// is well under Schlick along one direction — [`ROUGH_SKY_BELOW_CEILING`]
/// says by how much. A pass that scaled by Schlick again passes the floor and
/// fails the ceiling.
///
/// **And the same mirror turned into a ceiling is what sees the ground arm.**
/// Every ray the floor reflects leaves it upward, so the branch that picks the
/// ground below the horizon is never the right answer for any pixel of it — a
/// shader that dropped that branch and always took the zenith renders all four
/// floor pairs correctly. `crcbl::screenshot::ssr_ceiling_forward` is the same
/// frame turned half a turn about the view axis, so the bands land on the same
/// pixels and the two skies swap roles: there the sky lit below must arrive and
/// the sky lit above must not.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_missed_reflection_falls_back_to_the_sky_along_its_own_ray() {
    crcbl_core::log::init_logging();

    type Build = fn(
        &dyn crcbl::hal::Device,
        crcbl::hal::QueueHandle,
        crcbl::hal::Format,
        crcbl::render::Sky,
        RenderEffects,
    )
        -> Result<crcbl::screenshot::ForwardScene, crcbl::screenshot::OffscreenError>;
    let frame = |build: Build, sky: crcbl::render::Sky, effects| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                build(device, queue, format, sky, effects)
            })
            .unwrap_or_else(|why| panic!("a GPU backend opens for the ssr scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    // The floor beside the pyramid, where `the_floor_reflects_the_pyramid_and_
    // only_under_it` establishes the march finds nothing. Both sides averaged:
    // the scene is symmetric about the axis and one number is quieter than two.
    let missed = |image: &Image| {
        let axis = EXTENT.0 / 2;
        let band =
            |column: u32| block_channel(image, (column, SSR_BAND_ROW), SSR_BAND, SSR_CHANNEL);
        (band(axis - SSR_ASIDE) + band(axis + SSR_ASIDE)) / 2.0
    };

    let pole = crcbl::math::Vec3::new(SKY_POLE, 0.0, 0.0);
    let dark = crcbl::math::Vec3::ZERO;
    // A horizon of zero in both, so the only thing separating the two skies is
    // which pole is lit — and so a ray that looks along the horizon gets
    // nothing from either, which is what makes the pair a clean contrast.
    let above = crcbl::render::Sky {
        zenith: pole,
        horizon: dark,
        ground: dark,
    };
    let below = crcbl::render::Sky {
        zenith: dark,
        horizon: dark,
        ground: pole,
    };

    let with_reflections = RenderEffects::DEFAULT_STACK;
    let without = RenderEffects::DEFAULT_STACK.difference(RenderEffects::REFLECTIONS);
    let contribution = |build: Build, sky| {
        missed(&frame(build, sky, with_reflections)) - missed(&frame(build, sky, without))
    };

    let mirror: Build = crcbl::screenshot::ssr_forward;
    let rough: Build = crcbl::screenshot::ssr_rough_floor_forward;
    let unlit = contribution(mirror, crcbl::render::Sky::NONE);
    let from_above = contribution(mirror, above);
    let from_below = contribution(mirror, below);
    let rough_unlit = contribution(rough, crcbl::render::Sky::NONE);
    let rough_from_above = contribution(rough, above);
    let rough_from_below = contribution(rough, below);
    let ceiling: Build = crcbl::screenshot::ssr_ceiling_forward;
    let ceiling_from_above = contribution(ceiling, above);
    let ceiling_from_below = contribution(ceiling, below);
    eprintln!(
        "crcbl render e2e: ssr sky fallback — no sky {unlit:.1}, bright above {from_above:.1}, \
         bright below {from_below:.1}; rough floor: no sky {rough_unlit:.1}, bright above \
         {rough_from_above:.1}, bright below {rough_from_below:.1}; ceiling: bright above \
         {ceiling_from_above:.1}, bright below {ceiling_from_below:.1}"
    );

    assert!(
        unlit.abs() <= SKY_UNTOUCHED,
        "with no sky and an empty probe volume the reflection pass moved a missed ray by \
         {unlit:.1}, so it is compositing something that is not an environment"
    );
    assert!(
        from_above >= SKY_FALLBACK_FLOOR,
        "a sky bright above added only {from_above:.1} to a floor whose rays leave it upward, so \
         the fallback is not reaching a missed ray"
    );
    assert!(
        from_above > from_below + SKY_FALLBACK_FLOOR,
        "a sky bright above added {from_above:.1} and the same sky turned upside down added \
         {from_below:.1}; these rays look up, so a fallback that read its direction would not \
         confuse the two"
    );

    // The rough floor: the same three skies, and the one that separates a lobe
    // from a mirror is the sky lit below.
    assert!(
        rough_unlit.abs() <= SKY_UNTOUCHED,
        "with no sky the reflection pass moved a missed ray off the rough floor by \
         {rough_unlit:.1}, so a fully rough surface is compositing something that is not an \
         environment"
    );
    assert!(
        rough_from_below >= ROUGH_SKY_BELOW_FLOOR,
        "a sky lit only below the horizon added {rough_from_below:.1} to a fully rough floor, \
         against {from_below:.1} on the mirror one. The roughest lobe reaches across the \
         horizon and the table's `W_opposite` says how far; a fallback that read the table at \
         roughness zero, along the mirror direction alone, or not at all leaves this at the \
         mirror's zero"
    );
    assert!(
        rough_from_below <= ROUGH_SKY_BELOW_CEILING,
        "a sky lit only below the horizon added {rough_from_below:.1} to a fully rough floor, \
         more than the `DFG` pair at a grazing N·V on the roughest row allows; the environment \
         is being scaled by Schlick along one direction, or by the pair's roughness-zero row, \
         which is the same number"
    );

    // The ceiling: the mirror pairs with the poles' roles swapped.
    assert!(
        ceiling_from_below >= SKY_FALLBACK_FLOOR,
        "a sky bright below added only {ceiling_from_below:.1} to a ceiling whose rays leave it \
         downward, so the fallback's arm below the horizon is not reading the ground"
    );
    assert!(
        ceiling_from_below > ceiling_from_above + SKY_FALLBACK_FLOOR,
        "a sky bright below added {ceiling_from_below:.1} to the ceiling and the same sky turned \
         upside down added {ceiling_from_above:.1}; these rays look down, so a fallback that read \
         its direction would not confuse the two"
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_ssr_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path(
        Scene::Ssr,
        "ssr",
        MIN_COLORS_SSR,
        the_floor_reflects_the_pyramid_and_only_under_it,
    );
}

/// [`Scene::Ssr`]'s claim: **the floor carries the pyramid's colour directly
/// below the pyramid, and not on either side of it.**
///
/// **The golden cannot make this claim and no golden ever could**, and the
/// design says so in as many words: a march has no denominator, so a golden here
/// is a review aid and the real check is a structural ratio between blocks of one
/// frame. A reflection pass that returned zero everywhere draws a perfectly
/// plausible frame — a polished floor is a plausible matt floor — and would be
/// blessed without comment. So would one that added a constant, which is a floor
/// a shade brighter.
///
/// Three bands on [`SSR_BAND_ROW`], all on the same flat floor:
///
/// * the frame's own axis, where the reflected pyramid is;
/// * [`SSR_ASIDE`] pixels to each side of it, where the same ray finds nothing
///   and the reflection is correctly zero.
///
/// **The two controls are on opposite sides, and that is not symmetry for its own
/// sake.** A ray inverted in the plane of the surface reflects what is on the far
/// side of the pixel from the real answer, so a one-sided claim could be
/// satisfied by a frame whose bright band is in the wrong place. Asserting the
/// dark side as well as the bright one leaves no arrangement that passes but the
/// intended one — and the two controls are exactly equal in the frame this was
/// set against, which is the symmetry `ssr_sun` was given no X component for.
fn the_floor_reflects_the_pyramid_and_only_under_it(image: &Image) {
    let band = |column: u32| block_channel(image, (column, SSR_BAND_ROW), SSR_BAND, SSR_CHANNEL);
    let axis = EXTENT.0 / 2;
    let under = band(axis);
    let aside = [
        ("-X", band(axis - SSR_ASIDE)),
        ("+X", band(axis + SSR_ASIDE)),
    ];
    eprintln!(
        "crcbl render e2e: ssr — under the pyramid {under:.1}, floor beside it {:.1} and {:.1}",
        aside[0].1, aside[1].1
    );
    for (side, plain) in aside {
        assert!(
            plain * SSR_RATIO < under,
            "the floor under the pyramid must carry unmistakably more of its colour than the \
             floor {side} of it at the same depth, same normal, same material and same light: \
             {under:.1} against {plain:.1} — that is not a reflection"
        );
    }
    // The controls are lit *floor*, not an unpainted frame the reflection is
    // bright against. Without this the ratios above are satisfiable by a scene
    // that drew nothing at all.
    let clear = block_channel(image, (2, 2), (2, 2), SSR_CHANNEL);
    for (side, plain) in aside {
        assert!(
            plain > clear + SSR_LIT_FLOOR,
            "the {side} band measures {plain:.1} against a clear of {clear:.1}, so there is no \
             lit floor here for a reflection to be a reflection on"
        );
    }
    the_reflection_does_not_step_down_the_band(image);
}

/// [`Scene::Ssr`]'s second claim: **the reflection does not step from one row of
/// the floor to the next.**
///
/// `ssr.slang` walks a fixed pixel stride and takes the first crossing it finds,
/// so the reflected colour quantises to whichever tap the walk reached — and
/// consecutive rows of the floor, whose rays differ only slightly, land on
/// different taps. The band alternates by several levels row to row as a result.
/// `ssr_blur.slang` is what removes it, and this is the number that says so.
///
/// **A second difference rather than a first**, because the reflection is
/// genuinely a gradient down the band: it fades as the reflected pyramid recedes,
/// and a first difference would measure that fade rather than the stepping. The
/// second difference of a straight ramp is zero, so what is left is the bend —
/// which is the alternation and nothing else.
///
/// **No golden could make this claim**, on the ratio above's terms and one more:
/// the alternation is a few levels on a floor that is already a gradient, and it
/// sat in the reference for as long as the unfiltered march did. It is also why
/// every other claim on this scene averages a block: block averaging is exactly
/// what hides this, so a measurement down single rows is the only one that can
/// see it.
fn the_reflection_does_not_step_down_the_band(image: &Image) {
    let axis = EXTENT.0 / 2;
    let rows: Vec<f32> = SSR_STEP_ROWS
        .map(|row| row_channel(image, (axis, row), SSR_STEP_HALF, SSR_CHANNEL))
        .collect();
    let bends: Vec<f32> = rows
        .windows(3)
        .map(|three| (three[0] - 2.0 * three[1] + three[2]).abs())
        .collect();
    #[allow(clippy::cast_precision_loss)]
    let mean = bends.iter().sum::<f32>() / bends.len() as f32;
    let worst = bends.iter().fold(0.0f32, |worst, bend| worst.max(*bend));
    eprintln!(
        "crcbl render e2e: ssr — the reflection bends {mean:.2} level(s) per row down the band \
         and {worst:.1} at worst, over {} row(s)",
        rows.len()
    );
    assert!(
        mean < SSR_STEP_LIMIT,
        "the reflection alternates by {mean:.2} level(s) from one row to the next, against a \
         limit of {SSR_STEP_LIMIT} — the march's stepping is in the frame and nothing filtered \
         it out"
    );
}

/// The mean of one channel across a single row, `half` pixels either side of
/// `at`.
///
/// [`block_channel`] with the vertical extent taken away, and a function of its
/// own because that one averages at least two rows — which is the whole of what
/// [`the_reflection_does_not_step_down_the_band`] must not do.
fn row_channel(image: &Image, at: (u32, u32), half: u32, index: usize) -> f32 {
    let mut total = 0.0f32;
    let mut count = 0u32;
    for x in at.0.saturating_sub(half)..(at.0 + half).min(EXTENT.0) {
        let pixel = image.pixel(x, at.1).expect("inside the frame");
        total += f32::from(pixel[index]);
        count += 1;
    }
    assert!(count > 0, "an empty row measures nothing");
    total / count as f32
}
