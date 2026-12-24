//! Antialiasing resolve scene, held to its golden, cross-path parity,
//! and supersampled reference.

use crcbl::screenshot::{OffscreenSetup, Scene};
use crcbl_golden::Image;
use crcbl_render::{Antialiasing, RenderEffects};

use super::{
    EXTENT, Offscreen, SUITE, channel_order, draw_scene_and_match_its_golden,
    draw_scene_on_every_geometry_path, scene_referred,
};

/// The anti-vacuity floor for [`Scene::Aa`].
///
/// The frame is two flat levels and the edge between them, so most of this count
/// is the resolve's own output — the blended pixels along the silhouette, of
/// which there are hundreds. Well below what the frame this was blessed from
/// measures, which the harness prints, so a differently-tuned filter does not
/// walk into it; well above the handful a frame of two flat levels and a hard
/// edge would show.
const MIN_COLORS_AA: usize = 48;

/// The level at or below which a pixel of [`Scene::Aa`] is background.
///
/// The frame's dark level is the cleared background lifted by [`aa_sun`]'s trace
/// of ambient, which measures a little over thirty-four of two hundred and
/// fifty-five on every adapter this was checked on. A few counts above that, so
/// a rasteriser that lands a count either side of it is still counted as
/// background.
const AA_DARK_CEILING: f32 = 42.0;

/// The level at or above which a pixel of [`Scene::Aa`] is the slab's face.
///
/// The face is one flat value under a light square on to it — see [`aa_sun`] —
/// and measures from about two hundred and five at its corners to two hundred and
/// twenty-eight at its middle, the spread being the tonemap's response to the
/// distance falloff across the face. A few counts below the lower end.
const AA_BRIGHT_FLOOR: f32 = 197.0;

/// How many pixels of [`Scene::Aa`] must lie strictly between its two levels.
///
/// **Measured, not chosen.** The fixture drawn at [`EXTENT`] puts 532 pixels
/// between [`AA_DARK_CEILING`] and [`AA_BRIGHT_FLOOR`] on three adapters —
/// discrete radv, integrated radv and llvmpipe — and puts **zero** there with
/// the resolve switched off, which is what
/// [`the_resolve_is_what_puts_the_soft_pixels_there`] asserts rather than
/// assumes. This is a little under half of the measured count, which leaves room
/// for a filter tuned differently without leaving room for one that does nothing.
///
/// It is a count and not a ratio because the silhouette's length in pixels is a
/// function of [`EXTENT`], and both golden tests below draw at that extent.
const AA_MIN_SOFT_PIXELS: usize = 256;

/// How much [`Scene::Aa`]'s mean level may move when the resolve is added, out of
/// 255.
///
/// **The other half of the claim, and the half that says the filter is a filter.**
/// A pass that lightened or darkened the whole frame would put plenty of pixels
/// between the two levels and pass the count above; so would one that blurred the
/// entire image rather than its edges. A redistribution along an edge moves the
/// mean by almost nothing — the measured pair differ by 0.24 — where either of
/// those moves it by a great deal.
const AA_MEAN_TOLERANCE: f32 = 2.0;

/// How many pixels of [`Scene::Aa`] lie strictly between its two levels.
///
/// Luma rather than a single channel because the frame is grey: the slab is
/// untinted and the sun is the demo scene's, so a channel taken alone measures
/// the same edge through a colour term that has nothing to do with it.
fn soft_pixels(image: &Image) -> usize {
    let mut soft = 0;
    for y in 0..image.height() {
        for x in 0..image.width() {
            let pixel = image.pixel(x, y).expect("inside the frame");
            let luma = 0.299 * f32::from(pixel[0])
                + 0.587 * f32::from(pixel[1])
                + 0.114 * f32::from(pixel[2]);
            if luma > AA_DARK_CEILING && luma < AA_BRIGHT_FLOOR {
                soft += 1;
            }
        }
    }
    soft
}

/// The mean luma of a frame, out of 255.
fn mean_luma(image: &Image) -> f32 {
    let mut total = 0.0f32;
    for y in 0..image.height() {
        for x in 0..image.width() {
            let pixel = image.pixel(x, y).expect("inside the frame");
            total += 0.299 * f32::from(pixel[0])
                + 0.587 * f32::from(pixel[1])
                + 0.114 * f32::from(pixel[2]);
        }
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a frame of a few tens of thousands of pixels"
    )]
    let count = (image.width() * image.height()) as f32;
    total / count
}

/// [`Scene::Aa`]'s claim, as far as one frame can carry it: **the silhouette is
/// not a staircase.**
///
/// The frame is one slab, lit square on, against the cleared background — two
/// flat levels and one diagonal edge between them. A rasterised edge with no
/// resolve over it is a hard boundary: every pixel is one level or the other, and
/// this count is zero. Every pixel this finds is one the resolve wrote.
///
/// **The golden alone could not make even this much of the claim.** A resolve
/// that returned its input untouched draws a slab with a clean edge, which is
/// what a slab looks like, and it would be blessed without comment.
/// [`the_resolve_is_what_puts_the_soft_pixels_there`] is the other half: it draws
/// this same scene without the pass and shows the count going to nothing.
fn the_silhouette_is_not_a_staircase(image: &Image) {
    let soft = soft_pixels(image);
    let mean = mean_luma(image);
    eprintln!("crcbl render e2e: aa — {soft} soft pixel(s), mean luma {mean:.2}");
    assert!(
        soft >= AA_MIN_SOFT_PIXELS,
        "{soft} pixel(s) of this frame lie between {AA_DARK_CEILING} and \
         {AA_BRIGHT_FLOOR}, which is under the {AA_MIN_SOFT_PIXELS} an edge this long \
         is resolved into — the pass ran and changed nothing, or it did not run"
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_aa_scene_resolves_its_silhouette_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::Aa,
        "aa",
        EXTENT,
        MIN_COLORS_AA,
        the_silhouette_is_not_a_staircase,
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_aa_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path(
        Scene::Aa,
        "aa",
        MIN_COLORS_AA,
        the_silhouette_is_not_a_staircase,
    );
}

/// **The soft pixels along the silhouette are the resolve's, and nothing else in
/// the frame put them there.**
///
/// The claim no golden can make and no single frame can make either. Every other
/// fixture here is about a *value* somewhere in the picture, and a value is a
/// thing one frame can be asked about. An antialiased edge is not: a frame whose
/// filter did nothing has a clean hard silhouette in it, and a clean hard
/// silhouette is what a slab looks like. So this draws
/// [`Scene::Aa`]'s scene twice through
/// [`aa_forward`](crcbl::screenshot::aa_forward) — once with the default stack
/// and once with **both** resolve bits taken out of it, the same geometry,
/// camera, sun and extent — and compares the two. Whichever tier the default
/// carries is the one measured, which is what keeps this test about the slot
/// rather than about one filter.
///
/// Two assertions, and they fail on opposite mistakes:
///
/// * The count of pixels between the two levels must **rise**, and the control's
///   must be a small fraction of it. A pass that copied its input leaves the two
///   equal.
/// * The mean level must **not move** by more than [`AA_MEAN_TOLERANCE`]. A pass
///   that brightened, darkened or blurred the whole frame would satisfy the
///   first assertion handsomely and fail this one, which is the difference
///   between an edge filter and a filter.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_resolve_is_what_puts_the_soft_pixels_there() {
    crcbl_core::log::init_logging();

    let frame = |effects| {
        let setup =
            OffscreenSetup::open_forward(EXTENT.0, EXTENT.1, move |device, queue, format| {
                crcbl::screenshot::aa_forward(device, queue, format, effects).map(scene_referred)
            })
            .unwrap_or_else(|why| panic!("a GPU backend opens for the aa scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let resolved = frame(RenderEffects::DEFAULT_STACK);
    // **Both bits of the slot, not one.** The resolve is in `DEFAULT_STACK`, so
    // a control that cleared only the tier the default does not carry is the
    // resolved frame again under another name — and this test would compare a
    // frame with itself and pass on any pair of numbers at all. That is exactly
    // what it did when the default's tier moved.
    let control = frame(RenderEffects::DEFAULT_STACK.difference(Antialiasing::SLOT));

    let (soft, plain) = (soft_pixels(&resolved), soft_pixels(&control));
    let (mean, plain_mean) = (mean_luma(&resolved), mean_luma(&control));
    eprintln!(
        "crcbl render e2e: aa — {soft} soft pixel(s) resolved against {plain} plain, \
         mean {mean:.2} against {plain_mean:.2}"
    );
    assert!(
        soft >= AA_MIN_SOFT_PIXELS,
        "the resolved frame has {soft} pixel(s) between the two levels, under the \
         {AA_MIN_SOFT_PIXELS} an edge this long is resolved into"
    );
    assert!(
        plain * 4 < soft,
        "the frame drawn without the resolve has {plain} pixel(s) between the two levels \
         against the resolved frame's {soft} — the effect's off-switch is not switching \
         anything off, so neither frame is evidence about the other"
    );
    assert!(
        (mean - plain_mean).abs() <= AA_MEAN_TOLERANCE,
        "the resolve moved the frame's mean level from {plain_mean:.2} to {mean:.2}, past \
         the {AA_MEAN_TOLERANCE} an edge filter may move it — this pass is doing something \
         to the whole image rather than to its edges"
    );
}

/// How many times finer than [`EXTENT`] the supersampled reference is drawn.
///
/// Four is sixteen samples per pixel, which is what the industry's own filter
/// comparisons hold a morphological pass against; a coarser reference would
/// leave its own staircase in the truth, and a finer one costs a frame nobody
/// needs.
const AA_REFERENCE_SCALE: u32 = 4;

/// How far the resolved silhouette may still sit from the supersampled one, as
/// a share of the unresolved silhouette's distance.
///
/// **Measured, not chosen.** Over [`silhouette_band`], the unresolved frame's
/// mean luma error against the reference is the staircase's whole height and
/// counts as one. CMAA2 with its shares on the right side of the boundary
/// measures 0.745 on radv; a pass that copies its input measures exactly one;
/// and the wrong-side blend `cmaa2_shapes.slang` carried until 2026-09-07
/// measured 1.65 — further from the truth than no resolve at all, because it
/// darkens a fully covered pixel at every step. Nine tenths rejects both of the
/// last two with room for a rasteriser that draws the staircase a little
/// differently, and leaves none for a filter that is not moving the edge.
const AA_MAX_RESIDUAL_SHARE: f32 = 0.9;

/// Rec. 601 luma of one pixel, out of 255 — [`soft_pixels`]' formula, shared.
fn pixel_luma(pixel: [u8; 4]) -> f32 {
    0.299 * f32::from(pixel[0]) + 0.587 * f32::from(pixel[1]) + 0.114 * f32::from(pixel[2])
}

/// A frame's luma plane, row-major.
fn luma_plane(image: &Image) -> Vec<f32> {
    let mut plane = Vec::with_capacity((image.width() * image.height()) as usize);
    for y in 0..image.height() {
        for x in 0..image.width() {
            plane.push(pixel_luma(image.pixel(x, y).expect("inside the frame")));
        }
    }
    plane
}

/// A frame drawn `scale` times finer than [`EXTENT`], box-filtered down to it.
///
/// Every reference pixel is the mean of a `scale × scale` block, which is the
/// coverage an ideal edge filter reconstructs; nothing finer than a box is
/// wanted, because the question is where the edge is and not how the slab is
/// shaded.
fn box_downsampled_luma(image: &Image, scale: u32) -> Vec<f32> {
    assert_eq!(
        (image.width(), image.height()),
        (EXTENT.0 * scale, EXTENT.1 * scale),
        "the reference is drawn at exactly {scale}× the fixture's extent"
    );
    let block = (scale * scale) as f32;
    let mut plane = Vec::with_capacity((EXTENT.0 * EXTENT.1) as usize);
    for y in 0..EXTENT.1 {
        for x in 0..EXTENT.0 {
            let mut total = 0.0;
            for dy in 0..scale {
                for dx in 0..scale {
                    let pixel = image
                        .pixel(x * scale + dx, y * scale + dy)
                        .expect("inside the reference");
                    total += pixel_luma(pixel);
                }
            }
            plane.push(total / block);
        }
    }
    plane
}

/// The pixels the silhouette is judged over: every pixel the reference puts
/// between [`AA_DARK_CEILING`] and [`AA_BRIGHT_FLOOR`], and the eight around
/// each of them.
///
/// **The ring is the half that catches a blend on the wrong side.** A filter
/// that hands each share to the pixel across the boundary from the one it
/// belonged to leaves the truth's soft pixels roughly as unresolved does and
/// spends its blend on the fully covered pixel beside them — which is outside
/// the soft set, so a band of the soft pixels alone scored that filter *better*
/// than the right one. One pixel of ring is where every share a morphological
/// pass can place lands, and it is fixed by the reference rather than by either
/// frame, so neither frame can move the goalposts.
fn silhouette_band(reference: &[f32]) -> Vec<usize> {
    let width = EXTENT.0 as usize;
    let height = EXTENT.1 as usize;
    let mut inside = vec![false; width * height];
    for (index, &truth) in reference.iter().enumerate() {
        if truth > AA_DARK_CEILING && truth < AA_BRIGHT_FLOOR {
            let (x, y) = (index % width, index / width);
            for ny in y.saturating_sub(1)..(y + 2).min(height) {
                for nx in x.saturating_sub(1)..(x + 2).min(width) {
                    inside[ny * width + nx] = true;
                }
            }
        }
    }
    inside
        .into_iter()
        .enumerate()
        .filter_map(|(index, hit)| hit.then_some(index))
        .collect()
}

/// Mean absolute luma difference between a frame and the reference over
/// `band`.
fn band_error(frame: &[f32], reference: &[f32], band: &[usize]) -> f32 {
    let total: f32 = band
        .iter()
        .map(|&index| (frame[index] - reference[index]).abs())
        .sum();
    total / band.len().max(1) as f32
}

/// **The resolve brings the silhouette closer to a supersampled one, not merely
/// somewhere else.**
///
/// [`the_resolve_is_what_puts_the_soft_pixels_there`] counts the pixels a filter
/// touched, and a count cannot tell a filter that blends the right pixel toward
/// the right neighbour from one that blends the wrong pixel toward the wrong
/// one: both touch the same silhouette pixels, and on 2026-09-06 both put 532 of
/// them between the two levels. The second is what `cmaa2_shapes.slang` did
/// until 2026-09-07 — each share handed to the pixel across the boundary from
/// the one it belonged to — and every golden re-blessed under it carried a
/// staircase with one darkened corner per step. This is the assertion that
/// would have gone red.
///
/// The truth is the same scene drawn [`AA_REFERENCE_SCALE`] times finer with no
/// resolve at all and box-filtered down: the coverage an ideal edge filter
/// reconstructs, and the yardstick the field measures morphological filters
/// against. Over [`silhouette_band`] — the truth's soft pixels and one pixel
/// around them — the unresolved frame's error is the staircase's full height
/// and the resolved frame's must be under [`AA_MAX_RESIDUAL_SHARE`] of it. A
/// pass that does nothing scores one; the wrong-side blend scored 1.65; only a
/// filter that moves the edge the right way scores well under.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_resolve_moves_the_silhouette_toward_a_supersampled_reference() {
    crcbl_core::log::init_logging();

    let frame = |effects, extent: (u32, u32)| {
        let setup =
            OffscreenSetup::open_forward(extent.0, extent.1, move |device, queue, format| {
                crcbl::screenshot::aa_forward(device, queue, format, effects).map(scene_referred)
            })
            .unwrap_or_else(|why| panic!("a GPU backend opens for the aa scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        let format = setup.format();
        let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
        setup.finish();
        Image::from_readback(width, height, &pixels, channel_order(format))
            .expect("the readback is exactly one image")
    };

    let unresolved = RenderEffects::DEFAULT_STACK.difference(Antialiasing::SLOT);
    let reference_image = frame(
        unresolved,
        (EXTENT.0 * AA_REFERENCE_SCALE, EXTENT.1 * AA_REFERENCE_SCALE),
    );
    let resolved_image = frame(RenderEffects::DEFAULT_STACK, EXTENT);
    let control_image = frame(unresolved, EXTENT);
    // The three frames, written out on request: what the next investigation
    // of this filter starts from rather than re-deriving.
    if let Ok(dir) = std::env::var("CRCBL_AA_DUMP") {
        for (name, image) in [
            ("reference", &reference_image),
            ("resolved", &resolved_image),
            ("control", &control_image),
        ] {
            image
                .save_png(format!("{dir}/aa-{name}.png"))
                .unwrap_or_else(|why| panic!("CRCBL_AA_DUMP={dir} takes aa-{name}.png: {why}"));
        }
    }
    let reference = box_downsampled_luma(&reference_image, AA_REFERENCE_SCALE);
    let resolved = luma_plane(&resolved_image);
    let control = luma_plane(&control_image);

    let band = silhouette_band(&reference);
    let resolved_error = band_error(&resolved, &reference, &band);
    let control_error = band_error(&control, &reference, &band);
    let share = resolved_error / control_error;
    eprintln!(
        "crcbl render e2e: aa — silhouette band of {} pixel(s): resolved error \
         {resolved_error:.2}, unresolved {control_error:.2}, share {share:.3} against the \
         {AA_MAX_RESIDUAL_SHARE} allowed",
        band.len()
    );
    assert!(
        band.len() >= AA_MIN_SOFT_PIXELS,
        "the supersampled reference puts {} pixel(s) in the silhouette band, under the \
         {AA_MIN_SOFT_PIXELS} the silhouette is known to span — the reference is not the \
         fixture's edge",
        band.len()
    );
    assert!(
        control_error > 0.0,
        "the unresolved frame already matches the reference along the silhouette, so \
         there is no staircase for the resolve to remove and this measures nothing"
    );
    assert!(
        share <= AA_MAX_RESIDUAL_SHARE,
        "the resolved silhouette sits {resolved_error:.2} from the supersampled one where \
         the unresolved sits {control_error:.2} — a share of {share:.3}, over the \
         {AA_MAX_RESIDUAL_SHARE} allowed; the resolve is not moving the edge toward \
         where it is"
    );
}
