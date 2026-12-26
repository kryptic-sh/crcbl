//! The atmosphere, sun-disc, mirror and sky-ambient fixtures.

use super::build::forward_renderer;
use super::*;

/// The three suns [`atmosphere_forward`] draws its sky under.
///
/// Not normalised, deliberately: `crcbl_render::Atmosphere` normalises on the
/// way in, and handing it a vector that is already unit would leave that
/// untested. The three are chosen to bracket what the sky-view LUT's two axes
/// have to get right — a sun overhead, where the field is azimuthally symmetric
/// and the column map cannot be observed at all; a sun low and **across** the
/// camera's forward, where the bright limb is at the frame's edge; and a sun
/// low and **behind** the frame's centre, where it is not on screen and the
/// aureole is only its glow.
pub const ATMOSPHERE_SUNS: [[f32; 3]; 3] = [[0.0, 4.0, 0.0], [3.0, 1.0, 0.0], [0.0, 0.35, -2.0]];

/// How bright the sun is above the atmosphere in [`atmosphere_forward`].
///
/// One in every channel, so what the frame shows is the atmosphere's own
/// transfer and not an exposure — and so a test predicting a pixel has one
/// fewer number to be wrong about. `crcbl_shaders::atmosphere`'s
/// `the_sky_is_linear_in_the_suns_illuminance` is what says the rest of the
/// range is this one scaled.
const ATMOSPHERE_ILLUMINANCE: f32 = 1.0;

/// The atmosphere [`atmosphere_forward`] draws under sun `index`.
///
/// **Public because the test predicts the frame from it**, on
/// [`probe_grid`]'s terms: the claim is that the device's sky and
/// `crcbl_shaders::atmosphere::SkyView`'s are the same sky, and a test that
/// built its own atmosphere would be comparing two guesses.
///
/// # Panics
///
/// If `index` is not one of [`ATMOSPHERE_SUNS`].
#[must_use]
pub fn atmosphere_sky(index: usize) -> crcbl_render::Atmosphere {
    let sun = ATMOSPHERE_SUNS[index];
    crcbl_render::Atmosphere {
        sun_direction: glam::Vec3::from_array(sun),
        sun_illuminance: glam::Vec3::splat(ATMOSPHERE_ILLUMINANCE),
        altitude_km: 0.0,
        km_per_unit: crate::shaders::atmosphere::KM_PER_METRE,
    }
}

/// The sky-view LUT [`atmosphere_sky`] resolves to, marched on the host.
///
/// The mirror the device frame is read against. It goes through
/// `crcbl_render::Atmosphere` rather than being built from
/// `ATMOSPHERE_SUNS` directly, so the normalisation the renderer applies is on
/// this side of the comparison too.
///
/// # Panics
///
/// If `index` is not one of [`ATMOSPHERE_SUNS`].
#[must_use]
pub fn atmosphere_view(index: usize) -> crate::shaders::atmosphere::SkyView {
    crate::shaders::atmosphere::SkyView::build(&atmosphere_sky(index).parameters())
}

/// Where [`atmosphere_forward`] is seen from.
///
/// Public so the test can unproject a pixel into the same world ray
/// `sky.slang` does — the two matrices are this camera's, and reproducing them
/// from a second spelling is how a test ends up measuring its own arithmetic.
///
/// It looks a little above the horizon along `−Z`, so the frame spans the band
/// where an atmosphere actually changes: the horizon's own bright rim at the
/// bottom, the zenith's blue at the top.
#[must_use]
pub fn atmosphere_camera() -> Camera {
    Camera {
        eye: glam::Vec3::ZERO,
        target: glam::Vec3::new(0.0, 0.25, -1.0),
        up: glam::Vec3::Y,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.05,
        },
    }
}

/// An empty scene under [`atmosphere_sky`]: every pixel of the frame is the
/// atmosphere.
///
/// **No instances at all**, which is the point rather than a shortcut. The sky
/// pass draws where the depth attachment is still the reversed-Z far plane, so
/// a frame with nothing in it is a frame that is entirely the sky pass's
/// output — and a band read anywhere in it is the LUT along one ray, with no
/// surface's shading between the two.
///
/// **Every effect refused**, on `Scene::Probes`' terms and more of them: bloom
/// would bleed the bright limb across the frame, the reflection pass and the
/// occlusion pass would both read the background they are not about, and the
/// antialiasing passes would filter the very gradient this measures.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built.
///
/// # Panics
///
/// If `index` is not one of [`ATMOSPHERE_SUNS`].
pub fn atmosphere_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    index: usize,
) -> Result<ForwardScene, OffscreenError> {
    let mut renderer =
        ForwardRenderer::with_scene(device, queue, format, &crate::render::scene::demo())?;
    renderer.set_effect_request(EffectRequest {
        camera: crcbl_render::RenderEffects::empty(),
        ..EffectRequest::default()
    });
    renderer.set_atmosphere(Some(atmosphere_sky(index)));
    Ok(ForwardScene {
        camera: atmosphere_camera(),
        // A sun that lights nothing, since there is nothing to light: the
        // frame's whole content is the background, and a directional light
        // would only put an ambient term where no surface is.
        sun: crcbl_render::DirectionalLight {
            color: glam::Vec3::ZERO,
            ambient: glam::Vec3::ZERO,
            ..crcbl_render::DirectionalLight::default()
        },
        renderer: Box::new(renderer),
    })
}

/// How bright the sun is above the atmosphere in [`sun_disc_forward`].
///
/// **Far under [`ATMOSPHERE_ILLUMINANCE`], and the disc's own arithmetic is
/// why.** A radiance integrated over the solid angle it fills is an
/// illuminance, so the sun's disc is its illuminance over
/// `crcbl_shaders::atmosphere::SUN_SOLID_ANGLE` — about fourteen thousand times
/// it. A sun of one would put every pixel of the disc four orders of magnitude
/// past the top of an eight-bit frame, and the fixture would measure a white
/// circle: true, and true of any disc of any colour with any profile.
///
/// This lands the disc's centre in the upper half of the range with its limb
/// well inside it, so the frame carries Hillaire's curve rather than a clipped
/// silhouette of it. The sky around it is then very dark, which is the same
/// scaling and is not a problem: the LUT has its own fixture.
const SUN_DISC_ILLUMINANCE: f32 = 6.5e-5;

/// Which of [`ATMOSPHERE_SUNS`] [`sun_disc_forward`] frames.
///
/// The low sun facing the camera. **Low**, so the transmittance along the sun's
/// own direction has taken enough blue out to be read off the frame — a sun
/// overhead draws a disc that is very nearly the illuminance's own colour, and
/// a fixture that could not tell the two apart would not be measuring the
/// transmittance at all.
const SUN_DISC_SUN: usize = 2;

/// The vertical field of view [`sun_disc_camera`] frames the disc with, in
/// radians.
///
/// **Two degrees**, which is not a camera anybody would ship and is the whole
/// point: the sun is 0.533° across, so at a normal lens it is one or two pixels
/// and a fixture could only ask whether they are bright. At this lens the disc
/// is about a quarter of the frame's height, and the limb-darkening profile,
/// the edge and the reddening are each several dozen pixels of picture.
const SUN_DISC_FOV_Y: f32 = 2.0 * std::f32::consts::PI / 180.0;

/// The atmosphere [`sun_disc_forward`] draws.
///
/// [`ATMOSPHERE_SUNS`]' low sun at `SUN_DISC_ILLUMINANCE`. **Public because
/// the test predicts the frame from it**, on [`atmosphere_sky`]'s terms.
#[must_use]
pub fn sun_disc_sky() -> crcbl_render::Atmosphere {
    crcbl_render::Atmosphere {
        sun_direction: glam::Vec3::from_array(ATMOSPHERE_SUNS[SUN_DISC_SUN]),
        sun_illuminance: glam::Vec3::splat(SUN_DISC_ILLUMINANCE),
        altitude_km: 0.0,
        km_per_unit: crate::shaders::atmosphere::KM_PER_METRE,
    }
}

/// The sky-view LUT [`sun_disc_sky`] resolves to, marched on the host.
///
/// [`atmosphere_view`]'s job for this scene, and it goes through
/// `crcbl_render::Atmosphere` for that function's reason — the normalisation
/// the renderer applies is on this side of the comparison too. It carries the
/// disc as well as the scattered sky: `SkyView::drawn_radiance` is what the
/// frame is read against.
#[must_use]
pub fn sun_disc_view() -> crate::shaders::atmosphere::SkyView {
    crate::shaders::atmosphere::SkyView::build(&sun_disc_sky().parameters())
}

/// The camera [`sun_disc_forward`] is seen through: at the origin, looking
/// **straight at the sun** through `SUN_DISC_FOV_Y`, two degrees of it.
///
/// The target is [`sun_disc_sky`]'s own unnormalised direction rather than a
/// second spelling of it, so the disc lands at the middle of the frame by
/// construction and not by a number somebody worked out once.
///
/// Public so the test can unproject a pixel into the same world ray
/// `sky.slang` does — [`atmosphere_camera`]'s reason.
#[must_use]
pub fn sun_disc_camera() -> Camera {
    Camera {
        eye: glam::Vec3::ZERO,
        target: glam::Vec3::from_array(ATMOSPHERE_SUNS[SUN_DISC_SUN]),
        up: glam::Vec3::Y,
        projection: Projection::Perspective {
            fov_y: SUN_DISC_FOV_Y,
            near: 0.05,
        },
    }
}

/// An empty scene under [`sun_disc_sky`], framed on the sun itself.
///
/// [`atmosphere_forward`] with a long lens: no instances, so every pixel is
/// `sky.slang`'s background arm, and every effect refused so that nothing
/// filters the profile this measures. Bloom in particular would take the
/// brightest thing in the frame and spread it over the disc's own edge, which
/// is the edge the fixture is about.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built.
pub fn sun_disc_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
) -> Result<ForwardScene, OffscreenError> {
    let mut renderer =
        ForwardRenderer::with_scene(device, queue, format, &crate::render::scene::demo())?;
    renderer.set_effect_request(EffectRequest {
        camera: crcbl_render::RenderEffects::empty(),
        ..EffectRequest::default()
    });
    renderer.set_atmosphere(Some(sun_disc_sky()));
    Ok(ForwardScene {
        camera: sun_disc_camera(),
        // Nothing to light — see [`atmosphere_forward`], whose sun this is.
        sun: crcbl_render::DirectionalLight {
            color: glam::Vec3::ZERO,
            ambient: glam::Vec3::ZERO,
            ..crcbl_render::DirectionalLight::default()
        },
        renderer: Box::new(renderer),
    })
}

/// The sun [`Scene::AtmosphereMirror`]'s atmosphere is built around.
///
/// Not normalised, for [`ATMOSPHERE_SUNS`]' reason: `crcbl_render::Atmosphere`
/// normalises on the way in.
///
/// Both components are the scene. The horizontal part is `(1, 0, -1)`, which is
/// **45° to the right of the camera's forward** — see
/// [`atmosphere_mirror_camera`] — so the sun's own azimuth sits just outside
/// the frame's right edge and the band reflected there is a few degrees off the
/// limb while the band at the mirrored column is nearly ninety degrees away
/// from it. The vertical part puts the sun about eleven degrees up: low enough
/// that the aureole is the brightest thing the LUT holds and high enough that
/// the band elevations this scene measures at — about fifteen degrees — are
/// still inside it.
const ATMOSPHERE_MIRROR_SUN: [f32; 3] = [1.0, 0.28, -1.0];

/// How rough [`Scene::AtmosphereMirror`]'s floor is.
///
/// **Not zero, and the reason is a constant a test would otherwise have to
/// copy.** `mesh.slang` clamps a material's roughness to its own
/// `MIN_ROUGHNESS` before shading and before the reflectivity store, and that
/// number has no Rust mirror — so a floor authored at zero would reload as a
/// level the host could only predict by re-spelling a shader constant. Above
/// it, `crcbl_shaders::ssr::stored_roughness` is the whole of what the
/// attachment does to this value, and that function is already public for
/// exactly this.
///
/// It is far under `ssr.slang`'s `ROUGHNESS_CUTOFF`, so the sharpness ramp —
/// which is also the share of the reflection that reads the sky-view LUT
/// rather than the three bands — is close to one.
pub const ATMOSPHERE_MIRROR_ROUGHNESS: f32 = 0.05;

/// How far above the floor [`Scene::AtmosphereMirror`]'s eye stands, in world
/// units.
///
/// One, and nothing rests on the value: the camera is level, so a floor pixel's
/// reflected *direction* is a function of the pixel alone and the eye height
/// only decides which floor point that pixel is. What it does have to be is
/// above the floor and well inside the near plane.
const ATMOSPHERE_MIRROR_EYE_UP: f32 = 1.0;

/// How wide [`Scene::AtmosphereMirror`]'s floor plate is, in world units.
///
/// **Large enough that its far edge lands within a pixel of the horizon**,
/// which is what makes the frame floor below the middle row and sky above it
/// with nothing between. A plate ending short of the horizon would show a strip
/// of the sky-view LUT's lower hemisphere — deliberately black — as a dark band
/// across the picture, and a band a reader would have to be told to ignore.
///
/// At this size the far edge sits about `0.29°` below the horizon, against the
/// `0.31°` a row of the golden's extent spans — so it is inside the first row
/// under the middle one.
const ATMOSPHERE_MIRROR_FLOOR_SCALE: f32 = 400.0;

/// The atmosphere [`Scene::AtmosphereMirror`] is drawn under.
///
/// **Public because the test predicts the frame from it**, on
/// [`atmosphere_sky`]'s terms: the claim is that the mirror's reflection is the
/// host's own `SkyView` along the reflected direction, and a test that built
/// its own atmosphere would be comparing two guesses.
#[must_use]
pub fn atmosphere_mirror_sky() -> crcbl_render::Atmosphere {
    crcbl_render::Atmosphere {
        sun_direction: glam::Vec3::from_array(ATMOSPHERE_MIRROR_SUN),
        sun_illuminance: glam::Vec3::splat(ATMOSPHERE_ILLUMINANCE),
        altitude_km: 0.0,
        km_per_unit: crate::shaders::atmosphere::KM_PER_METRE,
    }
}

/// The sky-view LUT [`atmosphere_mirror_sky`] resolves to, marched on the host.
///
/// [`atmosphere_view`]'s job for this scene, and it goes through
/// `crcbl_render::Atmosphere` for that function's reason — the normalisation
/// the renderer applies is on this side of the comparison too.
#[must_use]
pub fn atmosphere_mirror_view() -> crate::shaders::atmosphere::SkyView {
    crate::shaders::atmosphere::SkyView::build(&atmosphere_mirror_sky().parameters())
}

/// The camera [`Scene::AtmosphereMirror`] is drawn with: level, on the `+Y`
/// axis, looking along `-Z`.
///
/// **Level, and every band rests on that.** With the eye's forward horizontal,
/// a pixel's view ray has an elevation that depends on its row and its column
/// only through `|ndc.x|`, so two pixels at mirrored columns of one row look
/// down at exactly the same angle and their reflections rise at exactly the
/// same angle. The three-band gradient is a function of that elevation alone
/// and therefore predicts the two identically; the sky-view LUT has an azimuth
/// in it and does not. That difference is this fixture's whole subject.
///
/// It is also what puts the horizon on the frame's middle row, so the picture
/// is floor under sky with no tilt to reconstruct.
///
/// Public so the test can unproject a pixel into the same world ray the shaders
/// do — [`atmosphere_camera`]'s reason.
#[must_use]
pub fn atmosphere_mirror_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, ATMOSPHERE_MIRROR_EYE_UP, 0.0),
        target: glam::Vec3::new(0.0, ATMOSPHERE_MIRROR_EYE_UP, -1.0),
        up: glam::Vec3::Y,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.05,
        },
    }
}

/// [`Scene::AtmosphereMirror`]'s mesh index, the one past the demo scene's
/// four.
pub(super) const ATMOSPHERE_MIRROR_MESH: usize = 4;

/// [`Scene::AtmosphereMirror`]'s floor: **one authored quad**, in the plane
/// `y = 0` and facing `+Y`, [`ATMOSPHERE_MIRROR_FLOOR_SCALE`] on a side.
///
/// **Not the demo cube, and that is the fixture rather than a preference.**
/// `crcbl_shaders::mesh::FACES` gives every face of that cube a vertex colour —
/// the `+Y` one is green — and `mesh.slang` multiplies it into the albedo, so a
/// mirror made of it has a green `F0` and reflects a green sky. This scene's
/// claim is an absolute comparison against a host `SkyView`, so the surface has
/// to be the neutral one: a white vertex tint, a white material factor, and an
/// `F0` of exactly one that needs no rounding step modelled on the host.
///
/// `double_sided_quad_mesh` is the same construction facing the other way, and
/// the paragraphs it carries about the cluster's cone and the absent tangents
/// are this function's too.
pub(super) fn atmosphere_mirror_mesh() -> crate::render::scene::MeshDesc<'static> {
    plate_mesh("atmosphere mirror floor", ATMOSPHERE_MIRROR_FLOOR_SCALE)
}

/// The light [`Scene::AtmosphereMirror`] runs under: the atmosphere's own sun
/// direction, and **no light at all**.
///
/// The direction is the sun's so the frame is honest about where its sky's sun
/// is; the colour and the ambient are zero so nothing in the frame is lit by
/// it. Both halves are load-bearing: a metallic floor has no diffuse lobe, so
/// what a non-zero colour would add is the specular gleam of a directional
/// light — a second bright term on the very floor whose reflection the bands
/// measure, and one the host would have to model to predict a pixel.
pub(super) fn atmosphere_mirror_sun() -> crcbl_render::DirectionalLight {
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::from_array(ATMOSPHERE_MIRROR_SUN).normalize(),
        color: glam::Vec3::ZERO,
        ambient: glam::Vec3::ZERO,
    }
}

/// [`Scene::AtmosphereMirror`]'s material row: the one past the demo scene's
/// three.
pub(super) const ATMOSPHERE_MIRROR_MATERIAL: usize = 3;

/// [`Scene::AtmosphereMirror`]'s scene: the demo scene with
/// [`atmosphere_mirror_mesh`] appended and one material row after it — a white
/// conductor at [`ATMOSPHERE_MIRROR_ROUGHNESS`].
///
/// White and fully metallic, which is what makes the prediction short: `F0` is
/// `(1, 1, 1)` exactly, it stores into the `Rgba8Unorm` reflectivity attachment
/// without a rounding step, and the split-sum's `f0 · scale + bias` is the
/// table's own energy at that roughness rather than a tint the host would have
/// to carry through.
pub(super) fn atmosphere_mirror_scene() -> crate::render::scene::SceneDesc<'static> {
    let mut scene = crate::render::scene::demo();
    scene.meshes.push(atmosphere_mirror_mesh());
    debug_assert_eq!(
        scene.meshes.len() - 1,
        ATMOSPHERE_MIRROR_MESH,
        "the plate is the mesh past the demo scene's four"
    );
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        metallic: 1.0,
        roughness: ATMOSPHERE_MIRROR_ROUGHNESS,
        ..crate::shaders::mesh::GpuMaterial::UNTINTED
    });
    debug_assert_eq!(
        scene.materials.len() - 1,
        ATMOSPHERE_MIRROR_MATERIAL,
        "the conductor is the row past the demo scene's three"
    );
    scene
}

/// The three bands [`Scene::GradientMirror`]'s sky is authored as.
///
/// **Public because the test predicts the frame from it**, on
/// [`atmosphere_mirror_sky`]'s terms exactly: the claim is that the floor
/// reflects `crcbl_shaders::sky_prefilter`'s convolution of these three bands,
/// and a test that authored its own sky would be comparing two guesses. It is
/// the shader crate's record rather than [`crcbl_render::Sky`] so that the one
/// value serves both sides — `gradient_mirror_sky` is the renderer's view of
/// it, and the prediction reads the bands themselves.
///
/// Warm at the horizon and deep blue at the zenith, so the bands are three
/// different colours and the elevations this frame reflects — the horizon at
/// the middle row, steepening towards the bottom — read as a gradient in every
/// channel rather than as one number. A convolution that collapsed the bands
/// to their mean would draw a flat plate.
///
/// The ground band is what a ray below the horizon would see, and no ray in
/// this frame looks there — that is a gap in the tree rather than this
/// fixture's job. It is well under the horizon's, so the little a near-mirror
/// lobe reaches down for is a rounding step rather than a second bright band,
/// and so the *background* under the horizon is unmistakably darker than the
/// floor drawn over it.
///
/// Every band is far under one, so `tonemap.slang`'s `saturate` is the
/// identity on this frame and the host's prediction has no clamp to model.
pub const GRADIENT_MIRROR_SKY: crate::shaders::sky::SkyGradient =
    crate::shaders::sky::SkyGradient {
        zenith: [0.02, 0.05, 0.15],
        horizon: [0.30, 0.20, 0.10],
        ground: [0.05, 0.04, 0.03],
    };

/// [`GRADIENT_MIRROR_SKY`] in the form [`ForwardRenderer::set_sky`] takes.
///
/// [`ForwardRenderer::set_sky`]: crcbl_render::ForwardRenderer::set_sky
pub(super) fn gradient_mirror_sky() -> crcbl_render::Sky {
    crcbl_render::Sky {
        zenith: glam::Vec3::from_array(GRADIENT_MIRROR_SKY.zenith),
        horizon: glam::Vec3::from_array(GRADIENT_MIRROR_SKY.horizon),
        ground: glam::Vec3::from_array(GRADIENT_MIRROR_SKY.ground),
    }
}

/// [`Scene::Probes`]' room under an atmosphere and nothing else: **the frame
/// whose floor is lit by the sky's L1 rows alone.**
///
/// **What `frame.sky_sh_*` is for, on a device.**
/// `crcbl_render::ForwardRenderer`'s frame block carries
/// `crcbl_shaders::atmosphere::SkyView::irradiance` of the marched LUT and
/// `mesh.slang`'s `sky_irradiance` evaluates it as three dot products — and
/// until this fixture no frame in the tree shaded a surface through those
/// rows. [`atmosphere_forward`] puts no geometry in its scene at all, and
/// [`Scene::AtmosphereMirror`]'s floor is a conductor, whose diffuse albedo is
/// exactly zero and so has nothing for an ambient term to reach.
///
/// **The floor is left with exactly one term.** `probe_sun`'s light has no
/// colour and no ambient, the demo scene authors no probes, and the reflection
/// pair is refused on [`Scene::Probes`]' terms — so `mesh.slang`'s ambient sum
/// is `0 + sky_irradiance(N) + 0`, and a floor pixel is that times the floor's
/// own albedo through the tonemap's identity and the sRGB encode. Every band
/// `tests/render_e2e.rs` reads is therefore an absolute prediction rather than
/// a ratio.
///
/// **The atmosphere is a parameter**, on [`ssr_forward`]'s terms: a floor lit
/// by a sky and a floor lit by anything else look alike, so the fixture is
/// drawn with an atmosphere and without one and the second frame is what says
/// the term arrived from the sky rather than from the fixture.
///
/// The room and the camera are [`Scene::Probes`]', so the eye looks straight
/// down at the plane `y = 0` and every measured pixel is floor facing `+Y`.
/// One normal is one prediction: `sky_irradiance` reads the normal and nothing
/// else, so this floor is uniform and a band may be read anywhere on it.
///
/// That one normal is also the whole of what this pose cannot say, and
/// [`sky_ambient_wall_forward`] is the pose that can: `+Y` multiplies the
/// row's two horizontal lanes by zero, so no band of *this* frame observes
/// them.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built.
pub fn sky_ambient_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    atmosphere: Option<crcbl_render::Atmosphere>,
) -> Result<ForwardScene, OffscreenError> {
    let mut renderer =
        ForwardRenderer::with_scene(device, queue, format, &crate::render::scene::demo())?;
    // `Scene::Probes`' refusal and its reason: the measured pixels are a
    // diffuse ambient term predicted absolutely, and a rough surface's
    // environment specular would be an unmodelled second term in every one of
    // them.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    renderer.set_atmosphere(atmosphere);
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, probe_room());
    Ok(ForwardScene {
        camera: probe_camera(),
        sun: probe_sun(),
        renderer: Box::new(renderer),
    })
}

/// The face of `crcbl_shaders::mesh::OPEN_BOX_FACES` that fills
/// [`sky_ambient_wall_forward`]'s frame.
///
/// **Public because the test predicts the frame from it**, on [`probe_grid`]'s
/// terms: the band's albedo and its normal are both this face's own, and a
/// test that named a wall of its own would be predicting a surface the frame
/// does not draw.
pub const SKY_AMBIENT_WALL_FACE: &str = "-Z wall";

/// How far in front of [`SKY_AMBIENT_WALL_FACE`] [`sky_ambient_wall_camera`]
/// stands, in world units.
///
/// **Close enough that the frame is nothing but that wall.** The frame's short
/// half-axis covers this distance times the tangent of half [`probe_camera`]'s
/// field of view, which is under the wall's own half-height — so the floor
/// below it and the room's open top above it are both outside the frustum, and
/// every pixel of the frame carries the wall's one normal. The long axis is the
/// short one times the frame's aspect and stays inside the wall's half-width
/// for any aspect under the room's own width-to-height ratio.
///
/// Far enough that the bands `tests/render_e2e.rs` reads clear every edge of
/// the wall by more than `crcbl_render::ForwardRenderer`'s occlusion radius,
/// which is that file's `PROBE_BAND_AT` condition on the floor bands exactly:
/// a band close enough to an edge to be darkened would be measuring
/// `ssao.slang` instead of the sky.
const SKY_AMBIENT_WALL_BACK: f32 = 1.2;

/// Where [`sky_ambient_wall_forward`] is seen from: level with the middle of
/// [`SKY_AMBIENT_WALL_FACE`] and facing it square on.
///
/// [`probe_camera`]'s own projection, spread from it rather than written out
/// again, so the two poses differ in where the eye stands and in nothing else.
fn sky_ambient_wall_camera() -> Camera {
    let middle = glam::Vec3::new(0.0, 0.5 * PROBE_ROOM_HEIGHT, -0.5 * PROBE_ROOM_DEPTH);
    Camera {
        eye: middle + glam::Vec3::Z * SKY_AMBIENT_WALL_BACK,
        target: middle,
        up: glam::Vec3::Y,
        ..probe_camera()
    }
}

/// [`sky_ambient_forward`] from the pose that fills the frame with a **wall**:
/// the same room, the same refusals and the same colourless sun, seen from
/// `sky_ambient_wall_camera`.
///
/// **The one thing the floor pose cannot say.** `mesh.slang`'s
/// `sky_irradiance` is `dot(sh, float4(N, 1))`, and a normal of `+Y`
/// multiplies the row's `x` and `z` lanes by zero — so every band
/// [`sky_ambient_forward`]'s frame offers reads the `y` lane and the constant
/// band and nothing else, whatever the other two hold. This wall's normal is
/// `+Z`, so a band on it is the first measurement in the tree that a wrong
/// horizontal lane can move.
///
/// The frame is that one face throughout, so a band may be read anywhere in it
/// for [`sky_ambient_forward`]'s reason: one normal is one prediction.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built.
pub fn sky_ambient_wall_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    atmosphere: Option<crcbl_render::Atmosphere>,
) -> Result<ForwardScene, OffscreenError> {
    Ok(ForwardScene {
        camera: sky_ambient_wall_camera(),
        ..sky_ambient_forward(device, queue, format, atmosphere)?
    })
}

/// Builds [`Scene::AtmosphereMirror`]: the plate reflecting the atmosphere.
pub(super) fn open_atmosphere_mirror(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The floor, and nothing else in the frame — see the variant.
    // It is a plate of its own rather than the demo cube, for the
    // reason `atmosphere_mirror_mesh` gives: that cube's faces
    // carry vertex colours and a green mirror is not what this
    // fixture is predicting.
    let mut renderer = forward_renderer(device, queue, format, &atmosphere_mirror_scene(), path)?;
    // **The reflection pair and nothing else.** Shadows have no
    // caster and no lit surface to fall on; the occlusion pass
    // scales an ambient term a conductor does not have; the
    // antialiasing resolve would filter the very gradient the
    // bands measure. Each of those is a term the host would have
    // to model to predict a floor pixel, and none of them is what
    // this frame is about.
    renderer.set_effect_request(EffectRequest {
        camera: RenderEffects::REFLECTIONS,
        ..EffectRequest::default()
    });
    renderer.set_atmosphere(Some(atmosphere_mirror_sky()));
    // Authored at its final size, so the instance carries the
    // identity: a plate whose corners are already world-space is
    // one fewer transform between the fixture and the host's own
    // prediction of a reflected ray.
    place(
        &mut renderer,
        ATMOSPHERE_MIRROR_MESH,
        ATMOSPHERE_MIRROR_MATERIAL,
        glam::Mat4::IDENTITY,
    );
    Ok(SceneState::Forward {
        camera: atmosphere_mirror_camera(),
        light: atmosphere_mirror_sun(),
        renderer,
    })
}

/// Builds [`Scene::GradientMirror`]: the same plate reflecting the gradient sky.
pub(super) fn open_gradient_mirror(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The arm above with `set_sky` in place of `set_atmosphere`,
    // and everything else shared: the same plate, the same camera,
    // the same effect request. What differs between the two
    // goldens is therefore which sky the reflection pass read, and
    // that is the whole of what this fixture is for.
    //
    // `atmosphere_mirror_sun` is reused because it contributes
    // nothing to either frame — its colour and its ambient are
    // both zero — so the direction it names is the only thing it
    // carries, and no pixel here can observe it.
    let mut renderer = forward_renderer(device, queue, format, &atmosphere_mirror_scene(), path)?;
    renderer.set_effect_request(EffectRequest {
        camera: RenderEffects::REFLECTIONS,
        ..EffectRequest::default()
    });
    renderer.set_sky(gradient_mirror_sky());
    place(
        &mut renderer,
        ATMOSPHERE_MIRROR_MESH,
        ATMOSPHERE_MIRROR_MATERIAL,
        glam::Mat4::IDENTITY,
    );
    Ok(SceneState::Forward {
        camera: atmosphere_mirror_camera(),
        light: atmosphere_mirror_sun(),
        renderer,
    })
}
