//! Bent-direction tests for the occlusion chain: filter renormalisation,
//! sentinel disable switch and bent-free filter equivalence.

use super::harness::{
    Chain, EXTENT, FOV_Y, Knobs, MESSAGE_SAMPLES, NEAR, PLATE_COLUMNS, PLATE_LIFT, TEXEL_BYTES,
    UNOCCLUDED, WALL_Z, depth_image, depth_of, lifted_depth, run_passes,
};
use crate::harness::Headless;
use crcbl::hal::Features;
use crcbl::render::Projection;

/// How much of the reconstructed frame must carry a bent direction rather than
/// the sentinel.
///
/// The scene is a wall with one plate on it, so the only pixels with no
/// direction are the plate's own silhouette and whatever cancels there — and on
/// radv 2026-09-02 not even those: every one of the frame's pixels carried a
/// direction. This is placed under that so a silhouette that begins to cancel
/// is not a failure, while a frame that went mostly sentinel — which would make
/// the length bound a check over nothing — is.
const MIN_DIRECTED_SHARE: f64 = 0.9;

/// How far off unit length a decoded bent direction may be.
///
/// **`Rgba8Unorm` quantisation and nothing else, derived rather than tuned.**
/// A channel rounds to the nearest of 255 steps, so it is off by at most half a
/// step — `0.5/255` encoded and twice that decoded — and all three can be off
/// at once, which is `sqrt(3) * 2 * 0.5 / 255`, under `0.0068`. This is that
/// rounded up.
///
/// Both sides of it were measured on radv 2026-09-02. The shipping chain's own
/// worst is `5.0e-3` where the reconstruction leaves it, and replacing
/// `ssao_blur.slang`'s `normalize` with its argument — a blur that writes the
/// mean of its taps — takes it to `2.2e-2`. The test reports the figure on
/// every run, so a chain creeping towards the bound is visible before it fails.
const MAX_UNIT_LENGTH_ERROR: f32 = 0.008;

/// **Both filters leave the bent direction a unit vector**, whatever they
/// averaged.
///
/// A weighted mean of unit vectors is not one — it is shorter the more the taps
/// disagree, and shortest exactly where the neighbourhood is busiest, which is
/// at every silhouette in the frame. `ssao_blur.slang` and
/// `ssao_upsample.slang` therefore renormalise, and this is what says they did:
/// a direction whose length carries the filter's own disagreement is a term
/// `mesh.slang`'s irradiance never meant to have, and it is invisible in a
/// picture because a short direction still points somewhere.
///
/// # Both, and separately, because the last one covers for the others
///
/// The chain is read twice — once where the blur leaves it and once where the
/// reconstruction does — and the length bound is asserted on each. Reading only
/// the end of the chain guards nothing about the blur: `ssao_upsample.slang`
/// renormalises whatever it is handed, so a blur that stopped renormalising is
/// invisible there. That was measured on 2026-09-02 rather than reasoned about
/// — the blur's `normalize` was replaced by its argument and the reconstructed
/// half of this test stayed green.
///
/// # It asserts the sweep ran, not only that it passed
///
/// Every texel is one of two things — a unit direction or the zero sentinel —
/// and a frame that was *all* sentinel would satisfy the length bound
/// vacuously. So the count of pixels carrying a direction is asserted against
/// [`MIN_DIRECTED_SHARE`] as well: this scene is a wall with a plate on it and
/// nothing else, so all but the plate's own silhouette has a direction.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_filters_leave_the_bent_direction_a_unit_vector() {
    let headless = Headless::open_at_format(EXTENT, None, Features::TIMESTAMP_QUERY);
    let size = (EXTENT.0 as f32, EXTENT.1 as f32);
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
    let threshold = crcbl::shaders::ssao::BENT_NORMAL_MIN_LENGTH;
    for (what, chain) in [
        ("ssao_blur.slang", Chain::Gathered),
        ("ssao_upsample.slang", Chain::Reconstructed),
    ] {
        let run = run_passes(&headless, projection, &texels, Knobs::SPARSE, chain);
        let (run_width, run_height) = run.extent;
        let mut directed = 0u64;
        let mut worst = 0.0f32;
        let mut worst_at = (0, 0);
        for y in 0..run_height {
            for x in 0..run_width {
                let bent = run.bent_at(x, y);
                let length = bent
                    .iter()
                    .map(|component| component * component)
                    .sum::<f32>()
                    .sqrt();
                if length < threshold {
                    continue;
                }
                directed += 1;
                let off = (length - 1.0).abs();
                if off > worst {
                    worst = off;
                    worst_at = (x, y);
                }
            }
        }
        let pixels = u64::from(run_width) * u64::from(run_height);
        let share = directed as f64 / pixels as f64;
        eprintln!(
            "{suite}: {directed} of {pixels} pixels ({share:.4}) carry a bent direction where \
             {what} left them, and the longest of them is off unit length by {worst:e} at \
             {worst_at:?}",
            suite = crate::SUITE,
        );

        assert!(
            share >= MIN_DIRECTED_SHARE,
            "only {share:.4} of what {what} wrote carries a bent direction, under the \
             {MIN_DIRECTED_SHARE} this scene owes: a wall with one plate on it has a direction \
             everywhere but the plate's own silhouette, and a frame that is mostly sentinel \
             makes the length bound below a check over nothing"
        );
        assert!(
            worst <= MAX_UNIT_LENGTH_ERROR,
            "a bent direction {what} wrote, at {worst_at:?}, is off unit length by {worst:e} — \
             over the {MAX_UNIT_LENGTH_ERROR:e} `Rgba8Unorm` quantisation alone can account \
             for. That filter is writing the mean of its taps instead of renormalising it, \
             which is a direction whose length carries the filter's own disagreement; see \
             `ssao_blur.slang`'s `encode_bent`."
        );
    }

    headless.finish();
}

/// **The bent-direction switch writes the sentinel and leaves the scalar
/// alone.**
///
/// `crcbl_render::ssao::r_ssao_bent_normals` off is the frame the chain drew
/// before the target was widened, and both halves of that are checked here: the
/// three direction channels come back as the sentinel everywhere — which
/// `mesh.slang` answers with the shading normal, so the ambient term is
/// unsteered — and the visibility channel is **byte for byte** what the same
/// scene produced with the switch on.
///
/// The second half is the one worth having. The direction rides in the same
/// texel as the scalar and is accumulated in the same loop, so a change that
/// perturbed the scalar while gathering it would move every golden in the
/// workspace for a reason no golden could name.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_bent_direction_switch_writes_the_sentinel_and_leaves_the_scalar_alone() {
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
    let on = run_passes(
        &headless,
        projection,
        &texels,
        Knobs::SPARSE,
        Chain::Reconstructed,
    );
    let off = run_passes(
        &headless,
        projection,
        &texels,
        Knobs {
            bent_normals: false,
            ..Knobs::SPARSE
        },
        Chain::Reconstructed,
    );

    let sentinel = crcbl::shaders::ssao::BENT_NORMAL_NONE;
    let mut steered = Vec::new();
    let mut moved = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let texel = (y * width + x) as usize * TEXEL_BYTES;
            if off.image[texel + 1..texel + TEXEL_BYTES] != [sentinel; 3]
                && steered.len() < MESSAGE_SAMPLES
            {
                steered.push((
                    x,
                    y,
                    off.image[texel + 1],
                    off.image[texel + 2],
                    off.image[texel + 3],
                ));
            }
            if off.image[texel] != on.image[texel] && moved.len() < MESSAGE_SAMPLES {
                moved.push((x, y, on.image[texel], off.image[texel]));
            }
        }
    }

    assert!(
        steered.is_empty(),
        "the chain wrote a bent direction with `r_ssao_bent_normals` off, at \
         `(x, y, g, b, a)` {steered:?}: every one of those three channels has to be the \
         {sentinel:#04x} `crcbl_shaders::ssao::BENT_NORMAL_NONE` names, which is what \
         `mesh.slang` answers with the shading normal"
    );
    assert!(
        moved.is_empty(),
        "the visibility channel moved when the bent direction was switched off, at \
         `(x, y, on, off)` {moved:?}. The scalar is gathered by the same loop and the switch \
         must not touch it — every golden in this workspace is a picture of that channel."
    );

    headless.finish();
}

/// **The bent-free filters draw what the filters that carry a direction draw,
/// byte for byte, over a gather that wrote none.**
///
/// `crcbl_render::ssao::Ssao` swaps `ssao_blur_bentless.slang` and
/// `ssao_upsample_bentless.slang` in on such a frame, and the swap is only free
/// if nothing it draws moves: the visibility the same to the bit, and the
/// sentinel in every bent channel. `crcbl_shaders::ssao`'s
/// `the_bentless_filters_are_their_parents_without_the_direction` holds the
/// sources to each other; this is the half that asks the compiled modules on a
/// device, where a driver contracting the two sums differently would show.
/// At one blur and at two, so the bent-free blur reading its own output is
/// covered.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-forward-e2e.sh"]
fn the_bent_free_filters_draw_the_same_bytes() {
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
    for blurs in 1..=2 {
        let off = Knobs {
            bent_normals: false,
            blurs,
            ..Knobs::SPARSE
        };
        let carrying = run_passes(&headless, projection, &texels, off, Chain::Reconstructed);
        let bentless = run_passes(
            &headless,
            projection,
            &texels,
            Knobs {
                bentless_filters: true,
                ..off
            },
            Chain::Reconstructed,
        );
        // Anti-vacuity: the scene has to have occluded something, or two
        // images of an unoccluded wall agree whatever either filter does.
        assert!(
            carrying
                .image
                .as_chunks::<TEXEL_BYTES>()
                .0
                .iter()
                .any(|texel| texel[0] < UNOCCLUDED),
            "the chain at {blurs} blur(s) occluded nothing, so the comparison below is over \
             a blank channel"
        );
        let mut differ = Vec::new();
        for (index, (a, b)) in carrying
            .image
            .as_chunks::<TEXEL_BYTES>()
            .0
            .iter()
            .zip(bentless.image.as_chunks::<TEXEL_BYTES>().0)
            .enumerate()
        {
            if a != b && differ.len() < MESSAGE_SAMPLES {
                let index = index as u32;
                differ.push((index % width, index / width, *a, *b));
            }
        }
        assert!(
            differ.is_empty(),
            "at {blurs} blur(s) the bent-free filters drew other bytes than the filters that \
             carry a direction, over the same gather, at `(x, y, carrying, bentless)` \
             {differ:?}; selecting them would move every frame drawn without a direction"
        );
    }

    headless.finish();
}
