//! Console-variable knob tests for the occlusion chain: technique
//! selection, intensity scaling and radius clamping.

use super::harness::{
    BENT_OPEN_COLUMN, Chain, EXTENT, FOV_Y, HALO_LINE_Y, Knobs, LINE_Y, MIN_SWING, NEAR,
    OCCLUSION_EXTENT, PLATE_COLUMNS, PLATE_LIFT, RADIUS, Run, SILHOUETTE_SKIP, Technique,
    UNOCCLUDED, WALL_Z, WINDOW, depth_image, depth_of, lifted_depth, plateaus, run_passes,
};
use crate::harness::Headless;
use crcbl::hal::Features;
use crcbl::render::Projection;

/// The levels the cheap tier must darken the plate's band by, at least.
///
/// **Swept before it was fixed** — see
/// [`the_cheap_tier_occludes_the_band_and_reports_no_direction`], whose header
/// carries the 2026-09-04 readings. Its darkest column sits 28 levels under
/// [`UNOCCLUDED`], and this is half of that.
///
/// [`the_cheap_tier_occludes_the_band_and_reports_no_direction`]: fn@the_cheap_tier_occludes_the_band_and_reports_no_direction
const MIN_CHEAP_OCCLUSION: u8 = 14;

/// The levels the two techniques' bands must differ by somewhere.
///
/// Anti-vacuity for the technique selector, and swept on the same day for the
/// same reason: the two disagree by 52 levels at their furthest apart, and this
/// is half of that. It bounds a *difference* and never says which of them is
/// darker, because which one is right at a given column is the question the
/// comparison exists to put to a person rather than to an assertion.
const MIN_TECHNIQUE_GAP: u8 = 25;

/// The full-resolution columns the intensity curve is measured over.
///
/// The falloff [`the_blurred_occlusion_falloff_does_not_terrace`] reads, in the
/// reconstruction's own pixels rather than the gather's: [`SILHOUETTE_SKIP`]
/// columns of the pair's grid past the plate's edge, then [`WINDOW`] of them,
/// each multiplied up by `crcbl_shaders::ssao::RESOLUTION_DIVISOR`. The skip is
/// there for that constant's reason — the columns inside the filters' footprint
/// of the silhouette are a different measurement — and the window is wide
/// enough that the curve is checked across most of the falloff's range rather
/// than at one visibility.
const INTENSITY_COLUMNS: core::ops::Range<u32> = PLATE_COLUMNS.end
    + SILHOUETTE_SKIP * crcbl::shaders::ssao::RESOLUTION_DIVISOR
    ..PLATE_COLUMNS.end + (SILHOUETTE_SKIP + WINDOW) * crcbl::shaders::ssao::RESOLUTION_DIVISOR;

/// How far a reconstructed level may sit from the power curve the intensity
/// asked for, in 8-bit levels.
///
/// **The measurement is per column against a prediction**, not a direction: the
/// shader raises the visibility it reconstructed to the exponent, so the
/// unoccluded-by-`INTENSITY_DEFAULT` reading at a column predicts every other
/// reading at that column exactly, up to what the channel can hold. Two
/// roundings are in that comparison — the reading the prediction is made from
/// and the reading it is compared against — and the first is amplified by the
/// exponent's own slope, so a couple of levels at `INTENSITY_MAX` is the floor
/// rather than a tolerance that could be tightened. Swept at [`EXTENT`] on
/// 2026-09-02, on the two drivers this machine has: the worst column of the
/// window was 2.2 levels off on radv and 2.4 on lavapipe. A curve that is the
/// wrong shape misses by tens — applying the exponent to the occlusion rather
/// than to the visibility takes the darkest column of this window to zero.
const MAX_CURVE_ERROR: f64 = 4.0;

/// The least the window's most occluded column must move between the default
/// intensity and each end of the range, in 8-bit levels.
///
/// Anti-vacuity, on [`MIN_SWING`]'s terms and it is the whole point of the test:
/// a knob that reached the shader and was thrown away would leave every reading
/// identical, and [`MAX_CURVE_ERROR`] alone passes on that frame — the curve at
/// the default predicts itself, at every intensity, exactly.
///
/// **The darkest column rather than the window's mean**, because the mean is
/// mostly wall: the exponent moves a visibility of one not at all, so a
/// statistic over the whole falloff is dominated by the columns the knob is
/// least able to move. Swept at [`EXTENT`] on 2026-09-02, on the two drivers
/// this machine has: the darkest column reads 175 at the default and moves +57
/// at `INTENSITY_MIN` and -118 at `INTENSITY_MAX`, the same on radv and on
/// lavapipe. This sits under half of the smaller of them.
const MIN_INTENSITY_SWING: f64 = 30.0;

/// **The cheap tier occludes the plate's band, leaves the open wall alone, and
/// reports no bent direction anywhere.**
///
/// `ssao_hemisphere.slang` driven through this file's own fixture with the
/// second pipeline `Passes` now builds — the same analytic prepass, the same
/// blur behind it and the same readback as
/// [`the_blurred_occlusion_falloff_does_not_terrace`], which is what makes this
/// a claim about the technique rather than about a scene written for it.
///
/// # What it asserts, and why each is not the others
///
/// * **The band past the plate's edge darkens.** A gather that compiled and
///   drew nothing — a kernel rotated into the surface, a bias that swallowed
///   every comparison, a `saturate` the wrong way round — writes
///   [`UNOCCLUDED`] everywhere and is a picture nobody would question, because
///   an unoccluded frame is what the whole chain produces when it is switched
///   off.
/// * **The open wall is exactly [`UNOCCLUDED`].** The other half of that: a
///   technique that darkens *everything* also darkens the band, and the
///   self-occlusion haze this file's [`DEPTH_BIAS_RADII`] paragraph is about is
///   precisely the failure that looks like more occlusion.
/// * **The two techniques disagree.** Anti-vacuity for the selector as a whole:
///   a `Passes::gather` whose arms were swapped, or a second pipeline built
///   from the same module, satisfies both assertions above and compares one
///   technique against itself — which is the thing
///   alcove's technique comparison exists to stop.
/// * **Every bent channel is [`BENT_NORMAL_NONE`], on every pixel.** This
///   technique measures no direction, and `mesh.slang` answers that byte with
///   the shading normal; anything else steers a frame's ambient light by a
///   direction nothing measured.
///
/// # Measured before the bounds were fixed
///
/// Swept on 2026-09-04 at [`EXTENT`] on this machine's RDNA-3 adapter (RX 7900
/// XTX, radv) and on lavapipe. Over the [`WINDOW`] columns past
/// [`SILHOUETTE_SKIP`] the cheap tier's darkest column reads 227 against
/// [`UNOCCLUDED`]'s 255 — 28 levels — and rises to 247 by the end of the
/// window, where the shipped gather runs 175 to 250 over the same columns. The
/// largest disagreement between the two anywhere in the band is 52 levels. The
/// open wall reads 255 exactly and every one of the 960×540 gathered pixels
/// carries [`BENT_NORMAL_NONE`] in all three of its direction channels, exactly.
/// The bounds below sit at half of each measured margin, and the two exact
/// readings are asserted exactly because they are exact facts rather than
/// measurements: an unoccluded pixel writes `1.0` and the sentinel is a byte the
/// blur passes through unchanged.
///
/// **The falloff is flatter than the shipped gather's, and that is the
/// technique rather than a fault.** Eight binary comparisons at fixed kernel
/// elevations resolve a shadow band in a handful of steps where a horizon
/// integral resolves it continuously — which is the trade that makes this the
/// cheap tier rather than an equal. Nothing here asserts a shape, for that reason: the terracing
/// tests in the parent module are about `ssao.slang`'s dither ladder and this one is about the
/// gather being reachable, correct at both ends and different.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_cheap_tier_occludes_the_band_and_reports_no_direction() {
    let headless = Headless::open_at_format(EXTENT, None, Features::TIMESTAMP_QUERY);
    let (width, height) = EXTENT;
    let size = (width as f32, height as f32);
    let projection = Projection::Perspective {
        fov_y: FOV_Y,
        near: NEAR,
    }
    .matrix(size.0 / size.1);

    let wall = depth_of(projection, -WALL_Z);
    let plate = lifted_depth(projection, PLATE_LIFT);
    let texels = depth_image(|x, _| {
        if PLATE_COLUMNS.contains(&x) {
            plate
        } else {
            wall
        }
    });

    let cheap = run_passes(
        &headless,
        projection,
        &texels,
        Knobs {
            technique: Technique::Hemisphere,
            ..Knobs::SPARSE
        },
        Chain::Gathered,
    );
    // The same scene through the gather that ships, for the disagreement below.
    // Two runs of one fixture rather than two fixtures: every input but the
    // pipeline is identical, so a difference between them is the technique.
    let shipped = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Gathered,
    );

    let divisor = crcbl::shaders::ssao::RESOLUTION_DIVISOR;
    // The plate's edge in the gather's own pixels, as the falloff test finds it.
    let edge = PLATE_COLUMNS.end.div_ceil(divisor);
    let start = edge + SILHOUETTE_SKIP;
    let band = |run: &Run| -> Vec<u8> {
        (0..WINDOW)
            .map(|column| run.at(start + column, LINE_Y))
            .collect()
    };
    let cheap_band = band(&cheap);
    let shipped_band = band(&shipped);
    let darkest = *cheap_band.iter().min().expect("a non-empty band");
    let open = cheap.at(BENT_OPEN_COLUMN / divisor, LINE_Y);
    let apart = cheap_band
        .iter()
        .zip(&shipped_band)
        .map(|(here, there)| here.abs_diff(*there))
        .max()
        .expect("a non-empty band");

    // The whole channel and not a sample of it: a technique that reported a
    // direction on the silhouette alone would pass a spot check anywhere else,
    // and `mesh.slang` reads every pixel.
    let mut off_sentinel = 0u8;
    let mut off_at = (0u32, 0u32);
    for y in 0..OCCLUSION_EXTENT.1 {
        for x in 0..OCCLUSION_EXTENT.0 {
            let at = cheap.texel(x, y);
            for channel in 1..4 {
                let away =
                    cheap.image[at + channel].abs_diff(crcbl::shaders::ssao::BENT_NORMAL_NONE);
                if away > off_sentinel {
                    off_sentinel = away;
                    off_at = (x, y);
                }
            }
        }
    }

    match cheap.pass("ssao") {
        Some(ns) => eprintln!(
            "{suite}: the cheap tier's gather took {ns} ns over a {width}×{height} scene \
             gathered at {gather}×{rows}; its band past the plate runs {darkest}..={last} where \
             the shipped gather runs {shipped_darkest}..={shipped_last}",
            suite = crate::SUITE,
            gather = OCCLUSION_EXTENT.0,
            rows = OCCLUSION_EXTENT.1,
            last = cheap_band.last().expect("a non-empty band"),
            shipped_darkest = shipped_band.iter().min().expect("a non-empty band"),
            shipped_last = shipped_band.last().expect("a non-empty band"),
        ),
        None => eprintln!(
            "{suite}: this device has no timestamp query, so the cheap tier's gather is untimed \
             here; its band past the plate runs {darkest}..={last}",
            suite = crate::SUITE,
            last = cheap_band.last().expect("a non-empty band"),
        ),
    }

    assert!(
        UNOCCLUDED - darkest >= MIN_CHEAP_OCCLUSION,
        "the cheap tier's darkest column past the plate's edge is {darkest} against \
         {UNOCCLUDED:#04x} unoccluded, a darkening of {} levels where {MIN_CHEAP_OCCLUSION} is \
         the bound — so `ssao_hemisphere.slang` measured no occlusion where a plate stands in \
         front of a wall, which is the frame the whole chain draws when it is switched off. The \
         window is {}.",
        UNOCCLUDED - darkest,
        plateaus(&cheap_band)
    );
    assert_eq!(
        open, UNOCCLUDED,
        "the cheap tier darkened open wall at column {BENT_OPEN_COLUMN} to {open}, where nothing \
         within {RADIUS} of that pixel occludes it. That is the self-occlusion haze a threshold \
         comparison draws over every flat wall, and `ssao_hemisphere.slang`'s DEPTH_BIAS_RADII \
         is the whole of what stands between the frame and it."
    );
    assert!(
        apart >= MIN_TECHNIQUE_GAP,
        "the two techniques' bands are never more than {apart} levels apart, where \
         {MIN_TECHNIQUE_GAP} is the bound — so the second pipeline draws what the first one \
         does, and a comparison between them shows one picture twice.\n\
         \x20 cheap: {cheap_band:?}\n\
         \x20 shipped: {shipped_band:?}"
    );
    assert_eq!(
        off_sentinel,
        0,
        "the cheap tier wrote a bent-direction channel at {off_at:?} that is {off_sentinel} \
         level(s) off {sentinel:#04x}, so it reported a direction it cannot have measured and \
         `mesh.slang` will steer that pixel's ambient light by it",
        sentinel = crcbl::shaders::ssao::BENT_NORMAL_NONE,
    );

    headless.finish();
}

/// **The AO intensity must move the occlusion, along the curve it names, and
/// must not move a frame that never asked for it.**
///
/// `ssao_upsample.slang`'s `ao_intensity` is the last thing the occlusion chain
/// does: the reconstructed visibility raised to `camera.params.z`, before
/// `mesh.slang` tints it. `docs/rendering.md` is where the knob is argued
/// for — the multi-bounce tint narrowed the contrast of every occluded surface,
/// and a power is what lets a frame ask for more occlusion than the horizon
/// integral measured rather than only less.
///
/// # What is asserted, and why a direction is not enough
///
/// A test that only watched the occlusion get darker would pass on a shader
/// that multiplied by a constant, or that applied the exponent to something
/// else. So each column of the falloff is **predicted** from its own reading at
/// the default and compared against what the device wrote: the exponent is a
/// per-pixel function of the visibility, so a window spanning most of the
/// falloff's range is a window where a wrong curve cannot fit. See
/// [`MAX_CURVE_ERROR`] for the tolerance and where it comes from.
///
/// [`MIN_INTENSITY_SWING`] is the other half. The prediction at the default is
/// the reading itself, so a knob that never reached the shader satisfies the
/// curve exactly at every intensity — the check has to see the window actually
/// move before the agreement means anything.
///
/// # The unwritten block
///
/// A producer that writes nothing leaves `params.z` as the padding it used to
/// be, which reads as zero, and every visibility raised to zero is one — a
/// frame with the occlusion silently switched off. The shader answers a zero
/// with `INTENSITY_DEFAULT` instead, and this asserts the whole channel comes
/// back **byte for byte** what the default produced, which is the strongest
/// form that claim has: not "close", the same image.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_ao_intensity_scales_the_reconstructed_occlusion() {
    let headless = Headless::open_at_format(EXTENT, None, Features::TIMESTAMP_QUERY);
    let (width, height) = EXTENT;
    let size = (width as f32, height as f32);
    let projection = Projection::Perspective {
        fov_y: FOV_Y,
        near: NEAR,
    }
    .matrix(size.0 / size.1);

    // The falloff scene, which is [`the_blurred_occlusion_falloff_does_not_terrace`]'s:
    // a plate standing in front of a wall, read past its right edge. Nothing
    // here needs the halo test's second surface — the question is what happens
    // to a visibility, and this scene is where the reconstruction holds a range
    // of them.
    let wall = depth_of(projection, -WALL_Z);
    let plate = lifted_depth(projection, PLATE_LIFT);
    let texels = depth_image(|x, _| {
        if PLATE_COLUMNS.contains(&x) {
            plate
        } else {
            wall
        }
    });
    let at_intensity = |intensity: f32| {
        run_passes(
            &headless,
            projection,
            &texels,
            Knobs {
                intensity,
                ..Knobs::SPARSE
            },
            Chain::Reconstructed,
        )
    };
    let line = |run: &Run| -> Vec<u8> {
        INTENSITY_COLUMNS
            .map(|column| run.at(column, HALO_LINE_Y))
            .collect()
    };
    let mean = |line: &[u8]| -> f64 {
        line.iter().map(|level| f64::from(*level)).sum::<f64>() / line.len() as f64
    };

    let shipping = at_intensity(crcbl::shaders::ssao::INTENSITY_DEFAULT);
    let unwritten = at_intensity(0.0);
    let measured = line(&shipping);
    let base = mean(&measured);

    // Anti-vacuity before anything is predicted from it: a window of unoccluded
    // wall would satisfy every curve at once, since one raised to anything is
    // one.
    let deepest = measured
        .iter()
        .enumerate()
        .min_by_key(|(_, level)| **level)
        .map(|(step, _)| step)
        .expect("a non-empty window");
    let darkest = measured[deepest];
    let lightest = *measured.iter().max().expect("a non-empty window");
    assert!(
        lightest - darkest >= MIN_SWING,
        "the window at the default spans {darkest}..={lightest}, under the {MIN_SWING} levels \
         this measurement needs: an exponent applied to a constant visibility is a constant, so \
         there would be no curve here to check. Move {INTENSITY_COLUMNS:?} back into the plate's \
         falloff."
    );

    let mut worst = 0.0f64;
    let mut worst_at = (0.0f32, 0u32, 0u8, 0.0f64);
    let mut swings = Vec::new();
    for intensity in [
        crcbl::shaders::ssao::INTENSITY_MIN,
        crcbl::shaders::ssao::INTENSITY_MAX,
    ] {
        let run = at_intensity(intensity);
        let asked = line(&run);
        swings.push((
            intensity,
            f64::from(asked[deepest]) - f64::from(darkest),
            mean(&asked) - base,
        ));
        for (step, (measured_level, asked_level)) in measured.iter().zip(&asked).enumerate() {
            let visibility = f64::from(*measured_level) / f64::from(UNOCCLUDED);
            let predicted = visibility.powf(f64::from(intensity)) * f64::from(UNOCCLUDED);
            let error = (predicted - f64::from(*asked_level)).abs();
            if error > worst {
                worst = error;
                worst_at = (
                    intensity,
                    INTENSITY_COLUMNS.start + u32::try_from(step).expect("a window of columns"),
                    *asked_level,
                    predicted,
                );
            }
        }
    }

    eprintln!(
        "{suite}: the occlusion window {INTENSITY_COLUMNS:?} means {base:.1} at the default and \
         spans {darkest}..={lightest}; its darkest column moves {deep_min:+.0} at intensity {min} \
         and {deep_max:+.0} at {max} (the window's mean {mean_min:+.1} and {mean_max:+.1}), and \
         the worst column is {worst:.1} levels off the curve",
        suite = crate::SUITE,
        min = crcbl::shaders::ssao::INTENSITY_MIN,
        max = crcbl::shaders::ssao::INTENSITY_MAX,
        deep_min = swings[0].1,
        deep_max = swings[1].1,
        mean_min = swings[0].2,
        mean_max = swings[1].2,
    );

    assert_eq!(
        unwritten.image, shipping.image,
        "a block whose `params.z` was never written did not produce the frame the default \
         produces. Zero is what the padding this word used to be reads as, and every visibility \
         raised to zero is one — so the frame this run wrote has no occlusion in it at all. \
         `ao_intensity` in `ssao_upsample.slang` is what must answer a zero with \
         `INTENSITY_DEFAULT` rather than clamp it up to `INTENSITY_MIN`."
    );
    for (intensity, swing, _) in &swings {
        assert!(
            swing.abs() >= MIN_INTENSITY_SWING,
            "intensity {intensity} moved the window's darkest column, at {darkest}, by only \
             {swing:.0} levels — under the {MIN_INTENSITY_SWING} this test needs to be measuring \
             anything. The knob did not reach `camera.params.z`, or the reconstruction is not \
             reading it: every other assertion here passes on a frame the intensity never \
             touched, because the curve at the default predicts itself."
        );
    }
    assert!(
        swings[0].1 > 0.0 && swings[1].1 < 0.0,
        "the curve runs the wrong way: intensity {min} moved the darkest column {a:+.0} levels \
         and {max} moved it {b:+.0}. The channel carries visibility, so an exponent over one must \
         darken it and one under it must lighten — a knob that can only lighten is the blend \
         towards unoccluded `docs/rendering.md` refuses.",
        min = swings[0].0,
        max = swings[1].0,
        a = swings[0].1,
        b = swings[1].1,
    );
    assert!(
        worst <= MAX_CURVE_ERROR,
        "the reconstruction is not on the curve it was asked for: at intensity {intensity}, \
         column {column} reads {level} where its own default reading predicts {predicted:.1} — \
         {worst:.1} levels, against a bound of {MAX_CURVE_ERROR}. `ssao_upsample.slang` raises \
         the visibility to `camera.params.z`, so every column's reading at the default predicts \
         its reading at every other intensity.",
        intensity = worst_at.0,
        column = worst_at.1,
        level = worst_at.2,
        predicted = worst_at.3,
    );

    headless.finish();
}

/// **The disc the horizons are swept over is the console's, and the shader
/// holds it to the range it publishes.**
///
/// `ssao.slang`'s `sampling_radius` is what this measures:
/// `crcbl_render::ssao::r_ssao_radius` reaches `camera.params.x`, and that
/// function is the clamp between the two. Three of the four assertions below
/// are exact frame equalities and none of them needs a threshold, because each
/// asks whether two *inputs* resolve to the same radius rather than what the
/// picture at a radius looks like.
///
/// # What each one would catch
///
/// The zero is the sentinel. `SsaoParams::radius` sits in a word a producer may
/// leave unwritten, and a zero disc projects under `MIN_RADIUS_PIXELS` at every
/// distance — so a shader that clamped the zero up to `RADIUS_MIN` instead of
/// answering it with `RADIUS_DEFAULT` would hand such a producer a frame with
/// almost no occlusion in it, and this is where that shows.
///
/// The two clamps are the range: a radius past either end must resolve to that
/// end, or `r_ssao_radius`' own bounds are the only thing standing between a
/// caller and a disc the march was never measured at.
///
/// **The inequality is what makes the other three worth asserting.** A shader
/// that ignored `params.x` outright would satisfy every equality here — every
/// frame would be the same frame — so the run at each end of the range has to
/// differ from the shipped one before any of them means anything.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_ao_radius_is_the_consoles_and_the_shader_clamps_it() {
    let headless = Headless::open_at_format(EXTENT, None, Features::TIMESTAMP_QUERY);
    let (width, height) = EXTENT;
    let size = (width as f32, height as f32);
    let projection = Projection::Perspective {
        fov_y: FOV_Y,
        near: NEAR,
    }
    .matrix(size.0 / size.1);

    // [`the_ao_intensity_scales_the_reconstructed_occlusion`]'s scene, for its
    // reason: a plate in front of a wall holds a range of visibilities rather
    // than one, so a change of radius has somewhere to show.
    let wall = depth_of(projection, -WALL_Z);
    let plate = lifted_depth(projection, PLATE_LIFT);
    let texels = depth_image(|x, _| {
        if PLATE_COLUMNS.contains(&x) {
            plate
        } else {
            wall
        }
    });
    let at_radius = |radius: f32| {
        run_passes(
            &headless,
            projection,
            &texels,
            Knobs {
                radius,
                ..Knobs::SPARSE
            },
            Chain::Reconstructed,
        )
    };
    let mean = |run: &Run| -> f64 {
        let line: Vec<u8> = INTENSITY_COLUMNS
            .map(|column| run.at(column, HALO_LINE_Y))
            .collect();
        line.iter().map(|level| f64::from(*level)).sum::<f64>() / line.len() as f64
    };

    let min = crcbl::shaders::ssao::RADIUS_MIN;
    let max = crcbl::shaders::ssao::RADIUS_MAX;
    let shipping = at_radius(crcbl::shaders::ssao::RADIUS_DEFAULT);
    let unwritten = at_radius(0.0);
    let floor = at_radius(min);
    let under_floor = at_radius(min / 2.0);
    let ceiling = at_radius(max);
    let over_ceiling = at_radius(max * 2.0);

    eprintln!(
        "{suite}: the occlusion window {INTENSITY_COLUMNS:?} means {base:.1} at the shipped \
         radius {default}, {floor_mean:.1} at {min} and {ceiling_mean:.1} at {max}",
        suite = crate::SUITE,
        default = crcbl::shaders::ssao::RADIUS_DEFAULT,
        base = mean(&shipping),
        floor_mean = mean(&floor),
        ceiling_mean = mean(&ceiling),
    );

    assert_ne!(
        floor.image,
        shipping.image,
        "the frame at radius {min} is the frame at the shipped {default}, so nothing below reads \
         `camera.params.x` at all and every equality in this test passes on a shader that \
         ignores the field. `sampling_radius` in `ssao.slang` is what must return it.",
        default = crcbl::shaders::ssao::RADIUS_DEFAULT,
    );
    assert_ne!(
        ceiling.image,
        shipping.image,
        "the frame at radius {max} is the frame at the shipped {default}, for the reason above.",
        default = crcbl::shaders::ssao::RADIUS_DEFAULT,
    );
    assert_eq!(
        unwritten.image, shipping.image,
        "a block whose `params.x` was never written did not produce the frame the default \
         produces. Zero is what an unwritten word reads as, and a zero disc projects under \
         `MIN_RADIUS_PIXELS` at every distance — so the frame this run wrote has no occlusion in \
         it. `sampling_radius` in `ssao.slang` is what must answer a zero with `RADIUS_DEFAULT` \
         rather than clamp it up to `RADIUS_MIN`."
    );
    assert_eq!(
        under_floor.image,
        floor.image,
        "a radius of {half} did not resolve to the floor {min}: `sampling_radius` is not \
         clamping, so `r_ssao_radius`' own range is the only thing keeping a caller off a disc \
         the march was never measured at.",
        half = min / 2.0,
    );
    assert_eq!(
        over_ceiling.image,
        ceiling.image,
        "a radius of {double} did not resolve to the ceiling {max}, for the reason above.",
        double = max * 2.0,
    );

    headless.finish();
}
