//! The render layer, on whichever backend the registry opens — one frame of
//! every [`Scene`] through the engine's own renderers, read back and compared
//! against a checked-in golden.
//!
//! # Why this exists, and why here
//!
//! The render layer had only ever run on Vulkan, and that was the gap: the
//! frame graph, the cull pass, draw generation, forward and tonemap execute on
//! `crcbl-vk` (`crates/crcbl-vk/tests/vk_e2e/mesh.rs`) and on nothing else
//! below the seam. `crcbl-mtl`'s own suite proves the *HAL* — dispatch,
//! encoders, bindings, copies — and has never constructed a
//! [`ForwardRenderer`]. A green `mtl e2e` is therefore not evidence about the
//! renderer.
//!
//! This test is in `crcbl` rather than in `crcbl-mtl` because `crcbl` is the
//! only crate that depends on the renderer *and* on the backends: `crcbl-render`
//! is above the seam and names no backend, `crcbl-mtl` is below it and names no
//! renderer. A dev-dependency from `crcbl-mtl` on `crcbl-render` would be
//! acyclic — `crcbl-render`'s manifest takes `crcbl-hal` and nothing below it —
//! but it would have to rebuild the offscreen surface, swapchain, readback and
//! row-unpadding that [`crate::screenshot`](crcbl::screenshot) already owns and
//! that `web/run-cross-backend-e2e.sh` already drives, and it could not assert
//! the thing a Metal run most needs asserted: that the *registry* picked Metal.
//!
//! # One test per scene, every backend
//!
//! [`OffscreenSetup::open`] opens whatever [`crcbl::backend::open`] selects, so
//! `CRCBL_GPU` decides which backend draws and this file is the same set of
//! tests on all of them. That is deliberate rather than incidental:
//!
//! * The golden is only trustworthy while something keeps re-deriving it, and
//!   the Metal arm cannot (see `run-render-e2e.sh` and the `mtl-e2e` job). The
//!   Vulkan arm is what stops it rotting.
//! * Shader-portability rule 5 (`docs/backends.md`) — a shader
//!   compiles to all four targets and *means something different on each* — has
//!   already cost this repo two real bugs (`SV_InstanceID`, `SV_VertexID`), and
//!   both were caught only by rendering one scene through two targets. MSL is a
//!   target nothing has ever crossed. Comparing Metal's frame against a
//!   Vulkan-blessed reference is the same detector pointed at the third target.
//!
//! # One reference set, shared by every backend
//!
//! **Do not split the references per backend.** The shared set _is_ the
//! cross-backend detector: a reference blessed on one backend and checked on
//! the others is the same comparison a dedicated compare script performs,
//! spread across CI jobs. A per-backend split deletes exactly the detection
//! this file exists for — every backend would then agree with itself and
//! nothing would compare them.
//!
//! `crcbl_golden::Tolerance::RASTERISER` was measured for this and not chosen:
//! radv against lavapipe differs over most of the frame on the HDR path at a
//! max channel delta of 1, which is why `max_channel_delta` is the load-bearing
//! number and the failing-pixel ratio is not. **A mean-error budget was tried and
//! rejected** — legitimate HDR drift exceeds a visible recolour regression, so
//! a budget loose enough to pass the first admits the second.
//!
//! # Why all three scenes, and why one test each
//!
//! Decided: the four-backend compare is more scenes in `render_e2e`, not a new
//! job. This file used to draw [`Scene::Cube`] alone, which exercises
//! `mesh.slang` and `tonemap.slang`; `sprite.slang` and `ui.slang` were
//! compared across targets only by the vk-against-wgpu gate that went with
//! `crcbl-wgpu`. Those two shaders are precisely the ones that have diverged
//! per target here — `SV_InstanceID` in the sprite pass, `SV_VertexID` in the
//! mesh pool — so MSL and DXIL had no comparison at all for the code with the
//! actual history.
//!
//! One `#[test]` per scene rather than one that loops, because the name is the
//! failure report: a runner nobody can attach a debugger to prints the test
//! name and a diff, and `the_sprite_scene_…` has already said which shader
//! broke before anyone reads the numbers. It also means `-E 'test(sprite)'`
//! reruns the one scene under investigation instead of three device opens.

#![cfg(feature = "render-e2e")]

use crcbl::adapter::{ADAPTER_ENV_VAR, device_type_from_name};
use crcbl::backend::{BACKEND_ENV_VAR, GpuBackend};
use crcbl::hal::{Features, Format, GeometryPath};
use crcbl::screenshot::{ForwardScene, OffscreenSetup, Scene};
use crcbl::shaders::tonemap::TonemapCurve;
use crcbl_golden::{ChannelOrder, Golden, Image};

/// What this binary calls itself in the lines [`Offscreen`] prints.
///
/// Read by `tests/offscreen/verdict.rs`, which is shared with `tiling_e2e.rs`
/// and `gltf_e2e.rs` and therefore cannot name any of them.
const SUITE: &str = "crcbl render e2e";

/// The same scene with `tonemap.slang`'s exposure-and-clamp selected, which is
/// the operator a claim that predicts a **code value** has to be measured under.
///
/// `ForwardRenderer` draws with the ACES fit by default, and every host model in
/// this file — `crcbl_shaders::probe::irradiance_at`, a sky-view LUT's
/// irradiance, a trilinear blend of probe rows — predicts a swapchain level from
/// the radiance the shading computed, through an sRGB encode and nothing else.
/// The clamp is the identity on `0..=1`, so it is the operator that leaves that
/// prediction the whole of the transform; the fit is a further monotone remap
/// the model does not carry, and under it every one of those budgets would be
/// measuring the curve.
///
/// **The goldens are not drawn through this.** They are the frame the engine
/// draws by default, and a fixture that needs both — the probe room, the
/// specular plate, the gradient mirror — draws two frames rather than choosing.
fn scene_referred(mut scene: ForwardScene) -> ForwardScene {
    scene.renderer.set_tonemap_curve(TonemapCurve::Clamp);
    scene
}

/// Which frame a scene's `inspect` claim is measured on.
///
/// A [`Scene`] is built inside `crcbl::screenshot`, so a fixture drawing one
/// cannot hand its renderer [`scene_referred`] on the way past — it asks for the
/// operator afterwards, and the scenes whose claim is a host-model comparison
/// need a frame of their own to ask it of.
#[derive(Clone, Copy)]
enum ClaimFrame {
    /// The frame the golden is compared against: what the engine draws by
    /// default, and what a claim about *where* the frame is bright reads.
    TheOneTheGoldenIs,
    /// A second frame of the same scene under the clamp, for a claim that
    /// predicts a **code value** — [`scene_referred`] is the argument.
    ASecondOneUnderTheClamp,
}

/// One more frame of `scene`, drawn under the clamp — [`scene_referred`]'s
/// argument for a [`Scene`] this fixture does not build itself.
fn a_clamped_frame_of(scene: Scene, extent: (u32, u32), name: &str) -> Image {
    a_clamped_frame_on_path(scene, extent, name, None)
}

fn a_clamped_frame_on_path(
    scene: Scene,
    extent: (u32, u32),
    name: &str,
    path: Option<GeometryPath>,
) -> Image {
    let setup = match path {
        Some(path) => OffscreenSetup::open_on_path(extent.0, extent.1, scene, path),
        None => OffscreenSetup::open(extent.0, extent.1, scene),
    }
    .unwrap_or_else(|why| panic!("a GPU backend opens for the {name} scene: {why}"));
    let mut setup = Offscreen::guard(SUITE, setup);
    if let Some(path) = path {
        assert_eq!(
            setup.geometry_path(),
            Some(path),
            "the clamped claim must use the requested geometry tail"
        );
    }
    assert!(
        setup.set_tonemap_curve(TonemapCurve::Clamp),
        "the {name} scene draws through a forward renderer, so the pin has to reach one"
    );
    let format = setup.format();
    let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
    setup.finish();
    Image::from_readback(width, height, &pixels, channel_order(format))
        .expect("the readback is exactly one image")
}

// The teardown, out of `tests/offscreen/` rather than in here, because the other
// two suites tear the same fixture down and a second copy is a second place a
// fix has to land. That directory holds no `main.rs`, so Cargo builds no target
// of its own from it.
#[path = "offscreen/verdict.rs"]
mod verdict;

use verdict::Offscreen;

// The fixture the backend-agnostic GPU suites open with, out of
// `tests/gpu_scene/` for the reason its header gives. This suite draws its
// frames through `crcbl::screenshot` and wants none of it — `wind` below opens
// a device of its own, dispatches a compute shader and reads a buffer back,
// which is what that fixture is.
#[path = "gpu_scene/harness.rs"]
mod harness;

// `docs/plan/water.md` rung 1's fixture, in a file of its own for the reason
// it gives.
#[path = "render_e2e/still_pool.rs"]
mod still_pool;

// The atmosphere's aerial perspective against the host's `AerialView`, in a
// file of its own on `still_pool`'s terms.
#[path = "render_e2e/aerial.rs"]
mod aerial;

// `docs/plan/wind.md` rung W1's CPU–GPU agreement: the wind field's shader
// against the authoritative CPU copy, at fixed points. Here rather than in a
// suite of its own because this is the runner that goes round both a software
// rasteriser and the hardware adapter, which is what a claim about filtering
// hardware needs.
#[path = "render_e2e/wind.rs"]
mod wind;

// `docs/plan/grass.md` rung G1's field, in a file of its own for the reason
// it gives: most of its claims read the instance data a generation dispatch
// wrote rather than the pixels a draw produced.
#[path = "render_e2e/grass.rs"]
mod grass;

// `docs/plan/grass.md` rung G3's shells, beside rung G1's cards: its claims
// are relations to the card meadow's frame and readback, which `grass` holds
// the helpers for.
#[path = "render_e2e/grass_shells.rs"]
mod grass_shells;

// `docs/plan/grass.md` rung G2's mesh blades, beside the other two looks: its
// claims read both of their files' helpers.
#[path = "render_e2e/grass_blades.rs"]
mod grass_blades;

// The GPU-driven rendering plan's (`docs/rendering.md`) occlusion proving
// scene, in a file of its own because its claims walk a path in
// `tests/mesh_e2e/`.
#[path = "render_e2e/occluders.rs"]
mod occluders;

// The UI's draw-list primitives, in a file of their own for the same reason.
#[path = "render_e2e/ui_primitives.rs"]
mod ui_primitives;

// The UI element tree, laid out by Taffy, for the same reason.
#[path = "render_e2e/ui_tree.rs"]
mod ui_tree;

// UI stylesheets and the cascade, for the same reason.
#[path = "render_e2e/ui_style.rs"]
mod ui_style;

// The UI's real fonts, wrapping and kerning, for the same reason.
#[path = "render_e2e/ui_text.rs"]
mod ui_text;

// UI focus, scopes and scrolling into view, for the same reason.
#[path = "render_e2e/ui_focus.rs"]
mod ui_focus;

// The UI widget set, for the same reason.
#[path = "render_e2e/ui_widgets.rs"]
mod ui_widgets;

// The UI text input, for the same reason.
#[path = "render_e2e/ui_text_input.rs"]
mod ui_text_input;

// The UI's outliner, tabs and dock, for the same reason.
#[path = "render_e2e/ui_layout.rs"]
mod ui_layout;

// The UI's property inspector, for the same reason.
#[path = "render_e2e/ui_inspector.rs"]
mod ui_inspector;

#[path = "render_e2e/lights.rs"]
mod lights;

#[path = "render_e2e/local_shadows.rs"]
mod local_shadows;

#[path = "render_e2e/area_light.rs"]
mod area_light;

#[path = "render_e2e/materials.rs"]
mod materials;

#[path = "render_e2e/ambient_occlusion.rs"]
mod ambient_occlusion;

#[path = "render_e2e/reflections.rs"]
mod reflections;

#[path = "render_e2e/bloom.rs"]
mod bloom;

#[path = "render_e2e/antialiasing.rs"]
mod antialiasing;

#[path = "render_e2e/probes.rs"]
mod probes;

#[path = "render_e2e/sky.rs"]
mod sky;

#[path = "render_e2e/parity.rs"]
mod parity;

#[path = "render_e2e/frames.rs"]
mod frames;

/// The size the goldens were blessed at.
///
/// The same 256x192 the cross-backend harness and `crcbl-vk`'s mesh suite use,
/// and for the reason those state: the structural metric averages over 8x8
/// blocks, and a smaller frame gives it too few of them to mean anything.
const EXTENT: (u32, u32) = (256, 192);

/// A second size the odd-extent goldens were blessed at, chosen for being
/// awkward rather than round.
///
/// Neither dimension is a multiple of 64, and neither is a multiple of 4.
/// The vk-against-wgpu gate is where this size came from, and its
/// `CRCBL_CROSS_SIZES` said what it is for: a readback whose rows are padded to
/// a backend's own alignment — the 256-byte row pitch wgpu enforces and Vulkan
/// does not — hands back an image whose stride is wider than its width, and code
/// that assumes the two are equal produces a sheared frame at this size and a
/// correct one at every multiple of 64. [`EXTENT`] cannot catch that class,
/// because 256 already satisfies every alignment anything asks for.
const EXTENT_ODD: (u32, u32) = (97, 61);

/// How far apart a channel must be before two pixels count as different colours
/// rather than the same one off two rasterisers.
///
/// The comparison below runs at `crcbl_golden::Tolerance::RASTERISER`, whose
/// `max_channel_delta` is the largest per-channel difference two rasterisers are
/// allowed to have on the *same* picture. This threshold is several times that,
/// because the question it answers is "did anything draw here", not "is this the
/// right colour" — the golden is what answers the second one.
const PAINTED_DELTA: u8 = 8;

/// What channel order [`OffscreenSetup::draw_and_readback`]'s bytes are in.
///
/// The same three lines as `crcbl-cli`'s `screenshot::channel_order` and
/// `vk_e2e/mesh.rs`'s, and not shared with either: `crcbl-golden` is a
/// **dev**-dependency here precisely so `png` reaches no shipped binary, so
/// `crcbl::screenshot` cannot name [`ChannelOrder`] to hand one out.
fn channel_order(format: Format) -> ChannelOrder {
    match format {
        Format::Bgra8Unorm | Format::Bgra8UnormSrgb => ChannelOrder::Bgra,
        _ => ChannelOrder::Rgba,
    }
}

/// Whether two pixels differ by more than driver noise, in RGB.
///
/// Alpha is ignored: the readback's alpha is the attachment's rather than
/// anything the scene chose, and both sprite and UI content is opaque by the
/// time it reaches the target.
fn differ(pixel: [u8; 4], other: [u8; 4]) -> bool {
    pixel[..3]
        .iter()
        .zip(&other[..3])
        .any(|(left, right)| left.abs_diff(*right) >= PAINTED_DELTA)
}

/// Every pixel of a block `half` wide and `half` tall about `centre`, clipped to
/// the frame.
///
/// One definition because three readers walk the same block and one of them —
/// [`predicted_block_channel`] — is a *model* of what the other two measure. Two
/// loops that have to agree pixel for pixel are two loops that will not.
fn block_pixels(centre: (u32, u32), half: (u32, u32)) -> impl Iterator<Item = (u32, u32)> {
    (centre.1.saturating_sub(half.1)..(centre.1 + half.1).min(EXTENT.1)).flat_map(move |y| {
        (centre.0.saturating_sub(half.0)..(centre.0 + half.0).min(EXTENT.0)).map(move |x| (x, y))
    })
}

/// The mean brightness of a `width` by `height` block of the frame centred on
/// `(x, y)`, summed over RGB.
///
/// A block rather than a pixel, for the reason `crcbl-vk`'s shadow suite gives:
/// PCF makes a shadow edge a gradient several texels wide, and a single sample
/// lands wherever that gradient happens to fall.
fn block_brightness(image: &Image, centre: (u32, u32), half: (u32, u32)) -> f32 {
    let mut total = 0.0f32;
    let mut count = 0u32;
    for (x, y) in block_pixels(centre, half) {
        let pixel = image.pixel(x, y).expect("inside the frame");
        total += f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2]);
        count += 1;
    }
    assert!(count > 0, "an empty block measures nothing");
    total / (count as f32 * 3.0)
}

/// The mean of one channel over the same block [`block_brightness`] averages.
///
/// **For a claim about a hue rather than about a level.** A reflection adds the
/// reflected surface's colour to the reflector's own, so where the two are
/// different colours the change is much larger in the channel one of them has
/// least of than it is in the mean of three — see
/// [`the_floor_reflects_the_pyramid_and_only_under_it`], which is the one caller.
fn block_channel(image: &Image, centre: (u32, u32), half: (u32, u32), index: usize) -> f32 {
    let mut total = 0.0f32;
    let mut count = 0u32;
    for (x, y) in block_pixels(centre, half) {
        let pixel = image.pixel(x, y).expect("inside the frame");
        total += f32::from(pixel[index]);
        count += 1;
    }
    assert!(count > 0, "an empty block measures nothing");
    total / count as f32
}

/// Draws one frame of `scene` at `extent` and compares it against
/// `tests/golden/{golden}.png`.
///
/// **What the assertions are for, in the order a failure would hit them:**
///
/// 1. The backend that opened is the one that was asked for. Every backend
///    draws these scenes identically by construction, so a Metal run that fell
///    back to wgpu would produce a passing frame and prove nothing about Metal.
/// 2. The adapter it opened is the class
///    [`ADAPTER_ENV_VAR`](crcbl::adapter::ADAPTER_ENV_VAR) named, and both the
///    adapter and the pin are printed. The same argument one layer down: this
///    frame died on `windows-latest` with `DXGI_ERROR_DEVICE_REMOVED` because
///    the first enumerated adapter is not a usable device there.
/// 3. The device's [`GeometryPath`](crcbl::hal::GeometryPath) is reported, and
///    the frame is drawn through whichever indirect tail it selects. Metal
///    reports no `DRAW_INDIRECT_COUNT` — the flag is absent from the API rather
///    than unimplemented — so it selects
///    [`IndirectPerBatch`](crcbl::hal::GeometryPath::IndirectPerBatch), the arm
///    that until now had only ever run on Vulkan behind a forced selector.
/// 4. Something drew: at least `min_colors` colours, plus `inspect`'s
///    scene-specific claim about *where* it drew. A full-screen quad and a blank
///    frame both fail these and neither is distinguishable by a tolerance.
/// 5. The picture is the one that was reviewed.
///
/// Both halves of 4 are per scene, because the scenes are not equally colourful
/// and they are not the same shape: the cube has a lit centre against a dark
/// clear, the sprite scene has four rectangles with gaps between them, and the
/// UI frame is a composite over a background it never clears.
fn draw_scene_and_match_its_golden(
    scene: Scene,
    golden: &str,
    extent: (u32, u32),
    min_colors: usize,
    inspect: fn(&Image),
) {
    draw_scene_and_match_its_golden_measuring(
        scene,
        golden,
        extent,
        min_colors,
        inspect,
        ClaimFrame::TheOneTheGoldenIs,
    );
}

/// [`draw_scene_and_match_its_golden`] saying which frame `inspect` reads.
///
/// The golden is always the frame the engine draws by default; `claim` is only
/// about the measurement in front of it — see [`ClaimFrame`].
fn draw_scene_and_match_its_golden_measuring(
    scene: Scene,
    golden: &str,
    extent: (u32, u32),
    min_colors: usize,
    inspect: fn(&Image),
    claim: ClaimFrame,
) {
    // **Install a logger before opening anything.** Without one, every
    // `log::info!` a backend emits on the way to a device — the adapter it
    // chose, the surface it built, whether a validation layer loaded — goes
    // nowhere. Two sessions were spent diagnosing a D3D12 failure inside
    // `open` with no backend output at all in the run, for exactly this
    // reason: the panic message was the only evidence, and it named the call
    // that noticed rather than the one that caused it.
    crcbl_core::log::init_logging();

    // `unwrap_or_else` rather than `expect`, which would format the error with
    // `Debug` and escape the newlines out of the adapter listing a pin miss
    // carries — on a runner nobody can log into, that listing is the whole
    // diagnosis.
    let setup = OffscreenSetup::open(extent.0, extent.1, scene)
        .unwrap_or_else(|why| panic!("a GPU backend opens for the {golden} scene: {why}"));
    let mut setup = Offscreen::guard(SUITE, setup);

    let backend = setup.backend();
    let caps = setup.caps();
    // Printed unconditionally, and read with `--success-output immediate`: on a
    // green run — the run where the selected path is worth knowing — nextest
    // captures this and it is otherwise invisible.
    eprintln!(
        "crcbl render e2e: {backend} selected {:?} / {:?} / {:?} for the {golden} scene",
        setup
            .geometry_path()
            .unwrap_or_else(|| caps.geometry_path()),
        caps.binding_model(),
        caps.lighting_path(),
    );

    // The adapter line, and the raw pin beside it. `run-render-e2e.sh` matches
    // the pin back against what it exported, because the one failure this test
    // cannot see is the variable never reaching this process: the pin would be
    // `None` here, `select` would take the first adapter, and every assertion
    // below would pass on a device nobody asked for.
    let adapter = setup.adapter();
    let requested_adapter = crcbl::adapter::pin();
    eprintln!(
        "crcbl render e2e: device on adapter {id} {name:?} type={kind:?} ({ADAPTER_ENV_VAR}={pin})",
        id = adapter.id.0,
        name = adapter.name,
        kind = adapter.device_type,
        pin = requested_adapter.as_deref().unwrap_or("<unset>"),
    );

    // **The device took the best path its adapter offers.** The frame alone
    // cannot say — every path draws this scene identically, which is what
    // `the_*_scene_draws_the_same_frame_on_every_geometry_path` checks — so a
    // request that omitted a selector's flag would leave the renderer on a
    // lesser tail and every assertion below would still pass. That is not
    // hypothetical: `Features::MESH_SHADER` is not part of `GPU_DRIVEN`, so
    // until `OffscreenSetup::OPTIONAL_FEATURES` named it, an adapter reporting
    // mesh shaders drew this frame through `IndirectCount` and nothing said so.
    let offered = setup
        .adapter_caps()
        .expect("the adapter the device opened on describes itself");
    assert_eq!(
        caps.geometry_path(),
        offered.geometry_path(),
        "adapter {} offers {:?} and the device opened on {:?} — a selector's flag \
         was not asked for, so the frame took a lesser tail than this machine can run",
        adapter.name,
        offered.geometry_path(),
        caps.geometry_path(),
    );
    if let Some(path) = setup.geometry_path() {
        assert_eq!(
            path,
            setup.preferred_geometry_path(),
            "the forward renderer must build the device's preferred supported path"
        );
    }

    // A pin the loader ignored is the failure this catches, and it is the same
    // class as a suite that runs no tests. Both names go through the mappings
    // that already exist rather than a third table.
    if let Ok(requested) = std::env::var(BACKEND_ENV_VAR) {
        let opened = GpuBackend::from_name(&backend.to_string())
            .expect("every backend the registry can open has a GpuBackend spelling");
        assert_eq!(
            Some(opened),
            GpuBackend::from_name(&requested),
            "{BACKEND_ENV_VAR}={requested} was asked for and {backend} drew the frame"
        );
    }
    // Same shape one layer down: `select` refuses a class it cannot find, so
    // this can only fire if it resolved to something else — but it is the
    // assertion that makes the pin's arrival observable rather than assumed.
    if let Some(requested) = requested_adapter.as_deref() {
        let want = device_type_from_name(requested)
            .unwrap_or_else(|| panic!("{ADAPTER_ENV_VAR}={requested} is not a device class"));
        assert_eq!(
            adapter.device_type, want,
            "{ADAPTER_ENV_VAR}={requested} was asked for and adapter {} ({:?}) drew the frame",
            adapter.name, adapter.device_type
        );
    }

    let format = setup.format();
    let ((width, height), pixels) = setup.draw_and_readback().expect("the frame renders");
    // Before any assertion: `finish` waits the device idle and asks the device
    // what it saw, and a device lost during the frame — or a frame the
    // validation layer refused — surfaces there and nowhere else. A run that
    // panicked on the pixels first would report a wrong picture where the real
    // answer is that the GPU never legally drew it.
    setup.finish();

    assert_eq!(
        (width, height),
        extent,
        "the swapchain handed back {width}x{height} for a frame asked for at {}x{} — an extent \
         the {golden} golden was not blessed at",
        extent.0,
        extent.1
    );
    let image = Image::from_readback(width, height, &pixels, channel_order(format))
        .expect("the readback is exactly one image");

    let colors = image.distinct_colors(min_colors);
    assert!(
        colors >= min_colors,
        "a {golden} frame with {colors} distinct colour(s) (counted to {min_colors}) is not \
         evidence — nothing drew, or only the clear did"
    );
    match claim {
        ClaimFrame::TheOneTheGoldenIs => inspect(&image),
        ClaimFrame::ASecondOneUnderTheClamp => {
            inspect(&a_clamped_frame_of(scene, extent, golden));
        }
    }

    let reference = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{golden}.png"));
    let golden_image = Golden::new(reference);
    let comparison = golden_image
        .check(&image)
        .expect("the reference is readable")
        .into_result()
        .unwrap_or_else(|message| panic!("{message}"));
    eprintln!(
        "crcbl render e2e: golden {golden} on {backend} — {}",
        comparison.summary()
    );
}

/// Draws each supported forward geometry tail explicitly and compares every
/// lesser tail with the highest supported one. Device feature negotiation and
/// performance preferences cannot turn this into a same-path comparison.
/// Every frame still has to hold the scene and obey the original image budget.
///
/// The tails come from [`OffscreenSetup::probe`], which opens the device and no
/// scene; `the_device_probe_reports_what_an_opened_setup_does` holds it to what
/// a setup reports.
fn draw_scene_on_every_geometry_path(
    scene: Scene,
    name: &str,
    min_colors: usize,
    inspect: fn(&Image),
) {
    draw_scene_on_every_geometry_path_measuring(
        scene,
        name,
        min_colors,
        inspect,
        ClaimFrame::TheOneTheGoldenIs,
    );
}

/// [`draw_scene_on_every_geometry_path`] saying which frame `inspect` reads.
///
/// The arms use the default visual settings with an exact geometry selection;
/// `claim` is only about the measurement that
/// says either arm holds the scene at all. See [`ClaimFrame`].
fn draw_scene_on_every_geometry_path_measuring(
    scene: Scene,
    name: &str,
    min_colors: usize,
    inspect: fn(&Image),
    claim: ClaimFrame,
) {
    crcbl_core::log::init_logging();
    assert!(!matches!(scene, Scene::Sprite | Scene::Ui));
    let probe = OffscreenSetup::probe()
        .unwrap_or_else(|why| panic!("a GPU backend opens for the {name} scene: {why}"));
    let features = probe.caps.features;
    let adapter = probe.adapter.name;
    let backend = probe.backend;

    let paths: Vec<_> = [
        GeometryPath::MeshShader,
        GeometryPath::IndirectCount,
        GeometryPath::IndirectPerBatch,
    ]
    .into_iter()
    .filter(|path| match path {
        GeometryPath::MeshShader => {
            features.contains(Features::MESH_SHADER)
                && (!matches!(scene, Scene::Dunes) || features.contains(Features::TASK_SHADER))
        }
        GeometryPath::IndirectCount => features.contains(Features::DRAW_INDIRECT_COUNT),
        GeometryPath::IndirectPerBatch => true,
    })
    .collect();
    if matches!(scene, Scene::Dunes)
        && features.contains(Features::MESH_SHADER)
        && !features.contains(Features::TASK_SHADER)
    {
        eprintln!(
            "crcbl render e2e: dunes MeshShader tail cannot select DAG levels without TASK_SHADER"
        );
    }
    let mut frames = Vec::new();
    for requested in paths {
        let setup = OffscreenSetup::open_on_path(EXTENT.0, EXTENT.1, scene, requested)
            .unwrap_or_else(|why| panic!("the {name} scene opens on {requested:?}: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        assert_eq!(
            setup.adapter().name,
            adapter,
            "the arms opened different adapters"
        );
        assert_eq!(
            setup.backend(),
            backend,
            "the arms opened different backends"
        );
        assert_eq!(
            setup.caps().features,
            features,
            "the arms have different device features"
        );
        assert_eq!(
            setup.geometry_path(),
            Some(requested),
            "the {name} scene did not select its exact requested tail"
        );
        assert!(
            !frames.iter().any(|(path, _)| *path == requested),
            "duplicate geometry tail is not a cross-path comparison"
        );
        eprintln!(
            "crcbl render e2e: {name} on {backend} adapter {adapter:?} — explicitly requested and drew through {requested:?}"
        );
        let format = setup.format();
        let ((width, height), pixels) = setup
            .draw_and_readback()
            .unwrap_or_else(|why| panic!("the {name} frame renders on {requested:?}: {why}"));
        setup.finish();
        assert_eq!(
            (width, height),
            EXTENT,
            "{requested:?} drew a different extent"
        );
        frames.push((
            requested,
            Image::from_readback(width, height, &pixels, channel_order(format))
                .expect("the readback is exactly one image"),
        ));
    }
    let (best_path, best) = &frames[0];
    if frames.len() == 1 {
        eprintln!(
            "crcbl render e2e: {name} has only {best_path:?}; image checks run, no cross-path evidence available"
        );
        inspect_scene_frame(
            scene,
            name,
            min_colors,
            inspect,
            claim,
            best,
            Some(*best_path),
        );
    }
    for (lesser_path, lesser) in &frames[1..] {
        assert_ne!(best_path, lesser_path);
        compare_scene_frames(
            scene,
            name,
            min_colors,
            inspect,
            claim,
            &format!("{best_path:?}"),
            best,
            &format!("{lesser_path:?}"),
            lesser,
            Some((*best_path, *lesser_path)),
        );
    }
}

fn inspect_scene_frame(
    scene: Scene,
    name: &str,
    min_colors: usize,
    inspect: fn(&Image),
    claim: ClaimFrame,
    best: &Image,
    path: Option<GeometryPath>,
) -> usize {
    let colors = best.distinct_colors(min_colors);
    assert!(
        colors >= min_colors,
        "a {name} frame with {colors} distinct colour(s) (counted to {min_colors}) is not \
         evidence — comparing it against another frame like it proves nothing"
    );
    match claim {
        ClaimFrame::TheOneTheGoldenIs => inspect(best),
        ClaimFrame::ASecondOneUnderTheClamp => {
            inspect(&a_clamped_frame_on_path(scene, EXTENT, name, path));
        }
    }
    colors
}

#[allow(clippy::too_many_arguments)]
fn compare_scene_frames(
    scene: Scene,
    name: &str,
    min_colors: usize,
    inspect: fn(&Image),
    claim: ClaimFrame,
    best_path: &str,
    best: &Image,
    lesser_path: &str,
    lesser: &Image,
    paths: Option<(GeometryPath, GeometryPath)>,
) {
    let colors = inspect_scene_frame(
        scene,
        name,
        min_colors,
        inspect,
        claim,
        best,
        paths.map(|p| p.0),
    );
    inspect_scene_frame(
        scene,
        name,
        min_colors,
        inspect,
        claim,
        lesser,
        paths.map(|p| p.1),
    );

    // **Byte equality, except on the one scene that earns a budget.** This is one
    // adapter and one driver drawing one scene, so every differing pixel is a
    // difference the two submissions made, and the tolerance a *different*
    // rasteriser is allowed would hide exactly that. See [`path_lsb_channels`]
    // for why `Dunes` alone is not held to zero.
    let (budget, worst_allowed) = path_lsb_channels(scene);
    let (differing, worst, named) = channels_differing(best, lesser);
    let where_ = if named.is_empty() {
        "none".to_string()
    } else {
        named.join("; ")
    };
    eprintln!(
        "crcbl render e2e: {name} on {best_path:?} against {lesser_path:?} — {differing} \
         channel(s) differ, worst by {worst}, budget {budget} channel(s) at {worst_allowed} \
         level(s) ({colors} distinct colour(s)); the first are {where_}"
    );
    assert!(
        worst <= worst_allowed && differing <= budget,
        "{best_path:?} and {lesser_path:?} draw the {name} scene differently: {differing} \
         channel(s) differ, the worst by {worst} — this scene allows at most {budget} \
         channel(s) and only ever by {worst_allowed}, and this is a different picture. The \
         first are {where_}"
    );
}

/// How many channels the two geometry paths may disagree about on `scene`, and
/// even then only ever by one.
///
/// **Zero for every scene but the ones named below, and that is the point.** The
/// two paths are meant to draw the same picture, so a budget handed to every
/// scene would be slack nobody measured — the exact comparison is what has
/// caught a path drawing something else, and it keeps its teeth everywhere it
/// still holds. Verified rather than assumed: radv and wgpu answer zero on every
/// scene, and llvmpipe answers zero on every scene but the ones named below.
///
/// `Dunes` is the exception because its two arms **deliberately draw different
/// geometry** — see `crcbl-vk`'s
/// `the_two_geometry_paths_agree_about_how_fine_the_dunes_patch_is`: the uniform
/// cut is the per-cluster cut's floor, so the mesh arm draws finer clusters. Its
/// byte equality was therefore always the luckier kind, and `mesh.slang`'s move
/// from a Blinn lobe to a GGX one is what ran the luck out: a sharper highlight
/// turns a last-bit difference in a world position into a last-bit difference in
/// a pixel, where a broad one absorbed it. Measured at **one** channel, off by
/// one, out of the frame's 196608, on llvmpipe alone.
///
/// `PointShadow` is the second exception, and it arrived with the reflections
/// plan's (`docs/rendering.md`) march. That scene's caster carries the tinted
/// material row, whose roughness is the only one in the demo scene under
/// `ssr.slang`'s cutoff — so it is the one object in the suite whose pixels are
/// decided by a *march over the depth buffer* rather than by shading the
/// fragment the rasteriser handed over. **That makes the depth buffer's last
/// bits visible in the picture for the first time**: a ray whose origin differs
/// in the last place taps a neighbouring pixel at the crossing, which the design
/// says in as many words is the exposure a march has and a blurred term does not.
/// Measured at **one** channel, off by one, out of the frame's 196608, on
/// llvmpipe alone — radv and wgpu answer zero — and stable across repeated runs.
/// The blur that followed the march did not change it, which is the answer to
/// the obvious question: a sixteen-tap denominator makes a disagreement smaller
/// and does not make the tap the ray landed on the same one.
///
/// `Ssr` is the third, and it is the same exposure as `PointShadow` on the scene
/// built to have it: every pixel of the reflected band is decided by where a
/// march over the depth buffer crossed, so a world position differing in the
/// last place taps the neighbouring pixel at the crossing. It read zero until
/// 2026-08-27 and that was the luckier kind of equality, the way `Dunes`' was
/// before the GGX move — `mesh.slang` gaining the emissive add is what ran the
/// luck out, by moving nothing in the picture and enough in llvmpipe's codegen.
/// Measured at **two** channels, each off by one, out of the frame's 196608, and
/// on one llvmpipe alone: the Ubuntu runner's Mesa 25.2.8 / LLVM 20.1.2 build.
/// Arch's Mesa 26.2.1 / LLVM 22.1.8 answers zero at the same 256-bit vector
/// width, the Windows lavapipe job answers zero, and radv and wgpu answer zero.
///
/// `Probes` is the fourth, and it is the ambient occlusion pass that marches
/// rather than a reflection ray. `ssao.slang`'s horizon integral takes a **max**
/// over sixteen depth taps per pixel, so a depth differing in the last place can
/// flip which tap wins a horizon and move the angle by a step — the same
/// exposure the three above have, arriving through the term this scene is built
/// around: occlusion scales the ambient, and this scene's ambient is the probe
/// irradiance under test. It read zero until 2026-08-28 and the hemisphere it
/// replaced is what kept it there — a threshold count of eight samples rounds a
/// last-bit disagreement away where a max does not. Measured at **two**
/// channels, each off by one, out of the frame's 196608: the red channel of
/// `(137, 17)` and of `(138, 17)`, adjacent, `150` against `149`. On llvmpipe
/// alone — radv answers zero — and the same two channels on the Ubuntu runner's
/// Mesa 25.2.8 / LLVM 20.1.2 and on Arch's Mesa 26.2.1 / LLVM 22.1.8, which is
/// the first of these four to reproduce off the runner.
///
/// `Ao` is the fifth, and it is `Probes`' mechanism on the scene built around
/// that pass: the horizon integral's **max** over depth taps. It read zero
/// until 2026-08-30, when `ssao.slang` gained `STEP_OFFSETS` — a per-pixel
/// phase for the march, so that sixteen pixels of a tile tap sixteen distances
/// instead of one. Fifteen new tap distances per tile are fifteen more places
/// a last-bit depth disagreement can sit on the edge that decides which tap
/// wins a horizon. Measured at **one** channel, off by one, out of the frame's
/// 196608, on llvmpipe alone and reproducibly: radv answers zero, and forcing
/// every offset back to `1.0` — the old march — takes llvmpipe to zero too,
/// which is what says the offsets are the cause and not the two geometry paths.
///
/// `AlphaMask` is the sixth, and it is the first of them whose cause is above
/// the shading rather than inside it. It read zero until
/// `RenderEffects::DEFAULT_STACK` moved the resolve slot onto CMAA2, and the
/// mechanism is a **hypothesis** rather than a measurement: CMAA2 classifies an
/// edge by comparing lumas against a threshold, which is a discontinuous
/// decision where FXAA's blend was a smooth one, so a sub-level luma difference
/// between the two arms can flip one pixel's classification. What is measured is
/// the disagreement itself: one channel, off by one, out of the frame's 196608 —
/// the red of `(90, 130)`, `59` against `60` — on the Ubuntu runner's llvmpipe,
/// Mesa 25.2.8-0ubuntu0.24.04.2 / LLVM 20.1.2. Arch's Mesa 26.2.2 / LLVM 22.1.8
/// answers zero on the same comparison and radv answers zero, so nothing here
/// can test the mechanism: the difference does not exist on either driver this
/// workspace can run. **This is a guard that got weaker, and it is recorded as
/// one rather than absorbed:** what is gone is this scene's ability to catch a
/// one-level cross-path regression in the alpha-masked draw.
///
/// `DoubleSided` is the seventh, and its cause is above the shading too — the
/// tonemap operator, which makes it the only one of these that is not about a
/// pass at all. It read zero until `ForwardRenderer` started on the ACES fit.
/// Exposure-and-clamp has unit
/// slope on `0..=1`, so an HDR difference in the last place rounds to the same
/// eight-bit level; the fit's toe is steeper than one, so the same difference
/// can now land two levels apart in the encode. Measured at **one** channel, off
/// by one, out of the frame's 196608 — the red of `(93, 159)`, `83` against
/// `82` — reproducibly over three runs on Arch's lavapipe, and radv answers
/// zero. It is the frames' own difference that is unchanged; what changed is
/// whether the encode can still see it.
///
/// `StillPool` is the eighth, and the first whose sensitive pixel is chosen by a
/// cast from a float to a pixel index rather than by a comparison. The water
/// surface reprojects where its refracted ray lands and truncates that to the
/// pixel it reads the opaque frame from, so a last-place difference in the
/// geometry the two paths drew beneath it can move the read by one pixel — a
/// **hypothesis**, like `AlphaMask`'s, because the difference does not exist on
/// either driver this workspace can run. What is measured is one channel, off
/// by one, out of the frame's 196608 — the green of `(197, 65)`, `151` against
/// `150` — on the Ubuntu runner's llvmpipe, Mesa 25.2.8 / LLVM 20.1.2, where
/// Arch's Mesa 26.2.2 and radv both answer zero. **This is a guard that got
/// weaker, and it is recorded as one rather than absorbed:** what is gone is
/// this scene's ability to catch a one-level cross-path regression in the water
/// surface; the golden and the band relations beside it are unaffected.
///
/// All eight budgets are two orders of magnitude under anything a level that
/// failed to draw would produce — the failure this exists for moves whole
/// clusters, not one channel.
///
/// # The magnitude, and the one scene that needed more than a level
///
/// The second half of the bound used to be a flat `worst <= 1` for every scene:
/// a reflection that landed on the wrong surface moves a channel by far more
/// than one, so it fails whatever the count. That half is **still one level
/// everywhere but `Probes`**, and is returned per scene rather than written into
/// the assertion so that widening it stays a scene's decision with a measurement
/// attached, the way the counts above already are.
///
/// `Probes` is two, since the AO chain's bent normals landed on 2026-09-02. Its
/// entry above says a last-bit depth difference can flip which tap wins a
/// horizon; until then the flip could only move the occlusion **scalar**, which
/// scales the ambient and so moves a channel by a fraction of it. The bent
/// direction is downstream of the same max and the ambient is now sampled
/// *along* it, so a flipped tap turns the probe lookup by a step instead of
/// dimming it — a first-order change where the scalar's was second-order.
/// Measured at **9 channels, worst by 2**, out of the frame's 196608: identical
/// on the Ubuntu runner's Mesa 25.2.8 / LLVM 20.1.2 and on Arch's Mesa 26.2.1 /
/// LLVM 22.1.8, and radv answers zero as it does for every row above.
///
/// **The sensitive pixels moved rather than grew, which is worth stating
/// because the obvious guess is wrong.** The earlier pair above is at `(137,
/// 17)` and `(138, 17)`, and neither of those channels differs now. What
/// differs instead is a contiguous cluster along the top edge — `(131, 3)`
/// through `(139, 1)`, in blue and red — measured on Arch's Mesa 26.2.1; both
/// two-level channels are blue, `(132, 1)` reading 15 against 13 and `(132, 2)`
/// reading 55 against 53. Adjacent pixels in one neighbourhood is what a single
/// flipped tap looks like, and it is the evidence for the mechanism above; a
/// scatter across the frame would have been evidence against it.
///
/// **This is a guard that got weaker, and it is recorded as one rather than
/// absorbed.** Two levels out of 256 on nine channels is still three orders of
/// magnitude under a cluster that failed to draw, so the teeth this exists for
/// are intact; what is gone is the ability of *this* scene to catch a
/// one-to-two-level regression in the probe term.
const fn path_lsb_channels(scene: Scene) -> (usize, u8) {
    match scene {
        Scene::Dunes => (16, 1),
        Scene::PointShadow => (16, 1),
        Scene::Ssr => (16, 1),
        Scene::Probes => (16, 2),
        Scene::Ao => (16, 1),
        Scene::AlphaMask => (16, 1),
        Scene::DoubleSided => (16, 1),
        Scene::StillPool => (16, 1),
        _ => (0, 1),
    }
}

/// How many channels of `left` and `right` differ, by how much at worst, and
/// where the first [`DIFFERING_CHANNELS_NAMED`] of them are.
///
/// **The coordinates exist because a count is not a diagnosis.**
/// [`path_lsb_channels`] argues each of its budgets from a mechanism, and the
/// evidence for that argument is *which* channels moved — adjacent pixels of one
/// silhouette read as one tap flipping, while a scatter across the frame reads
/// as something else entirely. Two of those entries name their pixels because
/// somebody went and found them by hand; this returns them, so the next one does
/// not have to.
fn channels_differing(left: &Image, right: &Image) -> (usize, u8, Vec<String>) {
    let width = left.width() as usize;
    let mut count = 0usize;
    let mut worst = 0u8;
    let mut named = Vec::new();
    for (index, (one, other)) in left.pixels().iter().zip(right.pixels()).enumerate() {
        if one == other {
            continue;
        }
        count += 1;
        worst = worst.max(one.abs_diff(*other));
        if named.len() < DIFFERING_CHANNELS_NAMED {
            let pixel = index / 4;
            let channel = ["r", "g", "b", "a"][index % 4];
            let (x, y) = (pixel % width, pixel / width);
            named.push(format!("{channel} of ({x}, {y}) {one} against {other}"));
        }
    }
    (count, worst, named)
}

/// How many differing channels [`channels_differing`] names before it stops.
///
/// A bound rather than the whole list: a genuine break moves thousands, and a
/// failure message that prints thousands is one nobody reads. Every budget in
/// [`path_lsb_channels`] is under this, so a run inside its budget names all of
/// them and the ones this is written for are exactly the runs that fit.
const DIFFERING_CHANNELS_NAMED: usize = 24;

/// The world direction `sky.slang` shades pixel `(column, row)` along.
///
/// The shader's own unprojection, restated through `glam`: unproject two points
/// at different depths, take their difference, and rotate it into world space.
/// The **difference** rather than the near point normalised, for the reason
/// `sky.slang` gives — it is the direction under an orthographic projection
/// too — and `NDC_NEAR`/`NDC_MID` are that file's two depths.
fn atmosphere_ray(camera: &crcbl::render::Camera, column: u32, row: u32) -> [f32; 3] {
    let aspect = EXTENT.0 as f32 / EXTENT.1 as f32;
    let inv_proj = camera.projection.matrix(aspect).inverse();
    let inv_view = camera.view().inverse();
    // The centre of the pixel, then `sky.slang`'s own `uv` → NDC line.
    let u = (column as f32 + 0.5) / EXTENT.0 as f32;
    let v = (row as f32 + 0.5) / EXTENT.1 as f32;
    let ndc = glam::Vec2::new(u * 2.0 - 1.0, 1.0 - v * 2.0);
    let unproject = |depth: f32| {
        let point = inv_proj * glam::Vec4::new(ndc.x, ndc.y, depth, 1.0);
        point.truncate() / point.w
    };
    let along = unproject(0.5) - unproject(1.0);
    (inv_view * along.extend(0.0))
        .truncate()
        .normalize()
        .to_array()
}
