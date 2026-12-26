//! The scene lights, suns, and spot, point, area and fill light fixtures.

use super::build::forward_renderer;
use super::*;

/// How far in front of the geometry [`Scene::Lights`] hangs its point lights.
///
/// The cube and the pyramids sit at `z = 0` and the camera is on `+Z`, so a
/// light nearer than they are lights the faces the camera can see. Near enough
/// that the falloff is steep across one object, which is what makes the three
/// pools of colour separate rather than a wash.
const LIGHT_Z: f32 = 1.1;

/// How far apart two of these lights are, at their closest.
///
/// The two left-hand pyramids, which [`PYRAMID_ROW`] puts one above and one
/// below the cube's row. [`LIGHT_RADIUS`] is held under this, which is what
/// makes each pool one colour rather than three overlapping ones.
const LIGHT_SPACING: f32 = 2.0 * PYRAMID_ROW;

/// How far a [`Scene::Lights`] point light reaches, in world units.
///
/// **A hard bound**: `crcbl_render::PointLight::radius` is the radius the
/// shading window reaches zero at and the radius the clustering pass culls
/// against, so this is also how many froxels each light lands in.
///
/// Under [`LIGHT_SPACING`] and over the light's own distance to the faces below
/// it, so each pyramid is lit by its own light and by no other — which is what
/// makes the golden legible: a fragment stage that ignored the froxel grid and
/// summed the whole list would put all three colours on all three pyramids, and
/// that is a picture, not an error.
const LIGHT_RADIUS: f32 = 1.05;

/// How bright each [`Scene::Lights`] point light is, before its colour.
///
/// Above 1.0, like the sun's: the scene target is `Rgba16Float` and the tonemap
/// pass is what brings it back, so a light that peaked at 1.0 would be one this
/// pipeline could not tell from a darker one. Below the point where the
/// specular lobe clips, so the pools carry a gradient rather than a flat white
/// core.
const LIGHT_INTENSITY: f32 = 2.0;

/// The three [`Scene::Lights`] point lights: one over each pyramid, in a colour
/// family none of the materials is.
///
/// Red, blue and green rather than three whites, so which light lit a pixel is
/// legible in the golden — a wrong froxel assignment shows up as a pool in the
/// wrong place rather than as a slightly different brightness.
pub(super) fn scene_lights() -> [crcbl_render::Light; 3] {
    const {
        assert!(
            LIGHT_RADIUS < LIGHT_SPACING,
            "a radius reaching the next pyramid puts two colours in one pool, and the \
             golden stops saying which light lit what"
        );
    }
    let at = |x: f32, y: f32, colour: glam::Vec3| {
        crcbl_render::Light::Point(crcbl_render::PointLight {
            position: glam::Vec3::new(x, y, LIGHT_Z),
            radius: LIGHT_RADIUS,
            color: colour * LIGHT_INTENSITY,
            fill: false,
        })
    };
    // **Each light's colour is chosen against the material under it**, because a
    // fragment's colour is the product of the two: [`PYRAMID_TINT`] makes the
    // top-right pyramid strongly blue, so a green light there would come out
    // blue and say nothing about which light lit it. The blue light goes where
    // the blue material is; the two neutral pyramids take the other two.
    //
    // **"The material" is the mesh's own vertex colour as much as the row's
    // factor**, and the green light is where that was learnt. Every pyramid
    // turns the same purple `+Z` face at the camera — `PYRAMID_SIDE_COLORS`'
    // third entry, whose blue is nearly three times its green — so the light
    // over the untinted-but-textured pyramid is the one fighting its own
    // surface. It carried the frame while `mesh.slang` shaded with a Blinn lobe
    // at a fixed strength of 0.35: that highlight was white and bright enough to
    // pull the pixel to the light's hue on its own. A GGX lobe at four per cent
    // dielectric reflectance is several times dimmer there, so the tie is now
    // decided by the diffuse alone — and the diffuse of a green light on a
    // purple face is a coin toss. Its blue is therefore held down to the same
    // figure the red light's blue already carries.
    [
        at(
            -PYRAMID_COLUMN,
            PYRAMID_ROW,
            glam::Vec3::new(1.0, 0.15, 0.1),
        ),
        at(PYRAMID_COLUMN, PYRAMID_ROW, glam::Vec3::new(0.15, 0.3, 1.0)),
        at(
            -PYRAMID_COLUMN,
            -PYRAMID_ROW,
            glam::Vec3::new(0.1, 1.0, 0.1),
        ),
    ]
}

/// The sun [`Scene::Lights`] runs under: dim enough that the pools of colour are
/// unmistakably the three point lights' work.
///
/// **The key is what decides that, and the checker is what set it.** The lights
/// probe reads each quadrant's brightest pixel, and on the textured pyramid the
/// brightest pixel is the checker's white texel under whatever lights it — the
/// sun as much as the pool. While the page sampled nearest that texel was a
/// flat quarter the green pool sat on; sampled bilinear it is one point on a
/// ramp, and at twice this key the sun on that point out-shone the pool by a
/// step. The ambient is not the lever: sweeping it from `0.35` to `0.05` moved
/// that pixel's blue by seven steps, halving the key moved it by twenty-one.
pub(super) fn dim_sun() -> crcbl_render::DirectionalLight {
    dimmed_sun(0.06, 0.35)
}

/// The sun [`Scene::Spot`] runs under, which is dimmer still.
///
/// That scene's claim is a **ratio** — the cone's core against the floor outside
/// it — so a sun bright enough to be a large part of that floor is a sun that
/// decides the ratio. Dim enough that the floor is unmistakably the dark side of
/// the cone's edge, and not so dim that it is black: a black floor would make
/// "dark outside the cone" a statement about an unpainted frame.
///
/// [`SPOT_INTENSITY`]'s doc says what the other end of the ratio is.
pub(super) fn spot_sun() -> crcbl_render::DirectionalLight {
    dimmed_sun(0.03, 0.09)
}

/// How far above the floor [`Scene::Spot`] hangs its light.
///
/// **Large next to the cone's own footprint, and that ratio is what the pixel
/// assertions rest on.** Distance falloff and Lambert fall off across the pool
/// as well as the cone does, so on a low light a cone that was a hard cut rather
/// than a ramp would still leave a gradient behind it and "the penumbra varies"
/// would be satisfied by arithmetic that has nothing to do with the cone. From
/// up here the far edge of the pool is barely further from the light, and barely
/// more oblique to it, than the axis is — so what changes across the penumbra is
/// the cone and very little else.
const SPOT_HEIGHT: f32 = 1.6;

/// The radius of the cone's bright core where it lands on [`Scene::Spot`]'s
/// floor.
///
/// Written as a radius on the floor rather than as a half-angle in radians,
/// which is also how [`spot_light`] passes it: the radius is what the frame
/// shows and what the assertions talk about, and the angle is the arctangent of
/// it over [`SPOT_HEIGHT`].
const SPOT_CORE_RADIUS: f32 = 0.14;

/// The radius at which the cone has closed, on the same terms.
///
/// The band between this and [`SPOT_CORE_RADIUS`] is the penumbra — the part of
/// the picture that separates a working ramp from a boolean — so the two are set
/// far enough apart that it is tens of pixels wide under the camera
/// [`spot_camera`] puts over it, and `SPOT_PENUMBRA_MIN` in
/// `tests/render_e2e.rs` is what holds that to a number.
const SPOT_EDGE_RADIUS: f32 = 0.4;

/// How far [`Scene::Spot`]'s light reaches, in world units.
///
/// Twice [`SPOT_HEIGHT`], so the quartic window that
/// `crcbl_render::PointLight::radius` documents is nowhere near its zero where
/// the cone lands: the pool's edge is then the cone's doing rather than the
/// radius', which is the thing being drawn.
const SPOT_REACH: f32 = 2.0 * SPOT_HEIGHT;

/// How bright [`Scene::Spot`]'s light is, before its colour.
///
/// Well above [`LIGHT_INTENSITY`] because the falloff is an inverse square and
/// [`SPOT_HEIGHT`] is the distance it runs over — the product is what matters,
/// not either number. Chosen so the axis lands *under* the top of the swapchain
/// once the tonemap has brought it back: a core that clipped would be a plateau
/// with no shape in it, and the cone's own core is part of what this frame is
/// meant to show.
const SPOT_INTENSITY: f32 = 5.0;

/// How far above the floor [`Scene::Spot`]'s camera stands.
///
/// Lower than [`SPOT_HEIGHT`], so the light is behind the eye and nothing in the
/// frame is between the two. Far enough up that the frame's short half-axis on
/// the floor is comfortably wider than [`SPOT_EDGE_RADIUS`] — the pool then sits
/// well inside the frame with dark floor between it and every edge, which is
/// what lets a profile out from the centre run past the cone and reach that
/// floor.
const SPOT_CAMERA_UP: f32 = 1.2;

/// How much [`Scene::Spot`] scales the cube by to get its floor.
///
/// Uniform, so each face keeps the axis-aligned normal it was built with, and
/// large enough that the `+Y` face runs past every edge of the frame — the scene
/// is one flat lit surface and the cone on it, with no silhouette anywhere for a
/// reader or an assertion to take the shape off instead.
pub(super) const SPOT_FLOOR_SCALE: f32 = 8.0;

/// The floor [`Scene::Spot`], its two shadow siblings and [`Scene::Ssr`] all
/// stand on: the cube scaled by [`SPOT_FLOOR_SCALE`] and dropped so its `+Y`
/// face is the plane `y = 0`.
///
/// The cube spans half a unit either side of its origin, so the drop is half the
/// scale.
///
/// One helper rather than one per scene, on [`place_pyramids`]' terms: four
/// frames stand on the same plane at the same scale, and a floor that moved in
/// one of them would be a difference nobody asked for in a golden that is about
/// something else. What [`Scene::Ssr`] varies is the material row it places this
/// transform through, not the transform.
pub(super) fn spot_floor() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, -0.5 * SPOT_FLOOR_SCALE, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::splat(SPOT_FLOOR_SCALE))
}

/// The camera [`Scene::Spot`] is drawn with: straight down at the floor.
///
/// **Overhead rather than oblique, and the pixel assertions rest on that.** With
/// the cone's axis, the floor's normal and the view direction all `Y`, every
/// term in the shading — the cone, the distance falloff, Lambert and the
/// specular lobe alike — is a function of the distance from the frame's centre
/// alone, and each of them falls off with it. So the pool is a circle about a
/// pixel the test can name, and a profile out from that pixel is the cone's own
/// cross-section rather than a diagonal cut through an ellipse whose position a
/// test would have to reconstruct the projection to find.
///
/// `Y` is the view direction, so `up` cannot also be `Y`; `+Z` puts the floor's
/// `+Z` axis at the top of the frame.
pub(super) fn spot_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, SPOT_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// [`Scene::Spot`]'s one light: a cone pointing straight down at the floor.
///
/// Near-white rather than a colour of its own, because the floor's albedo is the
/// cube's green `+Y` face and a coloured light would tint the pool where the
/// point of it is to show the pool's *shape*.
pub(super) fn spot_light() -> crcbl_render::Light {
    crcbl_render::Light::Spot(crcbl_render::SpotLight {
        position: glam::Vec3::new(0.0, SPOT_HEIGHT, 0.0),
        radius: SPOT_REACH,
        color: glam::Vec3::new(1.0, 0.95, 0.85) * SPOT_INTENSITY,
        // Along the cone, away from the light — the opposite convention from the
        // sun's, which `crcbl_render::SpotLight::direction` is where it is
        // spelled out.
        direction: glam::Vec3::NEG_Y,
        inner_angle: (SPOT_CORE_RADIUS / SPOT_HEIGHT).atan(),
        outer_angle: (SPOT_EDGE_RADIUS / SPOT_HEIGHT).atan(),
        fill: false,
    })
}

/// Where [`Scene::SpotShadow`] puts its light.
///
/// **45° from vertical, and that angle is the whole scene.** The camera looks
/// straight down, so a light straight down too would throw every shadow directly
/// under the object that casts it, where the object's own image covers it — and
/// a camera lower than the light magnifies the caster more than the light does,
/// so the shadow can never grow out from under it. Tilting the light moves the
/// shadow sideways by the caster's height, which at 45° is one for one.
///
/// Close enough in that the cone's pool still fits the frame at
/// [`SPOT_SHADOW_OUTER_ANGLE`], and high enough that the tilt is a tilt rather
/// than a grazing light whose pool runs off the bottom of the frame.
pub(super) const SPOT_SHADOW_LIGHT_AT: glam::Vec3 = glam::Vec3::new(0.0, 1.2, 1.2);

/// How far [`Scene::SpotShadow`]'s light reaches, in world units.
///
/// Twice its distance to the floor's centre, on [`SPOT_REACH`]'s terms exactly:
/// the pool's edge is then the cone's doing rather than the radius'.
const SPOT_SHADOW_REACH: f32 = 3.4;

/// The half-angle at which [`Scene::SpotShadow`]'s cone closes, in radians.
///
/// Written as an angle rather than as a radius on the floor — unlike
/// [`SPOT_EDGE_RADIUS`] — because this cone lands on the floor at 45° and its
/// pool is an ellipse, so there is no one radius to name it by. Wide enough that
/// the pool covers the caster and the whole of the shadow it throws, narrow
/// enough that dark floor is still visible in the frame's corners.
const SPOT_SHADOW_OUTER_ANGLE: f32 = 0.28;

/// The half-angle of its bright core.
///
/// Far enough inside [`SPOT_SHADOW_OUTER_ANGLE`] that the shadow and the
/// penumbra are separate things in the frame: this scene's claim is about a dark
/// region with a lit region beside it, and a cone that was all penumbra would put
/// a gradient across both.
const SPOT_SHADOW_INNER_ANGLE: f32 = 0.18;

/// How much [`Scene::SpotShadow`] scales the pyramid by to get its caster.
///
/// The pyramid rather than a second cube, because the cube is already the floor
/// and one resident cannot be two instances of different sizes here. Small
/// enough that the pool has lit floor on both sides of the shadow, large enough
/// that the shadow is tens of pixels across at the extent
/// `tests/render_e2e.rs` renders.
const SPOT_SHADOW_CASTER_SCALE: f32 = 0.5;

/// How far above the floor [`Scene::SpotShadow`]'s camera stands.
///
/// Low enough that the pool fills a good part of the frame — the assertions
/// measure bands of it, and a distant camera makes each band a handful of
/// pixels. The light is at [`SPOT_SHADOW_LIGHT_AT`] and off the camera's axis
/// entirely, so nothing here has to clear it.
const SPOT_SHADOW_CAMERA_UP: f32 = 1.3;

/// [`Scene::SpotShadow`]'s caster: the pyramid, scaled and dropped so its base
/// sits exactly on the floor.
///
/// **On the floor rather than floating**, so the contact point of the shadow is
/// in the frame: a shadow detached from its caster is what too much depth bias
/// looks like, and a floating caster would hide that failure behind a gap that
/// is meant to be there.
pub(super) fn spot_shadow_caster() -> glam::Mat4 {
    // The pyramid's base is at `-PYRAMID_HALF_BASE` in its own space, so lifting
    // it by that much of the scale puts the base on `y = 0`.
    glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.4 * SPOT_SHADOW_CASTER_SCALE, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::splat(SPOT_SHADOW_CASTER_SCALE))
}

/// The camera [`Scene::SpotShadow`] is drawn with: straight down at the floor,
/// on [`spot_camera`]'s terms.
///
/// Overhead so the floor is a plane at a known scale and a pixel maps to a floor
/// position by a division — which is what lets the assertions name the band the
/// shadow falls in rather than searching for it.
pub(super) fn spot_shadow_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, SPOT_SHADOW_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        // `Y` is the view direction, so `up` cannot also be `Y`; `+Z` puts the
        // floor's `+Z` axis at the top of the frame, which is the direction the
        // light comes *from* and so the direction the shadow falls away from.
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// [`Scene::SpotShadow`]'s one light: a cone aimed at the floor's centre from
/// 45° up and behind it.
pub(super) fn spot_shadow_light() -> crcbl_render::Light {
    crcbl_render::Light::Spot(crcbl_render::SpotLight {
        position: SPOT_SHADOW_LIGHT_AT,
        radius: SPOT_SHADOW_REACH,
        color: glam::Vec3::new(1.0, 0.95, 0.85) * SPOT_INTENSITY,
        // Along the cone, away from the light — so from the light to the floor's
        // centre, which is what makes the pool's axis land on the frame's.
        direction: -SPOT_SHADOW_LIGHT_AT,
        inner_angle: SPOT_SHADOW_INNER_ANGLE,
        outer_angle: SPOT_SHADOW_OUTER_ANGLE,
        fill: false,
    })
}

/// How far above the floor [`Scene::PointShadow`] hangs its light.
///
/// **Low, and that is the scene.** A point light's six faces are picked by the
/// largest component of the direction from the light, so a receiver at `(x, -h)`
/// from a light `h` up is on the `-Y` face while `|x| < h` and on a side face
/// past that. A light high over a floor therefore puts the whole visible floor —
/// casters, shadows and all — on one face, and a frame drawn with every face
/// selection wired to that one would be identical. From here the four side faces
/// own everything past `|x| = h`, which is where both shadows fall.
///
/// Above the casters, or nothing casts anything; low enough that a caster a third
/// of its height throws a shadow several times its own length, which is what
/// makes the dark band wide enough to measure.
const POINT_LIGHT_UP: f32 = 0.5;

/// How far [`Scene::PointShadow`]'s light reaches, in world units.
///
/// Past the far end of both shadows, so the pool's edge is off the frame and
/// every band the assertions measure is lit by the same falloff — the claim is a
/// ratio between two bands equidistant from the light, and a radius cutting
/// through one of them would decide it.
const POINT_REACH: f32 = 3.0;

/// How far from the light's axis each of [`Scene::PointShadow`]'s casters
/// stands.
///
/// Past [`POINT_LIGHT_UP`], so a caster is already on the side face its shadow
/// falls across and the two are one face's business rather than a shadow
/// straddling a seam — the seam is real and untested here on purpose, and
/// `docs/backlog/rendering-shadow-atlas-gaps.md` is where that belongs.
pub(super) const POINT_CASTER_AT: f32 = 0.6;

/// How much [`Scene::PointShadow`] scales the pyramid by to get each caster.
///
/// Short next to [`POINT_LIGHT_UP`]: the shadow's tip is at
/// `POINT_CASTER_AT * up / (up - height)`, which runs away to infinity as a
/// caster approaches the light's own height. At this scale the tip lands
/// comfortably inside the frame.
const POINT_CASTER_SCALE: f32 = 0.3;

/// How far above the floor [`Scene::PointShadow`]'s camera stands.
///
/// High enough that both shadows and both of their mirror bands are inside the
/// frame: the far one reaches about `1.3` from the centre and the frame's short
/// half-axis on the floor is `up * tan(30°)`.
pub(super) const POINT_CAMERA_UP: f32 = 2.2;

/// The camera [`Scene::PointShadow`] is drawn with: straight down at the floor,
/// on [`spot_camera`]'s terms exactly.
pub(super) fn point_shadow_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, POINT_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        // `Y` is the view direction, so `up` cannot also be `Y`; `+Z` puts the
        // world's `+Z` axis at the top of the frame.
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// [`Scene::PointShadow`]'s one light: a point light just above the floor's
/// centre.
///
/// Near-white, on [`spot_light`]'s terms: the floor's albedo is the cube's green
/// `+Y` face and a coloured light would tint the bands the assertions compare
/// rather than leaving the comparison to the shadow.
pub(super) fn point_shadow_light() -> crcbl_render::Light {
    crcbl_render::Light::Point(crcbl_render::PointLight {
        position: glam::Vec3::new(0.0, POINT_LIGHT_UP, 0.0),
        radius: POINT_REACH,
        color: glam::Vec3::new(1.0, 0.95, 0.85) * SPOT_INTENSITY,
        fill: false,
    })
}

/// One of [`Scene::PointShadow`]'s casters: the pyramid, scaled and dropped so
/// its base sits on the floor, at `offset` from the light's axis.
///
/// **On the floor rather than floating**, on `spot_shadow_caster`'s terms: a
/// shadow detached from its caster is what too much depth bias looks like, and a
/// floating caster hides that behind a gap that is meant to be there.
pub(super) fn point_shadow_caster(offset: glam::Vec3) -> glam::Mat4 {
    // The pyramid's base is at `-0.4` in its own space, so lifting it by that
    // much of the scale puts the base on `y = 0`.
    glam::Mat4::from_translation(offset + glam::Vec3::new(0.0, 0.4 * POINT_CASTER_SCALE, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::splat(POINT_CASTER_SCALE))
}

/// The base-colour factor [`Scene::AreaLight`]'s floor shades through.
///
/// **Dark, and that is what makes the highlight the subject.** A rectangle's
/// specular lobe is `F0` of the radiance leaving its face — four per cent for a
/// dielectric — and this camera is nearly head-on to the floor, which is the one
/// angle where Fresnel adds nothing to that four per cent. The rectangle's
/// *diffuse* has no such factor, so on an ordinary floor it is the larger term
/// everywhere including inside the highlight.
///
/// Measured, not argued: the first frame of this scene put the floor through the
/// demo scene's tinted row and read a mean channel level of `255.0` inside the
/// highlight against `198.8` on its fill mirror — a ratio of `1.28`, with the
/// highlight clipped flat across the whole band, which is a golden that cannot
/// carry the edge it exists to show. Darkening the albedo does not touch the
/// specular term at all; at this factor the same measurement reads `194.6`
/// against `81.7`, unclipped.
///
/// A **grey** factor rather than a second tint, so the floor's colour is the
/// cube's own `+Y` face darkened and nothing else, and the roughness stays
/// `crcbl_render::scene::PYRAMID_ROUGHNESS`: the lobe is what
/// `tests/mesh_e2e/area_light.rs` chose that row for, and the lobe is what this
/// scene keeps.
pub(super) const AREA_ALBEDO: f32 = 0.15;

/// [`Scene::AreaLight`]'s floor row, in the description `area_scene` builds.
///
/// The demo scene's three rows and this one after them, so the three every other
/// fixture names keep the indices they have always had — `BLOOM_EMITTER`'s
/// arrangement exactly.
pub(super) const AREA_FLOOR: usize = 3;

/// [`Scene::AreaLight`]'s and [`Scene::FillLight`]'s scene: the engine's own,
/// with the dark glossy floor row appended.
///
/// A description of its own for [`Scene::Bloom`]'s reason — this is one of two
/// fixtures needing a material the demo scene does not have — and the only thing
/// that differs is that one row.
///
/// **One description for the two scenes rather than one each.** They are the
/// same experiment on two light kinds and the floor is the control: a row that
/// moved in one of them and not the other would leave the pair comparable only
/// by eye.
pub(super) fn area_scene() -> crate::render::scene::SceneDesc<'static> {
    let mut scene = crate::render::scene::demo();
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        base_color: [AREA_ALBEDO, AREA_ALBEDO, AREA_ALBEDO, 1.0],
        roughness: crate::render::scene::PYRAMID_ROUGHNESS,
        ..crate::shaders::mesh::GpuMaterial::UNTINTED
    });
    debug_assert_eq!(
        scene.materials.len() - 1,
        AREA_FLOOR,
        "the floor row is the one past the demo scene's three"
    );
    scene
}

/// How far above the floor [`Scene::AreaLight`] hangs each of its two strips.
///
/// **A rectangle's highlight is its own mirror image in the floor**, and the
/// mirror is what this height sets. With the eye on the axis, the reflection of
/// a strip sits at the strip's own position scaled by
/// `AREA_CAMERA_UP / (AREA_CAMERA_UP + AREA_STRIP_UP)` and is scaled by the same
/// factor — about seven tenths here, which puts [`AREA_STRIP_AT`]'s strips'
/// reflections at `1.0` from the axis and makes each about `0.61` long.
///
/// Low enough that the strip subtends a wide angle, which is what stops the
/// highlight collapsing into the lobe's own round blob: a light smaller than the
/// lobe draws a shape the *lobe* chose, and the whole claim here is that the
/// shape is the *rectangle's*. High enough that its reflection and its diffuse
/// pool are not the same spot, so the fill strip's side of the frame has a pool
/// with no gleam in it rather than nothing at all.
const AREA_STRIP_UP: f32 = 0.8;

/// Half the length of each of [`Scene::AreaLight`]'s strips, along `z`.
///
/// `tests/mesh_e2e/area_light.rs`'s `STRIP_LONG` unchanged, because the whole
/// point of this scene is that it is that file's light rather than a second
/// rectangle nobody has looked at.
const AREA_STRIP_LONG: f32 = 0.85;

/// Half its width, across that axis.
///
/// That file's `STRIP_SHORT` unchanged, and an order of magnitude under
/// [`AREA_STRIP_LONG`] for its reason: a near-square strip is its own rotation,
/// and a highlight that reaches as far across as it does along is one no
/// assertion can tell from a point light's.
const AREA_STRIP_SHORT: f32 = 0.07;

/// How far out along `x` each of [`Scene::AreaLight`]'s strips hangs from the
/// frame's axis.
///
/// The strips lie along `z` and are separated along `x`, which is the
/// arrangement that fits: each highlight runs about `0.6` up and down the frame
/// and reaches about `0.25` either side of its own axis once the lobe has
/// spread the reflection's few hundredths, so two of them side by side leave
/// most of the frame's width between them while both stay well inside its
/// height.
///
/// Far enough out that the two highlights are separate objects in the picture —
/// a frame where they touch has no floor between them for the comparison to
/// stand on — and near enough that both are inside the frame with margin. At
/// [`AREA_CAMERA_UP`]'s framing the frame covers about `1.54` of floor either
/// side of the axis and each highlight lands at about `1.0`.
const AREA_STRIP_AT: f32 = 1.4;

/// How far each strip's influence reaches from its own centre, in world units.
///
/// Comfortably past the frame's far corner, on `tests/mesh_e2e/area_light.rs`'s
/// `STRIP_REACH`'s terms: the quartic window `crcbl_render::RectLight::radius`
/// documents is then nowhere near its zero anywhere in the picture, so what
/// shapes this frame is the polygon integral and not the radius.
const AREA_REACH: f32 = 12.0;

/// The radiance leaving each strip's face.
///
/// `tests/mesh_e2e/area_light.rs`'s `STRIP_COLOR` at two fifths, keeping its hue
/// exactly. Well above one for that constant's reason — the scene target is
/// `Rgba16Float` and the tonemap is what brings it down — and below it for this
/// scene's: over `AREA_ALBEDO`'s floor the full figure clipped the highlight
/// flat, and a band of saturated pixels is a golden with no edge in it. **This
/// is the exposure and not the contrast**: every term in the frame scales with
/// it, so it moves where the highlight sits in the display range and not how far
/// it leads the floor beside it. At this figure the highlight's band reads
/// `194.6` of a possible `255`.
const AREA_RADIANCE: glam::Vec3 = glam::Vec3::new(8.8, 7.92, 6.76);

/// How far above the floor [`Scene::AreaLight`]'s camera stands.
///
/// Sets the scale of the picture on [`POINT_CAMERA_UP`]'s terms — the frame's
/// short half-axis on the floor is `up * tan(30°)` — and, with
/// [`AREA_STRIP_UP`], where each highlight lands. High enough that both
/// highlights and the floor either side of them are in frame; low enough that
/// each is tens of pixels across at the golden suite's 256×192.
const AREA_CAMERA_UP: f32 = 2.0;

/// The camera [`Scene::AreaLight`] and [`Scene::FillLight`] are drawn with:
/// straight down at the floor, on [`spot_camera`]'s terms exactly.
///
/// **On the axis the lights are mirrored about**, which is the whole of what
/// makes either comparison a control rather than an estimate: an off-axis eye
/// sees the two halves at different angles, and the specular lobe is a function
/// of that angle.
pub(super) fn area_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, AREA_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        // `Y` is the view direction, so `up` cannot also be `Y`; `+Z` puts the
        // world's `+Z` axis at the top of the frame, which is the axis the
        // strips run along.
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// The sun [`Scene::AreaLight`] and [`Scene::FillLight`] run under: **straight
/// down**, and barely there.
///
/// Both halves are load-bearing, on [`ao_sun`](super::screen_space::ao_sun)'s
/// terms and for a second reason of this scene's own.
///
/// * **Straight down** — a directional light along the view axis over a flat
///   floor contributes the same diffuse everywhere and a specular term that
///   depends only on the distance from the frame's centre. Two points mirrored
///   across the frame's axis therefore take *identical* sun, which is what makes
///   the mirror an exact control. Under the default sun's tilt they would not,
///   and the difference between them would be a sun term wearing the fill flag's
///   name. `crcbl_render::shadow` picks a second up vector for exactly this
///   direction, so the cascades are built rather than degenerate.
/// * **Barely there** — the claim is a ratio between the two mirrored
///   highlights, and a sun bright enough to be a large part of either is a sun
///   that decides the ratio. Turned down rather than removed, for
///   [`dimmed_sun`]'s reason: a sun that stopped contributing is a light row
///   that stopped working, and a scene without one would not notice.
pub(super) fn area_sun() -> crcbl_render::DirectionalLight {
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::Y,
        ..dimmed_sun(0.03, 0.09)
    }
}

/// One of [`Scene::AreaLight`]'s strips: lying along `z` at `x`, facing straight
/// down, and a fill light or not.
///
/// The half-extents stay with the axes rather than with the light — `tangent` is
/// the rectangle's `u` axis and `half_width` is measured along it — so the two
/// strips are the same rectangle in the same orientation and `fill` really is
/// the only field between them.
fn area_strip(x: f32, fill: bool) -> crcbl_render::Light {
    crcbl_render::Light::Rect(crcbl_render::RectLight {
        position: glam::Vec3::new(x, AREA_STRIP_UP, 0.0),
        radius: AREA_REACH,
        color: AREA_RADIANCE,
        // Away from the panel, at the floor below it — the convention
        // `crcbl_render::RectLight::direction` states.
        direction: glam::Vec3::NEG_Y,
        tangent: glam::Vec3::Z,
        half_width: AREA_STRIP_LONG,
        half_height: AREA_STRIP_SHORT,
        fill,
    })
}

/// [`Scene::AreaLight`]'s two strips: the ordinary one out along `-x`, the fill
/// one out along `+x`.
///
/// Two rows that differ in one boolean and in the sign of one coordinate. A
/// helper rather than two literals at the call site, so there is one place the
/// pair can be read and no way for a field to drift between them — which is the
/// same argument [`place_pyramids`] makes about the geometry it places.
pub(super) fn area_strips() -> [crcbl_render::Light; 2] {
    [
        area_strip(-AREA_STRIP_AT, false),
        area_strip(AREA_STRIP_AT, true),
    ]
}

/// How far above the floor each of [`Scene::FillLight`]'s four lights hangs.
///
/// **The gleam and the pool have to be different places, and this is what puts
/// them apart.** With the eye on the axis at [`AREA_CAMERA_UP`], a light at
/// horizontal offset `p` puts its specular highlight at `p` scaled by
/// `camera / (camera + up)` — [`AREA_STRIP_UP`]'s arithmetic — while its
/// brightest diffuse is under the light itself. A light on the floor would put
/// the two in the same spot and a light at the camera's own height would leave
/// the gleam on the axis, and in neither case would a band at the highlight be
/// measuring a lobe.
const FILL_LIGHT_UP: f32 = 0.8;

/// How far out along `x` each of [`Scene::FillLight`]'s lights hangs from the
/// frame's axis.
///
/// [`AREA_STRIP_AT`]'s offset for its reason: far enough out that the lit half's
/// highlight and the fill half's mirror of it are separate objects in the
/// picture with open floor between them, and near enough that both are inside
/// the frame with margin at [`AREA_CAMERA_UP`]'s framing.
const FILL_LIGHT_AT: f32 = 1.4;

/// How far out along `z` each **pair** sits from the frame's centre: the point
/// pair on `-z`, the spot pair on `+z`.
///
/// One frame carries both kinds because the flag is one flag — `Light::row`
/// sets [`FLAG_FILL`](crcbl_shaders::light::FLAG_FILL) from `Light::is_fill`,
/// which is one question asked of three variants — so a scene that drew the
/// kinds separately would be two frames of the same claim.
///
/// Split along `z` rather than `x` because `x` is the axis the mirror is about:
/// separating the pairs along it would put a point light and a spot light on
/// opposite sides of that mirror, and the two halves would then differ in a
/// light's *kind* as well as in its `fill`. Far enough apart that the four
/// highlights are four separate objects in the frame, and near enough that all
/// four are inside it — every size this scene is drawn at is wider than it is
/// tall, so this axis has the less room of the two.
const FILL_PAIR_Z: f32 = 0.7;

/// The radius of each [`Scene::FillLight`] spot's bright core where it lands on
/// the floor.
///
/// Written as a radius on the floor rather than as a half-angle, which is also
/// how [`fill_spot`] passes it — [`SPOT_CORE_RADIUS`]'s convention. Wide enough
/// to reach past the spot's own highlight, which sits [`FILL_LIGHT_AT`] and
/// [`FILL_PAIR_Z`] scaled by [`FILL_LIGHT_UP`]'s factor away from the point
/// under the light: a highlight sitting in the penumbra would have the cone's
/// ramp multiplying it, and the ramp is not what this frame is about.
const FILL_SPOT_CORE: f32 = 0.6;

/// The radius at which each of those cones has closed, on the same terms.
///
/// Comfortably outside [`FILL_SPOT_CORE`] so the cone is visibly a cone in the
/// picture — a spot whose penumbra is a step is one no reader can tell from a
/// point light — and the band between the two is where the frame says which kind
/// the row was read as.
const FILL_SPOT_EDGE: f32 = 0.95;

/// How far each of [`Scene::FillLight`]'s lights reaches from its own position.
///
/// [`AREA_REACH`]'s figure for its reason, and its own constant rather than that
/// one so the two scenes' framings stay independent: the quartic window
/// `crcbl_render::PointLight::radius` documents is nowhere near its zero
/// anywhere in the picture, so what shapes this frame is the inverse square, the
/// cone and the lobe rather than the radius.
const FILL_REACH: f32 = 12.0;

/// The colour each of [`Scene::FillLight`]'s four lights carries, intensity
/// included.
///
/// Near-white on [`spot_light`]'s terms: the floor is [`AREA_ALBEDO`]'s grey and
/// a coloured light would tint a frame whose whole subject is a *level*.
///
/// **Under one, where [`AREA_RADIANCE`] is well over it**, and the two are not
/// comparable figures: a rectangle's is the radiance leaving a face and this is
/// a punctual light's intensity, which the inverse square then divides by a
/// distance under a unit. **It is the exposure and not the contrast**, on that
/// constant's terms — every term in the frame scales with it, so it moves where
/// the highlights sit in the display range and not how far each leads its
/// mirror.
///
/// Swept rather than guessed. At four times this figure the highlight's band
/// read a flat `255.0` of a possible `255` and the frame's brightest channel was
/// saturated with it, which is a golden whose highlight has no falloff left in
/// it; here the band reads `203.4` and the brightest channel anywhere in the
/// frame is `232`.
const FILL_INTENSITY: glam::Vec3 = glam::Vec3::new(0.5, 0.475, 0.425);

/// One of [`Scene::FillLight`]'s point lights: on the point pair's row at `x`,
/// and a fill light or not.
fn fill_point(x: f32, fill: bool) -> crcbl_render::Light {
    crcbl_render::Light::Point(crcbl_render::PointLight {
        position: glam::Vec3::new(x, FILL_LIGHT_UP, -FILL_PAIR_Z),
        radius: FILL_REACH,
        color: FILL_INTENSITY,
        fill,
    })
}

/// One of [`Scene::FillLight`]'s spots: on the spot pair's row at `x`, pointing
/// straight down, and a fill light or not.
///
/// Straight down, and the mirror is what fixes that: reflecting about `x = 0`
/// has to carry each cone onto its twin's, so the aim may have no `x` component
/// at all. Straight down is the one such aim that also puts the cone's axis
/// through the brightest part of its own pool, which is what keeps the two
/// cones' footprints the same shape as well as the same size.
fn fill_spot(x: f32, fill: bool) -> crcbl_render::Light {
    crcbl_render::Light::Spot(crcbl_render::SpotLight {
        position: glam::Vec3::new(x, FILL_LIGHT_UP, FILL_PAIR_Z),
        radius: FILL_REACH,
        color: FILL_INTENSITY,
        // Along the cone, away from the light — `spot_light`'s convention, which
        // `crcbl_render::SpotLight::direction` is where it is spelled out.
        direction: glam::Vec3::NEG_Y,
        inner_angle: (FILL_SPOT_CORE / FILL_LIGHT_UP).atan(),
        outer_angle: (FILL_SPOT_EDGE / FILL_LIGHT_UP).atan(),
        fill,
    })
}

/// [`Scene::FillLight`]'s four lights: a point pair and a spot pair, the
/// ordinary one of each out along `-x` and the fill one out along `+x`.
///
/// A helper rather than four literals at the call site, on [`area_strips`]'
/// terms: this is the one place the mirror can be read, and there is no way for
/// a height, a reach or a colour to drift between a light and its twin.
pub(super) fn fill_light_pairs() -> [crcbl_render::Light; 4] {
    [
        fill_point(-FILL_LIGHT_AT, false),
        fill_point(FILL_LIGHT_AT, true),
        fill_spot(-FILL_LIGHT_AT, false),
        fill_spot(FILL_LIGHT_AT, true),
    ]
}

/// Builds [`Scene::Lights`]: the cube scene's geometry under three point lights.
pub(super) fn open_lights(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The cube scene's geometry exactly, so the two goldens differ
    // in their light lists and in nothing else.
    let mut renderer =
        forward_renderer(device, queue, format, &crate::render::scene::demo(), path)?;
    place_cube(&mut renderer, ForwardRenderer::spin(0.0));
    place_pyramids(&mut renderer);
    renderer.set_lights(&scene_lights());
    Ok(SceneState::Forward {
        camera: Camera::default().with_projection(Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        }),
        light: dim_sun(),
        renderer,
    })
}

/// Builds [`Scene::Spot`]: one cone of light on a flat floor.
pub(super) fn open_spot(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // **The cube alone, and it is the floor.** Every other resident
    // stays off: a pyramid beside the pool would be a second lit
    // shape in a frame whose whole content is meant to be one cone
    // on one flat surface.
    let mut renderer =
        forward_renderer(device, queue, format, &crate::render::scene::demo(), path)?;
    place_cube(&mut renderer, spot_floor());
    renderer.set_lights(&[spot_light()]);
    Ok(SceneState::Forward {
        camera: spot_camera(),
        light: spot_sun(),
        renderer,
    })
}

/// Builds [`Scene::SpotShadow`]: the spot floor with a caster in the light.
pub(super) fn open_spot_shadow(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The spot scene's floor exactly, with one thing added: the
    // pyramid, standing in the light. Everything else that differs
    // — the camera, the light's tilt — is what makes the shadow
    // separable from its caster, and `Scene::SpotShadow` is where
    // that is argued.
    let mut renderer =
        forward_renderer(device, queue, format, &crate::render::scene::demo(), path)?;
    place_cube(&mut renderer, spot_floor());
    place(
        &mut renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        spot_shadow_caster(),
    );
    renderer.set_lights(&[spot_shadow_light()]);
    Ok(SceneState::Forward {
        camera: spot_shadow_camera(),
        light: spot_sun(),
        renderer,
    })
}

/// Builds [`Scene::PointShadow`]: the spot floor with casters on two sides.
pub(super) fn open_point_shadow(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The spot-shadow scene's floor, with **two** casters on
    // different sides of the light: one out along `+X` and one out
    // along `-Z`, so their shadows fall across two different faces
    // of the light's map. One caster would prove a point light casts
    // *a* shadow, which is what a single working face already does.
    let mut renderer =
        forward_renderer(device, queue, format, &crate::render::scene::demo(), path)?;
    place_cube(&mut renderer, spot_floor());
    place(
        &mut renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        point_shadow_caster(glam::Vec3::new(POINT_CASTER_AT, 0.0, 0.0)),
    );
    place(
        &mut renderer,
        DEMO_PYRAMID,
        DEMO_TINTED,
        point_shadow_caster(glam::Vec3::new(0.0, 0.0, -POINT_CASTER_AT)),
    );
    renderer.set_lights(&[point_shadow_light()]);
    Ok(SceneState::Forward {
        camera: point_shadow_camera(),
        light: spot_sun(),
        renderer,
    })
}

/// Builds [`Scene::AreaLight`]: a dark glossy floor under two strip lights.
pub(super) fn open_area_light(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // **The floor alone, and it is the cube.** Nothing stands on it,
    // for `Scene::Spot`'s reason and one sharper: an area light's
    // whole difference from a point light is the *shape* of its
    // highlight, and a second object in the frame is something a
    // reader — or an assertion — can take that shape off instead.
    // The cube is placed rather than parked, so it is still the
    // first insertion and still holds the pool slot every other
    // forward scene gives it, and it is placed through the dark
    // glossy row `area_scene` appends for it.
    let mut renderer = forward_renderer(device, queue, format, &area_scene(), path)?;
    place(&mut renderer, DEMO_CUBE, AREA_FLOOR, spot_floor());
    // **The reflection pair, refused**, on `Scene::Probes`' terms
    // and with a sharper exposure: this floor carries
    // `PYRAMID_ROUGHNESS`, which is under `ssr.slang`'s cutoff, so a
    // march over the depth buffer would write into exactly the
    // pixels the highlight is measured in. It would also put this
    // scene in `tests/render_e2e.rs`'s `path_lsb_channels` budget
    // for a term the scene is not about — with the pair refused, the
    // two geometry paths draw this frame byte for byte.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    renderer.set_lights(&area_strips());
    Ok(SceneState::Forward {
        camera: area_camera(),
        light: area_sun(),
        renderer,
    })
}

/// Builds [`Scene::FillLight`]: the area-light floor under the fill pairs.
pub(super) fn open_fill_light(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // `Scene::AreaLight`'s floor, placed the same way and through
    // the same row, and one more reason of this scene's own for the
    // floor being the only thing in it: a fill light is refused a
    // shadow tile and its lit twin is handed one, so a caster here
    // would put a shadow on one half of the mirror and nothing on
    // the other, and the difference the bands measure would be a
    // shadow wearing the fill flag's name.
    let mut renderer = forward_renderer(device, queue, format, &area_scene(), path)?;
    place(&mut renderer, DEMO_CUBE, AREA_FLOOR, spot_floor());
    // **The reflection pair, refused**, on `Scene::AreaLight`'s
    // terms exactly: this is that floor and it carries that
    // roughness, which is under `ssr.slang`'s cutoff, so a march
    // over the depth buffer would write into the pixels the
    // highlights are measured in.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    renderer.set_lights(&fill_light_pairs());
    Ok(SceneState::Forward {
        camera: area_camera(),
        light: area_sun(),
        renderer,
    })
}
