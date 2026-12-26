//! The shell↔HAL join, once, so a sample does not carry its own copy.
//!
//! # Why this is here
//!
//! `apps/sandbox/src/gpu.rs` and `apps/breakout/src/gpu.rs` were the same file
//! twice: `open()` was 87% identical and the
//! `frame`/`record_and_submit`/`retire_to`/`resize`/`reconfigure`/`destroy`
//! block ran ~90% the same over roughly 170 lines each, with `SwapchainConfig`,
//! `FrameOutcome`, a `GpuError` enum and all four of its `From` impls duplicated
//! verbatim. Their `app.rs` files were 69% identical, down to `Clock`,
//! `Pending`, `wait_for_configure`, `CONFIGURE_TIMEOUT`, `WINDOWED_IDLE`,
//! `HEADLESS_FRAME_STEP` and `frame_budget()`.
//!
//! Only one of the two copies carried the ninety lines of design rationale that
//! explain *why* the join is shaped this way, so the pair could only ever drift
//! — and the sandbox's own module docs already said where this belongs:
//!
//! > The right home is an engine-setup helper in the `crcbl` umbrella, which is
//! > where both seams already meet.
//!
//! This is that helper. `crcbl/Cargo.toml` sanctions it: "it must never grow
//! logic of its own beyond engine-setup helpers".
//!
//! # What it is not
//!
//! It is **not** `crcbl::run(game)`. The crate docs' "no engine loop" rule
//! stands: the outer loop stays in the app, because on wasm that outer loop is
//! `requestAnimationFrame`, which calls the engine and cannot be called by it.
//! What is shared here is the *plumbing between two frames* — acquire, submit,
//! present, retire, reconfigure — and the event/clock bookkeeping around it.
//! Every app still writes its own `frame()`, its own render graph and its own
//! `tick`.
//!
//! # There are no barriers in this file
//!
//! There used to be two, hand-written, around the render pass:
//!
//! ```text
//! barrier Undefined → ColorAttachment
//! render pass: clear + triangle
//! barrier ColorAttachment → Present
//! ```
//!
//! Stage 2 §2.4 says "**no manual barriers outside the
//! graph, ever**", and both are gone. What replaced them is a *declaration* —
//! the swapchain image is imported into the graph saying "it arrives
//! [`Undefined`](crcbl_hal::ResourceState::Undefined) and must leave
//! [`Present`](crcbl_hal::ResourceState::Present)" — and the graph computes the
//! rest. [`ForwardRenderer::present_target`](crcbl_render::ForwardRenderer::present_target)
//! is the helper that writes that declaration.
//!
//! The frame is:
//!
//! ```text
//! acquire → build the graph → compile → execute (barriers computed)
//!         → submit(wait acquire, signal present + timeline)
//!         → present(wait present) → retire the command buffer
//! ```
//!
//! # The device and the swapchain are `crcbl-app`'s
//!
//! [`GpuContext`] wraps a [`Presenter`], which holds the backend walk, the
//! adapter pin, the surface, the device, the swapchain, the frame ring and the
//! pacing, so a program that draws only a UI opens one without this crate.
//! What the context adds is the engine's: the player's `[engine.video]`
//! settings and the renderer's effect request, read while it opens, and
//! `--screenshot`, which rides in the presenter's submit through
//! [`Presenter::submit_and_present_with`].
//!
//! # Frames in flight, not `wait_idle`
//!
//! [`Device::destroy_command_buffer`] may not be called until the submission
//! that used it has completed, and the seam offers exactly two ways to know
//! that: a timeline semaphore, or [`Device::wait_idle`] — which the seam itself
//! documents as "a shutdown and test primitive" that "destroys pipelining". So
//! the [`Presenter`] keeps a ring keyed on a timeline semaphore value, and
//! falls back to `wait_idle` only on a device that has no timeline semaphores.
//!
//! # What the join revealed
//!
//! P0.7 was the first time anything drove both seams at once, and neither seam
//! was frozen at P0 (`docs/backends.md` records when each froze). The
//! findings are kept here because this is where they were found.
//!
//! 1. **Two sources of truth for the swapchain extent, with no stated
//!    precedence** — *fixed in the seam.*
//!    [`WindowState::size`](crcbl_shell::WindowState::size) is one;
//!    [`SurfaceCaps::current_extent`](crcbl_hal::SurfaceCaps::current_extent)
//!    is the other, and on Vulkan it is a real size on X11 and deliberately
//!    `0xFFFFFFFF` ("you choose") on Wayland. `crcbl-hal`'s
//!    [`swapchain`](crcbl_hal::swapchain) module states the rule as four
//!    numbered backend obligations, and [`Presenter::request_open`] is the reference
//!    implementation of the caller's half.
//! 2. **[`SurfaceTarget::Offscreen`](crcbl_core::SurfaceTarget) embedded a size,
//!    so a headless target went stale on resize** — *fixed by deleting the
//!    size.* [`Presenter::resize`] therefore reconfigures the swapchain and
//!    nothing else, on every backend.
//! 3. **`unsafe` at the join is unavoidable.**
//!    [`Instance::create_surface`](crcbl_hal::Instance::create_surface) is
//!    `unsafe` because it dereferences platform handles, and the safety
//!    obligation ("these outlive the surface") is one only the code holding
//!    *both* the shell and the device can discharge. That code is now in
//!    [`Presenter`], once, instead of in each app.
//! 4. **Teardown order is stated in three places and enforced in none.** The
//!    swapchain must die before the surface, the surface before the window, and
//!    the device may outlive its instance. [`Presenter::destroy`] does it by
//!    hand; at P1.1 a real driver with validation on agreed.
//! 5. **The swapchain's configured extent was unobservable** — *fixed in the
//!    seam*, [`AcquiredFrame::extent`].
//! 6. **A render pass needed a view the seam would not give it** — *fixed in
//!    the seam*, [`AcquiredFrame::view`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use crcbl_app::present::{PendingPresenter, PresentError, Presenter, PresenterDesc, Transparency};
use crcbl_core::time::{ManualTime, MonotonicTime, TimeSource};
use crcbl_hal::Device;
#[cfg(doc)]
use crcbl_hal::PresentMode;
use crcbl_hal::{
    AcquiredFrame, BindingModel, CommandBufferHandle, Features, Format, GeometryPath, HalError,
    LightingPath, QueueHandle, SurfaceError, SwapchainHandle,
};
use crcbl_render::{EffectRequest, RenderEffects};
use crcbl_shell::{
    CloseReply, CursorIcon, DisplayMode, PhysicalSize, PointerMode, Shell, ShellError, ShellEvent,
    WindowId,
};
use crcbl_store::StorageSource;
use crcbl_store::settings::{LaunchLayers, SETTINGS_FILE, SettingsStack, StorageSettingsFile};

use crate::settings::VideoSettings;

#[cfg(doc)]
use crate::adapter::ADAPTER_ENV_VAR;
use crate::adapter::{AdapterPick, PowerPreference};
use crate::backend::GpuBackend;

pub mod confirm;
pub mod console_button;
pub mod menu;
mod pad_claims;
pub mod pads;
pub mod page;
pub mod pause;
#[cfg(all(
    feature = "steam",
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "windows", target_os = "macos")
))]
pub mod steam;

pub use console_button::ConsoleButton;
pub use menu::{PAUSE_TITLE, menu_actions, pause_items, pause_menu, pause_only};
pub use pads::PadSource;
pub use page::PageBundle;
pub use pause::PauseControl;
#[cfg(all(
    feature = "steam",
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "windows", target_os = "macos")
))]
pub use steam::SteamSource;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// A fixed advisory idle for [`Shell::wait_events`], kept for games that
/// already pass it.
///
/// No loop in this workspace uses it: [`Loop`] and the hand-written loops idle
/// only until the frame limiter's next deadline — see [`Clock::idle`] —
/// because a fixed idle is paid in full on every frame of a game that is
/// rendering. A new loop should do the same.
pub const WINDOWED_IDLE: Duration = Duration::from_millis(4);

/// The simulated step a headless frame advances by: a 60 Hz wall clock.
pub const HEADLESS_FRAME_STEP: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// The largest step a driven clock will accept for one frame.
///
/// A tab that was backgrounded for a minute reports a one-minute
/// `requestAnimationFrame` delta on the frame it comes back. Handing that to a
/// fixed-timestep accumulator asks for thousands of ticks in one frame, which is
/// a freeze the user reads as a crash. Four frames' worth of catch-up is the
/// budget; anything beyond it is time the simulation simply did not experience.
///
/// The engine's rather than each game's: the browser behaviour it defends
/// against is the shell's, and a sample that picked a different number would be
/// deciding how the *platform* behaves.
pub const MAX_FRAME_STEP: Duration = Duration::from_millis(64);

/// How many consecutive frames may fail to present before a loop gives up.
///
/// A frame budget counts *presented* frames, so a swapchain that is permanently
/// suboptimal — or permanently out of date — would reconfigure forever and
/// never reach the budget, and `--frames N` would never terminate. Four seconds
/// of 60 Hz reconfiguring is far past "a resize storm" and squarely in "this
/// surface will never present".
pub const MAX_CONSECUTIVE_RECONFIGURES: u32 = 240;

/// How many frames may be in flight before the loop waits for the oldest.
///
/// Two is the classic double-buffered default: one frame being recorded while
/// one is executing. It is `crcbl-render`'s constant because the uniform ring
/// has to be the same depth — one buffer per frame in flight, or a spinning
/// camera is a read-after-write hazard across submissions.
pub const FRAMES_IN_FLIGHT: usize = crcbl_render::forward::FRAMES_IN_FLIGHT;

// The presenter's ring is the depth `GpuContext` passes it, and its default
// is a constant of its own: `crcbl-app` cannot name the renderer's. Held equal
// here, where both are in scope, so a change to either is a build failure
// rather than a renderer whose uniform ring and frame ring disagree.
const _: () = assert!(crcbl_app::present::FRAMES_IN_FLIGHT == FRAMES_IN_FLIGHT);

pub use crcbl_app::present::{FrameOutcome, PRESENT_WAIT_TIMEOUT, Pacing};

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// What can go wrong between the window and the device.
#[derive(Debug)]
pub enum GpuError {
    /// No GPU backend could be opened at all.
    NoBackend(crate::backend::GpuError),
    /// The backend has no adapter, no graphics queue, or no usable format.
    Unusable(&'static str),
    /// [`ADAPTER_ENV_VAR`] named no adapter here, or named one that cannot
    /// present to this window.
    ///
    /// Never a fallback, for the reason [`crate::adapter`] gives: a run on an
    /// adapter nobody asked for is a green result about the wrong device.
    AdapterPin(crate::adapter::PinMiss),
    /// A HAL call failed.
    Hal(HalError),
    /// A surface or swapchain call failed.
    Surface(SurfaceError),
    /// The render graph refused the frame.
    Graph(crcbl_render::GraphError),
    /// A `--screenshot` frame could not be read back or written.
    ///
    /// Its own variant rather than a `Hal`, because most of what can go wrong
    /// here is not the device's: a directory that does not exist, a readback
    /// that never landed, an extent whose bytes do not fit a `usize`. A run
    /// asked for a file and did not get one, and that has to stop the run —
    /// see `GpuContext::set_screenshot`, named rather than linked because it is
    /// `cfg(not(target_arch = "wasm32"))` and does not exist in a browser
    /// build.
    Screenshot(String),
}

impl GpuError {
    /// A sample's own pools refusing the content it was built around.
    ///
    /// `subject` names what did not fit — "shard's zone", "towers' field" — and
    /// `error` is what the pool said, which carries the capacity and the number
    /// asked for. Every 3D sample was assembling that sentence by hand after
    /// its `place()` call, so the next one would have had to guess the wording.
    ///
    /// A constructor rather than a `From` impl, for two reasons. The subject is
    /// half the message and no `From` can carry it: "the instance pool is full"
    /// on its own does not say which sample's content overflowed, and this
    /// error is only ever read out of a run that failed to start. And the
    /// callers do not share an error type — `apps/puppet` hands over its own
    /// `PlaceError`, which folds the vertex pool's refusal in beside the
    /// instance pool's — so the argument is anything that can say what went
    /// wrong.
    ///
    /// [`HalError::InvalidDescriptor`] because that is what it is: the pool
    /// capacities are a descriptor the sample wrote, and the device never saw
    /// the frame.
    #[must_use]
    pub fn pools(subject: &str, error: &impl std::fmt::Display) -> Self {
        Self::Hal(HalError::InvalidDescriptor(format!(
            "{subject} does not fit its own pools: {error}"
        )))
    }
}

impl std::fmt::Display for GpuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoBackend(error) => write!(
                f,
                "{error}\n\
                 hint: `--backend null` runs the same loop against the recording \
                 no-op backend, which needs no driver."
            ),
            Self::Unusable(what) => write!(f, "the backend is unusable: {what}"),
            Self::AdapterPin(error) => write!(f, "{error}"),
            Self::Hal(error) => write!(f, "{error}"),
            Self::Surface(error) => write!(f, "{error}"),
            Self::Graph(error) => write!(f, "render graph: {error}"),
            Self::Screenshot(what) => write!(f, "screenshot: {what}"),
        }
    }
}

impl std::error::Error for GpuError {}

impl From<crate::backend::GpuError> for GpuError {
    fn from(error: crate::backend::GpuError) -> Self {
        Self::NoBackend(error)
    }
}

impl From<HalError> for GpuError {
    fn from(error: HalError) -> Self {
        Self::Hal(error)
    }
}

impl From<crate::adapter::PinMiss> for GpuError {
    fn from(error: crate::adapter::PinMiss) -> Self {
        Self::AdapterPin(error)
    }
}

impl From<SurfaceError> for GpuError {
    fn from(error: SurfaceError) -> Self {
        Self::Surface(error)
    }
}

impl From<crcbl_render::GraphError> for GpuError {
    fn from(error: crcbl_render::GraphError) -> Self {
        Self::Graph(error)
    }
}

impl From<PresentError> for GpuError {
    /// Each of the presenter's refusals onto the variant of the same name, so
    /// a game matching on a [`GpuError`] sees what it saw before the device
    /// and swapchain moved into [`Presenter`].
    fn from(error: PresentError) -> Self {
        match error {
            PresentError::NoBackend(error) => Self::NoBackend(error),
            PresentError::Unusable(what) => Self::Unusable(what),
            PresentError::AdapterPin(error) => Self::AdapterPin(error),
            PresentError::Hal(error) => Self::Hal(error),
            PresentError::Surface(error) => Self::Surface(error),
        }
    }
}

/// Anything that can stop a loop, plus whatever the game itself refuses.
///
/// Every sample had its own copy of this enum with the same five loop variants
/// and the same `Display` arms, differing only in the name and in one variant
/// carrying that game's error type. That is duplicated *knowledge*, not
/// duplicated shape: "the swapchain never presented" reads the same however the
/// game above it is spelled, and five copies is five places for the hint text
/// to drift.
///
/// `G` is the game's own error. A game that cannot fail on its own leaves it at
/// the default [`Infallible`](core::convert::Infallible), which makes
/// [`Self::Game`] uninhabited and costs the enum nothing.
///
/// # Why there is no `From<G>`
///
/// The three engine error types convert with `?`, so the bring-up path reads as
/// it did. A blanket `impl<G> From<G> for LoopError<G>` cannot join them —
/// `G` may itself be [`ShellError`], so the compiler rejects the overlap — and
/// dropping the concrete impls to buy it would cost every `?` in the loop to
/// save one at the game's constructor. Game errors are wrapped by name:
/// `.map_err(LoopError::Game)`.
#[derive(Debug)]
pub enum LoopError<G = core::convert::Infallible> {
    /// No shell backend could be opened: nothing is listening, or this platform
    /// has none yet.
    NoWindowSystem(ShellError),
    /// The window system refused something.
    Shell(ShellError),
    /// The window was never configured, so there was never a size to create a
    /// swapchain at.
    Configure(ConfigureError),
    /// The swapchain reconfigured over and over and never presented a frame.
    /// See [`MAX_CONSECUTIVE_RECONFIGURES`].
    NeverPresented,
    /// The GPU seam failed.
    Gpu(GpuError),
    /// The game refused to start or to step.
    Game(G),
}

impl<G: std::fmt::Display> std::fmt::Display for LoopError<G> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoWindowSystem(error) => write!(
                f,
                "no window system: {error}\n\
                 hint: either nothing is listening (no compositor, no DISPLAY), \
                 or this platform has no shell backend yet. `--headless` runs \
                 the same loop with no window and works everywhere."
            ),
            Self::Shell(error) => write!(f, "shell error: {error}"),
            Self::Configure(error) => write!(f, "{error}"),
            Self::NeverPresented => write!(
                f,
                "the swapchain reconfigured {MAX_CONSECUTIVE_RECONFIGURES} times \
                 in a row without presenting a frame"
            ),
            Self::Gpu(error) => write!(f, "gpu error: {error}"),
            Self::Game(error) => write!(f, "game error: {error}"),
        }
    }
}

impl<G: std::error::Error> std::error::Error for LoopError<G> {}

impl<G> From<ShellError> for LoopError<G> {
    fn from(error: ShellError) -> Self {
        Self::Shell(error)
    }
}

impl<G> From<ConfigureError> for LoopError<G> {
    fn from(error: ConfigureError) -> Self {
        Self::Configure(error)
    }
}

impl<G> From<GpuError> for LoopError<G> {
    fn from(error: GpuError) -> Self {
        Self::Gpu(error)
    }
}

// ---------------------------------------------------------------------------
// GpuContext
// ---------------------------------------------------------------------------

/// The half of [`GpuContextDesc`] that comes from the command line rather than
/// from the game.
///
/// A game's own `desc` fills in its label and the features its passes need,
/// which are properties of the *game*; which backend to open and how to pace
/// are properties of the **run**, and they arrive together, from the same place,
/// through every bring-up path a sample has. Carried as one value so that the
/// next run-level knob is a field here rather than a fifth parameter threaded
/// through five `Gpu::open`s, five `request_open`s and five
/// [`PolledGpu::request`]s — which is what a second one would have cost.
///
/// [`Common::gpu`](crate::args::Common::gpu) is where a sample gets one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuOptions {
    /// Which backend to open, or `None` to let `crcbl::backend`'s table choose.
    pub backend: Option<GpuBackend>,
    /// How presented frames should be paced against the display.
    pub pacing: Pacing,
    /// Whether the run is headless, which decides where its `[engine.video]`
    /// settings come from: see [`SettingsSource::for_run`].
    pub headless: bool,
}

/// A frame the run has been asked to write out as a PNG — `--screenshot`'s
/// half inside the GPU.
///
/// Armed with [`GpuContext::set_screenshot`] and spent exactly once: the frame
/// whose present is the [`frame`](Self::frame)-th is copied out of the
/// swapchain image it was just drawn into, and the request is cleared.
///
/// **Native only, because it writes a file.** A browser build has no argv to
/// carry the flag and no path to write to, and `crcbl-golden` — the PNG encoder
/// behind it — is not linked there at all.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotRequest {
    /// Where the PNG goes. Its directory has to exist; nothing here creates one.
    pub path: std::path::PathBuf,
    /// Which presented frame to write, counted from 1.
    ///
    /// The *last* frame of a bounded run is what
    /// [`Common::screenshot_request`](crate::args::Common::screenshot_request)
    /// asks for, which is why this is a frame number rather than a "capture the
    /// next one" flag: a run has to reach the state the picture is of before
    /// the picture means anything.
    pub frame: u64,
}

/// One `--screenshot` copy recorded and submitted, waiting for its bytes.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct PendingScreenshot {
    commands: CommandBufferHandle,
    staging: crcbl_hal::BufferHandle,
    layout: crate::screenshot::ReadbackLayout,
    extent: (u32, u32),
}

/// Where a run's `[engine.video]` settings are read from.
///
/// The [`GpuContextDesc::settings`] field, and the thing that makes
/// topic 39's player layer real: a context reads the
/// player's quality settings while it is opening, and
/// [`GpuContext::effect_request`] hands them to whatever renderer is built on
/// it. **Nothing here is fallible** — see [`SettingsSource::Platform`].
#[derive(Clone, Copy, Debug, Default)]
pub enum SettingsSource<'a> {
    /// The player's own settings file, where this platform keeps it — the
    /// directory [`GpuContextDesc::label`] names, natively.
    ///
    /// The default, so a game gets its player's video settings without asking
    /// for them. A player who has never opened a settings screen has no file,
    /// and a file that a text editor broke is not readable: both are an empty
    /// settings stack, every key absent, and every effect left standing. See
    /// [`SettingsStack::platform`], which is what this arm calls.
    #[default]
    Platform,
    /// A source the caller supplies — a browser store, a dedicated server's
    /// configuration directory, a test's own storage.
    Source(&'a dyn StorageSource),
    /// No settings at all: every effect this run draws is the camera stack's
    /// and the device's business.
    ///
    /// What a run that must not depend on whoever's home directory it is
    /// executing in asks for — a golden-image comparison, a benchmark, a
    /// determinism harness. [`Platform`](Self::Platform) is the right answer
    /// for anything with a player in front of it.
    None,
}

/// What [`GpuContext::open`] should ask the device for.
#[derive(Clone, Copy, Debug)]
pub struct GpuContextDesc<'a> {
    /// The game's name: the debug label for the device and the swapchain, and
    /// — under [`SettingsSource::Platform`] — the directory its settings file
    /// is read from.
    ///
    /// One field for both because they are one fact, and every sample already
    /// passes its own name here. It is the same spelling the samples give
    /// [`crcbl_store::record::Backing::platform`]: a bare lowercase name, which
    /// is what becomes `~/.config/<label>/` on Linux.
    pub label: &'a str,
    /// Which backend to open, or `None` to let `crcbl::backend`'s own table
    /// choose.
    pub backend: Option<GpuBackend>,
    /// Features the device must have. A device without them is an error.
    pub required_features: Features,
    /// Features to enable if present. Absent ones are simply not enabled — ask
    /// the returned [`GpuContext::device`] what it got.
    pub optional_features: Features,
    /// How presented frames are paced against the display.
    ///
    /// The swapchain's present mode comes from this. A game that wants to
    /// change it after start-up calls [`GpuContext::set_pacing`], which rebuilds
    /// the swapchain: the mode is a swapchain property and cannot be edited in
    /// place.
    pub pacing: Pacing,
    /// Where this run's `[engine.video]` quality settings come from.
    ///
    /// Read once, while the context opens; [`GpuContext::effect_request`] is
    /// the answer. Defaults to [`SettingsSource::Platform`], which is what
    /// makes the layer free for every sample and every `crcbl new` scaffold —
    /// none of them names this field.
    pub settings: SettingsSource<'a>,
    /// Which kind of adapter to rank first when nothing names one;
    /// [`PowerPreference::HighPerformance`] by default, because a program on
    /// this crate is a game. [`crate::adapter::rank`] says how the display the
    /// window is on can overrule it.
    pub power_preference: PowerPreference,
    /// The adapter the game names itself, or `None` to rank them.
    /// [`ADAPTER_ENV_VAR`] wins over it.
    pub adapter_pick: Option<AdapterPick<'a>>,
    /// The GPU an earlier run saved from [`GpuContext::gpu_choice`], to open on
    /// again; see [`crate::gpu_choice`]. `None` by default.
    pub gpu_choice: Option<&'a crate::gpu_choice::GpuChoice>,
}

impl Default for GpuContextDesc<'_> {
    fn default() -> Self {
        Self {
            label: "crcbl",
            backend: None,
            // Nothing here needs a feature, and demanding `GPU_DRIVEN` would
            // refuse to run on the lesser devices topic 39
            // requires the engine to degrade onto. Ask for everything optionally
            // and branch on what came back. `TIMESTAMP_QUERY` is deliberately
            // not part of `GPU_DRIVEN` — topic 10's browsers may lack it — so
            // the per-pass timers have to be asked for by name.
            required_features: Features::empty(),
            // `PRESENT_FEEDBACK` is asked for here because `acquire` already
            // calls `wait_until_presented` every frame: a device that has the
            // capability and was never asked for it answers that call
            // immediately forever, and the closed loop is dead code nothing can
            // reach. `PRESENT_TIMING` is the same argument for the same reason:
            // `submit_and_present` calls `display_timing` every frame, and
            // unasked-for it answers `Unknown` forever, so the engine would
            // report every panel as unreadable and never negotiate the
            // extension chain that could have told it otherwise. Optional like
            // the rest — neither is in `GPU_DRIVEN`, and a device without them just
            // keeps the open-loop frame limiter and the `Unknown` cadence.
            // `MESH_SHADER` is named beside the bundle rather than inside it.
            // Topic 03 §3.5 makes it the primary
            // geometry path, so a capable device has to be *asked* — but it is a
            // selector axis of its own and `GPU_DRIVEN` is the data-layout one,
            // and a device that folded them together would refuse mesh-less
            // hardware over a flag it does not need. Optional, so a device
            // without it degrades to an indirect tail and draws the same frame:
            // `crcbl/tests/render_e2e.rs` compares the two paths per scene, and
            // `crcbl-vk`'s `every_geometry_path_draws_the_same_frame` compares
            // all three.
            optional_features: Features::GPU_DRIVEN
                | Features::MESH_SHADER
                | Features::TIMESTAMP_QUERY
                // What `PassTimers` counts each pass's work with when
                // `CRCBL_PASS_STATISTICS=1` asks; a device without it times
                // passes and counts nothing.
                | Features::PIPELINE_STATISTICS_QUERY
                // What a profiler capture reads to put its GPU passes on the
                // CPU's timeline; a device without it keeps them apart.
                | Features::GPU_CLOCK
                | Features::DEBUG_MARKERS
                | Features::PRESENT_FEEDBACK
                | Features::PRESENT_TIMING
                // What `ForwardRenderer::anisotropy_for` reads: a device opened
                // without it samples the page isotropically on hardware that
                // could do better, and the frame says nothing about the omission.
                | Features::SAMPLER_ANISOTROPY
                // What lets the renderer's indirect tails draw a range of buckets
                // per call rather than a bind and a call per bucket — Vulkan
                // only, and a device without it draws the same frame.
                | Features::DRAW_INDEX,
            pacing: Pacing::default(),
            settings: SettingsSource::default(),
            power_preference: PowerPreference::HighPerformance,
            adapter_pick: None,
            gpu_choice: None,
        }
    }
}

impl SettingsSource<'_> {
    /// The source a run that may be headless should read.
    ///
    /// [`Self::None`] when it is and [`Self::Platform`] when it is not, because
    /// a headless run is a golden run or a test and neither may take its
    /// settings from whichever home directory it happens to execute in — the
    /// same rule the video layer states at [`Self::None`] itself.
    ///
    /// Here rather than spelled out at each caller because it is one rule with
    /// four of them, and the copy that forgets it is the one nobody notices:
    /// its run passes, on that machine, until the machine changes.
    #[must_use]
    pub const fn for_run(headless: bool) -> Self {
        if headless { Self::None } else { Self::Platform }
    }

    /// The stack this source resolves to, or `None` when there is nothing to
    /// read.
    ///
    /// Every reader below starts here, so where a settings file comes from is
    /// decided in one place rather than once per group of keys.
    ///
    /// **Public because a settings screen needs the stack itself**, not one of
    /// the readers' answers: it edits keys with `crate::settings`' writers and
    /// hands the same stack back to [`save`](Self::save). The readers stay
    /// convenience over this — a start-up wants the section, not the file.
    ///
    /// The stack is the source's file between the process's
    /// [`installed`](crate::settings::launch::installed) launch layers — the
    /// game's defaults and the command line's `--set` — which is what makes
    /// those two reach every reader of a run without being handed to each.
    #[must_use]
    pub fn open(self, app_name: &str) -> Option<SettingsStack> {
        self.open_with(app_name, &crate::settings::launch::installed())
    }

    /// [`open`](Self::open), layered with `launch` rather than the process's.
    ///
    /// **[`Self::None`] reads no file, and still has a stack when `launch` has
    /// a layer.** The arm keeps a run off whichever home directory it executes
    /// in; a game's compiled-in defaults and the flags it was started with are
    /// not that directory, and a `--headless --set` run is exactly the run that
    /// has no other way to change a key. With nothing in `launch` it answers
    /// `None`, as it always has, so a golden run that passes no `--set` reads
    /// what it always read.
    #[must_use]
    pub fn open_with(self, app_name: &str, launch: &LaunchLayers) -> Option<SettingsStack> {
        match self {
            Self::Platform => Some(SettingsStack::platform_with(app_name, launch)),
            Self::Source(storage) => Some(SettingsStack::from_storage_with(storage, launch)),
            Self::None if launch.is_empty() => None,
            Self::None => Some(SettingsStack::layered(launch, StorageSettingsFile::empty())),
        }
    }

    /// The stack this source resolves to, writable even where it read nothing.
    ///
    /// [`open`](Self::open)'s answer for the two arms that have a file, and a
    /// stack over [`crcbl_store::MemoryStorage`] for [`Self::None`] — **not**
    /// a default [`SettingsStack`], and the difference is not cosmetic:
    /// [`SettingsStack::set`](crcbl_store::settings::SettingsStack::set)
    /// refuses a stack with no user layer, so a bare default would make every
    /// settings key read-only on exactly the runs a developer types into a
    /// console and exactly the runs a test drives a settings screen through.
    /// The layer is writable and reaches no disk, which is what [`Self::None`]
    /// asks for; whether there is anywhere to **save** is a separate question,
    /// and [`save`](Self::save) is the one that answers it.
    #[must_use]
    pub fn open_editable(self, app_name: &str) -> SettingsStack {
        self.open_editable_with(app_name, &crate::settings::launch::installed())
    }

    /// [`open_editable`](Self::open_editable), layered with `launch` rather
    /// than the process's — see [`open_with`](Self::open_with).
    #[must_use]
    pub fn open_editable_with(self, app_name: &str, launch: &LaunchLayers) -> SettingsStack {
        self.open_with(app_name, launch)
            .unwrap_or_else(|| SettingsStack::from_storage(&crcbl_store::MemoryStorage::new()))
    }

    /// Write `stack`'s user layer back to wherever [`open`](Self::open) read
    /// it.
    ///
    /// [`Self::None`] writes nothing and says so — the arm exists so that a
    /// golden run does not touch whichever home directory it executes in, and
    /// silently persisting on its behalf would be the same defect as reading.
    /// The bool is which happened, so a caller can tell "saved" from "there was
    /// nowhere to save to" without inspecting the source it passed in.
    ///
    /// # Errors
    ///
    /// The backend's, and — for [`Self::Platform`] — a machine that names no
    /// settings directory, on
    /// [`SettingsStack::save_platform`](crcbl_store::settings::SettingsStack::save_platform)'s
    /// terms: a player who pressed Save has to be told it did not happen.
    pub fn save(
        self,
        app_name: &str,
        stack: &SettingsStack,
    ) -> Result<bool, crcbl_store::StorageError> {
        match self {
            Self::Platform => stack.save_platform(app_name).map(|()| true),
            Self::Source(storage) => stack
                .save(storage, std::path::Path::new(SETTINGS_FILE))
                .map(|()| true),
            Self::None => Ok(false),
        }
    }

    /// The whole `[engine.video]` section, read now.
    ///
    /// [`VideoSettings::unrestricted`] whenever there is nothing to read — no
    /// source, no file, no settings directory — because this layer may only
    /// clamp downward, so "the player has said nothing" and "the player allows
    /// everything at full size" are the same answer. `crate::settings` is where
    /// the keys live.
    ///
    /// One read for the whole section rather than one per key: the file is
    /// opened once, and a caller that wants the effects wants the render scale
    /// in the same breath.
    fn video(self, app_name: &str) -> VideoSettings {
        let video = self
            .open(app_name)
            .as_ref()
            .map_or_else(VideoSettings::unrestricted, crate::settings::video);
        crate::settings::apply_process_video(&video);
        video
    }

    /// The pacing a context opens on: `asked`, unless it is [`Pacing::Auto`]
    /// and the player's `[engine.video] present_mode` names one.
    ///
    /// **Only `Auto` is replaced**, for the rule [`Pacing`] already states: a
    /// caller that names a pacing — a `--pacing vsync` on the command line —
    /// meant it, and the player's file refines "follow the display" the way the
    /// display's own answer does. `--pacing auto` and no flag are the same
    /// request, so both take the file's.
    fn pacing(self, app_name: &str, asked: Pacing) -> Pacing {
        if asked != Pacing::Auto {
            return asked;
        }
        self.open(app_name)
            .as_ref()
            .and_then(crate::settings::present_mode)
            .unwrap_or(asked)
    }

    /// The bus gains the player has set, read now.
    ///
    /// Unity for every bus whenever there is nothing to read, on the video
    /// reader's terms and for the mirror of its reason: an audio key **is** the
    /// gain, so
    /// "the player has said nothing" and "the player wants it at full" are the
    /// same answer.
    ///
    /// **Public where the video reader is not**, and the asymmetry is the state
    /// of the engine rather than a choice about the API: a
    /// [`GpuContext`] owns the renderer and reads the video layer without being
    /// asked, and nothing here owns a mixer. A game builds its own, so a game is
    /// what has to hand these to it — see
    /// [`Mixer::set_bus_gain`](crcbl_audio::mixer::Mixer::set_bus_gain).
    #[must_use]
    pub fn audio_gains(
        self,
        app_name: &str,
    ) -> [(crcbl_audio::mixer::Bus, f32); crcbl_audio::mixer::Bus::ALL.len()] {
        self.open(app_name).as_ref().map_or_else(
            || crcbl_audio::mixer::Bus::ALL.map(|bus| (bus, 1.0)),
            crate::settings::audio_gains,
        )
    }

    /// Hand [`Self::audio_gains`] to `mixer`, bus by bus.
    ///
    /// The whole of what a game does with them, and it was a loop in four
    /// samples before it was this: `apps/asteroids`, `apps/breakout`,
    /// `apps/flappy` and `apps/horde` each own a mixer and each read the same
    /// six keys into it.
    ///
    /// **Call it before the first cue.** A voice started against the default
    /// gains is computed once and keeps them, so it would be the one sound in
    /// the run the player's settings did not reach.
    pub fn apply_audio_gains(self, app_name: &str, mixer: &crcbl_audio::mixer::Mixer) {
        for (bus, gain) in self.audio_gains(app_name) {
            mixer.set_bus_gain(bus, gain);
        }
    }
}

impl From<GpuOptions> for GpuContextDesc<'_> {
    /// The defaults, with the run's own fields filled in.
    ///
    /// Written for `..GpuContextDesc::from(gpu)` at the end of a game's struct
    /// literal: the label and the feature set above it are the game's, and
    /// everything the command line had a say in comes from here — including
    /// whether the player's settings file is read at all, which a headless run
    /// must not do.
    fn from(gpu: GpuOptions) -> Self {
        Self {
            backend: gpu.backend,
            pacing: gpu.pacing,
            settings: SettingsSource::for_run(gpu.headless),
            ..Self::default()
        }
    }
}

/// Geometry execution requests and binding capability ceilings for a run.
///
/// Callers pass explicit geometry to `ForwardRenderer::with_scene_on_path`;
/// unsupported paths fail construction. With no request, use the device's
/// preferred geometry path. Binding only limits negotiated capabilities and
/// does not select a binding implementation in the forward renderer.
///
/// `docs/samples.md` rule 12's "a flag forces a lesser one" is what asks
/// for this, and the flags themselves are [`crate::args::geometry_from_name`]
/// and [`crate::args::binding_from_name`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ForcedPaths {
    /// The exact geometry path, or `None` for the device performance preference.
    pub geometry: Option<GeometryPath>,
    /// The binding capability ceiling; not a renderer implementation request.
    pub binding: Option<BindingModel>,
}

impl ForcedPaths {
    /// Optional feature ceiling for backends that negotiate device features.
    ///
    /// This does not enforce geometry selection: callers must also pass the
    /// exact geometry request to the renderer, including on native backends.
    ///
    /// Starts from [`GpuContextDesc::default`]'s optional set — the one every
    /// sample opens with — and removes the flags whose presence would select
    /// something better than the forced value.
    ///
    /// **Subtraction rather than a hand-written set per path.** A path's inputs
    /// are [`GeometryPath::INPUTS`] and [`BindingModel::INPUTS`], and the set to
    /// remove is derived from them below, so a selector that grows a flag does
    /// not leave a second table behind still naming the old ones. This used to
    /// be written out in each sample that takes the flag, which gave a new path
    /// four chances to reach three of them and force the wrong one while
    /// reporting it as forced.
    #[must_use]
    pub fn optional_features(self) -> Features {
        // `TASK_SHADER` is not in the default set and is added here: it is what
        // `ForwardRenderer` builds topic 03 §3.5's
        // amplification stage from, so a mesh device without it culls no
        // clusters — and a sample that takes this flag is a sample about what
        // the device did, which makes "the best path, completely" the right
        // thing to ask for.
        let mut features = GpuContextDesc::default().optional_features | Features::TASK_SHADER;
        match self.geometry {
            None | Some(GeometryPath::MeshShader) => {}
            Some(GeometryPath::IndirectCount) => {
                features.remove(Features::MESH_SHADER | Features::TASK_SHADER);
            }
            Some(GeometryPath::IndirectPerBatch) => {
                features.remove(
                    Features::MESH_SHADER | Features::TASK_SHADER | Features::DRAW_INDIRECT_COUNT,
                );
            }
        }
        match self.binding {
            None | Some(BindingModel::Bindless) => {}
            Some(BindingModel::ArrayPages) => features.remove(Features::DESCRIPTOR_INDEXING),
        }
        features
    }
}

/// The three selector rows every sample's `paths` debug section opens with.
///
/// Topic 39's selectors, as a value rather than as a log
/// line, so the debug panel, the headless summary and the golden suites all
/// read the same answer. A sample owns the rows that follow these three — its
/// ray-tracing note, its effect set, `apps/lantern`'s second camera — and
/// delegates the opening three here, because what they say and how a forced one
/// is marked is the engine's fact and was seven copies of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevicePathRows {
    /// The path the renderer's submission tail actually takes.
    pub geometry: GeometryPath,
    /// How the fragment stage addresses the base-colour page.
    pub binding: BindingModel,
    /// How indirect lighting is resolved.
    pub lighting: LightingPath,
    /// What the run asked to be held down. [`ForcedPaths::default`] for a
    /// sample with no such flag, which marks nothing.
    pub forced: ForcedPaths,
}

impl DevicePathRows {
    /// The three selectors and what the run held down, in one value.
    ///
    /// Positional because the three are distinct types: a call that swapped two
    /// of them does not compile, which is what makes the order safe to fix here
    /// rather than at every sample's `debug_section`.
    #[must_use]
    pub const fn new(
        geometry: GeometryPath,
        binding: BindingModel,
        lighting: LightingPath,
        forced: ForcedPaths,
    ) -> Self {
        Self {
            geometry,
            binding,
            lighting,
            forced,
        }
    }

    /// Writes `geometry`, `binding` and `lighting` into `section`, in that
    /// order. Binding requests name their capability ceiling separately from
    /// actual binding; they do not promise a renderer implementation.
    ///
    /// A forced geometry selector is spelled `"MeshShader (forced)"` rather than
    /// `"MeshShader"`, which is the difference between "this machine is like
    /// that" and "this run made it like that" — a report without it is one a
    /// reader cannot act on, and it is the distinction rule 12's flag exists to
    /// make.
    pub fn write(&self, section: &mut crcbl_ui::DebugSection) {
        fn row(selected: impl core::fmt::Debug, forced: bool) -> String {
            if forced {
                format!("{selected:?} (forced)")
            } else {
                format!("{selected:?}")
            }
        }
        section.row_str(
            "geometry",
            &row(self.geometry, self.forced.geometry.is_some()),
        );
        let binding = match self.forced.binding {
            Some(ceiling) => format!("{:?} (requested ceiling: {ceiling:?})", self.binding),
            None => format!("{:?}", self.binding),
        };
        section.row_str("binding", &binding);
        // No third field on [`ForcedPaths`]: nothing withholds a feature that
        // would select a lesser lighting path, so this row is never marked.
        section.row("lighting", format_args!("{:?}", self.lighting));
    }
}

/// The engine's GPU side: a [`Presenter`] and what a game needs on top of it.
///
/// The device, the swapchain, the frame ring, the pacing and the adapter walk
/// are the presenter's, in `crcbl-app`, where a program that draws only a UI
/// reaches them without the engine. What this adds is the engine's: the
/// player's `[engine.video]` settings, read while the context opens and handed
/// to the renderer as [`effect_request`](Self::effect_request), and
/// `--screenshot`, which rides the presenter's submit.
///
/// Nothing in this struct names a backend. [`GpuContext::open`] asks
/// `crcbl::backend::open_backend` for one **by value** and everything after
/// it is `dyn Instance` / `dyn Device` — which is what made P1.1's swap from
/// the null backend to `crcbl-vk` a change to one argument.
#[derive(Debug)]
pub struct GpuContext {
    presenter: Presenter,
    /// Presents that actually happened, which is what a `--screenshot` frame
    /// number counts against.
    ///
    /// Not the presenter's submission count: that one counts *submissions*,
    /// and a frame whose present reported the swapchain out of date was
    /// submitted and reached nothing. The two differ only on a surface that
    /// reconfigures, which is a surface `--screenshot` refuses to finish on —
    /// but counting the right thing is cheaper than the comment explaining why
    /// the wrong one happens to work.
    #[cfg(not(target_arch = "wasm32"))]
    presented: u64,
    /// The frame this run was asked to write out, until it has been written.
    #[cfg(not(target_arch = "wasm32"))]
    screenshot: Option<ScreenshotRequest>,
    /// What `[engine.video]` said when this context opened, from
    /// [`GpuContextDesc::settings`].
    ///
    /// Read once rather than per frame: a settings file the player edits mid-run
    /// is not something a frame should notice, and a settings *screen* applies
    /// its rows through the renderer's own request. See
    /// [`GpuContext::effect_request`] and [`GpuContext::render_scale`].
    video: VideoSettings,
}

/// A [`GpuContext`] being opened, one poll at a time.
///
/// From [`GpuContext::request_open`]. Poll it until it yields; see
/// [`crcbl_hal::device`] for why start-up is shaped this way rather than
/// blocking, and [`crate::backend`] for the instance half of it.
///
/// Dropping one mid-flight abandons the open. The surface, if one was already
/// created, is destroyed with the instance — the same teardown obligation
/// [`GpuContext::destroy`] discharges, except that no swapchain exists yet.
#[derive(Debug)]
pub struct PendingGpuContext {
    presenter: PendingPresenter,
    /// The `[engine.video]` read, done when the open was *started* rather than
    /// when it finishes: it touches storage, and a browser drives the polls
    /// below from a frame callback that has no time for one.
    video: VideoSettings,
}

impl PendingGpuContext {
    /// Advances the open. `Ok(None)` means "not yet, poll again next frame".
    ///
    /// # Errors
    ///
    /// [`GpuError`] if no backend opened, if the backend exposes no adapter, no
    /// graphics queue or no surface format, if
    /// [`ADAPTER_ENV_VAR`] names an adapter that is not here or cannot present
    /// (see [`GpuContext::open`]), or if any HAL call failed. Polling
    /// after the context was handed over is a caller bug and reports
    /// [`GpuError::Unusable`].
    pub fn poll(&mut self) -> Result<Option<GpuContext>, GpuError> {
        Ok(self
            .presenter
            .poll()?
            .map(|presenter| GpuContext::wrap(presenter, self.video)))
    }

    /// Polls until the context arrives — the loop behind [`GpuContext::open`]
    /// and [`GpuContext::open_offscreen`].
    fn block(mut self) -> Result<GpuContext, GpuError> {
        loop {
            if let Some(context) = self.poll()? {
                return Ok(context);
            }
            std::thread::yield_now();
        }
    }
}

impl GpuContextDesc<'_> {
    /// The presenter's half of this desc, with the settings it names already
    /// read: the pacing is `[engine.video] present_mode` where the game left
    /// it on [`Pacing::Auto`] (see [`SettingsSource`]), and the adapter pin is
    /// `pin`.
    fn presenter<'a>(&'a self, pin: Option<&'a str>) -> PresenterDesc<'a> {
        PresenterDesc {
            label: self.label,
            backend: self.backend,
            adapter_pin: pin,
            adapter_pick: self.adapter_pick,
            power_preference: self.power_preference,
            transparency: Transparency::Required,
            required_features: self.required_features,
            optional_features: self.optional_features,
            pacing: self.settings.pacing(self.label, self.pacing),
            frames_in_flight: FRAMES_IN_FLIGHT,
            gpu_choice: self.gpu_choice,
        }
    }
}

impl GpuContext {
    /// A context over `presenter`, with the video settings read at the start
    /// of its open.
    const fn wrap(presenter: Presenter, video: VideoSettings) -> Self {
        Self {
            presenter,
            #[cfg(not(target_arch = "wasm32"))]
            presented: 0,
            #[cfg(not(target_arch = "wasm32"))]
            screenshot: None,
            video,
        }
    }

    /// Creates an instance, a surface for `window`, a device and a swapchain.
    ///
    /// `extent` must come from the window system — call this only after the
    /// first configure, because a swapchain needs a size and an unconfigured
    /// window does not have one.
    ///
    /// # This one blocks, and on `wasm32` that is a hang
    ///
    /// It spins on [`request_open`](Self::request_open) until the device
    /// arrives. In a browser the promise behind that device is resolved by the
    /// event loop this call is *inside*, so it would never complete — which is
    /// why `crcbl::backend::open`, `Instance::create_device` and
    /// `Presenter::open` do not exist on `wasm32` at all.
    ///
    /// This one still does, deliberately and temporarily: `apps/breakout`'s
    /// start-up is written on it, and the slice that gives the sample a polled
    /// loop (P5.7, the rAF entry point) is the one that can take it away
    /// without deleting the sample's wasm build in the same edit. **Browser
    /// code must call [`request_open`](Self::request_open).** See this crate's
    /// `backend` module docs for the compile-error-over-run-time-error rule
    /// this is the single exception to.
    ///
    /// # Which adapter
    ///
    /// [`crate::adapter::choose`] decides. With [`ADAPTER_ENV_VAR`] and
    /// [`GpuContextDesc::adapter_pick`] unset, every adapter is walked in
    /// [`crate::adapter::rank`]'s order for
    /// [`GpuContextDesc::power_preference`] and the first that can present to
    /// the window is taken — a GPU that cannot present is stepped past. With
    /// either set, only the adapter it names is tried, and one that cannot
    /// present fails the open with [`GpuError::AdapterPin`] rather than
    /// falling back to an adapter nobody named. The start-up log line says
    /// which adapter was taken and what chose it.
    /// [`open_offscreen`](Self::open_offscreen) and
    /// [`request_open`](Self::request_open) choose the same way.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if no backend opened, if the backend exposes no adapter, no
    /// graphics queue or no surface format, if [`ADAPTER_ENV_VAR`] names an
    /// adapter that is not here or cannot present, or if any HAL call fails.
    pub fn open<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        desc: &GpuContextDesc<'_>,
    ) -> Result<Self, GpuError> {
        Self::request_open(shell, window, extent, desc)?.block()
    }

    /// The same context with no window behind it, at `extent`.
    ///
    /// [`SurfaceTarget::Offscreen`](crcbl_hal::SurfaceTarget) is a target every
    /// backend implements and none of them dereferences, so this needs no shell,
    /// no display server and no `unsafe` from the caller — the obligation
    /// [`open`](Self::open) carries about a window outliving its surface is
    /// vacuous when there is no window. Frames are acquired, submitted and
    /// "presented" exactly as they are on a window; a present to an offscreen
    /// ring simply returns the image to the ring.
    ///
    /// What it is for is rendering with nothing to render *into*: a golden frame
    /// in a test, a thumbnail from a headless job, an application asserting its
    /// own scene draws before it has a shell. Read a frame back with
    /// [`crcbl_hal::Device::request_readback`] rather
    /// than looking at it.
    ///
    /// Blocking, like [`open`](Self::open), and for the same reason it is not
    /// the browser's entry point — there is no offscreen browser context to
    /// open, so no non-blocking twin exists.
    ///
    /// # Errors
    ///
    /// [`GpuError`] on everything [`open`](Self::open) reports it for, minus the
    /// window: no backend, no adapter, no device, no swapchain.
    pub fn open_offscreen(extent: (u32, u32), desc: &GpuContextDesc<'_>) -> Result<Self, GpuError> {
        let pin = crate::adapter::pin();
        let presenter = Presenter::request_open_offscreen(extent, &desc.presenter(pin.as_deref()))?;
        PendingGpuContext {
            presenter,
            video: desc.settings.video(desc.label),
        }
        .block()
    }

    /// Starts opening the instance, surface, device and swapchain, without
    /// blocking.
    ///
    /// The non-blocking form of [`open`](Self::open), and the only one a browser
    /// can use: both halves of start-up that a browser defers — adapter
    /// enumeration and `requestDevice` — are promises there. Poll the returned
    /// [`PendingGpuContext`] once per rAF frame until it yields.
    ///
    /// The window must stay alive from this call until the context is destroyed,
    /// which is the same obligation [`open`](Self::open) already carries; the
    /// surface is created part-way through, once an instance exists.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the registry has no such backend or the window went away
    /// before its surface could be described. Everything else is reported from
    /// [`PendingGpuContext::poll`].
    pub fn request_open<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        desc: &GpuContextDesc<'_>,
    ) -> Result<PendingGpuContext, GpuError> {
        // [`crate::adapter::pin`], read when the open was started for the same
        // reason as the video settings below.
        let pin = crate::adapter::pin();
        let presenter =
            Presenter::request_open(shell, window, extent, &desc.presenter(pin.as_deref()))?;
        Ok(PendingGpuContext {
            presenter,
            video: desc.settings.video(desc.label),
        })
    }

    /// The device, for building renderers and recording work.
    #[must_use]
    pub fn device(&self) -> &dyn Device {
        self.presenter.device()
    }

    /// The device, shared, for a renderer built on a worker thread while this
    /// context keeps presenting; see [`Presenter::shared_device`] for what the
    /// clone does and does not keep alive.
    #[must_use]
    pub fn shared_device(&self) -> std::sync::Arc<dyn Device> {
        self.presenter.shared_device()
    }

    /// The choice of the adapter this context opened on, to save and give
    /// back as [`GpuContextDesc::gpu_choice`]; see
    /// [`Presenter::gpu_choice`].
    #[must_use]
    pub fn gpu_choice(&self) -> &crate::gpu_choice::GpuChoice {
        self.presenter.gpu_choice()
    }

    /// What became of [`GpuContextDesc::gpu_choice`]; see
    /// [`Presenter::gpu_choice_outcome`].
    #[must_use]
    pub fn gpu_choice_outcome(&self) -> &crate::gpu_choice::ChoiceOutcome {
        self.presenter.gpu_choice_outcome()
    }

    /// What chose this context's adapter over any saved choice, whether or not
    /// one was given; see [`Presenter::gpu_choice_overridden`].
    #[must_use]
    pub fn gpu_choice_overridden(&self) -> Option<&'static str> {
        self.presenter.gpu_choice_overridden()
    }

    /// The swapchain everything renders into, for a caller that wants the
    /// seam's present-feedback calls directly — `Device::wait_until_presented`
    /// is how a frame is held for the display.
    #[must_use]
    pub const fn swapchain(&self) -> SwapchainHandle {
        self.presenter.swapchain()
    }

    /// The adapter this context opened its device on — see
    /// [`Presenter::adapter`].
    ///
    /// `None` only if the adapter list changed under the context, which no
    /// backend does while a device is open.
    #[must_use]
    pub fn adapter(&self) -> Option<crcbl_hal::AdapterInfo> {
        self.presenter.adapter()
    }

    /// The graphics queue everything is submitted to.
    #[must_use]
    pub const fn queue(&self) -> QueueHandle {
        self.presenter.queue()
    }

    /// The format the swapchain was created with — what a pipeline rendering
    /// into it has to name.
    #[must_use]
    pub const fn format(&self) -> Format {
        self.presenter.format()
    }

    /// The swapchain's current size — the one it was **configured** at.
    #[must_use]
    pub const fn extent(&self) -> (u32, u32) {
        self.presenter.extent()
    }

    /// What the player's `[engine.video]` section allowed, read while this
    /// context opened.
    ///
    /// [`RenderEffects::all`] for a run whose player has said nothing, which is
    /// every run under [`SettingsSource::None`] and every player who has not
    /// written a settings file. This layer only clamps downward, so this is a
    /// *ceiling*, never a request — see [`EffectRequest::video`].
    #[must_use]
    pub const fn video_effects(&self) -> RenderEffects {
        self.video.effects
    }

    /// What fraction of the caller's extent the player asked to draw at, read
    /// while this context opened.
    ///
    /// `1.0` for a run whose player has said nothing, which is the whole
    /// extent and no upscale pass at all. [`Loop::new`] hands it to
    /// [`ForwardRenderer::set_render_scale`](crcbl_render::ForwardRenderer::set_render_scale)
    /// through [`GameGpu::apply_video`] before the first frame, and that is
    /// where the bound this shares with it is enforced.
    ///
    /// **Not on [`GpuContext::effect_request`]**, because that carries
    /// [`RenderEffects`] bits and a scale is not one: the request answers which
    /// passes may run, and this answers how big their target is.
    #[must_use]
    pub const fn render_scale(&self) -> f32 {
        self.video.render_scale
    }

    /// Which antialiasing tier the player picked, read while this context
    /// opened.
    ///
    /// [`None`] for a run whose player has said nothing, which leaves the
    /// resolve slot to the view's own stack. **Unlike
    /// [`video_effects`](Self::video_effects) this is not a ceiling**: it
    /// replaces the slot rather than clamping it, because the frame has one
    /// resolve and a player picking a different filter is not asking for less
    /// of one — see [`crate::settings::antialiasing`].
    #[must_use]
    pub const fn antialiasing(&self) -> Option<crcbl_render::Antialiasing> {
        self.video.antialiasing
    }

    /// The anisotropy the player asked the base-colour page to be sampled
    /// with, read while this context opened.
    ///
    /// [`DEFAULT_ANISOTROPY`](crcbl_render::DEFAULT_ANISOTROPY) for a run whose
    /// player has said nothing, which is the sampler a renderer builds on its
    /// own. [`Loop::new`] hands it to
    /// [`ForwardRenderer::set_anisotropy`](crcbl_render::ForwardRenderer::set_anisotropy)
    /// through [`GameGpu::apply_video`] before the first frame, and its clamp
    /// to the device's ceiling is the bound this layer's range stops short of
    /// — see [`crate::settings::anisotropic_filtering`].
    ///
    /// **Not on [`GpuContext::effect_request`]**, for
    /// [`render_scale`](Self::render_scale)'s reason.
    #[must_use]
    pub const fn anisotropic_filtering(&self) -> f32 {
        self.video.anisotropic_filtering
    }

    /// The whole `[engine.video]` section this context read while opening.
    ///
    /// The narrow accessors beside it — [`video_effects`](Self::video_effects),
    /// [`antialiasing`](Self::antialiasing),
    /// [`render_scale`](Self::render_scale),
    /// [`anisotropic_filtering`](Self::anisotropic_filtering),
    /// [`frame_limit`](Self::frame_limit) — are what a caller wanting one key
    /// uses. This is for a caller that has to carry the section somewhere
    /// else, which is [`GameGpu::video`] and through it the loop.
    #[must_use]
    pub const fn video(&self) -> &VideoSettings {
        &self.video
    }

    /// `asked` held under the ceiling the player's `[engine.video]` section
    /// put on the frame rate, read while this context opened.
    ///
    /// `asked` unchanged for a run whose player has said nothing, and for one
    /// whose file asks for no cap — the two are the same answer, because this
    /// layer may only clamp downward.
    ///
    /// **It takes the game's limit rather than answering on its own**, unlike
    /// every other reader on this type: a ceiling is only meaningful against
    /// the value it caps, and the value is the game's. The caller is whoever
    /// builds the [`LoopConfig`], which on the sample path is
    /// [`Common::loop_config`](crate::args::Common::loop_config) followed by
    /// [`Loop::clock_source_mut`] for a change made mid-run.
    ///
    /// ```ignore
    /// let mut config = args.loop_config();
    /// config.limit = ctx.frame_limit(config.limit);
    /// ```
    #[must_use]
    pub const fn frame_limit(&self, asked: FrameLimit) -> FrameLimit {
        asked.clamped_to(self.video.frame_limit)
    }

    /// The effect request a renderer built on this context should start from.
    ///
    /// ```ignore
    /// let mut renderer =
    ///     ForwardRenderer::with_scene(ctx.device(), ctx.queue(), ctx.format(), &scene)?;
    /// renderer.set_effect_request(ctx.effect_request());
    /// ```
    ///
    /// The two `[engine.video]` layers filled in — the effect clamp and the
    /// antialiasing tier — and the other two left at their defaults, because
    /// they are not this context's to answer: the camera layer belongs to the
    /// view the renderer draws — a render-to-texture monitor wants a different
    /// one from the frame it hangs in, from this one device — and the
    /// programmatic layer is whatever the game decides later. A caller with an
    /// opinion about either writes
    /// `EffectRequest { camera, ..ctx.effect_request() }`.
    #[must_use]
    pub fn effect_request(&self) -> EffectRequest {
        EffectRequest {
            video: self.video.effects,
            antialiasing: self.video.antialiasing,
            ..EffectRequest::default()
        }
    }

    /// What the caller asked for, [`Pacing::Auto`] included — see
    /// [`Presenter::pacing`].
    #[must_use]
    pub const fn pacing(&self) -> Pacing {
        self.presenter.pacing()
    }

    /// What is actually pacing the frames. Never [`Pacing::Auto`].
    ///
    /// [`Presenter::effective_pacing`] says when the display is asked and what
    /// that observation can and cannot see.
    #[must_use]
    pub const fn effective_pacing(&self) -> Pacing {
        self.presenter.effective_pacing()
    }

    /// Changes how presented frames are paced, mid-run — see
    /// [`Presenter::set_pacing`], which rebuilds the swapchain only when the
    /// present mode moves.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the swapchain could not be rebuilt, with the request,
    /// the effective pacing and the swapchain's mode rolled back together.
    pub fn set_pacing(&mut self, pacing: Pacing) -> Result<(), GpuError> {
        Ok(self.presenter.set_pacing(pacing)?)
    }

    /// [`set_pacing`](Self::set_pacing), answering the pacing asked before
    /// and the pacing in force after — the old one again where the rebuild
    /// failed.
    ///
    /// What a settings screen holds a present-mode change with: it cannot keep
    /// a mode the swapchain refused, so it is told which one it got. The
    /// failure is logged here rather than returned because it is already
    /// answered — the rollback is the landed value, and a screen shows it.
    pub fn switch_pacing(&mut self, pacing: Pacing) -> crate::settings::Landed<Pacing> {
        let previous = self.pacing();
        if let Err(error) = self.set_pacing(pacing) {
            log::warn!(
                "gpu: could not present with {} pacing ({error}); still on {}",
                pacing.name(),
                previous.name(),
            );
        }
        crate::settings::Landed {
            previous,
            landed: self.pacing(),
        }
    }

    /// Acquires the next swapchain image, or reconfigures and says so — see
    /// [`Presenter::acquire`].
    ///
    /// `Ok(None)` means skip this frame and try the next one: the swapchain
    /// was out of date and has been reconfigured, or the window has not asked
    /// for this frame yet ([`frame_due`](Self::frame_due) is `false`, and the
    /// frame is [`FrameOutcome::Held`]). [`Loop`] asks before it calls a
    /// bundle's frame, so a bundle it hosts only meets the first.
    ///
    /// # Errors
    ///
    /// [`GpuError`] for anything except a swapchain that has merely gone out of
    /// date, which is handled here.
    pub fn acquire(&mut self) -> Result<Option<AcquiredFrame>, GpuError> {
        Ok(self.presenter.acquire()?)
    }

    /// Asks the shell for a [`FrameReady`](ShellEvent::FrameReady) for this
    /// context's window, to pace the frame about to be presented — see
    /// [`Presenter::request_frame`]. Nothing happens on an offscreen ring,
    /// which has no window to ask for.
    ///
    /// [`Loop`] calls it before every frame it hands a bundle, on a shell
    /// with [`ShellCaps::FRAME_CALLBACK`](crcbl_shell::ShellCaps::FRAME_CALLBACK),
    /// and feeds [`observe`](Self::observe) every event it pumps; see
    /// [`GameGpu::presenting_context`].
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the window has gone away.
    pub fn request_frame<S: Shell + ?Sized>(&mut self, shell: &mut S) -> Result<(), ShellError> {
        self.presenter.request_frame(shell)
    }

    /// Reads one shell event for the answer to a
    /// [`request_frame`](Self::request_frame) — see [`Presenter::observe`].
    pub fn observe(&mut self, event: &ShellEvent) {
        self.presenter.observe(event);
    }

    /// Whether the window has asked for the next frame: `false` from a
    /// present that carried a [`request_frame`](Self::request_frame) until
    /// [`observe`](Self::observe) sees its answer — see
    /// [`Presenter::frame_due`].
    #[must_use]
    pub const fn frame_due(&self) -> bool {
        self.presenter.frame_due()
    }

    /// Submits `command_buffer` for `acquired`, presents it, and retires the
    /// oldest command buffer once its submission has completed.
    ///
    /// On the `--screenshot` frame the copy out of the presented image rides
    /// in the same batch and is written to its file after the present — see
    /// `set_screenshot`, named rather than linked because it does not exist in
    /// a browser build.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the submit, the present or the retire failed. A present
    /// that reports the swapchain out of date is not an error: it reconfigures
    /// and reports [`FrameOutcome::Reconfigured`].
    pub fn submit_and_present(
        &mut self,
        acquired: &AcquiredFrame,
        command_buffer: CommandBufferHandle,
    ) -> Result<FrameOutcome, GpuError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Before the submit, because the copy has to ride in the *same*
            // batch as the frame that drew it — see `begin_screenshot`.
            let capture = self.begin_screenshot(acquired)?;
            let also = capture.as_ref().map(|capture| capture.commands);
            let format = self.presenter.format();
            let (presented, screenshot) = (&mut self.presented, &mut self.screenshot);
            self.presenter.submit_and_present_with(
                acquired,
                command_buffer,
                also.as_slice(),
                |device, outcome| match outcome {
                    // A `--screenshot` frame that never reached anything is a
                    // file the caller asked for and will not get, so it stops
                    // the run rather than being retried on the next frame: the
                    // retry would silently move the picture to a later frame
                    // than the one that was asked for. Unreachable through the
                    // flag itself — it implies `--headless`, and an offscreen
                    // ring has no compositor to go out of date against — which
                    // is exactly why it is an error and not a code path with
                    // its own recovery.
                    FrameOutcome::Reconfigured if capture.is_some() => Err(GpuError::Screenshot(
                        "the swapchain went out of date on the frame that was to be written".into(),
                    )),
                    FrameOutcome::Reconfigured => Ok(()),
                    // Never handed over: a held frame acquired nothing, so it
                    // reaches no present to run this after.
                    FrameOutcome::Held => Ok(()),
                    FrameOutcome::Presented => {
                        *presented += 1;
                        match capture {
                            Some(capture) => finish_screenshot(device, format, screenshot, capture),
                            None => Ok(()),
                        }
                    }
                },
            )
        }
        #[cfg(target_arch = "wasm32")]
        {
            Ok(self
                .presenter
                .submit_and_present(acquired, command_buffer)?)
        }
    }

    /// Asks for the `request.frame`-th presented frame to be written to
    /// `request.path` as a PNG.
    ///
    /// **The frame is read back off the image it was presented from**, which is
    /// why this is a method on the context rather than a second render of the
    /// scene: a screenshot of a game is the frame the game drew, including
    /// whatever menu, HUD and overlay were on it, and re-rendering it from the
    /// outside would be a different picture that happens to look similar.
    ///
    /// # It only works with no window, and the flag is what enforces that
    ///
    /// Reading a *presented* swapchain image back is not something a window
    /// system owes anybody: a compositor may have taken the image, the surface
    /// may not have been created with the transfer usage, and the format is
    /// whatever the display asked for. An offscreen ring has none of those
    /// problems — a present there simply returns the image — so
    /// `--screenshot` turns `--headless` on rather than trusting the caller to
    /// pass it, and that is the whole of the enforcement. Nothing here branches
    /// on which backend is behind the seam; the copy goes through
    /// `crate::screenshot`'s image readback, which is written once against
    /// `crcbl_hal` and which every backend therefore implements.
    ///
    /// Arming twice replaces the first request: there is one file and one
    /// frame, and a second arm is the caller changing its mind rather than
    /// asking for two pictures.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_screenshot(&mut self, request: ScreenshotRequest) {
        log::info!(
            "screenshot: frame {} will be written to {}",
            request.frame,
            request.path.display()
        );
        self.screenshot = Some(request);
    }

    /// Records the copy for a `--screenshot` frame, if this is the one.
    ///
    /// Returns the recorded command buffer and its staging buffer for
    /// `submit_and_present` to put in the frame's own batch — one submission,
    /// so the copy's `Present → TransferSrc` barrier is ordered after the
    /// passes that drew the image.
    #[cfg(not(target_arch = "wasm32"))]
    fn begin_screenshot(
        &mut self,
        acquired: &AcquiredFrame,
    ) -> Result<Option<PendingScreenshot>, GpuError> {
        let Some(request) = &self.screenshot else {
            return Ok(None);
        };
        if self.presented + 1 != request.frame {
            return Ok(None);
        }

        let extent = acquired.extent;
        let layout = crate::screenshot::ReadbackLayout::for_extent(extent).ok_or_else(|| {
            GpuError::Screenshot(format!(
                "a {}x{} frame does not fit in host memory",
                extent.0, extent.1
            ))
        })?;

        let device = self.presenter.device();
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("crcbl screenshot"),
            queue: self.presenter.queue(),
        });
        let staging = crate::screenshot::record_image_readback(
            device,
            encoder.as_mut(),
            acquired.image,
            self.presenter.format(),
            extent,
            &layout,
            "crcbl screenshot readback",
        )?;
        let commands = encoder.finish()?;

        Ok(Some(PendingScreenshot {
            commands,
            staging,
            layout,
            extent,
        }))
    }

    /// Waits for and destroys command buffers until at most `keep` are in
    /// flight — see [`Presenter::retire_to`].
    ///
    /// # Errors
    ///
    /// [`GpuError`] if waiting failed, and [`GpuError::Unusable`] if a wait
    /// completed without being satisfied.
    pub fn retire_to(&mut self, keep: usize) -> Result<(), GpuError> {
        Ok(self.presenter.retire_to(keep)?)
    }

    /// Resizes the swapchain to `extent`.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the reconfigure failed. A zero extent is *not* an error
    /// — a minimized window reports one, and the swapchain is left alone.
    pub fn resize(&mut self, extent: (u32, u32)) -> Result<(), GpuError> {
        Ok(self.presenter.resize(extent)?)
    }

    /// Waits for the device to go idle and retires everything still in flight.
    ///
    /// Call this before destroying anything the app owns — renderers, pools,
    /// timers — and [`GpuContext::destroy`] afterwards.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if waiting failed.
    pub fn drain(&mut self) -> Result<(), GpuError> {
        Ok(self.presenter.drain()?)
    }

    /// Tears the swapchain and the surface down, in the order the seam
    /// requires. The device must already be idle — call [`GpuContext::drain`]
    /// and release the app's own objects first.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if a final wait failed, or if the device had an
    /// out-of-band error left to report.
    pub fn destroy(self) -> Result<(), GpuError> {
        Ok(self.presenter.destroy()?)
    }
}

/// Waits for a submitted `--screenshot` copy to land and writes the PNG.
///
/// [`GpuContext::submit_and_present`] runs it after the present, on the device
/// the presenter hands back; `request` is the context's armed request, which
/// this spends.
///
/// Blocking, and deliberately: this happens once in a run, on a headless
/// run with no display to keep up with, and the alternative is a state
/// machine spread across the caller's frames for a file nobody reads until
/// the process has exited.
///
/// # Errors
///
/// [`GpuError::Screenshot`] if the copy never landed, if the pixels do not
/// describe the frame's extent, or if the file could not be written;
/// [`GpuError::Hal`] if the readback itself failed.
#[cfg(not(target_arch = "wasm32"))]
fn finish_screenshot(
    device: &dyn Device,
    format: Format,
    request: &mut Option<ScreenshotRequest>,
    capture: PendingScreenshot,
) -> Result<(), GpuError> {
    let request = request
        .take()
        .ok_or_else(|| GpuError::Screenshot("the request went away mid-frame".into()))?;

    let readback = device.request_readback(&crcbl_hal::ReadbackDesc {
        label: Some("crcbl screenshot readback"),
        buffer: capture.staging,
        offset: 0,
        size: capture.layout.byte_count,
        after: None,
    })?;

    let mut staged = vec![0u8; capture.layout.staged_capacity];
    let started = MonotonicTime::new();
    loop {
        if matches!(
            device.poll_readback(readback, &mut staged)?,
            crcbl_hal::ReadbackState::Ready
        ) {
            break;
        }
        if started.elapsed() > crate::screenshot::READBACK_DEADLINE {
            // The in-flight resources are left alone deliberately, exactly
            // as `OffscreenSetup::draw_and_readback` leaves its own: the
            // GPU may still be reading them, and `destroy` waits the device
            // idle before it frees anything.
            return Err(GpuError::Screenshot(format!(
                "the copy had not landed after {:?}",
                crate::screenshot::READBACK_DEADLINE
            )));
        }
        std::thread::yield_now();
    }

    device.destroy_command_buffer(capture.commands);
    device.destroy_buffer(capture.staging);
    device.destroy_readback(readback);

    let pixels = crate::screenshot::compact_rows(
        &staged,
        capture.layout.staged_pitch,
        capture.layout.packed_pitch,
        capture.layout.host_capacity,
    );
    let (width, height) = capture.extent;
    // `from_readback`, never `from_rgba8`: an ordinary desktop surface is
    // BGRA and the swizzle is what stops a red/blue-swapped PNG that no
    // structural comparison would notice.
    let image = crcbl_golden::Image::from_readback(
        width,
        height,
        &pixels,
        crate::screenshot::channel_order(format),
    )
    .map_err(|error| GpuError::Screenshot(format!("{width}x{height}: {error}")))?;
    image.save_png(&request.path).map_err(|error| {
        GpuError::Screenshot(format!(
            "could not write {}: {error}",
            request.path.display()
        ))
    })?;

    log::info!(
        "screenshot: wrote {} ({width}x{height}) from frame {}",
        request.path.display(),
        request.frame
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

/// The most frames a second a real-time loop will run.
///
/// # Why a limit at all, and why this one
///
/// A loop with nothing to wait for runs as fast as the machine can draw, which
/// on a menu or a paused game means a pegged GPU and audible fans for frames
/// nobody sees. The default here is deliberately *high* — high enough that no
/// display or hand can tell, so it is a runaway guard rather than a pacing
/// policy — and a game that wants a real cap says so.
///
/// # This is a floor on the frame period, not a promise about it
///
/// [`FramePacer`] holds the *average* interval at the period even though every
/// individual wait overruns, and [`Clock::advance`] spins out the last stretch
/// so an individual one barely does. Neither can conjure time back: a frame
/// that took longer than its period to draw is late, and the rate a loaded
/// machine reaches can sit under the limit however the waiting is done. That is
/// the honest behaviour for a limiter — it can slow a loop down and can never
/// speed one up.
///
/// # Under vsync it usually does nothing
///
/// With [`PresentMode::Fifo`] the present itself blocks on vblank, so the frame
/// period is already the display's and this never fires. It earns its keep on
/// [`Pacing::Adaptive`] and [`Pacing::Off`], where nothing else is pacing the
/// loop.
///
/// # It stores the rate, and derives the period
///
/// The other way round loses the only number anybody typed: a period recovers
/// its rate by a division that is exact for the rates a display has and off by
/// one for the rates it does not, so a run reporting what it was asked for would
/// be reporting an approximation of it. The period is a division away and is
/// wanted once a frame; the rate is wanted whenever a human reads a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameLimit {
    /// Frames a second, or zero for no limit — see [`fps`](Self::fps).
    fps: u32,
}

impl FrameLimit {
    /// The default ceiling: a thousand frames a second.
    pub const DEFAULT_FPS: u32 = 1000;

    /// A limit of `fps` frames a second.
    ///
    /// Zero is [`unlimited`](Self::unlimited) rather than an error or a divide
    /// by zero: "no frames per second" is not a rate anyone means, and the only
    /// other reading of it — a loop that never runs — is not something a caller
    /// would ask for by accident.
    #[must_use]
    pub const fn fps(fps: u32) -> Self {
        Self { fps }
    }

    /// No limit: run as fast as the loop can.
    #[must_use]
    pub const fn unlimited() -> Self {
        Self { fps: 0 }
    }

    /// The rate this was asked for, or zero when there is no limit.
    #[must_use]
    pub const fn rate(self) -> u32 {
        self.fps
    }

    /// This limit, held under `ceiling` — the lower of the two rates.
    ///
    /// **[`unlimited`](Self::unlimited) sits *above* every rate, not below
    /// it**, which is the part a plain `min` on [`rate`](Self::rate) gets
    /// backwards: zero is the smallest `u32` and the largest limit. So an
    /// unlimited ceiling holds nothing down and an unlimited value is held down
    /// by any ceiling there is.
    ///
    /// This is what a player's `[engine.video] frame_limit` means — see
    /// [`crate::settings::frame_limit`], whose whole section may only clamp
    /// downward — and it is here rather than there because the ordering is a
    /// fact about the type.
    #[must_use]
    pub const fn clamped_to(self, ceiling: Self) -> Self {
        match (self.fps, ceiling.fps) {
            (_, 0) => self,
            (0, _) => ceiling,
            (fps, cap) if cap < fps => ceiling,
            _ => self,
        }
    }

    /// The least time one frame may take, if there is a limit.
    ///
    /// Truncated to whole nanoseconds, which is the resolution a [`Duration`]
    /// has: at 60 the period is 16.666666 ms rather than a recurring decimal, so
    /// the limiter's ceiling is a hair *above* the rate rather than below it.
    #[must_use]
    pub fn period(self) -> Option<Duration> {
        (self.fps != 0).then(|| Duration::from_secs(1) / self.fps)
    }
}

impl Default for FrameLimit {
    fn default() -> Self {
        Self::fps(Self::DEFAULT_FPS)
    }
}

impl std::fmt::Display for FrameLimit {
    /// How a log says what is capping a loop: `1000 fps`, or `unlimited`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.fps {
            0 => f.write_str("unlimited"),
            fps => write!(f, "{fps} fps"),
        }
    }
}

/// The grid of deadlines a limited loop starts its frames on.
///
/// Pure arithmetic over a [`FrameLimit`] and one timestamp — the part of a
/// limiter that knows *when* the next frame may start, with nothing in it that
/// waits. That split is what lets the two platforms share one answer:
/// [`RealClock`] sleeps until [`wait`](Self::wait) is satisfied, and
/// [`crate::web::App`] drops a `requestAnimationFrame` tick instead. It is also
/// what lets a test ask what a limiter *would* do and get an answer in
/// nanoseconds rather than in seconds of suite runtime.
///
/// # Why a grid, and not "a period since the last frame"
///
/// The obvious limiter holds each frame back until a period has passed since
/// the previous one *started*, and it is wrong by the sleep's overshoot — an OS
/// sleep returns late, by the timer's granularity plus however long the
/// scheduler took to come back. Anchoring the next deadline to a start that was
/// already late adds that overshoot to *every* period instead of to one, so the
/// observed rate sits under the requested rate for as long as the run lasts.
///
/// A grid anchors the next deadline to the previous *deadline*. A constant
/// lateness then shifts every start by the same amount and leaves the intervals
/// at exactly one period, so the average rate is the rate that was asked for; a
/// one-off lateness under a period is absorbed by the next frame, whose wait is
/// that much shorter.
///
/// # A stall re-bases the grid, so it is never followed by a burst
///
/// Absorbing lateness without bound would be the failure a limiter exists to
/// prevent: a loop that lost a second to a shader compile would repay it by
/// running frames back to back until it caught up. So [`start`](Self::start)
/// takes the later of "the previous deadline plus a period" and "now", and a
/// loop that has fallen a whole period or more behind starts its grid again
/// from where it actually is. The frame after a stall runs at once and the one
/// after that waits a whole period — which is what a limiter anchored to the
/// last frame did after a stall too. The two differ only in the case the old
/// one got wrong.
#[derive(Debug)]
pub struct FramePacer {
    limit: FrameLimit,
    /// When the next frame may start, or `None` before the first frame and
    /// whenever there is no limit.
    deadline: Option<Duration>,
}

impl FramePacer {
    /// A pacer at `limit`, with no frame started yet.
    #[must_use]
    pub const fn new(limit: FrameLimit) -> Self {
        Self {
            limit,
            deadline: None,
        }
    }

    /// The limit in force.
    #[must_use]
    pub const fn limit(&self) -> FrameLimit {
        self.limit
    }

    /// Changes the limit, from the next [`start`](Self::start) on.
    ///
    /// The deadline already in hand stands rather than being recomputed: it is
    /// at most one old period away, and `start` bounds the new grid against
    /// `now` regardless, so a mid-run change costs at most one frame paced by
    /// the rate that was in force when it was asked for.
    pub const fn set_limit(&mut self, limit: FrameLimit) {
        self.limit = limit;
    }

    /// How long a frame arriving at `now` has to wait, if it has to wait.
    ///
    /// `Some(deadline - now)` while the deadline is ahead; `None` when there is
    /// no limit, when no frame has started yet, or when the deadline has
    /// passed — the three a caller treats identically, by running the frame.
    #[must_use]
    pub fn wait(&self, now: Duration) -> Option<Duration> {
        self.deadline?
            .checked_sub(now)
            .filter(|wait| !wait.is_zero())
    }

    /// Records that a frame starts at `now`, and moves the grid on.
    ///
    /// The next deadline is the previous one plus a period, held up to `now`
    /// when the loop has fallen a whole period or more behind — the clamp the
    /// type's docs argue for. The first frame of a run has no previous deadline
    /// and takes `now` plus a period. No limit clears the deadline instead, so
    /// [`wait`](Self::wait) answers `None` from here on.
    pub fn start(&mut self, now: Duration) {
        let Some(period) = self.limit.period() else {
            self.deadline = None;
            return;
        };
        self.deadline = Some(match self.deadline {
            Some(deadline) => deadline.saturating_add(period).max(now),
            None => now.saturating_add(period),
        });
    }
}

/// Blocks the calling thread for `wait`.
///
/// Split out for the browser, where it does **nothing**. A wasm module runs on
/// the page's only thread, so sleeping there does not pace a frame — it freezes
/// the tab, input and all, until the sleep ends. The browser paces frames with
/// `requestAnimationFrame`, the shim drives the loop from it, and the limit is
/// applied by choosing which of those ticks to draw on — see
/// [`crate::web::App::frame`]. Every wasm entry point builds a
/// [`Clock::Manual`] and never reaches this; the no-op is a backstop for a
/// caller that constructs a real clock anyway.
///
/// # Sub-millisecond sleeps are honoured on all three desktops
///
/// [`RealClock::advance`](RealClock) asks for a sleep that is short of the
/// deadline and spins out the rest, which is only worth doing if the short
/// sleep is granted. Linux takes a nanosecond-resolution deadline through
/// `clock_nanosleep` and macOS a nanosecond-resolution interval through
/// `nanosleep` (the standard library's `sys/thread/unix.rs` picks between
/// them); Windows used to round to the ~15.6 ms scheduler
/// tick and no longer does — Rust's own implementation switched to a
/// high-resolution waitable timer, which the standard library's
/// `library/std/src/sys/thread/windows.rs` spells out in `high_precision_sleep`.
#[cfg(not(target_arch = "wasm32"))]
fn sleep(wait: Duration) {
    std::thread::sleep(wait);
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::needless_pass_by_value)]
fn sleep(_wait: Duration) {}

/// Burns CPU until `time` reads `deadline`.
///
/// The other half of [`sleep`], and the reason a limited loop hits its rate: a
/// sleep gives a core back but returns late, so the last stretch before a
/// deadline is spun rather than slept. Bounded by [`RealClock`]'s learned
/// slack, which is tens of microseconds on a desktop kernel.
///
/// **Nothing on the browser, for [`sleep`]'s reason and more sharply.** A spin
/// on the page's only thread does not wait for a deadline, it hangs the tab
/// until one arrives — and a `wasm32` build has no real clock to spin against
/// in the first place, because [`std::time::Instant::now`] panics there.
#[cfg(not(target_arch = "wasm32"))]
fn spin_until(time: &MonotonicTime, deadline: Duration) {
    while time.elapsed() < deadline {
        core::hint::spin_loop();
    }
}

#[cfg(target_arch = "wasm32")]
fn spin_until(_time: &MonotonicTime, _deadline: Duration) {}

/// One new overshoot sample's share of [`RealClock`]'s running estimate.
///
/// Small, because what it is estimating — the granularity of this machine's
/// timer and how promptly its scheduler comes back — changes slowly if at all,
/// and one descheduled sleep should not move it far. A power of two so the
/// update is a shift.
const SLACK_EMA_WEIGHT: u32 = 8;

/// Held back from every sleep on top of the measured overshoot, so the wake
/// lands *before* the deadline rather than around it.
///
/// What it buys: [`spin_until`] can only ever wait out the remainder, so a
/// deadline is met instead of being missed half the time — which is the whole
/// point, since a missed deadline is lateness the grid has to absorb. What it
/// costs: this much of every limited frame is spent spinning on a core rather
/// than sleeping on it.
const SPIN_GUARD: Duration = Duration::from_micros(100);

/// The largest share of one period the spin may claim: one part in this.
///
/// Without it a machine with a coarse timer, or a limit high enough that the
/// period approaches the timer's granularity, would spin away most of every
/// frame — the limiter would stop saving the power it exists to save. The
/// deadline is still met in that case; it is met by spinning less far ahead of
/// it and sleeping the rest.
const SLACK_PERIOD_SHARE: u32 = 2;

/// The real clock, plus the frame limiter that paces it.
///
/// A struct behind [`Clock::Real`] rather than more fields on the variant, so
/// the `Clock::Real(_)` patterns the samples already match on keep compiling.
#[derive(Debug)]
pub struct RealClock {
    time: MonotonicTime,
    /// The deadline grid this clock waits on.
    pacer: FramePacer,
    /// How far short of a deadline the sleep is cut: this machine's measured
    /// sleep overshoot, smoothed, plus [`SPIN_GUARD`].
    ///
    /// Learned rather than assumed, because it is a property of the kernel, the
    /// timer hardware and the load — none of which the engine can read, and all
    /// of which differ by an order of magnitude across the three desktops.
    slack: Duration,
}

impl RealClock {
    /// A real clock limited to [`FrameLimit::DEFAULT_FPS`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            time: MonotonicTime::new(),
            pacer: FramePacer::new(FrameLimit::default()),
            slack: SPIN_GUARD,
        }
    }

    /// The limit in force.
    #[must_use]
    pub const fn limit(&self) -> FrameLimit {
        self.pacer.limit()
    }

    /// Holds the calling thread until this frame's deadline, and learns from
    /// the sleep it took to get there.
    ///
    /// Sleeps for all but [`slack`](Self::slack) of the wait and spins out the
    /// rest. Handing the whole wait to [`sleep`] is what put a limited loop
    /// under its own rate: the sleep returns late, and a limiter that starts
    /// the next period from the frame it woke for adds that lateness to every
    /// period. [`FramePacer`] fixes the accumulation; this is what shrinks the
    /// single-frame error that is left, and with it the jitter, to whatever the
    /// spin's resolution is.
    ///
    /// The measurement is of the sleep that just happened — how far past the
    /// moment it was asked to end the thread actually resumed — which is the
    /// only sample this can take without spending a frame on it.
    fn wait_for_deadline(&mut self) {
        let now = self.time.elapsed();
        let Some(wait) = self.pacer.wait(now) else {
            return;
        };
        let deadline = now.saturating_add(wait);
        let asked = wait.saturating_sub(self.slack);
        if !asked.is_zero() {
            let due = now.saturating_add(asked);
            sleep(asked);
            let sample = self
                .time
                .elapsed()
                .saturating_sub(due)
                .saturating_add(SPIN_GUARD);
            // Whole nanoseconds throughout: that is what a `Duration` already
            // is, and a float round trip would be precision spent for nothing.
            let nanos = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
            let weight = u64::from(SLACK_EMA_WEIGHT);
            self.slack = Duration::from_nanos(
                nanos(self.slack)
                    .saturating_mul(weight - 1)
                    .saturating_add(nanos(sample))
                    / weight,
            );
            if let Some(period) = self.pacer.limit().period() {
                self.slack = self.slack.min(period / SLACK_PERIOD_SHARE);
            }
        }
        spin_until(&self.time, deadline);
    }

    /// How long the loop may idle before [`wait_for_deadline`] has to take
    /// over, or `None` when the next frame may start now.
    ///
    /// The wait still ahead, less [`slack`](Self::slack): an idle that ends
    /// there leaves the spin its whole stretch, so a wake that lands on time
    /// costs the deadline nothing. `None` without a limit, before the first
    /// frame and once the deadline is (nearly) due — [`FramePacer::wait`]'s
    /// three cases, each one where idling would only make the frame late.
    ///
    /// [`wait_for_deadline`]: Self::wait_for_deadline
    fn idle(&self) -> Option<Duration> {
        self.pacer
            .wait(self.time.elapsed())
            .map(|wait| wait.saturating_sub(self.slack))
            .filter(|idle| !idle.is_zero())
    }

    /// Changes the limit. Takes effect on the next frame.
    ///
    /// # The log line
    ///
    /// One line per call, here rather than at the call sites, because there are
    /// three kinds of caller — [`Loop::new`] applying
    /// [`LoopConfig::limit`], a hand-written loop like `apps/bare`, and a game
    /// changing it mid-run from a settings screen — and a run that does not say
    /// what is capping it leaves "the frame rate is wrong" with nothing to read.
    /// It leads with `engine: the frame limit is `, which
    /// `crates/crcbl-shell/tests/run-wayland-e2e.sh` greps for; keep that prefix
    /// first if the line is ever reworded.
    ///
    /// [`RealClock::new`] does *not* log: the default is not news, and a run
    /// that never touches this reports the default through [`Loop::new`]
    /// anyway.
    pub fn set_limit(&mut self, limit: FrameLimit) {
        self.pacer.set_limit(limit);
        log::info!("engine: the frame limit is {limit}");
    }
}

impl Default for RealClock {
    fn default() -> Self {
        Self::new()
    }
}

/// A time source a loop can drive, whichever kind it is.
///
/// The variants exist so the *loop* stays free of `if headless`: it calls
/// [`Clock::advance`] once per frame and gets a timestamp, and the difference
/// between "read the real clock" and "step the fake one" lives here. A headless
/// run therefore produces the same frame and tick counts on every machine,
/// which is the whole reason CI can assert them.
///
/// The limiter *waits* on [`Real`](Self::Real) alone, which is what makes a
/// headless run unpaced **by construction** rather than by a check somebody has
/// to remember: there is no wall clock to sleep against, and a manual clock's
/// frames are supposed to be as fast as the machine can produce them.
///
/// Both variants nevertheless *hold* a [`FrameLimit`], because a manual clock is
/// stepped from outside and whoever is stepping it may well be the thing that
/// has to obey the limit. That is exactly the browser: a wasm build has no
/// [`Instant`](std::time::Instant) and so no real clock, the page drives one
/// engine frame per `requestAnimationFrame`, and [`crate::web::App::frame`]
/// reads the limit back off the loop to decide which of those ticks to draw on.
/// A limit set on a manual clock therefore changes nothing here — it is read,
/// not obeyed — and a headless run stays deterministic.
#[derive(Debug)]
pub enum Clock {
    /// The real monotonic clock, paced by a [`FrameLimit`].
    Real(RealClock),
    /// A fake clock stepped by a fixed amount each frame.
    Manual {
        /// The current reading.
        time: ManualTime,
        /// How far one frame advances it.
        step: Duration,
        /// The limit this clock reports, for whoever is pacing it from
        /// outside. Nothing here waits on it — see the type's docs.
        limit: FrameLimit,
    },
}

impl Clock {
    /// A real clock, or a manual one stepping [`HEADLESS_FRAME_STEP`].
    #[must_use]
    pub fn new(headless: bool) -> Self {
        if headless {
            Self::manual(HEADLESS_FRAME_STEP)
        } else {
            Self::Real(RealClock::new())
        }
    }

    /// The frame limit in force.
    ///
    /// A manual clock answers too, and answers with the limit it was given
    /// rather than with "unlimited" or with nothing: the question is what the
    /// run was asked to cap at, and the browser needs that answer off a clock
    /// that is always [`Manual`](Self::Manual). What differs between the
    /// variants is who obeys it — see the type's docs.
    #[must_use]
    pub const fn limit(&self) -> FrameLimit {
        match self {
            Self::Real(real) => real.limit(),
            Self::Manual { limit, .. } => *limit,
        }
    }

    /// Sets the frame limit.
    ///
    /// Stored on either variant, so a game that sets a limit during setup does
    /// not have to ask whether it is running headless or in a browser. Only a
    /// real clock *waits* on it, and only a real clock logs the change: a
    /// headless run has no frame limit to report and would stop being
    /// deterministic if it obeyed one.
    pub fn set_limit(&mut self, limit: FrameLimit) {
        match self {
            Self::Real(real) => real.set_limit(limit),
            Self::Manual { limit: held, .. } => *held = limit,
        }
    }

    /// A manual clock with an explicit per-frame step, for a test that wants to
    /// drive the loop at a frame rate other than 60.
    #[must_use]
    pub fn manual(step: Duration) -> Self {
        Self::Manual {
            time: ManualTime::new(),
            step,
            limit: FrameLimit::default(),
        }
    }

    /// The current reading, without advancing anything.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        match self {
            Self::Real(real) => real.time.elapsed(),
            Self::Manual { time, .. } => time.elapsed(),
        }
    }

    /// How long a windowed loop may hand to [`Shell::wait_events`] before this
    /// frame, or `None` when it should not wait at all.
    ///
    /// Bounded by the [`FramePacer`]'s next deadline on a real clock, so an
    /// event still wakes the loop early and [`advance`](Self::advance) waits
    /// out whatever the idle left; `None` when there is no limit or the
    /// deadline has passed, because a wait there is time added to a frame the
    /// limiter would already have let start. A manual clock never waits, so it
    /// always answers `None`.
    #[must_use]
    pub fn idle(&self) -> Option<Duration> {
        match self {
            Self::Real(real) => real.idle(),
            Self::Manual { .. } => None,
        }
    }

    /// Moves to the next frame's timestamp and returns it.
    ///
    /// **On a real clock this may sleep**, until the [`FramePacer`]'s next
    /// deadline. It is the one call every loop already makes once per frame,
    /// which is why the limiter lives here rather than in a copy per loop — and
    /// why a game gets it without asking.
    ///
    /// A manual clock never waits, whatever limit it is holding: there is no
    /// wall clock to wait against, and a headless run's frames are meant to
    /// arrive as fast as they can.
    pub fn advance(&mut self) -> Duration {
        match self {
            Self::Real(real) => {
                real.wait_for_deadline();
                let now = real.time.elapsed();
                real.pacer.start(now);
                now
            }
            Self::Manual { time, step, .. } => {
                time.advance(*step);
                time.elapsed()
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Event sink
// ---------------------------------------------------------------------------

/// What one [`Shell::pump`] batch asked the loop to do.
///
/// Recorded rather than acted on inline because the sink borrows this mutably
/// while `shell` is borrowed mutably too — which is exactly why replies
/// (`reply_close_request`, `resize`) happen after the pump returns.
/// # What it folds, and what it leaves
///
/// Everything the *loop* acts on rather than the game: the window's own
/// business, the whole of the pointer, focus loss, and the three keys below that
/// are the engine's. Whatever is left — the game's keys — the caller matches on
/// itself, which is why [`observe`](Self::observe) reports whether it took the
/// event.
///
/// "The whole of the pointer" is meant literally, and it did not used to be:
/// every button but the primary one and every scroll fell through to the caller,
/// so a hosted game could not be given them at all. They are folded here now —
/// [`buttons`](Self::buttons), [`scrolls`](Self::scrolls) and
/// [`motion`](Self::motion) — which is what lets a tool application take the
/// engine's frame instead of writing one.
///
/// The pointer half was byte-for-byte identical in all four samples before it
/// moved here, and it is not trivial code: it carries the last position across
/// frames because motion and buttons arrive as separate events and a click
/// carries a position only on some backends.
///
/// # Not `Copy`, because of the three lists
///
/// The pointer's position collapses to one value and its primary button to two
/// flags — a batch with five moves in it has moved the pointer once. Contacts,
/// non-primary buttons and scrolls do not: two fingers are two independent
/// gestures, and a batch that lands one finger and lifts another has two facts
/// in it that no fixed set of fields can hold. So the batch keeps lists, and the
/// type is `Clone` rather than `Copy`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pending {
    /// Events observed, of every kind.
    pub count: u64,
    /// The most recent size the window reported.
    pub resized: Option<PhysicalSize>,
    /// The window system asked the window to close.
    pub close_requested: bool,
    /// The window went away without asking.
    pub destroyed: bool,
    /// The window lost focus during this batch.
    ///
    /// Not a key event and never will be: the releases for whatever was held
    /// are exactly what no platform sends, which is the obligation
    /// [`ShellEvent::Focus`] documents and a loop discharges by releasing every
    /// key it forwarded.
    pub focus_lost: bool,
    /// Whether the window has focus as of the last [`ShellEvent::Focus`] in
    /// this batch, or `None` for a batch with none.
    pub focus: Option<bool>,
    /// Where the pointer is, in framebuffer pixels, or `None` if it is outside
    /// the window.
    ///
    /// Starts at whatever [`Pending::carrying`] was given, because a batch with
    /// no motion event in it has not moved the pointer.
    pub pointer: Option<glam::Vec2>,
    /// How far the pointer travelled during this batch, in framebuffer pixels,
    /// Y down — or `None` on a batch it did not move.
    ///
    /// **Not the difference of [`pointer`](Self::pointer) across the frame**,
    /// and the distinction is the whole reason the field exists.
    /// [`ShellEvent::PointerMotion`] carries an unaccelerated `raw_delta`
    /// wherever the backend has one, and its own documentation says a camera
    /// must use it: an absolute position is clamped at the edge of the display
    /// and has pointer acceleration already applied, so a look or an orbit
    /// driven by differencing positions stops working exactly when the cursor
    /// runs out of screen. Under [`PointerMode::Locked`] there is no absolute
    /// position at all and this is the only signal there is.
    ///
    /// Where the backend reports no `raw_delta` — the browser's, which does not
    /// set
    /// [`RAW_POINTER_MOTION`](crcbl_shell::ShellCaps::RAW_POINTER_MOTION) —
    /// successive positions are differenced instead, because a drag that
    /// silently did nothing there would be worse than an accelerated one.
    ///
    /// **Summed over the batch, not per event**, which is the one place this
    /// differs from [`scrolls`](Self::scrolls): two motions in a frame are one
    /// movement of the hand, and pixels in one space add.
    pub motion: Option<glam::Vec2>,
    /// The primary pointer button went down during this batch.
    pub pointer_pressed: bool,
    /// …and came up.
    ///
    /// Both can be true for one batch — a click that begins and ends inside a
    /// single pump — which is why they are two flags and not one state.
    pub pointer_released: bool,
    /// Every contact this batch carried, in the order the shell reported them.
    ///
    /// **Not collapsed per contact**, which is the difference between this and
    /// the pointer fields above: a finger that lands and lifts inside one pump
    /// is a tap, and a batch that kept only each contact's latest state would
    /// report a finger that was never down. On a phone that is every tap, since
    /// the press and the release of a real one arrive in the same frame.
    ///
    /// Positions are framebuffer pixels, like [`pointer`](Self::pointer). The
    /// game is handed them normalised — see [`TouchUpdate`].
    ///
    /// Empty on every backend but the web and Win32 ones today: contacts arrive
    /// only where [`ShellCaps::TOUCH`](crcbl_shell::ShellCaps::TOUCH) is set.
    pub touches: Vec<TouchContact>,
    /// Every **non-primary** pointer button edge this batch carried, in the
    /// order the shell reported them, `true` for a press.
    ///
    /// The primary button is not here: it is
    /// [`pointer_pressed`](Self::pointer_pressed) and
    /// [`pointer_released`](Self::pointer_released), because it is the one a
    /// menu arbitrates and a menu needs the button as a *level* it can re-read
    /// against this frame's layout. Nothing arbitrates the others, so they are
    /// delivered whole — which also means a middle click faster than a frame
    /// keeps both of its edges instead of collapsing into one flag.
    pub buttons: Vec<(crcbl_core::input::PointerButton, bool)>,
    /// Every scroll this batch carried, in the order the shell reported them.
    ///
    /// **Never merged**, and not because merging would be hard.
    /// [`ScrollDelta`](crcbl_core::input::ScrollDelta) deliberately keeps
    /// detents and pixels apart and says the conversion between them is the
    /// application's policy — one wheel notch is a browser's 53 pixels here and
    /// something else elsewhere — so an engine that summed a batch would have
    /// to pick that number on every application's behalf. Appended for the same
    /// reason [`touches`](Self::touches) is: the loop has nothing to say about
    /// what is in here.
    pub scrolls: Vec<crcbl_core::input::ScrollDelta>,
    /// Every file dropped on the window during this batch, in the order the
    /// shell reported them.
    ///
    /// **Appended, never collapsed**, for [`touches`](Self::touches)' reason: a
    /// multi-file drop is one [`ShellEvent::DroppedFile`] per file, and a batch
    /// that kept only the last would throw away the rest of what was dropped.
    ///
    /// Empty unless the window was created with
    /// [`accept_drops`](crcbl_shell::WindowDesc::accept_drops), and empty on
    /// X11 even then: that backend emits no drop event at all, because XDND is
    /// unimplemented there — see `crates/crcbl-shell/src/x11/mod.rs`.
    pub dropped: Vec<PathBuf>,
    /// [`DEBUG_OVERLAY_KEY`] was pressed, and it was a real press.
    pub toggle_debug_overlay: bool,
    /// [`PAUSE_KEY`] was pressed.
    pub toggle_pause: bool,
    /// [`PAUSE_KEY`] is the game's for this batch rather than the loop's: set
    /// before the pump while the game is capturing input
    /// ([`HostedGame::captures_input`]), so [`observe`](Self::observe) hands
    /// Escape on as a key instead of folding it into
    /// [`toggle_pause`](Self::toggle_pause).
    pub pause_key_is_games: bool,
    /// [`FULLSCREEN_KEY`] was pressed.
    pub toggle_fullscreen: bool,
    /// [`CONSOLE_KEY`] was pressed without `Ctrl` or `Meta` held.
    ///
    /// **The modifier check is here rather than at the console**, because it is
    /// what decides whether the key is the loop's at all: a `Ctrl`-backquote is
    /// not claimed, so it goes on to the game and to the page like any other
    /// key.
    pub toggle_console: bool,
}

/// One contact event, as a batch saw it.
///
/// The shell's [`ShellEvent::Touch`] with the
/// window and the device dropped and the position in framebuffer pixels — the
/// same reduction [`Pending::pointer`] is. [`TouchUpdate`] is the same fact once
/// the loop has normalised it for the game; the two are separate types so that a
/// position cannot cross between the spaces without being converted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchContact {
    /// Which finger. Unique among the contacts that are down together, and
    /// reused after one ends — see
    /// [`ContactId`](crcbl_core::input::ContactId).
    pub contact: crcbl_core::input::ContactId,
    /// What it just did.
    pub phase: crcbl_core::input::TouchPhase,
    /// Where it is, in framebuffer pixels.
    pub at: glam::Vec2,
}

/// Whether [`Pending::observe`] took an event, or left it for the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handled {
    /// The loop's own. The game must not see it.
    ///
    /// A reserved key recorded into a tick's input would change what a seeded,
    /// scripted run replays.
    Loop,
    /// Not the loop's. The caller decides what it means.
    Game,
}

impl Pending {
    /// An empty batch that remembers where the pointer was left.
    ///
    /// A frame whose pump delivers no pointer event must not forget the cursor:
    /// starting from [`Default`] would put every menu's hover state at "no
    /// pointer" on any frame the mouse did not move.
    ///
    /// Nothing is carried for touch: a contact that did not move this batch has
    /// no event in it, and a finger's position between events is the game's to
    /// remember — it knows which of its own controls that finger grabbed, and
    /// the loop does not.
    #[must_use]
    pub fn carrying(pointer: Option<glam::Vec2>) -> Self {
        Self {
            pointer,
            ..Self::default()
        }
    }

    /// Folds one event in, and says whether the loop claimed it.
    pub fn observe(&mut self, event: &ShellEvent) -> Handled {
        self.count += 1;
        log::debug!("shell event: {event:?}");

        let position = |point: Option<crcbl_shell::PhysicalPoint>| {
            point.map(|point| glam::Vec2::new(point.x as f32, point.y as f32))
        };

        match event {
            ShellEvent::Resized { size, .. } | ShellEvent::ScaleFactorChanged { size, .. } => {
                self.resized = Some(*size);
            }
            ShellEvent::CloseRequested { .. } => self.close_requested = true,
            ShellEvent::WindowDestroyed { .. } => self.destroyed = true,
            ShellEvent::Focus { focused, .. } => {
                self.focus = Some(*focused);
                if !focused {
                    self.focus_lost = true;
                }
            }
            ShellEvent::PointerMotion { abs, raw_delta, .. } => {
                let here = position(*abs);
                // The unaccelerated delta wherever the backend has one, and the
                // difference of successive positions where it does not — see
                // [`Pending::motion`]. `previous` is read before `pointer` is
                // moved, and a batch that starts with no position (the pointer
                // was outside the window, or this is the first event of the run)
                // has nothing to difference against and reports no movement,
                // which is what stops walking out of one edge and back in at
                // another from arriving as one enormous drag.
                let previous = self.pointer;
                if here.is_some() {
                    self.pointer = here;
                }
                let moved = match *raw_delta {
                    Some((dx, dy)) => Some(glam::Vec2::new(dx as f32, dy as f32)),
                    None => here.zip(previous).map(|(here, before)| here - before),
                };
                if let Some(moved) = moved {
                    *self.motion.get_or_insert(glam::Vec2::ZERO) += moved;
                }
            }
            // A pointer that left the window is not hovering anything, and must
            // not leave the last button it crossed lit up.
            ShellEvent::PointerFocus {
                entered,
                position: at,
                ..
            } => {
                self.pointer = if *entered { position(*at) } else { None };
            }
            ShellEvent::Button {
                button,
                state,
                position: at,
                ..
            } => {
                if let Some(point) = position(*at) {
                    self.pointer = Some(point);
                }
                let pressed = matches!(state, crcbl_shell::ButtonState::Pressed);
                // The primary button collapses to the two flags a menu reads as
                // a level; every other one is appended. See
                // [`buttons`](Self::buttons).
                if *button == crcbl_core::input::PointerButton::Left {
                    if pressed {
                        self.pointer_pressed = true;
                    } else {
                        self.pointer_released = true;
                    }
                } else {
                    self.buttons.push((*button, pressed));
                }
            }
            ShellEvent::Wheel { delta, .. } => self.scrolls.push(*delta),
            // Appended, never merged: see `touches`. A contact's own id is what
            // tells two fingers apart, so nothing here has to guess which
            // finger a position belongs to — which is the whole point of the
            // seam carrying the id.
            ShellEvent::Touch {
                contact,
                phase,
                position,
                ..
            } => self.touches.push(TouchContact {
                contact: *contact,
                phase: *phase,
                at: glam::Vec2::new(position.x as f32, position.y as f32),
            }),
            // Appended for `touches`' reason again: a multi-file drop is one
            // event per file, and every one of them is a file the user meant.
            // The path is cloned because the sink owns the event only for the
            // length of this call.
            ShellEvent::DroppedFile { path, .. } => self.dropped.push(path.clone()),
            ShellEvent::Key {
                key_code: Some(code),
                state,
                repeat,
                modifiers,
                ..
            } => {
                // `!repeat` because holding F11 down would otherwise toggle the
                // display mode at the keyboard's repeat rate.
                let edge = matches!(state, crcbl_shell::ButtonState::Pressed) && !repeat;
                match *code {
                    DEBUG_OVERLAY_KEY => self.toggle_debug_overlay |= edge,
                    PAUSE_KEY if !self.pause_key_is_games => self.toggle_pause |= edge,
                    FULLSCREEN_KEY => self.toggle_fullscreen |= edge,
                    // Left for the page when a devtools modifier is held — see
                    // [`CONSOLE_KEY`]. Claimed either way once it is the
                    // console's key, press and release alike, so a game never
                    // sees the key that opened the panel over it.
                    CONSOLE_KEY
                        if !modifiers.intersects(
                            crcbl_core::input::Modifiers::CTRL
                                | crcbl_core::input::Modifiers::SUPER,
                        ) =>
                    {
                        self.toggle_console |= edge;
                    }
                    _ => return Handled::Game,
                }
            }
            _ => return Handled::Game,
        }
        Handled::Loop
    }
}

/// The key `event` freshly pressed — not a release, and not an OS auto-repeat
/// of a key already down — which is what a resolution trace records.
fn fresh_press(event: &ShellEvent) -> Option<crcbl_core::input::KeyCode> {
    match event {
        ShellEvent::Key {
            key_code: Some(code),
            state: crcbl_shell::ButtonState::Pressed,
            repeat: false,
            ..
        } => Some(*code),
        _ => None,
    }
}

/// What the loop keeps a reserved key for, as the game's resolution trace
/// names the claim — see [`crate::input::ActionMap::trace_claimed`].
const fn reserved_key_use(code: crcbl_core::input::KeyCode) -> Option<&'static str> {
    match code {
        DEBUG_OVERLAY_KEY => Some("the loop: debug overlay"),
        PAUSE_KEY => Some("the loop: pause"),
        FULLSCREEN_KEY => Some("the loop: fullscreen"),
        CONSOLE_KEY => Some("the loop: console"),
        _ => None,
    }
}

/// Whether `game` is capturing input this frame: its own answer, unless the
/// debug console is open, which is drawn over the game and keeps the keyboard
/// — see [`HostedGame::captures_input`].
fn game_captures<G: HostedGame>(game: &G, console_open: bool) -> bool {
    !console_open && game.captures_input()
}

/// Shows and hides the engine's debug overlay.
///
/// One of three keys the loop keeps for itself, and they are the engine's
/// rather than each game's because the thing F3 opens is the engine's. All five
/// samples had spelled out the same three constants.
pub const DEBUG_OVERLAY_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::F3;

/// Stops and resumes the simulation.
pub const PAUSE_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::Escape;

/// [`PAUSE_KEY`] on a pad: stops and resumes the simulation, and closes an
/// open console first, exactly as the key does.
///
/// **Unlike the key, it also reaches the game** — see
/// [`HostedGame::gamepad_event`].
pub const PAUSE_BUTTON: crate::input::PadButton = crate::input::PadButton::Start;

/// Toggles fullscreen.
pub const FULLSCREEN_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::F11;

/// Shows and hides the debug console.
///
/// The fourth reserved key, and Source's: the `` ` ``/`~` key, which is
/// [`KeyCode::Backquote`](crcbl_core::input::KeyCode::Backquote) on every
/// backend the engine has. It is the engine's rather than each game's for
/// [`DEBUG_OVERLAY_KEY`]'s reason — the thing it opens is the engine's — and
/// debug-console decision 5 in `docs/tooling.md` is where that is argued.
///
/// **Only the bare key toggles.** With `Ctrl` or `Meta` held it is a browser's
/// devtools shortcut on two platforms, so [`Pending::observe`] leaves those
/// alone and the press reaches the page. `Shift` still toggles: `~` and
/// `` ` `` are one key and a player holding shift meant the console.
pub const CONSOLE_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::Backquote;

/// Whether `event` is a press of [`CONSOLE_KEY`] the loop will claim.
///
/// The same condition [`Pending::observe`] folds, spelled once and read twice:
/// the pump needs it a second time to swallow the character the press commits,
/// and a copy that disagreed would type a backtick into the field on whichever
/// side forgot the modifier.
///
/// **Repeats count here and not there.** A held key toggles once, so
/// [`Pending::toggle_console`] ignores a repeat — but every repeat commits a
/// character, and every one of those has to be swallowed.
fn toggles_console(event: &ShellEvent) -> bool {
    matches!(
        event,
        ShellEvent::Key {
            key_code: Some(CONSOLE_KEY),
            state: crcbl_shell::ButtonState::Pressed,
            modifiers,
            ..
        } if !modifiers.intersects(
            crcbl_core::input::Modifiers::CTRL | crcbl_core::input::Modifiers::SUPER,
        )
    )
}

/// Moves the selection up, while a menu is showing.
///
/// The menu keys, like the three reserved ones above, are the engine's because
/// the widget they drive is: [`crcbl_ui::menu::MenuSet`] owns the selection,
/// and a sample that bound a different key would be describing the engine's
/// list box. All five samples had spelled out the same three.
///
/// They are consumed **only while a menu is showing**, so a frame with no menu
/// on it forwards them to the game like any other key.
pub const MENU_UP_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::ArrowUp;

/// Moves the selection down. See [`MENU_UP_KEY`].
pub const MENU_DOWN_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::ArrowDown;

/// Commits the selection. See [`MENU_UP_KEY`].
pub const MENU_ACTIVATE_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::Enter;

/// Moves the highlighted slider left, or steps the highlighted cycler back,
/// while a menu is showing.
///
/// **The keyboard's half of a value row**, and the pair below is what a menu
/// needed to be operable without a pointer at all:
/// [`crcbl_ui::menu::Menu::activate`] reports nothing for a slider by design,
/// so before these two a player could select a volume and then had no key that
/// would change it. A cycler steps forward on the commit key, so the pair is
/// what lets one step **back** — [`crcbl_ui::menu::Menu::nudge_cycler`].
///
/// Consumed **only while the highlighted row is a slider or a cycler**, which
/// is narrower than the three above and has to be: `apps/asteroids` turns the
/// ship with these two, and every menu in this workspace but one is a list of
/// buttons, so a panel that took the arrows outright would swallow a game's
/// turn key every time it paused.
pub const MENU_LEFT_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::ArrowLeft;

/// Moves the highlighted slider right, or steps the highlighted cycler
/// forward. See [`MENU_LEFT_KEY`].
pub const MENU_RIGHT_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::ArrowRight;

/// A loop that can be stepped and torn down.
///
/// The two things a driver needs and the only two both drivers agree on: the
/// native [`drive`] below, and the browser's `crcbl::web::App`, which cannot
/// use `drive` because a browser main thread may not sit in a `loop {}`.
/// Declaring them once is what keeps the two paths stepping the same loop.
pub trait GameLoop: Sized {
    /// The game's error.
    type Error: core::fmt::Display;
    /// What a finished run reports.
    type Summary;

    /// One frame.
    ///
    /// # Errors
    ///
    /// [`Self::Error`] if the frame failed.
    fn frame(&mut self) -> Result<Flow, Self::Error>;

    /// Tears the loop down: the GPU, then the window.
    ///
    /// # Errors
    ///
    /// [`Self::Error`] if teardown failed.
    fn finish(self, exit: ExitReason) -> Result<Self::Summary, Self::Error>;
}

/// Steps `engine` until it stops, then tears it down.
///
/// The native driver. Every sample's `run` was this, and the part worth having
/// once is the error path: **a frame error is the one worth reporting**, so a
/// teardown failure on top of it is logged rather than allowed to replace it.
/// Teardown still runs — a loop that failed mid-frame still holds a device and a
/// window.
///
/// # Errors
///
/// The game's error, from the frame that failed or from teardown.
pub fn drive<L: GameLoop>(mut engine: L) -> Result<L::Summary, L::Error> {
    let outcome = loop {
        match engine.frame() {
            Ok(Flow::Continue) => {}
            Ok(Flow::Stop(reason)) => break Ok(reason),
            Err(error) => break Err(error),
        }
    };
    match outcome {
        Ok(reason) => engine.finish(reason),
        Err(error) => {
            if let Err(teardown) = engine.finish(ExitReason::Failed) {
                log::error!("teardown after a failed frame also failed: {teardown}");
            }
            Err(error)
        }
    }
}

/// Presented frames, the budget they are counted against, and the guard that
/// makes the budget reachable.
///
/// The three belong together because the third exists only for the first two. A
/// budget counts **presented** frames, so a swapchain that is permanently
/// suboptimal — or permanently out of date — would reconfigure forever, never
/// present, and `--frames N` would never terminate. See
/// [`MAX_CONSECUTIVE_RECONFIGURES`].
#[derive(Clone, Copy, Debug)]
pub struct FrameBudget {
    presented: u64,
    budget: Option<u64>,
    reconfigures_in_a_row: u32,
}

impl FrameBudget {
    /// A budget of `Some(n)` frames, or `None` to run until something else
    /// stops the loop.
    #[must_use]
    pub const fn new(budget: Option<u64>) -> Self {
        Self {
            presented: 0,
            budget,
            reconfigures_in_a_row: 0,
        }
    }

    /// Whether the loop should stop before doing any more work this frame.
    #[must_use]
    pub const fn is_spent(&self) -> bool {
        match self.budget {
            Some(budget) => self.presented >= budget,
            None => false,
        }
    }

    /// Records what one frame did.
    ///
    /// # Errors
    ///
    /// [`LoopError::NeverPresented`] once [`MAX_CONSECUTIVE_RECONFIGURES`]
    /// frames in a row have failed to present. Four seconds of 60 Hz
    /// reconfiguring is far past "a resize storm" and squarely in "this surface
    /// will never present". A [`FrameOutcome::Held`] frame counts toward
    /// neither that streak nor the budget.
    pub fn record<G>(&mut self, outcome: FrameOutcome) -> Result<(), LoopError<G>> {
        match outcome {
            FrameOutcome::Presented => {
                self.presented += 1;
                self.reconfigures_in_a_row = 0;
            }
            FrameOutcome::Reconfigured => {
                self.reconfigures_in_a_row += 1;
                if self.reconfigures_in_a_row >= MAX_CONSECUTIVE_RECONFIGURES {
                    return Err(LoopError::NeverPresented);
                }
            }
            // **Neither presented nor failed.** The window system has not
            // asked for the frame, and a window that is not shown waits here
            // for as long as it stays hidden — no evidence against the
            // surface, so the streak above neither grows nor resets.
            FrameOutcome::Held => {}
        }
        Ok(())
    }

    /// How many frames have actually reached the screen.
    #[must_use]
    pub const fn presented(&self) -> u64 {
        self.presented
    }
}

/// Releases every held key, then pauses.
///
/// **The release is the load-bearing half.** A window that loses focus mid-input
/// leaves the game holding whatever was down — and a game that resumes still
/// believing the key is held flies into the wall until the player taps it again.
/// The keys go out as real release events, through the same path a player's
/// would take, so the action map's edges resolve exactly as they always do.
///
/// Idempotent on the pause: a batch carrying two focus losses logs once.
pub fn lose_focus(
    held: &mut Vec<crcbl_core::input::KeyCode>,
    paused: &mut bool,
    mut release: impl FnMut(crcbl_core::input::KeyCode),
) {
    for key in held.drain(..) {
        release(key);
    }
    if !*paused {
        *paused = true;
        log::info!("paused: input focus lost");
    }
}

/// Drains the fixed-step accumulator, and returns how many ticks ran.
///
/// The loop body every sample wrote out, with the game's own tick as the
/// closure. Zero when `paused`, because a paused frame **keeps the clock and
/// throws the ticks away**.
///
/// # Why a paused frame still drains
///
/// The three candidates differ only after a long pause, and only one resumes
/// without a lurch:
///
/// * *Stop calling `update`.* [`crcbl_core::FrameClock::update`] measures
///   `now - last_update`, so the first update after the pause covers the whole
///   of it. The catch-up cap discards the rest, so resuming spends one frame
///   running the cap's worth of simulation and the dropped-tick count climbs by
///   however long the player was away.
/// * *Update but do not drain.* The accumulator saturates at the same cap, so
///   resuming runs the same burst in one frame. No better.
/// * *Update and drain.* The accumulator holds only the sub-tick remainder when
///   the game resumes, so the first live frame runs the one tick it is owed.
///   This one.
///
/// Draining also keeps `render_dt` real while paused, which is what the debug
/// overlay records — a pause that froze the clock would show the frame graph
/// flatlining at whatever it read when Escape was pressed.
pub fn run_ticks(clock: &mut crcbl_core::FrameClock, paused: bool, mut tick: impl FnMut()) -> u64 {
    if paused {
        while clock.consume_tick() {}
        return 0;
    }
    let mut ran = 0;
    while clock.consume_tick() {
        ran += 1;
        tick();
    }
    ran
}

/// Whether a heartbeat that beats every `every` ticks beats on tick `ticks`.
///
/// The cadence gate every sample's heartbeat had spelled for itself, and it is
/// one rule rather than one per sample: the **value** stays each sample's own
/// `HEARTBEAT_TICKS` — a second of simulated time at the default rate for most
/// of them, faster in `apps/sparks` and `apps/shard` because what they report
/// moves faster — and so does the line, which is the whole of what a sample's
/// heartbeat is about.
///
/// **Tick zero is a beat.** A fixture that has ticked nowhere logs its opening
/// reading, which is what a browser gate reads to tell a page that booted from
/// one that did not — `apps/alcove`'s `the_heartbeat_names_the_view_the_frame_draws`
/// rests on it. The samples whose counter reaches the heartbeat as a
/// `Stats` snapshot pair this with a `ticks == 0` guard of their own, because
/// for them a zero means the snapshot has not been taken yet rather than that
/// the run has just started.
#[must_use]
pub const fn heartbeat_due(ticks: u64, every: u64) -> bool {
    ticks.is_multiple_of(every)
}

/// The loop's fullscreen request, and whether the window system agreed.
///
/// All five samples carried a `mode_honoured` bool and the same three methods
/// beside it. Every one of them talks only to the shell, which is what makes
/// this the last piece of the loop that extracts without a game type anywhere
/// near it.
#[derive(Clone, Copy, Debug, Default)]
pub struct ModeRequest {
    honoured: bool,
    /// The last mode [`check`](Self::check) saw the window actually in.
    ///
    /// Kept for one reason: [`mode_at_exit`](Self::mode_at_exit), because by
    /// the time a run that ended in a close request builds its summary the
    /// window is gone and there is nothing left to read.
    seen: DisplayMode,
}

impl ModeRequest {
    /// A loop that has asked for nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            honoured: false,
            seen: DisplayMode::Windowed,
        }
    }

    /// The mode the window system actually has the window in, or `None` when
    /// there is no window to read.
    ///
    /// **Not the one that was last asked for.** A summary that reported the
    /// request would say "borderless" for every compositor that refused, which
    /// is the difference this whole type exists to keep visible.
    ///
    /// `None` is the honest answer for a window that is gone: a caller with
    /// nothing to read must not be handed an invented `Windowed`, because it
    /// reads exactly like the truth. [`mode_at_exit`](Self::mode_at_exit) is the
    /// caller that wants a *mode* for a run that ended, and it keeps the last
    /// mode the window was seen in rather than inventing one.
    pub fn mode<S: Shell + ?Sized>(shell: &S, window: WindowId) -> Option<DisplayMode> {
        shell
            .window_state(window)
            .ok()
            .map(|state| state.effective_mode().unwrap_or(state.requested_mode))
    }

    /// Asks for the opposite of whatever the window is in now.
    ///
    /// Read back rather than remembered: a loop that tracked its own idea of
    /// fullscreen would invert a state the compositor never entered, and the
    /// key would then do nothing every other press.
    ///
    /// # Errors
    ///
    /// [`ShellError`] if the shell refused the request outright. A shell that
    /// accepts it and then does not honour it is not an error — see
    /// [`Self::check`].
    pub fn toggle<S: Shell + ?Sized>(shell: &mut S, window: WindowId) -> Result<(), ShellError> {
        let target = if Self::mode(shell, window)
            .expect("toggle is only ever called on a window the loop owns")
            .is_borderless()
        {
            DisplayMode::Windowed
        } else {
            DisplayMode::Borderless { monitor: None }
        };
        shell.set_mode(window, target)?;
        log::info!("shell: asked for {target}");
        Ok(())
    }

    /// The mode to report for a run that has **ended**.
    ///
    /// [`mode`](Self::mode) reads the window and answers `None` when there is no
    /// window to read — which is every run a player ended by closing the window,
    /// because accepting a close destroys it before teardown gets to ask. A
    /// summary that unwrapped that `None` into a `Windowed` would say "windowed"
    /// for a session that spent all of itself fullscreen, in the same words a
    /// genuinely windowed run uses, so nothing downstream could tell the two
    /// apart.
    ///
    /// So this prefers the live answer and falls back to the last one
    /// [`check`](Self::check) saw. A loop that never called `check` reports
    /// `Windowed`, which is what it started in and all it ever knew.
    #[must_use]
    pub fn mode_at_exit<S: Shell + ?Sized>(&self, shell: &S, window: WindowId) -> DisplayMode {
        shell.window_state(window).map_or(self.seen, |state| {
            state.effective_mode().unwrap_or(state.requested_mode)
        })
    }

    /// Whether the window system was last seen honouring what was asked for.
    ///
    /// Updated by [`Self::check`], so it is a *report* rather than a request —
    /// which is the distinction each sample's
    /// `fullscreen_is_requested_and_the_refusal_is_reported` asserts.
    #[must_use]
    pub const fn honoured(self) -> bool {
        self.honoured
    }

    /// Logs the moment the window system stops agreeing with the request.
    ///
    /// Once per transition, not once per frame: a backend that cannot do
    /// fullscreen at all — the browser without a shim that calls
    /// `requestFullscreen`, a tiling window manager — would otherwise print a
    /// line every frame forever.
    pub fn check<S: Shell + ?Sized>(&mut self, shell: &S, window: WindowId) {
        let Ok(state) = shell.window_state(window) else {
            return;
        };
        // Defensive, and currently untested because it makes no difference:
        // an unconfigured window has no effective mode, so
        // `mode_request_honoured` is already false and matches the initial
        // state. It is here for a backend that unconfigures a window that was
        // configured, which none of ours does.
        if !state.is_configured() {
            return;
        }
        // Recorded on every call, not only on a transition: the mode can change
        // while `honoured` stays true — borderless back to windowed is two
        // honoured states — and the early return below would skip it.
        self.seen = state.effective_mode().unwrap_or(state.requested_mode);
        let honoured = state.mode_request_honoured();
        if honoured == self.honoured {
            return;
        }
        self.honoured = honoured;
        if honoured {
            log::info!("shell: the window is {}", state.requested_mode);
        } else {
            log::warn!(
                "shell: asked for {} and got {}",
                state.requested_mode,
                Self::mode(shell, window).expect("check just read this window's state"),
            );
        }
    }
}

/// Whether a shell reporting `caps` can honour `mode`.
///
/// [`PointerMode::required_cap`] is the whole answer for every mode but the
/// lock, where it is half of one:
/// [`POINTER_LOCK`](crcbl_shell::ShellCaps::POINTER_LOCK) alone gets a backend
/// that pins the pointer and then reports no relative motion, so the cursor
/// disappears and the camera never turns.
/// [`ShellCaps::has_mouselook`](crcbl_shell::ShellCaps::has_mouselook) is the
/// pair, and it exists for exactly this check.
const fn can_honour(caps: crcbl_shell::ShellCaps, mode: PointerMode) -> bool {
    match mode {
        PointerMode::Locked => caps.has_mouselook(),
        other => caps.contains(other.required_cap()),
    }
}

/// Everything the loop remembers about the pointer between frames.
///
/// Two fields that every sample carried separately and resolved by hand: where
/// the cursor was left, and whether its button is still down. Both are needed
/// *across* frames, because pointer motion and button events arrive separately
/// and a click carries a position only on some backends.
///
/// [`Self::pending`] starts a batch from the remembered position and
/// [`Self::resolve`] folds the batch back in, so the rule below lives in one
/// place rather than five.
#[derive(Clone, Copy, Debug, Default)]
pub struct PointerCapture {
    at: Option<glam::Vec2>,
    held: bool,
}

impl PointerCapture {
    /// A pointer that has never been in the window.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            at: None,
            held: false,
        }
    }

    /// Starts a pump batch from where the last frame left the cursor.
    ///
    /// A batch with no pointer event in it has not moved the cursor, and a menu
    /// whose hover state reset every still frame would flicker.
    #[must_use]
    pub fn pending(self) -> Pending {
        Pending::carrying(self.at)
    }

    /// Folds `pending` in and answers what the UI should be asked this frame.
    ///
    /// **`down` must be false on the frame the button came up**, or
    /// `UiState::interact` latches the capture and fires it in the same call —
    /// and a press that started in the corner of the screen would be credited to
    /// whatever the cursor was over at release, which is the exact bug press
    /// capture exists to prevent.
    ///
    /// **Except when the press also arrived this frame:** a click faster than a
    /// frame is one event pair, and it must latch and fire together or a quick
    /// tap does nothing.
    pub fn resolve(&mut self, pending: &Pending) -> crcbl_ui::PointerInput {
        self.at = pending.pointer;
        if pending.pointer_pressed {
            self.held = true;
        }
        let down = pending.pointer_pressed || (self.held && !pending.pointer_released);
        if pending.pointer_released {
            self.held = false;
        }
        crcbl_ui::PointerInput {
            // A pointer that has never been in the window is nowhere, not at the
            // origin — which is a real pixel, inside the HUD.
            pos: self.at.unwrap_or(glam::Vec2::splat(f32::NEG_INFINITY)),
            down,
            released: pending.pointer_released,
            // An edge, and nothing captures it, so it needs none of the
            // primary button's held state: any press this batch carried.
            secondary_pressed: pending.buttons.iter().any(|&(button, pressed)| {
                pressed && button == crcbl_core::input::PointerButton::Right
            }),
        }
    }

    /// Where the cursor was last seen, if it has ever been in the window.
    #[must_use]
    pub const fn at(self) -> Option<glam::Vec2> {
        self.at
    }
}

/// One frame's worth of pointer, as the *game* sees it.
///
/// The pointer's half of [`HostedGame::key_event`], and it is not a `ShellEvent`
/// for the same reason that one is not: what reaches the game is what the menu
/// and the loop did not claim, in the units a game can bind to.
///
/// **The position is normalised to the surface**, −1 at one edge and +1 at the
/// other, +X right and **+Y up**. Framebuffer pixels are the loop's business: a
/// game handed them would redo the DPI arithmetic the windowing layer already
/// did, once per sample, and get it wrong on the displays nobody develops on. A
/// game still owns the step from the surface to its own world — a camera's half
/// width is not the loop's to know.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerUpdate {
    /// Where the pointer moved to this frame, or `None` on a frame it did not
    /// move.
    ///
    /// **A pointer that leaves the window reports `None` too**, rather than a
    /// last position or a recentring: leaving is not a command, and a game that
    /// was told "the pointer is now nowhere" has no better answer than the one
    /// it already had. [`crcbl_input::Binding::PointerPosition`] holds the last
    /// position for exactly this reason.
    pub at: Option<glam::Vec2>,
    /// How far the pointer travelled this frame, in **framebuffer pixels**, Y
    /// down — or `None` on a frame it did not move.
    ///
    /// # Pixels, in a struct whose other position is normalised
    ///
    /// [`at`](Self::at) is resolution-independent because a *place* on the
    /// surface is; a *distance the hand moved* is not. Normalising it would
    /// divide X by the width and Y by the height, so the same diagonal flick
    /// would come out at two different angles depending on the window's aspect,
    /// and every consumer would immediately multiply the aspect back in. The
    /// shell reports it in pixels ([`ShellEvent::PointerMotion`]'s `raw_delta`),
    /// [`TouchUpdate::pixels`] hands a contact back in the same space, and a
    /// gesture measured against the window's height is what every DCC
    /// application means by "a drag across the viewport".
    ///
    /// # It is not the difference of `at`, and must not be replaced by one
    ///
    /// See [`Pending::motion`]: an absolute position is clamped at the edge of
    /// the display and carries pointer acceleration, and under
    /// [`PointerMode::Locked`] there is none at all. A frame under a lock
    /// therefore reports `at: None` and a `motion`
    /// — and is delivered, which is why the loop dispatches on this field too.
    pub motion: Option<glam::Vec2>,
    /// The primary button went down this frame, over no menu.
    pub pressed: bool,
    /// …and came up.
    pub released: bool,
}

impl PointerUpdate {
    /// Where this pointer is in **framebuffer pixels**, Y down from the top-left,
    /// or `None` when this update carries no absolute position.
    ///
    /// The conversion is the loop's inverse normalisation, with the same Y flip
    /// as [`TouchUpdate::pixels`].
    /// [`motion`](Self::motion) is unrelated: it measures relative travel in
    /// pixels and can arrive while a locked pointer has no absolute position.
    #[must_use]
    pub fn pixels(&self, extent: (u32, u32)) -> Option<glam::Vec2> {
        self.at.map(|at| surface_pixels(at, extent))
    }
}

/// One contact, as the *game* sees it.
///
/// [`PointerUpdate`]'s counterpart for a finger, in the same normalised surface
/// coordinates and for the same reason: −1 at one edge and +1 at the other, +X
/// right and +Y up.
///
/// # What a consumer may rely on
///
/// * A [`Began`](crcbl_core::input::TouchPhase::Began) arrives before anything
///   else for a [`contact`](Self::contact), and an
///   [`Ended`](crcbl_core::input::TouchPhase::Ended) or
///   [`Cancelled`](crcbl_core::input::TouchPhase::Cancelled) is the last. After
///   that the id may name a different finger, so state keyed on it must go.
/// * Two contacts that are down at the same time never share an id.
/// * **A held contact is cancelled if the window loses focus**, exactly as held
///   keys are released and a held pointer button comes up. No platform sends
///   that one, and without it a finger on a stick keeps holding it after the
///   player has alt-tabbed away.
///
/// And the one it must not: there is **no** guarantee that a contact still down
/// produces an event on every frame. A finger resting on the glass moves
/// nothing, so a game that reads a stick's value only on the frames a contact
/// reports must hold the value between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchUpdate {
    /// Which finger.
    pub contact: crcbl_core::input::ContactId,
    /// What it just did.
    ///
    /// [`Cancelled`](crcbl_core::input::TouchPhase::Cancelled) is not a quiet
    /// [`Ended`](crcbl_core::input::TouchPhase::Ended): the system took the
    /// gesture away rather than the player finishing it, so a tap must not fire
    /// and a drag must go back where it started.
    pub phase: crcbl_core::input::TouchPhase,
    /// Where it is, normalised to the surface.
    ///
    /// Present on every phase, including the two that end a contact — the
    /// platform reports where the finger was when it went, and a control that
    /// needs to know where a drag finished cannot ask afterwards.
    pub at: glam::Vec2,
}

impl TouchUpdate {
    /// Where this contact is in **framebuffer pixels**, Y down from the
    /// top-left.
    ///
    /// The one thing a normalised position cannot do is hit-test a widget: an
    /// on-screen control is laid out in the same pixels the [`DrawList`] it
    /// draws into uses, and a circle in normalised coordinates is an ellipse on
    /// a surface that is not square. So the conversion back lives here, beside
    /// the one that got us here, rather than in each game that grows a control —
    /// two halves of one convention, and
    /// `contacts_and_pointers_survive_the_round_trip_through_the_surface` holds
    /// them together.
    ///
    /// [`DrawList`]: crcbl_ui::draw_list::DrawList
    #[must_use]
    pub fn pixels(&self, extent: (u32, u32)) -> glam::Vec2 {
        surface_pixels(self.at, extent)
    }
}

/// The −1…1 a game binds against back to framebuffer pixels, Y down from the
/// top-left — [`normalised`] undone.
///
/// Shared by [`TouchUpdate::pixels`] and by [`pause`], which hit-tests the
/// *pointer* against a rectangle laid out in the same pixels a
/// [`DrawList`](crcbl_ui::draw_list::DrawList) uses.
fn surface_pixels(at: glam::Vec2, extent: (u32, u32)) -> glam::Vec2 {
    let width = extent.0.max(1) as f32;
    let height = extent.1.max(1) as f32;
    glam::Vec2::new(
        (at.x + 1.0) * 0.5 * width,
        // The Y flip `normalised` applied, undone.
        (1.0 - at.y) * 0.5 * height,
    )
}

/// `extent` window pixels in logical pixels at `scale` window pixels per
/// logical pixel, each axis rounded to the nearest whole pixel: the layouts it
/// feeds take whole pixels, and the rounding moves an edge by under one
/// logical pixel. At a scale of one it is `extent` exactly.
fn logical_extent(extent: (u32, u32), scale: f32) -> (u32, u32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a window's pixel count over a positive scale, well inside both types"
    )]
    let logical = |pixels: u32| (pixels as f32 / scale).round() as u32;
    (logical(extent.0), logical(extent.1))
}

/// Framebuffer pixels to the −1…1 the game binds against, +Y up.
fn normalised(point: glam::Vec2, extent: (u32, u32)) -> glam::Vec2 {
    let width = extent.0.max(1) as f32;
    let height = extent.1.max(1) as f32;
    glam::Vec2::new(
        point.x / width * 2.0 - 1.0,
        // Window pixels count down from the top and every game's world counts
        // up, so the flip belongs here rather than in each game's sign that
        // nobody can justify from the call site.
        1.0 - point.y / height * 2.0,
    )
}

/// What firing a menu button asks the loop to do.
///
/// An action rather than a key: a button that "pressed Space" would be a menu
/// re-entering its own input path, and the loop would have to tell a synthesised
/// key from a real one.
///
/// Three of them are the **loop's** and mean the same thing in every game —
/// un-pause, toggle fullscreen, toggle the debug panel, which are the three
/// reserved keys' menu equivalents. `G` is whatever else this game's menus
/// offer, and is where "serve the ball", "flap" or "take the second upgrade"
/// live. Same shape as [`LoopError`], for the same reason: the shared part is
/// genuinely shared and the rest genuinely is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction<G> {
    /// Un-pause. See [`PAUSE_KEY`].
    Resume,
    /// Toggle borderless fullscreen. See [`FULLSCREEN_KEY`].
    Fullscreen,
    /// Toggle the debug panel. See [`DEBUG_OVERLAY_KEY`].
    DebugOverlay,
    /// Something only this game's menus do.
    Game(G),
}

/// The [`WidgetId`](crcbl_ui::WidgetId) carrying [`MenuAction::Resume`].
///
/// The loop's three actions have **fixed** ids, because the loop has to
/// recognise them in a layout it did not build. Written out rather than derived
/// from a discriminant, so that inserting a variant cannot silently re-point
/// every button in every sample.
pub const RESUME_ID: crcbl_ui::WidgetId = 1;

/// The id carrying [`MenuAction::Fullscreen`]. See [`RESUME_ID`].
pub const FULLSCREEN_ID: crcbl_ui::WidgetId = 2;

/// The id carrying [`MenuAction::DebugOverlay`]. See [`RESUME_ID`].
pub const DEBUG_OVERLAY_ID: crcbl_ui::WidgetId = 3;

/// The first id a game may use for an action of its own.
///
/// Everything below it is reserved. A game that numbered its own buttons from
/// one would collide with [`RESUME_ID`], and the symptom would be a button that
/// un-pauses instead of doing what its label says — which is why
/// [`MenuAction::from_id`] refuses a reserved id it was not given by the engine
/// rather than trusting the caller.
pub const FIRST_GAME_ID: crcbl_ui::WidgetId = 16;

impl<G> MenuAction<G> {
    /// The id this action is carried by, given the game's own numbering.
    ///
    /// # Panics
    ///
    /// If `game_id` returns a reserved id — below [`FIRST_GAME_ID`] — because
    /// that is a numbering bug that would otherwise show up as the wrong button
    /// firing.
    pub fn id(&self, game_id: impl FnOnce(&G) -> crcbl_ui::WidgetId) -> crcbl_ui::WidgetId {
        match self {
            Self::Resume => RESUME_ID,
            Self::Fullscreen => FULLSCREEN_ID,
            Self::DebugOverlay => DEBUG_OVERLAY_ID,
            Self::Game(game) => {
                let id = game_id(game);
                assert!(
                    id >= FIRST_GAME_ID,
                    "a game action claimed the reserved id {id}; \
                     game ids start at {FIRST_GAME_ID}",
                );
                id
            }
        }
    }

    /// The action an id names, asking `game` only about ids the loop does not
    /// own.
    ///
    /// `None` for an id from another menu system entirely, which is what makes
    /// it safe to point at a layout the loop did not build.
    pub fn from_id(
        id: crcbl_ui::WidgetId,
        game: impl FnOnce(crcbl_ui::WidgetId) -> Option<G>,
    ) -> Option<Self> {
        match id {
            RESUME_ID => Some(Self::Resume),
            FULLSCREEN_ID => Some(Self::Fullscreen),
            DEBUG_OVERLAY_ID => Some(Self::DebugOverlay),
            _ if id < FIRST_GAME_ID => None,
            _ => game(id).map(Self::Game),
        }
    }
}

/// The menu's half of a pump batch, and the held-key bookkeeping beside it.
///
/// Built for one pump and read after it. What [`Pending`] is to the window, this
/// is to the menu: the sample's closure asks it about each event, and what comes
/// back is the key the *game* should see — `None` for one the menu took.
///
/// # Driven through the `ui` context
///
/// Every key goes into the loop's own [`menu_actions`] map, which has
/// [`crate::input::ui::CONTEXT`] pushed while a menu is showing and popped
/// otherwise, and the menu moves on what [`crate::ui_nav::nav_input`] reads out
/// of it: a step for the selection or a value row, accept for the press, and
/// the accept action's release for the commit. So the context stack decides
/// what the menu hears, which gives it two guarantees the raw keys never
/// had:
///
/// * **A key held into a menu is withheld from it.** Holding Down to walk
///   south as a level-up panel opens does not also walk the panel's
///   selection, and an Enter held from the game does not commit a row when it
///   comes up — the map withholds a held key whose owner the push changed.
/// * **A held step repeats on [`crate::input::Repeat::UI`]'s schedule**, on the
///   frame clock, rather than at whatever rate the platform repeats a key.
///
/// The map is ticked once a frame with the time since the last one, and its
/// edges are also cleared before each key, so every press in a batch is a step
/// of its own: a browser frame that carries two taps of Down moves two rows.
///
/// # Why the widget id and not the game's action
///
/// [`Self::activated`] is a [`crcbl_ui::WidgetId`], because mapping one to a game's own
/// `MenuAction` is the game's business and is the only part of this that ever
/// differed. The engine does not learn what `RESUME` means.
#[derive(Debug)]
pub struct MenuPump<'a, K> {
    menus: &'a mut crcbl_ui::menu::MenuSet<K>,
    /// The confirm prompt, when one is waiting: drawn over the game's menu, so
    /// it takes the navigation the game's menu would have had. See
    /// [`confirm`].
    prompt: Option<&'a mut crcbl_ui::menu::MenuSet<confirm::Shown>>,
    held: &'a mut Vec<crcbl_core::input::KeyCode>,
    actions: &'a mut crate::input::ActionMap,
    showing: bool,
    console: bool,
    /// The widget the commit key released over, if any.
    ///
    /// Set on **release**, not press, so the pressed frame of the skin is on
    /// screen for as long as the key is held.
    pub activated: Option<crcbl_ui::WidgetId>,
    /// Whether [`PAUSE_BUTTON`] went down during this batch.
    pub pause: bool,
    /// Whether [`crate::input::ui::BACK`] went down during this batch while a
    /// menu had input.
    pub back: bool,
}

impl<'a, K: Copy + Eq> MenuPump<'a, K> {
    /// Starts a batch: puts the `ui` context on `actions`' stack if the loop's
    /// own UI is showing and takes it off if not, advances the map by `dt`
    /// seconds — the frame that just ended — and applies any repeat that fell
    /// due.
    ///
    /// `showing` is whether a menu was on screen and `console` whether the
    /// debug console's panel was up, both **before** this pump — last frame's,
    /// deliberately. The pump runs before this frame's state is known, and the
    /// panel the player is pressing keys at is the one that was on screen when
    /// they pressed them. `actions` is the loop's [`menu_actions`] map, kept
    /// between batches.
    ///
    /// # The console is over the menu, and both are over the game
    ///
    /// The `ui` context is pushed while **either** panel has input, so the map
    /// tracks every key through a console that opens over a menu and back — and
    /// so the release of a key held into the console reaches the map, which is
    /// why the loop no longer has to let go of the menu's keys by hand when the
    /// console opens.
    ///
    /// The console is drawn over the menu, so it takes the input: with
    /// `console` set, the pump navigates nothing and every key is
    /// withheld from the game. That is where "the open console claims every key"
    /// lives now, and the keys still reach the map on their way past.
    pub fn new(
        menus: &'a mut crcbl_ui::menu::MenuSet<K>,
        held: &'a mut Vec<crcbl_core::input::KeyCode>,
        actions: &'a mut crate::input::ActionMap,
        showing: bool,
        console: bool,
        dt: f32,
    ) -> Self {
        Self::over_prompt(menus, None, held, actions, showing, console, dt)
    }

    /// [`new`](Self::new), with the loop's confirm prompt over the game's
    /// menu when `prompt` is `Some`.
    ///
    /// The prompt takes every step, accept and commit the game's menu would
    /// have had — it is drawn on top, and a key that walked the panel under it
    /// would move a selection the player cannot see. `showing` is the caller's
    /// to set for either panel.
    fn over_prompt(
        menus: &'a mut crcbl_ui::menu::MenuSet<K>,
        prompt: Option<&'a mut crcbl_ui::menu::MenuSet<confirm::Shown>>,
        held: &'a mut Vec<crcbl_core::input::KeyCode>,
        actions: &'a mut crate::input::ActionMap,
        showing: bool,
        console: bool,
        dt: f32,
    ) -> Self {
        let wants = showing || console;
        let pushed = actions.is_context_active(crate::input::ui::CONTEXT);
        let restacked = if wants && !pushed {
            actions.push_context(crate::input::ui::CONTEXT)
        } else if !wants && pushed {
            actions.pop_context(crate::input::ui::CONTEXT)
        } else {
            Ok(())
        };
        restacked.expect("the loop's map declares the ui context and nothing pushes over it");
        actions.begin_tick(dt);
        let mut pump = Self {
            menus,
            prompt,
            held,
            actions,
            showing,
            console,
            activated: None,
            pause: false,
            back: false,
        };
        pump.navigate();
        pump
    }

    /// Offers one pad event, in the order the pad source reported it.
    ///
    /// The pad's half of [`Self::observe`], on the same terms: the map's
    /// edges are cleared first, so every press in a batch is a step of its
    /// own, and the menu moves on what the `ui` actions did. **Nothing is
    /// claimed** — the event goes to the game as well, see
    /// [`HostedGame::gamepad_event`] — because a snapshot is a level for the
    /// whole pad and there is no single key in it to withhold.
    pub fn observe_pad(&mut self, event: &crate::input::GamepadEvent) {
        self.actions.begin_tick(0.0);
        self.actions.gamepad_event(event);
        self.pause |= self.actions.just_pressed(menu::PAUSE_ACTION);
        self.navigate();
    }

    /// Offers one event, and returns the key the game should be told about.
    ///
    /// `None` for anything that was not a key, or that the menu claimed.
    ///
    /// # A release the menu claims still reaches the game when the press did
    ///
    /// The held list is the keys the *game* has been told are down, so a menu
    /// key pressed before the menu opened is on it — and its release is
    /// forwarded even though the menu is claiming that key. Swallowing it
    /// leaves the game holding the key for good: level up with Down held, pick
    /// an upgrade, and the wizard keeps walking south with nothing pressed.
    ///
    /// The other direction has no such repair. A press the menu claimed never
    /// reaches the game, so it does not go on the list either, and its release
    /// is dropped like the press was — the game only ever sees matched pairs.
    pub fn observe(
        &mut self,
        event: &crcbl_shell::ShellEvent,
    ) -> Option<(crcbl_core::input::KeyCode, bool)> {
        let crcbl_shell::ShellEvent::Key {
            key_code: Some(code),
            state,
            repeat,
            ..
        } = event
        else {
            return None;
        };
        let code = *code;
        let pressed = matches!(state, crcbl_shell::ButtonState::Pressed);

        // The sideways keys are claimed only over a slider or a cycler row,
        // where the rest of the `ui` context's keys are claimed whenever a
        // panel is up. The asymmetry is what the games are already bound to:
        // `apps/asteroids` turns with Left and Right, and a menu that took them
        // from every panel would swallow the turn key of a game whose pause
        // menu is a list of buttons — which is every menu in this workspace
        // but one. A value row under the highlight is the case where the
        // player is aiming at the panel. Decided before the key moves anything.
        // The console is drawn over the menu and claims the lot: a game that
        // saw the letters being typed into the field would be played by the
        // console. Everything below still runs, so the map hears the key.
        let value_row = match &self.prompt {
            Some(prompt) => prompt.slider_highlighted() || prompt.cycler_highlighted(),
            None => self.menus.slider_highlighted() || self.menus.cycler_highlighted(),
        };
        let claimed = self.console
            || (self.showing
                && menu::menu_binds(self.actions, code)
                && (!menu::moves_sideways(self.actions, code) || value_row));

        // Fed whether or not the menu claims it, so the map knows every key
        // that is down when the context is next pushed — which is what
        // withholding one needs. A sideways key over a button row reaches the
        // map and the game both, and moves nothing on the panel.
        //
        // A press the shell does not mark as a repeat is a new press even if
        // the map still holds the key — a release it never delivered, or a
        // scripted tap with no release between — so the map is told the key
        // came up first, and a step or an accept fires for it as it always
        // did. The release lands before the edges are cleared, so it commits
        // nothing; and a key the platform really is holding arrives as
        // repeats, which stay withheld.
        if pressed && !repeat {
            self.actions.key_event(code, false);
        }
        self.actions.begin_tick(0.0);
        self.actions.key_event(code, pressed);
        self.navigate();

        if pressed {
            if claimed {
                return None;
            }
            if !self.held.contains(&code) {
                self.held.push(code);
            }
            return Some((code, true));
        }

        let was_held = self.held.contains(&code);
        self.held.retain(|key| *key != code);
        (!claimed || was_held).then_some((code, false))
    }

    /// Moves the menu on what the map's `ui` actions did since its edges were
    /// last cleared.
    ///
    /// **Nothing at all while the console is up.** The panel is drawn over the
    /// menu and owns the input, so a line typed at it must not also walk the
    /// selection of the panel behind it. The map is still fed — see
    /// [`MenuPump::new`] — so the edges this frame drops are edges the map
    /// itself has seen come and go.
    fn navigate(&mut self) {
        if self.console {
            return;
        }
        let nav = crate::ui_nav::nav_input(self.actions);
        let commit = self.actions.just_released(crate::input::ui::ACCEPT);
        let activated = match self.prompt.as_deref_mut() {
            Some(prompt) => steer(prompt, &nav, commit),
            None => steer(self.menus, &nav, commit),
        };
        self.back |= nav.back;
        if commit {
            self.activated = activated;
        }
    }
}

/// One batch's navigation, applied to `menus`: the step, the press and — when
/// `commit` — the activation, whose id is the answer.
///
/// Generic so the game's menu and the loop's confirm prompt take the same
/// moves from the same keys.
fn steer<K: Copy + Eq>(
    menus: &mut crcbl_ui::menu::MenuSet<K>,
    nav: &crcbl_ui::tree::NavInput,
    commit: bool,
) -> Option<crcbl_ui::WidgetId> {
    match nav.direction {
        Some(crcbl_ui::tree::Direction::Up) => menus.select_previous(),
        Some(crcbl_ui::tree::Direction::Down) => menus.select_next(),
        // The return value is "a handle moved", which is a fact about the
        // end of the groove rather than about the key: the key is claimed
        // either way, or a player holding Right at the top of a slider
        // would start driving the game behind the panel. One of the two
        // nudges is always a no-op, since a row is one kind.
        Some(crcbl_ui::tree::Direction::Left) => {
            menus.nudge_slider(false);
            menus.nudge_cycler(false);
        }
        Some(crcbl_ui::tree::Direction::Right) => {
            menus.nudge_slider(true);
            menus.nudge_cycler(true);
        }
        None => {}
    }
    if nav.accept {
        menus.press(true);
    }
    if commit { menus.activate() } else { None }
}

/// Why a loop stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitReason {
    /// The frame budget ran out. The only way a headless run ends.
    FrameBudget,
    /// The window system asked the window to close and it was allowed to.
    CloseRequested,
    /// The window went away without asking.
    WindowDestroyed,
    /// A frame failed. The loop stopped, and teardown still ran.
    Failed,
    /// The debug console's `quit` command asked the run to stop.
    ///
    /// A reason of its own rather than [`CloseRequested`](Self::CloseRequested),
    /// which is the window system's ask: the window is still there and still
    /// needs destroying, and a summary that reported a typed `quit` as a title
    /// bar click would be describing something that did not happen.
    Quit,
}

impl ExitReason {
    /// Whether the window still exists and therefore still needs destroying.
    #[must_use]
    pub const fn window_survives(self) -> bool {
        !matches!(self, Self::CloseRequested | Self::WindowDestroyed)
    }
}

/// What one turn of a loop decided about the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Keep going.
    Continue,
    /// Stop, for this reason.
    Stop(ExitReason),
}

// ---------------------------------------------------------------------------
// Window bring-up
// ---------------------------------------------------------------------------

pub use crcbl_app::window::{CONFIGURE_TIMEOUT, ConfigureError, wait_for_configure};

/// Logs the backend, puts the shell's event clock on the engine's, and creates
/// the window: [`crcbl_app::window::open_window`] with `clock_source`'s elapsed
/// time, which is the whole of what it needs from the engine's clock.
///
/// # Errors
///
/// [`ShellError`] if the shell refused the window.
pub fn open_window<S: Shell + ?Sized>(
    shell: &mut S,
    clock_source: &Clock,
    desc: &crcbl_shell::WindowDesc<'_>,
) -> Result<WindowId, ShellError> {
    crcbl_app::window::open_window(shell, clock_source.elapsed(), desc)
}

/// Opens the shell a run wants: the headless backend, or whatever this
/// platform has.
///
/// Six samples wrote this out, and each one that got the error mapping wrong
/// got it wrong invisibly — the two arms take the *same* [`ShellError`] and
/// differ only in which variant they wrap it in, and only
/// [`LoopError::NoWindowSystem`] carries the hint telling a user that
/// `--headless` runs everywhere. Wrapping a failed `open()` as
/// [`LoopError::Shell`] loses that hint and nothing else changes, so nothing
/// would have caught it.
///
/// **Headless is asked for by name, never reached by fallback.** The registry
/// deliberately refuses to auto-select it, because a run that silently had no
/// window would look like a hang rather than like a choice.
///
/// Generic over the game's error only, because
/// [`LoopError`] already is: every sample's error type is an alias for
/// `LoopError<TheirGameError>`, so there is no per-game enum to convert
/// through.
///
/// # Errors
///
/// [`LoopError::Shell`] if the headless backend refused, and
/// [`LoopError::NoWindowSystem`] if no platform backend could be opened.
pub fn open_shell<G>(headless: bool) -> Result<Box<dyn Shell>, LoopError<G>> {
    if headless {
        crcbl_shell::open_backend(crcbl_shell::ShellBackend::Headless).map_err(LoopError::Shell)
    } else {
        crcbl_shell::open().map_err(LoopError::NoWindowSystem)
    }
}

/// What a window asks the compositor for when nothing named a size.
///
/// A window system is free to refuse it. Every sample and the `crcbl new`
/// scaffold ask for this, and the headless offscreen ring renders at exactly
/// the extent that was asked for, which is what makes a scale measurement
/// reproducible across the two.
pub const DEFAULT_WINDOW_SIZE: crcbl_shell::LogicalSize =
    crcbl_shell::LogicalSize::new(960.0, 720.0);

/// The size to put in a [`WindowDesc`](crcbl_shell::WindowDesc), given what
/// `--size` asked for.
///
/// **`--size` names pixels and a window request is logical**, so the two are
/// not the same number on a scaled display. Converting at scale 1 is what makes
/// them agree: it is the extent the headless offscreen ring renders at, so a
/// windowed run and a headless one frame the same scene.
///
/// One line, and it is here rather than in each game because both halves of it
/// — the fallback and the scale-1 rule — were written out in every `app.rs` and
/// in the scaffold, and only the scaffold had given the fallback a name.
#[must_use]
pub fn requested_window_size(size: Option<crcbl_shell::PhysicalSize>) -> crcbl_shell::LogicalSize {
    size.map_or(DEFAULT_WINDOW_SIZE, |size| size.to_logical(1.0))
}

/// Answers a close request with "yes", and closes the window whether or not a
/// request is still outstanding.
///
/// A close request is a question. A game asks the player about unsaved progress
/// here; a sample has none.
///
/// **Quitting is idempotent.** A loop that coalesces a batch's events can see a
/// close after the request it came from has been answered — a compositor that
/// sent it twice, or a window whose request was replied to before the flag was
/// read — and [`Shell::reply_close_request`] refuses a reply to a question
/// nobody is asking, which is right for a caller answering a real one. So an
/// outstanding request is replied to, a window with none is destroyed outright
/// (the decision to quit stands either way), and a window already gone is
/// already closed.
///
/// # Errors
///
/// [`ShellError`] if the shell refused the reply or the destroy for any other
/// reason.
pub fn accept_close<S: Shell + ?Sized>(shell: &mut S, window: WindowId) -> Result<(), ShellError> {
    match shell.window_state(window) {
        Ok(state) if state.close_pending => shell.reply_close_request(window, CloseReply::Close),
        Ok(_) => shell.destroy_window(window),
        Err(ShellError::InvalidWindow { .. }) => Ok(()),
        Err(error) => Err(error),
    }
}

// ---------------------------------------------------------------------------
// Polled bring-up
// ---------------------------------------------------------------------------

/// The two questions anything holding a swapchain has to answer.
///
/// Split out because both halves of the engine ask them and neither is about
/// the other: [`PolledBoot`] resizes a swapchain that arrived at a stale extent,
/// and [`Loop`] resizes one the compositor just moved. Declaring them twice
/// would be two copies of the same contract on one type, which is where the two
/// drift apart.
pub trait GpuSurface {
    /// The extent the swapchain was actually created at.
    fn extent(&self) -> (u32, u32);

    /// Rebuilds the swapchain at a new size.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the swapchain could not be recreated.
    fn resize(&mut self, extent: (u32, u32)) -> Result<(), GpuError>;
}

/// A game's GPU bundle, opened without blocking on the device.
///
/// [`PolledBoot`] drives start-up for a caller that may not block —
/// a browser main thread resolves both of the things a blocking bring-up waits
/// for from inside the very event loop the wait would be sitting in — and this
/// plus [`GpuSurface`] is what it needs from whatever a game calls its `Gpu`.
///
/// Deliberately **not** implemented for [`GpuContext`]. A sample's `Gpu` is its
/// renderers and its atlas as well as the context, and the thing that has to
/// arrive before a loop can be assembled is the whole bundle.
pub trait PolledGpu: GpuSurface + Sized {
    /// The in-flight device request.
    type Pending;

    /// What this bundle needs at open that the engine has no way to know.
    ///
    /// **`()` for most games, and that is the point of it being an associated
    /// type rather than a parameter on the trait.** A bundle whose renderers
    /// are built out of content the game already holds — `apps/viewer` opens
    /// with the glTF document it is there to show — cannot be constructed from
    /// the window and the options alone, and before this existed the only way
    /// through was a default the engine could invent for it. A document has no
    /// default, so that route ended at "open with nothing resident and swap the
    /// real scene in afterwards", which builds a renderer twice at every
    /// start-up to work around a signature.
    ///
    /// Moved rather than borrowed, because the value has to outlive `request`
    /// and live in [`Self::Pending`] until the device arrives.
    type Context;

    /// Asks for a device and returns immediately.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if no backend could be opened at the requested extent.
    fn request<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        gpu: GpuOptions,
        context: Self::Context,
    ) -> Result<Self::Pending, GpuError>;

    /// `Ok(None)` means "not yet, poll again next frame".
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the device request failed.
    fn poll_pending(pending: &mut Self::Pending) -> Result<Option<Self>, GpuError>;
}

/// How far a [`PolledBoot`] has got.
enum BootStage<G: PolledGpu> {
    /// The window has no size yet. On every platform this is the compositor's
    /// answer to `create_window`; in a browser it is the shim's first resize,
    /// from initial layout.
    Configure,
    /// A device has been requested and has not arrived.
    Device { pending: G::Pending },
    /// The parts have been handed over, or a step failed.
    Done,
}

/// Everything a loop needs, once start-up has finished.
///
/// The engine stops here rather than building the loop itself: assembling one is
/// the game's, and a `Loop` type parameter would drag its `Options` and its
/// error type in behind it for no gain.
///
/// # A long load before the first frame
///
/// Whatever a game loads between here and [`Loop::new`] runs on the thread
/// that owns the window, with nothing pumping it, and a desktop that hears
/// nothing from a window for a few seconds marks it hung — Windows ghosts it
/// as "Not Responding". Such a load calls [`Shell::keep_alive`] on
/// [`shell`](Self::shell) a few times a second. Nothing it sees is lost: input
/// and a close request made during the load are kept for the first frame's
/// pump.
#[derive(Debug)]
pub struct Booted<S: Shell + ?Sized, G> {
    /// The shell the window belongs to.
    pub shell: Box<S>,
    /// The one window.
    pub window: WindowId,
    /// The opened GPU bundle.
    pub gpu: G,
    /// The clock the caller handed to [`PolledBoot::request`].
    pub clock_source: Clock,
    /// Shell events observed during start-up, to be added to the loop's count.
    pub events: u64,
}

/// Start-up with the waits turned inside out, one poll per frame.
///
/// A blocking bring-up waits twice — once in [`wait_for_configure`] and once
/// inside the device request — and a browser main thread may do neither. This is
/// the same sequence driven by an outer loop that can be
/// `requestAnimationFrame`.
///
/// It is deliberately **not** the native path's implementation. A native loop
/// keeps its blocking waits because there they are the honest shape and their
/// timeouts are real diagnostics; what the two share is everything after the
/// waiting, which is the game's `assemble`.
pub struct PolledBoot<S: Shell + ?Sized, G: PolledGpu> {
    shell: Option<Box<S>>,
    window: WindowId,
    clock_source: Option<Clock>,
    gpu: GpuOptions,
    stage: BootStage<G>,
    /// The most recent size the shell reported, which is not necessarily the one
    /// the swapchain was requested at: the canvas can be resized while the
    /// device request is still in flight.
    extent: Option<(u32, u32)>,
    events: u64,
    /// What the bundle is handed at open — see [`PolledGpu::Context`].
    ///
    /// `Option` because it is moved into `G::request`, which happens exactly
    /// once: the `Configure` stage is left only for `Device`, and coming back
    /// to it is the `Done` arm's error rather than a second request.
    context: Option<G::Context>,
}

impl<S: Shell + ?Sized, G: PolledGpu> std::fmt::Debug for PolledBoot<S, G> {
    /// Hand-written because `G::Pending` is the game's and need not be `Debug`;
    /// what a reader wants from this is which stage it is in.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PolledBoot")
            .field("window", &self.window)
            .field(
                "stage",
                &match self.stage {
                    BootStage::Configure => "Configure",
                    BootStage::Device { .. } => "Device",
                    BootStage::Done => "Done",
                },
            )
            .field("extent", &self.extent)
            .field("events", &self.events)
            .finish()
    }
}

impl<S: Shell + ?Sized, G: PolledGpu> PolledBoot<S, G> {
    /// Starts the wait on an already-created window.
    ///
    /// The window is the caller's because its title and size are the game's;
    /// [`open_window`] is what makes one.
    #[must_use]
    pub fn request(
        shell: Box<S>,
        window: WindowId,
        clock_source: Clock,
        gpu: GpuOptions,
        context: G::Context,
    ) -> Self {
        Self {
            shell: Some(shell),
            window,
            clock_source: Some(clock_source),
            gpu,
            stage: BootStage::Configure,
            extent: None,
            events: 0,
            context: Some(context),
        }
    }

    /// Advances start-up. `Ok(None)` means "not yet, poll again next frame".
    ///
    /// Events are pumped on every poll, including while the device request is
    /// outstanding — a queue nobody drains is how a resize during start-up
    /// becomes a swapchain at the wrong size, and how a shim's own diagnostic
    /// ("the canvas never gets input") goes unexplained.
    ///
    /// `E` is the caller's error type, so a game's own error is what comes back
    /// out; both conversions it needs are on [`LoopError`].
    ///
    /// # Errors
    ///
    /// `E` if the window went away before it had a size, or if the device
    /// request failed. Polling after the parts were handed over is a caller bug
    /// and reports [`GpuError::Unusable`].
    pub fn poll<E>(&mut self) -> Result<Option<Booted<S, G>>, E>
    where
        E: From<ShellError> + From<GpuError>,
    {
        let Some(shell) = self.shell.as_mut() else {
            return Err(E::from(GpuError::Unusable("this loop was already started")));
        };

        let mut pending = Pending::default();
        shell.pump(&mut |event| {
            pending.observe(&event);
        });
        self.events += pending.count;
        if pending.destroyed {
            return Err(E::from(ShellError::invalid_window(self.window)));
        }
        if let Some(size) = pending.resized {
            self.extent = Some((size.width, size.height));
        }

        match core::mem::replace(&mut self.stage, BootStage::Done) {
            BootStage::Configure => {
                let Some(extent) = self.extent else {
                    self.stage = BootStage::Configure;
                    return Ok(None);
                };
                crcbl_app::window::log_first_configure(extent);
                // Left `Done` if this fails, so a failed start-up stays failed
                // rather than requesting a second device next frame.
                // Taken after the extent check, not before: the arm above
                // returns to `Configure` on a window that has no size yet, and
                // a context taken on that path would be gone by the poll that
                // finally had one.
                let context = self
                    .context
                    .take()
                    .expect("Configure is left exactly once, and only for Device");
                self.stage = BootStage::Device {
                    pending: G::request(shell.as_ref(), self.window, extent, self.gpu, context)?,
                };
                Ok(None)
            }
            BootStage::Device { mut pending } => {
                let Some(mut gpu) = G::poll_pending(&mut pending)? else {
                    self.stage = BootStage::Device { pending };
                    return Ok(None);
                };
                // The canvas may have been resized while the request was in
                // flight; the swapchain was created at the older size.
                if let Some(extent) = self.extent
                    && extent != gpu.extent()
                {
                    gpu.resize(extent)?;
                }
                Ok(Some(Booted {
                    shell: self.shell.take().expect("checked at the top"),
                    window: self.window,
                    gpu,
                    clock_source: self.clock_source.take().expect("taken with the shell"),
                    events: self.events,
                }))
            }
            BootStage::Done => Err(E::from(GpuError::Unusable("this loop was already started"))),
        }
    }
}

// ---------------------------------------------------------------------------
// The engine-owned loop
// ---------------------------------------------------------------------------

/// The rest of what a hosted game's GPU bundle does, once per frame.
///
/// [`GpuSurface`] is the half [`PolledBoot`] shares; this is the half only a
/// running [`Loop`] needs. Every sample's `Gpu` already had all six of these as
/// inherent methods with these exact signatures — the trait is what lets the
/// loop above call them.
pub trait GameGpu: GpuSurface + Sized {
    /// The glyph atlas the UI pass renders text from.
    ///
    /// The menu lays itself out with it and the debug overlay measures its own
    /// panel with it, and both must use the *same* atlas the pass draws with or
    /// the background rect is the wrong size for the text inside it.
    fn atlas(&self) -> &crcbl_ui::FontAtlas;

    /// The art the loop draws menus with — the scrim, the window frame and the
    /// button frames, registered in the UI pass's image atlas.
    ///
    /// [`UiRenderer::menu_skin`](crcbl_render::UiRenderer::menu_skin) for a
    /// bundle that holds one: the images are only valid on the renderer whose
    /// atlas they were registered in, so the skin has to come from the bundle
    /// that draws the list.
    fn menu_skin(&self) -> &crcbl_ui::menu::MenuSkin;

    /// Takes this frame's UI geometry, handing the previous frame's allocation
    /// back so the loop can refill it instead of building a new one.
    ///
    /// The list arrives already cut in two: the game's own HUD below the cut,
    /// and the menu's labels, the debug overlay and the console above it. A
    /// bundle passes the whole list to
    /// [`UiRenderer::begin_frame`](crcbl_render::UiRenderer::begin_frame) and
    /// the cut travels with it.
    fn take_draw_list(&mut self, list: &mut crcbl_ui::draw_list::DrawList);

    /// The most recent pass timings, or `None` on a device without timestamp
    /// queries.
    fn timings(&self) -> Option<&crcbl_render::FrameTimings>;

    /// What the last [`frame`](Self::frame) recorded: draws, instances and
    /// triangles, summed over this bundle's renderers.
    ///
    /// **No default**, deliberately. A default returning
    /// [`FrameCounters::default`](crcbl_render::FrameCounters::default) would
    /// put `draws: 0` on the panel for every bundle that forgot to implement it
    /// — "not counted" arriving as "nothing was drawn", which is the one failure
    /// topic 40 names for counters. Every renderer in
    /// `crcbl-render` answers this, so an implementation is
    /// [`plus`](crcbl_render::FrameCounters::plus)ing the ones this bundle
    /// holds.
    ///
    /// The loop reads it *after* the frame, and shows it on the *next* one — the
    /// panel is gathered before [`frame`](Self::frame) runs. So every row of that
    /// section is one frame behind, uniformly; see
    /// [`crcbl_render::counters`].
    fn counters(&self) -> crcbl_render::FrameCounters;

    /// The `[engine.video]` section the player's settings file asked for.
    ///
    /// Whatever [`GpuContext::video`] answered when the bundle opened, which
    /// for a bundle built on [`SettingsSource::None`] is
    /// [`VideoSettings::unrestricted`]. **A bundle answers with what it read,
    /// never with a default it made up**: the loop applies these as ceilings,
    /// so a bundle inventing an unrestricted answer would silently drop every
    /// setting the player wrote.
    ///
    /// Here rather than an accessor for the context itself because a bundle
    /// need not have one — the loop's own fixture opens no device — and
    /// because what the loop wants is the settings rather than the device that
    /// read them. [`Loop::new`] takes the frame-rate ceiling off it and hands
    /// the whole section to [`apply_video`](Self::apply_video).
    fn video(&self) -> &crate::settings::VideoSettings;

    /// Put a `[engine.video]` section into force on this bundle's renderers.
    ///
    /// The seam debug-console decision 3 (`docs/tooling.md`) adds so that
    /// [`crcbl::settings::apply`](crate::settings::apply) has somewhere to send
    /// a write: the render scale, the page's anisotropy and the player's half of
    /// the effect resolution all live on a
    /// [`ForwardRenderer`](crcbl_render::ForwardRenderer), which nothing at
    /// engine level could reach before. [`Loop::new`] calls it once with the
    /// section the bundle opened with, and every live write calls it again
    /// through [`GpuStage`](crate::settings::GpuStage), which moves the
    /// process-global half of the section beside it. This is the renderer half
    /// only.
    ///
    /// **The default answers [`Unsupported`](crate::settings::Unsupported)**,
    /// because a bundle that draws no scene has nothing to put the section into
    /// force on and saying so is the honest answer — `apps/options` and
    /// `apps/hud` are that bundle. A default that returned `Ok(())` would be
    /// "not implemented" arriving as "applied", which is the failure
    /// [`counters`](Self::counters) refuses a default for.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::settings::Unsupported) where this bundle has no
    /// renderer.
    fn apply_video(
        &mut self,
        video: &crate::settings::VideoSettings,
    ) -> Result<(), crate::settings::Unsupported> {
        let _ = video;
        Err(crate::settings::Unsupported)
    }

    /// Draw `view` instead of the shaded picture, on every renderer this bundle
    /// holds.
    ///
    /// [`apply_video`](Self::apply_video)'s sibling and
    /// debug-console decision 8's whole mechanism (`docs/tooling.md`):
    /// the debug views are the engine's, not one sample's, so `r_debug_view`
    /// needs one forwarder per bundle rather than a key binding in each game.
    /// [`ForwardRenderer::debug_view`](crcbl_render::ForwardRenderer::debug_view)
    /// is the precedence this has to compose the renderer's independent switches
    /// into, and an implementation sets **every** one of them so that no earlier
    /// view is left standing under a later one.
    ///
    /// **The default answers [`Unsupported`](crate::settings::Unsupported)**,
    /// on [`apply_video`](Self::apply_video)'s terms exactly.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::settings::Unsupported) where this bundle has no
    /// renderer.
    fn set_debug_view(
        &mut self,
        view: crcbl_render::DebugView,
    ) -> Result<(), crate::settings::Unsupported> {
        let _ = view;
        Err(crate::settings::Unsupported)
    }

    /// Rebuild this bundle's swapchain on `pacing`, **now**, answering the
    /// pacing it presented with and the one it presents with after.
    ///
    /// The live seam of `[engine.video] present_mode`, which a settings screen
    /// holds for the player to keep — see [`crate::settings::confirm`].
    /// [`impl_game_gpu!`](crate::impl_game_gpu) forwards it to
    /// [`GpuContext::switch_pacing`] for every bundle that holds a context, so
    /// no sample writes it.
    ///
    /// **The default answers [`Unsupported`](crate::settings::Unsupported)**,
    /// on [`apply_video`](Self::apply_video)'s terms: the loop's own test
    /// doubles hold no swapchain, and a bundle that cannot reach one says so.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::settings::Unsupported) where this bundle holds no
    /// context.
    fn set_pacing(
        &mut self,
        pacing: Pacing,
    ) -> Result<crate::settings::Landed<Pacing>, crate::settings::Unsupported> {
        let _ = pacing;
        Err(crate::settings::Unsupported)
    }

    /// The context this bundle presents through, so the loop can present
    /// only when the window system asks.
    ///
    /// [`Loop`] feeds it every shell event it pumps
    /// ([`GpuContext::observe`]), asks it for the next frame before calling
    /// [`frame`](Self::frame) ([`GpuContext::request_frame`], on a shell with
    /// [`ShellCaps::FRAME_CALLBACK`](crcbl_shell::ShellCaps::FRAME_CALLBACK)),
    /// and while the answer is outstanding ([`GpuContext::frame_due`] is
    /// `false`) does not call [`frame`](Self::frame) at all: the frame is
    /// [`FrameOutcome::Held`], the simulation keeps ticking, and the loop
    /// sleeps in [`Shell::wait_events`] until the answer or the next tick. A
    /// window on an output the compositor turned off is never asked for a
    /// frame, and a FIFO present to it can block the loop for as long as the
    /// output stays off.
    ///
    /// [`impl_game_gpu!`](crate::impl_game_gpu) answers with the bundle's own
    /// `context_mut`, so no sample writes this.
    ///
    /// **The default answers `None`**, and the loop then presents every frame
    /// as it did before frame requests existed. Unlike
    /// [`apply_video`](Self::apply_video)'s default this one is not a refusal
    /// to report: the loop's own test doubles hold no context to gate, and a
    /// bundle without one presents unpaced rather than wrongly.
    fn presenting_context(&mut self) -> Option<&mut GpuContext> {
        None
    }

    /// Records, submits and presents one frame.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the frame could not be recorded or presented.
    fn frame(&mut self) -> Result<FrameOutcome, GpuError>;

    /// Releases everything, in dependency order.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if waiting for outstanding work failed.
    fn destroy(self) -> Result<(), GpuError>;
}

/// A bundle that owns the engine's [`GpuContext`], so a run-level knob can
/// reach it.
///
/// Separate from [`GameGpu`] rather than a method on it: the loop's own test
/// doubles hold no context at all — they answer what a check asks and open no
/// device — and a required method they could only answer by lying is worse than
/// a trait they simply do not implement.
/// [`impl_game_gpu!`](crate::impl_game_gpu) writes the impl for
/// every sample, forwarding to the bundle's own `context_mut`.
///
/// [`arm_screenshot`] is the only caller. The trait is declared on every target
/// even though a browser build arms nothing, so that one `impl_game_gpu!`
/// expansion serves both and a sample carries no `cfg` of its own for it.
pub trait HoldsContext {
    /// The context this bundle presents its frames through.
    fn context_mut(&mut self) -> &mut GpuContext;
}

/// Arms `--screenshot` on a freshly booted bundle, before its first frame.
///
/// **Before the first frame because the frame it names is counted from here.**
/// [`crate::args::Common::screenshot_request`] resolves the flag against
/// [`frame_budget`](crate::args::Common::frame_budget) — the last frame the run
/// will present — and a run that armed the request one frame late would write
/// out a picture nobody asked for and call it the one they did. The flag forces
/// `--headless` on, so the context behind this is always an offscreen ring.
///
/// Called by every sample's `assemble` as its first statement. It was written
/// out there sixteen times, and a copy that armed after the loop was built is a
/// screenshot of a stale frame that no test compares against anything.
///
/// Takes and returns the [`Booted`] rather than borrowing it, so the call site
/// is one line with no `mut` binding — the `mut` is the part the browser build
/// has no use for.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn arm_screenshot<S: Shell + ?Sized, G: HoldsContext>(
    mut booted: Booted<S, G>,
    common: &crate::args::Common,
) -> Booted<S, G> {
    if let Some(request) = common.screenshot_request() {
        booted.gpu.context_mut().set_screenshot(request);
    }
    booted
}

/// The browser's half: nothing to arm.
///
/// A page has no filesystem to write a picture to, and
/// [`crate::args::Common`] does not carry `--screenshot` on this target at all.
/// Present so a sample's `assemble` is one line on both targets rather than a
/// `cfg` block per sample, which is what the sixteen copies were.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn arm_screenshot<S: Shell + ?Sized, G>(
    booted: Booted<S, G>,
    common: &crate::args::Common,
) -> Booted<S, G> {
    let _ = common;
    booted
}

/// Implements [`GameGpu`] and [`GpuSurface`] for a bundle that already has
/// every method as an inherent one.
///
/// # Why this is a macro and not a blanket impl
///
/// Every method here is `Self::method(self)` — the trait exists so the loop can
/// call methods a sample had already written for itself, not to give them
/// behaviour. There is nothing to put in a default body and nothing to abstract
/// over: a blanket impl would need a second trait naming the same methods, which
/// is the duplication moved rather than removed.
///
/// What it buys is that the block cannot **drift**: every sample wrote it out
/// byte for byte, and a forward copied once per sample is a chance per copy for
/// one to be wired to the wrong method.
///
/// # The recursion this had to be made safe against first
///
/// Each forward is `Self::method(self)`, and if the bundle has no inherent
/// method of that name the call resolves to the **trait** method — so it calls
/// itself forever instead of failing to compile. Written out by hand that is
/// caught by rustc's `unconditional_recursion`, which this workspace runs as a
/// denial; but **rustc suppresses its lints inside an external macro's
/// expansion**, so collapsing the blocks into a macro would have removed the
/// only thing catching it. Verified by removing an inherent `counters` from a
/// sample: hand-written it warns, macro-expanded it compiles clean.
///
/// So the expansion opens with a `const _` block coercing each inherent method
/// to a function pointer. Path syntax only considers a trait's methods when the
/// trait is *in scope*, and neither trait is imported there, so each coercion
/// can only resolve to the inherent method — a bundle missing one gets `E0599`
/// naming it. That block is load-bearing, not decoration.
///
/// **It is the workspace's convention, the _coercion guard_, not a trick local
/// to this macro.** Any macro written here that expands to a
/// `Self::method(self)` forward opens with the same `const _` block, one
/// coercion per forwarded method, because nothing else will catch the missing
/// method inside an external expansion. It stands in for a compile-fail harness
/// such as `trybuild`, which would be a dependency taken for this one lint hole.
///
/// Nothing here is optional: a bundle that wants a different `frame` writes the
/// impl by hand rather than reaching for a macro flag, because at that point the
/// block is no longer the shared one.
///
/// [`HoldsContext`] comes with it, forwarded to the bundle's own `context_mut`,
/// so [`arm_screenshot`] reaches the context the frames are presented through.
/// It is a second trait rather than a `GameGpu` method because the loop's test
/// doubles hold no context — see [`HoldsContext`].
///
/// # The one clause, and why it is not a flag
///
/// [`GameGpu::apply_video`] and [`GameGpu::set_debug_view`] are the methods with
/// a **default**, and the default is the right answer for a bundle that
/// holds no [`ForwardRenderer`](crcbl_render::ForwardRenderer): it says
/// [`Unsupported`](crate::settings::Unsupported) rather than pretending.
/// `crcbl::impl_game_gpu!(Gpu, with_renderer)` is what a bundle that *does* hold
/// one writes, and it forwards the pair to inherent methods of the same names —
/// so the choice is which of two true statements the bundle is making, not which
/// parts of the shared block it would like. A bundle cannot add the pair after
/// the macro has run, because two `impl GameGpu` blocks for one type is not a
/// thing Rust allows; that is the whole reason the clause exists here rather
/// than beside the invocation.
///
/// # Examples
///
/// ```ignore
/// crcbl::impl_game_gpu!(Gpu);                 // no renderer: the defaults answer
/// crcbl::impl_game_gpu!(Gpu, with_renderer);  // plus the `[engine.video]` pair
/// ```
///
/// The example is `ignore` because it needs a `Gpu` with every inherent method. The expansion is exercised by every sample in `apps/`, and its
/// guard by the experiment described above.
#[macro_export]
macro_rules! impl_game_gpu {
    ($gpu:ty) => {
        $crate::__impl_game_gpu!($gpu, {}, {});
    };
    ($gpu:ty, with_renderer $(,)?) => {
        $crate::__impl_game_gpu!(
            $gpu,
            {
                let _: fn(
                    &mut $gpu,
                    &$crate::settings::VideoSettings,
                ) -> ::core::result::Result<(), $crate::settings::Unsupported> =
                    <$gpu>::apply_video;
                let _: fn(
                    &mut $gpu,
                    $crate::render::DebugView,
                ) -> ::core::result::Result<(), $crate::settings::Unsupported> =
                    <$gpu>::set_debug_view;
            },
            {
                fn apply_video(
                    &mut self,
                    video: &$crate::settings::VideoSettings,
                ) -> ::core::result::Result<(), $crate::settings::Unsupported> {
                    Self::apply_video(self, video)
                }

                fn set_debug_view(
                    &mut self,
                    view: $crate::render::DebugView,
                ) -> ::core::result::Result<(), $crate::settings::Unsupported> {
                    Self::set_debug_view(self, view)
                }
            }
        );
    };
}

/// [`impl_game_gpu!`]'s body, with the optional pair's guard coercions and
/// methods handed in as token trees.
///
/// Not called directly. It exists because both of that macro's arms expand to
/// **one** `impl GameGpu` block — Rust allows no second one for a type — so the
/// arms cannot each add a piece; they hand this one the piece to include.
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_game_gpu {
    ($gpu:ty, { $($guard:tt)* }, { $($extra:tt)* }) => {
        // Every forward below is `Self::method(self)`, and if the bundle has no
        // inherent method of that name it resolves to the *trait* method — an
        // infinite recursion rather than a compile error. Written by hand that
        // is caught by `unconditional_recursion`, but **rustc suppresses its
        // lints inside an external macro's expansion**, so moving these blocks
        // into a macro would have removed the only thing catching it.
        //
        // This block is what puts it back. Path syntax only considers a trait's
        // methods when the trait is in scope, and neither trait is imported
        // here, so each coercion resolves to the inherent method alone — a
        // bundle missing one fails to compile, naming it.
        const _: () = {
            $($guard)*
            let _: fn(&$gpu) -> (u32, u32) = <$gpu>::extent;
            let _: fn(
                &mut $gpu,
                (u32, u32),
            ) -> ::core::result::Result<(), $crate::engine::GpuError> = <$gpu>::resize;
            let _: fn(&$gpu) -> &$crate::ui::FontAtlas = <$gpu>::atlas;
            let _: fn(&$gpu) -> &$crate::ui::menu::MenuSkin = <$gpu>::menu_skin;
            let _: fn(&mut $gpu, &mut $crate::ui::draw_list::DrawList) = <$gpu>::take_draw_list;
            let _: fn(&$gpu) -> ::core::option::Option<&$crate::render::FrameTimings> =
                <$gpu>::timings;
            let _: fn(&$gpu) -> $crate::render::FrameCounters = <$gpu>::counters;
            let _: fn(&$gpu) -> &$crate::settings::VideoSettings = <$gpu>::video;
            let _: fn(
                &mut $gpu,
            ) -> ::core::result::Result<
                $crate::engine::FrameOutcome,
                $crate::engine::GpuError,
            > = <$gpu>::frame;
            let _: fn($gpu) -> ::core::result::Result<(), $crate::engine::GpuError> =
                <$gpu>::destroy;
            let _: fn(&mut $gpu) -> &mut $crate::engine::GpuContext = <$gpu>::context_mut;
        };

        impl $crate::engine::HoldsContext for $gpu {
            fn context_mut(&mut self) -> &mut $crate::engine::GpuContext {
                Self::context_mut(self)
            }
        }

        impl $crate::engine::GpuSurface for $gpu {
            fn extent(&self) -> (u32, u32) {
                Self::extent(self)
            }

            fn resize(
                &mut self,
                extent: (u32, u32),
            ) -> ::core::result::Result<(), $crate::engine::GpuError> {
                Self::resize(self, extent)
            }
        }

        impl $crate::engine::GameGpu for $gpu {
            fn atlas(&self) -> &$crate::ui::FontAtlas {
                Self::atlas(self)
            }

            fn menu_skin(&self) -> &$crate::ui::menu::MenuSkin {
                Self::menu_skin(self)
            }

            fn take_draw_list(&mut self, list: &mut $crate::ui::draw_list::DrawList) {
                Self::take_draw_list(self, list);
            }

            fn timings(&self) -> ::core::option::Option<&$crate::render::FrameTimings> {
                Self::timings(self)
            }

            fn counters(&self) -> $crate::render::FrameCounters {
                Self::counters(self)
            }

            fn video(&self) -> &$crate::settings::VideoSettings {
                Self::video(self)
            }

            fn frame(
                &mut self,
            ) -> ::core::result::Result<$crate::engine::FrameOutcome, $crate::engine::GpuError>
            {
                Self::frame(self)
            }

            fn destroy(self) -> ::core::result::Result<(), $crate::engine::GpuError> {
                Self::destroy(self)
            }

            // The same context, for the loop's frame requests: see
            // `GameGpu::presenting_context`.
            fn presenting_context(
                &mut self,
            ) -> ::core::option::Option<&mut $crate::engine::GpuContext> {
                ::core::option::Option::Some(Self::context_mut(self))
            }

            // Every bundle this macro serves holds a context — the guard above
            // insists on `context_mut` — so the swapchain is reachable from
            // here and no sample writes this forward.
            fn set_pacing(
                &mut self,
                pacing: $crate::engine::Pacing,
            ) -> ::core::result::Result<
                $crate::settings::Landed<$crate::engine::Pacing>,
                $crate::settings::Unsupported,
            > {
                ::core::result::Result::Ok(Self::context_mut(self).switch_pacing(pacing))
            }

            $($extra)*
        }
    };
}

/// Implements [`PolledGpu`] for a bundle whose request is a plain forward.
///
/// Separate from [`impl_game_gpu!`] because it is the half a sample can
/// outgrow: `apps/lantern` threads its own defaults into `request_open`, so it
/// takes the other macro and writes this impl by hand. Folding the two together
/// behind a flag would put lantern's exception into every other sample's
/// invocation.
///
/// # Examples
///
/// ```ignore
/// crcbl::impl_polled_gpu!(gpu: Gpu, pending: PendingGpu);
/// ```
#[macro_export]
macro_rules! impl_polled_gpu {
    (gpu: $gpu:ty, pending: $pending:ty $(,)?) => {
        impl $crate::engine::PolledGpu for $gpu {
            type Pending = $pending;

            // A bundle built from the window and the options alone, which is
            // every one that does not open with content of its own.
            type Context = ();

            fn request<S: $crate::shell::Shell + ?::core::marker::Sized>(
                shell: &S,
                window: $crate::shell::WindowId,
                extent: (u32, u32),
                gpu: $crate::engine::GpuOptions,
                (): Self::Context,
            ) -> ::core::result::Result<Self::Pending, $crate::engine::GpuError> {
                Self::request_open(shell, window, extent, gpu)
            }

            fn poll_pending(
                pending: &mut Self::Pending,
            ) -> ::core::result::Result<::core::option::Option<Self>, $crate::engine::GpuError>
            {
                pending.poll()
            }
        }
    };
}

/// Declares a sample's `PendingLoop` — the polled half of start-up.
///
/// Every sample with a `web.rs` carried this type: the same struct, the same
/// `request` down to the paragraph explaining whose clock it takes, and the
/// same four-statement `poll`. Only four things were the sample's, and they are
/// this macro's clauses — the window it opens, what it hands the bundle at
/// open, its error type, and whether `assemble` can fail. Eighteen copies is
/// eighteen chances for one to stop pumping events during the wait, or to drop
/// the `options.clone()` and boot the browser against a default.
///
/// The state machine, the event pump and the resize-during-start-up race are
/// [`PolledBoot`]'s; what this adds is the sample's `Options` and the
/// `assemble` call the engine deliberately stops short of.
///
/// # The clauses read like closures and are not
///
/// `macro_rules!` hygiene means a local this macro introduces is invisible to
/// an expression written at the call site, so `window:` cannot simply be an
/// expression naming `shell`. Each clause therefore **binds** the names it is
/// written with: `window: |shell, clock, options| …` says "call this expression
/// with the window's shell, clock and options bound to those three names".
/// They are ordinary bindings, not closures — a closure could not be generic
/// over the shell type, which is the reason for the shape.
///
/// * **`window`** — `shell` is `&mut S`, `clock` is `&Clock` and `options` is
///   `&$options`; the expression is the sample's `open_the_window` call and
///   yields `Result<WindowId, $error>`.
/// * **`context`** — what [`PolledGpu::Context`] is filled from. `|_options|
///   ()` for a bundle that opens from the window alone; `apps/breach` and
///   `apps/puppet` thread their map through it.
/// * **`assemble`** — `booted` is the [`Booted`] this poll produced and
///   `options` the run's; the expression yields `Result<$running<S>, $error>`,
///   so a sample whose `assemble` cannot fail writes `Ok(assemble(booted,
///   options))` and one whose can writes the call alone. Explicit rather than
///   inferred: the two are different functions and the wrapper says which.
///
/// `options.common.gpu()` is spelled here, so this is for a sample whose
/// `Options` carries a [`crate::args::Common`] — which is every one of them.
///
/// # What writes it by hand instead
///
/// `apps/viewer`, whose pending state carries the document the page compiled in
/// as well as the options, and whose `request` therefore takes a fourth
/// argument. Adding a clause for one sample's extra field would put its
/// exception into seventeen other invocations.
///
/// # Examples
///
/// ```ignore
/// crcbl::impl_pending_loop!(
///     running: Loop,
///     gpu: Gpu,
///     options: Options,
///     error: HudError,
///     window: |shell, clock, options| open_the_window(
///         shell,
///         clock,
///         options.common.display_mode(),
///         options.common.size,
///     ),
///     context: |_options| (),
///     assemble: |booted, options| assemble(booted, options),
/// );
/// ```
///
/// The example is `ignore` because it needs the sample's own `Loop`, `Gpu` and
/// `Options`. Every sample under `apps/` with a browser build exercises it.
#[macro_export]
macro_rules! impl_pending_loop {
    (
        running: $running:ident,
        gpu: $gpu:ty,
        options: $options:ty,
        error: $error:ty,
        window: |$wshell:ident, $wclock:ident, $wopts:ident| $window:expr,
        context: |$copts:ident| $context:expr,
        assemble: |$booted:ident, $aopts:ident| $assemble:expr $(,)?
    ) => {
        /// A [`Loop`] being started one poll at a time, for a caller that may
        /// not block — which on a browser main thread is every caller.
        ///
        /// Written by [`crcbl::impl_pending_loop!`](crcbl::impl_pending_loop),
        /// which is where the shape and its reasons live.
        #[derive(Debug)]
        pub struct PendingLoop<
            S: $crate::shell::Shell + ?::core::marker::Sized = dyn $crate::shell::Shell,
        > {
            boot: $crate::engine::PolledBoot<S, $gpu>,
            options: $options,
        }

        impl<S: $crate::shell::Shell + ?::core::marker::Sized> PendingLoop<S> {
            /// Creates the window and starts the wait, without blocking on
            /// either half.
            ///
            /// `clock_source` is the caller's because the browser's cannot be
            /// `Clock::new`'s: `std::time::Instant::now` panics on
            /// `wasm32-unknown-unknown`, so a page drives the loop from
            /// `performance.now()` instead.
            ///
            /// # Errors
            ///
            /// The sample's error if the shell refused the window.
            pub fn request(
                mut shell: ::std::boxed::Box<S>,
                options: &$options,
                clock_source: $crate::engine::Clock,
            ) -> ::core::result::Result<Self, $error> {
                let window = {
                    let $wshell = shell.as_mut();
                    let $wclock = &clock_source;
                    let $wopts: &$options = options;
                    $window
                }?;
                let context = {
                    let $copts: &$options = options;
                    $context
                };
                ::core::result::Result::Ok(Self {
                    boot: $crate::engine::PolledBoot::request(
                        shell,
                        window,
                        clock_source,
                        options.common.gpu(),
                        context,
                    ),
                    options: ::core::clone::Clone::clone(options),
                })
            }

            /// Advances start-up. `Ok(None)` means "not yet, poll again next
            /// frame".
            ///
            /// # Errors
            ///
            /// The sample's error if the window went away before it had a size,
            /// if the device request failed, or if `assemble` refused what came
            /// back.
            pub fn poll(
                &mut self,
            ) -> ::core::result::Result<::core::option::Option<$running<S>>, $error> {
                let ::core::option::Option::Some(booted) = self.boot.poll::<$error>()? else {
                    return ::core::result::Result::Ok(::core::option::Option::None);
                };
                let assembled: ::core::result::Result<$running<S>, $error> = {
                    let $booted = booted;
                    let $aopts: &$options = &self.options;
                    $assemble
                };
                ::core::result::Result::map(assembled, ::core::option::Option::Some)
            }
        }
    };
}

/// Declares a bundle's `Pending` type and its two bring-up entry points.
///
/// Expands to the `$pending` struct wrapping a
/// [`PendingGpuContext`], its `poll`, and `open`/`request_open` on `$gpu` — the
/// blocking and non-blocking halves of start-up, both routed through the *same*
/// `$desc`. That last part is the point: the two paths must ask for the same
/// device, or a feature only one of them requested is a bug that appears when
/// the other path runs, which on this project means "in a browser".
///
/// The bundle supplies the two things that are its own:
///
/// * **`$desc`** — a `fn(GpuOptions) -> GpuContextDesc<'static>`, named rather
///   than generated. Generating it would make the label the only knob and would
///   render every sample's "the features I ask for are the engine's own" test
///   vacuous — a check that cannot fail is not a check, so those tests would
///   have to go, and what replaced them would be harder to write than what it
///   replaced. `apps/lantern` could not use a generated one at all: overriding
///   `optional_features` is how it forces a lesser path.
/// * **`from_context`** — an inherent `fn(GpuContext) -> Result<Self,
///   GpuError>` building this game's renderers. Not a trait method, so a bundle
///   without one fails to compile rather than recursing; see
///   [`impl_game_gpu!`] for why that distinction matters here.
///
/// A bundle whose pending state carries more than the context — `apps/lantern`
/// again, which holds its forced path and effect set across the request —
/// writes these out by hand.
///
/// # Examples
///
/// ```ignore
/// crcbl::impl_polled_bundle!(gpu: Gpu, pending: PendingGpu, desc: desc);
/// ```
#[macro_export]
macro_rules! impl_polled_bundle {
    (gpu: $gpu:ty, pending: $pending:ident, desc: $desc:ident $(,)?) => {
        /// A bundle being opened one poll at a time.
        ///
        /// The browser's half of start-up: `requestDevice` is a promise and the
        /// page's own event loop is what resolves it, so a browser that blocked
        /// waiting for a device would deadlock against itself. Poll this once
        /// per `requestAnimationFrame` until it yields.
        #[derive(Debug)]
        pub struct $pending {
            pending: $crate::engine::PendingGpuContext,
        }

        impl $pending {
            /// Advances the open. `Ok(None)` means "not yet, poll again next
            /// frame".
            ///
            /// # Errors
            ///
            /// [`GpuError`](crate::gpu::GpuError) if the device request failed
            /// or a renderer refused the device it produced.
            pub fn poll(
                &mut self,
            ) -> ::core::result::Result<::core::option::Option<$gpu>, $crate::engine::GpuError>
            {
                match self.pending.poll()? {
                    ::core::option::Option::Some(ctx) => {
                        <$gpu>::from_context(ctx).map(::core::option::Option::Some)
                    }
                    ::core::option::Option::None => {
                        ::core::result::Result::Ok(::core::option::Option::None)
                    }
                }
            }
        }

        impl $gpu {
            /// Opens a backend, a surface, a device and a swapchain, and builds
            /// this game's renderers.
            ///
            /// **Blocks**, so this is the native path only; a browser calls
            /// [`request_open`](Self::request_open).
            ///
            /// # Errors
            ///
            /// [`GpuError`](crate::gpu::GpuError) if no backend opened or any
            /// HAL call failed.
            pub fn open<S: $crate::shell::Shell + ?::core::marker::Sized>(
                shell: &S,
                window: $crate::shell::WindowId,
                extent: (u32, u32),
                gpu: $crate::engine::GpuOptions,
            ) -> ::core::result::Result<Self, $crate::engine::GpuError> {
                Self::from_context($crate::engine::GpuContext::open(
                    shell,
                    window,
                    extent,
                    &$desc(gpu),
                )?)
            }

            /// Starts opening the same thing without blocking.
            ///
            /// # Errors
            ///
            /// [`GpuError`](crate::gpu::GpuError) if the registry has no such
            /// backend or the window went away before its surface could be
            /// described. Everything else is reported from `poll`.
            pub fn request_open<S: $crate::shell::Shell + ?::core::marker::Sized>(
                shell: &S,
                window: $crate::shell::WindowId,
                extent: (u32, u32),
                gpu: $crate::engine::GpuOptions,
            ) -> ::core::result::Result<$pending, $crate::engine::GpuError> {
                ::core::result::Result::Ok($pending {
                    pending: $crate::engine::GpuContext::request_open(
                        shell,
                        window,
                        extent,
                        &$desc(gpu),
                    )?,
                })
            }
        }
    };
}

/// What one frame tells the game about the frame around it.
///
/// Passed rather than queried because every one of them is the loop's own
/// bookkeeping: a game that read them back would be reading its host's fields.
///
/// # Two clocks, and they are not interchangeable
///
/// [`ticks`](Self::ticks) and [`tick_dt`](Self::tick_dt) are the **simulation**
/// clock, which a paused frame stops: `ticks` is zero and nothing derived from
/// the pair moves. [`render_dt`](Self::render_dt) is the **wall** clock, which
/// a paused frame does not stop. Anything that must keep happening while a
/// panel is up is stepped on the second one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameInfo {
    /// Whether the simulation is stopped — see [`Loop::is_paused`].
    pub paused: bool,
    /// How many ticks **this** frame ran, which is zero while paused and can be
    /// more than one after a long frame. An animation stepped on the simulation
    /// clock advances by this, not by one.
    pub ticks: u64,
    /// How far the render sits between the last tick and the next, in `0..1`.
    pub alpha: f32,
    /// One tick's duration, in seconds.
    ///
    /// `f64` because that is what [`crcbl_core::FrameClock`] reports and
    /// narrowing it here would be the engine deciding a precision on the game's
    /// behalf.
    pub tick_dt: f64,
    /// Wall-clock time this frame covers, straight from
    /// [`crcbl_core::FrameClock::render_dt`].
    ///
    /// [`Duration`] for the same reason [`tick_dt`](Self::tick_dt) is `f64`:
    /// that is the shape the clock keeps it in, and it is the only lossless
    /// one. The clock's two narrowings are named — `render_dt_secs` is `f32`,
    /// `Duration::as_secs_f64` is `f64` — and choosing between them is the
    /// game's call, not the engine's.
    ///
    /// **This advances on every frame, a paused one included.** That is the
    /// whole of what makes it different from the pair above: `run_ticks` throws
    /// a paused frame's ticks away, so a timer stepped on the simulation stops
    /// dead the moment [`PAUSE_KEY`] is pressed. Anything driven by the wall
    /// clock rather than by the simulation — a document the application
    /// re-reads when it changes on disk, an animation on the pause panel itself
    /// — has to be stepped on this.
    ///
    /// The failure it exists to fix: `apps/viewer` polled its re-export watch
    /// from [`HostedGame::tick`], so an artist who re-exported from Blender
    /// with the pause panel up saw nothing happen until they closed it.
    pub render_dt: Duration,
}

/// The shared half of what a run reports.
///
/// Every sample's `Summary` carries this as one `run` field and adds its own
/// two or three beside it, so a field added here reaches every sample without
/// touching one struct per sample. [`HostedGame::summary`] receives this and
/// returns the whole thing, so the game keeps a summary type of its own rather
/// than the engine growing a `score: Option<u32>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunSummary {
    /// Which shell backend the run actually opened.
    pub backend: crcbl_shell::ShellBackend,
    /// Presented frames.
    pub frames: u64,
    /// Simulation ticks.
    pub ticks: u64,
    /// Shell events observed, start-up included.
    pub events: u64,
    /// The swapchain's extent when the run ended.
    pub extent: (u32, u32),
    /// Why the loop stopped.
    pub exit: ExitReason,
    /// Whether the simulation was stopped when the run ended.
    pub paused: bool,
    /// The mode the window system actually had the window in, **not** the one
    /// the run last asked for. A summary that reported the request would say
    /// "borderless" for every compositor that refused.
    pub mode: DisplayMode,
}

/// The game a [`Loop`] hosts.
///
/// The engine owns the frame; this is everything in one that was ever a
/// particular game's. It is deliberately small — a tick, a key, a menu, a draw
/// — because everything a sample's `frame()` did *around* those turned out to
/// be the same in all five.
///
/// # Not [`crcbl_ecs::GameModule`]
///
/// That one is the **simulation** the server hosts: systems on a `World`,
/// stepped on the tick, and the thing a wasm binding will one day have to
/// reproduce bit for bit. This one is the **presentation** the loop hosts:
/// which menu is on screen, what a button does, what goes in the draw list. A
/// game implements both, and they are hosted by different things for different
/// reasons.
///
/// # A hosted game never owns engine resources
///
/// Every method that needs the GPU is handed `&mut Self::Gpu` for the call.
/// There is no field here holding a device, a window or a shell, so "who tears
/// this down" has one answer: the loop, in [`Loop::finish`].
pub trait HostedGame: Sized {
    /// This game's own failures. The loop's are [`LoopError`]'s other variants.
    type Error: core::fmt::Display;
    /// This game's GPU bundle.
    type Gpu: GameGpu;
    /// The key naming which menu a frame shows.
    type MenuKind: Copy + Eq;
    /// The `G` in [`MenuAction`] — what only this game's menus do.
    type MenuAction;
    /// What a finished run reports, built from [`RunSummary`].
    type Summary;

    /// This game's name, for the engine's own log lines.
    const NAME: &'static str;

    /// This game's menus, with nothing shown.
    ///
    /// Their widget ids must start at [`FIRST_GAME_ID`] for anything the loop
    /// does not own; [`MenuAction::id`] is what enforces that.
    fn menus() -> crcbl_ui::menu::MenuSet<Self::MenuKind>;

    /// One fixed-timestep step. Called zero or more times per frame, never
    /// while paused.
    fn tick(&mut self, gpu: &mut Self::Gpu, tick_dt: f64);

    /// A key the menu did not claim.
    fn key_event(&mut self, key: crcbl_core::input::KeyCode, pressed: bool);

    /// The pointer, once the menu has had its turn — see [`PointerUpdate`].
    ///
    /// Called only on a frame where the pointer did something — and once more
    /// on a frame that lost focus while the button was down, which is a release
    /// no platform sends and the loop owes. A game that binds no pointer input
    /// never overrides this, exactly as it never overrides
    /// [`debug_sections`](Self::debug_sections): the empty body is what "this
    /// game is played with the keyboard" looks like, and it is a statement
    /// about the game rather than a check that passes by doing nothing.
    ///
    /// **A menu on screen owns the button.** A press over one fires the widget
    /// under it and is not delivered here, or a tap on `TRY AGAIN` would both
    /// restart the run and flap. The *position* is delivered either way — a
    /// place is not a command, and a paddle that stopped following the finger
    /// while a panel was up would be a paddle the player cannot line up before
    /// serving.
    fn pointer_event(&mut self, pointer: PointerUpdate) {
        let _ = pointer;
    }

    /// A pointer button that is **not** the primary one, once per edge the
    /// shell reported — `true` for a press.
    ///
    /// Shaped like [`key_event`](Self::key_event) rather than like
    /// [`pointer_event`](Self::pointer_event), because for a hosted game that is
    /// what these are: a right-click is a binding, not a place. The position is
    /// the pointer's and arrives through `pointer_event` on the same frame.
    ///
    /// **The primary button is not delivered here.** It is the one a menu
    /// arbitrates — a press over a panel fires the widget under it and never
    /// reaches the game — and that arbitration is expressed as
    /// [`PointerUpdate::pressed`] and [`released`](PointerUpdate::released). The
    /// others no menu claims, so they arrive whether or not a panel is on
    /// screen; an application that wants a panel to be modal to them has to say
    /// so itself.
    ///
    /// **A button held when the window loses focus is released here**, the way
    /// [`key_event`](Self::key_event)'s keys are and for the same reason: no
    /// platform sends that edge, and a drag that survived an alt-tab would
    /// resume from wherever the pointer came back.
    ///
    /// The empty default is the honest answer for the games played with one
    /// button, in the same way [`pointer_event`](Self::pointer_event)'s is:
    /// nothing is verified by this method and nothing reads a value back out of
    /// it, so a game that never overrides it is a game with nothing bound to the
    /// wheel click — a complete statement, not a skipped check.
    fn button_event(&mut self, button: crcbl_core::input::PointerButton, pressed: bool) {
        let _ = (button, pressed);
    }

    /// One scroll, once per event the shell reported.
    ///
    /// **Not summed over the frame**, unlike [`PointerUpdate::motion`].
    /// [`ScrollDelta`](crcbl_core::input::ScrollDelta) keeps detents and pixels
    /// apart on purpose and leaves the conversion between them to the
    /// application, so an engine that added a batch up would be choosing that
    /// policy for every caller. See [`Pending::scrolls`].
    ///
    /// Delivered whether or not a menu is on screen, for the reason
    /// [`button_event`](Self::button_event) is: nothing in the loop's own UI
    /// scrolls, so there is nothing for it to arbitrate against.
    ///
    /// The empty default carries the same argument as
    /// [`button_event`](Self::button_event)'s — most games have no wheel binding
    /// at all, and saying so by not overriding this is a statement about the
    /// game rather than a check that passes by doing nothing.
    fn wheel_event(&mut self, delta: crcbl_core::input::ScrollDelta) {
        let _ = delta;
    }

    /// One finger, once per event the shell reported — see [`TouchUpdate`].
    ///
    /// Called for **every** contact, including the primary one that also arrives
    /// through [`pointer_event`](Self::pointer_event): a game plays with one
    /// finger through the pointer without overriding this, and a game that wants
    /// two fingers overrides it and ignores the pointer.
    /// [`ShellEvent::Touch`] says why the two
    /// streams overlap.
    ///
    /// **A menu on screen does not claim contacts**, which is the one place this
    /// differs from the pointer. A menu is hit-tested against a position the
    /// loop knows about; an on-screen stick is the *game's* widget, laid out by
    /// the game, and the loop cannot tell a contact that landed on one from a
    /// contact that landed on a panel. Handing the game fewer contacts than the
    /// screen has would take the decision away from the only code that can make
    /// it — so the button is claimed on the pointer stream, where the loop
    /// knows what it is claiming, and contacts are delivered whole.
    ///
    /// The empty default is the honest answer for a game played with a
    /// keyboard and one finger, the same way
    /// [`debug_sections`](Self::debug_sections)'s is: nothing is verified by
    /// this method, and a game that never overrides it is a game with no
    /// on-screen controls.
    fn touch_event(&mut self, touch: TouchUpdate) {
        let _ = touch;
    }

    /// A file was dropped on the window, once per file.
    ///
    /// A multi-file drop is several [`ShellEvent::DroppedFile`]s and this is
    /// called once for each, in the order the shell reported them. Only a
    /// window created with
    /// [`WindowDesc::accept_drops`](crcbl_shell::WindowDesc::accept_drops)
    /// receives any, and only on Wayland, Win32 and AppKit: X11 emits no drop
    /// event, because XDND is unimplemented there — see
    /// `crates/crcbl-shell/src/x11/mod.rs`.
    ///
    /// **The path comes from another process**, so it is not guaranteed to
    /// exist or to be readable; checking is the game's job, which is what
    /// [`ShellEvent::DroppedFile`] says of it.
    ///
    /// **No GPU here**, for [`key_event`](Self::key_event)'s reason: this is
    /// the input half of the frame, and the device is reachable only from
    /// [`tick`](Self::tick) and [`draw`](Self::draw). A game that opens the
    /// file records the path and reads it on the next `draw` — which is what
    /// `apps/viewer` does with the document dropped on its window.
    ///
    /// The empty default carries [`touch_event`](Self::touch_event)'s
    /// argument: nothing is verified by this method, and a game that never
    /// overrides it is a game whose window accepts no drops.
    fn dropped_file(&mut self, path: &Path) {
        let _ = path;
    }

    /// Text the keyboard layout or an input method committed, once per
    /// [`ShellEvent::TextCommit`], in the order the shell reported them.
    ///
    /// **The only way a game can take typed text.** [`key_event`](Self::key_event)
    /// carries key codes, and a field rebuilt from them could type neither a
    /// character the layout puts behind a modifier (a `:` on most of them) nor
    /// a language whose letters are not on the keys — which is why the
    /// console's own field reads commits too. The key a character came from
    /// still arrives through `key_event`, so a game that edits text with keys
    /// (Backspace) reads those there.
    ///
    /// **Not while the console is open**: its field is what the player is
    /// typing into, and a commit handed to both would type every character
    /// twice. The character the console key itself commits is never delivered
    /// either — it is swallowed before anything sees it. A menu on screen does
    /// not claim text, since no menu row takes any.
    ///
    /// The empty default carries [`touch_event`](Self::touch_event)'s
    /// argument: nothing is verified by this method, and a game that never
    /// overrides it is a game with no text field.
    fn text_event(&mut self, text: &str) {
        let _ = text;
    }

    /// One pad event, once per event the loop's [`PadSource`] reported, in
    /// its order — see [`crate::input::GamepadEvent`] for what each means.
    ///
    /// Polled once a frame, after the shell's events and before the frame's
    /// ticks, so it arrives in the same phase [`key_event`](Self::key_event)'s
    /// keys do. A headless run has no source and never calls this; see
    /// [`pads`] for which targets have one. **Nothing arrives while the window
    /// is unfocused**: a pad reports regardless of focus, and a player who
    /// switched away is not playing, so those events are polled and dropped,
    /// for the menus as well as the game.
    ///
    /// **A menu's buttons are withheld while a panel has input**, as a menu's
    /// keys are. A button the `ui` context binds (the table in
    /// [`crate::input::ui`]), pressed while the loop's menu or console has input, is
    /// cleared from the snapshot this hook is handed until it is released —
    /// so South accepting `RESUME` does not also reach the game, before or
    /// after the panel closes. A button already down for the game when the
    /// panel opened stays down until it is let go. The sticks, the triggers
    /// and every other button reach the game as they are, and so does
    /// [`PAUSE_BUTTON`], which the `ui` context does not bind.
    ///
    /// **The loop does not feed [`actions`](Self::actions)' map itself**, for
    /// the reason it never feeds it a key: the map is the game's, and edges
    /// are per tick, so only the game knows where
    /// [`begin_tick`](crate::input::ActionMap::begin_tick) falls. A game
    /// feeding these into that map does it here, the way its `key_event`
    /// feeds keys; the loop still releases the map on focus loss.
    ///
    /// The empty default carries [`touch_event`](Self::touch_event)'s
    /// argument: nothing is verified by this method, and a game that never
    /// overrides it is a game with no pad controls — the loop's own menus
    /// still answer the pad.
    fn gamepad_event(&mut self, event: &crate::input::GamepadEvent) {
        let _ = event;
    }

    /// Whether the game is waiting for the player's next input as data — a
    /// rebind screen listening for the key to put on an action.
    ///
    /// **While it answers `true`, the menu and the pause take nothing.** Every
    /// key goes to [`key_event`](Self::key_event), [`PAUSE_KEY`] and the menu's
    /// own keys included; every pad event goes to
    /// [`gamepad_event`](Self::gamepad_event) with no button withheld, and
    /// [`PAUSE_BUTTON`] does not pause; and a primary press reaches
    /// [`pointer_event`](Self::pointer_event) instead of the panel under it. A
    /// player rebinding an action can only choose an input the screen can
    /// hear, and a screen that could not hear Enter, the arrows or the pad's
    /// face buttons would be offering a short list. Escape is what such a
    /// screen reads as "cancel", which is why it is handed over rather than
    /// pausing.
    ///
    /// What stays the loop's: [`DEBUG_OVERLAY_KEY`], [`FULLSCREEN_KEY`] and
    /// [`CONSOLE_KEY`], and every key while the debug console is open, which
    /// is drawn over the game and takes the keyboard first.
    ///
    /// Asked once a frame **before** the pump, so the answer is last frame's,
    /// the same rule the menu's own claim follows: the input the player is
    /// pressing was pressed at the screen that was showing. The `false`
    /// default is every game without a rebind screen.
    fn captures_input(&self) -> bool {
        false
    }

    /// Where the pointer should be allowed to go, as of this frame.
    ///
    /// **Polled, and reconciled by the loop.** This is asked once a frame and
    /// [`Shell::set_pointer_mode`] is called only when the answer *changes*, so
    /// a game returning the same value every frame costs one call here and no
    /// shell traffic at all. That is what makes the hook declarative: a game
    /// that answers [`Locked`](crcbl_shell::PointerMode::Locked) while a run is
    /// live and [`Free`](crcbl_shell::PointerMode::Free) while its menu is up
    /// has described the whole behaviour without tracking a single transition,
    /// and there is no request queue to drain or edge to lose.
    ///
    /// Asked **after** [`menu_kind`](Self::menu_kind) and before the next
    /// pump, so a frame that opened a panel frees the pointer on that same
    /// frame rather than one later, and the mode is in force for the events the
    /// next frame collects.
    ///
    /// # A lock the shell cannot honour is declined, not attempted
    ///
    /// [`Locked`](crcbl_shell::PointerMode::Locked) needs both halves of
    /// [`ShellCaps::has_mouselook`](crcbl_shell::ShellCaps::has_mouselook), not
    /// just [`PointerMode::required_cap`]:
    /// a backend that locks the pointer and reports no relative motion hides
    /// the cursor and then never turns the camera. The loop checks that before
    /// it asks, leaves the pointer free where either half is missing, and logs
    /// the refusal once rather than once a frame.
    ///
    /// **So a game must not assume it got what it asked for.** What it can rely
    /// on instead is the shape of the frame: under a lock there is no absolute
    /// position, so [`PointerUpdate`] arrives with `at: None` and a `motion` —
    /// see [`PointerUpdate::motion`]. A camera bound to *that* turns only while
    /// the pointer is really captured, which is the difference between a look
    /// and a visible cursor being dragged out of the window onto whatever is
    /// behind it.
    ///
    /// The [`Free`](crcbl_shell::PointerMode::Free) default carries the same
    /// argument as [`pointer_event`](Self::pointer_event)'s empty body: nothing
    /// is verified by this method, and a game that never overrides it is a game
    /// the player keeps their cursor in — which is every game played with a
    /// keyboard, a paddle or a finger.
    fn pointer_mode(&self) -> PointerMode {
        PointerMode::Free
    }

    /// The cursor's shape, or `None` to hide it, as of this frame.
    ///
    /// The second of the two axes [`PointerMode`] is the first of: that one is
    /// about *where the pointer may go*, this one about *what is drawn where it
    /// is*. They are deliberately not one setting — see the module docs on
    /// [`PointerMode`] — and a game sets each without reference to the other. A
    /// shooter that draws its own reticle hides the cursor while leaving the
    /// pointer free; a strategy game confines the pointer to the window and
    /// keeps it perfectly visible.
    ///
    /// **Polled and reconciled exactly like [`Self::pointer_mode`]**: asked
    /// once a frame, and [`Shell::set_cursor`] is called only when the answer
    /// changes, so a game that answers the same value every frame costs one
    /// call here and no shell traffic. The two are asked at the same point in
    /// the frame, after [`menu_kind`](Self::menu_kind), so a frame that opened
    /// a panel can give the cursor back on that frame rather than one later.
    ///
    /// # A lock hides the cursor whether this asks for it or not
    ///
    /// [`PointerMode::Locked`] is a platform's "no pointer here" state and
    /// every backend that has one draws nothing while it holds. So a
    /// first-person game does not need to hide the cursor as well — and if it
    /// does anyway, nothing conflicts: this axis is what the cursor goes back
    /// to when the lock ends.
    ///
    /// # Not every backend can draw every shape
    ///
    /// Hiding works everywhere the engine runs. A *shape* may not: a Wayland
    /// window without `cursor-shape-v1` has no way to name one, and
    /// [`Shell::set_cursor`] there records the request and leaves the compositor
    /// drawing its default. Nothing fails and nothing is logged twice; a game
    /// that needs a particular pointer drawn should draw it itself.
    ///
    /// The visible default is the same argument as
    /// [`pointer_mode`](Self::pointer_mode)'s free one: a game that never
    /// overrides this is a game the player keeps their cursor in.
    fn cursor(&self) -> Option<CursorIcon> {
        Some(CursorIcon::Default)
    }

    /// The game action a widget id names, or `None` for an id this game's menus
    /// do not use. Never asked about a reserved id — see [`FIRST_GAME_ID`].
    fn menu_action(id: crcbl_ui::WidgetId) -> Option<Self::MenuAction>;

    /// Does what a fired menu button of this game's asks for.
    ///
    /// Infallible on purpose: the three actions that can fail — resume,
    /// fullscreen, the debug panel — are the loop's, and a game that reported
    /// an error here would be reporting one for a button press.
    fn apply(&mut self, action: Self::MenuAction);

    /// Which menu this frame shows — and a chance to rebuild one first.
    ///
    /// Called after [`Self::draw`], so it may read whatever that refreshed.
    ///
    /// `menus` is the set [`Self::menus`] built. A game whose panel depends on
    /// live state — horde's level-up offer names three upgrades the simulation
    /// picked this level — replaces that entry here, before the kind it returns
    /// is shown. A game whose menus are fixed ignores the argument.
    fn menu_kind(
        &mut self,
        menus: &mut crcbl_ui::menu::MenuSet<Self::MenuKind>,
        paused: bool,
    ) -> Self::MenuKind;

    /// Hands this frame's state to the GPU and appends this game's UI geometry.
    ///
    /// Called with a cleared `draw_list`, before the menu and the debug overlay
    /// are appended to the same list: the scrim dims the game *including its
    /// HUD*, and the overlay is a developer tool that stays legible on top of
    /// everything.
    fn draw(
        &mut self,
        gpu: &mut Self::Gpu,
        draw_list: &mut crcbl_ui::draw_list::DrawList,
        frame: FrameInfo,
    );

    /// Adds this game's own sections to the debug panel.
    ///
    /// Called once a frame between the loop's own section — frame timing, and
    /// the GPU's pass timings where the device has timestamp queries — and the
    /// panel being drawn, so a game's numbers appear below the engine's.
    ///
    /// **The empty default is not the "opt-in hook that reports success by
    /// doing nothing" shape**: nothing is being verified here, and a game that
    /// adds no section renders a panel with no section of its own, which is a
    /// complete answer rather than a silent skip.
    ///
    /// In practice nearly every sample overrides it — `apps/sandbox` is the one
    /// that does not — because a sample's own numbers are the reason it exists:
    /// `apps/horde` reports how much of its field survived the cull, which is
    /// the number its whole design argument rests on. So the default is what a
    /// game with nothing to say gets, not what most of them use.
    fn debug_sections(&self, panel: &mut crcbl_ui::DebugPanel) {
        let _ = panel;
    }

    /// A frame limit this game's settings screen asked for since the loop
    /// last read it, or `None` on a frame that asked for nothing.
    ///
    /// The loop applies it to its own clock — [`Clock::set_limit`] — on the
    /// frame it is returned, which is what lets a game's pause-menu row
    /// change the fps cap mid-run without holding the loop. `Some` at most
    /// once per change: the loop takes the value, so a row that re-applies
    /// its state every frame does not re-apply the limit every frame.
    ///
    /// The empty default is the honest answer for the games with no settings
    /// screen, in the same way [`debug_sections`](Self::debug_sections) is:
    /// nothing is verified by this method, and a game that forgets to
    /// override it has a row that changes its own state and nothing else.
    fn take_pending_frame_limit(&mut self) -> Option<FrameLimit> {
        None
    }

    /// A settings key this game's screen asked the loop to change since it
    /// last looked — a dotted key and the value — or `None` on a frame that
    /// asked for nothing.
    ///
    /// **For the keys the catalogue marks
    /// [`confirm`](crate::settings::CatalogueKey::confirm)**: a game holds no
    /// window and no swapchain, so a display-mode or present-mode row cannot
    /// apply its own key. The loop applies it through
    /// [`settings::confirm::change`](crate::settings::confirm::change), draws
    /// the prompt, and writes the key to the stack and the file only when the
    /// player keeps it — so a row reads the kept value back off the stack it
    /// shares through [`settings`](Self::settings). A key that is not a
    /// confirm key is written at once, as [`crate::settings::apply`] writes
    /// it. A UI-scale request updates the loop's UI on the next frame, keeping
    /// this frame's layout and hit tests at the scale they started with.
    ///
    /// Taken like [`take_pending_frame_limit`](Self::take_pending_frame_limit),
    /// and the empty default is the answer for every game with no such row.
    fn take_pending_change(&mut self) -> Option<(String, crcbl_console::Value)> {
        None
    }

    /// Whether an on-screen control asked the loop to toggle the pause since it
    /// last looked.
    ///
    /// [`PAUSE_KEY`] is the loop's and never reaches the game, which leaves the
    /// pause unreachable on a device with no keyboard: a phone can start a run
    /// and then cannot stop it, and the pause menu — the only place fullscreen
    /// and the debug panel are tappable — cannot be opened at all. This is the
    /// way back, and it is a *request* rather than a state so that the loop
    /// stays the only thing that knows whether the simulation is running.
    ///
    /// Taken like [`take_pending_frame_limit`](Self::take_pending_frame_limit),
    /// and for the same reason: a control that re-reports its state every frame
    /// would toggle the pause every frame. A frame carrying both this and the
    /// key is **one** toggle, not two — the player asked for the pause once.
    ///
    /// The `false` default is the honest answer for a game with no on-screen
    /// controls, and it is not an opt-in hook reporting success by doing
    /// nothing: a game that never overrides it is a game whose pause is the key,
    /// which is every game that came before touch.
    fn take_pending_pause(&mut self) -> bool {
        false
    }

    /// Steam, lent to the loop to pump once a frame, or `None` — the default,
    /// and every game without Steam. See [`steam`] for what the loop does with
    /// it: the pump, the overlay as a focus loss, and every event handed to
    /// [`steam_event`](Self::steam_event).
    ///
    /// Asked once a frame, so a game that brings Steam up after the first frame
    /// is pumped from then on.
    #[cfg(all(
        feature = "steam",
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "windows", target_os = "macos")
    ))]
    fn steam(&mut self) -> Option<&mut dyn SteamSource> {
        None
    }

    /// One Steam event, in the order the pump decoded them, once a frame after
    /// the shell's events — the overlay's included, after the loop has taken
    /// an opened one as a focus loss.
    ///
    /// The empty default carries [`touch_event`](Self::touch_event)'s
    /// argument: nothing is verified by this method, and a game that lends no
    /// Steam never hears it.
    #[cfg(all(
        feature = "steam",
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "windows", target_os = "macos")
    ))]
    fn steam_event(&mut self, event: &crate::steam::SteamEvent) {
        let _ = event;
    }

    /// Whether something only the game can see took the player's input away
    /// since the loop last looked — an overlay the loop has no source for.
    /// (The Steam overlay is the loop's own, through `HostedGame::steam` —
    /// named, not linked, since the hook exists only with the `steam`
    /// feature.)
    ///
    /// The loop treats `true` exactly as it treats the window losing focus:
    /// every held key, button and contact is released through the path a
    /// player's own release would take, and the game pauses. That is
    /// [`lose_focus`], and unlike [`take_pending_pause`](Self::take_pending_pause)
    /// it is not a toggle — a second report while paused changes nothing, and
    /// resuming stays the player's action.
    ///
    /// Taken once a frame, like the pause request. The `false` default is the
    /// honest answer for a game with no such source: its only focus is the
    /// window's, which the loop already watches.
    fn take_pending_focus_loss(&mut self) -> bool {
        false
    }

    /// Everything this game exposes to the debug console.
    ///
    /// The one seam debug-console decision 2 (`docs/tooling.md`) puts on
    /// a host: a game declares its variables and commands beside the code that
    /// owns them, lists them once in a `console_table()` of its own, and hands
    /// that list over here. [`Loop::new`] gathers it beside the engine's own
    /// tables, so a game's variable is in `help` and reachable by name with no
    /// other wiring at all.
    ///
    /// **A static list rather than a method on `self`**, because the gather
    /// happens once and a [`crcbl_console::Table`] is `&'static` data: a
    /// variable *is* its own storage, so there is nothing per-instance for a
    /// table to close over.
    ///
    /// The empty default carries [`debug_sections`](Self::debug_sections)'
    /// argument: nothing is verified by this method, and a game that never
    /// overrides it is a game that declared no console entries — which is every
    /// game in this workspace today, since the settings keys and the engine's
    /// own commands arrive through the engine's tables rather than through this
    /// one.
    fn console_table() -> crcbl_console::Table {
        crcbl_console::Table::EMPTY
    }

    /// The action map the console's `bind` and `unbind` rebind.
    ///
    /// Debug-console slice 8's second follow-up, recorded in
    /// `docs/tooling.md`. An [`ActionMap`](crate::input::ActionMap) is
    /// the *game's* — the engine
    /// declares no actions and holds no map — so rebinding one needs the game
    /// to hand it over, exactly as
    /// [`take_pending_frame_limit`](Self::take_pending_frame_limit) needs it to
    /// hand over a limit.
    ///
    /// **The default answers `None`**, on [`apply_video`](GameGpu::apply_video)'s
    /// terms: a game with no action map has nothing to rebind, and the loop's
    /// drain says so out loud rather than printing a binding it never made. A
    /// game that keeps one overrides this with a single line.
    ///
    /// The loop also reaches it on focus loss, to
    /// [`release_gamepads`](crate::input::ActionMap::release_gamepads): a
    /// game that feeds pads into a map it does not hand over here releases
    /// them itself.
    fn actions(&mut self) -> Option<&mut crate::input::ActionMap> {
        None
    }

    /// Where a typed set of a `Flags::SIM` console variable goes: this game's
    /// simulation.
    ///
    /// Debug-console decision 9 (`docs/tooling.md`): a variable the
    /// simulation reads changes only on a tick boundary, so the console does
    /// not write it. It checks the line against the variable's kind and hands
    /// `set` here, and the game passes it to whichever simulation it runs —
    /// its own offline world, applying it at the start of its next tick, or a
    /// server's: from a listen host's own console through
    /// [`Host::submit_console_set`](crate::server::Host::submit_console_set),
    /// or over the transport through
    /// [`Client::send_console_set`](crate::client::Client::send_console_set).
    /// The game prints the answer when it comes.
    ///
    /// **The default refuses**, on [`actions`](Self::actions)' terms: a game
    /// that declares no simulation variable has nowhere to send one, and the
    /// loop prints the refusal rather than a set nothing applied.
    ///
    /// # Errors
    ///
    /// A [`Fault`](crcbl_console::Fault) the loop prints, when the set could
    /// not be handed on.
    fn submit_sim_set(&mut self, set: crcbl_console::SimSet) -> Result<(), crcbl_console::Fault> {
        Err(crcbl_console::Fault::new(format!(
            "`{}`: this game runs no simulation that takes console variables — \
             `HostedGame::submit_sim_set` is the seam",
            set.name()
        )))
    }

    /// This game's one save path: builds its payload and writes it where
    /// `request` names, through a [`SaveDesk`](crate::save::SaveDesk) — see
    /// [`crate::save`].
    ///
    /// **Every trigger lands here.** The loop calls it for the console's
    /// `save`, printing what it answers; the game calls it itself for its own
    /// key or button, its autosave and its close, where each arises, so a
    /// save asked for on a tick writes that tick's state. A game with a
    /// dedicated server points the server's console at the same writer.
    ///
    /// **The default refuses** with
    /// [`SaveFailure::Unsupported`](crate::save::SaveFailure::Unsupported), on
    /// [`submit_sim_set`](Self::submit_sim_set)'s terms: a game that keeps no
    /// save has nothing to write, and the console says so rather than
    /// reporting a save nothing took.
    ///
    /// # Errors
    ///
    /// A [`SaveFailure`](crate::save::SaveFailure) naming why nothing was
    /// written: this game takes no saves, keeps them nowhere, will not save
    /// now, or the write failed.
    fn save(
        &mut self,
        request: crate::save::SaveRequest,
    ) -> Result<crate::save::Saved, crate::save::SaveFailure> {
        let _ = request;
        Err(crate::save::SaveFailure::Unsupported)
    }

    /// The settings this game edits, for the console to edit the same ones.
    ///
    /// **A run has one settings file, so it has one stack.** A game with a
    /// settings screen reads keys, writes them and saves them; so does the
    /// debug console. Given a copy each, a key set on the screen is not what
    /// the console prints and whichever of the two saves last wins — which is
    /// what this seam exists to stop. A game that hands its stack over here has
    /// the console's `music_volume` and its own fader on one key in one file.
    ///
    /// [`SharedSettings`](crate::settings::SharedSettings) rather than a
    /// borrow, for [`Deferred`](crate::settings::Deferred)'s reason: the
    /// console's host reaches a binding as `&mut dyn Any` and can hold nothing
    /// borrowed. That type's docs are where the rest of the argument is.
    ///
    /// **Asked once, by [`Loop::new`]**, so the stack a game hands over is the
    /// one the console has for the whole run. A game that swaps its stack
    /// afterwards has two again, and nothing here can tell.
    ///
    /// The `None` default carries [`actions`](Self::actions)' argument: a game
    /// with no settings screen edits no keys, so there is nothing of its own
    /// for the console to share and the loop opens the run's own stack. That is
    /// every sample in this workspace but `apps/options`, and none of them
    /// writes a line to say so.
    fn settings(&self) -> Option<crate::settings::SharedSettings> {
        None
    }

    /// Move one `[engine.audio]` bus's gain on the mixer this game plays
    /// through.
    ///
    /// Debug-console slice 5's one open seam (`docs/tooling.md`), and
    /// [`actions`](Self::actions)' shape for
    /// [`Deferred`](crate::settings::Deferred)'s reason: a console write reaches
    /// its host as `&mut dyn Any` and cannot hold a borrow of the mixer, so it
    /// records the gain and `Loop::drain_console` hands it here, where the
    /// game is. A mixer **is** the game's — the engine builds none and
    /// [`SettingsSource::apply_audio_gains`] is a game calling it — so this is
    /// the only way the loop can reach one.
    ///
    /// A gain is linear and in `0..=1`; [`Mixer::set_bus_gain`](crcbl_audio::mixer::Mixer::set_bus_gain)
    /// clamps and is what an override forwards to.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::settings::Unsupported) where this game holds no
    /// mixer, which is what the default answers. It is a refusal rather than a
    /// silent `Ok` on purpose: the loop prints the refusal and names this seam,
    /// so a game that never overrode it says so instead of reporting a gain it
    /// never applied.
    fn set_bus_gain(
        &mut self,
        bus: crcbl_audio::mixer::Bus,
        gain: f32,
    ) -> Result<(), crate::settings::Unsupported> {
        let _ = (bus, gain);
        Err(crate::settings::Unsupported)
    }

    /// The run is ending, for `exit`: this game's last chance to act on its
    /// own state — a save on close is what it is for.
    ///
    /// Called once, by [`Loop::finish`], on every way a run ends — a close, a
    /// budget, a typed `quit`, a failed frame — before
    /// [`summary`](Self::summary) and before the GPU and the window are
    /// released, so the window is still the game's while it runs. A page closing
    /// reaches it through `pagehide`, whose storage drain runs after this
    /// returns, so a write queued here reaches the disk. Which reasons are worth acting on is
    /// the game's call: a run stopped by its frame budget was told when to
    /// stop, and one stopped by a failed frame may not be the run it was.
    ///
    /// It cannot hold the close: the loop has already accepted it. A failure
    /// in here is the game's to log, and teardown goes on regardless.
    ///
    /// The empty default carries [`debug_sections`](Self::debug_sections)'
    /// argument: nothing is verified by this method, and a game that keeps
    /// nothing between runs has nothing to do on the way out.
    fn exiting(&mut self, exit: ExitReason) {
        let _ = exit;
    }

    /// Adds this game's own fields to the run's shared ones.
    fn summary(&self, run: RunSummary) -> Self::Summary;

    /// Logs the one line a finished run is worth.
    ///
    /// Which numbers those are is the only thing that ever differed between the
    /// samples' browser entry points: breakout has a score, horde a time
    /// survived and a kill count, and no shared shape covers both without
    /// inventing a summary type neither wanted.
    fn log_summary(summary: &Self::Summary);
}

/// The parts of a loop that come from the command line rather than the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopConfig {
    /// The fixed timestep, in hertz.
    pub tick_hz: u32,
    /// Stop after this many **presented** frames — see [`FrameBudget`].
    pub frames: Option<u64>,
    /// Whether the debug panel starts visible.
    pub debug_overlay: bool,
    /// Whether to idle between frames. False for a headless run, which has no
    /// compositor to wait on and would otherwise sleep through its budget.
    pub windowed: bool,
    /// The most frames a second the loop will run.
    ///
    /// Applied to [`Booted::clock_source`] by [`Loop::new`], and a no-op on the
    /// manual clock a headless run gets — see [`Clock::set_limit`]. A game that
    /// exposes this as a user setting calls that method on
    /// [`Loop::clock_source_mut`] when the setting changes; this is only the
    /// value the run starts at.
    ///
    /// **Held under the player's `[engine.video] frame_limit` first**, off
    /// [`GameGpu::video`], so this is what the game asks for rather than what
    /// the loop runs at. A player who capped the rate lower keeps their cap and
    /// one who wrote nothing changes nothing; see [`FrameLimit::clamped_to`].
    pub limit: FrameLimit,
    /// Console lines [`Loop::new`] runs before the first frame, after the
    /// player's `autoexec.cfg` — [`Common::exec`](crate::args::Common::exec),
    /// which says why they exist.
    ///
    /// Run whatever this run's [`SettingsSource`] is, headless included: the
    /// autoexec is gated on a settings file because nobody asked for it, and
    /// these were asked for by name. A browser build has no command line and
    /// passes none.
    pub exec: Vec<String>,
}

/// The frame, owned by the engine.
///
/// What five samples' `app.rs` each spelled out: pump the shell, route the
/// input, run the ticks the clock owes, draw, present. The parts that genuinely
/// differed are [`HostedGame`] and [`GameGpu`].
///
/// # This is not the only way in
///
/// `apps/bare` drives the same public pieces — [`GpuContext`], [`Pending`],
/// [`FrameBudget`] — with a loop it writes itself, and
/// `crates/crcbl/tests/seam_from_outside.rs` guards that path. A game that wants the
/// frame back takes it; this type is the default, not the toll gate.
pub struct Loop<S: Shell + ?Sized, G: HostedGame> {
    shell: Box<S>,
    window: WindowId,
    gpu: G::Gpu,
    game: G,
    clock_source: Clock,
    frame_clock: crcbl_core::FrameClock,
    /// Reused every frame, so a steady-state frame does not allocate a fresh
    /// draw list.
    draw_list: crcbl_ui::draw_list::DrawList,
    menus: crcbl_ui::menu::MenuSet<G::MenuKind>,
    /// What drives [`Self::menus`] from the keyboard: [`menu_actions`], fed by
    /// [`MenuPump`] and kept across frames for its held keys and repeats.
    menu_actions: crate::input::ActionMap,
    /// Where the pointer was last seen and whether its button is down — both
    /// are needed across frames, see [`PointerCapture`].
    pointer: PointerCapture,
    debug: crcbl_ui::DebugOverlay,
    /// The debug console: the registry, the panel and the host every command is
    /// run over.
    ///
    /// Built at [`Loop::new`] because the gather happens once — see
    /// [`crate::debug_console::engine_tables`] — and drawn last in the frame, so
    /// nothing covers it.
    console: crate::debug_console::Console,
    /// The join between the shell and the console's text field: the key events
    /// and committed text that become one frame's edits, and the clipboard
    /// calls the field's copy, cut and paste ask for.
    ///
    /// One pump for the loop rather than one per field, because it is the
    /// **shell** that has one clipboard and answers one read at a time; the
    /// answers it matches by request id are routed to the field that asked.
    text_pump: crate::text_input::TextPump,
    /// The on-screen button that opens and closes the console.
    ///
    /// The loop's rather than each game's, unlike [`PauseControl`], because
    /// nothing about the console is a game's — see
    /// [`console_button`]. Drawn after the panel and hit-tested against
    /// contacts.
    console_button: ConsoleButton,
    /// `[engine.video] ui_scale`: read off the console's stack at
    /// [`Loop::new`], and moved by console writes or host settings requests.
    ///
    /// Kept rather than read each frame, because the read warns on a value it
    /// cannot use and a warning a frame is not a warning.
    ui_multiplier: f32,
    /// Window pixels per logical pixel for the loop's own UI **this frame** —
    /// the menus, the debug overlay, the console and its button. See
    /// [`Loop::ui_scale`].
    ui_scale: f32,
    /// The debug view this loop has already put into force, or [`None`] before
    /// the first frame has looked.
    ///
    /// [`crate::debug_view::r_debug_view`] is the value; this is the memory that
    /// makes [`Self::apply_debug_view`] an **edge**. Writing it every frame
    /// instead would take the view away from a sample that sets its renderer's
    /// switches for a reason of its own, and writing it never would leave a
    /// console line with nothing to act on.
    debug_view: Option<crcbl_render::DebugView>,
    /// What each pass has cost over the run, beside the overlay's frame total.
    ///
    /// Not in [`Self::debug`] because it cannot be: `crcbl-ui` is below
    /// `crcbl-render` and is not allowed to know a render pass exists, which is
    /// the same reason [`crcbl_render::FrameTimings`] contributes its own debug
    /// section from the renderer's side. Fed from [`Self::record_frame_cost`]
    /// and read by [`Self::finish`].
    passes: crcbl_render::PassStats,
    /// The capture `CRCBL_PROFILE_CAPTURE` asked for, recorded each frame in
    /// [`Self::record_frame_cost`] and written by [`Self::finish`]. See
    /// [`crate::profile`].
    profile: Option<crate::profile::Requested>,
    /// Whether the simulation is stopped. **The loop owns this, not the game.**
    /// Pause is not something a simulation does — it is the loop declining to
    /// advance it — and a `Paused` state inside the game would put a value in
    /// the summary that a headless scripted run could reach.
    paused: bool,
    /// Keys forwarded to the game as pressed and not yet released, so focus
    /// loss can release them — see [`lose_focus`].
    held_keys: Vec<crcbl_core::input::KeyCode>,
    /// Non-primary pointer buttons forwarded to the game as pressed and not yet
    /// released, so focus loss can release them.
    ///
    /// [`Self::held_keys`] for the wheel click and the context button, and it
    /// exists for exactly the one repair: no platform sends the release for a
    /// button that was down when the window went away, and a viewer whose pan
    /// drag survived an alt-tab would jump the model the next time the pointer
    /// came back. The primary button's half of this is
    /// [`Self::pointer_in_game`].
    held_buttons: Vec<crcbl_core::input::PointerButton>,
    /// Whether the game was told the pointer button is down and not yet told it
    /// came up.
    ///
    /// The pointer's half of [`Self::held_keys`], and it exists for the same two
    /// repairs: a release must reach a game that was told about the press even
    /// if a menu opened in between, and focus loss must deliver one that no
    /// platform will send. A game left holding the button sees no *edge* on the
    /// next tap, so the bug is not a stuck paddle — it is a button that stops
    /// working.
    pointer_in_game: bool,
    /// Whether the press the pointer is holding was made **on a panel**, and so
    /// whether a menu may act on it.
    ///
    /// [`Self::pointer_in_game`]'s opposite number, and the two are exclusive by
    /// construction: a press goes to the game or to the menu depending on
    /// whether one was on screen when it landed, and it stays there until it is
    /// released. Without this a menu opened under a held pointer — which on a
    /// phone is any menu opened while a finger holds an on-screen control —
    /// fires the button that happens to appear beneath it.
    menu_owns_press: bool,
    /// Contacts the game was told began and not yet told ended, with where each
    /// was last seen.
    ///
    /// The contact's half of [`Self::held_keys`], and it exists for the same
    /// repair: focus loss must deliver an end no platform sends. A cancel and
    /// not a release, because the player did not lift the finger — see
    /// [`TouchUpdate::phase`].
    live_contacts: Vec<(crcbl_core::input::ContactId, glam::Vec2)>,
    /// Which contact the platform is **also** reporting as the emulated
    /// pointer, while it is down.
    ///
    /// The seam carries no flag for it, so it is re-derived from the rule every
    /// backend that sets [`ShellCaps::TOUCH`](crcbl_shell::ShellCaps::TOUCH)
    /// owes — the browser's, which the others must match: the emulated pointer
    /// is the **first contact of a gesture**, the one down while no other is,
    /// and no later finger inherits it when that one lifts.
    ///
    /// It is not a pointer the engine synthesizes and nothing reads a position
    /// off it: it exists so [`Self::menu_contact`] can skip the one finger the
    /// menu already hears about through the pointer. Without it a one-finger tap
    /// on a button would arrive twice and fire twice — which for `FULLSCREEN` is
    /// a toggle that does nothing at all.
    pointer_contact: Option<crcbl_core::input::ContactId>,
    /// The contact holding a press **on the panel on screen**, if any.
    ///
    /// [`Self::menu_owns_press`] for fingers, and it is what makes a menu
    /// reachable while another contact holds an on-screen control: only the
    /// primary contact drives the pointer, so a thumb on a stick leaves every
    /// other finger with no way to press a button at all. A contact is the
    /// menu's only if it *landed on a button* while a panel was up — a finger
    /// that came down on the field before the panel did stays the game's, and
    /// one that lands on the panel's background is nobody's.
    ///
    /// One at a time, like the pointer's single capture: first come, first
    /// served, which is the rule every other control here follows.
    menu_contact: Option<crcbl_core::input::ContactId>,
    /// What [`HostedGame::pointer_mode`] answered on the last frame that
    /// changed its mind.
    ///
    /// Kept beside [`Self::pointer_mode`] rather than folded into it because
    /// the two disagree on a shell that cannot honour the request, and each is
    /// load-bearing on its own: comparing only against what the *shell* was
    /// told would re-log a declined lock every frame, and comparing only
    /// against what the *game* asked would leave a refusal looking like it
    /// landed.
    pointer_asked: PointerMode,
    /// What the shell was last told, which is the request clamped to what
    /// [`Shell::caps`] says the backend can do.
    pointer_mode: PointerMode,
    /// The cursor the shell was last told to draw, or `None` for hidden.
    ///
    /// One field where the pointer mode needs two: there is no capability to
    /// clamp a cursor against, so what the game asked for and what the shell
    /// was told cannot disagree. It starts where every backend's
    /// [`Shell::create_window`] leaves it, so a game that never overrides
    /// [`HostedGame::cursor`] issues no call at all.
    cursor: Option<CursorIcon>,
    /// Where this loop's pad events come from, or `None` for a run with no
    /// pads — which costs a frame one branch. See [`pads`].
    pads: Option<Box<dyn PadSource>>,
    /// The pad buttons a menu has taken from the game — see
    /// [`HostedGame::gamepad_event`].
    pad_claims: pad_claims::PadClaims,
    /// Whether the window has focus, as of the last focus event the shell
    /// sent; a run starts focused. Pads are not delivered while it is false.
    focused: bool,
    mode: ModeRequest,
    /// The display change waiting on the player, and the prompt that asks
    /// about it — see [`confirm`].
    confirm: confirm::ConfirmPrompt,
    /// Where a kept change is written: the run's own settings file, or
    /// nowhere on a headless run — [`SettingsSource::for_run`]'s rule, which
    /// is the console's too.
    settings_source: SettingsSource<'static>,
    budget: FrameBudget,
    ticks: u64,
    events: u64,
    windowed: bool,
}

impl<S: Shell + ?Sized, G: HostedGame> std::fmt::Debug for Loop<S, G> {
    /// Hand-written because the game's associated types are the game's and need
    /// not be `Debug`; what a reader wants from this is where the run has got
    /// to.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loop")
            .field("window", &self.window)
            .field("paused", &self.paused)
            .field("ticks", &self.ticks)
            .field("events", &self.events)
            .field("budget", &self.budget)
            .finish_non_exhaustive()
    }
}

/// What the loop logs when a bundle's `apply_video` answers
/// [`Unsupported`](crate::settings::Unsupported): the bundle has no renderer
/// (`apps/options`, `apps/hud`), or the device refused the anisotropy's
/// sampler, which [`apply_video_to`](crate::settings::apply_video_to) has
/// already warned about with the device's answer. The answer does not say
/// which, so the line names both.
const VIDEO_NOT_IN_FORCE: &str = "`[engine.video]` is not all in force on this bundle: it has no \
                                  renderer, or a refused value was logged above";

impl<S: Shell + ?Sized, G: HostedGame> Loop<S, G> {
    /// Assembles a loop around a game, on parts start-up already produced.
    ///
    /// [`Booted`] is what both bring-up paths hand over — the blocking one
    /// builds it from [`wait_for_configure`] and its own `Gpu::open`, the
    /// browser's from [`PolledBoot::poll`] — so there is one struct literal for
    /// the loop rather than one per path per game.
    pub fn new(booted: Booted<S, G::Gpu>, game: G, config: LoopConfig) -> Self {
        // Here rather than at every bring-up path's `Clock::new`, because this
        // is the one place both of them pass through and the one place the
        // command line's value is already in hand. A manual clock ignores it.
        //
        // The player's file is applied here too, for the same reason and one
        // more: it is a *ceiling*, so it has to meet the game's own value, and
        // this is where that value arrives. Fifteen samples build a
        // `LoopConfig` and none of them would have remembered to do it.
        let mut clock_source = booted.clock_source;
        clock_source.set_limit(config.limit.clamped_to(booted.gpu.video().frame_limit));
        // **The renderer half of the section, put into force before the first
        // frame**, through the seam a console write uses. The effect request a
        // bundle may build its renderer from carries the effects and the
        // antialiasing tier and nothing else, so without this the render scale
        // and the anisotropy every start-up layer (`--set`, the settings file)
        // asked for waited for the first settings write to reach the frame —
        // and a bundle that never reads the request lost the effects and the
        // tier as well.
        //
        // **`GameGpu::apply_video` and not `GpuStage`**, which a live write
        // goes through: the process-global half was applied while the context
        // opened, and a sample may have overridden a knob of it since — from
        // its own command line, between `Gpu::open` and here — which a second
        // application would undo.
        let mut gpu = booted.gpu;
        let video = *gpu.video();
        if gpu.apply_video(&video).is_err() {
            log::debug!("settings: {VIDEO_NOT_IN_FORCE}");
        }
        // **The console's gather, and the one place it happens.** The engine's
        // tables plus the game's, with `crcbl-console`'s own built-ins added by
        // `gather` itself. The settings stack is read here a second time
        // — `GpuContext` read the `[engine.video]` section while it opened and
        // kept the section rather than the file — because the console edits and
        // saves keys no renderer holds, and because a headless run must take
        // neither: `SettingsSource::for_run` is the rule, stated once, and a run
        // with no file to read is a run with nowhere to save.
        let source = SettingsSource::for_run(!config.windowed);
        // The console, booted — the game's stack or the run's source, saving
        // only where there is a file, the engine's tables and the game's, then
        // `autoexec.cfg` and the command line's `--exec` lines. One function
        // rather than this block, because a game running its own loop boots
        // the same console through it; `Console::boot` says why each choice is
        // the one it is.
        let mut console = crate::debug_console::Console::boot(
            G::NAME,
            source,
            game.settings(),
            [G::console_table()],
            &config.exec,
        );
        let ui_multiplier = crate::settings::ui_scale(&console.host_mut().stack());
        // **The player's display mode, put into force before the first
        // frame.** The window was opened the game's way — windowed, unless the
        // command line said `--fullscreen` — and a file that says borderless
        // replaces the first of those and not the second: the person starting
        // the run outranks the file, as `--set` does. A file that says
        // windowed therefore changes nothing here. See
        // `crate::settings::display_mode` for why this key replaces rather
        // than clamps.
        let mut shell = booted.shell;
        let opened_in = ModeRequest::mode(shell.as_ref(), booted.window);
        if let Some(wanted) = crate::settings::display_mode(&console.host_mut().stack())
            && wanted.is_borderless()
            && opened_in.is_some_and(|mode| !mode.is_borderless())
        {
            match shell.set_mode(booted.window, wanted) {
                Ok(()) => log::info!("shell: asked for {wanted}, as the settings file says"),
                Err(error) => log::warn!("shell: the settings file asked for {wanted}: {error}"),
            }
        }
        Self {
            shell,
            window: booted.window,
            gpu,
            game,
            clock_source,
            frame_clock: crcbl_core::FrameClock::new(config.tick_hz),
            draw_list: crcbl_ui::draw_list::DrawList::new(),
            menus: G::menus(),
            menu_actions: menu_actions(),
            pointer: PointerCapture::new(),
            debug: crcbl_ui::DebugOverlay::with_visible(config.debug_overlay),
            console,
            text_pump: crate::text_input::TextPump::new(),
            console_button: ConsoleButton::new(),
            ui_multiplier,
            ui_scale: 1.0,
            debug_view: None,
            passes: crcbl_render::PassStats::new(),
            profile: crate::profile::Requested::from_env(),
            paused: false,
            held_keys: Vec::new(),
            held_buttons: Vec::new(),
            pointer_in_game: false,
            menu_owns_press: false,
            live_contacts: Vec::new(),
            pointer_contact: None,
            menu_contact: None,
            pointer_asked: PointerMode::Free,
            pointer_mode: PointerMode::Free,
            cursor: Some(CursorIcon::Default),
            pads: pads::for_run(config.windowed),
            pad_claims: pad_claims::PadClaims::default(),
            focused: true,
            mode: ModeRequest::new(),
            confirm: confirm::ConfirmPrompt::new(),
            settings_source: source,
            budget: FrameBudget::new(config.frames),
            ticks: 0,
            events: booted.events,
            windowed: config.windowed,
        }
    }

    /// One frame: pump, route, tick the simulation to catch up with the clock,
    /// draw, present.
    ///
    /// # The trace's frame boundary is here
    ///
    /// [`crcbl_core::trace::drain`] is called once per call to this, after the
    /// body — which owns the outermost span — has returned and its guard has
    /// dropped. A drain does not disturb a span that is open across
    /// it, it *splits* it, so a drain inside the frame span would put every
    /// frame's begin in one snapshot and its end in the next and leave
    /// [`crate::perf::frame_cpu_time`] with no whole frame to read. Here is also
    /// the one place both drivers pass through: the native [`drive`] and the
    /// browser's `crcbl::web::App` both step this method and neither has to know
    /// the trace exists.
    ///
    /// # Errors
    ///
    /// [`LoopError`] if the shell or the GPU failed.
    pub fn frame(&mut self) -> Result<Flow, LoopError<G::Error>> {
        if self.budget.is_spent() {
            return Ok(Flow::Stop(ExitReason::FrameBudget));
        }

        // **Deliberately outside the frame span.** This is the loop idling with
        // nothing to do, and a CPU frame time that counted the compositor's idle
        // timeout would be the timeout on every still frame — larger than any
        // GPU total, and "CPU-bound" as the answer to a question it never looked
        // at. `crate::perf` says which spans are work and which are waiting.
        //
        // **Only up to the limiter's next deadline, and not at all without
        // one.** A fixed idle here was paid in full on every frame of a
        // rendering game — nothing but input wakes a Win32 or X11 wait — which
        // put a 180 Hz panel's frames past every other vblank. The limiter owns
        // pacing; this only lets input arrive during time it would have slept.
        //
        // **While the frame is held, until the next tick instead.** No frame
        // will render at the limiter's deadline, so the only things worth
        // waking for are the answer — an event, which ends the wait — and the
        // simulation, which keeps its schedule whether or not anyone is
        // looking. See `Loop::held_idle`.
        if self.windowed {
            let idle = if self.frame_held() {
                self.held_idle()
            } else {
                self.clock_source.idle()
            };
            if let Some(idle) = idle {
                self.shell.wait_events(Some(idle));
            }
        }

        let flow = self.frame_body();
        self.record_frame_cost();
        flow
    }

    /// Whether the bundle's context is waiting for the window system to ask
    /// for a frame — see [`GameGpu::presenting_context`]. Never, for a bundle
    /// with no context.
    fn frame_held(&mut self) -> bool {
        self.gpu
            .presenting_context()
            .is_some_and(|context| !context.frame_due())
    }

    /// How long a held frame may sleep in [`Shell::wait_events`]: until the
    /// next tick comes due, read off the frame clock on the timeline the
    /// clock source feeds it.
    ///
    /// **Always bounded.** The limiter may have no deadline at all — no limit,
    /// or one already passed — but a held frame always has a tick ahead of it
    /// once a frame has been presented, which is the only way a frame comes
    /// to be held. A wait with no bound would be the simulation stopping with
    /// the display, which is the one thing holding frames must not do; one
    /// bounded by nothing but the limiter would spin on a run with no limit.
    ///
    /// `None` on a manual clock, which [`Clock::idle`] says never waits: its
    /// time moves only when the loop steps it, so no wait brings a tick
    /// nearer.
    fn held_idle(&self) -> Option<Duration> {
        if !matches!(self.clock_source, Clock::Real(_)) {
            return None;
        }
        self.frame_clock
            .next_tick_due()?
            .checked_sub(self.clock_source.elapsed())
            .filter(|idle| !idle.is_zero())
    }

    /// The frame proper, with the outermost span open across all of it.
    fn frame_body(&mut self) -> Result<Flow, LoopError<G::Error>> {
        let _frame = crcbl_core::trace::span(crate::perf::FRAME_SPAN);
        let input = crcbl_core::trace::span(crate::perf::INPUT_SPAN);

        // **One scale for the loop's own UI across the whole frame**, so the
        // hit tests below and the drawing after the overlay cut agree about
        // where every rectangle is. A console write to `ui_scale` in this
        // frame is the next frame's.
        self.ui_scale = self.window_ui_scale();

        // **Carrying the pointer, not defaulting it.** A batch with no pointer
        // event in it has not moved the cursor, and a menu whose hover state
        // reset every still frame would flicker.
        let mut pending = self.pointer.pending();
        // The game's map keeps its resolution trace while the debug panel
        // shows, for the input section to read (`crate::input_inspector`), and
        // pays nothing for it otherwise. Before the pump, so this frame's
        // presses are in it.
        if let Some(actions) = self.game.actions() {
            actions.set_tracing(self.debug.is_visible());
        }
        let game = &mut self.game;
        // **Last frame's menu, deliberately.** The pump runs before this
        // frame's state is known, and the menu the player is pressing keys at
        // is the one that was on screen when they pressed them. The confirm
        // prompt is a panel too, drawn over the game's, and while it is up it
        // is the panel the input goes to.
        let prompting = self.confirm.is_showing();
        let showing = self.menus.current().is_some() || prompting;
        // Last frame's answer, for `showing`'s reason. While the game captures,
        // a panel can be on screen and still take no input — see
        // `HostedGame::captures_input` — so the input half of every check
        // below reads `menu_input` rather than `showing`.
        let capturing = game_captures(&*game, self.console.is_open());
        let menu_input = showing && !capturing;
        pending.pause_key_is_games = capturing;
        // **Last frame's console, for `showing`'s reason.** The panel the player
        // is typing at is the one that was on screen when they typed, and the
        // toggle this batch carries is applied below rather than mid-pump.
        let console_showing = self.console.is_open();
        // Last frame's answer, for `showing`'s reason once more: the pump reads
        // the edits a key makes, and whether the field was taking them is a
        // fact about the tree that was on screen when the key was pressed.
        let console_editing = self.console.is_editing();
        let console = &mut self.console;
        let text_pump = &mut self.text_pump;
        // Last frame's duration, which is the time since the last pump: this
        // frame's clock is not advanced until after the input is read.
        let since_last_pump = self.frame_clock.render_dt_secs();
        // The pad's half of what the menu claims, read before the pump
        // borrows the map.
        let panel_has_input = menu_input || console_showing;
        let menu_pad_buttons = menu::menu_pad_buttons(&self.menu_actions);
        let pad_claims = &mut self.pad_claims;
        let mut menu = MenuPump::over_prompt(
            &mut self.menus,
            prompting.then(|| self.confirm.menus_mut()),
            &mut self.held_keys,
            &mut self.menu_actions,
            menu_input && !console_showing,
            console_showing,
            since_last_pump,
        );
        // The character the toggling key produced, which must not be typed into
        // the field it just opened — debug-console decision 5. Set from the key
        // event itself rather than from `Pending::toggle_console`, because a
        // *repeat* of the key commits text too and does not toggle anything.
        let mut swallow_text = false;
        let gpu = &mut self.gpu;
        self.shell.pump(&mut |event| {
            // **Every event, before anything can return early**: a frame
            // request's answer, or the window's destruction after which none
            // will come, is what lets a held frame present.
            if let Some(context) = gpu.presenting_context() {
                context.observe(&event);
            }
            if toggles_console(&event) {
                swallow_text = true;
            }
            // The window's business, the pointer, focus loss and the loop's
            // four reserved keys are all folded by `Pending::observe`; the
            // console takes the keys it acts on itself and the text pump the
            // ones that edit its field; the menu's three, the console's blanket
            // claim and the held-key list are `MenuPump`'s. What comes back
            // from that is the key the *game* should see.
            if pending.observe(&event) == Handled::Loop {
                if let Some(code) = fresh_press(&event)
                    && let Some(by) = reserved_key_use(code)
                    && let Some(actions) = game.actions()
                {
                    actions.trace_claimed(crate::input::TracedInput::Key(code), by);
                }
                return;
            }
            if swallow_text && matches!(event, ShellEvent::TextCommit { .. }) {
                swallow_text = false;
                return;
            }
            if console_showing {
                console.observe(&event);
            }
            // **Whatever the console is doing**, because the clipboard answer
            // this matches by request id may arrive frames after the panel that
            // asked for it was shut.
            text_pump.observe(&event, console_editing);
            if !console_showing && let ShellEvent::TextCommit { text, .. } = &event {
                game.text_event(text);
            }
            // **Every key, open console or not**, so the map hears the release
            // of a key held into the panel — which is what lets the console
            // open without the loop letting go of the menu's keys by hand.
            if let Some((code, pressed)) = menu.observe(&event) {
                game.key_event(code, pressed);
            } else if let Some(code) = fresh_press(&event)
                && let Some(actions) = game.actions()
            {
                // A fresh press the pump kept from the game: the open console
                // claims every key, a panel with input the keys it binds.
                let by = if console_showing {
                    "the console"
                } else {
                    "the loop's menu"
                };
                actions.trace_claimed(crate::input::TracedInput::Key(code), by);
            }
        });
        // Steam, between the two: after the shell, as its overlay is a focus
        // loss like the window's, and before the pads, whose Steam Input
        // devices arrive in this pump.
        #[cfg(all(
            feature = "steam",
            target_pointer_width = "64",
            any(target_os = "linux", target_os = "windows", target_os = "macos")
        ))]
        let overlay_opened = steam::pump(&mut *game);
        #[cfg(not(all(
            feature = "steam",
            target_pointer_width = "64",
            any(target_os = "linux", target_os = "windows", target_os = "macos")
        )))]
        let overlay_opened = false;
        // **The pads, after the shell's events and in the same pump**, so the
        // menu hears them on last frame's panel exactly as it heard the keys.
        // Each event goes to the menu's map and to the game once each, the
        // game's with the buttons the menu claimed cleared, and never to the
        // game's own map: see `HostedGame::gamepad_event`.
        //
        // **Not while the window is unfocused.** A pad reports whatever has
        // focus, and a player who alt-tabbed away is not playing: the events
        // are still polled, so none are left to arrive stale on refocus, and
        // handed to nobody.
        self.focused = pending.focus.unwrap_or(self.focused);
        let focused = self.focused;
        if let Some(pads) = &mut self.pads {
            pads.poll(&mut |event| {
                if !focused {
                    return;
                }
                menu.observe_pad(&event);
                game.gamepad_event(&pad_claims.for_game(&event, panel_has_input, menu_pad_buttons));
            });
        }
        // The pad's pause is the key's, so it closes an open console first
        // below; and East on a paused panel resumes, which is what Escape does
        // there.
        pending.toggle_pause |= !capturing && (menu.pause || (menu.back && self.paused));
        let from_keyboard = menu.activated;
        self.events += pending.count;
        // Hit-tested against **this** frame's layout, which is why the pointer
        // is resolved here and not inside the pump: the rectangles depend on the
        // framebuffer's size, and a click checked against last frame's would
        // miss on the frame a resize lands.
        // Before `resolve`, which is what folds this batch's position in: a
        // frame whose pump carried no pointer event has not moved the pointer,
        // and a game told it moved to where it already was would treat a resting
        // cursor as the player asking for something every frame.
        let pointer_moved = pending.pointer != self.pointer.at();
        let pointer_input = self.pointer.resolve(&pending);
        // The same pointer in the logical pixels the loop's own UI is laid out
        // in, which is what every hit test against it below is made with.
        let ui_pointer = crcbl_ui::PointerInput {
            pos: pointer_input.pos / self.ui_scale,
            ..pointer_input
        };
        // **A press that began before the panel did is not the panel's.**
        //
        // `UiState` latches a button while the pointer is *down* over it, so a
        // pointer that was already held when a menu opened latches whatever
        // button appeared underneath and fires it on release — a click the
        // player never made on a panel that was not there when they pressed.
        // Rare with a mouse, and the ordinary case on a phone: the thumb
        // holding an on-screen stick **is** the emulated pointer, so every menu
        // opened with the other hand opens under a held press.
        //
        // The rule is the mirror of the one three lines down, where a press
        // over a panel does not reach the game: whoever the press was made on
        // keeps it until it is released.
        if pending.pointer_pressed && menu_input {
            self.menu_owns_press = true;
        }
        // **The console is over everything, so it gets the pointer first.** It
        // answers whether the cursor is on the panel; a press there is the
        // console's and must not also latch a menu button underneath it, which
        // is `menu_owns_press`' rule applied to a panel the loop draws last.
        // **Against last frame's panel, deliberately.** The console's own frame
        // runs below, after the toggle this batch may carry, so that a panel
        // opened by a key or by the on-screen button is built and drawn on the
        // frame it opened. What is wanted *here* is only whether the press
        // belongs to the console rather than to a menu under it, and the panel
        // is the top `CONSOLE_HEIGHT_FRACTION` of the frame whichever frame you
        // ask on — a resize is the one case this is a frame behind.
        let console_took_pointer = self.console.covers(ui_pointer.pos);
        let panel_pointer = crcbl_ui::PointerInput {
            down: ui_pointer.down && self.menu_owns_press && !console_took_pointer,
            released: ui_pointer.released && self.menu_owns_press && !console_took_pointer,
            ..ui_pointer
        };
        let extent = self.ui_extent();
        let from_pointer = if prompting {
            self.confirm
                .menus_mut()
                .point(extent, self.gpu.atlas(), panel_pointer)
        } else {
            self.menus.point(extent, self.gpu.atlas(), panel_pointer)
        };
        if pending.pointer_released {
            self.menu_owns_press = false;
        }
        for id in [from_keyboard, from_pointer].into_iter().flatten() {
            if prompting {
                self.answer_prompt(id);
            } else if let Some(action) = MenuAction::from_id(id, G::menu_action) {
                self.apply(action)?;
            }
        }

        // **Contacts before the pointer**, which is the order they exist in:
        // the finger is the event, and the emulated pointer is derived from it
        // by the platform. A game whose on-screen control took the contact has
        // to be able to say that the pointer press the *same* finger raised is
        // that control's and not a flap — see
        // [`PauseControl::takes_pointer`](pause::PauseControl::takes_pointer) —
        // and it can only say so once it has heard about the finger.
        //
        // One call per event and none merged, because a tap is a `Began` and an
        // `Ended` in one batch and a game that only heard the last of them
        // would never see a finger land.
        // **Where the console's own on-screen button is**, laid out from this
        // frame's extent so a contact in this batch is hit-tested against the
        // rectangle the frame is about to draw rather than the last one's. In
        // logical pixels: a contact arrives normalised, so the button maps it
        // onto the logical extent and needs no scale of its own.
        self.console_button
            .layout(self.ui_extent(), self.gpu.atlas());
        for touch in std::mem::take(&mut pending.touches) {
            let at = normalised(touch.at, self.gpu.extent());
            // Before the bookkeeping below moves it: the first contact of a
            // gesture is the one down while `live_contacts` is empty, which is
            // exactly the rule the platform used to pick the finger it emulates
            // the pointer with. See `Self::pointer_contact`.
            if matches!(touch.phase, crcbl_core::input::TouchPhase::Began)
                && self.live_contacts.is_empty()
            {
                self.pointer_contact = Some(touch.contact);
            }
            self.live_contacts.retain(|(id, _)| *id != touch.contact);
            if touch.phase.ends_contact() {
                if self.pointer_contact == Some(touch.contact) {
                    self.pointer_contact = None;
                }
            } else {
                self.live_contacts.push((touch.contact, at));
            }
            // **A finger has arrived**, which is what puts the console's own
            // on-screen keyboard and this button on screen at all — see
            // `crate::debug_console::Console::note_contact`. Every contact,
            // including the ones the button below refuses, for that method's
            // reason.
            self.console.note_contact();
            let update = TouchUpdate {
                contact: touch.contact,
                phase: touch.phase,
                at,
            };
            // **The console's button before the menu and the game**, which is
            // the order `console_took_pointer` already puts the panel in: the
            // console is drawn over everything, so a finger that landed on it
            // landed on nothing underneath.
            if self.console_button.touch(update) {
                continue;
            }
            // The menu's turn at this finger, before the game's — the same
            // order the pointer's half above takes, and for the same reason: a
            // button fires on the batch the player pressed it in.
            if let Some(id) = self.route_contact_to_menu(&touch)
                && let Some(action) = MenuAction::from_id(id, G::menu_action)
            {
                self.apply(action)?;
            }
            self.game.touch_event(update);
        }

        // **The buttons and the wheel before the pointer**, so a press and the
        // movement that follows it inside one batch arrive in the order the hand
        // made them: a pan that started this frame must see this frame's motion,
        // or the first sixteen milliseconds of every drag are dropped. Neither
        // is offered to the menu first, because a menu claims neither — see
        // [`HostedGame::button_event`].
        for (button, pressed) in std::mem::take(&mut pending.buttons) {
            if pressed {
                if !self.held_buttons.contains(&button) {
                    self.held_buttons.push(button);
                }
            } else {
                self.held_buttons.retain(|held| *held != button);
            }
            self.game.button_event(button, pressed);
        }
        for delta in std::mem::take(&mut pending.scrolls) {
            // The wheel is the console's while it is open — it is the only thing
            // on screen with a scrollback — and the game's the rest of the time.
            if console_showing {
                self.console.scroll(delta);
            } else {
                self.game.wheel_event(delta);
            }
        }
        // Beside the button and wheel dispatch because a drop is the same kind
        // of thing: an event the loop has nothing of its own to say about. One
        // call per file, in the order the shell reported them — see
        // [`HostedGame::dropped_file`].
        for path in std::mem::take(&mut pending.dropped) {
            self.game.dropped_file(&path);
        }

        // What is left of the pointer once the menu and the game's own controls
        // have had it. `showing` is
        // last frame's menu for the same reason the keyboard's claim is: the
        // panel the player tapped is the one that was on screen when they did.
        let at = pointer_moved
            .then_some(pending.pointer)
            .flatten()
            .map(|point| normalised(point, self.gpu.extent()));
        // **The finger on the console's button is also the emulated pointer**,
        // and a game bound to a pointer press would flap or serve on the way to
        // opening the console. `ConsoleButton::takes_pointer` says so, and says
        // `false` on every machine nobody has touched.
        let console_button_took = self.console_button.takes_pointer(PointerUpdate {
            at,
            pressed: pending.pointer_pressed,
            ..PointerUpdate::default()
        });
        let pressed =
            pending.pointer_pressed && !menu_input && !console_took_pointer && !console_button_took;
        // `|| pressed` because a tap faster than a frame is one batch, and its
        // release has to go out with the press it answers — which on a phone is
        // every tap. Without it the game keeps the button down, and the *next*
        // tap raises no edge: the first one works and the second does nothing,
        // which is the shape a single-tap test cannot see.
        let released = pending.pointer_released && (self.pointer_in_game || pressed);
        // Delivered whether or not a menu is on screen, exactly as `at` is: a
        // place is not a command and neither is a movement, and a camera that
        // stopped following the hand while a panel was up would be a camera the
        // user cannot line up before dismissing it. What a menu claims is the
        // *press*, three lines above.
        let motion = pending.motion;
        if pressed || released || at.is_some() || motion.is_some() {
            self.pointer_in_game = (self.pointer_in_game || pressed) && !released;
            self.game.pointer_event(PointerUpdate {
                at,
                motion,
                pressed,
                released,
            });
        }

        // A settings row fired this frame: hand the limit it asked for to the
        // clock before it is advanced, so the frame about to run is the first
        // one the new cap paces.
        if let Some(limit) = self.game.take_pending_frame_limit() {
            self.clock_source.set_limit(limit);
        }
        // A display row fired: applied live and held for the player, here
        // where the window and the swapchain are in hand.
        if let Some((key, value)) = self.game.take_pending_change() {
            self.propose(&key, &value);
        }

        // **The console's takeover, and the held-key repair beside it.** A game
        // told a key is down and never told it came up walks south for the rest
        // of the run — the repair `MenuPump::observe` documents for a menu
        // opening over a held key, owed here for the same reason and discharged
        // the same way. The other direction needs nothing: the console claims
        // both edges of every key it takes, so the game sees matched pairs.
        // **The on-screen button folds into the key's own request**, so the
        // held-key repair below and the swallowed character above are the same
        // code for a tap as for a press — a second toggle path would be a
        // second place for a game to be left holding a key.
        //
        // **The loop's own map is not let go of here, and used to be.** The
        // console withheld every key from the map as well as from the game, so
        // a key held into it was never heard to come up and the menu's map had
        // to be released by hand. The console is in the context stack now:
        // `MenuPump` feeds the map every key whether or not the panel is up, so
        // the map hears the release itself.
        pending.toggle_console |= self.console_button.take_fired();
        if pending.toggle_console {
            if !self.console.is_open() {
                let game = &mut self.game;
                for key in std::mem::take(&mut self.held_keys) {
                    game.key_event(key, false);
                }
            }
            self.console.toggle();
        }
        // **The console's whole frame**, not only its hit test: the panel is an
        // element tree now, and a tree is built once — building it twice would
        // latch the **Send** button's click twice and take the field's edits
        // twice. Here, after the toggle, so a panel that opened on this batch is
        // built and drawn on this frame; and still in the input phase, so a line
        // the pointer submits reaches `drain_console` below on the frame it was
        // sent.
        self.console.frame(
            self.ui_extent(),
            self.gpu.atlas(),
            ui_pointer,
            self.text_pump.frame(self.frame_clock.render_dt()),
        );
        // Here rather than inside the pump: that closure was borrowing the
        // shell, and a clipboard offer or read is something to ask the shell
        // for. This is the **one** clipboard path — `Loop::ask_for_paste` and
        // the console's own request are gone, folded into the field's own
        // `Edit::Paste`, which is what every other text input already asks
        // through.
        let requests = self.console.take_clipboard_requests();
        self.text_pump
            .serve(requests, self.shell.as_mut(), self.window);
        self.text_pump.engage(
            self.console
                .is_editing()
                .then_some(crate::shell::TextPurpose::Normal),
            self.shell.as_mut(),
            self.window,
        );
        self.text_pump.place(
            self.console.text_input_area(),
            self.ui_scale,
            self.shell.as_mut(),
            self.window,
        );
        // Where a console write reaches the frame. `Binding`s record into a
        // `settings::Deferred` because they are handed their host as
        // `&mut dyn Any` and cannot hold a borrow of the renderer; this is the
        // drain that arrangement is built around.
        self.drain_console();
        self.drain_binds();
        self.drain_sim_sets();
        self.drain_saves();
        self.drain_profile_capture();
        self.apply_debug_view();
        if self.console.host_mut().engine_mut().take_quit() {
            return Ok(Flow::Stop(ExitReason::Quit));
        }

        if pending.toggle_debug_overlay {
            self.debug.toggle();
        }
        // Before the pause toggle, so a batch carrying both a focus loss and an
        // Escape resolves as "paused, then the player unpaused" rather than the
        // reverse. Taken every frame, like the pause request below, and one
        // path for both causes: the obligations are the window's either way.
        let game_focus_lost = self.game.take_pending_focus_loss();
        if pending.focus_lost || game_focus_lost || overlay_opened {
            let game = &mut self.game;
            lose_focus(&mut self.held_keys, &mut self.paused, |key| {
                game.key_event(key, false);
            });
            // The pads' half. The loop never feeds the game's map — the game
            // feeds it from `gamepad_event`, or from a backend of its own — so
            // it reaches the map the game hands over, and a pad button held
            // through the alt-tab stays released until the player lets go of
            // it. After this frame's pads, so a press in the same batch as the
            // focus loss is released too.
            if let Some(actions) = self.game.actions() {
                actions.release_gamepads();
            }
            menu::release_menu_keys(&mut self.menu_actions);
            self.menu_actions.release_gamepads();
            // The same obligation for the button: no platform sends the release
            // for a pointer that was down when focus left, and a game still
            // holding it sees no edge on the next tap.
            if self.pointer_in_game {
                self.pointer_in_game = false;
                self.game.pointer_event(PointerUpdate {
                    at: None,
                    motion: None,
                    pressed: false,
                    released: true,
                });
            }
            // And the same for every non-primary button that was down. A pan
            // drag left running across an alt-tab resumes from wherever the
            // pointer comes back, which is a model that leaps.
            for button in std::mem::take(&mut self.held_buttons) {
                self.game.button_event(button, false);
            }
            // A finger that was pressing a panel is holding a press nobody will
            // finish, and the menu's is the same obligation: dropped rather than
            // fired, because the window going away is not a tap.
            self.pointer_contact = None;
            if self.menu_contact.take().is_some() {
                self.menus.cancel_press();
            }
            // And the same for every finger that was down. **Cancelled, not
            // ended**: the player did not lift it, so a stick centres and a
            // charge-up does not fire. Each keeps its last position, which is
            // where the finger was when the window went away.
            for (contact, at) in std::mem::take(&mut self.live_contacts) {
                self.game.touch_event(TouchUpdate {
                    contact,
                    phase: crcbl_core::input::TouchPhase::Cancelled,
                    at,
                });
            }
        }
        // Taken every frame rather than only when the key did not fire, so a
        // press left pending behind an Escape is not still waiting on the next
        // frame to toggle the pause a second time. Both in one frame is one
        // toggle: the player asked once, with two fingers or with two hands.
        let pause_control = self.game.take_pending_pause();
        // **Escape closes the console before it pauses the game** —
        // debug-console decision 5. One press does one thing, and the thing on
        // top of the frame is what it does it to.
        let escape_closed_console = pending.toggle_pause && self.console.is_open();
        if escape_closed_console {
            self.console.close();
        }
        let console_pause = self.console.host_mut().engine_mut().take_pause();
        if (pending.toggle_pause && !escape_closed_console) || pause_control || console_pause {
            self.paused = !self.paused;
            log::info!("game {}", if self.paused { "paused" } else { "resumed" });
        }
        // **The two reserved contexts, in the order they stack.** Last in the
        // frame, so both read the panels as this frame left them: a console the
        // on-screen button just opened has input now, and one Escape just shut
        // has no engaged field now.
        //
        // `ui` is only ever **pushed** here and never popped, which is the whole
        // reason this is not one call. A panel that opened on this frame needs
        // `ui` underneath `text` before `text` goes on, or a typed W would be
        // `ui_move` on the map rather than a character; but popping `ui` here
        // could find `text` still above it on a frame that shut both, and the
        // stack refuses an out-of-order pop rather than hiding it. So the pop
        // stays where it was — `MenuPump::new`, at the top of the next frame,
        // by which time `text` has come off below.
        if (self.menus.current().is_some() || self.confirm.is_showing() || self.console.is_open())
            && !self
                .menu_actions
                .is_context_active(crate::input::ui::CONTEXT)
        {
            self.menu_actions
                .push_context(crate::input::ui::CONTEXT)
                .expect("the loop's map declares the ui context");
        }
        crate::input::text::sync(&mut self.menu_actions, self.console.is_editing())
            .expect("the loop's map declares the text context and nothing pushes over it");
        if pending.toggle_fullscreen {
            self.toggle_display_mode();
        }
        // Once per transition, not once per frame: a backend that cannot do
        // fullscreen at all would otherwise print a line every frame forever.
        self.mode.check(self.shell.as_ref(), self.window);

        if pending.destroyed {
            return Ok(Flow::Stop(ExitReason::WindowDestroyed));
        }
        if pending.close_requested {
            accept_close(self.shell.as_mut(), self.window)?;
            return Ok(Flow::Stop(ExitReason::CloseRequested));
        }
        if let Some(size) = pending.resized {
            self.gpu.resize((size.width, size.height))?;
        }
        drop(input);

        // The one call in the frame that sleeps, and the reason it has a span of
        // its own: the limiter holds the loop back, and time spent held back is
        // not time the CPU spent on the frame.
        let pace = crcbl_core::trace::span(crate::perf::PACE_SPAN);
        let now = self.clock_source.advance();
        drop(pace);
        self.frame_clock.update(now);
        // On the frame time just measured, which is what makes a countdown a
        // test can step and a held-back loop holds.
        self.tick_confirm();
        // Recorded whether or not the panel is visible — a window that only
        // fills while you are looking at it shows two seconds of nothing every
        // time you press F3.
        self.debug.record(self.frame_clock.render_dt());
        // What the console's `fps` command reads. Overwritten rather than
        // queued: the answer to "how fast is this running" is about the frame
        // that just happened, not about a backlog of old ones.
        let render_secs = self.frame_clock.render_dt_secs();
        self.console.host_mut().engine_mut().set_frame_timing(
            if render_secs > 0.0 {
                1.0 / render_secs
            } else {
                0.0
            },
            render_secs * 1000.0,
        );
        // A paused frame keeps the clock and throws the ticks away, which is
        // `run_ticks`'s whole job; its docs carry the argument for why.
        let tick = crcbl_core::trace::span(crate::perf::TICK_SPAN);
        let tick_dt = self.frame_clock.tick_dt_secs();
        let game = &mut self.game;
        let gpu = &mut self.gpu;
        let ran = run_ticks(&mut self.frame_clock, self.paused, || {
            game.tick(gpu, tick_dt)
        });
        drop(tick);
        self.ticks += ran;

        let draw = crcbl_core::trace::span(crate::perf::DRAW_SPAN);
        // `alpha` is read after the tick loop, never before: before, the
        // accumulator may still hold whole ticks.
        let info = FrameInfo {
            paused: self.paused,
            ticks: ran,
            alpha: self.frame_clock.alpha(),
            tick_dt,
            // The clock was updated above the pause check, which is what makes
            // this the one field here that a paused frame still moves.
            render_dt: self.frame_clock.render_dt(),
        };
        self.draw_list.clear();
        // **Every game's draw starts at one**, whichever list the bundle
        // handed back: the loop's own UI leaves its scale behind, and a game
        // that sets none draws in window pixels as it always has.
        self.draw_list.set_scale(1.0);
        self.game.draw(&mut self.gpu, &mut self.draw_list, info);
        // **Everything after this line draws over the game.** The menu goes in
        // first — its scrim, its frame, its buttons, then its labels — so the
        // game's HUD is under the scrim while the panel's own labels, the debug
        // overlay and the console stay legible on top of it. See
        // `crcbl_ui::draw_list::DrawList::begin_overlay`.
        self.draw_list.begin_overlay();
        // The engine's own UI at its own scale — the window's scale factor
        // times `ui_scale` — and not at whatever the game set for its UI.
        self.draw_list.set_scale(self.ui_scale);
        self.draw_menu();
        self.draw_debug_overlay();
        // **Last, so nothing covers it** — debug-console decision 6. The
        // overlay is a developer tool that stays legible over the game; the
        // console is the one thing that stays legible over the overlay.
        self.console.draw(&mut self.draw_list, self.gpu.atlas());
        // **Over the panel**, because it is the way out as much as the way in:
        // a finger that opened the console has no key to close it with.
        self.console_button
            .render(&mut self.draw_list, self.gpu.atlas());
        self.gpu.take_draw_list(&mut self.draw_list);
        drop(draw);

        // After `draw_menu`, which is where the game was told whether a panel is
        // up, so a frame that opened one frees the pointer on that frame rather
        // than one later. Outside the draw span, because a shell round trip is
        // not time the frame spent drawing.
        self.reconcile_pointer_mode();
        self.reconcile_cursor();

        // **Only the present waits for the window system.** Everything above
        // — the input, the ticks, the draw lists — ran as it does on any
        // frame; a held frame hands the bundle nothing to present and the
        // device nothing to block on.
        let outcome = if self.frame_held() {
            FrameOutcome::Held
        } else {
            let present = crcbl_core::trace::span(crate::perf::PRESENT_SPAN);
            // **Before the bundle's frame, not between its acquire and its
            // present** as `Presenter::request_frame` puts it: the loop cannot
            // reach in there. What that order is for holds here too — the
            // request is pending surface state when the present commits, as
            // long as the acquire commits nothing, which is read from Mesa's
            // WSI rather than observed. Only where the compositor answers: elsewhere
            // the answer comes at the next pump whatever happens, and a pending
            // one ends every `wait_events` at once, which would cost the
            // limiter's idle above on every frame.
            if self
                .shell
                .caps()
                .contains(crcbl_shell::ShellCaps::FRAME_CALLBACK)
                && let Some(context) = self.gpu.presenting_context()
            {
                context.request_frame(self.shell.as_mut())?;
            }
            let outcome = self.gpu.frame()?;
            drop(present);

            // After the frame, because that is when the renderers have recorded
            // anything to count — and still inside the frame span, so the drain
            // that closes the frame carries its counters and its spans in one
            // snapshot.
            crate::perf::sample_counters(self.gpu.counters());
            outcome
        };

        self.budget.record(outcome)?;
        Ok(Flow::Continue)
    }

    /// Polls [`HostedGame::pointer_mode`] and tells the shell when the answer
    /// changed.
    ///
    /// The whole of the loop's half of that hook: the game states where the
    /// pointer should be allowed to go and this reconciles it, so a game that
    /// answers the same thing every frame reaches the shell exactly never.
    ///
    /// # Not an error path
    ///
    /// Neither a capability the backend lacks nor a refusal at the call stops
    /// the run, which is why this returns nothing. A camera grab is not
    /// something a player asked for by pressing a key — unlike
    /// [`ModeRequest::toggle`], whose `?` ends a frame — and a shell that
    /// declines one leaves a game with a visible cursor rather than a game that
    /// cannot run. Both outcomes are logged once per change of mind rather than
    /// once a frame, for the reason [`ModeRequest::check`] is.
    fn reconcile_pointer_mode(&mut self) {
        let asked = self.game.pointer_mode();
        if asked == self.pointer_asked {
            return;
        }
        self.pointer_asked = asked;
        let want = if can_honour(self.shell.caps(), asked) {
            asked
        } else {
            log::warn!(
                "shell: {} asked for {} and this backend has none, so the pointer stays free",
                G::NAME,
                asked.as_str(),
            );
            PointerMode::Free
        };
        if want == self.pointer_mode {
            return;
        }
        if let Err(error) = self.shell.set_pointer_mode(self.window, want) {
            // Left as it was, deliberately: the shell did not move, so neither
            // does the loop's record of where it is. The game changing its mind
            // again is what asks a second time.
            log::warn!("shell: {} was refused: {error}", want.as_str());
            return;
        }
        self.pointer_mode = want;
        log::info!("shell: switched to {}", want.as_str());
    }

    /// Brings the cursor in line with what the game answers this frame.
    ///
    /// The other half of [`Self::reconcile_pointer_mode`], and simpler for one
    /// reason: there is no capability gating a cursor, so there is nothing to
    /// clamp the request to and no declined-versus-asked pair to keep apart.
    /// A backend that cannot draw a named shape still accepts the request and
    /// falls back on its own — see [`HostedGame::cursor`] — so the only failure
    /// left here is a window that has gone away.
    ///
    /// Returns nothing for the reason the pointer's reconcile does: a cursor
    /// the shell would not take is a cosmetic loss, not a run the loop should
    /// end.
    fn reconcile_cursor(&mut self) {
        let asked = self.game.cursor();
        if asked == self.cursor {
            return;
        }
        if let Err(error) = self.shell.set_cursor(self.window, asked) {
            // Left as it was, exactly as the pointer's reconcile leaves its
            // record: the shell did not move, so a game changing its mind again
            // is what asks a second time.
            log::warn!("shell: the cursor was refused: {error}");
            return;
        }
        self.cursor = asked;
    }

    /// Closes the trace's frame and feeds the debug panel's budget row.
    ///
    /// Both halves are recorded whether or not the panel is visible, for the
    /// reason [`DebugOverlay::record`](crcbl_ui::DebugOverlay::record) is: a
    /// window that only starts filling when you look at it shows nothing for the
    /// first two seconds every time.
    ///
    /// The GPU half is *not* this frame's — the timers are frames latent by
    /// design and topic 40 refuses to stall them — which is
    /// why it goes in by frame number and why the row shows two distributions
    /// rather than a pair. See [`crcbl_ui::budget`].
    fn record_frame_cost(&mut self) {
        // The whole cost of a run that never turned the trace on: one relaxed
        // atomic load. `drain` takes locks, so it is not on the other side of
        // this branch by accident.
        if crcbl_core::trace::is_enabled() {
            let snapshot = crcbl_core::trace::drain();
            if let Some(cpu) = crate::perf::frame_cpu_time(&snapshot) {
                self.debug.budget.record_cpu(cpu);
            }
            if let Some(profile) = self.profile.as_mut() {
                profile.record_cpu(&snapshot);
            }
        }
        if let Some(profile) = self.profile.take_if(|profile| profile.is_complete()) {
            self.write_profile(profile);
        }
        if let Some(timings) = self.gpu.timings()
            && !timings.is_empty()
        {
            if let Some(elapsed) = timings.elapsed_nanos {
                self.debug
                    .budget
                    .record_gpu(timings.frame, Duration::from_nanos(elapsed));
            }
            self.passes.record(timings);
            if let Some(profile) = self.profile.as_mut() {
                profile.record_gpu(timings);
            }
        }
    }

    /// Offers one contact to the menu on screen, and reports a button it fired.
    ///
    /// # Why a menu hears fingers at all
    ///
    /// Because the pointer cannot carry them. Only the **primary** contact is
    /// reported as the emulated pointer, so a game whose on-screen control is
    /// held — a thumb on horde's stick — owns that pointer for as long as the
    /// thumb is down, and every other finger raises no pointer event anywhere.
    /// The menu was therefore unreachable at exactly the moment a player most
    /// wants it: pause with one thumb still down and `RESUME` could not be
    /// tapped by the other hand until the first was lifted.
    ///
    /// Contacts are a **second device** driving the same widgets, the way
    /// [`MENU_ACTIVATE_KEY`] is. Nothing here synthesizes a pointer: the
    /// position comes from the contact, no [`PointerCapture`] state is touched,
    /// and a game bound to [`Binding::MouseButton`](crcbl_input::Binding) sees
    /// exactly what it saw before.
    ///
    /// # Which fingers are the menu's
    ///
    /// * **Not the one the pointer already carries** — see
    ///   [`Self::pointer_contact`]. A one-finger tap arrives on both streams,
    ///   and a button that fired on each would fire twice.
    /// * **Only one at a time**, and only one whose landing **latched a
    ///   button**. That is the whole of the rule — a press the menu is not
    ///   holding is never followed, so a finger that came down on the field
    ///   before the panel existed cannot fire what appears under it (the menu
    ///   was not on screen for its `Began`, so nothing latched), and a finger
    ///   resting on the panel's background cannot occupy the slot the other hand
    ///   needs. [`Self::menu_owns_press`] is the same rule for the pointer,
    ///   which needs a flag of its own because its press is a *level* the loop
    ///   re-reads every frame rather than an event that arrives once.
    /// * A contact the system **cancelled** drops the press without firing,
    ///   which is the whole reason [`TouchPhase::Cancelled`] is not
    ///   [`TouchPhase::Ended`].
    ///
    /// [`TouchPhase::Cancelled`]: crcbl_core::input::TouchPhase::Cancelled
    /// [`TouchPhase::Ended`]: crcbl_core::input::TouchPhase::Ended
    fn route_contact_to_menu(&mut self, touch: &TouchContact) -> Option<crcbl_ui::WidgetId> {
        use crcbl_core::input::TouchPhase;

        if self.pointer_contact == Some(touch.contact) {
            return None;
        }
        match touch.phase {
            TouchPhase::Began => {
                // `press_captured` as well as `menu_contact`: the press already
                // latched may be the pointer's, and a second finger arriving on
                // top of one is not the menu's either. First come, first served,
                // which is the rule every control here follows. A confirm
                // prompt over the panel takes no second finger at all — the
                // panel under it is not the one on top, and the emulated
                // pointer is what answers the prompt.
                if self.confirm.is_showing()
                    || self.menu_contact.is_some()
                    || self.menus.press_captured()
                {
                    return None;
                }
                let fired = self.point_contact(touch.at, true, false);
                // A press latches a button or it lands on nothing. Only the
                // first is a press the menu is holding, and only that one is
                // worth remembering — the rest of this finger's gesture is the
                // game's business.
                if self.menus.press_captured() {
                    self.menu_contact = Some(touch.contact);
                }
                fired
            }
            TouchPhase::Moved => {
                if self.menu_contact != Some(touch.contact) {
                    return None;
                }
                self.point_contact(touch.at, true, false)
            }
            TouchPhase::Ended => {
                if self.menu_contact != Some(touch.contact) {
                    return None;
                }
                self.menu_contact = None;
                self.point_contact(touch.at, false, true)
            }
            TouchPhase::Cancelled => {
                if self.menu_contact != Some(touch.contact) {
                    return None;
                }
                self.menu_contact = None;
                self.menus.cancel_press();
                None
            }
        }
    }

    /// One contact's worth of input against this frame's menu: `at` is in
    /// window pixels, and is mapped into the logical pixels the menu is laid
    /// out in.
    ///
    /// The layout is the menu's own, recomputed per call for the reason
    /// [`MenuSet::point`](crcbl_ui::menu::MenuSet::point) recomputes it: it
    /// depends on the framebuffer's size, and a hit test against last frame's
    /// rectangles misses on the frame a rotation lands.
    fn point_contact(
        &mut self,
        at: glam::Vec2,
        down: bool,
        released: bool,
    ) -> Option<crcbl_ui::WidgetId> {
        self.menus.point(
            self.ui_extent(),
            self.gpu.atlas(),
            crcbl_ui::PointerInput {
                pos: at / self.ui_scale,
                down,
                released,
                // A finger has one way to press.
                secondary_pressed: false,
            },
        )
    }

    /// What a fired menu button does.
    ///
    /// The one place a button becomes an effect. Both input devices arrive
    /// here: [`MENU_ACTIVATE_KEY`] and a click produce the same [`MenuAction`]
    /// and this cannot tell them apart, which is what makes "the keyboard still
    /// works" and "the mouse works too" the same sentence.
    fn apply(&mut self, action: MenuAction<G::MenuAction>) -> Result<(), LoopError<G::Error>> {
        match action {
            MenuAction::Resume => {
                if self.paused {
                    self.paused = false;
                    log::info!("game resumed");
                }
            }
            MenuAction::Fullscreen => self.toggle_display_mode(),
            MenuAction::DebugOverlay => self.debug.toggle(),
            MenuAction::Game(action) => self.game.apply(action),
        }
        Ok(())
    }

    /// The fullscreen key's and the pause menu's `FULLSCREEN`: the opposite of
    /// the mode the window is in, through the same confirm flow as a settings
    /// row.
    ///
    /// **Through the flow, not instant**, decided 2026-10-05: a toggle can
    /// blank a screen as surely as a row can, and the mode a toggle landed on
    /// is only known once the window system has answered — which the player's
    /// KEEP is the moment of. So the toggle is remembered as `display_mode`
    /// when kept, and a second press while it waits goes back to where the
    /// player started and leaves nothing waiting; see
    /// [`PendingChange::superseded_by`](crate::settings::confirm::PendingChange::superseded_by).
    /// Read back rather than remembered, for [`ModeRequest::toggle`]'s reason.
    fn toggle_display_mode(&mut self) {
        let target = if ModeRequest::mode(self.shell.as_ref(), self.window)
            .is_some_and(DisplayMode::is_borderless)
        {
            DisplayMode::Windowed
        } else {
            DisplayMode::Borderless { monitor: None }
        };
        self.propose(
            &format!(
                "{}.{}",
                crate::settings::VIDEO_NAMESPACE,
                crate::settings::DISPLAY_MODE_KEY
            ),
            &crcbl_console::Value::Enum(crate::settings::display_mode_name(target)),
        );
    }

    /// Applies `value` to `key` through
    /// [`settings::confirm::change`](crate::settings::confirm::change), on
    /// the window and the swapchain, and holds what comes back for the player.
    ///
    /// One change waits at a time. A change to another key while one waits
    /// reverts the first — the player moved on without keeping it — and a
    /// change to the same key keeps the first one's starting point.
    fn propose(&mut self, key: &str, value: &crcbl_console::Value) {
        if let Some(other) = self.confirm.pending().filter(|held| held.key() != key) {
            log::info!(
                "settings: `{}` was not kept before `{key}` moved",
                other.key()
            );
            self.resolve_confirm(false);
        }
        let outcome = {
            let mut stage = confirm::WindowStage {
                shell: self.shell.as_mut(),
                window: self.window,
                gpu: &mut self.gpu,
                ui_multiplier: &mut self.ui_multiplier,
            };
            let mut stack = self.console.host_mut().stack_mut();
            crate::settings::confirm::change(&mut stack, key, value, &mut stage)
        };
        match outcome {
            Ok(crate::settings::confirm::Change::Pending(next)) => {
                let held = match self.confirm.take() {
                    Some(waiting) => waiting.superseded_by(next),
                    None => Some(next),
                };
                if let Some(held) = held {
                    self.confirm.hold(held);
                }
            }
            Ok(crate::settings::confirm::Change::Applied(applied)) => {
                log::info!("settings: `{key}` = {value} ({applied:?})");
            }
            Err(fault) => crcbl_core::log::console::print(&fault.to_string()),
        }
    }

    /// A press on the confirm prompt: KEEP keeps, REVERT reverts, and any
    /// other id is not the prompt's.
    fn answer_prompt(&mut self, id: crcbl_ui::WidgetId) {
        match id {
            confirm::KEEP_ID => self.resolve_confirm(true),
            confirm::REVERT_ID => self.resolve_confirm(false),
            _ => {}
        }
    }

    /// Reads what the waiting change landed on and spends this frame's time
    /// on its countdown, reverting it when the time is up.
    fn tick_confirm(&mut self) {
        let frame_time = self.frame_clock.render_dt();
        let Some(held) = self.confirm.pending_mut() else {
            return;
        };
        let stage = confirm::WindowStage {
            shell: self.shell.as_mut(),
            window: self.window,
            gpu: &mut self.gpu,
            ui_multiplier: &mut self.ui_multiplier,
        };
        held.observe(&stage);
        if held.tick(frame_time) {
            log::info!(
                "settings: `{}` was not kept in time, so it reverts",
                held.key()
            );
            self.resolve_confirm(false);
        } else {
            self.confirm.sync();
        }
    }

    /// Takes the waiting change off the prompt and keeps it — the stack and
    /// the run's settings file — or reverts it on the window and swapchain.
    fn resolve_confirm(&mut self, keep: bool) {
        let Some(held) = self.confirm.take() else {
            return;
        };
        let key = held.key().to_owned();
        if keep {
            let kept = {
                let mut stack = self.console.host_mut().stack_mut();
                held.keep(&mut stack, self.settings_source, G::NAME)
            };
            match kept {
                Ok(true) => log::info!("settings: kept `{key}`, and saved it"),
                Ok(false) => {
                    log::info!(
                        "settings: kept `{key}`; this run has no settings file to save it to"
                    );
                }
                Err(fault) => crcbl_core::log::console::print(&fault.to_string()),
            }
            return;
        }
        let mut stage = confirm::WindowStage {
            shell: self.shell.as_mut(),
            window: self.window,
            gpu: &mut self.gpu,
            ui_multiplier: &mut self.ui_multiplier,
        };
        match held.revert(&mut stage) {
            Ok(()) => log::info!("settings: `{key}` put back"),
            Err(error) => log::warn!("settings: `{key}` could not be put back: {error}"),
        }
    }

    /// Picks this frame's menu, lays it out, and draws it into the draw list.
    ///
    /// The art — the scrim, the window frame and the buttons, in
    /// [`GameGpu::menu_skin`]'s images — and then the title and the labels, all
    /// **above** the cut the caller took before calling this, so the menu's art
    /// covers the game's HUD and the menu's own text covers its art.
    fn draw_menu(&mut self) {
        let kind = self.game.menu_kind(&mut self.menus, self.paused);
        // A panel that has been replaced takes the press with it, the same way
        // [`MenuSet::show`] drops the capture: the button the press landed on is
        // not on screen any more, and the next panel's button in the same place
        // is not the one anybody pressed. Cleared here rather than left to
        // `show`, because the *loop's* half of the ownership is what decides
        // whether the pointer reaches the panel at all.
        if kind != self.menus.kind() {
            self.menu_owns_press = false;
            // The finger's half of the same rule: the button it was holding is
            // not on screen any more, so its lift belongs to nothing. `show`
            // below drops the capture it was latched onto.
            self.menu_contact = None;
        }
        self.menus.show(kind);
        let layout = self
            .menus
            .current()
            .map(|menu| menu.layout(self.ui_extent(), self.gpu.atlas()));
        if let Some(layout) = &layout {
            let menu = self.menus.current().expect("a layout implies a menu");
            menu.render(&mut self.draw_list, layout, self.gpu.menu_skin());
        }
        // The confirm prompt, over the game's panel and in its skin.
        if let Some(prompt) = self.confirm.menus().current() {
            let layout = prompt.layout(self.ui_extent(), self.gpu.atlas());
            prompt.render(&mut self.draw_list, &layout, self.gpu.menu_skin());
        }
    }

    /// Gathers this frame's debug sections and draws the panel.
    ///
    /// The GPU timings are a `Some` check because a device without timestamp
    /// queries has no timers at all.
    ///
    /// The counters section has no such condition — every bundle answers
    /// [`GameGpu::counters`] — but it is the **previous** frame's, because this
    /// runs before [`GameGpu::frame`] has recorded anything. Uniformly so: the
    /// whole section lags by one frame rather than one row of it lagging beside
    /// a live neighbour. See [`crcbl_render::counters`].
    fn draw_debug_overlay(&mut self) {
        self.debug.begin_frame();
        if let Some(timings) = self.gpu.timings() {
            self.debug.panel.add(timings);
        }
        let counters = self.gpu.counters();
        self.debug.panel.add(&counters);
        self.game.debug_sections(&mut self.debug.panel);
        let (width, height) = self.gpu.extent();
        #[allow(clippy::cast_precision_loss)]
        self.debug.render(
            &mut self.draw_list,
            glam::Vec2::new(width as f32, height as f32) / self.ui_scale,
            self.gpu.atlas(),
        );
    }

    /// Hands what a console write recorded to the seams that can apply it.
    ///
    /// Debug-console slice 2 (`docs/tooling.md`) left this: a
    /// [`Binding`](crcbl_console::Binding) reaches its host as `&mut dyn Any`
    /// and so cannot hold a borrow of the renderer or the clock, and records
    /// into a [`settings::Deferred`](crate::settings::Deferred) instead. This is
    /// where the bundle and the clock are in hand — the arrangement
    /// [`HostedGame::take_pending_frame_limit`] already had.
    ///
    /// **The audio gains go to the game**, through
    /// [`HostedGame::set_bus_gain`]: a mixer is the game's and the engine builds
    /// none, so that method is the only way the loop can reach one. A game whose
    /// default it still is refuses, and the refusal is printed with the seam's
    /// name in it rather than a gain being reported that reached no mix.
    fn drain_console(&mut self) {
        let pending = self.console.host_mut().pending_mut();
        let video = pending.take_video();
        let gains = pending.take_gains();
        let limit = pending.take_frame_limit();
        if let Some(multiplier) = pending.take_ui_scale() {
            // Next frame's: this one's hit tests have already been made at
            // the scale it started with.
            self.ui_multiplier = multiplier;
        }
        if let Some(video) = video {
            use crate::settings::Stage as _;
            // `Unsupported` is not a failure: a bundle with no renderer — the
            // options screen, hud — has nothing to put a section into force on,
            // a refused anisotropy has been logged where it was refused, and
            // the key is written either way.
            if crate::settings::GpuStage(&mut self.gpu)
                .apply_video(&video)
                .is_err()
            {
                log::debug!("console: {VIDEO_NOT_IN_FORCE}");
            }
        }
        for (bus, gain) in crcbl_audio::mixer::Bus::ALL.into_iter().zip(gains) {
            let Some(gain) = gain else {
                continue;
            };
            if self.game.set_bus_gain(bus, gain).is_err() {
                crcbl_core::log::console::print(&format!(
                    "{}: {gain} is in the settings stack and not in the running mix — \
                     this game hands the loop no mixer, and `HostedGame::set_bus_gain` \
                     is the seam",
                    bus.settings_key()
                ));
            }
        }
        if let Some(limit) = limit {
            self.clock_source.set_limit(limit);
        }
    }

    /// Carries what `bind` and `unbind` asked for to the game's action map.
    ///
    /// [`drain_console`](Self::drain_console)'s shape, for
    /// [`EngineLink`](crate::debug_console::EngineLink)'s reason: a command
    /// reaches its host as `&mut dyn Any` and cannot hold a borrow of the game,
    /// so it records the ask and this is where the game is in hand.
    ///
    /// **A game with no map says so once per line and not per ask**, and it
    /// names the seam: the default [`HostedGame::actions`] answers `None`, so
    /// the honest answer is that this game hands no map over rather than that
    /// the action does not exist.
    fn drain_binds(&mut self) {
        let asks = self.console.host_mut().engine_mut().take_binds();
        if asks.is_empty() {
            return;
        }
        let Some(actions) = self.game.actions() else {
            crcbl_core::log::console::print(
                "bind: this game hands the loop no action map — `HostedGame::actions` is the seam, \
                 and this game leaves it at the default that answers none",
            );
            return;
        };
        for ask in &asks {
            crate::debug_console::apply_bind(actions, ask);
        }
    }

    /// Hands every typed `Flags::SIM` set to the game's simulation, in the
    /// order typed, printing a set the game could not take.
    ///
    /// [`drain_binds`](Self::drain_binds)' shape and reason: a set reaches the
    /// console's host as a request, and this is where the game is in hand.
    fn drain_sim_sets(&mut self) {
        for set in self.console.host_mut().engine_mut().take_sim_sets() {
            if let Err(fault) = self.game.submit_sim_set(set) {
                crcbl_core::log::console::print(&fault.to_string());
            }
        }
    }

    /// Starts the capture `profile_capture` asked for, unless one is already
    /// recording: one at a time, so [`CAPTURE_VAR`](crate::profile::CAPTURE_VAR)'s
    /// run-long capture is never cut short by a console line.
    fn drain_profile_capture(&mut self) {
        let Some(ask) = self.console.host_mut().engine_mut().take_profile_capture() else {
            return;
        };
        if self.profile.is_some() {
            crcbl_core::log::console::print(
                "profile: a capture is already recording; this one was not started",
            );
            return;
        }
        self.profile = Some(crate::profile::Requested::from_ask(ask));
    }

    /// Writes the loop's capture, `taken` from it, with the presenting
    /// adapter in its environment and that device's clock pair.
    fn write_profile(&mut self, taken: crate::profile::Requested) {
        let (adapter, clock) = match self.gpu.presenting_context() {
            Some(context) => (
                context.adapter(),
                crate::profile::clock_pair(context.device()),
            ),
            None => (None, None),
        };
        taken.write(adapter.as_ref(), clock);
    }

    /// Hands every typed `save` to the game's one save path, in the order
    /// typed, and prints what each came to — the file and tick, or why not.
    ///
    /// [`drain_binds`](Self::drain_binds)' shape and reason. Before the
    /// frame's ticks, so the save is of the state the line was typed over.
    fn drain_saves(&mut self) {
        for request in self.console.host_mut().engine_mut().take_saves() {
            let outcome = self.game.save(request);
            crcbl_core::log::console::print(&crate::save::console_line(&outcome));
        }
    }

    /// Puts the debug view every host shares into force where it has moved.
    ///
    /// Debug-console decision 8's whole seam (`docs/tooling.md`):
    /// [`crate::debug_view::r_debug_view`] is the value — set by
    /// `debug_view ambient occlusion`, by `apps/lantern`'s `AO VIEW` row, by
    /// `apps/quarry`'s `LOD`/`HEATMAP` rows and by `apps/viewer`'s `N` — and
    /// this is the one place it reaches a renderer, through
    /// [`GameGpu::set_debug_view`]. No sample writes a view into its own
    /// renderer per frame any more, so there is nothing here to fight with; the
    /// one thing a sample still owes is re-applying it to a renderer it
    /// **rebuilds** mid-run, which the edge below cannot see — `apps/viewer`'s
    /// `Gpu::reload` is the only such path and carries it.
    ///
    /// **An edge, not a state written every frame.** [`Self::debug_view`] is
    /// what was last put into force: the first frame of a run applies whatever
    /// the variable holds, and after that a frame writes only where a press or a
    /// console line moved it. A renderer's five switches are otherwise left
    /// exactly as the sample set them up.
    ///
    /// Beside [`Self::drain_console`] in the frame, and before the tick and the
    /// draw, so a row pressed on this frame is drawn on this frame.
    /// [`Unsupported`](crate::settings::Unsupported) is not a failure — the
    /// options screen and hud hold no renderer — but it is worth a line, because
    /// a person who typed the command is owed an answer about a picture that did
    /// not change.
    fn apply_debug_view(&mut self) {
        let wanted = crate::debug_view::current();
        if self.debug_view == Some(wanted) {
            return;
        }
        self.debug_view = Some(wanted);
        // A `Shaded` ask a bundle cannot take is not worth a word: the shaded
        // frame is what it was already drawing, and every run of the eight
        // samples that hold no renderer would open with the line.
        if self.gpu.set_debug_view(wanted).is_err() && wanted != crcbl_render::DebugView::Shaded {
            crcbl_core::log::console::print(&format!(
                "debug_view: this bundle has no renderer, so `{}` draws no frame here",
                wanted.label()
            ));
        }
    }

    /// Tears the frame down and reports what the run did.
    ///
    /// # Errors
    ///
    /// [`LoopError`] if the GPU or the shell failed to release something. Both
    /// are attempted regardless: the window is destroyed even when the GPU
    /// teardown failed, because leaving it mapped is strictly worse.
    pub fn finish(mut self, exit: ExitReason) -> Result<G::Summary, LoopError<G::Error>> {
        // First, while the GPU and the window are still the game's, and so the
        // summary below reports the run as the game left it.
        self.game.exiting(exit);
        // **Distributions, not the last frame.** The timers are frames latent
        // and hand the same report back until a slot resolves, so the newest
        // `FrameTimings` is one arbitrary frame of the run — which is what this
        // used to print, and what forced the shadow filter's measurement in
        // topic 45's eleventh decision to be medians of five hand-run binaries.
        // `PassStats` has been fed every distinct frame; this is its p50 and
        // p95 per pass.
        //
        // **One record per line, not one record carrying every line.** A sink
        // may cap a record's length, and this is the longest thing the engine
        // logs — it grows with the pass count, so it is the message that meets
        // any such cap first. `crcbl::web`'s browser sink caps at
        // `MAX_LOG_LINE`, and a lantern gate log carried fifteen of
        // twenty-three passes before this split. `report`'s own text is
        // unchanged; only how many records carry it is.
        if !self.passes.is_empty() {
            for line in self.passes.report().trim_end().lines() {
                log::info!("{line}");
            }
        }
        if let Some(profile) = self.profile.take() {
            self.write_profile(profile);
        }
        // **The CPU half of the same report.** `FrameTimings` above is GPU
        // timestamps; this is the monotonic clock the loop was actually driven
        // from, which on a headless run is the fixed step and therefore says
        // nothing about the machine. Printed either way, **with the clock
        // named**, because a number whose conditions are not stated is not a
        // measurement — `apps/horde`'s `--wall-clock` exists to make this line
        // mean something and every figure in horde's scale measurement
        // (`docs/samples.md`) was taken through it.
        let frame = &self.debug.frame;
        if let (Some(best), Some(worst)) = (frame.best(), frame.worst()) {
            log::info!(
                "frame cpu ({} clock, last {} frames): mean {:.3} ms ({:.1} fps), \
                 best {:.3} ms, worst {:.3} ms",
                if matches!(self.clock_source, Clock::Real(_)) {
                    "real"
                } else {
                    "fixed-step"
                },
                frame.len(),
                frame.mean().as_secs_f64() * 1e3,
                frame.fps(),
                best.as_secs_f64() * 1e3,
                worst.as_secs_f64() * 1e3,
            );
        }
        let summary = self.game.summary(RunSummary {
            backend: self.shell.backend(),
            frames: self.budget.presented(),
            ticks: self.ticks,
            events: self.events,
            extent: self.gpu.extent(),
            exit,
            paused: self.paused,
            // Not `ModeRequest::mode`: a close request has already destroyed
            // the window by the time this runs.
            mode: self.mode.mode_at_exit(self.shell.as_ref(), self.window),
        });

        let gpu_result = self.gpu.destroy();
        let shell_result = if exit.window_survives() {
            self.shell.destroy_window(self.window)
        } else {
            Ok(())
        };
        gpu_result?;
        shell_result?;
        Ok(summary)
    }

    /// Sets how far one [`frame`](Self::frame) advances a manual clock.
    ///
    /// **The browser's clock is the browser's.** `Clock::Real` reads
    /// [`std::time::Instant`], which on `wasm32-unknown-unknown` has no
    /// implementation at all and panics on the first `now()`. A web entry point
    /// therefore builds the loop on [`Clock::manual`] and calls this once per
    /// `requestAnimationFrame` with the delta the browser reported. A real
    /// clock ignores this — a loop that *can* read the time must not be steered
    /// by its caller.
    ///
    /// `dt` is clamped to [`MAX_FRAME_STEP`]: a backgrounded tab resumes with a
    /// multi-second gap, and feeding that to the accumulator spends the next
    /// frame running thousands of ticks.
    ///
    /// The clock a browser run is steered through is also the one that cannot
    /// wait, so the [`FrameLimit`] is applied a step further out: the page asks
    /// [`frame_limit`](Self::frame_limit) which ticks to run and calls this only
    /// on those — see [`crate::web::App::frame`].
    pub fn set_frame_step(&mut self, dt: Duration) {
        if let Clock::Manual { step, .. } = &mut self.clock_source {
            *step = dt.min(MAX_FRAME_STEP);
        }
    }

    /// The frame limit this loop's clock is holding.
    ///
    /// Which is not necessarily a limit this loop *obeys*: on the manual clock
    /// a browser run is built on, it is the number the page has to pace against
    /// instead. [`Clock::limit`] is where that split is argued.
    #[must_use]
    pub const fn frame_limit(&self) -> FrameLimit {
        self.clock_source.limit()
    }

    /// Whether the simulation is stopped.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Stops or resumes the simulation, without a key event.
    ///
    /// For an embedder with a reason of its own — a tab going invisible, a
    /// modal opening over the canvas — and for a test that wants a paused loop
    /// without scripting the keystroke that gets there. [`PAUSE_KEY`] is the
    /// player's way in and goes through the same field.
    pub const fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Replaces where this loop's pad events come from, or takes them away
    /// with `None`.
    ///
    /// [`Loop::new`] picked the platform's source for a windowed run and none
    /// for a headless one — see [`pads`]. This is for a caller that knows
    /// better: a test scripting a pad, a replay, or a page with a pad backend
    /// of its own. The old source is dropped, and with it whatever it knew
    /// about the pads it was reporting, so a map fed from it still holds their
    /// last state until the new source reports them.
    pub fn set_pad_source(&mut self, source: Option<Box<dyn PadSource>>) {
        self.pads = source;
    }

    /// The swapchain's current extent, in pixels.
    #[must_use]
    pub fn extent(&self) -> (u32, u32) {
        self.gpu.extent()
    }

    /// The mode the window system actually has this window in.
    ///
    /// Read back rather than remembered. There is deliberately no
    /// `self.fullscreen` field to disagree with the compositor.
    #[must_use]
    pub fn display_mode(&self) -> DisplayMode {
        ModeRequest::mode(self.shell.as_ref(), self.window)
            .expect("the loop's window is live while the loop runs")
    }

    /// The window this loop is driving.
    #[must_use]
    pub const fn window(&self) -> WindowId {
        self.window
    }

    /// The hosted game.
    #[must_use]
    pub const fn game(&self) -> &G {
        &self.game
    }

    /// The hosted game, for a test or an embedder that drives it directly.
    pub const fn game_mut(&mut self) -> &mut G {
        &mut self.game
    }

    /// The GPU bundle, for a test that reads back what a frame handed over.
    #[must_use]
    pub const fn gpu(&self) -> &G::Gpu {
        &self.gpu
    }

    /// The GPU bundle, mutably — for a game whose read-back builds something,
    /// and for an embedder that has its own use for the device between frames.
    pub const fn gpu_mut(&mut self) -> &mut G::Gpu {
        &mut self.gpu
    }

    /// The debug panel, for a test that asks which sections a frame gathered.
    #[must_use]
    pub const fn debug(&self) -> &crcbl_ui::DebugOverlay {
        &self.debug
    }

    /// The game's menus, for a test that asks where a panel put something.
    ///
    /// Read-only, unlike [`game_mut`](Self::game_mut): a caller that could
    /// swap a menu here would be changing what the frame it is about to
    /// measure draws. The panel's rectangles come from
    /// [`Menu::layout`](crcbl_ui::menu::Menu::layout), which is a pure function
    /// of this, the extent and the atlas — so a test that wants to click a
    /// widget can find it rather than guess at a coordinate.
    #[must_use]
    pub const fn menus(&self) -> &crcbl_ui::menu::MenuSet<G::MenuKind> {
        &self.menus
    }

    /// Simulation ticks run so far.
    #[must_use]
    pub const fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Shell events observed so far, start-up's included.
    #[must_use]
    pub const fn events(&self) -> u64 {
        self.events
    }

    /// Whether the window system agreed with the last display-mode request.
    ///
    /// Distinct from [`display_mode`](Self::display_mode), which says what the
    /// window *is*: a tiling window manager leaves this `false` while the mode
    /// reads `Windowed`, and the pair is what "asked and was refused" looks
    /// like.
    #[must_use]
    pub const fn mode_honoured(&self) -> bool {
        self.mode.honoured()
    }

    /// The clock this loop advances, so a caller can see whether it is the
    /// steerable one — see [`set_frame_step`](Self::set_frame_step).
    #[must_use]
    pub const fn clock_source(&self) -> &Clock {
        &self.clock_source
    }

    /// The clock, mutably, so a run can change its [`FrameLimit`] after it has
    /// started.
    ///
    /// The frame limit's counterpart to
    /// [`GpuContext::set_pacing`](GpuContext::set_pacing): a settings screen
    /// that offers "vsync / VRR / off" and an fps cap changes the first through
    /// the game's own `Gpu` — which [`HostedGame::tick`] is handed every frame —
    /// and the second through here. [`LoopConfig::limit`] is only the value the
    /// run starts at.
    pub const fn clock_source_mut(&mut self) -> &mut Clock {
        &mut self.clock_source
    }

    /// The debug console this loop drew last, to read.
    ///
    /// Public for the reason [`held_keys`](Self::held_keys) is: what the panel
    /// is showing and what has been typed into it are testable, and a test that
    /// drove the console through the shell and could not read the answer would
    /// be asserting on the log alone.
    ///
    /// Read-only on purpose. Everything that changes the console is an event —
    /// a key, a wheel, a pointer — and a caller reaching in to set the field
    /// would be a second way in that the takeover rules do not cover.
    #[must_use]
    pub const fn console(&self) -> &crate::debug_console::Console {
        &self.console
    }

    /// Keys forwarded to the game as pressed and not yet released.
    ///
    /// Public because the obligation it discharges is testable and worth
    /// testing: focus loss must release every one of them — see [`lose_focus`].
    #[must_use]
    pub fn held_keys(&self) -> &[crcbl_core::input::KeyCode] {
        &self.held_keys
    }

    /// The shell, at whatever type this loop was built with — so a test can
    /// inject the events a compositor would deliver.
    pub fn shell_mut(&mut self) -> &mut S {
        self.shell.as_mut()
    }

    /// Which menu this frame is showing.
    #[must_use]
    pub fn menu_kind(&self) -> G::MenuKind {
        self.menus.kind()
    }

    /// Where this frame's menu was laid out, so a scripted click lands on the
    /// button the player would have seen.
    ///
    /// In the loop's **logical** UI pixels: a click in window pixels is a
    /// point here times [`ui_scale`](Self::ui_scale), which is one on a window
    /// at a scale factor of one with `ui_scale` unset.
    #[must_use]
    pub fn menu_layout(&self) -> Option<crcbl_ui::menu::MenuLayout> {
        self.menus
            .current()
            .map(|menu| menu.layout(self.ui_extent(), self.gpu.atlas()))
    }

    /// Window pixels per logical pixel for the loop's own UI on the last
    /// frame: its menus, the debug overlay, the console and the console's
    /// on-screen button.
    ///
    /// The window's scale factor
    /// ([`window_scale_factor`](crate::ui_scale::window_scale_factor)) times
    /// `[engine.video] ui_scale`
    /// ([`settings::ui_scale`](crate::settings::ui_scale)) — the desktop's
    /// scale rather than a fit to a reference window, because this is tooling
    /// and menu UI that should be the size the desktop's other windows are,
    /// not stretch with this one. That UI is laid out over the swapchain's
    /// extent divided by this, so it fills the same share of the window at any
    /// scale, and every pointer and contact it hit-tests is divided by it too.
    /// A game's own UI is the game's: its draw starts at one each frame, and
    /// whatever it sets stops at the overlay cut.
    #[must_use]
    pub const fn ui_scale(&self) -> f32 {
        self.ui_scale
    }

    /// The loop's own UI scale as of now: the window's scale factor times
    /// `[engine.video] ui_scale`.
    fn window_ui_scale(&self) -> f32 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a display's scale factor, which an f32 holds closely enough to draw with"
        )]
        let window = crate::ui_scale::window_scale_factor(self.shell.as_ref(), self.window) as f32;
        window * self.ui_multiplier
    }

    /// The swapchain's extent in the logical pixels the loop's own UI is laid
    /// out in — see [`logical_extent`].
    fn ui_extent(&self) -> (u32, u32) {
        logical_extent(self.gpu.extent(), self.ui_scale)
    }
}

/// Lets [`drive`] step an engine-owned loop, and the browser's `App` step the
/// same one.
impl<S: Shell + ?Sized, G: HostedGame> GameLoop for Loop<S, G> {
    type Error = LoopError<G::Error>;
    type Summary = G::Summary;

    fn frame(&mut self) -> Result<Flow, Self::Error> {
        Self::frame(self)
    }

    fn finish(self, exit: ExitReason) -> Result<Self::Summary, Self::Error> {
        Self::finish(self, exit)
    }
}

#[cfg(test)]
mod tests;
