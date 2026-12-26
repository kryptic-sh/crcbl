//! The ambient-occlusion, bloom, antialiasing and reflection fixtures.

use super::build::forward_renderer;
use super::*;

/// How far apart [`Scene::Ao`]'s two facing walls stand, in world units.
///
/// **This is the scene's whole subject**: a trough, narrow enough that its walls
/// close over the floor between them and wide enough that the middle of that
/// floor is well outside `crcbl_render::ForwardRenderer`'s occlusion radius. The
/// bands `tests/render_e2e.rs` measures sit a tenth of a unit off each wall.
const AO_TROUGH: f32 = 1.6;

/// How far [`Scene::Ao`]'s trough runs, in world units.
///
/// **Several times [`AO_TROUGH`], and that asymmetry is what makes the scene
/// measurable.** The two ends are then far enough out to be off frame *and* many
/// occlusion radii from the middle — so a band out along the run is open floor
/// while a band the same distance out across the trough is against a wall. Two
/// bands at the same distance from the eye, on the same surface, under the same
/// light, differing in occlusion alone: a square room has no such pair, because
/// every point at a corner's distance from the centre is itself in a corner.
const AO_RUN: f32 = 6.0;

/// How tall [`Scene::Ao`]'s walls are, in world units.
///
/// Taller than the trough is wide, so each wall closes a good half of the
/// hemisphere over the floor beside it rather than a sliver of it — occlusion is
/// a solid angle, and a kerb would subtend almost none.
pub(super) const AO_WALL: f32 = 2.0;

/// How far above the floor [`Scene::Ao`]'s camera stands, in world units.
///
/// Just above the wall tops, looking into the trough. It also sets the scale of
/// the picture: with the 60° vertical field of view `ao_camera` uses, the frame's
/// short half-axis on the floor is `AO_CAMERA_UP * tan(30°)` — so this is what
/// puts both walls inside the frame and both ends of the run outside it, which is
/// the framing every band below depends on.
const AO_CAMERA_UP: f32 = 2.2;

/// [`Scene::Ao`]'s trough: the open box scaled to
/// [`AO_RUN`] × [`AO_WALL`] × [`AO_TROUGH`] and lifted so its floor is the plane
/// `y = 0`.
///
/// **A non-uniform scale, and it needs nothing special of this mesh.** Every
/// face of `crcbl_shaders::mesh::OPEN_BOX_FACES` is axis aligned, so an
/// axis-aligned scale leaves each normal on its own axis whatever the shader
/// does with it — and a mesh with an oblique face is fine here too, since
/// `mesh.slang` takes a normal through `normal_basis`, the cofactor matrix.
///
/// **Centred on the camera's axis because that is where the claim is measured**,
/// and no longer to avoid anything. This once said a box this large slid
/// sideways stopped drawing altogether: a cluster's bounding radius was tested
/// against a world-space frustum while still in mesh space, so a scaled instance
/// lost every cluster while the instance-level cull kept it. This very mesh is
/// what that fix was measured on — its world radius is 3.10 against a local 0.71.
/// Re-checked by sliding this box 3.0 along `x` and rendering: both geometry
/// paths draw, and the only assertion that fails is the occlusion ratio, because
/// the camera then frames open floor instead of the corner.
pub(super) fn ao_box() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.5 * AO_WALL, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::new(AO_RUN, AO_WALL, AO_TROUGH))
}

/// Where [`Scene::Ao`] parks the cube.
///
/// Every scene here places the cube — see [`place_cube`] — and this one has no
/// use for it: a lit box in the middle of the trough is a second shape in a frame
/// whose whole content is a floor and the two walls closing over it, and it would
/// stand exactly where the unoccluded bands are measured. So it is put out along
/// the run, past the frame and inside the trough — inside, so it cannot poke
/// through a wall on a future change to the framing.
pub(super) fn ao_parked_cube() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.45 * AO_RUN, 0.5, 0.0))
}

/// The camera [`Scene::Ao`] is drawn with: straight down into the trough.
///
/// **Overhead, and the band placement rests on it.** With the view direction
/// along `Y` and the floor's normal along `Y`, four points the same distance from
/// the frame's centre on that floor are the same distance from the eye, carry the
/// same normal and — the sun being directional — take the same direct light. Two
/// of them are against a wall and two are on open floor, and the occlusion term is
/// then the only thing that can tell the pairs apart.
///
/// `Y` is the view direction, so `up` cannot also be `Y`; `+Z` puts the trough's
/// `+Z` wall at the top of the frame, exactly as `spot_camera` does.
pub(super) fn ao_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, AO_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// The sun [`Scene::Ao`] runs under: **straight down**, and barely there.
///
/// Both halves are load-bearing and neither is a taste.
///
/// * **Straight down** — a vertical light throws no shadow from a vertical wall,
///   so the floor is lit identically right up to where it meets one. Under the
///   default sun's tilt a wall [`AO_WALL`] tall would lay a shadow across the
///   floor beside it and the bands would be measuring the shadow map.
///   `crcbl_render::shadow` picks a second up vector for exactly this direction,
///   so the cascades are built rather than degenerate.
/// * **Barely there** — occlusion scales the ambient term and nothing else, so a
///   bright key light is something the measurement has to see through. Turned
///   down rather than removed, for `dimmed_sun`'s reason: a sun that stopped
///   contributing is a row of the light list that stopped working, and a scene
///   without one would not notice.
pub(super) fn ao_sun() -> crcbl_render::DirectionalLight {
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::Y,
        ..dimmed_sun(0.01, 1.0)
    }
}

/// How far above the floor [`Scene::Bloom`]'s camera stands, in world units.
///
/// Sets the scale of the picture, on [`AO_CAMERA_UP`]'s terms: with the 60°
/// vertical field of view `bloom_camera` uses, the frame's short half-axis on the
/// floor is `BLOOM_CAMERA_UP * tan(30°)` — so this is what decides how many
/// pixels the emitter is across and how far the halo has to reach before a band
/// can be measured in it.
///
/// Chosen so the patch is about a sixth of the frame's height: small enough that
/// the chain's coarse levels spread it well past its own edge, large enough that
/// it is not one texel of the smallest level.
const BLOOM_CAMERA_UP: f32 = 2.6;

/// How far along `+X` [`Scene::Bloom`] puts its emitter, in world units.
///
/// **Off centre, and that is the fixture.** The mirror of a band beside the
/// patch is a band the same distance from the frame's centre on the other side,
/// which under this camera and this sun differs from it in proximity to the
/// patch and in nothing else. A patch at the origin would have no such mirror:
/// every control would be further from the eye than the band it controls.
const BLOOM_EMITTER_AT: f32 = 0.75;

/// How wide [`Scene::Bloom`]'s emitter is, in world units.
///
/// Half a unit — a `0.25` half-width, so with [`BLOOM_CAMERA_UP`]'s framing it
/// is about a thirty-second of the frame's width and its `+X` edge lands at
/// `BLOOM_EMITTER_AT + 0.25`.
const BLOOM_EMITTER_SIZE: f32 = 0.5;

/// How thick [`Scene::Bloom`]'s emitter is, in world units.
///
/// **A slab lying on the floor rather than a box standing on it**, and thin
/// enough to occlude nothing: the occlusion pass gathers within
/// `crcbl_render`'s own world-space radius, and a lip this shallow darkens no
/// pixel a band is measured in. A box would put its own ambient occlusion
/// exactly where the halo is, which is a term working against the measurement
/// for no gain — the patch is here to be bright, not to be an object.
pub(super) const BLOOM_EMITTER_THICKNESS: f32 = 0.02;

/// The base-colour factor [`Scene::Bloom`]'s emitter shades through.
///
/// **Far above one, which is the point.** `GpuMaterial::base_color` is a linear
/// multiplier into the vertex albedo and nothing clamps it, so this is how a
/// surface in this engine is made brighter than the display without inventing an
/// emissive term or putting a light where it would spill onto the floor. The
/// tonemap flattens it to white; the chain, which runs before the tonemap, sees
/// the whole of it.
pub(super) const BLOOM_EMITTER_GAIN: f32 = 120.0;

/// [`Scene::Bloom`]'s emitter row, in the description `bloom_scene` builds.
///
/// The demo scene's three rows and this one after them, so the three every other
/// fixture names keep the indices they have always had.
pub(super) const BLOOM_EMITTER: usize = 3;

/// [`Scene::Bloom`]'s scene: the engine's own, with the emitter row appended.
///
/// A description of its own for [`Scene::Probes`]' reason — this is the only
/// fixture that needs a material the demo scene does not have — and the *only*
/// thing that differs is that one row.
pub(super) fn bloom_scene() -> crate::render::scene::SceneDesc<'static> {
    let mut scene = crate::render::scene::demo();
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        base_color: [
            BLOOM_EMITTER_GAIN,
            BLOOM_EMITTER_GAIN,
            BLOOM_EMITTER_GAIN,
            1.0,
        ],
        ..crate::shaders::mesh::GpuMaterial::UNTINTED
    });
    debug_assert_eq!(
        scene.materials.len() - 1,
        BLOOM_EMITTER,
        "the emitter row is the one past the demo scene's three"
    );
    scene
}

/// [`Scene::Bloom`]'s emitter: the cube flattened into a slab and laid on the
/// floor at [`BLOOM_EMITTER_AT`].
///
/// The cube spans half a unit either side of its origin, so the lift is half the
/// thickness and the slab's underside is the floor plane exactly.
pub(super) fn bloom_emitter() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(
        BLOOM_EMITTER_AT,
        0.5 * BLOOM_EMITTER_THICKNESS,
        0.0,
    )) * glam::Mat4::from_scale(glam::Vec3::new(
        BLOOM_EMITTER_SIZE,
        BLOOM_EMITTER_THICKNESS,
        BLOOM_EMITTER_SIZE,
    ))
}

/// The camera [`Scene::Bloom`] is drawn with: straight down at the floor.
///
/// [`ao_camera`]'s arrangement and [`ao_camera`]'s reason: with the view
/// direction along `Y` and the floor's normal along `Y`, two points the same
/// distance from the frame's centre are the same distance from the eye and carry
/// the same normal, so a directional sun gives them the same direct light. The
/// halo is then the only thing that can tell them apart.
///
/// `Y` is the view direction, so `up` cannot also be `Y`; `+Z` puts the floor's
/// `+Z` axis at the top of the frame, exactly as `ao_camera` and `spot_camera`
/// do.
pub(super) fn bloom_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, BLOOM_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// The sun [`Scene::Bloom`] runs under: **straight down**, and turned down to a
/// mid-tone.
///
/// * **Straight down** — every point of a flat floor then takes exactly the same
///   direct light, which is what makes a band and its mirror controls for each
///   other. Under the default sun's tilt the two sides of the frame would differ
///   in `N·L` and the ratio would be measuring the light rather than the halo.
///   `crcbl_render::shadow` picks a second up vector for this direction, so the
///   cascades are built rather than degenerate — [`ao_sun`] leans on the same
///   fact.
/// * **A mid-tone floor** — the halo is *added* to whatever the floor already
///   shows, so a floor near white would clip the measurement away and a black one
///   would make "brighter than the floor" a statement about an unpainted frame.
pub(super) fn bloom_sun() -> crcbl_render::DirectionalLight {
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::Y,
        ..dimmed_sun(0.2, 1.0)
    }
}

/// The render stack [`Scene::Bloom`] draws through, as a file would hold it.
///
/// **The fixture composes its camera layer from RON**, which is the shape the
/// camera layer of the post-processing plan (`docs/rendering.md`) asks for and
/// the reason `crcbl_render::stack` exists: what a view asks for is data, so
/// the thing a golden is blessed from can be read rather than recompiled.
/// Written out here rather than loaded from a path because a fixture that
/// reached the filesystem would be a golden whose result depended on the
/// working directory — the text is the file, and
/// `bloom_stack_is_the_default_stack_plus_the_lens` is what holds it to the set
/// this frame was blessed with.
///
/// **The default stack plus the lens, not every effect.** Every-effect here
/// would add the froxel volume and auto-exposure to this fixture, which is a
/// halo measured through a curve nothing else in the suite runs, and it would
/// set both bits of the resolve slot where the default sets one — see
/// `RenderEffects::DEFAULT_STACK`. Each effect held out of the default gets the
/// fixture it is about; this one is about the chain.
const BLOOM_STACK_RON: &str = "\
(
    shadows: Some(()),
    ambient_occlusion: Some(()),
    reflections: Some(()),
    bloom: Some(()),
    antialiasing: Some((tier: cmaa2)),
)";

/// [`BLOOM_STACK_RON`], parsed.
///
/// # Panics
///
/// If the literal above is not a camera stack, naming the line and the column.
/// It is a `const` in this file, so that is a tree in which
/// `bloom_stack_is_the_default_stack_plus_the_lens` is red too.
pub(super) fn bloom_stack() -> crcbl_render::CameraStack {
    crcbl_render::CameraStack::from_ron(BLOOM_STACK_RON)
        .unwrap_or_else(|error| panic!("BLOOM_STACK_RON: {error}"))
}

/// How far back from the slab [`Scene::Aa`]'s camera stands, in world units.
///
/// Sets the scale of the picture on [`BLOOM_CAMERA_UP`]'s terms: with the 60°
/// vertical field of view [`aa_camera`] uses, the frame's short half-axis at the
/// slab's face is `AA_CAMERA_BACK * tan(30°)`. Chosen so that a slab of
/// [`AA_SLAB_SIZE`] crosses most of the frame without its corners leaving it —
/// a silhouette that runs off the edge is a silhouette whose length depends on
/// the framing rather than on the shape.
const AA_CAMERA_BACK: f32 = 2.6;

/// How wide and tall [`Scene::Aa`]'s slab is, in world units.
const AA_SLAB_SIZE: f32 = 1.6;

/// How deep [`Scene::Aa`]'s slab is, in world units.
///
/// Thin, so the frame contains the front face and nothing else: a slab with
/// visible sides has a second edge inside its own silhouette, shaded differently,
/// and the count [`Scene::Aa`]'s claim makes would be over two edges of which
/// only one is the subject.
const AA_SLAB_DEPTH: f32 = 0.05;

/// How far [`Scene::Aa`] turns its slab about the view axis, in radians.
///
/// **Not an eighth of a turn, and not a sixteenth.** A silhouette at exactly 45°
/// is the one case where the staircase has a step every pixel and its rise is
/// exactly its run, which is the easiest slope there is to filter and the least
/// representative of anything. This is a little over 20°, where the steps are
/// several pixels long and unevenly spaced — the case a filter has to estimate a
/// direction for rather than read off the two neighbours.
///
/// Nor is it near an axis: a silhouette within a degree or two of vertical is one
/// long straight run of pixels, which has no staircase to remove.
const AA_SLAB_TILT: f32 = 0.36;

/// [`Scene::Aa`]'s slab: the cube flattened and turned about the view axis.
fn aa_slab() -> glam::Mat4 {
    glam::Mat4::from_rotation_z(AA_SLAB_TILT)
        * glam::Mat4::from_scale(glam::Vec3::new(AA_SLAB_SIZE, AA_SLAB_SIZE, AA_SLAB_DEPTH))
}

/// How far below the slab [`Scene::Aa`] parks the pyramid, in world units.
const AA_PARK_DOWN: f32 = 12.0;

/// Where [`Scene::Aa`] parks the pyramid.
///
/// The demo scene's other resident has no place in a frame whose whole content is
/// one silhouette against the background — a second shape would put its own edges
/// in the count. Parked out of frame on [`ao_parked_cube`]'s terms: out rather
/// than absent, so the instance pool holds the slot it holds in every other
/// fixture.
///
/// **Straight down, and not behind the camera.** Behind the camera is out of
/// frame and still in the light: [`aa_sun`] shines along `-Z`, so a pyramid
/// parked at `+Z` stands between the sun and the slab and lays its shadow across
/// the middle of the face — which is what this arrangement did on its first
/// render, a dark blob where the flat level was supposed to be. Straight down is
/// out of the frustum and out of the sun's path to the slab both.
fn aa_parked_pyramid() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, -AA_PARK_DOWN, 0.0))
}

/// The camera [`Scene::Aa`] is drawn with: square on to the slab, down `-Z`.
///
/// Head-on and not at an angle, because the tilt that makes the silhouette
/// diagonal is the slab's own — see [`AA_SLAB_TILT`]. Turning the camera instead
/// would foreshorten the face and give the silhouette a perspective slope that
/// changes along its length, so the two halves of one edge would be different
/// slopes and the frame would stop being about one of them.
fn aa_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, 0.0, AA_CAMERA_BACK),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Y,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// The sun [`Scene::Aa`] runs under: **straight at the slab's face**, with no
/// ambient worth the name.
///
/// Both halves exist to make the face one flat value.
///
/// * **Along the view axis** — `DirectionalLight::direction` is the direction
///   *towards* the light, so `+Z` puts it behind the eye and every point of a
///   face whose normal is `+Z` takes the same `N·L`. A tilted sun would shade the
///   face across its width, and the silhouette's contrast would then differ along
///   its own length.
/// * **Almost no ambient** — the background this frame is measured against is
///   whatever the pass clears to, and the claim is a count of values *between*
///   the two levels. A large ambient term lifts the face and the frame both, and
///   narrows the gap the count is taken across.
fn aa_sun() -> crcbl_render::DirectionalLight {
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::Z,
        ..dimmed_sun(1.0, 0.02)
    }
}

/// [`Scene::Aa`]'s renderer, built with `effects` as its camera stack.
///
/// **Public, and the effect set is a parameter, because the claim this fixture
/// supports is a comparison against itself.** An antialiased edge is not
/// recognisable in isolation: a frame whose filter did nothing is a frame with a
/// clean hard silhouette in it, which is exactly what a golden of this scene
/// would be blessed as. So `tests/render_e2e.rs` builds this scene twice —
/// [`Scene::Aa`]'s own set and the default stack — and compares the two, and
/// that needs the build to be reachable with a set the [`Scene`] enum does not
/// name.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built.
pub fn aa_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    effects: crcbl_render::RenderEffects,
) -> Result<ForwardScene, OffscreenError> {
    aa_forward_on_path(
        device,
        queue,
        format,
        effects,
        device.preferred_geometry_path(),
    )
}

pub(super) fn aa_forward_on_path(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    effects: crcbl_render::RenderEffects,
    path: crate::hal::GeometryPath,
) -> Result<ForwardScene, OffscreenError> {
    let mut renderer = ForwardRenderer::with_scene_on_path(
        device,
        queue,
        format,
        &crate::render::scene::demo(),
        path,
    )?;
    renderer.set_effect_request(EffectRequest {
        camera: effects,
        ..EffectRequest::default()
    });
    // The cube as the slab — still the first insertion, so it still holds the
    // pool slot every other scene gives it — and the pyramid out of frame.
    place(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, aa_slab());
    place(
        &mut renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        aa_parked_pyramid(),
    );
    Ok(ForwardScene {
        camera: aa_camera(),
        sun: aa_sun(),
        renderer: Box::new(renderer),
    })
}

/// [`Scene::Ssr`]'s build, with the sky a parameter.
///
/// The cube as the floor and the pyramid standing on it, and nothing else —
/// [`Scene::Spot`]'s reason: what this frame is about is one flat reflective
/// surface and one thing for it to reflect.
///
/// **The cube is placed through `DEMO_TINTED` rather than through
/// `place_cube`.** It is still the first insertion, so it still holds the pool
/// slot every other scene gives it; what differs is the row, and that row's
/// roughness is the only one in the demo scene the reflection pass can see.
///
/// **Public, and both the sky and the effect set are parameters, for
/// [`aa_forward`]'s reason**: the claim this fixture supports is a comparison
/// against itself.
///
/// A ray that leaves the floor and finds no geometry falls back to the
/// environment, and what that environment *is* cannot be read off one frame — a
/// sky and a brighter floor look alike. Worse, a sky is not only the
/// reflection's fallback: it lights the ambient term too, and the floor's
/// normal points the same way its reflected rays go, so switching a sky on
/// brightens that floor twice for two different reasons.
///
/// **Which is why the effect set is here.** `tests/render_e2e.rs` renders this
/// scene four ways — each sky with the reflection pass on and with it off — and
/// reads the difference between the pair. The ambient half is identical inside
/// a pair and cancels, leaving the reflection alone.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built.
pub fn ssr_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    sky: crcbl_render::Sky,
    effects: crcbl_render::RenderEffects,
) -> Result<ForwardScene, OffscreenError> {
    ssr_forward_on(
        device,
        queue,
        format,
        sky,
        effects,
        &crate::render::scene::demo(),
        DEMO_TINTED,
        glam::Mat4::IDENTITY,
        device.preferred_geometry_path(),
    )
}

/// [`ssr_forward`] with its floor **fully rough**: the same scene through a
/// fourth material row, `DEMO_TINTED` at a roughness of one.
///
/// A floor the march skips — one is past `ssr.slang`'s cutoff — takes the
/// environment fallback alone, and at that roughness the fallback reads the sky
/// through `crcbl_shaders::sky_prefilter`'s roughest row rather than along the
/// one mirror direction. `tests/render_e2e.rs` holds the two floors against
/// each other under a sky lit only *below* the horizon: the mirror floor's
/// upward rays see none of it, and the rough floor's lobe does.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built.
pub fn ssr_rough_floor_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    sky: crcbl_render::Sky,
    effects: crcbl_render::RenderEffects,
) -> Result<ForwardScene, OffscreenError> {
    let mut scene = crate::render::scene::demo();
    let rough = scene.materials.len();
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        roughness: 1.0,
        ..scene.materials[DEMO_TINTED]
    });
    ssr_forward_on(
        device,
        queue,
        format,
        sky,
        effects,
        &scene,
        rough,
        glam::Mat4::IDENTITY,
        device.preferred_geometry_path(),
    )
}

/// [`ssr_forward`] **turned half a turn about the view axis**, so its floor is
/// a ceiling and every ray it reflects leaves it downward.
///
/// The floor, the pyramid, the camera and the sun all turn together, so the
/// frame is the one [`ssr_forward`] draws, pixel for pixel, in everything but
/// what depends on which way is up in the world: the sky. A missed ray that
/// looked up off the floor looks down off the ceiling, which is the half of
/// `ssr.slang`'s `sky_prefiltered` the floor never reaches —
/// `tests/render_e2e.rs` holds this scene to the sky lit below on the same
/// bands it holds the floor to the sky lit above.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built.
pub fn ssr_ceiling_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    sky: crcbl_render::Sky,
    effects: crcbl_render::RenderEffects,
) -> Result<ForwardScene, OffscreenError> {
    ssr_forward_on(
        device,
        queue,
        format,
        sky,
        effects,
        &crate::render::scene::demo(),
        DEMO_TINTED,
        // Half a turn about `Z`, spelled as the exact matrix rather than as
        // `from_rotation_z(PI)`, whose sine is not quite zero in `f32`. Its
        // determinant is one, so no triangle's winding flips.
        glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0)),
        device.preferred_geometry_path(),
    )
}

/// The ssr scene over `scene`, with its floor shaded through material row
/// `floor` and the whole of it — geometry, camera and sun — carried by `turn`:
/// [`ssr_forward`], [`ssr_rough_floor_forward`] and [`ssr_ceiling_forward`]
/// differ in nothing else.
#[expect(
    clippy::too_many_arguments,
    reason = "the shared body of the three `ssr_*_forward` scene builders"
)]
pub(super) fn ssr_forward_on(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    sky: crcbl_render::Sky,
    effects: crcbl_render::RenderEffects,
    scene: &crate::render::scene::SceneDesc<'_>,
    floor: usize,
    turn: glam::Mat4,
    path: crate::hal::GeometryPath,
) -> Result<ForwardScene, OffscreenError> {
    let mut renderer = ForwardRenderer::with_scene_on_path(device, queue, format, scene, path)?;
    renderer.set_effect_request(EffectRequest {
        camera: effects,
        ..EffectRequest::default()
    });
    renderer.set_sky(sky);
    place(&mut renderer, DEMO_CUBE, floor, turn * spot_floor());
    place(
        &mut renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        turn * ssr_pyramid(),
    );
    let camera = ssr_camera();
    let sun = ssr_sun();
    Ok(ForwardScene {
        camera: Camera {
            eye: turn.transform_point3(camera.eye),
            target: turn.transform_point3(camera.target),
            up: turn.transform_vector3(camera.up),
            ..camera
        },
        sun: crcbl_render::DirectionalLight {
            direction: turn.transform_vector3(sun.direction),
            ..sun
        },
        renderer: Box::new(renderer),
    })
}

/// How much [`Scene::Ssr`] scales the pyramid by.
///
/// Large enough that its reflection is tens of pixels across at the golden
/// suite's 256×192 — the reflected image is foreshortened to a fraction of the
/// object's own height, so a pyramid the size the cube scene draws would leave a
/// smear a band could not be centred in. Small enough that the whole of it, and
/// the floor in front of it that carries the reflection, are both in frame.
const SSR_PYRAMID_SCALE: f32 = 1.2;

/// How far above the floor [`Scene::Ssr`]'s camera stands, in world units.
///
/// **Low, and that is the scene.** The reflectance of a dielectric is a Fresnel
/// term: about a twenty-fifth head-on and rising steeply towards grazing, so a
/// floor seen from overhead reflects almost nothing whatever the march does. From
/// here the floor in front of the pyramid is seen at about fifteen degrees, where
/// the term is several times its head-on value and the reflection is a thing a
/// band can measure.
///
/// It is also what puts the reflection *in frame*: a reflected ray leaves the
/// floor at the same angle it arrived, so a low eye is a shallow ray that runs a
/// long way up the frame before it reaches the object — and a march that runs off
/// the top of the screen finds nothing.
const SSR_CAMERA_UP: f32 = 0.8;

/// How far back along `+Z` [`Scene::Ssr`]'s camera stands.
///
/// Far enough that the pyramid at the origin is comfortably inside the frame with
/// floor visible on both sides of it — the bands this scene compares are floor,
/// and two of the three are beside the reflection rather than in it.
const SSR_CAMERA_BACK: f32 = 3.2;

/// How high [`Scene::Ssr`]'s camera looks.
///
/// Below [`SSR_CAMERA_UP`], so the view tilts down and the floor fills the lower
/// half of the frame; above the floor, so the pyramid is not pinned to the top
/// edge. The reflection lands between the pyramid's base and the bottom of the
/// frame, which is the band the assertions read.
const SSR_CAMERA_LOOK: f32 = 0.35;

/// [`Scene::Ssr`]'s pyramid: scaled and dropped so its base sits exactly on the
/// floor.
///
/// **On the floor rather than floating**, on `spot_shadow_caster`'s terms: the
/// reflection of an object standing on a mirror meets the object at the contact
/// line, and a gap there is the first thing wrong with a march that has its
/// start point or its normal offset wrong.
fn ssr_pyramid() -> glam::Mat4 {
    // The pyramid's base is at `-0.4` in its own space, so lifting it by that
    // much of the scale puts the base on `y = 0`.
    glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.4 * SSR_PYRAMID_SCALE, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::splat(SSR_PYRAMID_SCALE))
}

/// The camera [`Scene::Ssr`] is drawn with: low, on the `+Z` axis, looking
/// slightly down at the pyramid.
///
/// **On the axis, and every band rests on that.** With the eye at `x = 0` and the
/// look direction in the plane `x = 0`, the frame is symmetric about its own
/// centre column: two floor points at `±x` on one row are the same distance from
/// the eye, carry the same normal, take the same directional light and lie in the
/// same shadow. So the only thing that can separate the middle of that row from
/// its two ends is the reflection, which is what [`ssr_sun`] finishes the
/// argument for.
fn ssr_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, SSR_CAMERA_UP, SSR_CAMERA_BACK),
        target: glam::Vec3::new(0.0, SSR_CAMERA_LOOK, 0.0),
        up: glam::Vec3::Y,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// The sun [`Scene::Ssr`] runs under: the default one with its **X component
/// removed**.
///
/// Both halves are load-bearing.
///
/// * **No X**, so the whole frame is symmetric about the plane `x = 0`: the
///   Lambert term, the specular lobe and the shadow the pyramid throws are all
///   the same at `+x` and `-x`. The default sun comes over the viewer's right
///   shoulder, which would make the two side bands different by the lighting and
///   leave the assertion measuring that instead.
/// * **Still from behind the eye and above**, so the pyramid's shadow falls
///   *away* from the camera and the reflection — which is on the floor between
///   the pyramid and the eye — lands on lit floor. A sun in front would lay the
///   shadow across exactly the band this scene measures.
///
/// The colour and the ambient are the default's, unlike every other scene here:
/// this one's claim is a ratio between three bands of lit floor, so there is
/// nothing to turn down.
fn ssr_sun() -> crcbl_render::DirectionalLight {
    let bright = crcbl_render::DirectionalLight::default();
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::new(0.0, bright.direction.y, bright.direction.z).normalize(),
        ..bright
    }
}

/// Builds [`Scene::Ao`]: the open box and its parked cube.
pub(super) fn open_ao(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The open box alone, and the cube parked out of frame — see
    // `ao_parked_cube`. Every other resident stays off for
    // `Scene::Spot`'s reason: what this frame is about is one
    // concave corner and the flat floor beside it.
    let mut renderer =
        forward_renderer(device, queue, format, &crate::render::scene::demo(), path)?;
    place_cube(&mut renderer, ao_parked_cube());
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, ao_box());
    Ok(SceneState::Forward {
        camera: ao_camera(),
        light: ao_sun(),
        renderer,
    })
}

/// Builds [`Scene::Ssr`]: the pyramid and its reflected floor.
pub(super) fn open_ssr(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The whole of it is in `ssr_forward`, on `Scene::Aa`'s terms
    // below: `tests/render_e2e.rs` builds the same scene through
    // that function under three different skies, because what the
    // sky adds to a reflection is only recognisable against the
    // same frame without it.
    Ok(ssr_forward_on(
        device,
        queue,
        format,
        crcbl_render::Sky::NONE,
        RenderEffects::DEFAULT_STACK,
        &crate::render::scene::demo(),
        DEMO_TINTED,
        glam::Mat4::IDENTITY,
        path,
    )?
    .into())
}

/// Builds [`Scene::Bloom`]: the floor and its emitter under the RON stack.
pub(super) fn open_bloom(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The floor every other overhead fixture stands on, and the
    // emitter laid on it — see `bloom_emitter`. Nothing else is in
    // frame, for `Scene::Spot`'s reason: what this frame is about is
    // one bright patch and the flat floor its halo spreads over.
    //
    // **The cube is placed as the floor rather than parked**, which
    // is why there is no `place_cube` call: it is still the first
    // insertion and still holds the pool slot every other scene
    // gives it.
    let mut renderer = forward_renderer(device, queue, format, &bloom_scene(), path)?;
    // **The one fixture that asks for the lens**, and the one that asks for it
    // from a file. `RenderEffects::DEFAULT_STACK` leaves bloom out — a view
    // that has declared no render stack has declared no lens — so this is the
    // camera-stack layer being exercised, RON and all, and it is what keeps
    // every other golden in the tree untouched.
    //
    // `set_camera_stack` moves that layer alone: the other three
    // stay where `ForwardRenderer::new` left them, which is where
    // the `EffectRequest::default()` this used to write put them.
    // See `BLOOM_STACK_RON` for what the stack says and why.
    renderer.set_camera_stack(&bloom_stack());
    place(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, spot_floor());
    place(&mut renderer, DEMO_CUBE, BLOOM_EMITTER, bloom_emitter());
    Ok(SceneState::Forward {
        camera: bloom_camera(),
        light: bloom_sun(),
        renderer,
    })
}

/// Builds [`Scene::Aa`]: the antialiasing slab under the default stack.
pub(super) fn open_aa(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // The whole of it is in `aa_forward`, because
    // `tests/render_e2e.rs` builds the same scene through that
    // function with a different effect set — see its doc for why the
    // comparison cannot be made against a golden.
    Ok(aa_forward_on_path(device, queue, format, RenderEffects::DEFAULT_STACK, path)?.into())
}
