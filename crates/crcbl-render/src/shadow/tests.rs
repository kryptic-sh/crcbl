use super::filter::FILTERS;
use super::selection::{
    HOLD_RATIO, LEVEL_HOLD_RATIO, WHOLE_CELL_COVERAGE, coverage, level_threshold, map_extent,
    tile_level,
};
use super::*;
use crate::camera::Projection;

fn camera_at(eye: Vec3) -> Camera {
    Camera {
        eye,
        target: eye + Vec3::NEG_Z,
        ..Camera::default()
    }
}

const SUN: Vec3 = Vec3::new(0.4, 0.8, 0.6);

/// The splits must be strictly increasing and must end exactly at the
/// distance shadows are declared to reach.
///
/// A scheme that overshot would leave the last cascade covering geometry the
/// fragment stage has already decided is out of range; one that undershot
/// would leave a lit gap before it.
#[test]
fn the_splits_increase_and_end_at_the_shadow_distance() {
    let splits = Cascades::splits(0.1);
    assert!(
        (splits[CASCADES - 1] - DISTANCE).abs() < 1e-4,
        "the last split is the shadow distance: {splits:?}"
    );
    for window in splits.windows(2) {
        assert!(
            window[1] > window[0],
            "the splits must increase: {splits:?}"
        );
    }
    assert!(splits[0] > 0.0, "a cascade with no reach: {splits:?}");
}

/// **The cascade must actually contain the split it names.**
///
/// This is the assertion that fails if the sphere, the pull-back or the
/// reversed-Z swap is wrong, and it is deliberately about points rather than
/// about the matrix: a point at the edge of the cascade's reach, in every
/// direction, must land inside the unit box with a depth in `0..1`. A
/// projection that mapped everything outside the box would render an empty
/// shadow map, which is the exact failure a golden image cannot see.
#[test]
fn every_point_within_a_cascades_reach_lands_inside_its_box() {
    let camera = camera_at(Vec3::new(3.0, 1.0, -2.0));
    let cascades = Cascades::new(&camera, SUN);
    for (index, matrix) in cascades.view_proj.iter().enumerate() {
        let radius = cascades.far[index];
        for direction in [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::ONE.normalize(),
        ] {
            // Just inside the sphere, so the texel snap's half-texel of
            // slack cannot be what carries the point.
            let point = camera.eye + direction * (radius * 0.98);
            let clip = *matrix * point.extend(1.0);
            let ndc = clip.xyz() / clip.w;
            assert!(
                ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0,
                "cascade {index} does not cover {direction:?}: ndc {ndc:?}"
            );
            assert!(
                (0.0..=1.0).contains(&ndc.z),
                "cascade {index} puts {direction:?} outside its depth range: ndc {ndc:?}"
            );
        }
    }
}

/// Reversed-Z, stated as the only thing that distinguishes it: a point
/// nearer the light gets the **larger** depth.
///
/// The whole shadow comparison is `Greater`, so a matrix that mapped depth
/// the conventional way would invert every shadow in the scene — lighting
/// exactly what it should darken, which reads as a bug in the light
/// direction rather than in the projection.
#[test]
fn a_caster_nearer_the_light_gets_the_larger_depth() {
    let camera = camera_at(Vec3::ZERO);
    let cascades = Cascades::new(&camera, SUN);
    let to_light = SUN.normalize();
    let matrix = cascades.view_proj[0];
    let near_light = (matrix * (to_light * 2.0).extend(1.0)).z;
    let far_light = (matrix * (to_light * -2.0).extend(1.0)).z;
    assert!(
        near_light > far_light,
        "reversed-Z: {near_light} must exceed {far_light}"
    );
}

/// **Rotating the camera must not change a cascade at all**, which is the
/// property the sphere buys and the reason it is a sphere.
///
/// A box fitted to the split's view frustum would fail this outright, and
/// the visible consequence is a shadow edge crawling across a wall while the
/// player turns on the spot.
#[test]
fn turning_on_the_spot_leaves_every_cascade_alone() {
    let eye = Vec3::new(-2.0, 3.0, 5.0);
    let looking_north = Cascades::new(&camera_at(eye), SUN);
    let looking_east = Cascades::new(
        &Camera {
            eye,
            target: eye + Vec3::X,
            ..Camera::default()
        },
        SUN,
    );
    assert_eq!(
        looking_north, looking_east,
        "a cascade must not depend on where the camera looks"
    );
    // And the projection type is not a rotation either: an orthographic
    // camera at the same place gets the same cascades, because only the eye
    // and the near plane are read.
    let orthographic = Cascades::new(
        &camera_at(eye).with_projection(Projection::Orthographic {
            half_height: 4.0,
            near: 0.1,
            far: 50.0,
        }),
        SUN,
    );
    assert_eq!(looking_north, orthographic);
}

/// Sub-texel camera motion must produce a **byte-identical** matrix.
///
/// This is the snap, and it is asserted as equality rather than as "close"
/// on purpose: the shimmer it removes is caused by a difference far smaller
/// than any tolerance a test would pick, so anything short of equality would
/// pass with the snap deleted.
#[test]
fn moving_less_than_one_texel_changes_nothing() {
    let eye = Vec3::new(1.0, 2.0, 3.0);
    let splits = Cascades::splits(0.1);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a tile is a few thousand texels"
    )]
    let texel = 2.0 * splits[0] / TILE as f32;
    let still = Cascades::new(&camera_at(eye), SUN);
    // A tenth of a texel, along an axis the light basis is not parallel to.
    let nudged = Cascades::new(&camera_at(eye + Vec3::X * texel * 0.1), SUN);
    assert_eq!(
        still.view_proj[0], nudged.view_proj[0],
        "a sub-texel move must snap to the same origin"
    );
    // And a move of many texels must *not* — or the assertion above would
    // be passing because the matrix ignores the eye entirely.
    let moved = Cascades::new(&camera_at(eye + Vec3::X * texel * 40.0), SUN);
    assert_ne!(
        still.view_proj[0], moved.view_proj[0],
        "the cascade must follow the camera at all"
    );
}

/// A light straight overhead is the commonest light there is, and it is the
/// one the obvious up vector is parallel to.
#[test]
fn a_light_straight_overhead_still_produces_a_basis() {
    let cascades = Cascades::new(&camera_at(Vec3::ZERO), Vec3::Y);
    for (index, matrix) in cascades.view_proj.iter().enumerate() {
        assert!(
            matrix.to_cols_array().iter().all(|value| value.is_finite()),
            "cascade {index} is not finite under an overhead sun: {matrix:?}"
        );
    }
    // And it is a real projection, not a degenerate one: the origin is
    // inside the box.
    let clip = cascades.view_proj[0] * Vec3::ZERO.extend(1.0);
    let ndc = clip.xyz() / clip.w;
    assert!(ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0 && (0.0..=1.0).contains(&ndc.z));
}

/// The atlas is a grid of equal tiles, and every tile has one of its own.
///
/// **Two tiles sharing an origin is the failure this is here for**: the
/// shadow pass sets a viewport per tile out of `tile_origin` and the shader
/// addresses one out of the same arithmetic, so a collision is two maps
/// written over each other and read as one — a picture, and a plausible one.
#[test]
fn every_tile_of_the_grid_has_an_origin_of_its_own() {
    let (width, height) = atlas_extent();
    assert_eq!(width, TILE * ATLAS_COLUMNS);
    assert_eq!(height, TILE * ATLAS_ROWS);
    let params = Cascades::params();
    #[expect(clippy::cast_precision_loss, reason = "an extent is a few thousand")]
    let expected = [1.0 / width as f32, 1.0 / height as f32];
    assert!((params[0] - expected[0]).abs() < f32::EPSILON);
    assert!((params[1] - expected[1]).abs() < f32::EPSILON);
    assert!(params[2] > 0.0 && params[3] > 0.0, "the bias must bias");

    let origins: Vec<(u32, u32)> = (0..TILES).map(tile_origin).collect();
    for (index, origin) in origins.iter().enumerate() {
        assert!(
            origin.0 + TILE <= width && origin.1 + TILE <= height,
            "tile {index} at {origin:?} runs off a {width}x{height} atlas"
        );
        assert_eq!(
            origins.iter().filter(|other| *other == origin).count(),
            1,
            "tile {index}'s origin {origin:?} is shared with another tile"
        );
    }

    // **The cascades are the first tiles and they are in the top row**,
    // which is the arrangement the sun's goldens were blessed under: cascade
    // `i` rasterises into exactly the texels it did before the grid gained a
    // second row, so a change to the grid's shape leaves them alone.
    for cascade in 0..CASCADES {
        assert_eq!(tile_origin(cascade), (TILE * cascade as u32, 0));
    }
    // And every light tile is past every cascade's, which is the whole of the
    // split.
    for tile in 0..LIGHT_TILES {
        assert!(light_tile(tile) >= CASCADES && light_tile(tile) < TILES);
    }
}

fn spot_at(position: Vec3, direction: Vec3) -> SpotLight {
    SpotLight {
        position,
        radius: 4.0,
        color: Vec3::ONE,
        direction,
        inner_angle: 0.2,
        outer_angle: 0.5,
        fill: false,
    }
}

/// **Reversed-Z, stated as the only thing that distinguishes it**: a caster
/// nearer the light gets the larger depth, the near plane is 1 and the
/// radius is 0.
///
/// The comparison sampler is `Greater` everywhere in this engine, so a
/// matrix built the conventional way round would light exactly what it
/// should darken — which reads as a bug in the cone rather than in the
/// projection, and which no golden can tell from a scene with no occluder.
#[test]
fn a_caster_nearer_a_spot_gets_the_larger_depth() {
    let spot = spot_at(Vec3::new(0.0, 2.0, 0.0), Vec3::NEG_Y);
    let matrix = spot_matrix(&spot);
    let depth_at = |distance: f32| {
        let point = spot.position + Vec3::NEG_Y * distance;
        let clip = matrix * point.extend(1.0);
        (clip.xyz() / clip.w).z
    };
    let near = depth_at(0.5);
    let far = depth_at(3.0);
    assert!(
        near > far,
        "reversed-Z: a caster at 0.5 stores {near} and one at 3.0 stores {far}"
    );
    // And the two ends land where reversed-Z says: the near plane at 1 and
    // the radius at 0. An assertion about the *order* alone would pass on a
    // matrix whose range was 0.4..0.6, which is a map with almost no
    // precision in it.
    assert!(
        (depth_at(PUNCTUAL_NEAR) - 1.0).abs() < 1e-4,
        "the near plane must store 1.0, got {}",
        depth_at(PUNCTUAL_NEAR)
    );
    assert!(
        depth_at(spot.radius).abs() < 1e-4,
        "the radius must store 0.0, got {}",
        depth_at(spot.radius)
    );
    // Every depth in between is inside the range the comparison runs over.
    for step in 1..40u8 {
        let depth =
            depth_at(PUNCTUAL_NEAR + (spot.radius - PUNCTUAL_NEAR) * f32::from(step) / 40.0);
        assert!(
            (0.0..=1.0).contains(&depth),
            "a caster inside the cone stored {depth}, outside 0..1"
        );
    }
}

/// The map covers the cone and stops there: a point on the cone's outer edge
/// is at the frustum's edge, and one well outside it is out of the box.
///
/// A projection wider than the cone spends texels where the light has
/// already fallen to zero; one narrower leaves a ring of the lit pool with
/// no map behind it, which reads as a shadow that stops short of the pool's
/// edge.
#[test]
fn a_spots_map_covers_its_cone_and_no_more() {
    let spot = spot_at(Vec3::new(1.0, 2.0, -1.0), Vec3::new(0.0, -1.0, 0.0));
    let matrix = spot_matrix(&spot);
    let ndc_of = |point: Vec3| {
        let clip = matrix * point.extend(1.0);
        clip.xyz() / clip.w
    };
    // A metre below the light, the cone's outer edge is `tan(outer)` out.
    let drop = 1.0;
    let edge = spot.outer_angle.tan() * drop;
    let on_edge = ndc_of(spot.position + Vec3::new(edge, -drop, 0.0));
    assert!(
        (on_edge.x.abs() - 1.0).abs() < 1e-3,
        "the cone's edge must land on the frustum's, got {on_edge:?}"
    );
    let inside = ndc_of(spot.position + Vec3::new(edge * 0.5, -drop, 0.0));
    assert!(inside.x.abs() < 1.0 && inside.y.abs() < 1.0, "{inside:?}");
    let outside = ndc_of(spot.position + Vec3::new(edge * 1.5, -drop, 0.0));
    assert!(outside.x.abs() > 1.0, "{outside:?}");
    // And behind the light is behind the light: the shader's `clip.w <= 0`
    // guard is what turns this into "lit" rather than a mirrored sample.
    let behind = matrix * (spot.position + Vec3::Y).extend(1.0);
    assert!(
        behind.w <= 0.0,
        "a point behind the spot has w {}",
        behind.w
    );
}

/// A spot pointing straight down is the commonest spot there is, and it is
/// the one the obvious up vector is parallel to.
#[test]
fn a_spot_pointing_straight_down_still_produces_a_basis() {
    let matrix = spot_matrix(&spot_at(Vec3::new(0.0, 3.0, 0.0), Vec3::NEG_Y));
    assert!(
        matrix.to_cols_array().iter().all(|value| value.is_finite()),
        "a spot pointing down produced {matrix:?}"
    );
    let clip = matrix * Vec3::ZERO.extend(1.0);
    let ndc = clip.xyz() / clip.w;
    assert!(ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0 && (0.0..=1.0).contains(&ndc.z));
}

/// **A still spot produces a byte-identical matrix**, which is the stability
/// the cascades need a texel snap for and a spot gets for free.
///
/// Asserted as equality rather than as "close", exactly as the cascades'
/// snap is: shimmer is caused by a difference far below any tolerance a test
/// would pick, so anything short of equality would pass on a matrix that
/// moved every frame. The camera is not in the arithmetic at all, so this is
/// a statement about `spot_matrix`'s inputs and nothing else.
#[test]
fn a_still_spot_produces_the_same_matrix() {
    let spot = spot_at(Vec3::new(0.5, 2.0, -1.5), Vec3::new(0.2, -1.0, 0.1));
    assert_eq!(spot_matrix(&spot), spot_matrix(&spot));
    // And a spot that *moved* does not, or the equality above would be
    // passing because the matrix ignores the light.
    let mut moved = spot;
    moved.position.x += 0.5;
    assert_ne!(spot_matrix(&spot), spot_matrix(&moved));
}

fn point_at(position: Vec3, radius: f32) -> PointLight {
    PointLight {
        position,
        radius,
        color: Vec3::ONE,
        fill: false,
    }
}

/// Whether `point` is inside the frustum `matrix` projects with, on the
/// shader's terms exactly: `mesh.slang`'s `punctual_visibility` refuses a
/// non-positive `w` first and then a point outside the unit box or outside
/// the depth range.
fn inside(matrix: Mat4, point: Vec3) -> bool {
    let clip = matrix * point.extend(1.0);
    if clip.w <= 0.0 {
        return false;
    }
    let ndc = clip.xyz() / clip.w;
    ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0 && (0.0..=1.0).contains(&ndc.z)
}

/// **Each face covers one named direction and none of the other five**,
/// which is the assertion a face indexing mistake cannot survive.
///
/// The six directions are written out here rather than taken from
/// [`face_axis`], and that is the whole point of the test: a table compared
/// against itself passes on any *permutation* of the six, and a permutation
/// is exactly what a wrong convention is. This list is `mesh.slang`'s
/// `point_face` transcribed — it picks a face out of the largest component of
/// the direction from the light, in this order — so a host that built its
/// matrices in another order fails here rather than in a frame where five of
/// the six faces sample somewhere else.
///
/// It is also not "the six matrices differ" or "a caster projects somewhere
/// sensible", both of which pass on any order at all.
#[test]
fn every_face_of_a_point_light_covers_its_own_direction_and_no_other() {
    let light = point_at(Vec3::new(0.5, -1.0, 2.0), 4.0);
    let convention = [
        (0, Vec3::X),
        (1, Vec3::NEG_X),
        (2, Vec3::Y),
        (3, Vec3::NEG_Y),
        (4, Vec3::Z),
        (5, Vec3::NEG_Z),
    ];
    assert_eq!(
        convention.len(),
        POINT_FACES,
        "the convention below has to name every face there is"
    );
    for (face, axis) in convention {
        let towards = light.position + axis * 2.0;
        for other in 0..POINT_FACES {
            let matrix = point_matrix(&light, other);
            assert_eq!(
                inside(matrix, towards),
                other == face,
                "a caster at {towards:?} is {axis:?} of the light, which is face {face}, \
                 and face {other}'s matrix {} it",
                if other == face {
                    "does not cover"
                } else {
                    "covers"
                }
            );
        }
    }
}

/// **The six faces leave no direction uncovered**, which is the other half:
/// a set of matrices that each covered only their own axis and nothing
/// between them would pass the test above and leave a shadow with holes in
/// it wherever the light shines diagonally.
///
/// A spiral of directions rather than the six axes, because the axes are the
/// case that cannot fail — the corners between three faces are where a field
/// of view narrower than 90° stops reaching.
#[test]
fn the_six_faces_between_them_cover_every_direction() {
    let light = point_at(Vec3::new(-2.0, 0.5, 1.0), 6.0);
    let matrices: Vec<Mat4> = (0..POINT_FACES)
        .map(|face| point_matrix(&light, face))
        .collect();
    for step in 0..512u32 {
        // A Fibonacci spiral: `z` walks the range and the angle turns by the
        // golden ratio, which spreads the samples over the sphere rather than
        // clustering them at its poles the way a latitude/longitude grid
        // does.
        let fraction = (f64::from(step) + 0.5) / 512.0;
        let z = 1.0 - 2.0 * fraction;
        let radius = (1.0 - z * z).max(0.0).sqrt();
        let angle = std::f64::consts::PI * (3.0 - 5.0f64.sqrt()) * f64::from(step);
        #[expect(clippy::cast_possible_truncation, reason = "a direction is an f32")]
        let direction = Vec3::new(
            (radius * angle.cos()) as f32,
            (radius * angle.sin()) as f32,
            z as f32,
        );
        let caster = light.position + direction * 3.0;
        let covered = matrices
            .iter()
            .filter(|matrix| inside(**matrix, caster))
            .count();
        assert!(
            covered >= 1,
            "no face covers a caster {direction:?} from the light, so a shadow cast that \
             way would be missing"
        );
    }
}

/// **Reversed-Z on a face**, stated as the only thing that distinguishes it,
/// and checked on every face rather than on one: a caster nearer the light
/// gets the larger depth, the near plane stores 1 and the radius stores 0.
///
/// The same claim `a_caster_nearer_a_spot_gets_the_larger_depth` makes, and
/// it is made again rather than assumed to carry over: this is a different
/// field of view through a different constructor call, and a matrix built the
/// conventional way round lights exactly what it should darken.
#[test]
fn a_caster_nearer_a_point_lights_face_gets_the_larger_depth() {
    let light = point_at(Vec3::new(0.0, 2.0, 0.0), 4.0);
    for face in 0..POINT_FACES {
        let matrix = point_matrix(&light, face);
        let depth_at = |distance: f32| {
            let clip = matrix * (light.position + face_axis(face) * distance).extend(1.0);
            (clip.xyz() / clip.w).z
        };
        let near = depth_at(0.5);
        let far = depth_at(3.0);
        assert!(
            near > far,
            "reversed-Z on face {face}: a caster at 0.5 stores {near} and one at 3.0 \
             stores {far}"
        );
        assert!(
            (depth_at(PUNCTUAL_NEAR) - 1.0).abs() < 1e-4,
            "face {face}'s near plane must store 1.0, got {}",
            depth_at(PUNCTUAL_NEAR)
        );
        assert!(
            depth_at(light.radius).abs() < 1e-4,
            "face {face}'s radius must store 0.0, got {}",
            depth_at(light.radius)
        );
    }
}

/// A point light straight over the origin is the commonest one there is, and
/// two of its faces look along the axis the obvious up vector is.
#[test]
fn the_faces_that_look_along_y_still_produce_a_basis() {
    let light = point_at(Vec3::new(0.0, 3.0, 0.0), 5.0);
    for face in 0..POINT_FACES {
        let matrix = point_matrix(&light, face);
        assert!(
            matrix.to_cols_array().iter().all(|value| value.is_finite()),
            "face {face} produced {matrix:?}"
        );
    }
    // And the `-Y` face really does look at the floor under it, which is the
    // one a degenerate basis would leave empty.
    assert!(inside(point_matrix(&light, 3), Vec3::ZERO));
}

/// **A still light produces a byte-identical matrix**, on `spot_matrix`'s
/// terms and for its reason: there is no texel snap here, so this is what
/// says none is needed.
#[test]
fn a_still_point_light_produces_the_same_matrices() {
    let light = point_at(Vec3::new(0.5, 2.0, -1.5), 4.0);
    for face in 0..POINT_FACES {
        assert_eq!(point_matrix(&light, face), point_matrix(&light, face));
    }
    // And a light that *moved* does not, or the equality above would be
    // passing because the matrix ignores the light.
    let mut moved = light;
    moved.position.x += 0.5;
    assert_ne!(point_matrix(&light, 0), point_matrix(&moved, 0));
}

/// The one cull a point light gets must keep what is inside its reach and
/// reject what is outside it.
///
/// The union of the six faces is the light's sphere — the shadows plan's
/// (`docs/rendering.md`) fourth decision — so this is the frustum all six draws
/// share, and a box that rejected a caster inside the light's radius would be a
/// missing shadow on whichever face it belonged to.
#[test]
fn a_point_lights_cull_keeps_what_is_inside_its_radius() {
    let light = point_at(Vec3::new(1.0, 2.0, -3.0), 4.0);
    let frustum = point_frustum(&light);
    for face in 0..POINT_FACES {
        let axis = face_axis(face);
        let near = crate::cull::Aabb {
            min: light.position + axis - Vec3::splat(0.1),
            max: light.position + axis + Vec3::splat(0.1),
        };
        assert!(
            frustum.intersects(&near),
            "a caster a unit along face {face} is inside the light's reach"
        );
        let beyond = crate::cull::Aabb {
            min: light.position + axis * 12.0 - Vec3::splat(0.1),
            max: light.position + axis * 12.0 + Vec3::splat(0.1),
        };
        assert!(
            !frustum.intersects(&beyond),
            "a caster three radii along face {face} cannot shadow anything this light lights"
        );
    }
}

fn spot_light_at(position: Vec3, radius: f32) -> Light {
    Light::Spot(SpotLight {
        position,
        radius,
        color: Vec3::ONE,
        direction: Vec3::NEG_Y,
        inner_angle: 0.2,
        outer_angle: 0.5,
        fill: false,
    })
}

/// A slot holding light `light` from tile `base` at a whole root cell, for
/// the assertions below.
///
/// Level 0 rather than a parameter because every light in the lists these
/// assertions are built from covers more of the frame than
/// [`WHOLE_CELL_COVERAGE`]: what they are about is which light gets a run,
/// and the size of that run is
/// [`the_tile_size_falls_with_the_coverage`]'s subject instead.
const fn held(light: usize, base: usize) -> Option<Assignment> {
    Some(Assignment {
        light,
        base,
        level: 0,
    })
}

/// The budget goes to the lights with the largest projected influence, and a
/// light that misses out gets no slot at all.
///
/// **Radius over distance, not distance alone**: a small light close to the
/// eye and a large one further off are the pair that tells the two rules
/// apart, and the list below is built so that the nearest light is *not* the
/// most influential one.
#[test]
fn the_tiles_go_to_the_largest_projected_influence() {
    let eye = Vec3::ZERO;
    // One light more than there are slots, so exactly one has to miss out.
    let lights = [
        // 0.5 / 1 = 0.5 — nearest, and the least influential.
        spot_light_at(Vec3::new(0.0, 0.0, -1.0), 0.5),
        // 8 / 4 = 2.0 — the most influential.
        spot_light_at(Vec3::new(0.0, 0.0, -4.0), 8.0),
        // 3 / 2 = 1.5.
        spot_light_at(Vec3::new(0.0, 0.0, -2.0), 3.0),
        // 5 / 5 = 1.0.
        spot_light_at(Vec3::new(0.0, 0.0, -5.0), 5.0),
        // 2.25 / 3 = 0.75.
        spot_light_at(Vec3::new(0.0, 0.0, -3.0), 2.25),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera_at(eye));
    assert_eq!(
        selection.slots(),
        &[held(1, 0), held(2, 1), held(3, 2), held(4, 3)],
        "the largest influences take the slots and the first tiles, in rank order"
    );
    assert_eq!(selection.base_of(1), Some(0));
    assert_eq!(selection.base_of(2), Some(1));
    assert_eq!(selection.base_of(3), Some(2));
    assert_eq!(selection.base_of(4), Some(3));
    assert_eq!(
        selection.base_of(0),
        None,
        "the light past the budget gets no tile — it still lights, it just \
         does not occlude"
    );
}

/// Two lights of exactly equal influence break by index, so a frame's answer
/// does not depend on the order a caller happened to build the list in.
#[test]
fn an_exact_tie_breaks_by_index() {
    // One more than there are slots, or the tie decides nothing: every light
    // would be shadowed whichever way it broke.
    let lights = [
        spot_light_at(Vec3::new(3.0, 0.0, 0.0), 1.0),
        spot_light_at(Vec3::new(-3.0, 0.0, 0.0), 1.0),
        spot_light_at(Vec3::new(0.0, 3.0, 0.0), 1.0),
        spot_light_at(Vec3::new(0.0, -3.0, 0.0), 1.0),
        spot_light_at(Vec3::new(0.0, 0.0, 3.0), 1.0),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(
        selection.slots(),
        &[held(0, 0), held(1, 1), held(2, 2), held(3, 3)]
    );
    assert_eq!(
        selection.base_of(4),
        None,
        "the last light of an all-way tie is the one that loses it"
    );
}

/// **A light drifting across the cutoff must not flicker its shadow on and
/// off**, which is the hysteresis and the reason it is owed.
///
/// The incumbent is overtaken by a hair and keeps its tile; overtaken
/// clearly, it loses it. Both halves, because a rule that never yields is
/// not hysteresis — it is a first-come allocation, and the more important
/// light would never get a map.
#[test]
fn an_incumbent_keeps_its_tile_until_a_challenger_clearly_beats_it() {
    // One slot's worth of contention: a list no longer than `LIGHT_SLOTS`
    // means nothing is contended, so it is one longer than the budget. The
    // light at the end is the outsider and the one before it the incumbent
    // it comes for.
    let contender = |influence: f32| spot_light_at(Vec3::new(0.0, 0.0, -1.0), influence);
    let mut lights = [
        contender(5.0),
        contender(4.0),
        contender(3.0),
        contender(2.0),
        contender(1.0),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(
        selection.slots(),
        &[held(0, 0), held(1, 1), held(2, 2), held(3, 3)]
    );

    // The outsider edges past the incumbent by a few per cent. It does not
    // take the tile, and — this is the half that matters — the incumbent
    // stays in the *same* slot and on the *same* tile rather than being
    // reshuffled.
    lights[4] = contender(2.1);
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(
        selection.slots(),
        &[held(0, 0), held(1, 1), held(2, 2), held(3, 3)],
        "a challenger 5% ahead must not take a held tile"
    );

    // Clearly past it, and the tile changes hands.
    lights[4] = contender(2.0 * HOLD_RATIO + 0.1);
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(
        selection.slots(),
        &[held(0, 0), held(1, 1), held(2, 2), held(4, 3)],
        "a challenger past the hold ratio must take the tile"
    );
}

/// A light with no map at all is refused a tile rather than given one it
/// cannot fill — and the tile goes to the next light instead.
///
/// A cone at or past a right angle has no perspective projection, and a light
/// with no radius has no frustum. Both still light.
#[test]
fn a_light_with_no_map_is_refused_a_tile_and_the_next_one_takes_it() {
    let mut wide = spot_light_at(Vec3::new(0.0, 0.0, -1.0), 10.0);
    if let Light::Spot(spot) = &mut wide {
        spot.outer_angle = MAX_SPOT_HALF_ANGLE + 0.01;
    }
    let lights = [
        // A point light with no reach: influence is infinite by the metric
        // and there is no frustum to render, which is why eligibility is a
        // predicate of its own rather than a consequence of the ranking.
        Light::Point(point_at(Vec3::new(0.0, 0.0, -1.0), 0.0)),
        wide,
        spot_light_at(Vec3::new(0.0, 0.0, -2.0), 1.0),
        spot_light_at(Vec3::new(0.0, 0.0, -3.0), 1.0),
        spot_light_at(Vec3::new(0.0, 0.0, -4.0), 1.0),
        spot_light_at(Vec3::new(0.0, 0.0, -5.0), 1.0),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(
        selection.slots(),
        &[held(2, 0), held(3, 1), held(4, 2), held(5, 3)],
        "the two brightest are ineligible, so the tiles go to the ones that are"
    );
}

/// **A fill light is refused a tile, where the same light not marked fill
/// takes one** — the flag's shadow half, which is `can_be_shadowed`'s
/// leading test and nothing else.
///
/// The pair is the assertion. A fill light getting no tile is equally what
/// a build that shadowed nothing at all would report, so the run before it
/// is the same light with the flag cleared and it has to take tile 0. Only
/// `fill` differs between the two: the position, the radius and the cone
/// are copied from the one value.
#[test]
fn a_fill_light_is_refused_a_tile_where_the_same_light_takes_one() {
    // Built once and copied with the flag set, so the pair below differs in
    // `fill` and in nothing else — same position, same radius, same cone.
    let point = point_at(Vec3::new(0.0, 0.0, -2.0), 4.0);
    let spot = spot_at(Vec3::new(0.0, 0.0, -2.0), Vec3::NEG_Y);
    let pairs = [
        (
            "point",
            Light::Point(point),
            Light::Point(PointLight {
                fill: true,
                ..point
            }),
        ),
        (
            "spot",
            Light::Spot(spot),
            Light::Spot(SpotLight { fill: true, ..spot }),
        ),
    ];
    for (kind, casting, filling) in pairs {
        let mut selection = Selection::default();
        selection.update(&[casting], &camera_at(Vec3::ZERO));
        assert_eq!(
            selection.base_of(0),
            Some(0),
            "a {kind} light that is not fill must take the first tile, or \
             the refusal below would pass against a build that shadows \
             nothing"
        );
        let mut selection = Selection::default();
        selection.update(&[filling], &camera_at(Vec3::ZERO));
        assert_eq!(
            selection.base_of(0),
            None,
            "a fill {kind} light lights without occluding, so it is handed \
             no tile at all"
        );
    }
}

/// **A point light and a spot are shadowed in the same frame**, which is what
/// the light region having a tile over a whole cube buys.
///
/// The budget's shape, stated as the frame a caller actually gets: the cube
/// is [`POINT_FACES`] tiles and the region is longer than that, so the spot's
/// map is a tile left over and both lights occlude. Until [`LIGHT_TILES`]
/// grew past [`POINT_FACES`] this pair was the documented degradation — the
/// point took everything and the spot lit without occluding — and an ordinary
/// lighting rig hit it.
///
/// The spot's base is asserted, not just that it has one: it must land
/// *after* the cube rather than inside it, and "it got a tile" is true
/// either way.
#[test]
fn a_point_light_and_a_spot_behind_it_are_both_shadowed() {
    let lights = [
        Light::Point(point_at(Vec3::new(0.0, 0.0, -1.0), 4.0)),
        spot_light_at(Vec3::new(0.0, 0.0, -2.0), 1.0),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(
        selection.slots(),
        &[held(0, 0), held(1, POINT_FACES), None, None],
        "the point light's cube is the first {POINT_FACES} tiles and the spot's map is \
         the one after it"
    );
    assert_eq!(selection.base_of(0), Some(0));
    assert_eq!(selection.base_of(1), Some(POINT_FACES));
}

/// **Two point lights both occlude in one frame**, which is what the
/// 2026-08-26 re-tiling of the atlas was for.
///
/// Until then [`LIGHT_TILES`] was one tile past a single cube, so the second
/// of a pair of torches was refused a run and *re-lit* the shadow its twin
/// cast — a rig with a light either side of a walkway, which is an ordinary
/// rig, had no working shadow at all.
///
/// Both halves are asserted, because the host handing out a run is only half
/// of a light that casts: `mesh.slang` admits a point light's cube only where
/// the whole run is inside the region, written there as
/// `shadow_tile <= SHADOW_LIGHT_TILES - SHADOW_POINT_FACES`, and a base of
/// [`POINT_FACES`] failed that test on every backend while the region was
/// seven tiles long.
#[test]
fn two_point_lights_are_both_shadowed() {
    let lights = [
        Light::Point(point_at(Vec3::new(-2.0, 0.0, -1.0), 4.0)),
        Light::Point(point_at(Vec3::new(2.0, 0.0, -1.0), 4.0)),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(
        selection.slots(),
        &[held(0, 0), held(1, POINT_FACES), None, None],
        "the first cube takes the first {POINT_FACES} tiles and the second the \
         {POINT_FACES} after it"
    );
    for light in 0..lights.len() {
        let base = selection
            .base_of(light)
            .unwrap_or_else(|| panic!("point light {light} was given no run"));
        assert!(
            base + POINT_FACES <= LIGHT_TILES,
            "point light {light}'s run starts at {base}, which `mesh.slang` refuses: \
             its faces run off the end of a {LIGHT_TILES}-tile region"
        );
    }
}

/// A point light that cannot fit does not take the budget down with it, and
/// **the lights around it keep their tiles**.
///
/// The fragmentation case, and the reason the allocation walks the whole
/// ranking rather than stopping at the first light it cannot place. Two cubes
/// leave [`LIGHT_TILES`] minus twice [`POINT_FACES`] tiles behind them, which
/// is less than a cube, so a *third* point light is what no longer fits. A
/// walk that stopped there would be a frame where a distant point light
/// silently switched off a nearer spot's shadow.
#[test]
fn a_point_light_that_cannot_fit_leaves_the_lights_around_it_alone() {
    let lights = [
        Light::Point(point_at(Vec3::new(0.0, 0.0, -1.0), 4.0)),
        Light::Point(point_at(Vec3::new(0.0, 0.0, -2.0), 6.0)),
        Light::Point(point_at(Vec3::new(0.0, 0.0, -4.0), 2.0)),
        spot_light_at(Vec3::new(0.0, 0.0, -3.0), 1.0),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(
        selection.slots(),
        &[
            held(0, 0),
            held(1, POINT_FACES),
            held(3, 2 * POINT_FACES),
            None
        ],
        "two cubes fill the region but for what is left of it, the third point light \
         does not fit in that, and the spot ranked behind it still takes a tile of it"
    );
    assert_eq!(
        selection.base_of(2),
        None,
        "the third cube has nowhere to go"
    );
}

/// Every run a selection hands out is inside the region and no two runs
/// overlap, whatever the list is.
///
/// **Two lights sharing a tile is the failure this is here for**: both would
/// render into it, the second over the first, and both would sample it — a
/// picture, and a plausible one. Asserted over a list that changes kind under
/// a held index, which is the case the incumbents' preference for their own
/// run has to survive.
#[test]
fn no_two_lights_are_ever_given_the_same_tile() {
    let spot = spot_light_at(Vec3::new(0.0, 0.0, -1.0), 4.0);
    let other = spot_light_at(Vec3::new(0.0, 0.0, -2.0), 2.0);
    let point = Light::Point(point_at(Vec3::new(0.0, 0.0, -1.0), 4.0));
    let mut selection = Selection::default();
    for lights in [
        vec![spot, other],
        // The light at index 0 is a point light now, and it wants a whole
        // cube's run where its incumbent run had one tile.
        vec![point, other],
        vec![other, point],
        vec![point],
        vec![spot, other, point],
        // More cubes than the region has runs for, which is where a light
        // that is refused one must not leave a partial run behind it.
        vec![point, point, point],
        vec![point, spot, point, other, point],
    ] {
        selection.update(&lights, &camera_at(Vec3::ZERO));
        let mut used = [false; LIGHT_TILES];
        for assignment in selection.slots().iter().flatten() {
            let span = tile_span(&lights[assignment.light]);
            assert!(
                assignment.base + span <= LIGHT_TILES,
                "light {} runs off the end of the region from {}",
                assignment.light,
                assignment.base
            );
            for tile in &mut used[assignment.base..assignment.base + span] {
                assert!(!*tile, "two lights hold one tile: {:?}", selection.slots());
                *tile = true;
            }
        }
    }
}

/// Where a spot of this list's shape has to stand for its map to cover
/// `wanted` of the frame's height.
///
/// [`coverage`] inverted, through the module's own [`map_extent`] and the
/// camera's own scale rather than through a second copy of the arithmetic:
/// what the assertions below are about is the *ladder* and its band, and a
/// distance written as a literal would make them about the scorer's
/// constants instead and go stale the moment one moved.
fn distance_for(wanted: f32, light: &Light, camera: &Camera) -> f32 {
    map_extent(light) * camera.projection.pixels_per_unit(1.0) / wanted
}

/// A spot standing far enough down `-z` to cover `wanted` of the frame.
fn spot_covering(wanted: f32, camera: &Camera) -> Light {
    let template = spot_light_at(Vec3::ZERO, 1.0);
    let distance = distance_for(wanted, &template, camera);
    spot_light_at(Vec3::new(0.0, 0.0, -distance), 1.0)
}

/// **A light with no history lands exactly where the ladder with no band at
/// all would put it**, which is what makes a frame's first answer
/// reproducible rather than a function of what ran before it.
///
/// The two walks in [`tile_level`] start from the coarsest level, so the
/// shrink walk cannot fire on a fresh light and the grow walk stops at the
/// first threshold the coverage does not clear. Asserted against the ladder
/// written out independently — the first level whose threshold the coverage
/// reaches — rather than against [`tile_level`]'s own walk.
#[test]
fn a_light_with_no_history_lands_where_the_sharp_ladder_puts_it() {
    // A fine grid over the whole ladder and well past its top, so every rung
    // is sampled inside the band `LEVEL_HOLD_RATIO` opens under its
    // threshold as well as outside it. Coarser steps would land on the
    // thresholds themselves and miss the only coverages where a start from
    // the wrong end of the ladder gives a different answer.
    for numerator in 1..=512u32 {
        let coverage = f32::from(u16::try_from(numerator).expect("a small count")) / 512.0;
        let sharp = (0..TILE_LEVELS)
            .find(|level| coverage >= level_threshold(*level))
            .unwrap_or(TILE_LEVELS - 1);
        assert_eq!(
            tile_level(coverage, None),
            sharp,
            "a coverage of {coverage} with no history"
        );
    }
}

/// **A light sitting on a threshold does not flicker its tile size**, and
/// the band is crossed in both directions.
///
/// The half that a one-sided test would miss is the second pair: a rule that
/// never shrinks is not hysteresis, it is a tile a light keeps for ever, and
/// a scene that walked away from its lights would spend the atlas on maps
/// nothing can see. Every coverage below is written as a fraction of
/// [`WHOLE_CELL_COVERAGE`] so the assertion is about the band rather than
/// about where the ladder happens to start.
#[test]
fn a_light_on_a_threshold_holds_its_tile_size_until_it_clearly_crosses() {
    let inside_band = WHOLE_CELL_COVERAGE * (1.0 + LEVEL_HOLD_RATIO) / 2.0;
    let past_band = WHOLE_CELL_COVERAGE * LEVEL_HOLD_RATIO * 0.95;
    assert!(
        past_band < WHOLE_CELL_COVERAGE * LEVEL_HOLD_RATIO && inside_band < WHOLE_CELL_COVERAGE,
        "both excursions must be below the threshold, or the test is about the grow walk"
    );

    // Holding a whole cell, drifting under the threshold but not out of the
    // band: the tile stays whole.
    assert_eq!(tile_level(inside_band, Some(0)), 0);
    // Clearly under it: the tile halves.
    assert_eq!(tile_level(past_band, Some(0)), 1);
    // And back the other way. Inside the band from below is *not* enough —
    // a challenger has to reach the threshold outright — and past it is.
    assert_eq!(tile_level(inside_band, Some(1)), 1);
    assert_eq!(tile_level(WHOLE_CELL_COVERAGE, Some(1)), 0);
}

/// **A far or narrow light takes a halving of a cell and a near, large one
/// takes the whole of it**, which is the priority rung's whole claim and the
/// first thing in this tree to ask [`AtlasAllocator`] for anything but level
/// zero.
///
/// Read off the rectangles rather than off the levels, because the rectangle
/// is what the shadow pass sets its viewport to and what the shader samples
/// through: a level that never reached the allocator would still pass an
/// assertion about [`Assignment::level`].
#[test]
fn the_tile_size_falls_with_the_coverage() {
    let camera = camera_at(Vec3::ZERO);
    // One coverage comfortably inside each rung of the ladder: the top one
    // well clear of the anchor, then each threshold's midpoint below it, and
    // one under the last threshold entirely.
    let lights: Vec<Light> = (0..TILE_LEVELS)
        .map(|level| {
            let wanted = if level + 1 == TILE_LEVELS {
                level_threshold(level - 1) * 0.5
            } else {
                level_threshold(level) * 1.5
            };
            spot_covering(wanted, &camera)
        })
        .collect();
    let mut selection = Selection::default();
    selection.update(&lights, &camera);
    for (level, _) in lights.iter().enumerate() {
        let base = selection
            .base_of(level)
            .unwrap_or_else(|| panic!("light {level} was given no tile"));
        let rect = selection.atlas_rect(light_tile(base));
        assert_eq!(
            rect.side,
            TILE >> level,
            "light {level} was laid out at {rect:?}, not the level-{level} tile its \
             coverage earned"
        );
    }
    // And the allocation is still a partition: every size at once is exactly
    // where a quadtree can hand out a rectangle inside another one.
    let (width, height) = atlas_extent();
    let mut covered = vec![false; (width * height) as usize];
    for slot in 0..TILES {
        let rect = selection.atlas_rect(slot);
        for row in rect.y..rect.y + rect.side {
            for column in rect.x..rect.x + rect.side {
                let texel = (row * width + column) as usize;
                assert!(
                    !covered[texel],
                    "texel ({column}, {row}) is in slot {slot}'s {rect:?} and in a \
                     slot laid out before it"
                );
                covered[texel] = true;
            }
        }
    }
}

/// The same claim through a whole [`Selection`], with the light *moving*:
/// a small excursion across the threshold does not change the rectangle it
/// is rendered into, and a large one does.
///
/// The unit test above is about [`tile_level`]; this one is about the memory
/// that feeds it. A selection that rebuilt its assignments without carrying
/// last frame's level would pass that test and flicker here, because every
/// frame would be a fresh light landing at the sharp answer.
#[test]
fn a_moving_light_keeps_its_tile_size_across_a_small_excursion() {
    let camera = camera_at(Vec3::ZERO);
    let inside_band = WHOLE_CELL_COVERAGE * (1.0 + LEVEL_HOLD_RATIO) / 2.0;
    let past_band = WHOLE_CELL_COVERAGE * LEVEL_HOLD_RATIO * 0.95;
    let mut selection = Selection::default();
    let side = |selection: &Selection| {
        selection
            .atlas_rect(light_tile(selection.base_of(0).expect("a tile")))
            .side
    };

    selection.update(
        &[spot_covering(WHOLE_CELL_COVERAGE * 2.0, &camera)],
        &camera,
    );
    assert_eq!(
        side(&selection),
        TILE,
        "a light well over the anchor is a whole cell"
    );

    selection.update(&[spot_covering(inside_band, &camera)], &camera);
    assert_eq!(
        side(&selection),
        TILE,
        "a light that drifted under the threshold but not out of the band must keep \
         the tile it had"
    );

    selection.update(&[spot_covering(past_band, &camera)], &camera);
    assert_eq!(
        side(&selection),
        TILE >> 1,
        "a light clearly under the threshold must take the halving"
    );

    selection.update(&[spot_covering(inside_band, &camera)], &camera);
    assert_eq!(
        side(&selection),
        TILE >> 1,
        "coming back inside the band is not reaching the threshold, so the tile stays \
         halved — the half of the band a one-sided test would miss"
    );

    selection.update(&[spot_covering(WHOLE_CELL_COVERAGE, &camera)], &camera);
    assert_eq!(
        side(&selection),
        TILE,
        "reaching the threshold outright takes the whole cell back"
    );
}

/// **A narrow cone is not demoted for being narrow.**
///
/// [`coverage`] is about the map rather than about the light, which is the
/// difference between this rung and "radius over distance": two lights of
/// one radius at one distance spread their texels over world regions that
/// differ by `tan(outer)`, and the narrow one already has the finer texels.
/// Judging it by its sphere would hand the whole cell to the light that
/// needs it least.
#[test]
fn a_narrow_cone_outscores_a_wide_one_of_the_same_reach() {
    let camera = camera_at(Vec3::ZERO);
    let at = Vec3::new(0.0, 0.0, -4.0);
    let mut narrow = spot_light_at(at, 1.0);
    if let Light::Spot(spot) = &mut narrow {
        spot.inner_angle = 0.05;
        spot.outer_angle = 0.1;
    }
    let wide = spot_light_at(at, 1.0);
    assert!(
        coverage(&narrow, &camera) < coverage(&wide, &camera),
        "a cone covering less of the frame must score below a wider one at the same reach"
    );
    // And the sphere metric this replaced cannot tell them apart at all,
    // which is the reason the footprint is read instead.
    assert_eq!(narrow.sphere().1, wide.sphere().1);
}

/// **A slot with no map hands the shader a rectangle of zeros, and that is
/// the condition every lookup in `mesh.slang` guards on.**
///
/// The host half of `crcbl_shaders::mesh`'s
/// `no_shadow_lookup_divides_by_a_rectangle_before_it_checks_one`: that
/// test says the shader answers "lit" before it divides by a rectangle
/// whose `x` is not positive, and this says the rectangle it will be handed
/// for an empty slot is exactly that. Neither half is worth anything on its
/// own — a guard on a condition the host never produces is dead, and a host
/// producing a condition nothing guards is
/// `crates/crcbl/tests/forward_e2e/depth_probe.rs`'s black frame on
/// llvmpipe 20.1.2.
///
/// **And a real tile is never mistaken for an empty one**, which is the
/// other half of a two-sided condition: the finest tile the allocator can
/// hand out is [`MIN_TILE`] texels, so its scale into the atlas is a
/// positive number and no map is ever read as absent.
#[test]
fn a_slot_with_no_map_hands_the_shader_a_rectangle_of_zeros() {
    assert_eq!(
        TileRect::EMPTY.to_uv(),
        [0.0; 4],
        "an empty slot's rectangle is what `mesh.slang`'s `atlas_rect_is_empty` tests, and \
         it tests `x` against zero"
    );

    // A frame with no shadowed light at all — `depth_probe.rs`'s frame, and
    // every light-region slot of it.
    let mut selection = Selection::default();
    selection.update(&[], &camera_at(Vec3::ZERO));
    for tile in 0..LIGHT_TILES {
        assert_eq!(
            selection.atlas_rect(light_tile(tile)).to_uv(),
            [0.0; 4],
            "light tile {tile} of a frame with no shadowed light must read as empty"
        );
    }

    // And every size a light can actually be given reads as present.
    for level in 0..TILE_LEVELS {
        let mut allocator = AtlasAllocator::new();
        let tile = allocator
            .allocate(level)
            .unwrap_or_else(|| panic!("an empty atlas has room for a level-{level} tile"));
        assert!(
            tile.rect().to_uv()[0] > 0.0,
            "a level-{level} tile reads as an empty slot, so `mesh.slang` would answer lit \
             through a map that was rendered"
        );
    }
}

/// **A frame that changed nothing lays out on exactly the texels the last
/// one did**, which is the precondition every cached shadow map rests on:
/// the shader reads a rectangle out of `atlas_rects`, and a map not redrawn
/// this frame is only readable through the rectangle it *was* drawn into.
///
/// The rectangles alone would be a weak claim — they were equal before this
/// rung too, because the allocator was replayed from empty in the same
/// order every frame. What says the tiles were *kept* rather than
/// re-derived is the second half: the allocation is compared against a
/// selection that has only ever seen this one frame, so the layout a
/// caching frame carries forward is still the layout a golden was blessed
/// under.
#[test]
fn a_still_frame_keeps_the_texels_the_last_one_drew_into() {
    let camera = camera_at(Vec3::ZERO);
    let lights = [
        Light::Point(point_at(Vec3::new(0.0, 0.0, -3.0), 4.0)),
        spot_light_at(Vec3::new(0.0, 0.0, -2.0), 2.0),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera);
    let first: Vec<TileRect> = (0..TILES).map(|slot| selection.atlas_rect(slot)).collect();
    assert!(
        first[..CASCADES].iter().all(|rect| rect.side == TILE),
        "the cascades must hold whole cells for this to be about the lights: {first:?}"
    );
    for round in 0..4 {
        selection.update(&lights, &camera);
        let again: Vec<TileRect> = (0..TILES).map(|slot| selection.atlas_rect(slot)).collect();
        assert_eq!(
            again, first,
            "round {round} moved a map that nothing asked to move"
        );
    }

    let mut fresh = Selection::default();
    fresh.update(&lights, &camera);
    assert_eq!(
        selection, fresh,
        "a selection that has held its tiles for five frames must hold exactly what one \
         that has just laid them out holds — allocator included, or the atlas is drifting \
         towards a layout no golden was blessed under"
    );
}

/// **Every tile a light stopped needing comes back**, merged, so an atlas
/// that has churned through lights is the atlas it started as.
///
/// The leak assertion for `AtlasAllocator::release`'s only caller, and it
/// is deliberately about the allocator rather than about the rectangles: a
/// `lay_out` that released nothing would still hand out plausible
/// rectangles for a long time, and would then run out of atlas on a frame
/// nothing about the scene explains. Compared against a selection that has
/// only ever seen the empty list, so a quarter cell left out on loan is a
/// difference in the quadtree even while every rectangle still reads empty.
#[test]
fn a_light_that_leaves_hands_every_tile_it_held_back() {
    let camera = camera_at(Vec3::ZERO);
    let spot = spot_light_at(Vec3::new(0.0, 0.0, -1.0), 4.0);
    let other = spot_light_at(Vec3::new(0.0, 0.0, -2.0), 2.0);
    let point = Light::Point(point_at(Vec3::new(0.0, 0.0, -1.0), 4.0));
    let mut selection = Selection::default();
    for lights in [
        vec![spot, other],
        vec![point, other],
        vec![point],
        vec![],
        vec![spot, other, point],
        vec![point, point, point],
        vec![spot_covering(WHOLE_CELL_COVERAGE / 8.0, &camera)],
        vec![point, spot, point, other, point],
    ] {
        selection.update(&lights, &camera);
    }
    selection.update(&[], &camera);

    let mut fresh = Selection::default();
    fresh.update(&[], &camera);
    assert_eq!(
        selection, fresh,
        "the atlas is not back where it started after every light left it"
    );
}

/// **Demoting one light moves no other light\'s map**, which is the whole of
/// what holding a tile across frames buys over laying the atlas out again.
///
/// This is the assertion a `lay_out` that released everything and replayed
/// the requests cannot pass, and it is the reason the retention is not
/// merely an optimisation: the requests are spent coarsest first, so a
/// light that demotes changes *where in that order* every request after it
/// falls, and a replay hands the light behind it a different root. The map
/// in that root was not redrawn — nothing about it changed — so a shader
/// reading the new rectangle reads its neighbour\'s texels.
///
/// Built so the demoting light is the one that sorts *first*: with the
/// order the other way round a replay lands on the same answer by accident,
/// and the test would pass without the retention being there at all.
#[test]
fn demoting_one_light_leaves_the_maps_around_it_where_they_were() {
    let camera = camera_at(Vec3::ZERO);
    // The first is the brighter of the two, so it takes the first run and
    // is the request the demotion reorders; the second is what must not
    // move under it.
    let near = spot_covering(WHOLE_CELL_COVERAGE * 4.0, &camera);
    let steady = spot_covering(WHOLE_CELL_COVERAGE * 2.0, &camera);
    let mut selection = Selection::default();
    selection.update(&[near, steady], &camera);
    assert_eq!(
        selection.base_of(0),
        Some(0),
        "the brighter light must hold the first run for this to be about the reordering"
    );
    let before = selection.atlas_rect(light_tile(1));
    assert_eq!(
        before.side, TILE,
        "the steady light must start on a whole cell"
    );

    selection.update(
        &[spot_covering(WHOLE_CELL_COVERAGE / 8.0, &camera), steady],
        &camera,
    );
    assert!(
        selection.atlas_rect(light_tile(0)).side < TILE,
        "the first light did not demote, so nothing reordered"
    );
    assert_eq!(
        selection.atlas_rect(light_tile(1)),
        before,
        "the steady light\'s map moved because its neighbour demoted"
    );
}

/// **A demotion gives the cell back whole**, so the space a light stopped
/// needing is space the next whole-cell request can have.
///
/// The merge in [`AtlasAllocator::release`] read from the renderer's side:
/// a light demoted down the ladder splits a root, and the promotion back up
/// can only be answered by that same root if the four quarters — and the
/// sixteenths under them — merged on the way back.
#[test]
fn a_demoted_light_gives_its_cell_back_and_can_take_it_again() {
    let camera = camera_at(Vec3::ZERO);
    let near = [spot_covering(WHOLE_CELL_COVERAGE * 2.0, &camera)];
    let far = [spot_covering(WHOLE_CELL_COVERAGE / 8.0, &camera)];
    let tile = |selection: &Selection| selection.atlas_rect(light_tile(0)).side;

    let mut selection = Selection::default();
    selection.update(&near, &camera);
    assert_eq!(
        tile(&selection),
        TILE,
        "a near light must earn a whole cell"
    );

    selection.update(&far, &camera);
    let demoted = tile(&selection);
    assert!(
        demoted < TILE,
        "the far light kept a whole cell, so this test is not about a demotion"
    );

    selection.update(&near, &camera);
    assert_eq!(
        tile(&selection),
        TILE,
        "the cell the demotion released did not come back whole"
    );
    let mut fresh = Selection::default();
    fresh.update(&near, &camera);
    assert_eq!(
        selection, fresh,
        "a round trip down the ladder and back left the atlas fragmented"
    );
}

/// An incumbent that leaves the list — or stops being eligible — frees its
/// tile rather than holding an index into a list that no longer has it.
///
/// The list is rebuilt every frame, so an index is only meaningful against
/// the list it came from. Carrying one across a shorter list is how a slot
/// ends up naming a light that is not there.
#[test]
fn an_incumbent_that_leaves_the_list_frees_its_tile() {
    let lights = [
        spot_light_at(Vec3::new(0.0, 0.0, -1.0), 1.0),
        spot_light_at(Vec3::new(0.0, 0.0, -2.0), 1.0),
    ];
    let mut selection = Selection::default();
    selection.update(&lights, &camera_at(Vec3::ZERO));
    assert_eq!(selection.slots(), &[held(0, 0), held(1, 1), None, None]);

    selection.update(&lights[..1], &camera_at(Vec3::ZERO));
    assert_eq!(selection.slots(), &[held(0, 0), None, None, None]);

    selection.update(&[], &camera_at(Vec3::ZERO));
    assert_eq!(selection.slots(), &[None; LIGHT_SLOTS]);
}

/// [`FILTERS`], [`r_shadow_filter`] and
/// [`crcbl_shaders::mesh::SHADOW_FILTERS`] must name the same set, in the
/// same order.
///
/// `crate::ssao`'s `the_variable_names_are_the_techniques_labels` is this
/// test on the other enum variable, with a third list to hold: the console's
/// literals, this module's labels and the shader's constants are three
/// copies of one set of names, and `mesh.slang` numbers its constants by
/// position in the shader's list. A name that drifted would be a value a
/// person can set and [`filter`] answers with [`Filter::Pcss`] — the
/// selector silently doing nothing; an *order* that drifted would be a mode
/// the shader reads as its neighbour, which is a filter nobody asked for.
///
/// **It holds the names and not the enum's completeness**, on the occlusion
/// chain's terms: a variant added to [`Filter`] and left out of [`FILTERS`]
/// passes here, and costs nothing a frame can reach because the console
/// cannot name it.
#[test]
fn the_variable_names_are_the_filters_labels() {
    let crcbl_console::Kind::Enum(names) = r_shadow_filter.kind() else {
        panic!("`r_shadow_filter` is an enum variable");
    };
    let labels: Vec<&str> = FILTERS.into_iter().map(Filter::label).collect();
    assert_eq!(names, labels.as_slice());
    assert_eq!(
        labels.as_slice(),
        crcbl_shaders::mesh::SHADOW_FILTERS.as_slice(),
        "the shader numbers its `SHADOW_FILTER_*` constants by position in its own list, \
         so a set that differs here is a mode the fragment reads as another filter"
    );
    for filter in Filter::ALL {
        assert_eq!(Filter::from_name(filter.label()), Some(filter));
    }
    assert_eq!(Filter::from_name("soft"), None);
    // And the numbering itself, which is the half a set comparison cannot
    // see: `Filter::mode` searches by label, so a list in the right order
    // with the wrong lookup would still pass above.
    for (mode, filter) in FILTERS.into_iter().enumerate() {
        assert_eq!(
            filter.mode() as usize,
            mode,
            "`{}` is the shader's mode {}, not {mode}",
            filter.label(),
            filter.mode()
        );
    }
}

/// A frame nobody has touched the console on runs what ships, and so does
/// the far side of the seam whatever the console holds.
///
/// `crate::ssao`'s `the_seams_other_side_is_the_technique_that_ships`, and
/// the same failure: a [`shipped_filter`] that followed the console would be
/// a comparison of one filter against itself, which is a seam that draws one
/// picture and says nothing.
#[test]
fn the_seams_other_side_is_the_filter_that_ships() {
    use crcbl_console::Value;

    let _guard = FILTER_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = r_shadow_filter.get_enum();
    assert_eq!(
        filter(),
        Filter::Pcss,
        "a frame nobody has touched the console on must sample through the filter every \
         golden in this workspace was blessed under"
    );
    let shipped_before = shipped_filter();

    r_shadow_filter
        .set(&Value::Enum(Filter::Box.label()))
        .expect("a writable enum in the set");
    // Anti-vacuity: the knob has to have actually moved, or the equality
    // below holds of a console nobody changed.
    assert_eq!(
        filter(),
        Filter::Box,
        "the getter did not follow the console"
    );
    assert_eq!(
        shipped_filter(),
        shipped_before,
        "the shipped filter moved when the console did, so the seam compares a filter \
         against itself"
    );
    assert_ne!(
        shipped_filter(),
        filter(),
        "the shipped filter is what the console holds, so both sides of the seam run one \
         kernel"
    );

    r_shadow_filter
        .set(&Value::Enum(before))
        .expect("putting the filter back");
}

/// A seam at either end of [`r_shadow_split`]'s range is no comparison, and
/// the default is one of them.
///
/// `crate::ssao::split_at`'s rule, asserted here because this is a second
/// copy of it: a default that compared would put a seam through every
/// golden in the workspace, and an end of the range that compared would ask
/// `crate::split::halves` for a rectangle with no columns in it.
#[test]
fn a_seam_at_either_edge_is_no_comparison() {
    use crcbl_console::Value;

    let _guard = FILTER_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = r_shadow_split.get_f32();
    assert_eq!(
        split_at(),
        None,
        "a frame nobody has touched the console on must draw one filter over the whole \
         target, which is what every golden in this workspace was blessed as"
    );
    for (at, wanted) in [
        (0.0, None),
        (1.0, None),
        (0.5, Some(0.5)),
        (0.25, Some(0.25)),
    ] {
        r_shadow_split
            .set(&Value::Float(at))
            .expect("a writable float in range");
        assert_eq!(split_at(), wanted, "a seam asked for at {at}");
    }
    r_shadow_split
        .set(&Value::Float(before))
        .expect("putting the seam back");
}
