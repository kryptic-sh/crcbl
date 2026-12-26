//! The probe grid, leak and bounce fixtures.

use super::build::forward_renderer;
use super::*;

mod volumes;

pub use volumes::{
    SCROLL_COUNT, SCROLL_SPACING, SEALED_BAND_X, SEALED_BAND_Z, SLAB_ARRIVED_AT, SLAB_CAMERA_UP,
    SLAB_ORIGIN, SLAB_SPACING, probe_clipmap_forward, probe_clipmap_grid, probe_scroll_forward,
    probe_scroll_grid, probe_sealed_forward, probe_sealed_grid, probe_slab_forward,
    probe_slab_grid, slab_follow_point,
};

/// How wide the narrow interpolation interval in [`Scene::Probes`] is, in world
/// units.
///
/// Most of the floor lies outside this interval and clamps to one of the two
/// probes, forming flat regions. The interval itself still exercises coefficient
/// interpolation and is checked against the Rust mirror.
const PROBE_BLEND_WIDTH: f32 = 0.1;

/// How wide [`Scene::Probes`]' room is, in world units — the axis its probe grid
/// runs along.
///
/// Wide enough that the `±X` walls stay outside the frame: WARP's arithmetic
/// disagreement was local to their thin, oblique strips rather than this scene's
/// flat floor measurement. The `±Z` walls remain visible, so the room still has
/// context, while every visible floor sample is a broad flat-facing region.
///
/// A unit clear of either wall is still well inside the frame, which is the whole
/// of what this number buys: occlusion scales the probe term exactly as it scales
/// the flat ambient, and a band close enough to a wall to be darkened would be
/// measuring `ssao.slang` instead. A unit is twice
/// `crcbl_render::ForwardRenderer`'s occlusion radius, so the occlusion there is
/// not merely near one, it is one.
const PROBE_ROOM_WIDTH: f32 = 3.6;

/// How deep the room is, across the grid's axis.
///
/// Narrower than [`PROBE_ROOM_WIDTH`] so both of the `±Z` walls are inside the
/// frame `probe_camera` looks through — the room reads as a room rather than as
/// an unbounded plane — and still a full unit from the bands, which sit on the
/// frame's `z = 0` axis.
pub(super) const PROBE_ROOM_DEPTH: f32 = 2.0;

/// How tall its walls are.
///
/// [`AO_WALL`](super::screen_space::AO_WALL)'s height, and nothing measured here depends on it: the probe
/// field is a function of `x` alone, the walls carry no part of the linear band
/// because their normals are horizontal, and they are context rather than
/// measurement.
pub(super) const PROBE_ROOM_HEIGHT: f32 = 2.0;

/// How far above the floor [`Scene::Probes`]' camera stands, in world units.
///
/// `AO_CAMERA_UP`'s height, and public for the reason [`Scene::Probes`] gives:
/// `tests/render_e2e.rs` has to turn a pixel back into the world position the
/// fragment stage shaded there before it can evaluate the Rust mirror at it, and
/// that inversion is this number and the field of view. Written down once here
/// rather than twice, because the two copies would agree until somebody moved
/// the camera.
pub const PROBE_CAMERA_UP: f32 = 2.2;

/// The radiance of each of the two coloured sources `probe_grid` projects, in
/// linear RGB.
///
/// Chosen so the *brightest* floor pixel in the frame stays under what the
/// swapchain holds.
///
/// A source of radiance `L` covering a fraction `Ω/4π` of the sphere peaks at
/// `(Â₀ + 3Â₁)·Ω/(4π)` times `L` on a surface facing it — the two transfer
/// coefficients are [`crcbl_shaders::probe`](crate::shaders::probe)'s, and the
/// surface is the floor face of `crcbl_shaders::mesh::OPEN_BOX_FACES`, whose
/// albedo scales the product. A source bright enough for that to reach one would
/// flatten a lit region, and `tonemap.slang`'s `saturate` is where that would
/// happen without saying so.
const PROBE_RADIANCE: f32 = 0.7;

/// The radiance arriving from the four horizontal directions, in linear RGB.
///
/// **A dim neutral surround, and it is not decoration.** The two sources are
/// pure red and pure blue, so without this the green channel of every pixel in
/// the frame would be exactly zero and the room would be a two-colour gradient
/// rather than a lit room — which is a poorer picture for a reviewer and one
/// fewer channel for the mirror comparison to read.
///
/// **Deliberately small**, because all it can reach is the constant band: it is
/// identical in both probes, so it adds the same amount to both of the bands
/// `tests/render_e2e.rs` compares and pulls the ratio between them towards one.
/// The measurement gets weaker as this grows, and buys nothing but a lighter
/// room.
const PROBE_SURROUND: f32 = 0.035;

/// [`Scene::Probes`]' room: the open box scaled to [`PROBE_ROOM_WIDTH`] ×
/// [`PROBE_ROOM_HEIGHT`] × [`PROBE_ROOM_DEPTH`] and lifted so its floor is the
/// plane `y = 0`.
///
/// [`ao_box`](super::screen_space::ao_box)'s transform for
/// [`ao_box`](super::screen_space::ao_box)'s reason, including why a non-uniform
/// scale is safe on this mesh alone. The floor being exactly `y = 0` is what
/// lets `tests/render_e2e.rs` name a band's world position without
/// reconstructing anything.
pub(super) fn probe_room() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.5 * PROBE_ROOM_HEIGHT, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::new(
            PROBE_ROOM_WIDTH,
            PROBE_ROOM_HEIGHT,
            PROBE_ROOM_DEPTH,
        ))
}

/// The camera [`Scene::Probes`] is drawn with: straight down at the floor.
///
/// [`ao_camera`](super::screen_space::ao_camera)'s view, and the band placement rests on it for that function's
/// reason and one of this scene's own: looking down `-Y` at a plane `y = 0` maps
/// world to pixels **linearly**, so the inverse `tests/render_e2e.rs` needs to
/// evaluate the mirror at a pixel is a division rather than an unprojection.
pub(super) fn probe_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, PROBE_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// The sun [`Scene::Probes`] runs under with its direct and flat ambient terms
/// exactly zero, leaving the probe grid as the only lighting contribution.
pub(super) fn probe_sun() -> crcbl_render::DirectionalLight {
    dimmed_sun(0.0, 0.0)
}

/// [`Scene::Probes`]' irradiance volume: two probes along `x`, at the endpoints
/// of the narrow central blend interval.
///
/// **Public so `tests/render_e2e.rs` evaluates the Rust mirror over the rows the
/// device was actually given**, rather than over a second copy of them written
/// out beside the assertion. A copy is a thing that can drift, and the whole
/// point of that comparison is that one set of coefficients went two ways.
///
/// # The two probes differ in *where their light comes from* and in nothing else
///
/// Each one is the same six-direction environment: a coloured source overhead, a
/// coloured source underfoot, and a dim neutral surround from each of the four
/// horizontal directions. What the two swap is which colour is which — red is
/// overhead at the `-X` end and underfoot at the `+X` end, blue the other way
/// round.
///
/// That swap is the design of the fixture, and the alternative is what it is
/// avoiding. Two probes differing in how *much* light they hold would light the
/// two ends of the floor differently through their **constant** band alone, and
/// then a shader that evaluated `sh.w` and dropped the three dot products
/// entirely would draw the same gradient and pass. Swapping the poles leaves
/// every constant band identical between the two rows — each holds one source's
/// worth of red and one of blue whichever way up they are — so the only thing
/// that can separate the two ends of the floor is `dot(sh, float4(N, 1))`'s
/// linear half. Zero the linear coefficients and the frame goes flat.
///
/// A field like this is not a room anybody has stood in, and that is the same
/// bargain `ao_sun` makes by pointing a sun straight up: the scene is built so
/// exactly one term can move the measurement.
///
/// # Why a grid of two and not one probe
///
/// A `1×1×1` volume never addresses a row past the first, never interpolates and
/// never exercises the `x`-fastest index — it is the degenerate volume with one
/// row filled in. This two-probe grid confines interpolation to
/// `PROBE_BLEND_WIDTH` at the room's centre: the broad regions outside it clamp
/// to either probe, while the centre still detects a lookup that ignores world
/// position or reads the wrong axis.
#[must_use]
pub fn probe_grid() -> crate::render::scene::ProbeGrid {
    // Six directions of equal solid angle, which is the coarsest partition of
    // the sphere that can hold a source on each pole and a surround around the
    // middle. `accumulate` is the only correct way to fill a row — the band
    // scales and the basis normalisations are folded into it — so the fixture
    // authors an environment and projects it rather than writing coefficients.
    let solid_angle = 4.0 * std::f32::consts::PI / 6.0;
    let end = |overhead: [f32; 3], underfoot: [f32; 3]| {
        let mut probe = crate::shaders::probe::GpuProbe::ZERO;
        probe.accumulate([0.0, 1.0, 0.0], overhead, solid_angle);
        probe.accumulate([0.0, -1.0, 0.0], underfoot, solid_angle);
        for horizontal in [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ] {
            probe.accumulate(horizontal, [PROBE_SURROUND; 3], solid_angle);
        }
        probe
    };
    let red = [PROBE_RADIANCE, 0.0, 0.0];
    let blue = [0.0, 0.0, PROBE_RADIANCE];
    crate::render::scene::ProbeGrid {
        update: ProbeUpdate::Authored,
        volume: crate::shaders::probe::ProbeVolume {
            // The probes are close together at the room's centre. Everything
            // beyond their interval clamps to an endpoint, producing broad flat
            // regions while the central interval still blends both rows.
            origin: [-0.5 * PROBE_BLEND_WIDTH, 0.5 * PROBE_ROOM_HEIGHT, 0.0],
            inv_spacing: [1.0 / PROBE_BLEND_WIDTH, 0.0, 0.0],
            counts: [2, 1, 1],
            // **One level**, so this fixture and its golden are the uniform
            // grid they were before the clipmap: a single level clamps at its
            // own edge and blends towards nothing.
            levels: 1,
            steps: crate::shaders::probe::ProbeSteps::default(),
        },
        probes: vec![end(red, blue), end(blue, red)],
    }
}

// ---------------------------------------------------------------------------
// The probe-leak fixture
// ---------------------------------------------------------------------------

/// How wide [`probe_leak_forward`]'s room is, in world units.
///
/// Wide enough that its `±X` walls stay well outside the frame, so the only
/// vertical surface in the picture is the divider — and so the divider is the
/// only thing that can be between a probe and a band.
pub(super) const LEAK_ROOM_WIDTH: f32 = 6.0;

/// How deep it is. [`PROBE_ROOM_DEPTH`], for that constant's reason: both `±Z`
/// walls stay in frame, so the room reads as a room.
const LEAK_ROOM_DEPTH: f32 = PROBE_ROOM_DEPTH;

/// How tall it is, and therefore how tall the divider is.
///
/// [`PROBE_ROOM_HEIGHT`]. The divider is the room's full height, so a probe
/// cannot see over it — a shorter wall would leave a path from the far probe to
/// the near floor, and the fixture would be measuring the wall's height rather
/// than the visibility test.
pub(super) const LEAK_ROOM_HEIGHT: f32 = PROBE_ROOM_HEIGHT;

/// How thick the divider is.
///
/// Thin enough to cover almost none of the floor the camera sees, and thick
/// enough to be several times a probe map's angular resolution at this range —
/// a divider a ray could pass through diagonally would occlude some directions
/// and not others, and the fixture would read as a partial drop.
const LEAK_WALL_THICKNESS: f32 = 0.1;

/// How far either side of the divider the two probes stand.
///
/// It is also the grid's spacing, so the fraction the trilinear blend gives a
/// band is that band's own distance from a probe over this — which is what
/// `tests/render_e2e.rs` computes its predictions from.
const LEAK_PROBE_REACH: f32 = 1.5;

/// The radiance of the constant environment the `+X` probe holds.
///
/// Chosen so the brightest band stays under what the swapchain holds:
/// [`PROBE_RADIANCE`]'s reasoning with a constant environment in place of two
/// poles, where the peak is `π · L` times the floor's albedo times the weight
/// the blend gives that probe. **The band that decides it is the `+X` one with
/// the wall in place**, which takes the whole of that probe rather than three
/// quarters of it — the first value tried put both `+X` bands over one, and
/// `tonemap.slang`'s `saturate` then made the gain this fixture measures a
/// tenth of a level instead of tens.
const LEAK_RADIANCE: f32 = 0.35;

/// How far above the floor [`probe_leak_forward`]'s camera stands.
///
/// [`PROBE_CAMERA_UP`], so the frame maps world to pixels exactly as
/// [`Scene::Probes`]' does and `tests/render_e2e.rs` reuses that inverse rather
/// than deriving a second one.
pub const LEAK_CAMERA_UP: f32 = PROBE_CAMERA_UP;

/// Where the two bands are measured, in world units either side of the divider.
///
/// Half of `LEAK_PROBE_REACH`, so the trilinear blend gives the near probe
/// three quarters and the far one a quarter — both bands read *both* probes,
/// which is what the measurement needs. It is also well outside
/// `crcbl_render::ForwardRenderer`'s occlusion radius from the divider, so the
/// ambient-occlusion pass is not what moves the band.
pub const LEAK_BAND_AT: f32 = 0.75;

/// [`probe_leak_forward`]'s room: the open box at [`LEAK_ROOM_WIDTH`] ×
/// [`LEAK_ROOM_HEIGHT`] × [`LEAK_ROOM_DEPTH`], floor on the plane `y = 0`.
pub(super) fn leak_room() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.5 * LEAK_ROOM_HEIGHT, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::new(
            LEAK_ROOM_WIDTH,
            LEAK_ROOM_HEIGHT,
            LEAK_ROOM_DEPTH,
        ))
}

/// The divider: the demo cube squashed into a slab on the plane `x = 0`, the
/// room's full height and depth.
fn leak_wall() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.5 * LEAK_ROOM_HEIGHT, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::new(
            LEAK_WALL_THICKNESS,
            LEAK_ROOM_HEIGHT,
            LEAK_ROOM_DEPTH,
        ))
}

/// [`probe_leak_forward`]'s volume: two probes on the `x` axis, one either side
/// of the divider, at half the room's height.
///
/// **The `-X` probe is black and the `+X` probe is a constant environment**, so
/// the only light in the frame is the one on the far side of the wall from the
/// `-X` band. That asymmetry is the fixture: with the wall in place the `-X`
/// band must lose it, and the `+X` band — which the same wall cuts off from the
/// *black* probe — must gain.
///
/// Public so `tests/render_e2e.rs` predicts the frame from the rows the device
/// was actually given, on [`probe_grid`]'s terms.
#[must_use]
pub fn probe_leak_grid() -> crate::render::scene::ProbeGrid {
    // A constant environment, projected the only correct way — see
    // `probe_grid`, which argues why a fixture authors an environment and
    // projects it rather than writing coefficients.
    let solid_angle = 4.0 * std::f32::consts::PI / 6.0;
    let mut lit = crate::shaders::probe::GpuProbe::ZERO;
    for direction in [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ] {
        lit.accumulate(direction, [LEAK_RADIANCE; 3], solid_angle);
    }
    crate::render::scene::ProbeGrid {
        update: ProbeUpdate::Authored,
        volume: leak_volume(),
        probes: vec![crate::shaders::probe::GpuProbe::ZERO, lit],
    }
}

/// The volume both divider fixtures place their two probes in: one either side
/// of the wall, at half the room's height.
///
/// One function because the two fixtures are the same room and the same wall —
/// [`probe_leak_grid`] authors its rows and [`probe_bounce_grid`] has the
/// updater fill them — so a probe that moved in one and not the other would put
/// the wall in a different place in each.
///
/// One level, on `probe_grid`'s terms: the claim both fixtures make is about a
/// wall, and a second level would put a second read between the wall and the
/// band.
fn leak_volume() -> crate::shaders::probe::ProbeVolume {
    crate::shaders::probe::ProbeVolume {
        origin: [-LEAK_PROBE_REACH, 0.5 * LEAK_ROOM_HEIGHT, 0.0],
        inv_spacing: [1.0 / (2.0 * LEAK_PROBE_REACH), 0.0, 0.0],
        counts: [2, 1, 1],
        levels: 1,
        steps: crate::shaders::probe::ProbeSteps::default(),
    }
}

/// The camera it is drawn with: straight down at the floor, on
/// [`probe_camera`]'s terms exactly.
fn leak_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, LEAK_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// **The leak fixture**: one room, two probes, and a wall between them that is
/// there or is not.
///
/// The probe visibility rung is that a probe on the far side of
/// a wall from a surface contributes nothing to it. Nothing in a single frame
/// says whether that happened — a room lit by a probe grid looks like a room —
/// so the claim is a comparison of one scene against itself with the wall taken
/// away, which is what makes `wall` a parameter here rather than a second
/// [`Scene`]. [`aa_forward`] and [`ssr_forward`] are public for the same reason.
///
/// Every band the comparison reads is the probe term and nothing else: the sun's
/// direct and flat ambient terms are zero — `probe_sun` — the floor is one
/// flat quad of one albedo, and the reflection pair is refused so no specular
/// can reach it.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built or the capture cannot
/// be uploaded.
pub fn probe_leak_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    wall: bool,
) -> Result<ForwardScene, OffscreenError> {
    let probes = probe_leak_grid();
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    let mut renderer = ForwardRenderer::with_scene(device, queue, format, &scene)?;
    // On `Scene::Probes`' terms: the measured pixels are diffuse probe
    // irradiance, and a rough surface's reflection would put specular into them.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(crcbl_render::RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, leak_room());
    if wall {
        place(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, leak_wall());
    }
    // **After the geometry and before the frame**, which is the whole shape of
    // the capture — see `ForwardRenderer::capture_probe_visibility`. The two
    // arms of this fixture differ in exactly what this call then records.
    renderer.capture_probe_visibility(device, queue)?;
    Ok(ForwardScene {
        camera: leak_camera(),
        sun: probe_sun(),
        renderer: Box::new(renderer),
    })
}

/// The roughness [`probe_leak_reflection_forward`]'s room is shaded at.
///
/// Zero, so `ssr.slang`'s `sharpness_of` gives the march its whole weight:
/// `GpuMaterial::UNTINTED` sits at that shader's `ROUGHNESS_CUTOFF` exactly and
/// derives no reflection at all, which is why this fixture appends a row rather
/// than reusing the one [`probe_leak_forward`] draws with.
const LEAK_MIRROR_ROUGHNESS: f32 = 0.0;

/// The metalness it is shaded at.
///
/// One, and it does two things this fixture needs. A metal has no diffuse lobe,
/// so the probe grid's *diffuse* term — which [`probe_leak_forward`] measures —
/// is gone from these pixels and cannot be mistaken for the specular one; and
/// its `F0` is its base colour rather than a dielectric's 4%, so what the
/// reflection carries is most of the environment it gathered rather than a
/// twenty-fifth of it.
const LEAK_MIRROR_METALLIC: f32 = 1.0;

/// **The leak fixture through a mirror**: [`probe_leak_forward`]'s room, probes
/// and wall, with the room shaded as a mirror and the reflection pair allowed.
///
/// The probe visibility rung reaches the specular path here.
/// `ssr.slang` marches the depth buffer, finds nothing along a ray that leaves
/// this floor upward and outward, and falls back to the same eight probe rows
/// `mesh.slang`'s diffuse gather reads — so a probe on the far side of the
/// divider must contribute nothing to the reflection either.
///
/// `effects` is the caller's rather than forced, because the claim is a
/// comparison: `tests/render_e2e.rs` draws each arm with the reflection pair and
/// again without it, and the difference is the pass's own output and nothing
/// else. [`ssr_forward`] takes its effect set for the same reason.
///
/// **The sky is refused outright.** The fallback is the probe grid *plus* the
/// prefiltered sky, and a sky would add the same term to every arm — which a
/// ratio between two arms is not free to ignore.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built or the capture cannot
/// be uploaded.
pub fn probe_leak_reflection_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    wall: bool,
    effects: crcbl_render::RenderEffects,
) -> Result<ForwardScene, OffscreenError> {
    let probes = probe_leak_grid();
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    // Appended rather than edited in place, on `ssr_rough_floor_forward`'s
    // terms: every other row keeps the value every other fixture draws with.
    let mirror = scene.materials.len();
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        metallic: LEAK_MIRROR_METALLIC,
        roughness: LEAK_MIRROR_ROUGHNESS,
        ..scene.materials[DEMO_UNTINTED]
    });
    let mut renderer = ForwardRenderer::with_scene(device, queue, format, &scene)?;
    renderer.set_effect_request(EffectRequest {
        camera: effects,
        ..EffectRequest::default()
    });
    renderer.set_sky(crcbl_render::Sky::NONE);
    place(&mut renderer, DEMO_OPEN_BOX, mirror, leak_room());
    if wall {
        // The divider through the ordinary row: it is what stands between a
        // probe and a band, and a mirror one would put the room's own walls into
        // the pixels either side of it.
        place(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, leak_wall());
    }
    // [`probe_leak_forward`]'s call, in the same place and for the same reason.
    renderer.capture_probe_visibility(device, queue)?;
    Ok(ForwardScene {
        camera: leak_camera(),
        sun: probe_sun(),
        renderer: Box::new(renderer),
    })
}

// ---------------------------------------------------------------------------
// The updater fixture
// ---------------------------------------------------------------------------

/// How thick the panel [`probe_bounce_forward`] stands against its `+X` wall
/// is.
///
/// [`BLOOM_EMITTER_THICKNESS`](super::screen_space::BLOOM_EMITTER_THICKNESS)'s reasoning stood on end: thin enough that its
/// own ambient occlusion darkens no pixel a band is measured in, thick enough
/// that the depth buffer resolves it against the wall behind it rather than
/// z-fighting with it.
pub(super) const BOUNCE_PANEL_THICKNESS: f32 = 0.02;

/// How far out from the room's centre the panel stands, in world units.
///
/// Against the `+X` wall — half of [`LEAK_ROOM_WIDTH`], less half the panel's
/// own thickness, so the two surfaces touch and neither pokes through the other.
const BOUNCE_PANEL_AT: f32 = 0.5 * LEAK_ROOM_WIDTH - 0.5 * BOUNCE_PANEL_THICKNESS;

/// The base-colour factor the panel reflects the sun with.
///
/// **Red and above one**, on [`BLOOM_EMITTER_GAIN`](super::screen_space::BLOOM_EMITTER_GAIN)'s terms: `base_color` is a
/// linear multiplier into the vertex albedo, so this is how the fixture gets one
/// surface whose bounce is unmistakably its own without inventing an emissive
/// term. Red because the measurement is a channel difference — the sun is white
/// and its direct term lands in all three channels together, so a red channel
/// that moved and a blue one that did not is the panel's flux and nothing else.
pub(super) const BOUNCE_PANEL_GAIN: f32 = 40.0;

/// The base colour the divider is drawn with in this fixture.
///
/// **Nearly black, and that is what makes the measurement a difference of
/// one thing.** The sun comes from `-X`, so the divider's own `-X` face is lit
/// by it — and a white face there is a second thing the arms differ by, since
/// taking the divider away takes that bounce with it. At this albedo the divider
/// occludes and reflects almost nothing, so what the `-X` probe loses to it is
/// the panel across the room and little else.
const BOUNCE_DIVIDER_ALBEDO: f32 = 0.02;

/// The panel: the demo cube flattened into a slab and stood against the `+X`
/// wall, the room's full height and depth.
///
/// **Vertical, and that is the whole fixture.** The surface a probe gathers
/// lights the surfaces its own flux travels *towards*, so a red patch on the
/// floor would light the ceiling and leave the floor — where the bands are
/// measured, and where the camera looks — exactly as it found it. A wall lit by
/// a low sun throws its bounce sideways and down, onto the floor either side of
/// the divider.
fn bounce_panel() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(
        BOUNCE_PANEL_AT,
        0.5 * LEAK_ROOM_HEIGHT,
        0.0,
    )) * glam::Mat4::from_scale(glam::Vec3::new(
        BOUNCE_PANEL_THICKNESS,
        LEAK_ROOM_HEIGHT,
        LEAK_ROOM_DEPTH,
    ))
}

/// The sun [`probe_bounce_forward`] runs under: **low, from `-X`, and the only
/// light in the room**.
///
/// * **From `-X` at forty-five degrees** — it has to reach the panel's inner
///   face, which a sun straight overhead never does, and it has to leave the
///   `-X` band where the measurement is taken lit identically in both arms. Both
///   follow from the direction: the divider's shadow falls on its `+X` side,
///   away from that band, and the panel stands in the light rather than in that
///   shadow.
/// * **No ambient at all** — the flat term is the same in both arms, so it
///   cannot fake the difference, but it is white and it dilutes the channel
///   difference the measurement reads. Zero leaves the direct sun and the
///   updater's bounce as the only two things in a pixel.
pub(super) fn bounce_sun() -> crcbl_render::DirectionalLight {
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::new(-1.0, 1.0, 0.0).normalize(),
        ..dimmed_sun(0.30, 0.0)
    }
}

/// How far out from the `-X` wall [`probe_bounce_forward`]'s camera stands, in
/// world units.
///
/// Close enough that the wall's inner face fills the frame's middle — the
/// measurement is a block at the centre and nothing else, so there is no
/// projection to invert — and far enough out that the near plane is nowhere near
/// it and the `-X` probe stands between the two rather than behind the eye.
const BOUNCE_CAMERA_OUT: f32 = 2.2;

/// The camera it is drawn with: level, from inside the `-X` half, looking
/// straight at that wall's inner face.
///
/// **Not the top-down camera every other probe fixture uses**, and the reason is
/// the measurement. A surface is lit by the flux arriving *at* its own normal,
/// so the floor — which is what a top-down camera sees — reads the hemisphere
/// above it, where a room's bounce has already been counted into the probe's
/// downward lobe and cancels. The `-X` wall's inner face looks the way the
/// panel's flux travels, and the sun never touches it: with the light at `-X`
/// and above, that face is turned away from it. So every level in the block this
/// fixture measures is the probe term.
pub(super) fn bounce_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(
            BOUNCE_CAMERA_OUT - 0.5 * LEAK_ROOM_WIDTH,
            0.5 * LEAK_ROOM_HEIGHT,
            0.0,
        ),
        target: glam::Vec3::new(-0.5 * LEAK_ROOM_WIDTH, 0.5 * LEAK_ROOM_HEIGHT, 0.0),
        up: glam::Vec3::Y,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// **The updater fixture's volume**: `leak_volume`'s, with every row at zero and
/// [`ProbeUpdate::EveryFrame`] on it.
///
/// The rows are zero because they are the updater's to fill — an authored row
/// here would be a value the frame could show whether the reflective shadow map
/// ran or not. Public so `tests/render_e2e.rs` can reserve the volume's own
/// capacity and read its count rather than writing a second copy of either.
#[must_use]
pub fn probe_bounce_grid() -> crate::render::scene::ProbeGrid {
    let volume = leak_volume();
    let probes = vec![crate::shaders::probe::GpuProbe::ZERO; volume.total() as usize];
    crate::render::scene::ProbeGrid {
        update: ProbeUpdate::EveryFrame,
        volume,
        probes,
    }
}

/// **The updater fixture**: a sunlit red slab on one side of a divider, two
/// probes the reflective shadow map fills every frame, and a wall between them
/// that is there or is not.
///
/// The irradiance probes' raster updater, measured the way
/// [`probe_leak_forward`] measures the authored rows: one scene against itself
/// with the divider taken away, because nothing in a single frame says whether a
/// probe gathered flux it should not have.
///
/// **What separates the two arms is one channel.** The sun is white, points
/// straight down and casts no shadow from a vertical wall, so the direct term at
/// a band on the `-X` floor is the same in both arms. The only red in the room
/// is the slab's, it is on the `+X` floor, and the `-X` probe can gather it only
/// when nothing stands between them. So the `-X` band's red channel rises when
/// the wall goes and its blue channel does not — which is the shape no uniform
/// change can fake, and the shape a gather that ignored
/// `probe_chebyshev` would destroy by lighting both arms alike.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built or the capture cannot
/// be uploaded.
pub fn probe_bounce_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    wall: bool,
) -> Result<ForwardScene, OffscreenError> {
    let probes = probe_bounce_grid();
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    // Appended rather than edited in place, on `probe_leak_reflection_forward`'s
    // terms: every other row keeps the value every other fixture draws with.
    let panel = scene.materials.len();
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        base_color: [BOUNCE_PANEL_GAIN, 0.0, 0.0, 1.0],
        ..crate::shaders::mesh::GpuMaterial::UNTINTED
    });
    let divider = scene.materials.len();
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        base_color: [
            BOUNCE_DIVIDER_ALBEDO,
            BOUNCE_DIVIDER_ALBEDO,
            BOUNCE_DIVIDER_ALBEDO,
            1.0,
        ],
        ..crate::shaders::mesh::GpuMaterial::UNTINTED
    });
    let mut renderer = ForwardRenderer::with_scene(device, queue, format, &scene)?;
    // On `probe_leak_forward`'s terms: the measured pixels are the direct sun
    // and the diffuse probe term, and a rough surface's reflection would put
    // specular into them.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(crcbl_render::RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    // No sky, for the same reason `bounce_sun` carries no ambient: the sky is a
    // second environment in the pixel, and this fixture is about the first one.
    renderer.set_sky(crcbl_render::Sky::NONE);
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, leak_room());
    place(&mut renderer, DEMO_CUBE, panel, bounce_panel());
    if wall {
        place(&mut renderer, DEMO_CUBE, divider, leak_wall());
    }
    // **After the geometry and before the frame**, which is the whole shape of
    // the capture — and here it is also what the gather reads: the two arms
    // differ in the visibility this call records, and the updater weighs every
    // map texel by it.
    renderer.capture_probe_visibility(device, queue)?;
    Ok(ForwardScene {
        camera: bounce_camera(),
        sun: bounce_sun(),
        renderer: Box::new(renderer),
    })
}

/// The engine's own description with [`probe_grid`] in it, and nothing else
/// changed.
///
/// The residents, the material rows and the page are [`scene::demo`]'s, so this
/// frame's geometry is the same open box every other scene here can draw and the
/// only difference from the description behind [`ForwardRenderer::new`] is the
/// volume — which is what makes this golden evidence about the probes rather
/// than about a new scene.
///
/// The capacity comes from the volume's own `total` rather than from the row
/// count, so the reservation and the grid cannot disagree about a number
/// `ProbeGrid::check` would then refuse.
///
/// [`scene::demo`]: crate::render::scene::demo
/// [`ForwardRenderer::new`]: crate::render::ForwardRenderer::new
pub(super) fn probe_scene() -> crate::render::scene::SceneDesc<'static> {
    let probes = probe_grid();
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    scene
}

/// Builds [`Scene::Probes`]: the probe room alone under its own grid.
pub(super) fn open(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // **The only scene here built from a description of its own**,
    // and the only thing that differs from `scene::demo`'s is the
    // probe grid — see `probe_scene`. The room is the open box and
    // nothing else: no cube, parked or otherwise, because a second
    // object standing on this floor is a second thing occluding the
    // bands that are the measurement.
    let mut renderer = forward_renderer(device, queue, format, &probe_scene(), path)?;
    // The fixture's measured pixels are diffuse probe irradiance.
    // Reflections now evaluate rough surfaces too, so refuse their
    // pair here rather than letting specular contaminate the Rust
    // mirror comparison below.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, probe_room());
    // The room is placed, so the probes can record it — see
    // `ForwardRenderer::capture_probe_visibility`, which is a call
    // rather than part of `with_scene` because a description has no
    // instances in it. Both probes stand in open air above this
    // floor and neither is behind anything, so what the capture buys
    // *here* is that the fixture exercises the read at all; the
    // leak it exists to stop is checked where geometry stands
    // between a probe and a surface.
    renderer.capture_probe_visibility(device, queue)?;
    Ok(SceneState::Forward {
        camera: probe_camera(),
        light: probe_sun(),
        renderer,
    })
}
