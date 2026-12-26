//! The clipmap, scroll, slab and sealed probe-volume fixtures.

use super::*;

// ---------------------------------------------------------------------------
// The clipmap fixture
// ---------------------------------------------------------------------------

/// How far apart [`probe_clipmap_grid`]'s **level 0** probes stand, in world
/// units.
///
/// Three probes a level, so level 0 reaches this far either side of the room's
/// centre and level 1 reaches twice that. **What sets it is that every probe of
/// every level has to stand inside the room**: level 1's outermost pair is two
/// of these from the centre, and the walls are at half of
/// [`PROBE_ROOM_WIDTH`]. A probe standing in a wall would record that wall as
/// the nearest surface in every downward direction and the Chebyshev test would
/// take its light off the floor — which is the visibility rung working, and
/// would leave this fixture measuring it instead of the level pick.
const PROBE_CLIPMAP_SPACING: f32 = 0.8;

/// How many probes each of [`probe_clipmap_grid`]'s levels holds along `x`.
///
/// Three: two endpoints and a middle, which is the fewest that puts a probe at
/// the centre of each level. `y` and `z` hold one, so the field is a function
/// of `x` alone — [`probe_grid`]'s shape, for [`probe_grid`]'s reason.
const PROBE_CLIPMAP_COUNT: u32 = 3;

/// The radiance of the constant environment each of its levels holds, in linear
/// RGB.
///
/// [`LEAK_RADIANCE`]'s size and [`PROBE_RADIANCE`]'s reasoning: a constant
/// environment of radiance `L` reaches a surface as `π·L`, and the floor face's
/// albedo scales that — so the brightest floor pixel stays under what the
/// swapchain holds and `tonemap.slang`'s `saturate` never touches the
/// measurement.
const PROBE_CLIPMAP_RADIANCE: f32 = 0.35;

/// **The clipmap fixture's volume**: two levels of one grid, the fine one red
/// and the coarse one blue.
///
/// The irradiance probes' layered density. The claim it exists
/// for is that a fragment reads the finest level containing it and *fades* into
/// the next one rather than switching — so the two levels are made as different
/// as two rows can be, and each level's rows are made identical to each other:
///
/// * **Every row of a level is the same constant environment**, so the
///   trilinear gather within a level is flat and the only thing that can move a
///   pixel along the floor is which level it read and in what share.
/// * **The two levels are different colours**, so a shader that picked the
///   wrong level draws the wrong colour rather than a slightly wrong
///   brightness. A constant environment has no linear band at all, which is
///   deliberate: [`Scene::Probes`] is where the spherical harmonic's linear
///   half is measured, and this fixture is about the level pick alone.
///
/// Public so `tests/render_e2e.rs` evaluates the Rust mirror over the rows the
/// device was actually given, on [`probe_grid`]'s terms exactly.
#[must_use]
pub fn probe_clipmap_grid() -> crate::render::scene::ProbeGrid {
    let solid_angle = 4.0 * std::f32::consts::PI / 6.0;
    let constant = |radiance: [f32; 3]| {
        let mut probe = crate::shaders::probe::GpuProbe::ZERO;
        for direction in [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ] {
            probe.accumulate(direction, radiance, solid_angle);
        }
        probe
    };
    let volume = crate::shaders::probe::ProbeVolume {
        origin: [-PROBE_CLIPMAP_SPACING, 0.5 * PROBE_ROOM_HEIGHT, 0.0],
        inv_spacing: [1.0 / PROBE_CLIPMAP_SPACING, 0.0, 0.0],
        counts: [PROBE_CLIPMAP_COUNT, 1, 1],
        levels: 2,
        steps: crate::shaders::probe::ProbeSteps::default(),
    };
    // The levels one after another, finest first — `ProbeGrid::probes` says so
    // and `ProbeVolume::level_row` is what indexes it.
    let mut probes = Vec::with_capacity(volume.total() as usize);
    for radiance in [
        [PROBE_CLIPMAP_RADIANCE, 0.0, 0.0],
        [0.0, 0.0, PROBE_CLIPMAP_RADIANCE],
    ] {
        for _ in 0..volume.per_level() {
            probes.push(constant(radiance));
        }
    }
    crate::render::scene::ProbeGrid {
        volume,
        probes,
        update: ProbeUpdate::Authored,
    }
}

/// **The clipmap fixture**: [`Scene::Probes`]' room and camera over a volume of
/// two levels.
///
/// Public rather than a [`Scene`] for [`probe_leak_forward`]'s reason: what it
/// measures is a *profile across one frame* — the floor's colour along `x` as
/// the read crosses level 0's edge — which no golden of a single image says
/// anything about, and which `tests/render_e2e.rs` reads pixel by pixel against
/// `crcbl_shaders::probe::irradiance_at`.
///
/// Every pixel it measures is the probe term and nothing else, on
/// [`probe_leak_forward`]'s terms exactly: `probe_sun` leaves the direct and
/// flat ambient contributions at zero, the floor is one quad of one albedo, and
/// the reflection pair is refused.
///
/// **The visibility capture runs**, and it is part of what this fixture is
/// about: one capture has to cover every level of the clipmap, which it does
/// because a level's rows are a range of the same table and the image keeps one
/// layer per row.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built or the capture cannot
/// be uploaded.
pub fn probe_clipmap_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
) -> Result<ForwardScene, OffscreenError> {
    let probes = probe_clipmap_grid();
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    let mut renderer = ForwardRenderer::with_scene(device, queue, format, &scene)?;
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(crcbl_render::RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, probe_room());
    renderer.capture_probe_visibility(device, queue)?;
    Ok(ForwardScene {
        camera: probe_camera(),
        sun: probe_sun(),
        renderer: Box::new(renderer),
    })
}

// ---------------------------------------------------------------------------
// The scrolling fixtures
// ---------------------------------------------------------------------------

/// How many probes [`probe_scroll_grid`]'s one level holds along `x`.
///
/// Four, which is the least that makes a wrap something other than a swap: a
/// level of two rotates onto itself after one step and a shader that dropped the
/// wrap entirely would read the same two rows in the same two places half the
/// time.
pub const SCROLL_COUNT: u32 = 4;

/// How far apart those probes stand, in world units.
///
/// Chosen so the whole level is inside the frame at [`PROBE_CAMERA_UP`] — the
/// four probes span `3 · SCROLL_SPACING` and the visible floor is about `3.4`
/// wide — and so a step is a distance the trilinear blend resolves rather than a
/// nudge.
pub const SCROLL_SPACING: f32 = 0.6;

/// The radiance each of [`probe_scroll_grid`]'s constant environments is built
/// at.
///
/// [`PROBE_CLIPMAP_RADIANCE`]'s value and its reason: the brightest band a
/// blend of these can reach stays inside what the swapchain holds, so no
/// measurement is taken through `tonemap.slang`'s `saturate`.
const SCROLL_RADIANCE: f32 = 0.35;

/// **The scrolling fixture's volume**: one level of [`SCROLL_COUNT`] probes
/// along `x`, each holding a *different* constant environment, scrolled by
/// `steps` whole probe steps.
///
/// The irradiance probes' toroidal addressing, as something a
/// frame can be wrong about. A level that has stepped `k` probes wraps cell `c`
/// onto row `(c + k) mod count`, and the only way to see that happen is for the
/// rows to differ from one another: these four hold red, green, blue and yellow,
/// so a step rotates the floor's colours along `x` and a shader that dropped the
/// wrap draws them in the order they were authored in.
///
/// Every row is a *constant* environment and therefore has no linear band at
/// all, which is deliberate on [`probe_clipmap_grid`]'s terms: what this fixture
/// is about is which row a fragment reads, and a directional row would put a
/// second thing in the answer.
///
/// Public so `tests/render_e2e.rs` predicts the frame from the rows and the
/// header the device was actually given, on [`probe_grid`]'s terms.
#[must_use]
pub fn probe_scroll_grid(steps: i32) -> crate::render::scene::ProbeGrid {
    let solid_angle = 4.0 * std::f32::consts::PI / 6.0;
    let constant = |radiance: [f32; 3]| {
        let mut probe = crate::shaders::probe::GpuProbe::ZERO;
        for direction in [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ] {
            probe.accumulate(direction, radiance, solid_angle);
        }
        probe
    };
    let mut scrolled = crate::shaders::probe::ProbeSteps::default();
    scrolled[0] = [steps, 0, 0];
    let volume = crate::shaders::probe::ProbeVolume {
        // Centred on the room, so the level is symmetric about the frame before
        // it is scrolled and the measured bands are as far from either `±X`
        // wall as each other.
        origin: [
            -0.5 * (SCROLL_COUNT - 1) as f32 * SCROLL_SPACING,
            0.5 * PROBE_ROOM_HEIGHT,
            0.0,
        ],
        inv_spacing: [1.0 / SCROLL_SPACING, 0.0, 0.0],
        counts: [SCROLL_COUNT, 1, 1],
        levels: 1,
        steps: scrolled,
    };
    let rows = [
        [SCROLL_RADIANCE, 0.0, 0.0],
        [0.0, SCROLL_RADIANCE, 0.0],
        [0.0, 0.0, SCROLL_RADIANCE],
        [SCROLL_RADIANCE, SCROLL_RADIANCE, 0.0],
    ];
    crate::render::scene::ProbeGrid {
        volume,
        probes: rows.into_iter().map(constant).collect(),
        update: ProbeUpdate::Authored,
    }
}

/// **The scrolling fixture**: [`Scene::Probes`]' room and camera over
/// [`probe_scroll_grid`] at `steps`.
///
/// Public rather than a [`Scene`] for [`probe_clipmap_forward`]'s reason: what
/// it measures is a *profile across one frame* at a scroll offset, which no
/// golden of a single image says anything about, and which `tests/render_e2e.rs`
/// reads pixel by pixel against `crcbl_shaders::probe::irradiance_at` over the
/// same header.
///
/// Every pixel it measures is the probe term and nothing else, on
/// [`probe_leak_forward`]'s terms exactly.
///
/// **The volume is scrolled before the capture**, so the maps are about where
/// the probes actually stand. That is the addressing question by itself; what
/// happens when a volume scrolls *after* a capture is
/// [`probe_slab_forward`]'s.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built or the capture cannot
/// be uploaded.
pub fn probe_scroll_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    steps: i32,
) -> Result<ForwardScene, OffscreenError> {
    let probes = probe_scroll_grid(steps);
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    let mut renderer = ForwardRenderer::with_scene(device, queue, format, &scene)?;
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(crcbl_render::RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, probe_room());
    renderer.capture_probe_visibility(device, queue)?;
    Ok(ForwardScene {
        camera: probe_camera(),
        sun: probe_sun(),
        renderer: Box::new(renderer),
    })
}

/// How wide [`probe_slab_forward`]'s room is, in world units.
///
/// Wide enough that the level stands wholly inside it **before** the step —
/// its far probe is at `SLAB_ORIGIN + SLAB_SPACING`, and a probe outside the
/// room would capture the room's outer shell and occlude everything, which is
/// not the stale reading this fixture is about. The `±X` walls stay far outside
/// the frame at [`SLAB_CAMERA_UP`].
const SLAB_ROOM_WIDTH: f32 = 14.0;

/// How deep it is, and how tall: [`LEAK_ROOM_DEPTH`] and [`LEAK_ROOM_HEIGHT`],
/// so the divider is the room's full height and a probe cannot see over it.
const SLAB_ROOM_DEPTH: f32 = LEAK_ROOM_DEPTH;

/// How tall it is. See [`SLAB_ROOM_DEPTH`].
const SLAB_ROOM_HEIGHT: f32 = LEAK_ROOM_HEIGHT;

/// How far above the floor [`probe_slab_forward`]'s camera stands.
///
/// Higher than [`PROBE_CAMERA_UP`], because this fixture measures a band out at
/// the retained probe as well as two either side of the divider, and the
/// retained probe stands a whole spacing out. `tests/render_e2e.rs` derives its
/// own world-to-pixel mapping from this constant rather than reusing the probe
/// room's.
pub const SLAB_CAMERA_UP: f32 = 4.0;

/// How far apart [`probe_slab_grid`]'s two probes stand, in world units — and
/// therefore how far one whole probe step moves the level.
///
/// **Wide, and the divider is what makes it so.** The band that reads the
/// arrived probe *through* the wall has to clear the wall by more than
/// `crcbl_render::ForwardRenderer`'s occlusion radius, or the ambient-occlusion
/// pass rather than the visibility map would be what darkens it — so the two
/// probes have to be far enough apart that such a band still takes most of its
/// blend from the arrived one.
pub const SLAB_SPACING: f32 = 3.0;

/// Where probe `(0, 0, 0)` stands before the step, on `x`.
///
/// Both probes are on the `+X` side of the divider to begin with, which is the
/// whole setup: the step is what brings one of them across, and the map that row
/// is holding until it is re-captured is one taken from over there.
///
/// It is also where the probe that **stays** ends up standing, which is what
/// `tests/render_e2e.rs` reads the floor over.
pub const SLAB_ORIGIN: f32 = 2.7;

/// Where the level's near probe lands after one step back — [`SLAB_ORIGIN`] a
/// spacing nearer.
///
/// A quarter of a unit from the divider's face, so the map that probe *should*
/// have puts the wall well inside the distance to the `+X` band and well outside
/// the distance to the floor beneath it.
pub const SLAB_ARRIVED_AT: f32 = SLAB_ORIGIN - SLAB_SPACING;

/// The radiance of each of [`probe_slab_grid`]'s two constant environments.
///
/// [`LEAK_RADIANCE`]'s value and its reason: the brightest band stays inside
/// what the swapchain holds, so the measurement is not taken through
/// `tonemap.slang`'s `saturate`.
const SLAB_RADIANCE: f32 = 0.35;

/// **The slab fixture's volume**: two probes a [`SLAB_SPACING`] apart on `x`,
/// both starting on the `+X` side of the divider.
///
/// **Row 1 is red and row 0 is green**, and which is which is the fixture. One
/// step back wraps cell 0 onto row 1, so the probe that *arrives* on the `-X`
/// side is the red one and the probe that *stays* — at [`SLAB_ORIGIN`], where it
/// already was — is the green one. A band beyond the divider may then carry
/// green and must carry no red.
///
/// Public so `tests/render_e2e.rs` reads the rows the device was given.
#[must_use]
pub fn probe_slab_grid() -> crate::render::scene::ProbeGrid {
    let solid_angle = 4.0 * std::f32::consts::PI / 6.0;
    let constant = |radiance: [f32; 3]| {
        let mut probe = crate::shaders::probe::GpuProbe::ZERO;
        for direction in [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ] {
            probe.accumulate(direction, radiance, solid_angle);
        }
        probe
    };
    crate::render::scene::ProbeGrid {
        volume: crate::shaders::probe::ProbeVolume {
            origin: [SLAB_ORIGIN, 0.5 * SLAB_ROOM_HEIGHT, 0.0],
            inv_spacing: [1.0 / SLAB_SPACING, 0.0, 0.0],
            counts: [2, 1, 1],
            levels: 1,
            steps: crate::shaders::probe::ProbeSteps::default(),
        },
        probes: vec![
            constant([0.0, SLAB_RADIANCE, 0.0]),
            constant([SLAB_RADIANCE, 0.0, 0.0]),
        ],
        update: ProbeUpdate::Authored,
    }
}

/// The point [`probe_slab_forward`] follows to, which is one whole probe step
/// back from where the level was authored.
///
/// Named rather than written into the fixture because `tests/render_e2e.rs`
/// asserts the step it produces: the level's authored centre is a probe step
/// past this, so the nearest whole step is exactly one back.
#[must_use]
pub fn slab_follow_point() -> [f32; 3] {
    let centre = probe_slab_grid().volume.centre();
    [centre[0] - SLAB_SPACING, centre[1], centre[2]]
}

/// **The slab fixture**: a room with a divider, a volume captured on one side of
/// it, and one whole probe step that brings a probe across.
///
/// The irradiance probes' recapture: the slab a scroll exposes is
/// captured in the frame it appears, and this is the claim as something a frame
/// can be wrong about. The red probe is captured at [`SLAB_ORIGIN`] `+`
/// [`SLAB_SPACING`], where the divider is nowhere near it; one step back stands
/// it at [`SLAB_ARRIVED_AT`], a quarter unit from the divider's face — and until
/// its map is taken again it reports open space in the direction of the `+X`
/// band, which is light through a wall.
///
/// `follow` is a parameter rather than a second fixture because the claim is a
/// comparison of one scene against itself: with it the level scrolls and the
/// exposed row is re-captured, without it the level stands where it was
/// authored.
///
/// Every band it measures is the probe term and nothing else, on
/// [`probe_leak_forward`]'s terms exactly.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built, the capture cannot
/// be uploaded, or the follow's recapture fails.
pub fn probe_slab_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    follow: bool,
) -> Result<ForwardScene, OffscreenError> {
    let probes = probe_slab_grid();
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    let mut renderer = ForwardRenderer::with_scene(device, queue, format, &scene)?;
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(crcbl_render::RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    let room = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.5 * SLAB_ROOM_HEIGHT, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::new(
            SLAB_ROOM_WIDTH,
            SLAB_ROOM_HEIGHT,
            SLAB_ROOM_DEPTH,
        ));
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, room);
    place(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, leak_wall());
    renderer.capture_probe_visibility(device, queue)?;
    if follow {
        // **After the capture**, which is the whole point: the maps this moves
        // are ones that already exist, and the row the step exposes is
        // re-captured here and nowhere else.
        renderer.follow_probe_volume(device, queue, slab_follow_point())?;
    }
    Ok(ForwardScene {
        camera: Camera {
            eye: glam::Vec3::new(0.0, SLAB_CAMERA_UP, 0.0),
            target: glam::Vec3::ZERO,
            up: glam::Vec3::Z,
            projection: Projection::Perspective {
                fov_y: std::f32::consts::FRAC_PI_3,
                near: 0.01,
            },
        },
        sun: probe_sun(),
        renderer: Box::new(renderer),
    })
}

// ---------------------------------------------------------------------------
// The sealed-cell fixture
// ---------------------------------------------------------------------------

/// How wide [`probe_sealed_forward`]'s room is, in world units.
///
/// [`LEAK_ROOM_WIDTH`]'s reason over a wider grid: the `±X` walls stay well
/// outside the frame, so the only vertical surfaces in the picture are the two
/// vaults and nothing else can stand between a probe and the band.
const SEALED_ROOM_WIDTH: f32 = 6.0;

/// How deep it is.
///
/// **Twice [`PROBE_ROOM_DEPTH`], and the band is what buys the difference.** The
/// measurement has to sit *beside* the vaults rather than under them — the
/// camera looks straight down and a vault hides the floor it stands over — and
/// it has to clear every wall by more than
/// `crcbl_render::ForwardRenderer`'s occlusion radius, on the terms
/// `tests/render_e2e.rs`'s `PROBE_BAND_AT` is chosen under — that constant lives
/// in the test crate, so this is its name rather than a link. Those two put it a
/// unit past where a two-deep room's `±Z` walls are.
/// The walls then leave the frame, which is the bargain [`PROBE_ROOM_WIDTH`]
/// already makes on the other axis.
const SEALED_ROOM_DEPTH: f32 = 4.0;

/// How tall it is. [`PROBE_ROOM_HEIGHT`], which is the height every probe room
/// in this file stands at and the one both vaults are sized under.
const SEALED_ROOM_HEIGHT: f32 = PROBE_ROOM_HEIGHT;

/// How far either side of the room's centre [`probe_sealed_grid`]'s two probes
/// stand, and therefore half the grid's spacing.
///
/// **Wide, because the two corners have to disagree.** The band reads both
/// probes, and what this fixture is about is the *divisor* that combines them:
/// a band near the middle of a narrow cell stands almost equally far from the
/// two probes, which gives their visibility maps almost equal readings and
/// leaves the divisor with nothing to say. At this reach the band stands three
/// times as far along the grid's own axis from one probe as from the other.
const SEALED_PROBE_REACH: f32 = 1.2;

/// Half the width of the vault sealing the `-X` probe, in world units.
///
/// **Deliberately not [`SEALED_LIT_VAULT_HALF`], and the difference is the
/// fixture's own red check.** The bound a sealed corner reports is the variance
/// of what its map can see over the square of how far past that the surface is,
/// cubed — so it scales steeply with the size of the room the probe is shut in,
/// and two probes sealed in *identically* sized vaults report bounds close
/// enough to each other that the weighted mean and the plain trilinear one are
/// the same picture. Nothing in the frame would then notice
/// `PROBE_OCCLUDED_WEIGHT` being deleted from `mesh.slang`. A tight vault
/// against a roomy one puts orders of magnitude between the two bounds while
/// leaving both far under the floor, which is the case this scene exists to put
/// on a device.
///
/// Wide enough all the same that the probe stands clear of every face by far
/// more than `crcbl_render::probe_capture`'s near plane, so no face of it is
/// clipped away and read as open space.
const SEALED_DARK_VAULT_HALF: f32 = 0.15;

/// Half the width of the vault sealing the `+X` probe.
///
/// [`SEALED_DARK_VAULT_HALF`]'s reason, from the other end of the ratio. It is
/// also the vault that has to stay inside the room: at this half-width its top
/// is [`SEALED_ROOM_HEIGHT`]'s upper quarter and its floor is clear of the
/// room's.
const SEALED_LIT_VAULT_HALF: f32 = 0.6;

/// Where the band is read along `x`, in world units.
///
/// Half of `SEALED_PROBE_REACH` towards the `-X` probe, so the trilinear blend
/// gives that probe three quarters and the `+X` one a quarter. **Not the cell's
/// centre**, which is where the two corners are mirror images of one another and
/// their visibility maps read the same by symmetry — see
/// `SEALED_DARK_VAULT_HALF`, which is the other half of the same argument.
///
/// Public so `tests/render_e2e.rs` names the band once rather than twice.
pub const SEALED_BAND_X: f32 = -0.5 * SEALED_PROBE_REACH;

/// Where it is read along `z`.
///
/// Out past both vaults, so the camera sees floor here rather than a lid, and
/// still more than `crcbl_render::ForwardRenderer`'s occlusion radius from every
/// vault and from the `+Z` wall — the condition `PROBE_BAND_AT` is chosen under,
/// which is what makes the occlusion over this block exactly one.
pub const SEALED_BAND_Z: f32 = 0.9;

/// [`probe_sealed_forward`]'s room: the open box at [`SEALED_ROOM_WIDTH`] ×
/// [`SEALED_ROOM_HEIGHT`] × [`SEALED_ROOM_DEPTH`], floor on the plane `y = 0`.
///
/// `probe_room`'s transform for `probe_room`'s reason, the floor at exactly
/// `y = 0` included: it is what lets `tests/render_e2e.rs` name the band's world
/// position without reconstructing anything.
fn sealed_room() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.5 * SEALED_ROOM_HEIGHT, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::new(
            SEALED_ROOM_WIDTH,
            SEALED_ROOM_HEIGHT,
            SEALED_ROOM_DEPTH,
        ))
}

/// A vault: the demo cube as a closed box of half-width `half`, centred on the
/// probe standing at `x` and at the probes' own height.
///
/// A cube because it is closed, which is the whole of the seal:
/// `crcbl_render::probe_capture` draws the scene's triangles with no culling, so
/// a probe standing inside one records its inner faces and every direction it
/// can look along is a wall.
fn sealed_vault(x: f32, half: f32) -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(x, 0.5 * SEALED_ROOM_HEIGHT, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::splat(2.0 * half))
}

/// [`probe_sealed_forward`]'s volume: two probes on the `x` axis
/// `SEALED_PROBE_REACH` either side of the room's centre, at half its height.
///
/// **The rows are [`probe_leak_grid`]'s** — the `-X` probe black and the `+X`
/// probe a constant environment — because this fixture wants what that one
/// wants of them: with one row at zero the band's value is the share of the
/// *other* row the blend gave it, and a share is exactly the quantity a divisor
/// decides. Taken from that function rather than rebuilt so the two fixtures
/// cannot drift into holding different light.
///
/// Public so `tests/render_e2e.rs` predicts the frame from the rows the device
/// was actually given, on [`probe_grid`]'s terms.
#[must_use]
pub fn probe_sealed_grid() -> crate::render::scene::ProbeGrid {
    crate::render::scene::ProbeGrid {
        volume: crate::shaders::probe::ProbeVolume {
            origin: [-SEALED_PROBE_REACH, 0.5 * SEALED_ROOM_HEIGHT, 0.0],
            inv_spacing: [1.0 / (2.0 * SEALED_PROBE_REACH), 0.0, 0.0],
            counts: [2, 1, 1],
            // One level, on `leak_volume`'s terms: the claim is about a cell's
            // eight corners, and a second level would put a second read between
            // them and the band.
            levels: 1,
            steps: crate::shaders::probe::ProbeSteps::default(),
        },
        ..probe_leak_grid()
    }
}

/// **The sealed-cell fixture**: one room, two probes, and a vault around each
/// of them that is there or is not.
///
/// `mesh.slang`'s `probe_irradiance` divides its weighted sum of eight corners
/// by the sum of their weights, and `PROBE_OCCLUDED_WEIGHT` is the floor that
/// keeps that divisor off zero — so a fragment whose every corner is hidden
/// falls back to the plain trilinear blend rather than to a division by nothing.
/// No other probe fixture in this file reaches that case — [`Scene::Probes`]
/// hides none of a band's corners and the divider fixtures hide some — and it is
/// the only arrangement in which the floor is what decides the pixel.
///
/// **`both` is the seal, and it is a parameter for [`probe_leak_forward`]'s
/// reason.** A frame in which every corner is occluded is a frame that looks
/// exactly like one in which none of them are — that is what the fallback
/// *means* — so a single picture cannot say whether the vaults occluded
/// anything at all. Drawn with `both`, the cell is sealed and the band must be
/// the plain blend. Drawn without it, only the black `-X` probe is sealed, its
/// three quarters of the blend are weighed out, and the band must jump to
/// nearly the whole of the lit probe. The second arm is what makes the first
/// one a measurement rather than a tautology.
///
/// Every band either arm reads is the probe term and nothing else, on
/// [`probe_leak_forward`]'s terms exactly: `probe_sun` leaves the direct and
/// flat ambient contributions at zero, the floor is one quad of one albedo, and
/// the reflection pair is refused. The camera is `probe_camera`'s rather than
/// one of its own, because `tests/render_e2e.rs` turns the band's pixels back
/// into world positions through that camera's mapping and a second copy of it
/// would agree only until somebody moved one of them.
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built or the capture cannot
/// be uploaded.
pub fn probe_sealed_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    both: bool,
) -> Result<ForwardScene, OffscreenError> {
    let probes = probe_sealed_grid();
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    let mut renderer = ForwardRenderer::with_scene(device, queue, format, &scene)?;
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(crcbl_render::RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, sealed_room());
    place(
        &mut renderer,
        DEMO_CUBE,
        DEMO_UNTINTED,
        sealed_vault(-SEALED_PROBE_REACH, SEALED_DARK_VAULT_HALF),
    );
    if both {
        place(
            &mut renderer,
            DEMO_CUBE,
            DEMO_UNTINTED,
            sealed_vault(SEALED_PROBE_REACH, SEALED_LIT_VAULT_HALF),
        );
    }
    // After the geometry and before the frame, on `probe_leak_forward`'s terms:
    // the two arms differ in exactly what this call records.
    renderer.capture_probe_visibility(device, queue)?;
    Ok(ForwardScene {
        camera: probe_camera(),
        sun: probe_sun(),
        renderer: Box::new(renderer),
    })
}
