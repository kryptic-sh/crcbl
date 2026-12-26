//! Local spot-light and point-light shadow scenes, held to their
//! goldens and cross-path parity.

use crcbl::screenshot::Scene;
use crcbl_golden::Image;

use super::{
    EXTENT, block_brightness, draw_scene_and_match_its_golden, draw_scene_on_every_geometry_path,
};

/// The anti-vacuity floor for [`Scene::SpotShadow`].
///
/// A cone on a floor with a lit pyramid in it and a shadow behind it, so the
/// count runs well past [`MIN_COLORS_SPOT`]'s frame — this floor is the same
/// number for the same reason: it separates "the cone contributed nothing" from
/// a working frame and stops there, because *where* the dark region is is
/// [`the_caster_darkens_the_floor_behind_it_and_not_beside_it`]'s claim.
///
/// [`the_caster_darkens_the_floor_behind_it_and_not_beside_it`]: fn@the_caster_darkens_the_floor_behind_it_and_not_beside_it
const MIN_COLORS_SPOT_SHADOW: usize = 48;

/// The half-extent of each band [`Scene::SpotShadow`] is measured over, in
/// pixels.
///
/// Small enough that the band stays inside the region it names — the shadow is
/// about 19 pixels wide where it is sampled, and the lit floor beside it is
/// bounded by the pool's own edge — and large enough that PCF's several-texel
/// gradient and a driver's dither average out.
const SPOT_SHADOW_BAND: (u32, u32) = (6, 6);

/// Where [`Scene::SpotShadow`]'s shadow falls, in pixels.
///
/// `crcbl::screenshot`'s camera looks straight down from `SPOT_SHADOW_CAMERA_UP`
/// with `+Z` at the top of the frame, and the light is at
/// `SPOT_SHADOW_LIGHT_AT` — up and towards `+Z` — so the shadow falls towards
/// `-Z`, which is *down* the frame. The caster's own image ends about 26 pixels
/// below the centre and its shadow reaches about 92; this sits between the two,
/// on the frame's vertical axis where the shadow is widest.
const SPOT_SHADOW_DARK_AT: (u32, u32) = (EXTENT.0 / 2, EXTENT.1 / 2 + 42);

/// Its mirror image across the cone's axis: the same distance from the frame's
/// centre, on the side the light comes from.
///
/// **The same distance is the point.** Everything that varies over the pool —
/// the falloff, the cone's own ramp, Lambert — is a function of distance from
/// the cone's axis, so a band at the same distance has every one of those terms
/// at the same value and differs from the dark band in exactly one thing.
const SPOT_SHADOW_LIT_AT: (u32, u32) = (EXTENT.0 / 2, EXTENT.1 / 2 - 42);

/// And beside the caster: level with the shadow, across the frame, still inside
/// the pool.
///
/// What this refuses that the mirror does not is a frame that is simply darker
/// towards the bottom — a vignette, a wrong normal on the floor, a cone aimed a
/// little short. Each of those darkens a whole row and this band is in the same
/// row as the shadow.
const SPOT_SHADOW_SIDE_AT: (u32, u32) = (EXTENT.0 / 2 + 36, EXTENT.1 / 2 + 42);

/// How much brighter the lit bands must be than the shadowed one.
///
/// A ratio rather than a difference, for the reason `crcbl-vk`'s shadow suite
/// gives: what survives Lambert, the falloff, the cone and the tonemap is which
/// side leads, and by how much in proportion. Well above the few per cent the
/// other shading terms move across the pool and far below the several times a
/// real shadow produces.
const SPOT_SHADOW_RATIO: f32 = 1.5;

/// How far above the clear the lit half of the pool must measure.
///
/// The anti-vacuity half of the two ratios above: a frame that drew nothing has
/// every band equal to the clear, and two ratios between equal numbers say
/// nothing at all.
const SPOT_SHADOW_LIT_FLOOR: f32 = 10.0;

/// The anti-vacuity floor for [`Scene::PointShadow`].
///
/// [`MIN_COLORS_SPOT_SHADOW`]'s number for its reason: a floor lit by one
/// punctual light with two casters on it runs well past this, and what the floor
/// separates is "the light contributed nothing" from a working frame. *Where* the
/// two dark regions are is
/// [`each_caster_darkens_its_own_side_of_the_point_light`]'s claim.
///
/// [`each_caster_darkens_its_own_side_of_the_point_light`]: fn@each_caster_darkens_its_own_side_of_the_point_light
const MIN_COLORS_POINT_SHADOW: usize = 48;

/// How many pixels of the frame one world unit of [`Scene::PointShadow`]'s floor
/// is.
///
/// The camera looks straight down from `POINT_CAMERA_UP` with a 60° vertical
/// field of view, so the frame's short half-axis covers `up * tan(30°)` of floor
/// and a pixel is that over half the frame's height. Written as a constant
/// because every band below is placed in world units and converted here — a band
/// named in pixels alone is one nobody can check against the scene.
const POINT_PIXELS_PER_UNIT: f32 = (EXTENT.1 as f32 / 2.0) / (2.2 * 0.577_350_3);

/// Where a point on [`Scene::PointShadow`]'s floor lands in the frame.
///
/// **World `+X` is the frame's left and world `+Z` is its top.** The camera looks
/// down `-Y` with `+Z` up, and a right-handed basis built from those two puts
/// screen-right at `-X`: `cross((0,-1,0), (0,0,1))` is `(-1,0,0)`. Same flip, and
/// the same reason, as `crcbl-vk`'s spot suite records.
fn point_pixel(x: f32, z: f32) -> (u32, u32) {
    let column = EXTENT.0 as f32 / 2.0 - x * POINT_PIXELS_PER_UNIT;
    let row = EXTENT.1 as f32 / 2.0 - z * POINT_PIXELS_PER_UNIT;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "every band below is inside the frame, which the block reader asserts"
    )]
    (column as u32, row as u32)
}

/// How far out along its own axis each of [`Scene::PointShadow`]'s shadows is
/// measured, in world units.
///
/// `screenshot`'s `POINT_CASTER_AT` is `0.6` and `POINT_LIGHT_UP` is `0.5`, so a
/// caster of height `0.27` throws its shadow from about `0.5` out to about `1.3`.
/// This sits in the middle of that and past the caster's own image, which the
/// camera magnifies out to about `0.7`.
///
/// **It is also past `POINT_LIGHT_UP`**, which is what puts it on a *side* face
/// of the light's map rather than on the `-Y` face under the light — the whole
/// reason this scene can tell a face selection apart from a fixed face.
const POINT_SHADOW_AT: f32 = 1.0;

/// The half-extent of each band [`Scene::PointShadow`] is measured over, in
/// pixels.
///
/// The shadow is about 30 pixels wide where it is sampled and its mirror is open
/// floor, so a band this size stays inside both while averaging over PCF's
/// several-texel gradient and a driver's dither.
const POINT_SHADOW_BAND: (u32, u32) = (6, 6);

/// How much brighter a lit band must be than the shadowed one it mirrors.
///
/// [`SPOT_SHADOW_RATIO`]'s number for its reason: what survives Lambert, the
/// falloff and the tonemap is which side leads and by how much in proportion. The
/// two bands are the same distance from the light, so every term but the shadow
/// has the same value in both.
const POINT_SHADOW_RATIO: f32 = 1.5;

/// The shadows plan's (`docs/rendering.md`) **shadowed spot**, drawn — the
/// first light in this engine other than the sun that occludes.
///
/// The golden is not the evidence and cannot be: a spot whose shadow lookup
/// always returned "lit" draws [`Scene::SpotShadow`] as an evenly lit pool with a
/// pyramid in it, which is a perfectly ordinary picture, and one that always
/// returned "shadowed" draws a pool that is uniformly dim. Both would be blessed
/// without comment. [`the_caster_darkens_the_floor_behind_it_and_not_beside_it`]
/// is what tells the three apart, and `crcbl-vk`'s
/// `a_spots_shadow_follows_its_caster` is what says the dark region is this
/// caster's rather than a fixed patch.
///
/// [`the_caster_darkens_the_floor_behind_it_and_not_beside_it`]: fn@the_caster_darkens_the_floor_behind_it_and_not_beside_it
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_spot_shadow_scene_draws_its_shadow_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::SpotShadow,
        "spot_shadow",
        EXTENT,
        MIN_COLORS_SPOT_SHADOW,
        the_caster_darkens_the_floor_behind_it_and_not_beside_it,
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_spot_shadow_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path(
        Scene::SpotShadow,
        "spot_shadow",
        MIN_COLORS_SPOT_SHADOW,
        the_caster_darkens_the_floor_behind_it_and_not_beside_it,
    );
}

/// [`Scene::SpotShadow`]'s claim: **the floor is dark where the caster blocks
/// the light and lit where it does not**.
///
/// Three bands of the same frame, all inside the cone's pool and all on the
/// floor, and the claim is the relation between them rather than any absolute
/// colour — which is what survives Lambert, the falloff, the cone and the
/// tonemap:
///
/// * `SPOT_SHADOW_DARK_AT` is the floor just behind the caster, where the light
///   comes from `+Z` at 45° and the pyramid stands between. It must be the
///   darkest of the three.
/// * `SPOT_SHADOW_LIT_AT` is its mirror image on the far side, the same distance
///   from the frame's centre and the same distance from the cone's axis. It must
///   be unmistakably brighter.
/// * `SPOT_SHADOW_SIDE_AT` is beside the caster, level with the shadow but
///   across the frame, where nothing is between the light and the floor.
///
/// **The mirror is what makes it evidence.** A shadow lookup that always returned
/// "shadowed" darkens all three equally and fails the ratio; one that always
/// returned "lit" leaves all three equal and fails it the other way. A vignette,
/// a wrong normal or a cone aimed slightly off darkens one *side* of the frame,
/// which the third band refuses — it is level with the dark band and equally far
/// from the cone's axis, so nothing that varies with position alone can separate
/// the two.
fn the_caster_darkens_the_floor_behind_it_and_not_beside_it(image: &Image) {
    let dark = block_brightness(image, SPOT_SHADOW_DARK_AT, SPOT_SHADOW_BAND);
    let lit = block_brightness(image, SPOT_SHADOW_LIT_AT, SPOT_SHADOW_BAND);
    let side = block_brightness(image, SPOT_SHADOW_SIDE_AT, SPOT_SHADOW_BAND);
    eprintln!(
        "crcbl render e2e: spot shadow — behind the caster {dark:.1}, mirrored {lit:.1}, \
         beside it {side:.1}"
    );
    assert!(
        dark * SPOT_SHADOW_RATIO < lit,
        "the floor behind the caster must be unmistakably darker than its mirror across the \
         pool: {dark:.1} against {lit:.1}, which is not a shadow"
    );
    assert!(
        dark * SPOT_SHADOW_RATIO < side,
        "and darker than the floor beside it at the same distance from the cone's axis: \
         {dark:.1} against {side:.1} — a frame that is merely dim on one side satisfies the \
         first claim and not this one"
    );
    // The lit bands are lit *floor*, not a black frame the shadow is invisible
    // against. Without this the two ratios above are satisfiable by a scene that
    // drew nothing at all.
    let clear = block_brightness(image, (2, 2), (2, 2));
    assert!(
        lit > clear + SPOT_SHADOW_LIT_FLOOR,
        "the lit half of the pool measures {lit:.1} against a clear of {clear:.1}, so there \
         is no lit floor here for a shadow to be a shadow against"
    );
}

/// The **shadowed point light**, drawn — one light occluding in two directions
/// at once.
///
/// The golden is not the evidence and cannot be, on
/// [`the_spot_shadow_scene_draws_its_shadow_and_matches_its_golden`]'s terms and
/// one more: a point light's map is six tiles selected between per fragment, so a
/// frame in which five of the six selections are wrong still has a shadow in it —
/// the one under whichever face happens to be picked.
/// [`each_caster_darkens_its_own_side_of_the_point_light`] is what tells those
/// apart, because it asserts two shadows on two faces and the lit floor mirroring
/// each.
///
/// [`the_spot_shadow_scene_draws_its_shadow_and_matches_its_golden`]: fn@the_spot_shadow_scene_draws_its_shadow_and_matches_its_golden
/// [`each_caster_darkens_its_own_side_of_the_point_light`]: fn@each_caster_darkens_its_own_side_of_the_point_light
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_point_shadow_scene_draws_both_of_its_shadows_and_matches_its_golden() {
    draw_scene_and_match_its_golden(
        Scene::PointShadow,
        "point_shadow",
        EXTENT,
        MIN_COLORS_POINT_SHADOW,
        each_caster_darkens_its_own_side_of_the_point_light,
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_point_shadow_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path(
        Scene::PointShadow,
        "point_shadow",
        MIN_COLORS_POINT_SHADOW,
        each_caster_darkens_its_own_side_of_the_point_light,
    );
}

/// [`Scene::PointShadow`]'s claim: **each caster darkens the floor on its own
/// side of the light, and the opposite side stays lit** — which is one light
/// occluding through two different faces of its map.
///
/// Four bands of the same frame, all on the floor and all
/// [`POINT_SHADOW_AT`] from the light's axis, so the falloff and Lambert have the
/// same value in every one of them and the only thing that can separate them is
/// the shadow:
///
/// * `+X`, behind the caster at `POINT_CASTER_AT` — dark, and it is the `+X` face
///   of the light's map that says so.
/// * `-X`, its mirror — lit, because nothing stands on that side.
/// * `-Z`, behind the second caster — dark, through the `-Z` face.
/// * `+Z`, its mirror — lit.
///
/// **The pairing across faces is what makes it evidence about face selection.** A
/// lookup wired to one fixed face darkens one of the two shadow bands and lights
/// the other, which no single-shadow scene can see: the `-Z` receiver projected
/// through the `+X` face's matrix is behind that face's near plane, the shader
/// takes its "outside the map" path, and the floor there comes back fully lit. A
/// lookup that always returned "shadowed" darkens all four and fails both ratios;
/// one that always returned "lit" leaves all four equal and fails them the other
/// way.
fn each_caster_darkens_its_own_side_of_the_point_light(image: &Image) {
    let band = |x: f32, z: f32| block_brightness(image, point_pixel(x, z), POINT_SHADOW_BAND);
    let along_x = band(POINT_SHADOW_AT, 0.0);
    let mirrored_x = band(-POINT_SHADOW_AT, 0.0);
    let along_z = band(0.0, -POINT_SHADOW_AT);
    let mirrored_z = band(0.0, POINT_SHADOW_AT);
    eprintln!(
        "crcbl render e2e: point shadow — +X {along_x:.1} against -X {mirrored_x:.1}; \
         -Z {along_z:.1} against +Z {mirrored_z:.1}"
    );
    assert!(
        along_x * POINT_SHADOW_RATIO < mirrored_x,
        "the floor behind the +X caster must be unmistakably darker than the same distance out \
         on the other side: {along_x:.1} against {mirrored_x:.1}, which is not a shadow"
    );
    assert!(
        along_z * POINT_SHADOW_RATIO < mirrored_z,
        "and the floor behind the -Z caster must be darker than its own mirror: {along_z:.1} \
         against {mirrored_z:.1} — a frame that has the first shadow and not this one is a \
         frame whose face selection is stuck on one face"
    );
    // Both lit bands are lit *floor*, not a black frame the shadows are
    // invisible against. Without this the two ratios are satisfiable by a scene
    // that drew nothing at all.
    let clear = block_brightness(image, (2, 2), (2, 2));
    for (name, lit) in [("-X", mirrored_x), ("+Z", mirrored_z)] {
        assert!(
            lit > clear + SPOT_SHADOW_LIT_FLOOR,
            "the {name} band measures {lit:.1} against a clear of {clear:.1}, so there is no lit \
             floor here for a shadow to be a shadow against"
        );
    }
}
