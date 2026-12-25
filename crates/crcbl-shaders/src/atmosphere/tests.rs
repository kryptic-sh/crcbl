use super::aerial::aerial_axis_value;
use super::bake::{densities, distance_to_top, hits_the_ground, medium};
use super::march::{ViewRay, march, march_checkpoints};
use super::sky_view::texel_direction;
use super::*;

/// A sun ten degrees above the horizon, which is where an atmosphere stops
/// looking like a gradient: the direction is exact rather than rounded from
/// an angle, so no test here depends on a `sin` of its own.
const LOW_SUN: Atmosphere = Atmosphere {
    sun_direction: [0.984_807_7, 0.173_648_18, 0.0],
    sun_illuminance: [1.0, 1.0, 1.0],
    altitude_km: 0.0,
    km_per_unit: KM_PER_METRE,
};

/// The optical depth of a **vertical** ray from the ground, in closed form.
///
/// The one geometry the spherical integral collapses for: the ray is
/// radial, so height and path length are the same variable and each species
/// integrates exactly — `σ·H·(1 − e^{−100/H})` for the two exponentials and
/// `σ·OZONE_HALF_WIDTH_KM` for the tent, whose area is its half-width times
/// its unit peak. This is the independent oracle
/// [`transmittance_at`] is checked against; nothing in the module computes
/// it.
fn vertical_optical_depth(channel: usize) -> f64 {
    let top = f64::from(TOP_RADIUS_KM - GROUND_RADIUS_KM);
    let column = |scale: f64| scale * (1.0 - (-top / scale).exp());
    f64::from(RAYLEIGH_SCATTERING_PER_KM[channel]) * column(f64::from(RAYLEIGH_SCALE_HEIGHT_KM))
        + f64::from(MIE_EXTINCTION_PER_KM) * column(f64::from(MIE_SCALE_HEIGHT_KM))
        + f64::from(OZONE_ABSORPTION_PER_KM[channel]) * f64::from(OZONE_HALF_WIDTH_KM)
}

/// The same for a vertical ray starting `height_km` up: each exponential
/// column is scaled by its own density there and the tent keeps whatever of
/// its area is above the start.
fn vertical_optical_depth_from(channel: usize, height_km: f64) -> f64 {
    let top = f64::from(TOP_RADIUS_KM - GROUND_RADIUS_KM);
    let column = |scale: f64| scale * ((-height_km / scale).exp() - (-top / scale).exp());
    let peak = f64::from(OZONE_PEAK_HEIGHT_KM);
    let half = f64::from(OZONE_HALF_WIDTH_KM);
    // The tent's area above `height_km`: whole below its foot, the two
    // triangles' remainder inside it, nothing above its far foot.
    let tail = |from: f64| {
        if from <= peak - half {
            half
        } else if from <= peak {
            // The whole falling side, plus what is left of the rising one
            // above `from`.
            let rising = peak - from;
            half * 0.5 + rising - rising * rising / (2.0 * half)
        } else if from <= peak + half {
            let falling = peak + half - from;
            falling * falling / (2.0 * half)
        } else {
            0.0
        }
    };
    f64::from(RAYLEIGH_SCATTERING_PER_KM[channel]) * column(f64::from(RAYLEIGH_SCALE_HEIGHT_KM))
        + f64::from(MIE_EXTINCTION_PER_KM) * column(f64::from(MIE_SCALE_HEIGHT_KM))
        + f64::from(OZONE_ABSORPTION_PER_KM[channel]) * tail(height_km)
}

/// The share of `reference` that `value` misses it by.
fn relative(value: f64, reference: f64) -> f64 {
    (value - reference).abs() / reference.abs().max(f64::MIN_POSITIVE)
}

/// The integrator against the closed form a vertical ray has, at the ground
/// and at four heights up the ozone layer.
///
/// **This is the module's only claim about the physics that does not come
/// out of the module**, so it is the one that would catch a mistyped
/// coefficient, a scale height swapped between species, or an ozone tent
/// with the wrong area. The tolerance is the march's own quadrature error
/// at [`TRANSMITTANCE_STEPS`] and is measured rather than chosen — the test
/// prints what it actually reaches.
///
/// It has already caught one thing, in the oracle rather than in the
/// module: an ozone tail that integrated the tent's rising side the wrong
/// way round read 0.32 % out here, which is what a real coefficient slip
/// would look like.
#[test]
fn the_vertical_transmittance_matches_its_closed_form() {
    let mut worst = 0.0f64;
    for height in [0.0f64, 5.0, 12.0, 25.0, 40.0] {
        let marched = transmittance_at(f64::from(GROUND_RADIUS_KM) + height, 1.0);
        for (channel, value) in marched.into_iter().enumerate() {
            let expected = (-vertical_optical_depth_from(channel, height)).exp();
            let miss = relative(value, expected);
            worst = worst.max(miss);
            assert!(
                miss <= MAX_VERTICAL_ERROR,
                "at {height} km the integrator transmits {value} in channel {channel} where \
                 the closed form gives {expected}, a miss of {miss}"
            );
        }
    }
    // The ground row, spelled against the simpler closed form as well, so
    // the height-dependent one above cannot be wrong in the same way.
    for channel in 0..3 {
        let expected = (-vertical_optical_depth(channel)).exp();
        let marched = transmittance_at(f64::from(GROUND_RADIUS_KM), 1.0)[channel];
        assert!(relative(marched, expected) <= MAX_VERTICAL_ERROR);
    }
    eprintln!(
        "crcbl-shaders atmosphere: the vertical march tracks its closed form to {:.4}% at \
         worst over five heights and three channels",
        worst * 100.0
    );
}

/// The largest share of the closed form the marched vertical transmittance
/// may miss it by.
///
/// Twice what `the_vertical_transmittance_matches_its_closed_form` prints,
/// which is the march's quadrature error at [`TRANSMITTANCE_STEPS`] and
/// nothing else — the closed form is exact.
const MAX_VERTICAL_ERROR: f64 = 2.0e-4;

/// Doubling [`TRANSMITTANCE_STEPS`] moves the table by less than the
/// tolerance `cook-atmosphere --check` compares within.
///
/// The claim the step count rests on: a finer march would not produce a
/// different table, so the committed one is the converged one.
#[test]
fn the_transmittance_integrator_has_converged() {
    let mut worst = 0.0f64;
    for (radius, cosine) in [
        (f64::from(GROUND_RADIUS_KM), 1.0),
        (f64::from(GROUND_RADIUS_KM), 0.1),
        (f64::from(GROUND_RADIUS_KM), 0.0),
        (f64::from(GROUND_RADIUS_KM) + 20.0, 0.3),
        (f64::from(GROUND_RADIUS_KM) + 60.0, -0.1),
    ] {
        let coarse = transmittance_at(radius, cosine);
        let fine = fine_transmittance_at(radius, cosine, TRANSMITTANCE_STEPS * 8);
        for channel in 0..3 {
            worst = worst.max((coarse[channel] - fine[channel]).abs());
        }
    }
    assert!(
        worst <= 5.0e-4,
        "eight times the steps moves the transmittance by {worst}, so \
         TRANSMITTANCE_STEPS is not where this integrator has converged"
    );
    eprintln!(
        "crcbl-shaders atmosphere: eight times the transmittance steps moves a value by \
         {worst:.2e} at worst"
    );
}

/// [`transmittance_at`] at an arbitrary step count, for the convergence
/// test alone — the shipped function pins the count so the table has one
/// definition.
fn fine_transmittance_at(radius_km: f64, cos_zenith: f64, steps: usize) -> [f64; 3] {
    if hits_the_ground(radius_km, cos_zenith) {
        return [0.0; 3];
    }
    let end = distance_to_top(radius_km, cos_zenith);
    let step = end / steps as f64;
    let ground = f64::from(GROUND_RADIUS_KM);
    let mut depth = [0.0f64; 3];
    for slice in 0..steps {
        let distance = (slice as f64 + 0.5) * step;
        let sample_radius =
            (radius_km * radius_km + distance * distance + 2.0 * radius_km * distance * cos_zenith)
                .max(ground * ground)
                .sqrt();
        let (extinction, _, _) = medium(sample_radius - ground);
        for channel in 0..3 {
            depth[channel] += extinction[channel] * step;
        }
    }
    [(-depth[0]).exp(), (-depth[1]).exp(), (-depth[2]).exp()]
}

/// The committed table is what [`transmittance_at`] produces, spot-checked
/// on the four corners and the middle.
///
/// The whole table is `cook-atmosphere --check`'s job; this is what fails
/// in `cargo test` when somebody edits a coefficient and does not re-cook.
#[test]
fn the_committed_transmittance_is_what_the_integrator_produces() {
    for (zenith, altitude) in [
        (0usize, 0usize),
        (TRANSMITTANCE_WIDTH - 1, 0),
        (0, TRANSMITTANCE_HEIGHT - 1),
        (TRANSMITTANCE_WIDTH - 1, TRANSMITTANCE_HEIGHT - 1),
        (TRANSMITTANCE_WIDTH / 2, TRANSMITTANCE_HEIGHT / 2),
    ] {
        let (radius, cosine) = transmittance_params(
            axis_value(zenith, TRANSMITTANCE_WIDTH),
            axis_value(altitude, TRANSMITTANCE_HEIGHT),
        );
        let fresh = transmittance_at(f64::from(radius), f64::from(cosine));
        let committed = transmittance_entry(zenith, altitude);
        for channel in 0..3 {
            assert!(
                (f64::from(committed[channel]) - fresh[channel]).abs() <= 1.0e-6,
                "tables/atmosphere.bin holds {} at ({zenith}, {altitude}) channel {channel} \
                 where the integrator produces {} — regenerate with `cargo run -p \
                 crcbl-shaders --example cook-atmosphere`",
                committed[channel],
                fresh[channel]
            );
        }
    }
}

/// [`transmittance_uv`] and [`transmittance_params`] are each other's
/// inverse.
///
/// The mapping is Bruneton's and it is written twice — once forward for the
/// read, once back for the cook — so a table baked on one and read on the
/// other would be smoothly and invisibly wrong.
#[test]
fn the_transmittance_mapping_round_trips() {
    let mut worst = 0.0f32;
    for altitude in 0..TRANSMITTANCE_HEIGHT {
        let v = axis_value(altitude, TRANSMITTANCE_HEIGHT);
        for zenith in 0..TRANSMITTANCE_WIDTH {
            let u = axis_value(zenith, TRANSMITTANCE_WIDTH);
            let (radius, cosine) = transmittance_params(u, v);
            let [back_u, back_v] = transmittance_uv(radius, cosine);
            worst = worst.max((back_u - u).abs()).max((back_v - v).abs());
        }
    }
    assert!(
        worst <= 1.0e-4,
        "the transmittance mapping loses {worst} of a texel round-tripping"
    );
}

/// The multiple-scattering table is a small, positive fraction of the sun's
/// own illuminance, and it grows with the sun's elevation.
///
/// The structural claims a mis-normalised cook fails: an earlier draft
/// summed the sphere without the isotropic phase and produced entries in
/// the thousands, which is what this floor and ceiling are shaped against.
#[test]
fn the_multiscatter_table_is_a_small_share_of_the_sun() {
    let ground = 0;
    let overhead = multiscatter_entry(MULTISCATTER_SIZE - 1, ground);
    let below = multiscatter_entry(0, ground);
    for channel in 0..3 {
        assert!(
            overhead[channel] > 0.0 && overhead[channel] < 1.0,
            "the multiple-scattering term under an overhead sun is {} in channel {channel}, \
             which is not a share of the sun's illuminance",
            overhead[channel]
        );
        assert!(
            below[channel] < overhead[channel],
            "channel {channel} scatters {} with the sun below the horizon and {} with it \
             overhead",
            below[channel],
            overhead[channel]
        );
    }
    // Blue over red, for the reason the sky is blue at all.
    assert!(overhead[2] > overhead[0]);
}

/// The `f64` cook and the `f32` runtime agree about the medium.
///
/// Two spellings of one profile, which is what
/// [`crate::sky_prefilter`]'s `blend` is to [`crate::sky::smoothstep`]: the
/// wider one because the cook sums thousands of terms, the narrower one
/// because it reaches a colour.
#[test]
fn the_two_precisions_agree_about_the_densities() {
    let mut worst = 0.0f64;
    for step in 0..=200u32 {
        let height = f64::from(step) * 0.5;
        let (rayleigh, mie, ozone) = densities(height);
        let narrow = (
            f64::from(rayleigh_density(height as f32)),
            f64::from(mie_density(height as f32)),
            f64::from(ozone_density(height as f32)),
        );
        for (wide, narrow) in [(rayleigh, narrow.0), (mie, narrow.1), (ozone, narrow.2)] {
            worst = worst.max((wide - narrow).abs());
        }
    }
    assert!(
        worst <= 1.0e-6,
        "the two precisions disagree about a density by {worst}"
    );
}

/// The sky-view LUT's two coordinate maps are each other's inverse, and
/// each is monotone.
#[test]
fn the_sky_view_maps_round_trip_and_stay_monotone() {
    let mut previous_up = f32::NEG_INFINITY;
    let mut previous_cosine = f32::INFINITY;
    for step in 0..=1000u32 {
        let t = f32::from(u16::try_from(step).expect("a thousand")) / 1000.0;
        let up = sky_view_up_of(t);
        assert!(up >= previous_up, "the row map fell at {t}");
        previous_up = up;
        assert!(
            (sky_view_v_of(up) - t).abs() <= 1.0e-4,
            "the row map at {t}"
        );

        let cosine = sky_view_cosine_of(t);
        assert!(cosine <= previous_cosine, "the column map rose at {t}");
        previous_cosine = cosine;
        assert!(
            (sky_view_u_of(cosine) - t).abs() <= 1.0e-4,
            "the column map at {t}"
        );
    }
    // The two ends are exact, so the poles and the sun's own azimuth are
    // read from the texels that stand for them rather than beside them.
    assert_eq!(sky_view_up_of(0.0), -1.0);
    assert_eq!(sky_view_up_of(0.5), 0.0);
    assert_eq!(sky_view_up_of(1.0), 1.0);
    assert_eq!(sky_view_cosine_of(0.0), 1.0);
    assert_eq!(sky_view_cosine_of(1.0), -1.0);
}

/// Two builds from one [`Atmosphere`] produce the same bytes.
///
/// The property the whole restriction on this module's arithmetic exists
/// for: the LUT is uploaded rather than computed on the device, so a
/// machine that produced different bytes would put a different sky on that
/// backend and no golden could hold both.
#[test]
fn the_lut_is_bit_identical_across_two_builds() {
    let first = SkyView::build(&LOW_SUN);
    let second = SkyView::build(&LOW_SUN);
    assert_eq!(
        first.rows(),
        second.rows(),
        "two builds of one atmosphere disagree, so something in the march is not a function \
         of its inputs alone"
    );
    // And the two builds are not both empty, which is the way a comparison
    // like this passes for the wrong reason.
    assert!(
        first.rows().iter().any(|byte| *byte != 0),
        "the LUT is all zeroes, so the equality above says nothing"
    );
    // The aerial LUT is uploaded on the same terms, so it owes the same.
    assert_eq!(
        first.aerial().rows(),
        second.aerial().rows(),
        "two builds of one atmosphere disagree about the air in front of the scene"
    );
    assert!(
        first.aerial().rows().iter().any(|byte| *byte != 0),
        "the aerial LUT is all zeroes, so the equality above says nothing"
    );
}

/// A build marched in stripes is the build marched in one call.
///
/// **What the amortisation rests on.** `crcbl_render::forward` shows the
/// LUT it last finished while a [`SkyViewBuild`] catches up with a sun that
/// moved, and that is only a stale sky rather than a wrong one if stopping
/// between two rows changes nothing about the rows either side. Three
/// stripe widths: one row at a time, seven — which divides neither
/// [`SKY_VIEW_HEIGHT`] nor [`SKY_VIEW_BUILD_ROWS`], so the last stripe is
/// short and every stripe after the first starts at an odd row — and the
/// whole LUT in one step.
#[test]
fn a_striped_build_is_the_one_shot_build() {
    let one_shot = SkyView::build(&LOW_SUN);
    let whole = one_shot.rows();
    let whole_aerial = one_shot.aerial().rows();
    assert!(
        whole.iter().any(|byte| *byte != 0) && whole_aerial.iter().any(|byte| *byte != 0),
        "a reference LUT is all zeroes, so the equalities below say nothing"
    );
    for stripe in [1usize, 7, SKY_VIEW_HEIGHT] {
        let mut build = SkyViewBuild::start(&LOW_SUN);
        let mut steps = 0usize;
        while !build.step(stripe) {
            steps += 1;
            let rows = (steps * stripe).min(SKY_VIEW_HEIGHT);
            assert_eq!(
                build.rows_done(),
                rows,
                "a {stripe}-row step left the march somewhere other than where it says"
            );
            // The aerial rows keep pace in proportion, which is what lets
            // the two finish on one step.
            assert_eq!(
                build.aerial_rows_done(),
                rows * AERIAL_VIEW_HEIGHT / SKY_VIEW_HEIGHT,
                "a {stripe}-row step left the aerial march out of step with the sky's"
            );
        }
        assert_eq!(
            build.rows_done(),
            SKY_VIEW_HEIGHT,
            "a completed {stripe}-row build has not marched the whole LUT"
        );
        let finished = build.finish();
        assert_eq!(
            finished.rows(),
            whole,
            "a build marched {stripe} rows at a time is not the build marched in one go"
        );
        assert_eq!(
            finished.aerial().rows(),
            whole_aerial,
            "an aerial LUT marched {stripe} sky rows at a time is not the one marched in one go"
        );
    }
}

/// Prints what a whole [`SkyView::build`] costs and what one
/// [`SkyViewBuild::step`] of [`SKY_VIEW_BUILD_ROWS`] costs beside it — both
/// with the [`AerialView`] in them — and the aerial LUT's own share, its
/// upload's encode, and how many steps a sun that moved waits for both:
///
/// ```text
/// cargo test -p crcbl-shaders --release --lib -- --ignored --nocapture \
///     --exact atmosphere::tests::the_amortised_step_is_a_fraction_of_the_whole_build
/// ```
///
/// `#[ignore]` because it is a measurement and not a check: a wall clock on
/// a shared machine is not something to fail a build on. It is what the
/// numbers in topic 43 §8 and the `CHANGELOG`
/// entry come from, so it is here rather than in a scratch file. Medians of
/// three, and `--release` because a debug march is not the one that ships.
#[test]
#[ignore = "measures wall time rather than checking anything"]
fn the_amortised_step_is_a_fraction_of_the_whole_build() {
    use std::time::Instant;

    let median = |mut runs: Vec<f64>| -> f64 {
        runs.sort_by(f64::total_cmp);
        runs[runs.len() / 2]
    };
    let runs = 3;
    let whole = median(
        (0..runs)
            .map(|_| {
                let at = Instant::now();
                let built = SkyView::build(&LOW_SUN);
                let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                // Read the LUT back so no optimiser can decide the march
                // was not worth doing.
                assert!(built.entry(0, SKY_VIEW_HEIGHT - 1)[0] >= 0.0);
                elapsed
            })
            .collect(),
    );
    let stripe = median(
        (0..runs)
            .map(|_| {
                let mut build = SkyViewBuild::start(&LOW_SUN);
                let at = Instant::now();
                build.step(SKY_VIEW_BUILD_ROWS);
                let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                assert_eq!(build.rows_done(), SKY_VIEW_BUILD_ROWS);
                elapsed
            })
            .collect(),
    );
    // What a frame under a *static* sun used to pay: both projections were
    // taken from the presented LUT every frame until they were cached
    // beside it.
    let built = SkyView::build(&LOW_SUN);
    let projections = median(
        (0..runs)
            .map(|_| {
                let at = Instant::now();
                let gradient = built.gradient_fit();
                let probe = built.irradiance();
                let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                assert!(gradient.horizon[0] >= 0.0 && probe.sh_r[3] >= 0.0);
                elapsed
            })
            .collect(),
    );
    // The one host cost left in a frame whose sun has not moved: the LUT
    // still has to reach that frame's own ring slot.
    let encode = median(
        (0..runs)
            .map(|_| {
                let at = Instant::now();
                let rows = built.rows();
                let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                assert_eq!(rows.len(), SKY_VIEW_BUFFER_BYTES);
                elapsed
            })
            .collect(),
    );
    // The aerial LUT's own share of the whole march, timed alone: the
    // sky's rows and the aerial rows are two loops of one step, so either
    // one can be run without the other on a fresh build.
    let aerial = median(
        (0..runs)
            .map(|_| {
                let mut build = SkyViewBuild::start(&LOW_SUN);
                let at = Instant::now();
                build.march_aerial_rows(AERIAL_VIEW_HEIGHT);
                let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                assert_eq!(build.aerial_rows_done(), AERIAL_VIEW_HEIGHT);
                elapsed
            })
            .collect(),
    );
    // And its per-frame upload encode, on `rows`' terms above.
    let aerial_encode = median(
        (0..runs)
            .map(|_| {
                let at = Instant::now();
                let rows = built.aerial().rows();
                let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                assert_eq!(rows.len(), AERIAL_VIEW_BUFFER_BYTES);
                elapsed
            })
            .collect(),
    );
    // How many frames a sun that moved and then stopped waits for both
    // LUTs: `crcbl_render::forward` takes one step per frame.
    let mut build = SkyViewBuild::start(&LOW_SUN);
    let mut lag = 1;
    while !build.step(SKY_VIEW_BUILD_ROWS) {
        lag += 1;
    }
    println!(
        "SkyView::build {whole:.2} ms (of which the AerialView alone {aerial:.2} ms), one \
         {SKY_VIEW_BUILD_ROWS}-row step {stripe:.3} ms, gradient_fit + irradiance \
         {projections:.3} ms, rows {encode:.3} ms, aerial rows {aerial_encode:.3} ms, a moved \
         sun is fully marched after {lag} steps"
    );
}

/// Every source file holding runtime atmosphere code, as its path under this
/// crate's `src/` and the source itself.
///
/// The parent module's runtime portion ends at `// RUNTIME PATH ENDS`; the
/// child runtime modules are scanned whole. `bake.rs` is the cook and may use
/// whatever arithmetic it likes, and `tests.rs` is not runtime code.
const RUNTIME_FILES: &[(&str, &str)] = &[
    ("atmosphere.rs", include_str!("../atmosphere.rs")),
    ("atmosphere/sky_view.rs", include_str!("sky_view.rs")),
    ("atmosphere/aerial.rs", include_str!("aerial.rs")),
    ("atmosphere/march.rs", include_str!("march.rs")),
];

/// Nothing in the runtime path's source files calls a transcendental.
///
/// **The guard the module's whole shape rests on.** A `sin`, an `exp` or a
/// `powf` added to [`SkyView::build`]'s reach would compile, would look
/// right, and would put a different sky on macOS than on Linux — which no
/// test comparing one machine against itself can see. So this reads the
/// source files instead: everything above `// RUNTIME PATH ENDS` in the parent
/// module, and the runtime child modules whole.
#[test]
fn the_runtime_path_calls_no_transcendental() {
    let mut runtime = String::new();
    for &(file, source) in RUNTIME_FILES {
        let body = if file == "atmosphere.rs" {
            source
                .split_once("// RUNTIME PATH ENDS")
                .expect("atmosphere.rs marks where the runtime path ends")
                .0
        } else {
            source
        };
        // Every `f32`/`f64` method IEEE-754 does not pin down, plus the free
        // functions a caller might reach for instead.
        for banned in [
            ".exp(",
            ".exp2(",
            ".exp_m1(",
            ".ln(",
            ".log(",
            ".log2(",
            ".log10(",
            ".powf(",
            ".powi(",
            ".sin(",
            ".cos(",
            ".tan(",
            ".asin(",
            ".acos(",
            ".atan(",
            ".atan2(",
            ".sinh(",
            ".cosh(",
            ".tanh(",
            ".cbrt(",
            ".hypot(",
            ".to_radians(",
            ".to_degrees(",
        ] {
            assert!(
                !body.contains(banned),
                "{file} calls `{banned}`, which no two platforms compute the same way \
                 — build it out of `crate::fog`'s construction instead"
            );
        }
        runtime.push_str(body);
    }
    // And the guard is not vacuous: the files really hold the march, and it
    // really does reach the exponential it is allowed.
    assert!(
        runtime.contains("fn march("),
        "the runtime files do not enclose the march"
    );
    assert!(
        runtime.contains("exp_neg(optical_depth)"),
        "the march no longer takes the exponential this module built for it"
    );
}

/// Every `.rs` file under `atmosphere/` other than `bake.rs` and this test
/// module is in [`RUNTIME_FILES`].
///
/// The guard above only reads the files it is handed, so a runtime module
/// added beside the listed ones would compile and march a colour while the
/// guard stayed green. This counts the modules on disk instead.
#[test]
fn every_runtime_atmosphere_module_is_in_the_transcendental_guard_list() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/atmosphere");
    let mut listed: Vec<String> = RUNTIME_FILES
        .iter()
        .map(|(path, _)| (*path).to_string())
        .filter(|path| path.starts_with("atmosphere/"))
        .collect();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&directory).expect("the atmosphere directory") {
        let path = entry.expect("a directory entry").path();
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let name = path
            .file_name()
            .expect("a file name")
            .to_string_lossy()
            .into_owned();
        if name == "bake.rs" || name == "tests.rs" {
            continue;
        }
        found.push(format!("atmosphere/{name}"));
    }
    found.sort();
    listed.sort();
    assert_eq!(
        found, listed,
        "the runtime modules under atmosphere/ are not the ones this module guards"
    );
}

/// A LUT holding one radiance everywhere projects to `π` times it, with no
/// directional band.
///
/// The check on [`SkyView::irradiance`]'s **quadrature weights** alone,
/// separated from the sky: a constant environment of radiance `L` reaches a
/// surface as `πL` whichever way it faces, so this fails if the tangent
/// half-angle nodes, their `dφ`, or the band's `dy` are wrong — and it
/// cannot be rescued by the field being smooth.
#[test]
fn a_uniform_lut_projects_to_pi_times_its_radiance() {
    let uniform = SkyView {
        radiance: vec![[0.25, 0.5, 1.0]; SKY_VIEW_WIDTH * SKY_VIEW_HEIGHT],
        sun_direction: LOW_SUN.sun_direction,
        // No disc: this is a claim about the quadrature weights, and a sun
        // in the field would be a second thing the projection is reading.
        sun_disc: [0.0; 3],
        // The projection never reads the air in front of the scene.
        aerial: AerialView {
            entries: Vec::new(),
            sun_direction: LOW_SUN.sun_direction,
        },
    };
    let probe = uniform.irradiance();
    let mut worst = 0.0f32;
    for (band, radiance) in [(probe.sh_r, 0.25f32), (probe.sh_g, 0.5), (probe.sh_b, 1.0)] {
        let expected = core::f32::consts::PI * radiance;
        worst = worst.max((band[3] - expected).abs() / expected);
        for linear in &band[..3] {
            worst = worst.max(linear.abs() / expected);
        }
        assert!(
            (band[3] - expected).abs() <= expected * MAX_UNIFORM_ERROR,
            "the constant band is {} where a uniform sky of {radiance} gives {expected}",
            band[3]
        );
        for (axis, linear) in band[..3].iter().enumerate() {
            assert!(
                linear.abs() <= expected * MAX_UNIFORM_ERROR,
                "a uniform sky left a linear band of {linear} on axis {axis}"
            );
        }
    }
    eprintln!(
        "crcbl-shaders atmosphere: a uniform LUT projects to within {:.2e} of πL over every \
         coefficient",
        worst
    );
}

/// The share of `πL` a uniform LUT's projection may miss it by.
///
/// The quadrature's own error and nothing else — the field is constant, so
/// there is nothing for it to resolve, and the test prints what it reaches.
const MAX_UNIFORM_ERROR: f32 = 1.5e-4;

/// The L1 projection against a brute-force integral of the same LUT.
///
/// The oracle is written a different way on purpose: a uniform grid in the
/// polar and azimuthal **angles**, with the `sin` and `cos` a test is
/// allowed and the shipped projection is not, in `f64`, at far more samples
/// than the shipped one takes. So the two share the LUT and nothing else —
/// not the nodes, not the weights, not the arithmetic.
///
/// The tolerance is a share of the constant band, and it is the quadrature
/// gap between the two rather than anything about the sky — the test prints
/// what it reaches over both fixtures and all twelve coefficients.
#[test]
fn the_l1_projection_matches_a_brute_force_integral() {
    let mut worst = 0.0f64;
    for atmosphere in [Atmosphere::NOON, LOW_SUN] {
        let sky = SkyView::build(&atmosphere);
        let projected = sky.irradiance();
        let reference = brute_force_irradiance(&sky, 512, 1024);
        let scale = f64::from(projected.sh_b[3]).abs();
        assert!(scale > 0.0, "the fixture's sky is black");
        for (band, oracle) in [
            (projected.sh_r, reference[0]),
            (projected.sh_g, reference[1]),
            (projected.sh_b, reference[2]),
        ] {
            for coefficient in 0..4 {
                let miss = (f64::from(band[coefficient]) - oracle[coefficient]).abs() / scale;
                worst = worst.max(miss);
                assert!(
                    miss <= MAX_PROJECTION_ERROR,
                    "coefficient {coefficient} projects to {} where the brute-force integral \
                     gives {}",
                    band[coefficient],
                    oracle[coefficient]
                );
            }
        }
    }
    eprintln!(
        "crcbl-shaders atmosphere: the L1 projection tracks a brute-force integral to \
         {:.3}% of the constant band at worst",
        worst * 100.0
    );
}

/// The largest share of the constant band [`SkyView::irradiance`] may miss
/// a brute-force integral of the same LUT by.
///
/// Four times what `the_l1_projection_matches_a_brute_force_integral`
/// prints, which is the gap between two quadratures of one field and not an
/// error in either.
const MAX_PROJECTION_ERROR: f64 = 3.0e-3;

/// The same integral as [`SkyView::irradiance`], in angles and in `f64`.
///
/// Returns `[channel][coefficient]` in [`GpuProbe`](crate::probe::GpuProbe)'s packing — the linear
/// band in `0..3` and the constant band in `3` — with the same per-sample
/// weights [`GpuProbe::accumulate`](crate::probe::GpuProbe::accumulate) applies.
fn brute_force_irradiance(sky: &SkyView, polar: usize, azimuth: usize) -> [[f64; 4]; 3] {
    let project_l0 = f64::from(crate::probe::TRANSFER_L0) / (4.0 * std::f64::consts::PI);
    let project_l1 = 3.0 * f64::from(crate::probe::TRANSFER_L1) / (4.0 * std::f64::consts::PI);
    let flat = (f64::from(sky.sun_direction[0]) * f64::from(sky.sun_direction[0])
        + f64::from(sky.sun_direction[2]) * f64::from(sky.sun_direction[2]))
    .sqrt();
    let towards = if flat > 0.0 {
        [
            f64::from(sky.sun_direction[0]) / flat,
            f64::from(sky.sun_direction[2]) / flat,
        ]
    } else {
        [1.0, 0.0]
    };
    let across = [towards[1], -towards[0]];

    let mut out = [[0.0f64; 4]; 3];
    let band = 2.0 / polar as f64;
    let turn = std::f64::consts::TAU / azimuth as f64;
    for row in 0..polar {
        let up = -1.0 + (row as f64 + 0.5) * band;
        let side = (1.0 - up * up).max(0.0).sqrt();
        for column in 0..azimuth {
            let angle = (column as f64 + 0.5) * turn;
            let (sine, cosine) = angle.sin_cos();
            let direction = [
                side * (cosine * towards[0] + sine * across[0]),
                up,
                side * (cosine * towards[1] + sine * across[1]),
            ];
            let radiance = sky.sample(up as f32, cosine as f32);
            let solid_angle = band * turn;
            for channel in 0..3 {
                let value = f64::from(radiance[channel]);
                for axis in 0..3 {
                    out[channel][axis] += solid_angle * project_l1 * value * direction[axis];
                }
                out[channel][3] += solid_angle * project_l0 * value;
            }
        }
    }
    out
}

/// Doubling and quadrupling [`SKY_VIEW_STEPS`] does not move the sky by
/// more than the constant's own doc claims.
///
/// The measurement the shipped step count was chosen from, kept as a test
/// so the number in that doc cannot quietly stop being true.
#[test]
fn the_march_has_converged_at_the_shipped_step_count() {
    let rays: [([f32; 3], f32, f32, f32); 4] = [
        ([0.0, 1.0, 0.0], 0.0, 1.0, 1.0),
        ([0.984_807_7, 0.173_648_18, 0.0], 0.0, 1.0, 0.173_648_18),
        ([1.0, 0.0, 0.0], 0.984_807_7, 0.173_648_18, 0.984_807_7),
        ([-1.0, 0.0, 0.0], 0.984_807_7, 0.173_648_18, -0.984_807_7),
    ];
    let sweep = [16usize, 24, 32, 48, 64];
    let mut row = String::new();
    let mut shipped_worst = 0.0f32;
    for steps in sweep {
        let mut worst = 0.0f32;
        for (direction, sun_side, sun_up, sun_cosine) in rays {
            let coarse = march(
                GROUND_RADIUS_KM,
                direction,
                sun_side,
                sun_up,
                sun_cosine,
                steps,
            );
            let reference = march(
                GROUND_RADIUS_KM,
                direction,
                sun_side,
                sun_up,
                sun_cosine,
                SKY_VIEW_STEPS * 32,
            );
            for channel in 0..3 {
                worst = worst.max(
                    (coarse[channel] - reference[channel]).abs() / reference[channel].max(1.0e-9),
                );
            }
        }
        row.push_str(&format!(" {steps}:{:.2}%", worst * 100.0));
        if steps == SKY_VIEW_STEPS {
            shipped_worst = worst;
        }
    }
    assert!(
        sweep.contains(&SKY_VIEW_STEPS),
        "the sweep no longer covers the shipped step count, so it measures nothing about it"
    );
    assert!(
        shipped_worst > 0.0 && shipped_worst <= 0.01,
        "the shipped march misses a far finer one by {shipped_worst}, which is past the \
         per cent SKY_VIEW_STEPS' doc rests on"
    );
    eprintln!(
        "crcbl-shaders atmosphere: the march's worst channel against a far finer one, over \
         four rays —{row}"
    );
}

/// A view ray leaving the surface downwards ends where it starts, so the
/// lower hemisphere is black.
///
/// The module header calls this a decision; this is what makes it one
/// rather than an accident. It caught the version that read a near root of
/// exactly zero as "no hit" and marched the ray through the planet, which
/// lit the ground brighter than the horizon.
#[test]
fn the_ground_is_black_from_the_surface() {
    let sky = SkyView::build(&Atmosphere::NOON);
    assert_eq!(sky.radiance([0.0, -1.0, 0.0]), [0.0; 3]);
    assert_eq!(distance_to_end(GROUND_RADIUS_KM, -1.0), 0.0);
    assert_eq!(distance_to_end(GROUND_RADIUS_KM, -0.5), 0.0);
    // And the sky above it is not, which is what stops this passing on a
    // LUT that is black everywhere.
    assert!(sky.radiance([0.0, 1.0, 0.0])[2] > 0.0);
}

/// The sky is blue overhead and the low sun's own horizon is red.
///
/// The observable Rayleigh's `λ⁻⁴` exists for, stated as an ordering rather
/// than as numbers: overhead the blue channel leads, and along the horizon
/// towards a sun ten degrees up the red channel leads, because the long
/// slant path has already taken the blue out.
#[test]
fn the_sky_is_blue_overhead_and_red_towards_a_low_sun() {
    let noon = SkyView::build(&Atmosphere::NOON);
    let overhead = noon.radiance([0.0, 1.0, 0.0]);
    assert!(
        overhead[2] > overhead[1] && overhead[1] > overhead[0],
        "the midday zenith reads {overhead:?}, which is not blue"
    );

    let dusk = SkyView::build(&LOW_SUN);
    let towards = dusk.radiance([1.0, 0.0, 0.0]);
    assert!(
        towards[0] > towards[1] && towards[1] > towards[2],
        "the horizon under the sun reads {towards:?}, which is not red"
    );
    let away = dusk.radiance([-1.0, 0.0, 0.0]);
    assert!(
        towards[0] > 3.0 * away[0],
        "the sun's own side of the horizon reads {} against {} away from it, which is not a \
         sunset at all",
        towards[0],
        away[0]
    );
}

/// Doubling the sun's illuminance doubles every radiance and every
/// coefficient.
///
/// What makes a scene's exposure a scale rather than a rebuild, and what
/// [`Atmosphere::sun_illuminance`]'s doc claims when it says the integral
/// is linear in it.
#[test]
fn the_sky_is_linear_in_the_suns_illuminance() {
    let dim = SkyView::build(&LOW_SUN);
    let bright = SkyView::build(&Atmosphere {
        sun_illuminance: [2.0, 2.0, 2.0],
        ..LOW_SUN
    });
    for row in 0..SKY_VIEW_HEIGHT {
        for column in 0..SKY_VIEW_WIDTH {
            let one = dim.entry(column, row);
            let two = bright.entry(column, row);
            for channel in 0..3 {
                assert_eq!(
                    two[channel],
                    one[channel] * 2.0,
                    "({column}, {row}) channel {channel} is not linear in the sun"
                );
            }
        }
    }
}

/// The uploaded rows are the LUT, exactly, in the order the shader indexes
/// them.
///
/// Exact rather than within anything: the buffer holds the same `f32`s the
/// march produced, so a tolerance here would only hide a row written to the
/// wrong offset.
#[test]
fn the_rows_carry_the_lut_they_encode() {
    let sky = SkyView::build(&LOW_SUN);
    let rows = sky.rows();
    assert_eq!(rows.len(), SKY_VIEW_BUFFER_BYTES);
    let lane = |at: usize| f32::from_le_bytes(rows[at..at + 4].try_into().expect("four"));
    for row in 0..SKY_VIEW_HEIGHT {
        for column in 0..SKY_VIEW_WIDTH {
            let entry = sky.entry(column, row);
            let at = (row * SKY_VIEW_WIDTH + column) * SKY_VIEW_ROW_BYTES;
            for (channel, value) in entry.into_iter().enumerate() {
                assert_eq!(
                    lane(at + channel * 4),
                    value,
                    "({column}, {row}) channel {channel}"
                );
            }
            assert_eq!(lane(at + 12), 1.0, "the fourth lane is the padding one");
        }
    }
    // And the rows are not all one number, which is how an offset mistake
    // would pass a comparison this exact.
    assert!(
        rows.as_chunks::<4>()
            .0
            .iter()
            .map(lane_of)
            .collect::<std::collections::BTreeSet<u32>>()
            .len()
            > 100,
        "the LUT holds too few distinct values for this comparison to mean anything"
    );
}

/// One row lane's bits, for the distinctness count above.
fn lane_of(bytes: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*bytes)
}

/// `sky.slang` and `ssr.slang` read the LUT the way [`SkyView::sample`] and
/// [`SkyView::radiance`] do.
///
/// Slang has no `#include`, so **each** shader spells the two coordinate
/// maps and the clamped bilinear again — the background pass because it
/// draws the sky, the reflection pass because a mirror reflects it. The
/// **dimensions** are checked numerically — parsed out of each shader and
/// compared to this module's constants — because a LUT read at the wrong
/// width is a sky that is smoothly and plausibly wrong rather than an
/// error; the rest are the lines whose absence would change what the shader
/// computes.
#[test]
fn the_shader_reads_the_lut_the_way_the_host_does() {
    for (file, source) in [
        ("sky.slang", include_str!("../../shaders/sky.slang")),
        ("ssr.slang", include_str!("../../shaders/ssr.slang")),
        // The water surface's reflection reads the LUT through a copy of
        // `ssr.slang`'s spelling.
        ("water.slang", include_str!("../../shaders/water.slang")),
    ] {
        let declared = |name: &str| {
            source
                .split_once(&format!("static const uint {name} = "))
                .unwrap_or_else(|| panic!("{file} declares `{name}`"))
                .1
                .split_once(';')
                .expect("the constant ends")
                .0
                .trim()
                .parse::<usize>()
                .expect("the constant is a literal")
        };
        assert_eq!(declared("SKY_VIEW_WIDTH"), SKY_VIEW_WIDTH);
        assert_eq!(declared("SKY_VIEW_HEIGHT"), SKY_VIEW_HEIGHT);

        let body = source
            .split_once("float3 sky_view_at(float up, float azimuth_cosine)\n{")
            .unwrap_or_else(|| panic!("{file} declares `sky_view_at`"))
            .1
            .split_once("\n}")
            .expect("the function has a body")
            .0;
        for line in [
            // `sky_view_u_of`: the column map's inverse.
            "float u = sqrt(max(0.0, (1.0 - clamp(azimuth_cosine, -1.0, 1.0)) * 0.5));",
            // `sky_view_v_of`: the row map's, sign and all.
            "float v = 0.5 + 0.5 * (clamped >= 0.0 ? root : -root);",
            // `axis_taps`, both axes: centres, floor, and both ends clamped.
            "float across = clamp(u, 0.0, 1.0) * float(SKY_VIEW_WIDTH) - 0.5;",
            "float down = clamp(v, 0.0, 1.0) * float(SKY_VIEW_HEIGHT) - 0.5;",
            // The blend, in the two-ended form `sample` uses — `lerp` is the
            // other one, and the two do not agree in floating point.
            "return top * (1.0 - fy) + bottom * fy;",
        ] {
            assert!(
                body.contains(line),
                "{file}'s `sky_view_at` no longer contains `{line}`, so it and \
                 `SkyView::sample` are reading different LUTs"
            );
        }

        let radiance = source
            .split_once("float3 atmosphere_radiance(float3 direction)\n{")
            .unwrap_or_else(|| panic!("{file} declares `atmosphere_radiance`"))
            .1
            .split_once("\n}")
            .expect("the function has a body")
            .0;
        assert!(
            radiance
                .contains("(direction.x * sun.x + direction.z * sun.z) / (view_flat * sun_flat)"),
            "{file} no longer takes the azimuth cosine between the two horizontal \
             projections, so its column and `SkyView::radiance`'s are different columns"
        );
        assert!(
            radiance.contains("return sky_view_at(direction.y, cosine);"),
            "{file} no longer reads the row from the direction's own `y`"
        );
    }
}

/// `ssr.slang` mixes the LUT into the three bands the way a host predicting
/// a reflected pixel has to.
///
/// The bullet this rung closed said a mirror must read the LUT and a rough
/// lobe must keep the gradient, and the *ramp between them* is the whole of
/// what a test can hold: `render_e2e`'s `an_atmosphere_mirror_reflects_the_
/// luts_limb` predicts a floor band by evaluating this same blend on the
/// host, so a shader that weighted the two differently would move every
/// prediction at once. The share is `sharpness_of`'s ramp, which is why the
/// argument is passed in rather than derived here.
#[test]
fn the_reflection_pass_blends_the_lut_over_the_bands() {
    let source = include_str!("../../shaders/ssr.slang");
    let body = source
        .split_once("float3 sky_environment(float3 direction, float roughness, float share)\n{")
        .expect("ssr.slang declares `sky_environment`")
        .1
        .split_once("\n}\n")
        .expect("the function has a body")
        .0;
    for line in [
        // The bands, at the surface's own roughness.
        "float3 bands = sky_prefiltered(direction, roughness);",
        // A frame with no atmosphere returns them untouched, which is what
        // keeps every golden blessed before this existed byte-identical.
        "if (camera.atmosphere.w <= 0.0)",
        "return bands;",
        // And the two-ended blend, in the form the host mirror is written
        // in — `lerp` is the other one and the two differ in floating point.
        "return bands * (1.0 - share) + atmosphere_radiance(direction) * share;",
    ] {
        assert!(
            body.contains(line),
            "ssr.slang's `sky_environment` no longer contains `{line}`, so a host \
             predicting a reflected pixel is predicting a different blend"
        );
    }
    assert!(
        source.contains("+ sky_environment(reflection_direction, surface.a, sharpness);"),
        "ssr.slang no longer hands `sky_environment` the march's own sharpness ramp, so \
         the lobe that reads one LUT tap and the lobe that trusts one screen-space ray \
         are no longer the same lobe"
    );
}

/// The gradient the reflection pass is handed reads the same three
/// directions the background does.
#[test]
fn the_gradient_fit_takes_the_luts_own_bands() {
    let sky = SkyView::build(&LOW_SUN);
    let fit = sky.gradient_fit();
    assert_eq!(fit.zenith, sky.radiance([0.0, 1.0, 0.0]));
    assert_eq!(fit.ground, sky.radiance([0.0, -1.0, 0.0]));
    // The horizon band is the azimuthal mean, so it sits between the
    // brightest and the dimmest horizon the LUT holds.
    let towards = sky.radiance([1.0, 0.0, 0.0]);
    let away = sky.radiance([-1.0, 0.0, 0.0]);
    for channel in 0..3 {
        assert!(
            fit.horizon[channel] < towards[channel] && fit.horizon[channel] > away[channel],
            "the horizon band {} in channel {channel} is not between {} and {}",
            fit.horizon[channel],
            away[channel],
            towards[channel]
        );
    }
}

/// How far [`sun_limb`] may sit from Hillaire's `mu^a`, in absolute terms.
///
/// **Measured rather than chosen.** The fit is a Lawson-weighted
/// least-squares polynomial in `t = mu^{1/8}`, and the sweep that produced
/// it read 5.1e-5 at degree five, 5.8e-6 at the degree
/// [`SUN_LIMB_FIT_DEGREE`] ships and 4.6e-7 at degree seven. The test below
/// prints what the shipped `f32` evaluation actually reaches; this is a
/// round figure just above it, and it is fifty times under the `2^-11`
/// relative step an `Rgba16Float` attachment quantises the result to
/// anyway.
const MAX_LIMB_ERROR: f64 = 1.0e-5;

/// How far the disc's integral may sit from the illuminance it carries, as
/// a share of it.
///
/// The construction is exact in real arithmetic — see [`SUN_LIMB_MEAN`] —
/// so what is left is [`MAX_LIMB_ERROR`] spread over the disc and the `f32`
/// rounding of a value that arrives through a division, four square roots
/// and a Horner. The test prints what it reaches.
const MAX_DISC_ENERGY_ERROR: f64 = 1.0e-5;

/// The constants that describe the disc are the angle they are named for.
///
/// [`SUN_ANGULAR_RADIUS_VERSINE`] and [`SUN_LIMB_MEAN`] are both written as
/// literals, because reaching either from [`SUN_ANGULAR_RADIUS_DEGREES`]
/// and [`SUN_LIMB_EXPONENTS`] takes a `cos` and a division the runtime path
/// is not allowed. This is where that conversion happens, in `f64`, once.
#[test]
fn the_suns_versine_is_the_angle_it_names() {
    let radius = f64::from(SUN_ANGULAR_RADIUS_DEGREES).to_radians();
    let versine = 1.0 - radius.cos();
    let miss = relative(f64::from(SUN_ANGULAR_RADIUS_VERSINE), versine);
    eprintln!(
        "crcbl atmosphere: the sun's angular radius is {SUN_ANGULAR_RADIUS_DEGREES}°, whose \
         versine is {versine:.9e} against the stored {SUN_ANGULAR_RADIUS_VERSINE:e} — \
         {miss:.2e} apart; the disc fills {SUN_SOLID_ANGLE:e} sr, so a sun of unit \
         illuminance is {} at its centre on red",
        1.0 / (SUN_SOLID_ANGLE * SUN_LIMB_MEAN[0]),
    );
    assert!(
        miss <= f64::from(f32::EPSILON),
        "the stored versine {SUN_ANGULAR_RADIUS_VERSINE:e} is {miss:.2e} from \
         `1 - cos({SUN_ANGULAR_RADIUS_DEGREES}°)`, which is more than a rounding to `f32`"
    );
    // The mean is the closed form its doc derives, and nothing rounds it
    // out of being one: `2/(a + 2)`.
    for (channel, exponent) in SUN_LIMB_EXPONENTS.into_iter().enumerate() {
        let expected = 2.0 / (f64::from(exponent) + 2.0);
        assert!(
            relative(f64::from(SUN_LIMB_MEAN[channel]), expected) <= f64::from(f32::EPSILON),
            "channel {channel}'s limb mean is {} where `2/(a + 2)` is {expected}",
            SUN_LIMB_MEAN[channel]
        );
    }
}

/// [`sun_limb`] is Hillaire 2020's `mu^a` to [`MAX_LIMB_ERROR`].
///
/// **The claim the fit exists to make.** The paper's factor is a `pow` and
/// this workspace lets none reach a colour, so what ships is a polynomial;
/// the only thing that makes that legitimate is a bound on the difference,
/// and this is where it is taken. The sweep walks a grid uniform in the
/// fit's own variable — a grid uniform in `mu` puts almost no nodes in the
/// half of `t` below 0.25, which is exactly where a fit of a function with
/// an infinite derivative at zero goes wrong.
///
/// It also asserts the two ends, which the error bound alone does not
/// pin: a factor that is not one at the disc's centre is a sun of the wrong
/// brightness, and one that does not reach zero at the limb is a disc with
/// a step in its edge.
#[test]
fn the_limb_fit_tracks_the_papers_curve() {
    let mut worst = [0.0f64; 3];
    let mut worst_at = [0.0f64; 3];
    let nodes = 200_001;
    for node in 0..nodes {
        let root = node as f64 / (nodes - 1) as f64;
        // `t = mu^{1/8}`, so `mu = t^8` and `mu² = t^16`.
        let mu = root.powi(8);
        let measured = sun_limb((mu * mu) as f32);
        for (channel, exponent) in SUN_LIMB_EXPONENTS.into_iter().enumerate() {
            let expected = mu.powf(f64::from(exponent));
            let miss = (f64::from(measured[channel]) - expected).abs();
            if miss > worst[channel] {
                worst[channel] = miss;
                worst_at[channel] = mu;
            }
        }
    }
    eprintln!(
        "crcbl atmosphere: the degree-{SUN_LIMB_FIT_DEGREE} limb fit misses Hillaire's \
         `mu^a` by at most {:.3e}/{:.3e}/{:.3e} (at mu {:.4}/{:.4}/{:.4}) against a budget \
         of {MAX_LIMB_ERROR:e}",
        worst[0], worst[1], worst[2], worst_at[0], worst_at[1], worst_at[2],
    );
    for (channel, miss) in worst.into_iter().enumerate() {
        assert!(
            miss <= MAX_LIMB_ERROR,
            "channel {channel}'s limb fit misses `mu^{}` by {miss:.3e} at mu {:.4}, against \
             a budget of {MAX_LIMB_ERROR:e}",
            SUN_LIMB_EXPONENTS[channel],
            worst_at[channel],
        );
    }
    let centre = sun_limb(1.0);
    let limb = sun_limb(0.0);
    for channel in 0..3 {
        assert!(
            (f64::from(centre[channel]) - 1.0).abs() <= MAX_LIMB_ERROR,
            "the disc's centre is darkened to {} on channel {channel}, where the paper's \
             factor is one there",
            centre[channel]
        );
        assert!(
            f64::from(limb[channel]) <= MAX_LIMB_ERROR,
            "the disc's limb reaches {} on channel {channel}, where the paper's factor is \
             zero there",
            limb[channel]
        );
    }
}

/// **The disc carries the whole of the sun's illuminance.**
///
/// [`SkyView::disc_radiance`]'s invariant, and the reason
/// [`SUN_LIMB_MEAN`] exists: integrating a radiance over the solid angle it
/// fills gives back an illuminance, and this one has to be the illuminance
/// the `DirectionalLight` beside it shades with — otherwise a scene has two
/// suns of different brightnesses in it and nothing says so.
///
/// The quadrature is Simpson's in the fit's own variable `t`, where the
/// integrand is a polynomial: `dω = Ω·2r dr` exactly — the disc's radial
/// coordinate is linear in the ray's cosine and `dω = 2π dc` — and
/// `2r dr = d(r²) = d(1 − t^16) = −16 t^15 dt`. So the whole integral is
/// `Ω ∫₀¹ 16 t^15 L(t) dt` with `L` a degree-six polynomial in `t`, and
/// what is left in the residual below is the `f32` arithmetic and the fit,
/// not the rule.
///
/// **Two atmospheres**, because the transmittance is the one part of the
/// disc that is not the light: at the top of the atmosphere there is no air
/// to redden the sun and the integral is the illuminance itself, and at sea
/// level it is that illuminance times what the air leaves — the same
/// [`sample_transmittance`] the build reads, so this asserts the
/// normalisation rather than re-deriving the physics.
#[test]
fn the_disc_integrates_back_to_the_suns_illuminance() {
    let mut worst = 0.0f64;
    for atmosphere in [
        LOW_SUN,
        Atmosphere {
            sun_illuminance: [3.0, 2.0, 1.0],
            ..LOW_SUN
        },
        Atmosphere {
            altitude_km: TOP_RADIUS_KM - GROUND_RADIUS_KM,
            ..LOW_SUN
        },
    ] {
        let sky = SkyView::build(&atmosphere);
        let sun = atmosphere.sun_direction;
        // A unit vector perpendicular to the sun, so a ray at a given
        // cosine can be built without a trigonometric function: the sun's
        // own horizontal component turned a quarter turn about `+Y`.
        let flat = (sun[0] * sun[0] + sun[2] * sun[2]).sqrt();
        assert!(flat > 0.0, "this fixture's sun is not straight overhead");
        let across = [sun[2] / flat, 0.0, -sun[0] / flat];

        let intervals = 4096;
        let mut total = [0.0f64; 3];
        for (channel, band) in total.iter_mut().enumerate() {
            let at = |root: f64| {
                let radius_squared = 1.0 - root.powi(16);
                let cosine = 1.0 - radius_squared * f64::from(SUN_ANGULAR_RADIUS_VERSINE);
                let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
                let direction = [
                    (cosine * f64::from(sun[0]) + sine * f64::from(across[0])) as f32,
                    (cosine * f64::from(sun[1]) + sine * f64::from(across[1])) as f32,
                    (cosine * f64::from(sun[2]) + sine * f64::from(across[2])) as f32,
                ];
                16.0 * root.powi(15) * f64::from(sky.disc_radiance(direction)[channel])
            };
            let step = 1.0 / f64::from(intervals);
            let mut sum = at(0.0) + at(1.0);
            for node in 1..intervals {
                let weight = if node % 2 == 1 { 4.0 } else { 2.0 };
                sum += weight * at(f64::from(node) * step);
            }
            *band = f64::from(SUN_SOLID_ANGLE) * sum * step / 3.0;
        }

        let transmittance = sample_transmittance(atmosphere.view_radius_km(), sun[1]);
        for channel in 0..3 {
            let expected =
                f64::from(atmosphere.sun_illuminance[channel]) * f64::from(transmittance[channel]);
            let miss = relative(total[channel], expected);
            worst = worst.max(miss);
            assert!(
                miss <= MAX_DISC_ENERGY_ERROR,
                "at {} km the disc integrates to {} on channel {channel} where the sun \
                 delivers {expected} — {miss:.3e} apart, against a budget of \
                 {MAX_DISC_ENERGY_ERROR:e}",
                atmosphere.altitude_km,
                total[channel],
            );
        }
    }
    eprintln!(
        "crcbl atmosphere: over three suns the disc's integral misses the illuminance it \
         carries by at most {worst:.3e}, against a budget of {MAX_DISC_ENERGY_ERROR:e}"
    );
    assert!(worst > 0.0, "an integral that is exact has not been taken");
}

/// The disc is a disc: bright at its centre, darker towards its limb, and
/// nothing at all outside it.
///
/// The shape claim [`the_disc_integrates_back_to_the_suns_illuminance`]
/// cannot make — a disc of the right total energy and the wrong profile
/// passes that one — and it is also what says the versine comparison finds
/// the edge where the angle says it is rather than a rounding away from it.
#[test]
fn the_disc_darkens_towards_its_limb_and_stops_at_it() {
    let sky = SkyView::build(&LOW_SUN);
    let sun = LOW_SUN.sun_direction;
    let flat = (sun[0] * sun[0] + sun[2] * sun[2]).sqrt();
    let across = [sun[2] / flat, 0.0, -sun[0] / flat];
    let at = |radius: f64| {
        let cosine = 1.0 - radius * radius * f64::from(SUN_ANGULAR_RADIUS_VERSINE);
        let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
        sky.disc_radiance([
            (cosine * f64::from(sun[0]) + sine * f64::from(across[0])) as f32,
            (cosine * f64::from(sun[1]) + sine * f64::from(across[1])) as f32,
            (cosine * f64::from(sun[2]) + sine * f64::from(across[2])) as f32,
        ])
    };

    let centre = at(0.0);
    for (channel, reading) in centre.into_iter().enumerate() {
        // [`MAX_LIMB_ERROR`] and not equality: the fit's own value at the
        // centre is one to within that, and the stored radiance is what it
        // multiplies.
        let stored = sky.sun_disc()[channel];
        let miss = relative(f64::from(reading), f64::from(stored));
        assert!(
            miss <= MAX_LIMB_ERROR,
            "the ray straight at the sun reads {reading} on channel {channel} where the \
             disc's own centre is {stored}"
        );
    }
    let mut previous = centre;
    for step in 1..=20 {
        let sample = at(f64::from(step) / 20.0);
        for channel in 0..3 {
            assert!(
                sample[channel] < previous[channel],
                "the disc is no darker at {}/20 of its radius than at {}/20 on channel \
                 {channel}: {} against {}",
                step,
                step - 1,
                sample[channel],
                previous[channel],
            );
        }
        previous = sample;
    }
    // And it stops. A hair inside the limb is still lit; a hair outside is
    // not, and neither is the far side of the sky.
    assert!(at(0.999)[0] > 0.0, "the disc is dark inside its own limb");
    assert_eq!(at(1.001), [0.0; 3], "the disc reaches past its limb");
    assert_eq!(
        sky.disc_radiance([-sun[0], -sun[1], -sun[2]]),
        [0.0; 3],
        "the anti-solar point holds a sun"
    );
    // Blue is darkened most, which is Hillaire's exponents in the order the
    // paper writes them and the reason the sun's limb is redder than its
    // middle. Read as a share of each channel's own centre, since the three
    // channels do not start at the same radiance.
    let edge = at(0.9);
    let shares: Vec<f32> = (0..3).map(|c| edge[c] / centre[c]).collect();
    assert!(
        shares[0] > shares[1] && shares[1] > shares[2],
        "at nine tenths of its radius the disc keeps {shares:?} of its centre, which is not \
         a limb that reddens"
    );
}

/// A sun under the horizon draws no disc, and one at the top of the
/// atmosphere draws an unreddened one.
///
/// The transmittance branch [`SkyViewBuild::start`] takes. Without it a
/// viewpoint on the ground reads the table along a ray that goes through
/// the planet, and the sun sets by sinking into a floor with its disc still
/// lit behind it.
#[test]
fn a_sun_under_the_horizon_draws_no_disc() {
    let under = Atmosphere {
        sun_direction: [0.984_807_7, -0.173_648_18, 0.0],
        ..LOW_SUN
    };
    let sky = SkyView::build(&under);
    assert_eq!(
        sky.sun_disc(),
        [0.0; 3],
        "a sun below the horizon still has a disc"
    );
    assert_eq!(sky.disc_radiance(under.sun_direction), [0.0; 3]);

    // Above the air the disc is the illuminance over the solid angle and
    // the limb mean, with nothing taken out of it.
    let above = Atmosphere {
        altitude_km: TOP_RADIUS_KM - GROUND_RADIUS_KM,
        ..LOW_SUN
    };
    let thin = SkyView::build(&above);
    let ground = SkyView::build(&LOW_SUN);
    for channel in 0..3 {
        assert!(
            thin.sun_disc()[channel] > ground.sun_disc()[channel],
            "channel {channel}'s disc is no brighter above the air ({}) than under it ({})",
            thin.sun_disc()[channel],
            ground.sun_disc()[channel],
        );
    }
    // And the air reddens what is left: a sun ten degrees up loses more
    // blue than red on the way down.
    let share = |channel: usize| ground.sun_disc()[channel] / thin.sun_disc()[channel];
    assert!(
        share(0) > share(2),
        "the air leaves {} of the disc's red and {} of its blue, which is not a reddened sun",
        share(0),
        share(2),
    );
}

/// [`SkyView::drawn_radiance`] is the two terms `sky.slang` adds, held
/// under [`MAX_RADIANCE`].
///
/// The clamp is not decoration: the disc is the illuminance over
/// [`SUN_SOLID_ANGLE`], which is fourteen thousand times it, so a sun bright
/// enough to matter in a scene reaches an `Rgba16Float` attachment as an
/// infinity — and an infinity in the scene target is a bloom chain that
/// spreads a `NaN` over the frame. Bloom and the exposure pass carry the
/// range under it.
#[test]
fn the_drawn_sky_is_the_two_terms_under_the_targets_maximum() {
    let sky = SkyView::build(&LOW_SUN);
    // Away from the sun there is no disc, so the drawn sky is the LUT.
    let away = [-LOW_SUN.sun_direction[0], 0.5, 0.0];
    assert_eq!(sky.drawn_radiance(away), sky.radiance(away));

    let sun = LOW_SUN.sun_direction;
    let drawn = sky.drawn_radiance(sun);
    for (channel, reading) in drawn.into_iter().enumerate() {
        let scattered = sky.radiance(sun)[channel];
        assert!(
            reading > scattered,
            "the drawn sky at the sun reads {reading} on channel {channel} where the \
             scattered sky alone reads {scattered}"
        );
    }

    // A sun bright enough to clip does, and the LUT under it does not
    // reach the top on its own — so the clamp is the disc's.
    let fierce = SkyView::build(&Atmosphere {
        sun_illuminance: [1.0e4; 3],
        ..LOW_SUN
    });
    let clipped = fierce.drawn_radiance(sun);
    assert_eq!(
        clipped,
        [MAX_RADIANCE; 3],
        "a sun of {:?} does not reach the target's maximum",
        fierce.sun_disc()
    );
    for channel in 0..3 {
        assert!(
            fierce.radiance(sun)[channel] < MAX_RADIANCE,
            "the scattered sky alone reaches the clamp, so the assertion above is not \
             about the disc"
        );
    }
}

/// `sky.slang` spells the disc the way this module does.
///
/// [`the_shader_reads_the_lut_the_way_the_host_does`]' claim for the second
/// half of the pass: Slang has no `#include`, so the fit's coefficients and
/// the arithmetic around them are written twice, and this is what keeps the
/// two copies one function. The coefficients are **parsed** rather than
/// compared as text, because the two languages do not spell a float the
/// same way.
#[test]
fn the_shader_spells_the_limb_fit_the_host_does() {
    let source = include_str!("../../shaders/sky.slang");
    let table = source
        .split_once("static const float3 SUN_LIMB_FIT[7] = {")
        .expect("sky.slang declares `SUN_LIMB_FIT`")
        .1
        .split_once("};")
        .expect("the table ends")
        .0;
    let rows: Vec<[f32; 3]> = table
        .split("float3(")
        .skip(1)
        .map(|row| {
            let lanes: Vec<f32> = row
                .split_once(')')
                .expect("a row closes")
                .0
                .split(',')
                .map(|lane| lane.trim().parse::<f32>().expect("a float literal"))
                .collect();
            [lanes[0], lanes[1], lanes[2]]
        })
        .collect();
    assert_eq!(
        rows.len(),
        SUN_LIMB_FIT.len(),
        "sky.slang carries {} rows of the limb fit and this module carries {}",
        rows.len(),
        SUN_LIMB_FIT.len()
    );
    for (power, row) in rows.into_iter().enumerate() {
        assert_eq!(
            row, SUN_LIMB_FIT[power],
            "sky.slang's limb fit differs from this module's at t^{power}"
        );
    }

    let body = source
        .split_once("float3 sun_disc(float3 direction)\n{")
        .expect("sky.slang declares `sun_disc`")
        .1
        .split_once("\n}")
        .expect("the function has a body")
        .0;
    for line in [
        // The versine, formed where the two vectors differ.
        "float versine = 0.5 * dot(apart, apart);",
        // The disc's radial coordinate, against the angle the block carries.
        "float radius_squared = versine / camera.sun_disc.w;",
        // Four square roots, which is `mu^{1/8}` out of `mu²`.
        "float root = sqrt(sqrt(sqrt(sqrt(1.0 - radius_squared))));",
        // Horner from the top, which is the order `sun_limb` evaluates in.
        "limb = limb * root + SUN_LIMB_FIT[power];",
    ] {
        assert!(
            body.contains(line),
            "sky.slang's `sun_disc` no longer contains `{line}`, so it and \
             `SkyView::disc_radiance` are drawing different discs"
        );
    }
    assert!(
        source.contains("atmosphere_radiance(direction) + sun_disc(direction)"),
        "sky.slang's atmosphere arm no longer adds the disc to the scattered sky"
    );
    let ceiling = source
        .split_once("static const float SCENE_TARGET_MAX = ")
        .expect("sky.slang declares `SCENE_TARGET_MAX`")
        .1
        .split_once(';')
        .expect("the constant ends")
        .0
        .trim()
        .parse::<f32>()
        .expect("the constant is a literal");
    assert_eq!(
        ceiling, MAX_RADIANCE,
        "sky.slang clamps at {ceiling} where this module's mirror clamps at {MAX_RADIANCE}"
    );
}

/// A world unit a scene might be built at when it wants its air thick, so
/// [`AERIAL_MAX_DISTANCE`] is hundreds of kilometres and a hundred units of
/// floor is tens of them — the scale `crcbl::screenshot::AERIAL_KM_PER_UNIT`
/// draws its aerial fixture at, spelled here again because this crate
/// cannot name that one.
const FAR_KM_PER_UNIT: f32 = 0.2;

/// [`LOW_SUN`] over a scene at [`FAR_KM_PER_UNIT`].
const FAR_LOW_SUN: Atmosphere = Atmosphere {
    km_per_unit: FAR_KM_PER_UNIT,
    ..LOW_SUN
};

/// The air along `direction` — in the LUT's own frame, which is the world's
/// for a sun with no `z` like [`LOW_SUN`]'s — out to `distance_km`, marched
/// directly in `steps` linear slices rather than read from an
/// [`AerialView`], as `float4(in-scatter, mean transmittance)` for the
/// atmosphere's own illuminance.
fn direct_air(
    atmosphere: &Atmosphere,
    direction: [f32; 3],
    distance_km: f32,
    steps: usize,
) -> [f32; 4] {
    let build = SkyViewBuild::start(atmosphere);
    let sun_cosine = direction[0] * build.sun_side + direction[1] * build.sun_up;
    let ray = ViewRay::new(
        build.view_radius,
        direction,
        build.sun_side,
        build.sun_up,
        sun_cosine,
    );
    let mut last = [0.0f32; 4];
    march_checkpoints(ray, distance_km, steps, |radiance, transmittance| {
        last = [
            radiance[0] * atmosphere.sun_illuminance[0],
            radiance[1] * atmosphere.sun_illuminance[1],
            radiance[2] * atmosphere.sun_illuminance[2],
            (transmittance[0] + transmittance[1] + transmittance[2]) / 3.0,
        ];
    });
    last
}

/// Directions [`AerialView`] is checked along, in the LUT's frame: the
/// horizon towards and away from [`LOW_SUN`], across it, straight up, a
/// little down, and one off every texel on both axes.
const AERIAL_RAYS: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0],
    [0.6, -0.1, 0.793_725_4],
    [0.301_511_35, 0.301_511_35, 0.904_534_06],
];

/// A surface at the eye has no air in front of it: no in-scatter and
/// every photon through, exactly.
///
/// **Exactly, and not to a tolerance**, because the eye is not a texel:
/// [`AerialView::sample`] blends the first slice from the identity rather
/// than from a checkpoint, so a read at zero is that identity with nothing
/// rounded into it. A read that blended from checkpoint zero instead would
/// charge a surface at the eye a slice's worth of air — which is what this
/// catches.
///
/// And a scene at a scale of zero kilometres per unit has no air anywhere,
/// which is what makes [`Atmosphere::km_per_unit`] an off position.
#[test]
fn the_air_at_the_eye_is_the_identity() {
    let sky = SkyView::build(&FAR_LOW_SUN);
    let aerial = sky.aerial();
    for direction in AERIAL_RAYS {
        assert_eq!(
            aerial.along(direction, 0.0),
            [0.0, 0.0, 0.0, 1.0],
            "a surface at the eye along {direction:?} is charged for air"
        );
        // And the same direction further out is not the identity, which is
        // what stops the equality above passing on a LUT of nothing.
        let far = aerial.along(direction, 0.5 * AERIAL_MAX_DISTANCE);
        assert!(
            far[3] < 1.0 && far[2] > 0.0,
            "half way out along {direction:?} the air reads {far:?}, which is no air at all"
        );
    }

    let none = SkyView::build(&Atmosphere {
        km_per_unit: 0.0,
        ..LOW_SUN
    });
    for row in 0..AERIAL_VIEW_HEIGHT {
        for column in 0..AERIAL_VIEW_WIDTH {
            for slice in 0..AERIAL_VIEW_SLICES {
                assert_eq!(
                    none.aerial().entry(column, row, slice),
                    [0.0, 0.0, 0.0, 1.0],
                    "({column}, {row}, {slice}) holds air at zero kilometres per unit"
                );
            }
        }
    }
}

/// Along every texel's ray, the transmittance falls and the in-scatter
/// grows at every checkpoint.
///
/// **Strictly at the metre's scale**, which is what gives this teeth: the
/// far end is a kilometre out, so every slice of every ray is in the
/// densest air there is and every checkpoint is further into it than the
/// last. A march that restarted its transmittance at each checkpoint — the
/// shape a slice loop cut from a whole-ray march is exposed to — leaves it
/// flat, and one that visited its checkpoints out of order breaks the
/// ordering outright.
///
/// **Only never backwards at [`FAR_KM_PER_UNIT`]**, where the far end is
/// hundreds of kilometres out and a ray climbing towards the zenith leaves
/// the atmosphere well before it: past the top there is no air to thicken,
/// and the checkpoints there are rightly equal to the last `f32`.
#[test]
fn the_air_thickens_with_distance() {
    for (atmosphere, strict) in [(LOW_SUN, true), (FAR_LOW_SUN, false)] {
        let sky = SkyView::build(&atmosphere);
        let aerial = sky.aerial();
        let scale = atmosphere.km_per_unit;
        for row in 0..AERIAL_VIEW_HEIGHT {
            for column in 0..AERIAL_VIEW_WIDTH {
                let mut before = [0.0, 0.0, 0.0, 1.0];
                for slice in 0..AERIAL_VIEW_SLICES {
                    let entry = aerial.entry(column, row, slice);
                    let thinner = if strict {
                        entry[3] < before[3]
                    } else {
                        entry[3] <= before[3]
                    };
                    assert!(
                        thinner,
                        "at {scale} km per unit ({column}, {row}) transmits {} at checkpoint \
                         {slice} and {} before it",
                        entry[3], before[3]
                    );
                    for channel in 0..3 {
                        let brighter = if strict {
                            entry[channel] > before[channel]
                        } else {
                            entry[channel] >= before[channel]
                        };
                        assert!(
                            brighter,
                            "at {scale} km per unit ({column}, {row}) scatters {} in channel \
                             {channel} at checkpoint {slice} and {} before it",
                            entry[channel], before[channel]
                        );
                    }
                    before = entry;
                }
            }
        }
    }
}

/// The last checkpoint is the air out to the far end, marched directly.
///
/// Two oracles, one of them independent of this module's integrator:
///
/// * **A level ray at the ground is a closed form.** At [`KM_PER_METRE`]
///   the far end is a kilometre out, and the row just under the horizon
///   stays under the idealised sphere all the way there, so every sample is
///   taken at the ground's own density: the transmittance is `e^{−σ₀ d}`
///   per channel with `σ₀` the sea-level extinction. That is what catches
///   the scale — a `km_per_unit` applied twice, or not at all, or
///   [`AERIAL_MAX_DISTANCE`] read as kilometres.
/// * **Every other ray is its own march, far finer.** At
///   [`FAR_KM_PER_UNIT`] the far end is hundreds of kilometres out and the
///   planet curves away under it, which no closed form follows; a direct
///   march at [`FINE_AIR_FACTOR`] times the slices is what the LUT's last
///   checkpoint has to agree with. The tolerance is what one sample per
///   slice costs against that, printed and measured rather than chosen.
#[test]
fn the_last_checkpoint_is_a_direct_march_to_the_far_end() {
    let near = SkyView::build(&LOW_SUN);
    let under = AERIAL_VIEW_HEIGHT / 2 - 1;
    assert!(
        sky_view_up_of(axis_value(under, AERIAL_VIEW_HEIGHT)) < 0.0,
        "the row under the horizon is not under it"
    );
    let distance_km = f64::from(LOW_SUN.aerial_max_km());
    let mut closed = 0.0f64;
    for channel in 0..3 {
        let sea_level = f64::from(extinction(0.0)[channel]);
        closed += (-sea_level * distance_km).exp() / 3.0;
    }
    let mut worst_level = 0.0f64;
    for column in 0..AERIAL_VIEW_WIDTH {
        let marched = f64::from(near.aerial().entry(column, under, AERIAL_VIEW_SLICES - 1)[3]);
        let miss = relative(marched, closed);
        worst_level = worst_level.max(miss);
        assert!(
            miss <= MAX_LEVEL_AIR_ERROR,
            "the level ray in column {column} transmits {marched} over {distance_km} km \
             where the sea-level closed form gives {closed}, a miss of {miss}"
        );
    }

    let far = SkyView::build(&FAR_LOW_SUN);
    let mut worst_scatter = 0.0f32;
    let mut worst_transmittance = 0.0f32;
    for row in [
        0,
        under,
        under + 1,
        AERIAL_VIEW_HEIGHT * 3 / 4,
        AERIAL_VIEW_HEIGHT - 1,
    ] {
        let up = sky_view_up_of(aerial_axis_value(row, AERIAL_VIEW_HEIGHT));
        let side = (1.0 - up * up).max(0.0).sqrt();
        for column in [0, AERIAL_VIEW_WIDTH / 2, AERIAL_VIEW_WIDTH - 1] {
            let cosine = sky_view_cosine_of(aerial_axis_value(column, AERIAL_VIEW_WIDTH));
            let direction = texel_direction(up, side, cosine);
            let stored = far.aerial().entry(column, row, AERIAL_VIEW_SLICES - 1);
            let direct = direct_air(
                &FAR_LOW_SUN,
                direction,
                FAR_LOW_SUN.aerial_max_km(),
                AERIAL_VIEW_SLICES * FINE_AIR_FACTOR,
            );
            worst_transmittance = worst_transmittance.max(air_miss(stored[3], direct[3], 3));
            for channel in 0..3 {
                worst_scatter =
                    worst_scatter.max(air_miss(stored[channel], direct[channel], channel));
            }
        }
    }
    assert!(
        worst_scatter <= MAX_FAR_SCATTER_ERROR && worst_transmittance <= MAX_FAR_AIR_ERROR,
        "the last checkpoint misses a march {FINE_AIR_FACTOR} times finer by {worst_scatter} \
         of its in-scatter and {worst_transmittance} of transmittance"
    );
    eprintln!(
        "crcbl-shaders atmosphere: the level ray's last checkpoint tracks its closed form to \
         {worst_level:.2e}; at {FAR_KM_PER_UNIT} km per unit the last checkpoint misses a \
         march {FINE_AIR_FACTOR} times finer by {:.3}% of its in-scatter and \
         {worst_transmittance:.2e} of transmittance at worst",
        worst_scatter * 100.0,
    );
}

/// How many times finer than the LUT the direct march it is held to cuts
/// its ray.
const FINE_AIR_FACTOR: usize = 64;

/// The largest share of the sea-level closed form a level ray's last
/// checkpoint may miss it by — `f32` accumulation over the slices and
/// [`crate::fog::exp_neg`]'s own error, and nothing else, since the
/// density along that ray is exactly the ground's.
const MAX_LEVEL_AIR_ERROR: f64 = 1.0e-5;

/// The largest share of a far finer march's in-scatter the last checkpoint
/// may miss it by at [`FAR_KM_PER_UNIT`]. Twice what
/// `the_last_checkpoint_is_a_direct_march_to_the_far_end` printed.
const MAX_FAR_SCATTER_ERROR: f32 = 0.11;

/// The largest transmittance the last checkpoint may miss a far finer
/// march's by at [`FAR_KM_PER_UNIT`]. Twice what
/// `the_last_checkpoint_is_a_direct_march_to_the_far_end` printed.
const MAX_FAR_AIR_ERROR: f32 = 0.012;

/// The uploaded rows are the aerial LUT, exactly, in the order the
/// composite indexes them — [`the_rows_carry_the_lut_they_encode`]'s claim
/// for the second buffer.
#[test]
fn the_aerial_rows_carry_the_lut_they_encode() {
    let sky = SkyView::build(&FAR_LOW_SUN);
    let aerial = sky.aerial();
    let rows = aerial.rows();
    assert_eq!(rows.len(), AERIAL_VIEW_BUFFER_BYTES);
    let lane = |at: usize| f32::from_le_bytes(rows[at..at + 4].try_into().expect("four"));
    for row in 0..AERIAL_VIEW_HEIGHT {
        for column in 0..AERIAL_VIEW_WIDTH {
            for slice in 0..AERIAL_VIEW_SLICES {
                let at = ((row * AERIAL_VIEW_WIDTH + column) * AERIAL_VIEW_SLICES + slice)
                    * AERIAL_VIEW_ROW_BYTES;
                for (index, value) in aerial.entry(column, row, slice).into_iter().enumerate() {
                    assert_eq!(
                        lane(at + index * 4),
                        value,
                        "({column}, {row}, {slice}) lane {index}"
                    );
                }
            }
        }
    }
    assert!(
        rows.as_chunks::<4>()
            .0
            .iter()
            .map(lane_of)
            .collect::<std::collections::BTreeSet<u32>>()
            .len()
            > 1000,
        "the aerial LUT holds too few distinct values for this comparison to mean anything"
    );
}

/// `volumetric_composite.slang` reads the aerial LUT the way
/// [`AerialView::sample`] and [`AerialView::along`] do, and composes it
/// the way [`AerialView::composite`] does.
///
/// [`the_shader_reads_the_lut_the_way_the_host_does`]' claim for the third
/// LUT: the dimensions and the far end are compared as numbers, because a
/// LUT read at the wrong size or scale is air that is smoothly and
/// plausibly wrong; the rest are the lines whose absence would change what
/// the shader computes. The composite's own order — the air first, the
/// local fog over it, the sky pixel spared — is held here too.
#[test]
fn the_composite_reads_the_aerial_lut_the_way_the_host_does() {
    let source = include_str!("../../shaders/volumetric_composite.slang");
    let declared = |name: &str| {
        source
            .split_once(&format!("static const uint {name} = "))
            .unwrap_or_else(|| panic!("the composite declares `{name}`"))
            .1
            .split_once(';')
            .expect("the constant ends")
            .0
            .trim()
            .parse::<usize>()
            .expect("the constant is a literal")
    };
    assert_eq!(declared("AERIAL_VIEW_WIDTH"), AERIAL_VIEW_WIDTH);
    assert_eq!(declared("AERIAL_VIEW_HEIGHT"), AERIAL_VIEW_HEIGHT);
    assert_eq!(declared("AERIAL_VIEW_SLICES"), AERIAL_VIEW_SLICES);
    assert_eq!(
        crate::volumetric::tests::shader_scalar(source, "AERIAL_MAX_DISTANCE"),
        AERIAL_MAX_DISTANCE,
        "the composite's far end is not this module's"
    );

    let body = |signature: &str| {
        source
            .split_once(signature)
            .unwrap_or_else(|| panic!("the composite declares `{signature}`"))
            .1
            .split_once("\n}")
            .expect("the function has a body")
            .0
    };
    let slice = body(
        "float4 aerial_slice(uint x0, uint x1, float fx, uint y0, uint y1, float fy, uint \
         slice)\n{",
    );
    for line in [
        // `entry`'s order: row slowest, slice fastest.
        "aerial[(row0 + x0) * AERIAL_VIEW_SLICES + slice] * (1.0 - fx)",
        "aerial[(row1 + x1) * AERIAL_VIEW_SLICES + slice] * fx;",
        // The two-ended blend `bilinear` uses.
        "return top * (1.0 - fy) + bottom * fy;",
    ] {
        assert!(
            slice.contains(line),
            "the composite's `aerial_slice` no longer contains `{line}`"
        );
    }
    let at = body("float4 aerial_at(float up, float azimuth_cosine, float distance)\n{");
    for line in [
        // The sky-view LUT's two maps, unchanged.
        "float u = sqrt(max(0.0, (1.0 - clamp(azimuth_cosine, -1.0, 1.0)) * 0.5));",
        "float v = 0.5 + 0.5 * (clamped >= 0.0 ? root : -root);",
        "float across = clamp(u, 0.0, 1.0) * float(AERIAL_VIEW_WIDTH - 1);",
        "float down = clamp(v, 0.0, 1.0) * float(AERIAL_VIEW_HEIGHT - 1);",
        // The distance axis: checkpoint `k` at `k + 1` slices, clamped.
        "float depth = clamp(distance / AERIAL_MAX_DISTANCE, 0.0, 1.0) * \
         float(AERIAL_VIEW_SLICES);",
        "float slice = min(floor(depth), float(AERIAL_VIEW_SLICES - 1));",
        "float fz = clamp(depth - slice, 0.0, 1.0);",
        // The eye is the identity, not a texel.
        "float4 closer = float4(0.0, 0.0, 0.0, 1.0);",
        "return closer * (1.0 - fz) + further * fz;",
    ] {
        assert!(
            at.contains(line),
            "the composite's `aerial_at` no longer contains `{line}`, so it and \
             `AerialView::sample` are reading different air"
        );
    }
    let along = body("float4 aerial_along(float3 direction, float distance)\n{");
    for line in [
        "(direction.x * sun.x + direction.z * sun.z) / (view_flat * sun_flat)",
        "return aerial_at(direction.y, cosine, distance);",
    ] {
        assert!(
            along.contains(line),
            "the composite's `aerial_along` no longer contains `{line}`"
        );
    }
    let main = source
        .split_once("float4 fragmentMain(FullscreenOutput input) : SV_Target\n{")
        .expect("the composite declares its fragment stage")
        .1;
    for line in [
        // `composite`'s order: the air over the surface first...
        "surface = surface * air.a + air.rgb;",
        // ...and the local column over that.
        "float3 lit = surface * (prefix.a * partial_survives) + prefix.rgb",
        // The column's own switch, read as `LOCAL_COLUMN_OFF` is written.
        "if (params.fog_params.w > 0.0 || froxel >= params.froxel_count)",
    ] {
        assert!(
            main.contains(line),
            "the composite's fragment stage no longer contains `{line}`"
        );
    }
    // The air is composed only inside the branch that reads the switch —
    // as `ATMOSPHERE_ON` is written — and that a sky pixel never enters.
    let covered = main
        .split_once("if (params.aerial_params.w > 0.0 && depth > DEPTH_FAR)\n    {")
        .expect("the composite composes the air behind its switch and the clear depth")
        .1
        .split_once("\n    }")
        .expect("the branch closes")
        .0;
    assert!(
        covered.contains("aerial_along(") && main.matches("aerial_along(").count() == 1,
        "the composite reads the air outside the branch that spares the sky"
    );
    const {
        assert!(
            crate::sky::ATMOSPHERE_ON > 0.0 && crate::sky::ATMOSPHERE_OFF <= 0.0,
            "the switch's two values no longer fall either side of the shader's test"
        );
    };
    const {
        assert!(
            crate::volumetric::LOCAL_COLUMN_OFF > 0.0 && crate::volumetric::LOCAL_COLUMN_ON <= 0.0,
            "the column switch's two values no longer fall either side of the shader's test"
        );
    };
}

/// What a finer [`AerialView`] would move a read by, printed as a sweep
/// and asserted at the shipped size, at two scales.
///
/// **The distance axis** is swept: at each slice count, a read between two
/// checkpoints is the linear blend of the two, and it is compared against a
/// direct march to the read's own distance along [`AERIAL_RAYS`]. **The
/// direction axes** are measured at the shipped size only — the LUT's size
/// is a constant — by reading the built LUT between texels and comparing
/// that against the same direct march, which is the whole trilinear read's
/// error.
///
/// **Two scales, because the slices are world units and the air is
/// kilometres.** At [`KM_PER_METRE`] a slice is a few dozen metres and the
/// read is the air to a fraction of a per cent. At [`FAR_KM_PER_UNIT`] a
/// slice is kilometres long, and one sample per slice is no longer the
/// integral: inside the first slice the linear blend from the eye's
/// identity bends away from an in-scatter that is not linear over that
/// length, and a ray climbing towards the zenith crosses several of the
/// aerosol's scale heights inside one slice. Both bounds are twice what
/// this printed when it was written; the second is a regression guard on
/// a known coarseness rather than a claim of accuracy, and
/// `docs/backlog/rendering-atmosphere-gaps.md` carries the gap.
#[test]
fn the_aerial_view_has_converged_at_the_shipped_size() {
    let mut printed = String::new();
    for (atmosphere, slice_bound, read_bound) in [
        (LOW_SUN, MAX_AIR_SLICE_ERROR, MAX_AIR_READ_ERROR),
        (FAR_LOW_SUN, MAX_FAR_SLICE_ERROR, MAX_FAR_READ_ERROR),
    ] {
        let (row, shipped) = distance_axis_sweep(&atmosphere);
        let between = read_between_texels(&atmosphere);
        printed.push_str(&format!(
            "\n  at {} km per unit the distance axis misses a direct march by —{row} — and the \
             shipped LUT read between texels by {:.2}%",
            atmosphere.km_per_unit,
            between * 100.0
        ));
        assert!(
            shipped > 0.0 && shipped <= slice_bound,
            "at {} km per unit the shipped distance axis misses a direct march by \
             {shipped}, past {slice_bound}",
            atmosphere.km_per_unit
        );
        assert!(
            between <= read_bound,
            "at {} km per unit the shipped LUT read between texels misses a direct march by \
             {between}, past {read_bound}",
            atmosphere.km_per_unit
        );
    }
    eprintln!("crcbl-shaders atmosphere:{printed}");
}

/// Distances between checkpoints the convergence test reads at, as shares
/// of the far end: one inside the first slice, the rest scattered.
const AIR_REACH: [f32; 5] = [0.013, 0.1, 0.27, 0.5, 0.77];

/// The distance axis's miss against a direct march at each of a sweep of
/// slice counts along [`AERIAL_RAYS`] — the printed row and the shipped
/// count's own figure.
fn distance_axis_sweep(atmosphere: &Atmosphere) -> (String, f32) {
    let max_km = atmosphere.aerial_max_km();
    let sweep = [8usize, 16, 32, 64];
    assert!(
        sweep.contains(&AERIAL_VIEW_SLICES),
        "the sweep no longer covers the shipped slice count, so it measures nothing about it"
    );
    let build = SkyViewBuild::start(atmosphere);
    let mut row = String::new();
    let mut shipped = 0.0f32;
    for slices in sweep {
        let mut worst = 0.0f32;
        for direction in AERIAL_RAYS {
            let mut checkpoints = vec![[0.0f32, 0.0, 0.0, 1.0]];
            let sun_cosine = direction[0] * build.sun_side + direction[1] * build.sun_up;
            march_checkpoints(
                ViewRay::new(
                    build.view_radius,
                    direction,
                    build.sun_side,
                    build.sun_up,
                    sun_cosine,
                ),
                max_km,
                slices,
                |radiance, transmittance| {
                    checkpoints.push([
                        radiance[0] * atmosphere.sun_illuminance[0],
                        radiance[1] * atmosphere.sun_illuminance[1],
                        radiance[2] * atmosphere.sun_illuminance[2],
                        (transmittance[0] + transmittance[1] + transmittance[2]) / 3.0,
                    ]);
                },
            );
            for share in AIR_REACH {
                let depth = share * slices as f32;
                let low = depth.floor() as usize;
                let weight = depth - low as f32;
                let direct = direct_air(
                    atmosphere,
                    direction,
                    share * max_km,
                    slices * FINE_AIR_FACTOR,
                );
                for (lane, value) in direct.into_iter().enumerate() {
                    let read = checkpoints[low][lane] * (1.0 - weight)
                        + checkpoints[low + 1][lane] * weight;
                    worst = worst.max(air_miss(read, value, lane));
                }
            }
        }
        row.push_str(&format!(" {slices}:{:.2}%", worst * 100.0));
        if slices == AERIAL_VIEW_SLICES {
            shipped = worst;
        }
    }
    (row, shipped)
}

/// The shipped LUT's whole trilinear read, along [`AERIAL_RAYS`] — none of
/// which is a texel's own direction — against a direct march.
fn read_between_texels(atmosphere: &Atmosphere) -> f32 {
    let max_km = atmosphere.aerial_max_km();
    let sky = SkyView::build(atmosphere);
    let mut worst = 0.0f32;
    for direction in AERIAL_RAYS {
        for share in AIR_REACH {
            let read = sky.aerial().along(direction, share * AERIAL_MAX_DISTANCE);
            let direct = direct_air(
                atmosphere,
                direction,
                share * max_km,
                AERIAL_VIEW_SLICES * FINE_AIR_FACTOR,
            );
            for (lane, value) in direct.into_iter().enumerate() {
                worst = worst.max(air_miss(read[lane], value, lane));
            }
        }
    }
    worst
}

/// How far a read of the air misses a direct march on `lane`: a share of
/// the in-scatter on the three colour lanes, and an absolute transmittance
/// on the fourth, which is already a share.
fn air_miss(read: f32, direct: f32, lane: usize) -> f32 {
    if lane == 3 {
        (read - direct).abs()
    } else {
        (read - direct).abs() / direct.max(1.0e-9)
    }
}

/// The largest miss the shipped slice count's linear blend may have
/// against a direct march at [`KM_PER_METRE`], in [`air_miss`]'s terms.
const MAX_AIR_SLICE_ERROR: f32 = 0.004;

/// The largest miss the shipped LUT's whole trilinear read may have against
/// a direct march along a direction between its texels at [`KM_PER_METRE`],
/// in [`air_miss`]'s terms.
const MAX_AIR_READ_ERROR: f32 = 0.004;

/// [`MAX_AIR_SLICE_ERROR`] at [`FAR_KM_PER_UNIT`].
const MAX_FAR_SLICE_ERROR: f32 = 0.5;

/// [`MAX_AIR_READ_ERROR`] at [`FAR_KM_PER_UNIT`].
const MAX_FAR_READ_ERROR: f32 = 0.5;
