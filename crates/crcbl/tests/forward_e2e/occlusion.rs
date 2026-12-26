//! The occlusion chain's own gradients, read back where each pass writes them.
//!
//! # Why a picture cannot show it
//!
//! `tests/render_e2e.rs` renders at 256×192, which is the whole reason this
//! suite's siblings exist: a golden at that size cannot resolve a gradient's
//! *shape*. The banding was reported off a real display at 1080p, where an
//! occluder drew concentric terraces instead of a falloff, and every golden in
//! the tree was green while it did.
//!
//! # The scene is arithmetic, not geometry
//!
//! Nothing is rasterised here. The depth prepass's image is filled from the
//! host with a handful of constants — a wall at [`WALL_Z`] and surfaces lifted
//! in front of it, [`PLATE_LIFT`] for the occluder the two gradients are read
//! past and [`HALO_LIFT`] for the foreground the reconstruction is read across —
//! so the input to `ssao.slang` is exact and the only thing that can move the
//! output is the shader. A rendered box would put its own silhouette aliasing
//! into the measurement.
//!
//! The passes are built here rather than driven through `ForwardRenderer`
//! because `crcbl_render::ssao::Ssao` is private to that crate, and because a
//! frame would bring the whole lighting stack into a question that is about
//! three full-screen draws. The pipelines and both bind-group layouts are
//! `crates/crcbl-render/src/ssao.rs`'s, copied field for field.
//!
//! # The pair runs small, and so does the measurement
//!
//! `ssao.slang` and `ssao_blur.slang` render into [`OCCLUSION_EXTENT`] — each
//! axis of the scene's own extent divided by
//! `crcbl_shaders::ssao::RESOLUTION_DIVISOR` — while the depth image they read
//! stays at [`EXTENT`], because that is the pair that ships: the gather maps its
//! pixel to a full-resolution texel through `full_res_pixel` and marches there.
//! So the two gradients below are measured in the pixels the gather actually
//! runs one horizon march per, and every constant naming a position in them is
//! in that grid rather than in the scene's.
//!
//! **The two gradient tests stop at the blur, and that is deliberate.** They
//! exist to find terracing in the gather's own dither ladder, and
//! `ssao_upsample.slang` is a bilateral filter that smooths exactly that — a
//! measurement taken through it would be a measurement of the smoothing.
//! [`the_reconstruction_does_not_halo_a_silhouette`] is where that pass is run,
//! at [`EXTENT`], and what it asks about is the reconstruction rather than the
//! march.
//!
//! # What "terraced" is, as a number
//!
//! Along a row crossing the plate's edge the blurred occlusion rises from its
//! darkest value back to unoccluded over about [`SLICE_STEPS_HINT`] steps of the
//! march. With every pixel starting its march at the same fraction of a step,
//! a horizon can only sit at that many distances, so the row is a staircase:
//! long runs of one 8-bit level separated by large jumps. The measure is
//! therefore the **longest run of a single level** inside the gradient, and
//! `ssao.slang`'s `STEP_OFFSETS` is what breaks it.
//!
//! # The other axis, and why it needs a different scene
//!
//! That is the *radial* artefact — how far along a slice a horizon may sit. The
//! **tangential** one is about how many slice *planes* there are, and the wall
//! and plate above cannot show it: the plate spans every row, so the blurred
//! occlusion at a pixel depends on its column alone. `ssao_blur.slang`'s window
//! is `-1..=2` on each axis, which covers each of the sixteen tile phases
//! exactly once, so a column through that scene is constant by construction and
//! a measurement along it would be a check wired to nothing.
//!
//! [`the_tangential_occlusion_line_does_not_step`] therefore tilts the occluder.
//! Its plate is a half-plane whose edge runs along [`EDGE_STEP`], and the line it
//! reads runs **parallel to that edge** — so every sample sits at exactly the
//! same perpendicular distance from the occluder and the continuous answer along
//! it is one constant. The predicate is on integers and the line steps by whole
//! pixels, so neither the scene nor the sampling rounds anything: every level of
//! variation the line carries is the pass's.
//!
//! What varies is the pairing between a blur tap's tile phase and its distance
//! from the edge. A step along the edge moves both `x & 3` and `y & 3`, so it
//! re-pairs all sixteen phases with sixteen different distances and the blur's
//! sum moves. **How far it moves is what the slice count buys**: with two slices
//! a tile spans eight plane orientations and with four it spans twelve —
//! `ssao.slang`'s `SLICE_COUNT_MAX` counts them — and the fewer orientations the
//! neighbourhood holds, the more of the answer rides on which ones this
//! particular pixel drew.

mod bent_direction;
mod harness;
mod knobs;
mod reconstruction;

use crate::harness::Headless;
use crcbl::hal::Features;
use crcbl::math::{Mat4, Vec4};
use crcbl::render::Projection;
use harness::{
    BENT_OPEN_COLUMN, Chain, EXTENT, FOV_Y, HALO_LINE_Y, Knobs, LINE_Y, MESSAGE_SAMPLES, MIN_SWING,
    NEAR, OCCLUSION_EXTENT, PLATE_COLUMNS, PLATE_LIFT, RADIUS, SILHOUETTE_SKIP, UNOCCLUDED, WALL_Z,
    WINDOW, depth_image, depth_of, lifted_depth, plateaus, run_passes,
};

/// `ssao.slang`'s `SLICE_STEPS`, for the failure message's arithmetic.
///
/// Not read by the shader — the shader owns its own copy — and not asserted
/// against it either: this is only how many terraces a reader should expect the
/// baseline to have, and the assertion below is on the runs themselves.
const SLICE_STEPS_HINT: u32 = 4;

/// The column [`the_bent_direction_leans_out_of_the_occluded_band`] reads the
/// leaning direction at, in [`EXTENT`]'s pixels.
///
/// Just past [`PLATE_COLUMNS`]' right edge and clear of the silhouette both
/// filters disturb — [`SILHOUETTE_SKIP`] counts that disturbance in the
/// gather's pixels and this is the same distance in the frame's. The plate is
/// then the whole `-x` half of this pixel's neighbourhood, which is what makes
/// the sign of the answer a fact about the scene rather than about a threshold.
///
/// [`the_bent_direction_leans_out_of_the_occluded_band`]: fn@the_bent_direction_leans_out_of_the_occluded_band
const BENT_LEANING_COLUMN: u32 =
    PLATE_COLUMNS.end + SILHOUETTE_SKIP * crcbl::shaders::ssao::RESOLUTION_DIVISOR;

/// How far off `+Z` an unoccluded pixel's bent direction may lean on `x`.
///
/// **Measured, and the failure it is placed against is a real one.** On radv
/// 2026-09-02 the open column read `0.0039` — one `Rgba8Unorm` step, which is
/// the encoded zero and nothing else — while the sum-of-bisectors accumulation
/// `ssao.slang`'s `occlusion_at` rejects read `-0.294` there. This sits between
/// them with room on both sides.
const MAX_OPEN_LEAN: f32 = 0.02;

/// How far towards `+x` the bent direction must lean at
/// [`BENT_LEANING_COLUMN`].
///
/// **Measured, and deliberately well under what that column reads**: on radv
/// 2026-09-02 it read `0.318`. What the test is about is that the direction
/// leans at all and leans the right way, so a bound near the measurement would
/// be a test that goes red on the next legitimate change to the sweep's
/// weighting.
const MIN_OCCLUDED_LEAN: f32 = 0.05;

/// The longest run of one 8-bit level the window may hold.
///
/// **Swept before it was fixed**, at [`OCCLUSION_EXTENT`] on 2026-09-02, over
/// [`WINDOW`] columns past [`SILHOUETTE_SKIP`], on the two drivers this machine
/// has:
///
/// ```text
///                                        radv   lavapipe
/// every STEP_OFFSETS entry forced to 1     12         12
/// STEP_OFFSETS as `ssao.slang` ships it     4          4
/// ```
///
/// So this sits between them with room on both sides: the dithered march has to
/// grow its worst run by three quarters to go red, and the coherent one has to
/// halve its best to pass. The remaining runs are the blur's footprint — four of
/// the pair's own pixels — which is the width one level can survive however well
/// the march is dithered.
///
/// **The whole table moved when the pair was halved**, and towards each other:
/// at [`EXTENT`] on 2026-08-30 the same two configurations measured 16 and 5 on
/// radv, 13 and 4 on lavapipe, over an eighty-column window. A terrace is a
/// number of pixels of *the pass*, and there are half as many of them across
/// the same falloff — so a bound carried over from that sweep would have passed
/// on both configurations and checked nothing.
const MAX_RUN: usize = 7;

/// The occluder's tilt, as the whole-pixel step that runs **along** its edge.
///
/// Three across and two down. Not the frame's own diagonal, and that is the
/// whole of the choice: a 45 degree edge is exactly the one a slice turned an
/// eighth of a turn runs parallel to, so measuring the eighth turn against it
/// would say more about the alignment than about the turn. Reduced modulo a half
/// turn this direction is in neither the eight orientations `ssao.slang`'s table
/// gives at two slices nor the twelve it gives at four, so neither count gets to
/// sweep straight along the edge.
///
/// **Whole pixels is what keeps the line exact.** A step of `(3, 2)` leaves
/// [`across_edge`] unchanged by construction, so every sample sits at the same
/// perpendicular distance from the same straight edge with nothing rounded and
/// nothing interpolated — see this module's header.
///
/// **Unmoved by the halving, and every clause above is why.** This is a
/// *direction*, and the two grids differ by a uniform scale on both axes: three
/// across and two down in the gather's pixels is six across and four down in the
/// depth image's, which is the same direction and therefore the same angle
/// against the same slice table. The invariance of [`across_edge`] is a property
/// of the ratio and holds on either grid for the same reason. And the tile is
/// indexed by the pass's own pixel, so a step of `(3, 2)` still walks
/// `x & 3` and `y & 3` on the same four-step cycle — the line runs through the
/// same four of the sixteen dither phases it ran through before the pair was
/// halved, in the same cyclic order and entered at a different one of them. What
/// did move is [`DIAGONAL_OFFSET`], because that is a distance and not a
/// direction.
const EDGE_STEP: (i64, i64) = (3, 2);

/// How far the tangential line sits from that edge, in [`across_edge`]'s units.
///
/// **In the edge's own units and not in pixels**, because that is what makes it
/// exact: the perpendicular distance is this over the length of [`EDGE_STEP`],
/// and a constant written in pixels would have to be turned back into something
/// the depth predicate could compare against.
///
/// **In the gather's grid**, which is where the line is read and therefore where
/// [`across_edge`] is evaluated for it — the same edge measured in the depth
/// image's pixels is `crcbl_shaders::ssao::RESOLUTION_DIVISOR` times this. It
/// halved with the pair on 2026-09-02, which keeps the line at the same place on
/// screen and therefore at the same place in the falloff.
///
/// It puts the line well inside the falloff — the test asserts the projected
/// radius at [`WALL_Z`] covers it — and clear of the few columns at the
/// silhouette where `ssao_blur.slang` starts rejecting taps, which is
/// [`SILHOUETTE_SKIP`]'s territory and a different measurement.
const DIAGONAL_OFFSET: i64 = 76;

/// The tangential line's first pixel, `(x, y)`.
///
/// In [`OCCLUSION_EXTENT`]'s pixels, on the wall side of the edge, and far
/// enough from every border that [`DIAGONAL_LENGTH`] steps of [`EDGE_STEP`] stay
/// inside that extent. The test asserts its distance is [`DIAGONAL_OFFSET`]'s
/// rather than this being two numbers that agree today.
const DIAGONAL_FROM: (u32, u32) = (37, 50);

/// Samples taken along the tangential line, one per step of [`EDGE_STEP`].
///
/// The tile phase this walks repeats every four steps, so this is sixty cycles
/// of it — enough that the largest step between neighbours is the tile's worst
/// rather than whichever phase the line happened to start on.
///
/// **Halved with the pair**, because it is a count of the gather's pixels and
/// the line has to stay inside [`OCCLUSION_EXTENT`]: from [`DIAGONAL_FROM`] this
/// ends at `(754, 528)`, within three columns of where the line ended before the
/// halving once that pixel is taken back to the depth image's grid — the same
/// span of the frame, sampled every second pixel of it.
const DIAGONAL_LENGTH: u32 = 240;

/// The difference between two neighbouring samples that counts as a sharp edge,
/// in 8-bit levels.
///
/// Two, because one is what an `R8Unorm` channel does on its own: the true
/// answer along the line is not quite a constant — the view direction turns
/// across a 1080p frame, so the integral's geometry does change — and a
/// slowly-varying quantity in eight bits rolls over by one level wherever it
/// crosses a boundary. A step of two is not the quantiser.
const SHARP_EDGE: u8 = 2;

/// Sharp edges the tangential line may hold at the **sparse** counts — one
/// blur pass over the lower slice count.
///
/// Named for the configuration and not for what ships, because since 2026-09-03
/// they are no longer the same thing: [`MAX_SHIPPED_SHARP_EDGES`] is the bound
/// on what ships. This one is kept because it is the reading the anti-baseline
/// below was placed against, and because it is what the shipping counts have to
/// improve *on* for the second blur and the eighth turn to mean anything.
///
/// **Swept before it was fixed**, at [`OCCLUSION_EXTENT`] over
/// [`DIAGONAL_LENGTH`] samples on 2026-09-02, on the two drivers this machine
/// has. The anti-baseline is a `SLICE_DIRECTIONS` whose sixteen entries are all
/// the same vector — one plane orientation across the whole tile instead of
/// eight — which is the shortage this measurement is about:
///
/// ```text
///                                          radv   lavapipe
/// every SLICE_DIRECTIONS entry the same     118        113
/// the sparse counts                          37         38
/// ```
///
/// So this sits between them on a log scale, with room on both sides: the sparse
/// pair has to step two thirds more often to go red, and a table down to one
/// orientation has to lose two fifths of its edges to pass.
///
/// **The sparse count is thirty-seven and not the one it was** before the pair
/// was halved, and the reason is the scene rather than the slices: the blur's
/// footprint spans twice as much of the frame now, so each of the sixteen tile
/// phases is paired with a wider spread of distances from the edge and the sum
/// moves further between neighbours. The gap to the anti-baseline is what this
/// bound is placed inside, and that gap survived — three times rather than a
/// hundred, and still on a log scale.
const MAX_SPARSE_SHARP_EDGES: usize = 64;

/// Sharp edges the tangential line may hold at the counts that **ship**.
///
/// The defaults moved on 2026-09-03 — `r_ssao_slices` to four and
/// `r_ssao_blur_passes` to two — so the configuration this bounds is the one
/// [`MAX_SPARSE_SHARP_EDGES`]' gap was opened against, and it needs a bound of
/// its own or the suite would carry no absolute claim about what a player
/// actually gets.
///
/// **Swept on both local drivers on 2026-09-03**, same extent and sample count:
///
/// ```text
///                          radv   lavapipe
/// the shipping counts         0          2
/// the sparse counts          37         38
/// two blurs, low slices       8          9
/// ```
///
/// Eight, which is four times the worse of the two readings. The headroom is
/// deliberate and it is not slack: **CI also runs WARP and SwiftShader, and
/// neither has ever drawn this configuration** — nor have D3D12 and Metal, for
/// which there is no hardware here at all. The two software adapters are the
/// risk, and lavapipe is the evidence about their kind: it steps twice where
/// radv does not step at all, so a bound pinned to radv's zero would be a bound
/// pinned to the machine that happens to be under it.
///
/// It still catches what it is for. A return to the sparse counts reads 37, a
/// table collapsed to one orientation reads about 118, and a shader change that
/// undid the second blur's averaging reads 8 or 9 — all of them red. What it
/// deliberately does *not* do is separate the shipping pair from that last one;
/// the assertion comparing the shipping counts against the low slice count at
/// the same two blurs is what does that, and it is driver-relative rather than
/// absolute.
const MAX_SHIPPED_SHARP_EDGES: usize = 8;

/// The projected radius at the wall, in pixels — `occlusion_at`'s `reach`.
///
/// The same arithmetic the shader does, on the host: project the two ends of a
/// world-space radius and measure the gap in pixels.
fn reach_in_pixels(projection: Mat4, size: (f32, f32)) -> f32 {
    let centre = Vec4::new(0.0, 0.0, -WALL_Z, 1.0);
    let offset = Vec4::new(RADIUS, 0.0, -WALL_Z, 1.0);
    let near = projection * centre;
    let far = projection * offset;
    (far.x / far.w - near.x / near.w).abs() * 0.5 * size.0
}

/// The longest run of one value in `values`, as `(length, value)`.
fn longest_run(values: &[u8]) -> (usize, u8) {
    let mut best = (0, 0);
    let mut run = (0usize, 0u8);
    for &value in values {
        run = if value == run.1 {
            (run.0 + 1, value)
        } else {
            (1, value)
        };
        if run.0 > best.0 {
            best = run;
        }
    }
    best
}

/// The tilted occluder: the half-plane on the far side of an edge running along
/// [`EDGE_STEP`].
///
/// A predicate on two integers, so the edge is exact in the same sense the
/// upright plate's is — and it is a predicate on **depth-image** pixels, which
/// is what [`depth_image`] hands it.
fn occluded_diagonal(x: u32, y: u32) -> bool {
    across_edge(x, y) >= 0
}

/// How far `(x, y)` is from the tilted occluder's edge, in the edge's own units.
///
/// `EDGE_STEP.1 * x - EDGE_STEP.0 * y`, which is zero on the edge, positive
/// inside the occluder and — this is the property the whole measurement rests on
/// — **exactly unchanged by a step of [`EDGE_STEP`]**, since that step adds
/// `EDGE_STEP.1 * EDGE_STEP.0` and subtracts the same product. Divided by the
/// length of [`EDGE_STEP`] it is the perpendicular distance in pixels; the test
/// never needs that division except to check the line lies inside the falloff.
///
/// **It is linear, so it answers in the units of whichever grid it is given.**
/// A pixel of the gather stands for the depth texel
/// `crcbl_shaders::ssao::RESOLUTION_DIVISOR` times further out, so its distance
/// from the same edge is that many times smaller: the scene predicate above
/// calls this with depth-image pixels and [`DIAGONAL_OFFSET`] is stated in the
/// gather's. One edge, two grids, and an exact integer relation between them.
fn across_edge(x: u32, y: u32) -> i64 {
    EDGE_STEP.1 * i64::from(x) - EDGE_STEP.0 * i64::from(y)
}

/// The tangential measure: how many neighbouring pairs of `line` differ by more
/// than one level, and the largest difference any pair has.
///
/// Where [`longest_run`] is the radial one. A line whose true answer is a smooth
/// ramp has no runs worth counting and no pair worth calling a cliff — what a
/// slice count too small to cover the directions leaves is a step between one
/// tile phase and the next, and the claim about the higher slice count is in
/// exactly those terms: that it removes **every sharp edge**.
///
/// **The count is the number that carries the signal**, and the maximum is
/// reported beside it. An 8-bit channel holding a slowly-varying quantity steps
/// by one level wherever the quantiser rolls over, so one level is not an edge;
/// two is. See [`SHARP_EDGE`].
fn sharp_edges(line: &[u8]) -> (usize, u8) {
    let steps = line.windows(2).map(|pair| pair[0].abs_diff(pair[1]));
    steps.fold((0, 0), |(count, worst), step| {
        (count + usize::from(step >= SHARP_EDGE), worst.max(step))
    })
}

/// One configuration of the two switches, and what the tangential line measured
/// under it.
///
/// A type rather than a tuple because the sweep looks its entries up by the pair
/// of counts and then reads two statistics off them, and `.2` against `.3` is
/// exactly the pair a reader would mix up.
struct Measured {
    slices: u8,
    blurs: u32,
    /// The line's samples, kept for the failure message.
    line: Vec<u8>,
    /// Neighbouring pairs differing by [`SHARP_EDGE`] or more — see
    /// [`sharp_edges`].
    sharp: usize,
    /// The largest difference any neighbouring pair had.
    worst: u8,
}

/// The slice and blur counts a frame nobody has touched the console on runs at.
///
/// **Read off the console's own cells rather than restated here.** A second copy
/// of "what ships" goes stale the day a default moves — which is what happened
/// to `r_ssao_slices` and `r_ssao_blur_passes` on 2026-09-03, and this file went
/// on calling the counts it had been written against the shipping ones. Reading
/// them is also what makes a *revert* of either default red in this suite rather
/// than silent.
///
/// The route is `crcbl_render`'s console table because `crcbl_render::ssao` is
/// private to that crate — the same reason this file rebuilds the passes rather
/// than reaching for `Ssao`. It is the list a player types against, so a default
/// read here is the value they would see with no config file loaded, and
/// `crcbl_render`'s own `console_table` test is what keeps the names in it.
fn shipped_counts() -> (u8, u32) {
    let table = crcbl::render::console_table();
    let default_of = |name: &str| {
        let var = table
            .vars()
            .iter()
            .find(|var| var.name() == name)
            .unwrap_or_else(|| panic!("`crcbl_render::console_table` lists `{name}`"));
        match var.default() {
            crcbl::console::Value::Int(count) => *count,
            other => panic!("`{name}` defaults to {other:?}, which is not a count"),
        }
    };
    (
        u8::try_from(default_of("r_ssao_slices")).expect("a slice count of a few"),
        u32::try_from(default_of("r_ssao_blur_passes")).expect("a blur count of a few"),
    )
}

/// **The blurred occlusion falls off smoothly, and a march that started every
/// pixel at the same fraction of a step made it a staircase.**
///
/// A wall with a plate in front of it, both written into the prepass image as
/// exact depths, through the shipping `ssao` and `ssao-blur` pipelines at 1080p.
/// The row through the plate's edge is read back and the longest run of one
/// 8-bit level inside the falloff is measured: the baseline shape is runs of a
/// step's width, which `ssao.slang`'s `STEP_OFFSETS` breaks into runs a blur
/// footprint wide.
///
/// **At the counts that ship**, which is the point of it: this is the radial
/// artefact and the slice count is not what fixes it. The tangential test below
/// is where the higher slice count is measured.
///
/// The failure message carries the whole plateau list, because the number that
/// went red says the window terraced and only the list says *how*.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_blurred_occlusion_falloff_does_not_terrace() {
    let headless = Headless::open_at_format(EXTENT, None, Features::TIMESTAMP_QUERY);
    let (width, height) = EXTENT;
    let size = (width as f32, height as f32);
    let projection = Projection::Perspective {
        fov_y: FOV_Y,
        near: NEAR,
    }
    .matrix(size.0 / size.1);

    // The falloff cannot be longer than the radius it is measured within, so a
    // scene whose radius no longer covers the window is one where the window
    // runs off the end into flat unoccluded wall. The assertion on the window's
    // own last column catches that too; this catches it with the scene named.
    //
    // **Two numbers for one radius, in the two grids this chain has.** `reach`
    // is `occlusion_at`'s own — the projected radius in depth-image pixels,
    // which is what the march steps in — and `covered` is the same length in
    // the gather's pixels, which is what the window is counted in. See
    // [`OCCLUSION_EXTENT`].
    let reach = reach_in_pixels(projection, size);
    let covered = reach / crcbl::shaders::ssao::RESOLUTION_DIVISOR as f32;
    let needed = f32::from(u16::try_from(SILHOUETTE_SKIP + WINDOW).expect("a window under a row"));
    assert!(
        covered >= needed,
        "the scene projects a {RADIUS} radius to {covered:.1} of the gather's pixels at a wall \
         {WALL_Z} away, and the window past the silhouette is {needed} columns wide — so it \
         cannot fit inside the falloff. Move the wall closer, widen the field of view, or shorten \
         the window."
    );

    let wall = depth_of(projection, -WALL_Z);
    let plate = lifted_depth(projection, PLATE_LIFT);
    let texels = depth_image(|x, _| {
        if PLATE_COLUMNS.contains(&x) {
            plate
        } else {
            wall
        }
    });
    let run = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Gathered,
    );

    // The plate's edge in the gather's own pixels: `full_res_pixel` run
    // backwards, rounded **up** so this is the first pixel of the pass whose
    // texel is off the plate rather than the last one still on it.
    let edge = PLATE_COLUMNS
        .end
        .div_ceil(crcbl::shaders::ssao::RESOLUTION_DIVISOR);
    let start = edge + SILHOUETTE_SKIP;
    let row: Vec<u8> = (0..WINDOW)
        .map(|column| run.at(start + column, LINE_Y))
        .collect();
    let window = row.as_slice();
    let (run_length, level) = longest_run(window);
    let low = *window.iter().min().expect("a non-empty window");
    let high = *window.iter().max().expect("a non-empty window");
    let shape = plateaus(window);

    match run.pass("ssao") {
        Some(ns) => eprintln!(
            "{suite}: the ssao pass took {ns} ns over a {width}×{height} scene gathered at \
             {gather}×{rows}; the falloff's longest run is {run_length} columns at level {level} \
             over {low}..={high}",
            suite = crate::SUITE,
            gather = OCCLUSION_EXTENT.0,
            rows = OCCLUSION_EXTENT.1,
        ),
        None => eprintln!(
            "{suite}: this device has no timestamp query, so the ssao pass is untimed here; the \
             falloff's longest run is {run_length} columns at level {level} over {low}..={high}",
            suite = crate::SUITE,
        ),
    }

    assert!(
        high < UNOCCLUDED,
        "the {WINDOW}-column window past the plate's edge reaches {UNOCCLUDED:#04x}, so the \
         falloff ended before the window did and the run below is measured over flat unoccluded \
         wall. The window is {shape}. Move the window or the wall — the projected radius is \
         {covered:.1} of the gather's pixels."
    );
    assert!(
        high - low >= MIN_SWING,
        "the window spans {low}..={high}, a swing of {}, and this measurement needs at least \
         {MIN_SWING} levels of gradient to have anything to say about its shape. The window is \
         {shape}.",
        high - low
    );
    assert!(
        run_length < MAX_RUN,
        "the blurred occlusion terraces: {run_length} consecutive columns at level {level} inside \
         the {WINDOW}-column falloff past the plate's edge, where {MAX_RUN} is the bound. The \
         whole window is {shape}.\n\
         \x20 What this measured against: `ssao.slang` with every `STEP_OFFSETS` entry forced to \
         one — the march that starts every pixel at the same fraction of a step — gave a longest \
         run of 12 columns on radv and on lavapipe alike, against 4 with the table in place. A \
         step of the march is {step:.1} depth-image pixels ({reach:.1}-pixel reach over \
         {SLICE_STEPS_HINT} steps), which is {covered_step:.1} of the gather's own — so a run of \
         several columns is the horizon landing on {SLICE_STEPS_HINT} distances with nothing \
         dithering them across the blur's footprint.",
        step = reach / SLICE_STEPS_HINT as f32,
        covered_step = covered / SLICE_STEPS_HINT as f32,
    );

    headless.finish();
}

/// **A line parallel to a tilted occluder's edge should be one constant, and
/// the slice count is what decides how far it is from one.**
///
/// The scene is [`the_blurred_occlusion_falloff_does_not_terrace`]'s two depths
/// with the plate tilted to the diagonal — see this module's header on why the
/// upright plate cannot show this and why the diagonal costs no rounding. Every
/// sample on the line sits at the same perpendicular distance from the edge, so
/// the continuous answer is flat and every level of variation is the pass's own
/// tile showing through the blur.
///
/// # What is asserted, and what is only reported
///
/// Two things, and both are about the shipping configuration being *no worse
/// than it is*: the line's largest step between neighbours, and its
/// peak-to-peak. Neither is a claim that the shipping counts are affordable —
/// that is a tier's decision (`docs/backlog/rendering-ao-test-gaps.md`) — so
/// the four configurations are timed and printed rather than compared for
/// speed.
///
/// The third assertion is the one that matters most: **the counts that ship
/// must measure flatter than the shader's floor slice count at the same blur
/// count.** A change that made the extra planes stop contributing — an eighth
/// turn that landed back on the quarter turn, a count the shader clamped away —
/// leaves every other check here green.
///
/// Which counts those are is read from `crcbl_render`'s console table by
/// [`shipped_counts`] and not named here, so a default reverted in
/// `crcbl_render::ssao` is a red run in this suite: the row it would then select
/// is the one the third assertion compares against.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_tangential_occlusion_line_does_not_step() {
    let headless = Headless::open_at_format(EXTENT, None, Features::TIMESTAMP_QUERY);
    let (width, height) = EXTENT;
    let size = (width as f32, height as f32);
    let projection = Projection::Perspective {
        fov_y: FOV_Y,
        near: NEAR,
    }
    .matrix(size.0 / size.1);

    // In the gather's pixels, which is the grid the line is read in and the grid
    // [`DIAGONAL_OFFSET`] is stated in — see [`OCCLUSION_EXTENT`] and the note
    // beside the falloff test's own reach.
    let reach = reach_in_pixels(projection, size) / crcbl::shaders::ssao::RESOLUTION_DIVISOR as f32;
    // The line's perpendicular distance from the edge, which is the one place
    // this test leaves the edge's own integer units. It has to sit inside the
    // falloff, which is as deep as the projected radius and no deeper — named
    // here rather than left to the assertions below, which would go red on flat
    // unoccluded wall for a reason that is not theirs.
    let edge_length = ((EDGE_STEP.0 * EDGE_STEP.0 + EDGE_STEP.1 * EDGE_STEP.1) as f64).sqrt();
    let lift = DIAGONAL_OFFSET as f64 / edge_length;
    assert!(
        f64::from(reach) > lift,
        "the scene projects a {RADIUS} radius to {reach:.1} of the gather's pixels and the line \
         sits {lift:.1} of them from the edge — outside the falloff, where the occlusion is flat because there is \
         none rather than because the pass is smooth"
    );
    assert_eq!(
        across_edge(DIAGONAL_FROM.0, DIAGONAL_FROM.1),
        -DIAGONAL_OFFSET,
        "the line's first pixel does not sit `DIAGONAL_OFFSET` from the edge, so the distance the \
         guard above checked is not the distance the samples were taken at"
    );

    let wall = depth_of(projection, -WALL_Z);
    let plate = lifted_depth(projection, PLATE_LIFT);
    let texels = depth_image(|x, y| if occluded_diagonal(x, y) { plate } else { wall });

    // **Warm up, and throw the answer away.** Whichever configuration runs first
    // in a process pays for both pipelines' creation, which on a software
    // rasteriser is the shader's own compilation and is an order of magnitude
    // more than the draw — measured on lavapipe 2026-08-31, the first `ssao`
    // reading of a process was 17 ms against 12 ms for the same work later in
    // the same process. Nothing is asserted on the timings, but a printed number
    // that is mostly a compiler is a number someone will quote.
    let _ = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Gathered,
    );

    // Every combination of the two switches, so the two purchases can be priced
    // apart — see `crcbl_render::ssao`'s header on why they are two variables.
    // The counts are the shader's own constants rather than literals, so a
    // sweep that stopped covering the range would be a compile error.
    let low = crcbl::shaders::ssao::SLICE_COUNT_DEFAULT;
    let high = crcbl::shaders::ssao::SLICE_COUNT_MAX;
    let mut lines = Vec::new();
    for (slices, blurs) in [(low, 1u32), (high, 1), (low, 2), (high, 2)] {
        let run = run_passes(
            &headless,
            projection,
            &texels,
            Knobs {
                slices,
                blurs,
                ..Knobs::SPARSE
            },
            Chain::Gathered,
        );
        let line: Vec<u8> = (0..DIAGONAL_LENGTH)
            .map(|step| {
                let along = u32::try_from(EDGE_STEP.0).expect("a step of a few pixels") * step;
                let down = u32::try_from(EDGE_STEP.1).expect("a step of a few pixels") * step;
                run.at(DIAGONAL_FROM.0 + along, DIAGONAL_FROM.1 + down)
            })
            .collect();
        let (sharp, worst) = sharp_edges(&line);
        let low = *line.iter().min().expect("a non-empty line");
        let high = *line.iter().max().expect("a non-empty line");
        let march = run.pass("ssao");
        let blur = run.pass("ssao-blur");
        let second = run.pass("ssao-blur-2");
        eprintln!(
            "{suite}: {slices} slices, {blurs} blur: the tangential line has {sharp} sharp edges \
             in {DIAGONAL_LENGTH} samples, worst step {worst}, over {low}..={high}; ssao \
             {march:?} ns, ssao-blur {blur:?} ns, ssao-blur-2 {second:?} ns",
            suite = crate::SUITE,
        );
        lines.push(Measured {
            slices,
            blurs,
            line,
            sharp,
            worst,
        });
    }

    let at = |slices: u8, blurs: u32| {
        lines
            .iter()
            .find(|measured| measured.slices == slices && measured.blurs == blurs)
            .unwrap_or_else(|| panic!("{slices} slices and {blurs} blur(s) was measured"))
    };
    // Named for their counts rather than for what ships: the defaults moved off
    // the sparse pair on 2026-09-03, so `sparse` is a configuration a player no
    // longer gets and `shipped` is the one they do.
    let sparse = at(low, 1);
    // **What ships is asked of the console rather than written here**, so a
    // default reverted in `crcbl_render::ssao` lands in this test as a row that
    // is not the one the claim is about, rather than as nothing at all.
    let (ships_slices, ships_blurs) = shipped_counts();
    assert_ne!(
        ships_slices, low,
        "`r_ssao_slices` defaults to the shader's floor slice count, so the row this test \
         calls what ships is the row it calls `blurred_twice`, and the rung's own assertion \
         below would compare a measurement with itself. Either the default was reverted, or \
         the rung the sweep in `docs/rendering.md` was taken for no longer describes \
         what a player gets."
    );
    assert!(
        lines
            .iter()
            .any(|measured| (measured.slices, measured.blurs) == (ships_slices, ships_blurs)),
        "the console ships {ships_slices} slices and {ships_blurs} blur pass(es), which is \
         not one of the configurations swept here — so nothing measured above is what a \
         player gets and `MAX_SHIPPED_SHARP_EDGES` bounds a configuration nobody runs"
    );
    let shipped = at(ships_slices, ships_blurs);
    // The shipping blur count over the floor slice count, which is what isolates
    // the eighth turn: comparing the shipping counts against the sparse pair
    // would let the second blur alone answer for it.
    let blurred_twice = at(low, ships_blurs);

    // Anti-vacuity, on `MIN_SWING`'s terms: a line lying outside the falloff, or
    // on a scene whose plate occludes nothing, is flat for a reason that has
    // nothing to do with the pass and would pass every assertion below.
    let level = sparse.line[0];
    assert!(
        level < UNOCCLUDED && level > 0,
        "the tangential line reads {level} at its first sample, which is neither occluded nor \
         lit — the line is outside the falloff or the plate is not in front of the wall, and a \
         flatness measured there says nothing about the pass"
    );

    assert!(
        sparse.sharp <= MAX_SPARSE_SHARP_EDGES,
        "the tangential line has {} sharp edges in {DIAGONAL_LENGTH} samples at the sparse \
         counts, where {MAX_SPARSE_SHARP_EDGES} is the bound and its worst step is {} levels. \
         The line is a straight run at a fixed distance from a straight edge, so what is \
         stepping is `ssao.slang`'s tile coming through `ssao_blur.slang` rather than anything \
         in the scene. Its first samples are {first:?}.",
        sparse.sharp,
        sparse.worst,
        first = &sparse.line[..MESSAGE_SAMPLES.min(sparse.line.len())],
    );
    assert!(
        shipped.sharp <= MAX_SHIPPED_SHARP_EDGES,
        "the tangential line has {} sharp edges in {DIAGONAL_LENGTH} samples at the counts that \
         ship, where {MAX_SHIPPED_SHARP_EDGES} is the bound and its worst step is {} levels. \
         This is the absolute claim about what a player gets, and the two drivers here read 0 \
         and 2 — so a reading near the bound on some other adapter is worth understanding \
         rather than raising the bound for. Its first samples are {first:?}.",
        shipped.sharp,
        shipped.worst,
        first = &shipped.line[..MESSAGE_SAMPLES.min(shipped.line.len())],
    );
    assert!(
        shipped.sharp < blurred_twice.sharp,
        "the eighth turn bought nothing: {high} slices left {} sharp edges against {low} slices' \
         {}, at the same two blur passes. Either `ssao.slang`'s eighth turn landed back on a \
         direction the quarter turn already gave, or the count never reached the shader — and \
         every other check here is green either way. This is the one assertion about the rung \
         itself.",
        shipped.sharp,
        blurred_twice.sharp,
    );

    headless.finish();
}

/// **The bent direction leans out of the occluded band**, rather than being a
/// constant the pass could have written without looking at the depth.
///
/// The second half of GTAO: the same horizon sweep that measures how much of
/// the room is hidden also reports which way what is left of it lies, and
/// `mesh.slang` samples its ambient irradiance along that direction. What makes
/// it worth having is that it *moves* — a surface beside an occluder is lit
/// from away from the occluder — and a direction that never moves lights every
/// frame exactly as the shading normal already did.
///
/// # The scene and what the right answer is
///
/// [`the_blurred_occlusion_falloff_does_not_terrace`]'s wall and plate, read
/// through the whole chain at [`EXTENT`]. The wall is a plane of constant view
/// depth, so its view-space normal is exactly `+Z` everywhere — and the block's
/// `inv_view` is the identity here, so the direction comes back in that frame.
///
/// * **Far from the plate the wall is unoccluded**, and an unoccluded pixel's
///   two horizons clamp to the plane of the surface. Their bisector is the
///   surface's own tilt inside each slice, which is the normal — so the
///   direction there is `+Z` and its `x` is nothing.
/// * **Just past the plate's right edge the wall is occluded from the left**,
///   because that is where the plate is. The visible arc is the half that is
///   not the plate, so its bisector leans towards `+x`.
///
/// The measure is therefore `x` at the two places, and the assertion is that the
/// occluded one leans and the open one does not. A constant direction — the
/// sabotage this test exists for — gives the same `x` at both.
///
/// [`the_blurred_occlusion_falloff_does_not_terrace`]: fn@the_blurred_occlusion_falloff_does_not_terrace
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_bent_direction_leans_out_of_the_occluded_band() {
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
    let run = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Reconstructed,
    );

    let leaning = run.bent_at(BENT_LEANING_COLUMN, HALO_LINE_Y);
    let open = run.bent_at(BENT_OPEN_COLUMN, HALO_LINE_Y);
    eprintln!(
        "{suite}: the bent direction is {leaning:?} at column {BENT_LEANING_COLUMN}, which is \
         just past the plate's edge, and {open:?} at column {BENT_OPEN_COLUMN}, which is clear \
         of it",
        suite = crate::SUITE,
    );

    assert!(
        open[0].abs() <= MAX_OPEN_LEAN,
        "the open wall's bent direction leans {} on x, over the {MAX_OPEN_LEAN} an unoccluded \
         plane of constant depth is allowed: nothing occludes column \
         {BENT_OPEN_COLUMN}, so its bisector is the surface's own normal and that normal is \
         `+Z`. The whole direction read {open:?}.",
        open[0],
    );
    assert!(
        leaning[0] >= MIN_OCCLUDED_LEAN,
        "the occluded wall's bent direction leans only {} on x, under the {MIN_OCCLUDED_LEAN} \
         this measurement needs. Column {BENT_LEANING_COLUMN} sits just past the right edge of a \
         plate covering {PLATE_COLUMNS:?}, so the half of its hemisphere towards `-x` is the \
         plate and the bisector of what is left has to lean the other way. The whole direction \
         read {leaning:?}, against {open:?} on open wall.",
        leaning[0],
    );

    headless.finish();
}
