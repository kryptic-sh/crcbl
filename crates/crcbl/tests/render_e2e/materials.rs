//! Alpha-mask, double-sided, and specular-AA material scenes, held to
//! their goldens and cross-path parity.

use crcbl::screenshot::Scene;
use crcbl_golden::Image;

use super::{
    ClaimFrame, EXTENT, block_brightness, block_channel, block_pixels,
    draw_scene_and_match_its_golden, draw_scene_and_match_its_golden_measuring,
    draw_scene_on_every_geometry_path, draw_scene_on_every_geometry_path_measuring,
};

/// The anti-vacuity floor for [`Scene::AlphaMask`].
///
/// [`MIN_COLORS_SPOT_SHADOW`]'s number for its reason: this frame is a lit
/// floor, a plate and a shadow band, so the count is dominated by shading and
/// runs into the hundreds — radv reads 526 distinct colours and lavapipe 538.
/// The floor sits far below that because what it has to separate is a drawn
/// frame from a cleared one and from one flat quad, and *where* the plate, the
/// hole and the shadow are is
/// [`the_mask_cuts_the_plate_its_depth_and_its_shadow`]'s claim.
///
/// [`the_mask_cuts_the_plate_its_depth_and_its_shadow`]: fn@the_mask_cuts_the_plate_its_depth_and_its_shadow
const MIN_COLORS_ALPHA_MASK: usize = 64;

/// How many pixels of the frame one world unit of [`Scene::AlphaMask`]'s floor
/// is.
///
/// [`POINT_PIXELS_PER_UNIT`]'s arithmetic with that scene's camera height
/// swapped for `screenshot`'s `ALPHA_CAMERA_UP`.
const ALPHA_PIXELS_PER_UNIT: f32 = (EXTENT.1 as f32 / 2.0) / (2.4 * 0.577_350_3);

/// Where a point on [`Scene::AlphaMask`]'s floor lands in the frame.
///
/// [`point_pixel`]'s flip for [`point_pixel`]'s reason: the camera looks down
/// `-Y` with `+Z` up, so world `+X` is the frame's left and world `+Z` is its
/// top.
fn alpha_pixel(x: f32, z: f32) -> (u32, u32) {
    let column = EXTENT.0 as f32 / 2.0 - x * ALPHA_PIXELS_PER_UNIT;
    let row = EXTENT.1 as f32 / 2.0 - z * ALPHA_PIXELS_PER_UNIT;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "every band below is inside the frame, which the block reader asserts"
    )]
    (column as u32, row as u32)
}

/// How much further from the frame's axis a point on the plate lands than the
/// point of floor directly under it.
///
/// **The plate is not on the floor, so [`alpha_pixel`] alone cannot place a band
/// on it.** With the eye on the axis at `screenshot`'s `ALPHA_CAMERA_UP` and the
/// plate at its `ALPHA_PLATE_UP`, a point of the plate projects where the floor
/// point at `up / (up - plate)` times its own `(x, z)` does — so a band on the
/// plate is [`alpha_pixel`] of its coordinates scaled by this.
///
/// Written out of the two heights rather than measured off the picture: the
/// magnification is what the projection does, and a number read off one frame
/// is one nobody could check against the scene.
const ALPHA_PLATE_LIFT: f32 = 2.4 / (2.4 - 0.75);

/// How far from the frame's axis each band on the plate, and each band under its
/// shadow, sits — in the `x` of whichever surface it is on.
///
/// **One number for both halves and for both surfaces, and that is what makes
/// the four bands a comparison.** The mask cuts at the plate's own `x = 0` and
/// `screenshot`'s `alpha_sun` has no `x` component, so the shadow's cut is at
/// the same `x` as the plate's: `+0.35` is the middle of the kept half on the
/// plate *and* the middle of the shadow that half throws, and `-0.35` is the
/// middle of the hole and of the gap in the shadow.
///
/// Half of `ALPHA_PLATE_SCALE`'s `x` half-extent, so each band is centred in its
/// own half with that much clear on either side. Swept rather than guessed:
/// moving every band below by ±6 pixels in each axis moves the plate's own band
/// by at most 2.3 levels and no other by more than 3, on both local drivers.
const ALPHA_HALF_X: f32 = 0.35;

/// How far along `+z` the open-floor control band sits, in world units.
///
/// **Up-frame of the plate rather than beside it.** The plate is nearly as wide
/// as the floor, so there is no room for a band of open floor to its left or
/// right; there is room above it, and the sun points along `z` with no `x`
/// component, so a band at the same `x` as the hole's takes the same everything
/// but the plate's proximity. Past the plate's own image — the plate reaches
/// `0.25` along `z` and the projection magnifies that to `0.36` — and inside the
/// floor, which stops at `1.2`.
const ALPHA_CONTROL_Z: f32 = 0.75;

/// Where the plate's shadow is measured, in world units along `z`.
///
/// `screenshot`'s `alpha_sun` is 45° from vertical in the `z` plane alone, so a
/// caster at height `h` throws its shadow `h` along `-z` — and this is that
/// scene's `ALPHA_PLATE_UP`, which puts the band on the centre of the shadow the
/// plate's middle casts.
const ALPHA_SHADOW_Z: f32 = -0.75;

/// The half-extent of each band on the plate, in the hole and on the open floor,
/// in pixels.
///
/// The plate's kept half is about 71 pixels wide and 51 tall at
/// [`ALPHA_PIXELS_PER_UNIT`] and the hole beside it about the same, so a band
/// this size sits well inside either with room for the antialiasing resolve's
/// several pixels of edge.
const ALPHA_BAND: (u32, u32) = (8, 8);

/// The half-extent of each band inside the shadow, in pixels.
///
/// [`SPOT_SHADOW_BAND`]'s number for its reason: the shadow is about 36 pixels
/// deep where it is sampled, and a band this size averages over the cascade's
/// several-texel gradient while staying inside it.
const ALPHA_SHADOW_BAND: (u32, u32) = (6, 6);

/// The corner of the frame the background is read from, and its half-extent.
///
/// **A region the frame never drew geometry into**, which is what
/// `screenshot`'s `ALPHA_FLOOR_SCALE` exists to leave: the floor's near corner
/// is 13 rows down and 45 columns in, so this block is entirely
/// `crcbl_render::forward::SCENE_CLEAR` through the tonemap.
const ALPHA_BACKGROUND_AT: ((u32, u32), (u32, u32)) = ((8, 8), (4, 4));

/// Which channel the plate and the floor are told apart in.
///
/// **Green.** The cube's `+Y` face is `(0.25, 0.80, 0.30)` and `screenshot`'s
/// `ALPHA_PLATE_TINT` scales that channel to a small fraction of the floor's
/// while leaving red near it, so this is the channel where "the plate is there"
/// and "the floor is there" are a factor apart. In the mean of three they are
/// much closer, which is what would let a merely dimmer plate pass.
const ALPHA_CHANNEL: usize = 1;

/// How much more of [`ALPHA_CHANNEL`] the floor seen through the hole must carry
/// than the solid half of the plate beside it.
///
/// A ratio rather than a difference, on [`SPOT_SHADOW_RATIO`]'s terms. A floor
/// rather than a prediction, and swept: radv reads `2.222` and lavapipe `2.221`,
/// and the worst either shows under a ±6 pixel sweep of both bands is `2.19`.
const ALPHA_HOLE_RATIO: f32 = 1.6;

/// How far apart the hole's band and the open-floor band are allowed to be, in
/// [`ALPHA_CHANNEL`].
///
/// **Just above one, because the claim is that they are the same floor.**
/// [`AREA_ACROSS_TOLERANCE`]'s number and its argument: the measured excess is
/// `2.5%` on radv and `2.5%` on lavapipe — the two bands are three quarters of a
/// unit apart on a floor whose sun comes in at 45°, so a little of the specular
/// lobe separates them — and this is more than three times that. Not a knob: a
/// hole reading as anything but floor is off by a factor, not by a twelfth.
const ALPHA_FLOOR_TOLERANCE: f32 = 1.08;

/// How much brighter the hole's band must be than the background it is read
/// against.
///
/// **This is the depth prepass's own claim.** The colour pass tests
/// `GreaterOrEqual` with depth writes off, so a prepass that wrote the plate's
/// whole silhouette rejects the floor fragment behind the hole and nothing at
/// all is shaded there — the hole then reads as the frame's clear rather than as
/// floor. radv separates the two by `4.64` times and lavapipe by `4.60`.
const ALPHA_BACKGROUND_RATIO: f32 = 2.5;

/// How much brighter the lit bands must be than the shadowed one.
///
/// [`SPOT_SHADOW_RATIO`]'s argument at this scene's own numbers: what survives
/// Lambert, the cascade filter and the tonemap is which side leads and by how
/// much in proportion. radv reads `3.73` for the gap in the shadow against the
/// shadow itself and `3.98` for open floor against it; lavapipe reads `3.73` and
/// `3.97`.
const ALPHA_SHADOW_RATIO: f32 = 2.0;

/// How far above the background the open floor must measure.
///
/// The anti-vacuity half of the ratios above, on [`SPOT_SHADOW_LIT_FLOOR`]'s
/// terms and with that constant's number: a frame that drew no floor at all has
/// every band equal to the clear, and ratios between equal numbers say nothing.
/// Both drivers separate the two by more than 140 levels.
const ALPHA_LIT_FLOOR: f32 = 10.0;

/// [`Scene::AlphaMask`]'s claim: **the mask cut the plate, the depth it wrote
/// and the shadow it cast** — three passes, three regions of one frame.
///
/// Six bands, and every claim is a relation between two of them rather than an
/// absolute colour:
///
/// * **The colour pass cut it.** The band inside the hole must carry
///   [`ALPHA_HOLE_RATIO`] times as much [`ALPHA_CHANNEL`] as the band on the
///   solid half of the plate, and must be within [`ALPHA_FLOOR_TOLERANCE`] of a
///   control band of floor the plate never covered. The two together are what
///   says the hole is *floor* rather than merely something else: a plate drawn
///   in a second colour passes the first and fails the second.
/// * **The depth prepass cut it too, and this is what makes that observable.**
///   The colour pass tests `GreaterOrEqual` with depth writes off against the
///   prepass's depth. So a prepass that drew the plate with the vertex-only
///   pipeline — `ForwardRenderer::depth_partitions` routing the masked buckets
///   there — writes the plate's whole silhouette, the
///   floor fragment behind the hole fails that test, the plate's own fragment is
///   discarded by the colour pass anyway, and **nothing is shaded there**: the
///   hole reads as the frame's clear. The band against
///   [`ALPHA_BACKGROUND_AT`] is what separates those two frames, and without it
///   the two claims above are satisfied by a hole with no floor in it.
/// * **The shadow atlas cut it.** Inside the shadow the plate throws, the band
///   under the hole's projection must lead the band under the solid half's by
///   [`ALPHA_SHADOW_RATIO`], and the shadowed band must trail open lit floor by
///   the same. One ratio alone would be satisfied by a frame with no shadow at
///   all; the pair is what says there is a shadow *and* that it has a hole in
///   it.
///
/// **The mirror is what makes the shadow half evidence.** `screenshot`'s
/// `alpha_sun` has no `x` component, so the shadow is the plate translated along
/// `-z` and the two shadow bands are at the same `x` as the two plate bands.
/// Every term that varies over this floor — the sun's lobe, the ambient, the
/// occlusion — is a function of position, and the two shadow bands are the same
/// distance from the frame's axis and in the same row.
///
/// # Each of these was watched go red
///
/// Not argued — run, on radv, with the tree sabotaged one change at a time and
/// this test alone selected. Each quoted line is the one this function printed
/// on that run.
///
/// **`mesh.slang`'s `fragmentMain` with its `alpha_masked` call replaced by
/// `false`** — the colour pass's cut alone, the artifacts regenerated:
/// "green on the plate 102.6, through the hole 103.0, on open floor 233.7; the
/// hole reads 109.4 against a background of 37.0; in the shadow 45.3 against
/// 169.1 through its hole and 180.3 of open floor". The first claim fired: "the
/// hole carries 103.0 of green against the plate's own 102.6, which is a plate
/// that is still there". The shadow's hole survived, which is what says the
/// three passes here are separable rather than one claim written three times.
///
/// **the depth prepass and the shadow atlas forced onto
/// `ForwardRenderer::shadow_pipeline` for every bucket** — both back on the
/// vertex-only pipeline: "green on the plate 102.6, through the hole 34.0, on open floor
/// 233.7; the hole reads 37.0 against a background of 37.0; in the shadow 45.3
/// against 45.3 through its hole and 180.3 of open floor". The hole is the
/// frame's clear exactly, so the first claim reaches the panic first; run again
/// with the first two claims held aside, the background one fires on its own:
/// "the hole measures 37.0 against a background of 37.0, so nothing was shaded
/// behind it".
///
/// **`alpha_masked` comparing `alpha > material.alpha_cutoff`** — the cut the
/// wrong way round, in all three passes at once: "green on the plate 227.9,
/// through the hole 103.0, on open floor 233.7; the hole reads 109.4 against a
/// background of 37.0; in the shadow 169.1 against 45.3 through its hole and
/// 180.3 of open floor". The picture is its own mirror — the kept half gone,
/// the cut half solid, and the shadow the same way round — so the first claim
/// fires; with the first three held aside the shadow one fires on its own:
/// "under the hole's projection the floor measures 45.3 against 169.1 under the
/// solid half's, which is a cutout casting a solid shadow".
fn the_mask_cuts_the_plate_its_depth_and_its_shadow(image: &Image) {
    let plate = |x: f32, z: f32| {
        block_channel(
            image,
            alpha_pixel(x * ALPHA_PLATE_LIFT, z * ALPHA_PLATE_LIFT),
            ALPHA_BAND,
            ALPHA_CHANNEL,
        )
    };
    let floor = |x: f32, z: f32| block_channel(image, alpha_pixel(x, z), ALPHA_BAND, ALPHA_CHANNEL);
    let solid = plate(ALPHA_HALF_X, 0.0);
    let hole = floor(-ALPHA_HALF_X, 0.0);
    let open = floor(-ALPHA_HALF_X, ALPHA_CONTROL_Z);

    let (background_at, background_half) = ALPHA_BACKGROUND_AT;
    let background = block_brightness(image, background_at, background_half);
    let hole_level = block_brightness(image, alpha_pixel(-ALPHA_HALF_X, 0.0), ALPHA_BAND);
    let open_level = block_brightness(
        image,
        alpha_pixel(-ALPHA_HALF_X, ALPHA_CONTROL_Z),
        ALPHA_BAND,
    );

    let shadowed = block_brightness(
        image,
        alpha_pixel(ALPHA_HALF_X, ALPHA_SHADOW_Z),
        ALPHA_SHADOW_BAND,
    );
    let through = block_brightness(
        image,
        alpha_pixel(-ALPHA_HALF_X, ALPHA_SHADOW_Z),
        ALPHA_SHADOW_BAND,
    );

    eprintln!(
        "crcbl render e2e: alpha mask — green on the plate {solid:.1}, through the hole \
         {hole:.1}, on open floor {open:.1}; the hole reads {hole_level:.1} against a \
         background of {background:.1}; in the shadow {shadowed:.1} against {through:.1} \
         through its hole and {open_level:.1} of open floor"
    );

    assert!(
        solid * ALPHA_HOLE_RATIO < hole,
        "the colour pass must not draw the masked half of the plate: the hole carries \
         {hole:.1} of green against the plate's own {solid:.1}, which is a plate that is \
         still there"
    );
    assert!(
        hole < open * ALPHA_FLOOR_TOLERANCE && open < hole * ALPHA_FLOOR_TOLERANCE,
        "and what is behind the hole must be this scene's floor: {hole:.1} of green against \
         {open:.1} on floor the plate never covered — a hole showing anything else satisfies \
         the ratio above without the plate having been cut"
    );
    assert!(
        background * ALPHA_BACKGROUND_RATIO < hole_level,
        "the depth prepass must have cut the plate too: the hole measures {hole_level:.1} \
         against a background of {background:.1}, so nothing was shaded behind it — a \
         prepass that wrote the whole silhouette rejects the floor fragment there and the \
         colour pass discards the plate's own"
    );
    assert!(
        shadowed * ALPHA_SHADOW_RATIO < through,
        "the shadow atlas must have cut the plate as well: under the hole's projection the \
         floor measures {through:.1} against {shadowed:.1} under the solid half's, which is \
         a cutout casting a solid shadow"
    );
    assert!(
        shadowed * ALPHA_SHADOW_RATIO < open_level,
        "and there must be a shadow there at all: {shadowed:.1} against {open_level:.1} of \
         open lit floor, which is a frame the plate cast nothing in"
    );
    assert!(
        open_level > background + ALPHA_LIT_FLOOR,
        "the lit bands are lit floor and not an empty frame: {open_level:.1} against a \
         background of {background:.1}, so there is nothing here for a hole or a shadow to \
         be visible in"
    );
}

/// The render-standards plan's (`docs/rendering.md`) **alpha-mask cutout**,
/// drawn — the only frame in the tree that discards a fragment.
///
/// The golden is not the evidence and cannot be, on
/// [`the_spot_shadow_scene_draws_its_shadow_and_matches_its_golden`]'s terms and
/// one of this scene's own: a mask honoured in the colour pass alone draws a
/// plate with a hole in it, which is what a working frame also looks like, and
/// the two differ only in a band of floor and a band of shadow.
/// [`the_mask_cuts_the_plate_its_depth_and_its_shadow`] is what tells them
/// apart.
///
/// [`the_spot_shadow_scene_draws_its_shadow_and_matches_its_golden`]: fn@the_spot_shadow_scene_draws_its_shadow_and_matches_its_golden
/// [`the_mask_cuts_the_plate_its_depth_and_its_shadow`]: fn@the_mask_cuts_the_plate_its_depth_and_its_shadow
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_alpha_mask_scene_cuts_its_plate_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::AlphaMask,
        "alpha_mask",
        EXTENT,
        MIN_COLORS_ALPHA_MASK,
        the_mask_cuts_the_plate_its_depth_and_its_shadow,
    );
}

/// The alpha-mask scene on both geometry paths — see
/// [`draw_scene_on_every_geometry_path`].
///
/// The claim this arm carries that no other scene's does: the masked depth
/// pipeline is a second pipeline with a fragment stage, and the mesh path builds
/// it from a mesh shader where the lesser path builds it from a vertex one. A
/// discard that read a different material row — or no row — on one of the two
/// draws the same picture on the other, and byte equality is what refuses that.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_alpha_mask_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path(
        Scene::AlphaMask,
        "alpha_mask",
        MIN_COLORS_ALPHA_MASK,
        the_mask_cuts_the_plate_its_depth_and_its_shadow,
    );
}

/// The anti-vacuity floor for [`Scene::DoubleSided`].
///
/// [`MIN_COLORS_ALPHA_MASK`]'s number and its reason at this frame's own scale:
/// a lit floor, three shadows and two drawn quads are a continuum of levels, and
/// the floor sits far below the count so that what it separates is a drawn frame
/// from a cleared one. *Which* quad is drawn and how it is lit is
/// [`the_double_sided_quad_is_drawn_lit_and_casts_a_shadow`]'s claim.
///
/// [`the_double_sided_quad_is_drawn_lit_and_casts_a_shadow`]: fn@the_double_sided_quad_is_drawn_lit_and_casts_a_shadow
const MIN_COLORS_DOUBLE_SIDED: usize = 64;

/// How many pixels of the frame one world unit of [`Scene::DoubleSided`]'s
/// **floor** is.
///
/// [`ALPHA_PIXELS_PER_UNIT`]'s arithmetic, and the same numbers: that scene's
/// camera height and field of view are the ones `screenshot`'s `double_camera`
/// carries.
const DOUBLE_PIXELS_PER_UNIT: f32 = ALPHA_PIXELS_PER_UNIT;

/// How much further from the frame's axis a point on a quad lands than the point
/// of floor directly under it — [`ALPHA_PLATE_LIFT`]'s magnification, out of the
/// same two heights.
const DOUBLE_QUAD_LIFT: f32 = ALPHA_PLATE_LIFT;

/// Where a point on [`Scene::DoubleSided`]'s floor lands in the frame —
/// [`alpha_pixel`]'s flip, for its reason.
fn double_pixel(x: f32, z: f32) -> (u32, u32) {
    alpha_pixel(x, z)
}

/// Where a band sits, given its offset from the frame's axis in **columns** and
/// its offset down the frame in **rows**.
///
/// Every band in this fixture is placed in pixels rather than in world units —
/// see [`DOUBLE_QUAD_COLUMNS`], which is where `screenshot`'s own constant is
/// written that way too. A world `x` of `+k` is *left* of the axis, which is
/// [`alpha_pixel`]'s flip; a positive `columns` here is that same side, so the
/// two agree about which quad is which.
fn double_pixel_at_column(columns: f32, rows: f32) -> (u32, u32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "every band is inside the frame, which the block reader asserts"
    )]
    (
        (EXTENT.0 as f32 / 2.0 - columns) as u32,
        (EXTENT.1 as f32 / 2.0 + rows) as u32,
    )
}

/// How far from the frame's axis the outer two quads' bands sit, in **frame
/// columns**.
///
/// `screenshot`'s `DOUBLE_QUAD_AT` is written as this many pixels of this frame
/// and divided by the projection that gets it back to world units, so the two
/// are the same number arrived at from opposite ends — and reading it in pixels
/// here is what makes the shadow offset below one division rather than three.
const DOUBLE_QUAD_COLUMNS: f32 = 44.0;

/// How far from the axis each outer quad's **shadow** sits, in frame columns.
///
/// The same world `x` read on the floor instead of on the quad, so it is the
/// column offset above divided by the magnification: a shadow is on the floor
/// and the quad casting it is not.
const DOUBLE_SHADOW_COLUMNS: f32 = DOUBLE_QUAD_COLUMNS / DOUBLE_QUAD_LIFT;

/// How far down the frame each shadow sits from its quad's own row, in frame
/// rows.
///
/// `screenshot`'s `double_sun` comes in at 45° with no `x` component, so a
/// caster at height `h` throws its shadow `h` along `-z` — which is `h` world
/// units of **floor**, and this is that in pixels. The height is
/// `DOUBLE_QUAD_UP`'s, written out here for [`ALPHA_PLATE_LIFT`]'s reason.
const DOUBLE_SHADOW_ROWS: f32 = 0.75 * DOUBLE_PIXELS_PER_UNIT;

/// Half the size of a band read off a quad, in pixels.
///
/// A quad is thirty-six pixels across — `screenshot`'s `DOUBLE_PLATE_HALF_X` —
/// so twenty-four across leaves six clear of every edge, which is more than the
/// shadow filter or a rasteriser's sub-pixel grid can reach into.
const DOUBLE_BAND: (u32, u32) = (12, 12);

/// Half the size of a band read off a shadow, in pixels.
///
/// Smaller than [`DOUBLE_BAND`] because a shadow is the quad projected onto the
/// floor at the floor's own scale — about twenty-five pixels across rather than
/// thirty-six — and because its edge is a filtered penumbra rather than a
/// rasterised edge.
const DOUBLE_SHADOW_BAND: (u32, u32) = (6, 6);

/// Where [`Scene::DoubleSided`]'s open-floor control band sits, in world `z`.
///
/// Up-frame of the quads, which is the direction the sun comes from and so the
/// direction no shadow falls in. Far enough that the quads' own images — which
/// reach `DOUBLE_PLATE_HALF_Z` magnified, about eighteen rows either side of the
/// axis — are nowhere near it, and inside the floor, which reaches `1.2`.
const DOUBLE_CONTROL_Z: f32 = 0.75;

/// Where the background band sits, and how big it is: a block the floor does not
/// reach and no quad's image covers.
///
/// The floor stops at `1.2` world units, which is about eighty-three columns
/// from the axis, and the furthest quad image reaches sixty-two — so a block a
/// hundred and eight columns out is background on both counts.
const DOUBLE_BACKGROUND_AT: ((u32, u32), (u32, u32)) = ((236, 96), (6, 6));

/// The [`Image::pixel`] channel [`Scene::DoubleSided`]'s "is this quad or
/// floor" claims are read in — green, on [`ALPHA_CHANNEL`]'s terms and for its
/// reason: the quads are red and the floor is green, so the two are separated by
/// a factor in one channel rather than by a brightness.
const DOUBLE_CHANNEL: usize = ALPHA_CHANNEL;

/// How much more green a band of floor seen where a quad was culled must carry
/// than a band on a drawn quad.
///
/// The quads are red and the floor is green — see [`DOUBLE_CHANNEL`] — so this
/// is the factor that says "this band is floor and that one is not". Measured
/// **2.06** on both local drivers (228.3 of green where the culled quad is,
/// 111.0 on a drawn one), and every way this claim can fail lands at 1.0: a
/// single-sided back face that was drawn puts a quad in both bands, and a
/// double-sided one that was culled puts floor in both. Set well inside that
/// gap, and swept — moving every band by ±5 pixels in each axis moves the floor
/// reading by at most 0.7 of a level and the quad reading by 0.1, on both
/// drivers.
const DOUBLE_CULLED_RATIO: f32 = 1.5;

/// How far a drawn double-sided back face's brightness may be from its mirror's.
///
/// **This is the reversal, and it is the whole of it.** The two quads are the
/// same mesh through the same factors at the same height, mirrored about the
/// frame's axis under a sun with no `x` component — so every term of the lobe
/// is the same number on both sides and the two must read the *same* level.
/// They do: **158.0 against 158.0** on radv and on lavapipe, unmoved by a ±5
/// pixel sweep of either band.
///
/// A build that drew the back face without reversing its normal reads **43.3**
/// there — the ambient term alone, since the sun is behind an unreversed `-Y`
/// normal — which is a factor of 3.65. This bound is set well inside that, and
/// above the widest any band in this frame moves under the same ±5 pixel sweep
/// — the shadow bands, by a factor of 1.10.
const DOUBLE_SIDE_TOLERANCE: f32 = 1.15;

/// How much brighter unshadowed floor must be than floor inside a quad's
/// shadow.
///
/// Measured 3.73 on both drivers — 169.1 of unshadowed floor against 45.3
/// inside a shadow — and a frame in which a quad cast nothing reads 1.0 there.
const DOUBLE_SHADOW_RATIO: f32 = 2.0;

/// How far two bands of floor that must agree may be apart.
///
/// The two pairs it holds are the widest apart of any two floor readings in the
/// frame: the band where the culled quad is against open floor (**1.028** on
/// both drivers, and they differ because the floor's own specular lobe varies
/// with position), and the band under the culled quad — which has no shadow in
/// it — against the same open floor (**1.074**). What it has to refuse is a
/// quad drawn into either (2.06 in green) or a shadow cast into the second
/// (4.01), so the bound sits between 1.074 and 2.06 with margin on both sides.
const DOUBLE_FLOOR_TOLERANCE: f32 = 1.20;

/// How far above the frame's background the lit floor bands must read, in
/// levels.
///
/// [`ALPHA_LIT_FLOOR`]'s anti-vacuity check and its number: every claim above is
/// a ratio between two bands of this floor, and a frame in which the floor drew
/// nothing makes each of them a ratio between two clear colours. Both drivers
/// separate the two by more than 140 levels.
const DOUBLE_LIT_FLOOR: f32 = 10.0;

/// [`Scene::DoubleSided`]'s claim: **the cull mode drew the back face, the
/// reversal lit it, and the shadow pass drew it too** — three passes' worth of
/// glTF 2.0 §3.9.6, in one frame.
///
/// Six bands and two controls, and every claim is a relation between two of them
/// rather than an absolute colour:
///
/// * **The cull mode dropped the single-sided quad.** The band where it hangs
///   must carry floor — within [`DOUBLE_FLOOR_TOLERANCE`] of open floor's green
///   — and at least [`DOUBLE_CULLED_RATIO`] times as much green as a drawn
///   quad. The pair is what makes it "the quad is not there" rather than "the
///   quad is a different colour".
/// * **The cull mode kept the double-sided one.** Its band must carry a quad
///   rather than floor, which is that same ratio the other way round. A frame
///   whose double-sided partition was drawn with the culling pipeline shows
///   floor here and satisfies neither.
/// * **And the reversal lit it.** Its brightness must be within
///   [`DOUBLE_SIDE_TOLERANCE`] of the mirror's — the same mesh, the same row's
///   factors, turned over so its front face is towards the camera and the sun.
///   This is the assertion that separates a back face that was drawn from a back
///   face that was drawn *and shaded as the surface it is*: without the reversal
///   the sun is behind an unreversed `-Y` normal and the band reads the ambient
///   term.
/// * **The single-sided quad casts no shadow.** Its front face is away from the
///   sun, so the shadow pass's own culling drops it: the floor where its shadow
///   would fall must be within [`DOUBLE_FLOOR_TOLERANCE`] of open lit floor.
/// * **The double-sided one casts one**, by [`DOUBLE_SHADOW_RATIO`] against
///   that unshadowed band — which is the depth passes' twin, and a different
///   pipeline from the colour pass's.
/// * **And the shadow pass draws at all.** The mirror's own shadow, by the same
///   ratio. Without it the claim above is satisfied by a frame with no shadows
///   in it and one lit band that happens to be dark.
///
/// **A closed solid could not carry any of the shadow half.** Whichever way a
/// slab is lit, some face of it is front-facing to the light, so its shadow is
/// the same with culling on or off. These are open quads with one face each, and
/// that face is turned away from the sun.
///
/// # Each of these was watched go red
///
/// Not argued — run, on radv, with the tree sabotaged one change at a time and
/// this test alone selected. Each quoted line is the one this function printed
/// on that run.
///
/// **`mesh.slang`'s `double_sided_normal` returning `normal` on both sides** —
/// the reversal removed and the cull mode left alone, the artifacts
/// regenerated: "brightness on the double-sided quad 43.3, where the culled one
/// is 172.1, on the mirror 158.0; green 25.0 / 228.3 / 111.0". The quad is
/// still drawn and still tinted, so every green claim passes and the shadow
/// bands do not move at all; the side claim fires on its own — "a double-sided
/// back face must be lit as the surface it is: 43.3 against the mirror's
/// 158.0". That is the ambient term, which is what an unreversed `-Y` normal
/// under a sun on the camera's side leaves.
///
/// **The colour pass's double-sided partition handed the single-sided
/// pipeline** — the cull mode removed from that one pass and the reversal left
/// alone: "brightness on the double-sided quad 37.0 … green 34.0 / 228.3 /
/// 111.0". The band is the frame's clear rather than floor, because the depth
/// prepass still wrote the quad's silhouette and the floor behind it fails the
/// colour pass's equality test; the side claim fires again, at 37.0 against
/// 158.0.
///
/// **`DEPTH_MODES` without its double-sided entries**, so no bucket carries the
/// mode and the depth partitions have no pipeline for it: "green 227.7 / 228.3
/// / 111.0; shadows 169.1 / 169.1 / 45.3". The quad is gone from the frame
/// entirely and its shadow with it, and the claim that it was drawn fires — "a
/// double-sided back face must be drawn: the band carries 227.7 of green
/// against 228.3 where a culled quad shows floor".
///
/// **`fragmentMain` handing `geometric_normal_of` the unreversed normal** — the
/// shading reversed and the shadow biases taken off the facet the geometry
/// authored: "brightness on the double-sided quad 74.7, where the culled one is
/// 172.1, on the mirror 158.0; shadows 45.3 / 169.1 / 45.3". The quad is drawn,
/// tinted and lit, and shadows itself: the normal offset moves its receiver
/// position into the side the atlas recorded it from, so the side claim fires
/// at 74.7 against 158.0. The reversal has to reach both readers of the normal,
/// and this is the line that says the second one is measured.
fn the_double_sided_quad_is_drawn_lit_and_casts_a_shadow(image: &Image) {
    let quad =
        |columns: f32| block_brightness(image, double_pixel_at_column(columns, 0.0), DOUBLE_BAND);
    let quad_green = |columns: f32| {
        block_channel(
            image,
            double_pixel_at_column(columns, 0.0),
            DOUBLE_BAND,
            DOUBLE_CHANNEL,
        )
    };
    let shadow = |columns: f32| {
        block_brightness(
            image,
            double_pixel_at_column(columns, DOUBLE_SHADOW_ROWS),
            DOUBLE_SHADOW_BAND,
        )
    };

    // `screenshot`'s `double_sided_quads` puts the double-sided quad at world
    // `-x` and the mirror at `+x`, and the overhead camera flips the axis — see
    // `double_pixel_at_column`, which is where the sign is reconciled.
    let double = quad(-DOUBLE_QUAD_COLUMNS);
    let culled = quad(0.0);
    let mirror = quad(DOUBLE_QUAD_COLUMNS);
    let double_green = quad_green(-DOUBLE_QUAD_COLUMNS);
    let culled_green = quad_green(0.0);
    let mirror_green = quad_green(DOUBLE_QUAD_COLUMNS);

    let shadow_double = shadow(-DOUBLE_SHADOW_COLUMNS);
    let shadow_culled = shadow(0.0);
    let shadow_mirror = shadow(DOUBLE_SHADOW_COLUMNS);

    let open = block_brightness(image, double_pixel(0.0, DOUBLE_CONTROL_Z), DOUBLE_BAND);
    let open_green = block_channel(
        image,
        double_pixel(0.0, DOUBLE_CONTROL_Z),
        DOUBLE_BAND,
        DOUBLE_CHANNEL,
    );
    let (background_at, background_half) = DOUBLE_BACKGROUND_AT;
    let background = block_brightness(image, background_at, background_half);

    eprintln!(
        "crcbl render e2e: double sided — brightness on the double-sided quad {double:.1}, \
         where the culled one is {culled:.1}, on the mirror {mirror:.1}; green \
         {double_green:.1} / {culled_green:.1} / {mirror_green:.1} against open floor \
         {open_green:.1}; shadows {shadow_double:.1} / {shadow_culled:.1} / \
         {shadow_mirror:.1} against open floor {open:.1} and a background of {background:.1}"
    );

    assert!(
        culled_green < open_green * DOUBLE_FLOOR_TOLERANCE
            && open_green < culled_green * DOUBLE_FLOOR_TOLERANCE,
        "a single-sided back face must be culled and the floor seen through it: {culled_green:.1} \
         of green where the quad hangs against {open_green:.1} on floor no quad covers"
    );
    assert!(
        mirror_green * DOUBLE_CULLED_RATIO < culled_green,
        "and what is drawn where a quad is *not* culled has to look different: the mirror \
         carries {mirror_green:.1} of green against {culled_green:.1} where the culled quad \
         hangs, so the two bands are the same surface and the claim above is vacuous"
    );
    assert!(
        double_green * DOUBLE_CULLED_RATIO < culled_green,
        "a double-sided back face must be drawn: the band carries {double_green:.1} of green \
         against {culled_green:.1} where a culled quad shows floor, which is a quad the cull \
         mode dropped"
    );
    assert!(
        double < mirror * DOUBLE_SIDE_TOLERANCE && mirror < double * DOUBLE_SIDE_TOLERANCE,
        "a double-sided back face must be lit as the surface it is: {double:.1} against the \
         mirror's {mirror:.1}, which is the same mesh and the same row's factors turned over — \
         a back face shaded through an unreversed normal has the sun behind it and reads the \
         ambient term"
    );
    assert!(
        shadow_culled < open * DOUBLE_FLOOR_TOLERANCE
            && open < shadow_culled * DOUBLE_FLOOR_TOLERANCE,
        "a single-sided back face must cast no shadow either: the floor where its shadow would \
         fall measures {shadow_culled:.1} against {open:.1} of open lit floor"
    );
    assert!(
        shadow_double * DOUBLE_SHADOW_RATIO < shadow_culled,
        "and a double-sided one must cast one: {shadow_double:.1} under it against \
         {shadow_culled:.1} under the culled quad, which is a caster the shadow pass dropped"
    );
    assert!(
        shadow_mirror * DOUBLE_SHADOW_RATIO < shadow_culled,
        "there must be a shadow pass at all: the mirror's front face is towards the sun and \
         measures {shadow_mirror:.1} under it against {shadow_culled:.1}, so a frame with no \
         shadows in it would satisfy the claim above"
    );
    assert!(
        open > background + DOUBLE_LIT_FLOOR,
        "the lit bands are lit floor and not an empty frame: {open:.1} against a background of \
         {background:.1}, so there is nothing here for a quad or a shadow to be visible in"
    );
}

/// The anti-vacuity floor for [`Scene::SpecularAa`].
///
/// [`MIN_COLORS_ALPHA_MASK`]'s reason at this frame's own scale: two bands of a
/// conductor under one sun are a continuum of levels, and radv counts 690
/// distinct colours in this frame against lavapipe's 695. The floor sits far
/// below both because what it separates is a drawn plate from a cleared frame
/// or a flat quad; *which* band holds what is
/// [`the_corrugation_is_regularised_and_the_flat_band_is_not_touched`]'s claim.
///
/// [`the_corrugation_is_regularised_and_the_flat_band_is_not_touched`]: fn@the_corrugation_is_regularised_and_the_flat_band_is_not_touched
const MIN_COLORS_SPECULAR_AA: usize = 128;

/// How many pixels of the frame one world unit of [`Scene::SpecularAa`]'s plate
/// is.
///
/// The frame's half height in pixels over the world half height the camera
/// covers at the plate — `screenshot`'s `SPECULAR_HALF_HEIGHT`, which is one,
/// and `specular_camera` derives its field of view from exactly that. So a
/// plate coordinate is a pixel by one multiplication and nothing here has to
/// re-derive a projection.
const SPECULAR_PIXELS_PER_UNIT: f32 = EXTENT.1 as f32 / 2.0;

/// Where a point on [`Scene::SpecularAa`]'s plate lands in the frame.
///
/// [`alpha_pixel`]'s flip for [`alpha_pixel`]'s reason — the camera looks down
/// `-Y` with `+Z` up, so world `+X` is the frame's left and world `+Z` its top
/// — and no lift, because this scene's only geometry *is* the plate and the
/// projection is derived from its own distance.
fn specular_pixel(x: f32, z: f32) -> (u32, u32) {
    let column = EXTENT.0 as f32 / 2.0 - x * SPECULAR_PIXELS_PER_UNIT;
    let row = EXTENT.1 as f32 / 2.0 - z * SPECULAR_PIXELS_PER_UNIT;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "both bands are inside the frame, which the band reader asserts"
    )]
    (column as u32, row as u32)
}

/// Half the size of each of [`Scene::SpecularAa`]'s two bands, in pixels.
///
/// **Wide, and that is the measurement rather than a framing choice.** What the
/// corrugated band is read for is the *distribution* of one population — its
/// maximum over its mean — and a firefly is by definition rare, so a block of a
/// few dozen pixels would report whichever streaks happened to fall in it. This
/// covers 176 of the plate's own 186 columns and half the band's depth, which
/// is 10912 pixels — and 176 is 22 whole periods of the corrugation, so the
/// block holds the same number of each of the eight phases and its mean is not
/// a function of where it was cut.
const SPECULAR_BAND: (u32, u32) = (88, 31);

/// Where each band's centre is on the plate: the corrugated one `+Z` of the
/// seam and the flat control one `-Z` of it, both on the frame's axis.
///
/// The midpoint of a band's own depth — the mean of `screenshot`'s
/// `SPECULAR_BAND_INNER_Z` and `SPECULAR_BAND_OUTER_Z` — so with
/// [`SPECULAR_BAND`]'s depth the block leaves the same margin of unread plate
/// at the seam as at the outer edge, and neither band can reach the row where
/// the two bands' normals meet.
const SPECULAR_BAND_Z: f32 = 0.468_75;

/// Where [`the_corrugation_is_regularised_and_the_flat_band_is_not_touched`]
/// reads the frame's background, and how big that block is.
///
/// Outside the plate's own half width on the near side of the frame — see
/// `screenshot`'s `SPECULAR_PLATE_HALF_X`, which leaves 35 clear columns on
/// each side. It is the level the control band has to stand above for that
/// band's brightness to mean "the lobe reached here" rather than "something was
/// drawn".
///
/// [`the_corrugation_is_regularised_and_the_flat_band_is_not_touched`]: fn@the_corrugation_is_regularised_and_the_flat_band_is_not_touched
const SPECULAR_BACKGROUND_X: f32 = 1.28;

/// The block that background level is read over.
const SPECULAR_BACKGROUND_BAND: (u32, u32) = (5, 60);

/// The most the corrugated band's brightest pixel may exceed its mean.
///
/// **This is the fireflies, and it is the number specular antialiasing is
/// about.** A lobe sampled once per pixel where its peak is a tenth of a pixel
/// wide reports whatever the pixel centre happened to land on, so the band is a
/// scatter of bright spikes over a dark floor and its maximum runs far ahead of
/// its mean. Widening the lobe by the variance the pixel could not resolve is
/// what pulls the two together.
///
/// **Swept on both drivers before it was fixed here.** With the kernel landed
/// the ratio is **1.52 on radv and 1.52 on lavapipe**; with `mesh.slang`'s
/// `SPECULAR_AA_KAPPA` forced to zero — the mechanism switched off and nothing
/// else changed — it is **1.86 and 1.85**; with the kernel added to `alpha`
/// instead of to `alpha2`, which is the same idea in the wrong space, **1.78
/// and 1.77**. This bound sits between the measurement and the nearest of
/// those, with about eight per cent of margin either way.
const SPECULAR_FIREFLY_BOUND: f32 = 1.64;

/// The least the corrugated band's mean brightness may be.
///
/// **The energy claim, and it is a floor rather than a window because the
/// measurement is not monotonic in the kernel.** An undersampled lobe loses the
/// energy its peaks carried between the samples, so regularising the band does
/// not conserve its measured mean — it *raises* it, by four fifths here — while
/// over-widening throws the highlight away again and lowers it. The mean is
/// therefore highest near the kernel the paper asks for, and a floor is the
/// shape of check that says so: too little widening and too much both fall
/// under it.
///
/// **Swept on both drivers.** Landed, the mean is **147.3 on radv and 147.1 on
/// lavapipe**. With `SPECULAR_AA_KAPPA` at zero it is **81.1 and 81.2**; with
/// `SPECULAR_AA_SIGMA_PX` doubled — the over-blur, which the ratio above cannot
/// see because a blurred band has no spikes at all — **121.3 and 121.4**; with
/// the kernel in `alpha`'s space **117.2 and 117.0**; and with the kernel's
/// first `dot` replaced by a constant, **102.0 and 102.1**. This floor sits
/// about ten per cent over the highest of those and nine per cent under the
/// landed pair.
const SPECULAR_BAND_MEAN_FLOOR: f32 = 134.0;

/// The band the flat control band's mean brightness must land in.
///
/// **The control claim: a surface whose normal does not vary pays nothing.**
/// `mesh.slang`'s `specular_aa_kernel` returns exactly zero on this quad — one
/// normal at all four corners interpolates to that same normal, both
/// derivatives are exactly zero, and `min` of zero is zero — so `alpha2 + 0.0`
/// is the `alpha2` the shading used before the kernel existed.
///
/// **It was checked as byte equality and not only as this window.** The same
/// frame rendered against a build with `SPECULAR_AA_KAPPA` at zero differs in
/// rows 11 to 90 and in no other row of the image: the corrugated band alone,
/// with this band and the background identical channel for channel.
///
/// **And the window is not vacuous, which is the harder half.** The band is on
/// the lobe's shoulder rather than at its peak or on its floor — see
/// `screenshot`'s `SPECULAR_CONTROL_OFFSET` — so its level is a function of
/// `alpha2` and moves when `alpha2` does. A build whose kernel ignored the
/// derivative and returned a constant reads **114.6 on both drivers** here
/// against the landed **110.6 on both**, which is what says this window would
/// catch a regularisation that leaked onto flat geometry — and it is why the
/// window is only a few levels wide. It can afford to be: this band is the same
/// number on every rasteriser the scene has been drawn on, radv, lavapipe and
/// the browser gate's SwiftShader alike.
const SPECULAR_CONTROL_MEAN: std::ops::RangeInclusive<f32> = 106.0..=113.0;

/// How far the control band must stand above the frame's background.
///
/// The anti-vacuity floor under [`SPECULAR_CONTROL_MEAN`]: a window around a
/// number says nothing if the number is the clear colour. Landed, the band
/// reads 110.6 against a background of 37.0 on radv and 37.3 on lavapipe, so
/// the two are separated by three times rather than by this.
const SPECULAR_CONTROL_RATIO: f32 = 2.0;

/// The mean and the maximum of one band of [`Scene::SpecularAa`]'s plate.
///
/// Both out of one walk, because the claim is the *ratio* between them and two
/// loops over one block are two loops that will not agree. The per-pixel value
/// is [`block_brightness`]' — the mean of the three channels — which is the
/// level this plate's near-neutral tint carries in all three.
fn specular_band(image: &Image, centre: (u32, u32), half: (u32, u32)) -> (f32, f32) {
    let mut total = 0.0f32;
    let mut peak = 0.0f32;
    let mut count = 0u32;
    for (x, y) in block_pixels(centre, half) {
        let pixel = image.pixel(x, y).expect("inside the frame");
        let level = (f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2])) / 3.0;
        total += level;
        peak = peak.max(level);
        count += 1;
    }
    assert!(count > 0, "an empty block measures nothing");
    (total / count as f32, peak)
}

/// [`Scene::SpecularAa`]'s claim: **the corrugated band's fireflies are gone,
/// its energy is not, and the flat band beside it was not touched.**
///
/// Three bands of one frame, one material, one lobe. The lighting plan
/// (`docs/rendering.md`) is the argument; `mesh.slang`'s `specular_aa_kernel`
/// is the mechanism.
///
/// * **The corrugated band.** Its maximum over its mean must be under
///   [`SPECULAR_FIREFLY_BOUND`]. That band's authored normal turns by
///   `screenshot`'s `SPECULAR_SWING` every strip and a strip is two pixels
///   wide, so at this material's roughness the lobe's peak is a fraction of a
///   pixel across and which pixels find it is a lottery — the definition of a
///   firefly, and the one aliasing
///   the antialiasing ladder cannot reach, because no coverage
///   filter can average a signal the shading invented.
/// * **Its energy.** The same band's mean must clear
///   [`SPECULAR_BAND_MEAN_FLOOR`]. Without it the first claim is satisfied by
///   any frame that lost the highlight altogether: a lobe widened to nothing
///   has no spikes either, which is exactly what a doubled filter width
///   produces and what the floor refuses.
/// * **The flat band.** Its mean must land inside [`SPECULAR_CONTROL_MEAN`] and
///   stand [`SPECULAR_CONTROL_RATIO`] clear of the frame's background. This is
///   the half that says regularisation costs an unregularised surface nothing:
///   same material, same lobe, same sun, and a normal that does not vary.
///
/// # Each of these was watched go red
///
/// Not argued — run, on radv, with `mesh.slang` sabotaged one change at a time,
/// the artifacts regenerated and this scene alone drawn. Each quoted number is
/// what that build measured.
///
/// **`SPECULAR_AA_KAPPA` forced to zero** — the kernel computed and clamped to
/// nothing, so `alpha2 + 0.0` is the old `alpha2` everywhere: the corrugated
/// band reads 1.86 against this bound's 1.64 and a mean of 81.1 under the
/// floor's 134.0. The control band and the background do not move at all — the
/// two frames are equal channel for channel outside rows 11 to 90 — which is
/// what says those two are evidence about something else.
///
/// **`SPECULAR_AA_SIGMA_PX` doubled** — the paper's half-pixel filter widened to
/// a whole one, so the kernel is four times what it should be: the ratio falls
/// to 1.27, *passing* the first claim, and the mean falls to 121.3 and fails the
/// floor. Over-blur has no fireflies in it; the energy is the only claim that
/// can see it.
///
/// **The kernel added to `alpha` rather than to `alpha2`** — the same variance
/// in the wrong space, so almost none of the widening survives the squaring:
/// 1.78 against the bound's 1.64.
///
/// **`specular_aa_kernel`'s first `dot` replaced by `1.0`** — the
/// regularisation leaking onto flat geometry and the corrugation over-filtered
/// at the same time. The corrugated band's mean fires first at 102.0; with that
/// claim held aside the control one fires on its own, "the flat band means
/// 114.6, outside 106.0..=113.0".
///
/// # And one this reader does not see
///
/// **The paper's factor of two dropped** — `min(variance, KAPPA)`, a kernel at
/// half strength — reads 1.61 against the bound's 1.64 and a mean of 148.7,
/// inside both claims; only the golden (mismatch on radv) and
/// `crcbl_shaders::mesh`'s `the_specular_antialiasing_kernel_is_spelled_the_same_way`,
/// which holds that factor byte for byte, go red. The bound is not tightened
/// onto it: 1.52 to 1.61 is the whole gap, and a bound inside it is one a
/// second rasteriser could not be trusted to clear.
fn the_corrugation_is_regularised_and_the_flat_band_is_not_touched(image: &Image) {
    let (corrugated, spike) =
        specular_band(image, specular_pixel(0.0, SPECULAR_BAND_Z), SPECULAR_BAND);
    let (control, _) = specular_band(image, specular_pixel(0.0, -SPECULAR_BAND_Z), SPECULAR_BAND);
    let (background, _) = specular_band(
        image,
        specular_pixel(SPECULAR_BACKGROUND_X, 0.0),
        SPECULAR_BACKGROUND_BAND,
    );
    let ratio = spike / corrugated;

    eprintln!(
        "crcbl render e2e: specular aa — the corrugated band means {corrugated:.1} and peaks \
         at {spike:.1}, a ratio of {ratio:.2}; the flat band means {control:.1} against a \
         background of {background:.1}"
    );

    assert!(
        ratio <= SPECULAR_FIREFLY_BOUND,
        "the corrugated band's lobe must be widened by the variance the pixel could not \
         resolve: it peaks at {spike:.1} over a mean of {corrugated:.1}, a ratio of \
         {ratio:.2} against {SPECULAR_FIREFLY_BOUND:.2} — which is a band of fireflies, so \
         the regularisation reached nothing"
    );
    assert!(
        corrugated >= SPECULAR_BAND_MEAN_FLOOR,
        "and widening it must not have thrown the highlight away: the band means \
         {corrugated:.1}, under {SPECULAR_BAND_MEAN_FLOOR:.1} — which is where both a lobe \
         that was never widened and one blurred into a flat grey land, and the ratio above \
         passes for the second of them"
    );
    assert!(
        SPECULAR_CONTROL_MEAN.contains(&control),
        "a surface whose normal does not vary must shade exactly as it did: the flat band \
         means {control:.1}, outside {SPECULAR_CONTROL_MEAN:?} — so the kernel is firing \
         where both screen-space derivatives of the normal are zero"
    );
    assert!(
        control > background * SPECULAR_CONTROL_RATIO,
        "and that band has to be lit by the lobe for its level to say anything: {control:.1} \
         against a background of {background:.1}, which is a control band measuring the \
         clear colour"
    );
}

/// **glTF's `doubleSided`**, drawn.
///
/// The golden is the picture that was reviewed and it cannot be the evidence:
/// a frame that drew the back face without reversing its normal is still three
/// quads over a floor, and a reader cannot tell it from a working one by
/// looking. [`the_double_sided_quad_is_drawn_lit_and_casts_a_shadow`] is what
/// tells them apart.
///
/// [`the_double_sided_quad_is_drawn_lit_and_casts_a_shadow`]: fn@the_double_sided_quad_is_drawn_lit_and_casts_a_shadow
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_double_sided_scene_draws_its_back_face_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::DoubleSided,
        "double_sided",
        EXTENT,
        MIN_COLORS_DOUBLE_SIDED,
        the_double_sided_quad_is_drawn_lit_and_casts_a_shadow,
    );
}

/// The double-sided scene on both geometry paths — see
/// [`draw_scene_on_every_geometry_path`].
///
/// The claim this arm carries that no other scene's does: a cull mode is a
/// *pipeline* state, so the twin the mesh-shader path builds is a mesh pipeline
/// and the twin the raster path builds is a vertex one — two objects built from
/// two different stages, and only byte equality says they rasterise the same
/// side of the same triangles. The cluster's own normal cone is the other half:
/// it points away from this camera, and a path that read it would drop the quad
/// entirely on one side of the comparison.
///
/// [`draw_scene_on_every_geometry_path`]: fn@draw_scene_on_every_geometry_path
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_double_sided_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path(
        Scene::DoubleSided,
        "double_sided",
        MIN_COLORS_DOUBLE_SIDED,
        the_double_sided_quad_is_drawn_lit_and_casts_a_shadow,
    );
}

/// **Specular antialiasing by roughness regularisation**, drawn.
///
/// The golden is the picture that was reviewed;
/// [`the_corrugation_is_regularised_and_the_flat_band_is_not_touched`] is the
/// evidence, on [`the_alpha_mask_scene_cuts_its_plate_and_matches_its_golden`]'s
/// terms: a frame with the kernel switched off is still a corrugated plate under
/// a sun and a reader cannot tell the two apart by looking.
///
/// [`the_corrugation_is_regularised_and_the_flat_band_is_not_touched`]: fn@the_corrugation_is_regularised_and_the_flat_band_is_not_touched
/// [`the_alpha_mask_scene_cuts_its_plate_and_matches_its_golden`]: fn@the_alpha_mask_scene_cuts_its_plate_and_matches_its_golden
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_specular_aa_scene_regularises_its_corrugation_and_matches_its_golden() {
    draw_scene_and_match_its_golden_measuring(
        Scene::SpecularAa,
        "specular_aa",
        EXTENT,
        MIN_COLORS_SPECULAR_AA,
        the_corrugation_is_regularised_and_the_flat_band_is_not_touched,
        ClaimFrame::ASecondOneUnderTheClamp,
    );
}

/// The specular-antialiasing scene on both geometry paths — see
/// [`draw_scene_on_every_geometry_path`].
///
/// The claim this arm carries that no other scene's does: this is the only
/// fixture in the tree whose mesh is authored here rather than in
/// `crcbl_shaders::mesh`, so its cluster runs and its index buffer are two
/// hand-written descriptions of one surface. Byte equality between the paths is
/// what says they describe the same triangles in the same order — a cluster
/// whose triangle count was in strips rather than in triangles draws half of
/// itself on the mesh path and all of itself on the other.
///
/// [`draw_scene_on_every_geometry_path`]: fn@draw_scene_on_every_geometry_path
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_specular_aa_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path_measuring(
        Scene::SpecularAa,
        "specular_aa",
        MIN_COLORS_SPECULAR_AA,
        the_corrugation_is_regularised_and_the_flat_band_is_not_touched,
        ClaimFrame::ASecondOneUnderTheClamp,
    );
}
