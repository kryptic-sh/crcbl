//! Bilateral reconstruction tests for the occlusion chain: silhouette halo
//! rejection and thin-sliver nearest-sample fallback.

use super::harness::{
    Chain, EXTENT, FOV_Y, HALO_LINE_Y, Knobs, MESSAGE_SAMPLES, NEAR, PLATE_COLUMNS, PLATE_LIFT,
    RADIUS, Run, WALL_Z, depth_image, depth_of, lifted_depth, run_passes,
};
use crate::harness::Headless;
use crcbl::hal::Features;
use crcbl::render::Projection;

/// How far in front of the wall the halo test's foreground bar stands, in world
/// units.
///
/// **Past both filters' depth tolerance, which is what makes it a silhouette
/// rather than a fold.** `ssao_blur.slang` and `ssao_upsample.slang` share a
/// `DEPTH_TOLERANCE_RADII` of two, so a tap whose surface is more than two
/// [`RADIUS`]-lengths from the pixel's takes no share at all; this is two and a
/// half of them, so the reconstruction's ramp is at zero across this edge and
/// not merely low. [`PLATE_LIFT`] is deliberately the opposite case — inside the
/// radius, so the plate occludes the wall — and the two together are what give
/// this scene an occluded background *and* a foreground the filters must not
/// mix it into.
///
/// Written as a multiple of [`RADIUS`] rather than as a distance, because that
/// is what it is: `ssao_blur.slang` declares `DEPTH_TOLERANCE_RADII = 2.0` and
/// `crcbl_shaders::ssao`'s `the_two_occlusion_filters_share_one_depth_tolerance`
/// is what holds `ssao_upsample.slang`'s copy of it to that one. Move the radius
/// and this edge moves with the tolerance rather than crossing it.
const HALO_LIFT: f32 = RADIUS * 2.5;

/// The screen columns the halo test's foreground bar covers, as `start..end`.
///
/// **Depth-image columns**, like [`PLATE_COLUMNS`], and placed just past that
/// plate's right edge so the wall the bar stands against is the darkest part of
/// the falloff — the halo is the difference between the two surfaces, so a bar
/// against unoccluded wall would have nothing to draw.
///
/// **The start is odd on purpose.** `ssao_upsample.slang` taps the sample a
/// pixel sits on and the next one along each axis, so a bar starting on an even
/// column has its first pixel land exactly on a sample of its own and reads one
/// tap: no neighbour, no halo, nothing measured. An odd start puts the bar's
/// first pixel between a wall sample and a bar sample, which is the pairing the
/// reconstruction has to resolve by depth.
const HALO_COLUMNS: core::ops::Range<u32> = 965..1005;

/// Wall samples read on the near side of the bar, for the contrast the halo
/// would be made of: columns left of [`HALO_COLUMNS`], rows above
/// [`HALO_ROWS`].
///
/// Four, which is clear of the bar's own reconstruction — the taps reach one
/// sample forward and no further — and still inside the darkest part of the
/// falloff. The same four on either axis, because it is the same reach measured
/// in the same pixels.
const HALO_MARGIN: u32 = 4;

/// The screen rows [`the_reconstruction_does_not_halo_a_silhouette_down_a_column`]'s
/// foreground bar covers, as `start..end`.
///
/// **[`HALO_COLUMNS`] turned a quarter turn.** The bar spans every column where
/// that one spans every row, and it sits the same distance past
/// [`PLATE_ROWS`]'s lower edge that that range sits past [`PLATE_COLUMNS`]'s
/// right one — the same distance, in the same pixels, because the projected
/// radius is the same count of them on both axes and so is the falloff it sets.
/// It is as tall as that range is wide for the same reason.
///
/// **The start is odd on purpose**, which is [`HALO_COLUMNS`]'s clause on the
/// other axis: a bar starting on an even row has its first pixel land on a
/// sample of its own and reads one tap, so no tap is rejected and the
/// measurement is a check wired to nothing. The test asserts that parity rather
/// than trusting this number to keep it.
///
/// **The far edge is not a second measurement.** The last row is even, so it
/// sits on the gather's grid and reads its own sample alone — the same shape as
/// [`HALO_COLUMNS`], whose last column does too. One edge is measured on each
/// axis, and see the test's header for what that leaves out.
const HALO_ROWS: core::ops::Range<u32> = 545..585;

/// The column the reconstruction is read down, in [`EXTENT`]'s pixels.
///
/// The middle of the frame, as [`HALO_LINE_Y`] is on the other axis. Where that
/// one is a choice about which of many equivalent rows to read, this one is
/// barely a choice at all: [`PLATE_ROWS`] and [`HALO_ROWS`] both span every
/// column, so every column of the frame carries the same falloff and the same
/// silhouette.
///
/// **On the gather's own grid** — see [`HALO_LINE_Y`], which is the same clause
/// about the same parity on the other axis. `offset.x` is zero down this
/// column, so every tap this measurement takes is displaced in `y` alone and
/// what it reports is `ssao_upsample.slang`'s `y` axis by itself.
const HALO_LINE_X: u32 = EXTENT.0 / 2;

/// The screen rows the occluder of the column-wise halo scene covers, as
/// `start..end`.
///
/// **[`PLATE_COLUMNS`] turned a quarter turn**, and the plate of one scene
/// only: [`the_reconstruction_does_not_halo_a_silhouette_down_a_column`] needs
/// an occluder whose edge runs the other way, and the upright plate the rest of
/// this file reads past cannot be it. Depth-image rows, for that constant's
/// reason.
///
/// Its far edge is the frame's centre row, as that range's is the frame's
/// centre column, and it covers as many rows as that one covers columns — which
/// is the same argument rather than a resemblance: the span is chosen against
/// the projected radius so the plate's own two edges never interact, and the
/// projected radius is the same count of pixels on both axes because the pixels
/// are square. Written as that span rather than as a second number for the same
/// length.
const PLATE_ROWS: core::ops::Range<u32> =
    EXTENT.1 / 2 - (PLATE_COLUMNS.end - PLATE_COLUMNS.start)..EXTENT.1 / 2;

/// The deepest the reconstruction may dip inside the foreground bar, in 8-bit
/// levels.
///
/// **Swept before it was fixed**, at [`EXTENT`] on 2026-09-02, on the two
/// drivers this machine has, and **once per axis**: [`assert_no_halo`] is read
/// by both halo tests, so a bound they share is one that had to be measured in
/// both scenes. Two anti-baselines, because the edit that haloes on one axis
/// and leaves the other exactly right is not the edit that haloes on both:
///
/// * `ssao_upsample.slang` with its depth ramp replaced by a constant one — a
///   plain bilinear upsample, and exactly the substitution
///   `crcbl_shaders::ssao`'s `the_reconstruction_weighs_a_tap_by_its_depth`
///   records nothing else in this workspace noticing;
/// * its `span` taking one lane's `offset` for both — the transposed index
///   [`the_reconstruction_does_not_halo_a_silhouette_down_a_column`] exists for,
///   which drops the second tap on the *other* axis and leaves this one
///   untouched. Run both ways round, and the two tests answer it as
///   complements: `offset.x` for both lanes reddens the column test alone, and
///   `offset.y` for both reddens the row test alone.
///
/// ```text
///                                       radv   lavapipe
/// across a row, the ramp made constant    45         44
/// across a row, span taking offset.y      89         89
/// across a row, as it ships                0          0
/// down a column, span taking offset.x     89         89
/// down a column, as it ships               0          0
/// ```
///
/// **Zero, exactly, and that is the shape of the thing.** A tap across this
/// silhouette is more than [`HALO_LIFT`]'s two and a half radii away, so its
/// share is not small but nil, and the reconstruction returns the bar's own
/// sample unchanged. The bound is four rather than nought so a channel rounding
/// its last level does not go red on arithmetic; the shallowest of the three
/// anti-baselines still has to lose nine tenths of its rim to pass.
///
/// **One sample deep, and the same on both axes.** Each transposition put its
/// whole dip in the bar's first sample and left every other sample of the line
/// at unoccluded, on radv and on lavapipe alike — the taps reach `nearest` and
/// `nearest + 1` and no further, so only the sample standing between the two
/// grids can see the other surface. Which is why each of the pair measures one
/// column and one row respectively, and why a larger `RESOLUTION_DIVISOR` would
/// widen both together.
const MAX_HALO: u8 = 4;

/// The least the bar must stand out from the wall behind it, in 8-bit levels.
///
/// Anti-vacuity, on [`MIN_SWING`]'s terms: a halo is one surface's occlusion
/// drawn onto another, so a wall as bright as the bar in front of it has nothing
/// to draw and would pass [`MAX_HALO`] however the taps were weighted.
///
/// **Swept in both halo scenes**, on 2026-09-02, on radv and on lavapipe alike
/// — the two drivers agreed to the level in each. Across a row the contrast is
/// 89, an unoccluded bar at 255 against wall at 166; down a column it is 97,
/// the same bar against wall at 158. The wall is the darker one there because a
/// silhouette running the other way is not the same shape to the horizon
/// search — `ssao.slang` sweeps a fixed table of slice directions, and it is
/// not isotropic. This sits well below the smaller of the two.
const MIN_HALO_CONTRAST: u8 = 60;

/// The one depth-image column the reconstruction's sliver stands in.
///
/// **Narrower than the occlusion grid and standing off it, which is the whole
/// of the scene.** `ssao.slang` runs one invocation per block of
/// `crcbl::shaders::ssao::RESOLUTION_DIVISOR` pixels on each axis and marches
/// its horizons from the one texel `full_res_pixel` maps that block to, so a
/// surface one column wide that misses every one of those texels has no sample
/// of its own anywhere in the gathered channel. The test asserts that placement
/// off the divisor rather than trusting this number to keep the parity it has.
///
/// **Past [`PLATE_COLUMNS`] and inside the plate's falloff**, so the wall the
/// sliver's nearer tap reads is darkly occluded rather than the unoccluded white
/// the sky beyond it gathers — see [`MIN_SLIVER_TAP_CONTRAST`], which is what
/// that darkness is for. Clear of the few columns at the plate's own silhouette
/// where the filters start rejecting taps, which is [`SILHOUETTE_SKIP`]'s
/// territory and a different measurement.
const SLIVER_COLUMN: u32 = 969;

/// How far either side of [`HALO_LINE_Y`] [`SLIVER_ROWS`] reaches.
///
/// Two rows would cover both parities. This is many times that, because the
/// equality is asserted per row and a band is what would name the row that
/// disagreed — and because it walks `ssao.slang`'s dither tile over and over, so
/// a phase of that tile which broke the reconstruction has nowhere in the band
/// to hide.
const SLIVER_ROW_REACH: u32 = 32;

/// The rows the sliver is read along, as `start..end` in [`EXTENT`]'s pixels.
///
/// **Both row parities, deliberately.** `ssao_upsample.slang` takes one tap per
/// axis where the two grids coincide and two where they do not, so an even row
/// of the sliver drives the two-tap path and an odd row the four-tap one. Every
/// tap of both is rejected in this scene — the extra pair lands on the same two
/// columns one row-block down — and a band over both parities is what says so
/// about both.
///
/// Centred on [`HALO_LINE_Y`], and a band rather than the one row the halo test
/// reads because both parities are wanted — **not** because the level varies
/// along it. It does not: the 2026-09-02 sweep found the whole band reading one
/// value on radv and on lavapipe alike, which is `ssao_blur.slang` having
/// flattened the dither tile by the time the reconstruction taps it, and this
/// scene has no other reason to change down a column. The assertion is against
/// the gathered channel read back from the same device rather than against a
/// level written here, so a constant band is a constant equality and not a
/// weaker one.
const SLIVER_ROWS: core::ops::Range<u32> =
    HALO_LINE_Y - SLIVER_ROW_REACH..HALO_LINE_Y + SLIVER_ROW_REACH;

/// The least the sliver's two taps must differ by, in 8-bit levels.
///
/// Anti-vacuity, on [`MIN_HALO_CONTRAST`]'s terms, and it is what makes the
/// equality this test asserts discriminating. The reconstruction has to answer
/// with the *nearest* tap's own level; a scene whose other tap carried the same
/// level would satisfy that whatever share the other tap was given, so the
/// measurement would pass on a reconstruction that had stopped rejecting
/// anything. Swept at [`OCCLUSION_EXTENT`] on 2026-09-02, on the two drivers
/// this machine has: across [`SLIVER_ROWS`] the two taps sit 86 levels apart at
/// their closest — occluded wall at 169 against the sky's unoccluded 255 — the
/// same on radv and on lavapipe, and this sits well under it.
const MIN_SLIVER_TAP_CONTRAST: u8 = 60;

/// The halo measurement, and the two assertions it is: what the bar reads
/// against what the wall behind it reads.
///
/// **One function because it is one measurement.** The pair of tests below
/// differ in the scene they build and the line they read it along — a bar
/// spanning every row, read across a row, and the same bar turned a quarter
/// turn, read down a column — and in nothing after that. A halo is the
/// background's occlusion arriving on the foreground, which is the bar's
/// brightest sample less its darkest whichever way the silhouette runs, and
/// [`MAX_HALO`] and [`MIN_HALO_CONTRAST`] are arguments about
/// `ssao_upsample.slang` rather than about an axis: a change to either has to
/// move both tests, so both read them from here.
///
/// `across` names what `span` counts — `"columns"` or `"rows"` — so the line
/// this prints and the message it fails with say which of the pair spoke.
///
/// **What it cannot see is which axis it was handed.** It is given two lines of
/// samples and knows nothing about where they came from, so a scene that read
/// the wrong line, or the same line twice, is not something this can catch —
/// that is the callers' territory, and each of them asserts its own placement.
fn assert_no_halo(
    run: &Run,
    across: &str,
    span: core::ops::Range<u32>,
    front: &[u8],
    behind: &[u8],
) {
    let (width, height) = EXTENT;
    let lit = *front.iter().max().expect("a non-empty bar");
    let dip = lit - *front.iter().min().expect("a non-empty bar");
    let background = *behind.iter().min().expect("a non-empty wall margin");
    let contrast = lit.saturating_sub(background);

    match run.pass("ssao-upsample") {
        Some(ns) => eprintln!(
            "{suite}: the ssao-upsample pass took {ns} ns at {width}×{height}; the foreground bar \
             across {across} {span:?} reads {lit} at its brightest and dips {dip} against a wall \
             at {background}",
            suite = crate::SUITE,
        ),
        None => eprintln!(
            "{suite}: this device has no timestamp query, so the ssao-upsample pass is untimed \
             here; the foreground bar across {across} {span:?} reads {lit} at its brightest and \
             dips {dip} against a wall at {background}",
            suite = crate::SUITE,
        ),
    }

    // Anti-vacuity, on [`MIN_SWING`]'s terms: a halo is the difference between
    // two surfaces, so a scene whose wall is as bright as its bar has nothing to
    // draw one out of and would pass the assertion below however the taps were
    // weighted.
    assert!(
        contrast >= MIN_HALO_CONTRAST,
        "the bar reads {lit} and the wall behind it {background}, a contrast of {contrast} — under \
         the {MIN_HALO_CONTRAST} levels this measurement needs to have anything to say. The wall \
         beside the bar is not occluded enough to halo with: move the bar further inside the \
         plate's falloff, or the plate closer to the wall."
    );
    assert!(
        dip <= MAX_HALO,
        "the reconstruction haloes: the foreground bar dips {dip} levels below its own {lit} \
         inside {across} {span:?}, where {MAX_HALO} is the bound, against a wall reading \
         {background}. The bar is a flat surface with nothing within {RADIUS} of it, so every \
         pixel of it is unoccluded and the dip is the wall's occlusion arriving through \
         `ssao_upsample.slang` — its depth weight has stopped rejecting a tap across the \
         silhouette. The bar's first {across} are {edge:?}.",
        edge = &front[..MESSAGE_SAMPLES.min(front.len())],
    );
}

/// **The reconstruction must not draw the wall's occlusion around what stands
/// in front of it.**
///
/// `ssao_upsample.slang` reads a channel gathered at [`OCCLUSION_EXTENT`] and
/// writes one at [`EXTENT`], so a full-resolution pixel beside a silhouette has
/// half-resolution neighbours on the *other* surface. Weighting those by
/// distance alone — a plain bilinear upsample — averages the background's
/// occlusion into the foreground's rim, which is a bright or dark fringe along
/// every silhouette in the frame.
///
/// # Why this check lives here and not beside the shader
///
/// `crcbl_shaders::ssao`'s `the_reconstruction_weighs_a_tap_by_its_depth` guards
/// the same property by looking for two expressions in the shader's source, and
/// its own doc comment says why it has to: with the depth weight replaced by a
/// constant, `crcbl`'s `render_e2e` still reported 31 of 32 passing with the same
/// one golden over tolerance, and lantern's golden still matched. The goldens
/// render at fixture sizes where the half-resolution grid is a few samples
/// across a silhouette, so the rim sits under every tolerance they carry — and
/// the frame it is visible in is the 1920×1080 one no golden runs at. **This
/// suite is that frame**, so the behaviour can be measured rather than grepped
/// for.
///
/// # The scene, and why it needs a third depth
///
/// A halo needs a background that is *occluded* and a foreground the filters
/// must not mix it into, and one lifted surface cannot be both: an occluder
/// inside [`RADIUS`] is what darkens the wall, and a surface inside the filters'
/// depth tolerance is one they are right to blend across. So the plate at
/// [`PLATE_LIFT`] casts the occlusion — the same plate
/// [`the_blurred_occlusion_falloff_does_not_terrace`] reads past — and a second
/// bar at [`HALO_LIFT`] stands in the darkest part of that falloff, far enough
/// forward that both filters' ramps are at zero across its edge.
///
/// The bar is a flat surface with nothing within [`RADIUS`] of it, so every
/// pixel of it is unoccluded and the honest reconstruction is one constant. What
/// is measured is therefore the **dip**: how far the darkest pixel inside the
/// bar falls below its brightest, which is the wall arriving through the
/// reconstruction and nothing else.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_reconstruction_does_not_halo_a_silhouette() {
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
    let bar = lifted_depth(projection, HALO_LIFT);
    let texels = depth_image(|x, _| {
        if PLATE_COLUMNS.contains(&x) {
            plate
        } else if HALO_COLUMNS.contains(&x) {
            bar
        } else {
            wall
        }
    });
    let run = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Reconstructed,
    );

    // The wall immediately left of the bar, and the bar itself — both at
    // [`EXTENT`], which is what the reconstruction wrote.
    let behind: Vec<u8> = (HALO_COLUMNS.start - HALO_MARGIN..HALO_COLUMNS.start)
        .map(|column| run.at(column, HALO_LINE_Y))
        .collect();
    let front: Vec<u8> = HALO_COLUMNS
        .map(|column| run.at(column, HALO_LINE_Y))
        .collect();
    assert_no_halo(&run, "columns", HALO_COLUMNS, &front, &behind);

    headless.finish();
}

/// **The same halo, down a column: a silhouette whose edge runs the other way
/// must not be blended across either.**
///
/// [`the_reconstruction_does_not_halo_a_silhouette`]'s scene turned a quarter
/// turn. The occluder is [`PLATE_ROWS`] and the foreground is [`HALO_ROWS`],
/// both spanning every column where that test's two span every row, and the
/// reconstruction is read down [`HALO_LINE_X`] instead of along
/// [`HALO_LINE_Y`]. The three depths, the chain, and both assertions are that
/// test's — see [`assert_no_halo`], which is the measurement both of them are.
///
/// # Why the other axis is a measurement and not a symmetry
///
/// `ssao_upsample.slang` runs its two axes independently: `span` is
/// `min(offset, int2(1, 1))` and the shares are `blend.x` and `blend.y`, one
/// factor per axis. So a transposed index, a `.x` where a `.y` was meant, or an
/// extent taken for the wrong axis is a defect that lands on one axis and
/// leaves the other exactly right. The sibling reads a row across a silhouette
/// that runs down the frame, so every tap it takes is displaced in `x`: it is
/// green on a reconstruction whose `y` axis blends straight across a
/// silhouette. This is the run that is not.
///
/// # One axis at a time
///
/// Both read lines sit on the gather's own grid — see [`HALO_LINE_X`] and
/// [`HALO_LINE_Y`] — so each test holds the axis it is not measuring at a
/// single tap and the two together are one measurement run once per axis.
///
/// # What it does not see
///
/// **One edge, one row of it.** [`HALO_ROWS`]'s far edge lands on the gather's
/// grid and reads its own sample alone, so what is measured is the leading
/// edge, exactly as the sibling measures the leading column of its bar. And the
/// halo is one row deep at the divisor that ships: the taps reach `nearest` and
/// `nearest + 1` and no further, so only the bar's first row can see a sample
/// from the wall — a larger `RESOLUTION_DIVISOR` would widen it, and the
/// 2026-09-02 sweep in [`MAX_HALO`] is what says that is where the anti-baseline
/// puts its dip on this axis too.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_reconstruction_does_not_halo_a_silhouette_down_a_column() {
    let headless = Headless::open_at_format(EXTENT, None, Features::TIMESTAMP_QUERY);
    let (width, height) = EXTENT;
    let size = (width as f32, height as f32);
    let projection = Projection::Perspective {
        fov_y: FOV_Y,
        near: NEAR,
    }
    .matrix(size.0 / size.1);

    // The placement the measurement rests on, asserted rather than assumed —
    // the sliver test's `assert_ne!` on the same arithmetic, for the same
    // reason. A bar whose first row sat on the gather's grid would read one tap
    // and read it from its own surface, so nothing would be rejected and this
    // test would be green on a reconstruction with no depth weight at all; a
    // read column off that grid would put an `x` tap in the answer and stop the
    // pair being one axis each.
    let divisor = crcbl::shaders::ssao::RESOLUTION_DIVISOR;
    assert_ne!(
        HALO_ROWS.start % divisor,
        0,
        "the bar's first row {row} sits on the gather's grid, so `ssao_upsample.slang` reads one \
         tap and reads it from the bar's own sample. No tap is rejected there and the halo this \
         measures cannot arise however the taps are weighted. Move {row} off a multiple of \
         {divisor}.",
        row = HALO_ROWS.start,
    );
    assert_eq!(
        HALO_LINE_X % divisor,
        0,
        "the column {HALO_LINE_X} the bar is read down is off the gather's grid, so every tap \
         below is displaced in `x` as well as in `y` and a green run says nothing about the `y` \
         axis on its own. Move it onto a multiple of {divisor}."
    );

    let wall = depth_of(projection, -WALL_Z);
    let plate = lifted_depth(projection, PLATE_LIFT);
    let bar = lifted_depth(projection, HALO_LIFT);
    let texels = depth_image(|_, y| {
        if PLATE_ROWS.contains(&y) {
            plate
        } else if HALO_ROWS.contains(&y) {
            bar
        } else {
            wall
        }
    });
    let run = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Reconstructed,
    );

    // The wall immediately above the bar, and the bar itself — both at
    // [`EXTENT`], which is what the reconstruction wrote.
    let behind: Vec<u8> = (HALO_ROWS.start - HALO_MARGIN..HALO_ROWS.start)
        .map(|row| run.at(HALO_LINE_X, row))
        .collect();
    let front: Vec<u8> = HALO_ROWS.map(|row| run.at(HALO_LINE_X, row)).collect();
    assert_no_halo(&run, "rows", HALO_ROWS, &front, &behind);

    headless.finish();
}

/// **A surface thinner than the occlusion grid still gets an answer, and the
/// answer is the nearest sample there is.**
///
/// `ssao_upsample.slang`'s `NEAREST_TAP_FLOOR` is the share its nearest tap
/// keeps however far that tap's surface turns out to be, and the pixel it exists
/// for is the one this test builds: a foreground surface one column wide,
/// standing off the gather's grid, whose every neighbouring sample is on another
/// surface. Both of the shader's rejections then fire at once — the depth ramp
/// reaches zero for a tap the tolerance puts on another surface, and the far
/// plane takes no share at all — so without the floor the divisor is zero and
/// the pixel divides nothing by nothing.
///
/// # Why the assertion is an equality and not a tolerance
///
/// With every tap's `share` at zero, `max(share, NEAREST_TAP_FLOOR)` leaves the
/// nearest one holding the whole sum: `total` is that sample's own level times
/// the floor and `weight` is the floor, so the quotient is the sample itself.
/// The floor is a negative power of two, which makes both the multiply and the
/// divide exact; `INTENSITY_DEFAULT` takes the branch that returns the
/// visibility rather than raising it; and an `R8Unorm` level survives the round
/// trip through a float. So the reconstruction must write back the **same byte**
/// the gathered channel holds at that sample — which is what
/// [`Chain::Gathered`] is read for here, at [`OCCLUSION_EXTENT`], from a second
/// run of the same scene through the same passes.
///
/// # What this can and cannot see
///
/// [`MIN_SLIVER_TAP_CONTRAST`] is what makes the equality worth asserting: the
/// sliver's other tap is the sky, which gathers unoccluded, and its nearest is
/// occluded wall — so a reconstruction that stopped rejecting the far tap would
/// land tens of levels away and this goes red.
///
/// **The nearest tap's own rejection is not observable from the output**, and
/// this test does not pretend otherwise. That tap is the sole survivor either
/// way, so `total / weight` is its level whether its share is the floor or the
/// geometric weight it would have had — the two differ in `weight` alone and
/// `weight` cancels. What that share being zero decides is whether the
/// *divisor* is zero, and the only way to see that is to take the floor out of
/// the shader: done on 2026-09-02, this test fails and its siblings do not.
/// Everything asserted below about that tap is therefore asserted against the
/// depth image the scene was built from rather than against the frame.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_reconstruction_answers_a_sliver_with_its_nearest_sample() {
    let headless = Headless::open_at_format(EXTENT, None, Features::TIMESTAMP_QUERY);
    let (width, height) = EXTENT;
    let size = (width as f32, height as f32);
    let projection = Projection::Perspective {
        fov_y: FOV_Y,
        near: NEAR,
    }
    .matrix(size.0 / size.1);

    // The falloff scene with the frame's right-hand side taken away: the plate
    // darkens the wall, the sliver stands one column wide in that darkness at
    // [`HALO_LIFT`]'s distance in front of it, and everything past the sliver is
    // the far plane — the sliver is the last surface in the frame, which is the
    // shortest way to spell "the tap on its far side has no surface at all".
    // What the reconstruction actually needs is only that one texel, and that is
    // what is asserted below; `ssao_blur.slang` leaves early at a far centre, so
    // the sample built on it reaches the reconstruction as unoccluded exactly.
    let wall = depth_of(projection, -WALL_Z);
    let plate = lifted_depth(projection, PLATE_LIFT);
    let sliver = lifted_depth(projection, HALO_LIFT);
    let texels = depth_image(|x, _| match x {
        x if PLATE_COLUMNS.contains(&x) => plate,
        x if x == SLIVER_COLUMN => sliver,
        x if x > SLIVER_COLUMN => crcbl::shaders::ssao::DEPTH_FAR,
        _ => wall,
    });

    // Where `ssao_upsample.slang` puts the sliver's taps: the sample the pixel
    // sits after, how far past it the pixel is, and the full-resolution texel
    // each of the two samples was gathered from. The shader's own arithmetic —
    // `pixel / RESOLUTION_DIVISOR`, and `full_res_pixel` back the other way.
    let divisor = crcbl::shaders::ssao::RESOLUTION_DIVISOR;
    let nearest = SLIVER_COLUMN / divisor;
    let offset = SLIVER_COLUMN % divisor;
    let nearest_texel = nearest * divisor;
    let along_texel = nearest_texel + divisor;

    // The placement, asserted rather than assumed. A sliver on one of the
    // gather's own texels is sampled by the gather, takes one tap, and takes it
    // from its own surface — which is a pixel the floor has nothing to do with,
    // and a scene this whole test would still be green on.
    assert_ne!(
        offset, 0,
        "the sliver at column {SLIVER_COLUMN} sits on the gather's own grid, so \
         `ssao_upsample.slang` reads one tap and reads it from the sliver's own sample. Nothing \
         is rejected there and the nearest-tap floor is never reached. Move {SLIVER_COLUMN} off a \
         multiple of {divisor}."
    );

    // The two surfaces the taps land on, read out of the image the scene was
    // built from. This is what says the taps are rejected: the nearer one is the
    // wall, which [`HALO_LIFT`] puts past both filters' depth tolerance from the
    // sliver, and the further one is the far plane, which takes no share at all.
    let depth_texel = |x: u32, y: u32| {
        let at = ((y * EXTENT.0 + x) * 4) as usize;
        f32::from_le_bytes(
            texels[at..at + 4]
                .try_into()
                .expect("four bytes of depth per texel"),
        )
    };
    for row in SLIVER_ROWS {
        assert_eq!(
            depth_texel(nearest_texel, row),
            wall,
            "the sliver's nearest tap at texel ({nearest_texel}, {row}) was gathered from \
             something other than the wall, so what rejects it is not the depth the scene was \
             built to reject it by"
        );
        assert_eq!(
            depth_texel(along_texel, row),
            crcbl::shaders::ssao::DEPTH_FAR,
            "the sliver's other tap at texel ({along_texel}, {row}) was gathered from a surface \
             rather than the far plane, so `ssao_upsample.slang`'s `depth <= DEPTH_FAR` is not \
             what rejects it and this scene is not the all-rejected one"
        );
        assert_eq!(
            depth_texel(SLIVER_COLUMN, row),
            sliver,
            "the sliver is not at column {SLIVER_COLUMN} on row {row}, so the pixel the \
             reconstruction is read at is not on the thin surface this test is about"
        );
    }

    // The same scene through the same passes, twice: once to the reconstruction
    // at [`EXTENT`] and once stopping at the blur, whose output is the image the
    // reconstruction taps.
    let reconstructed = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Reconstructed,
    );
    let gathered = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Gathered,
    );

    let mut contrast = u8::MAX;
    let mut written = Vec::new();
    let mut mismatched = Vec::new();
    for row in SLIVER_ROWS {
        let block = row / divisor;
        let near = gathered.at(nearest, block);
        let along = gathered.at(nearest + 1, block);
        contrast = contrast.min(near.abs_diff(along));
        let level = reconstructed.at(SLIVER_COLUMN, row);
        written.push(level);
        if level != near {
            mismatched.push((row, level, near, along));
        }
    }
    let rows = written.len();
    let darkest = *written.iter().min().expect("a non-empty band of rows");
    let lightest = *written.iter().max().expect("a non-empty band of rows");

    match reconstructed.pass("ssao-upsample") {
        Some(ns) => eprintln!(
            "{suite}: the ssao-upsample pass took {ns} ns at {width}×{height}; the sliver's \
             {rows} rows reconstruct to {darkest}..={lightest}, off gathered taps at least \
             {contrast} levels apart",
            suite = crate::SUITE,
        ),
        None => eprintln!(
            "{suite}: this device has no timestamp query, so the ssao-upsample pass is untimed \
             here; the sliver's {rows} rows reconstruct to {darkest}..={lightest}, off gathered \
             taps at least {contrast} levels apart",
            suite = crate::SUITE,
        ),
    }

    assert!(
        contrast >= MIN_SLIVER_TAP_CONTRAST,
        "the sliver's two taps are only {contrast} levels apart at their closest, under the \
         {MIN_SLIVER_TAP_CONTRAST} this measurement needs: the equality below asks for the \
         nearest tap's level, and a run whose other tap carries the same level satisfies it \
         however that tap was weighted. The wall at texel {nearest_texel} is not occluded enough \
         against the sky at {along_texel} — move {SLIVER_COLUMN} back into the plate's falloff."
    );
    assert!(
        mismatched.is_empty(),
        "the reconstruction did not answer the sliver with its nearest gathered sample: \
         {shown:?}, as `(row, written, nearest sample, other tap)`, of {count} rows in \
         {SLIVER_ROWS:?}. Every tap of this pixel is rejected — the nearest is wall past the \
         filters' depth tolerance and the other is the far plane — so \
         `ssao_upsample.slang`'s `NEAREST_TAP_FLOOR` is the whole divisor and \
         `total / weight` is that one sample exactly. A reading pulled towards the other tap is \
         a rejection that stopped rejecting; a reading that is neither is the divisor no longer \
         being the floor.",
        count = mismatched.len(),
        shown = &mismatched[..MESSAGE_SAMPLES.min(mismatched.len())],
    );

    headless.finish();
}
