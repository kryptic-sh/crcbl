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

use events::{fresh_press, game_captures, reserved_key_use, toggles_console};
use pointer::{logical_extent, normalised, surface_pixels};
use window::can_honour;

mod clock;
pub mod confirm;
pub mod console_button;
mod error;
mod events;
mod game_loop;
pub mod menu;
mod menu_pump;
mod pad_claims;
pub mod pads;
pub mod page;
mod paths;
pub mod pause;
mod pointer;
mod settings_source;
#[cfg(all(
    feature = "steam",
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "windows", target_os = "macos")
))]
pub mod steam;
mod window;

pub use clock::{Clock, FrameLimit, FramePacer, RealClock};
pub use console_button::ConsoleButton;
pub use error::{GpuError, LoopError};
pub use events::{
    CONSOLE_KEY, DEBUG_OVERLAY_KEY, FULLSCREEN_KEY, Handled, MENU_ACTIVATE_KEY, MENU_DOWN_KEY,
    MENU_LEFT_KEY, MENU_RIGHT_KEY, MENU_UP_KEY, PAUSE_BUTTON, PAUSE_KEY, Pending, TouchContact,
};
pub use game_loop::{
    ExitReason, Flow, FrameBudget, GameLoop, drive, heartbeat_due, lose_focus, run_ticks,
};
pub use menu::{PAUSE_TITLE, menu_actions, pause_items, pause_menu, pause_only};
pub use menu_pump::{
    DEBUG_OVERLAY_ID, FIRST_GAME_ID, FULLSCREEN_ID, MenuAction, MenuPump, RESUME_ID,
};
pub use pads::PadSource;
pub use page::PageBundle;
pub use paths::{DevicePathRows, ForcedPaths};
pub use pause::PauseControl;
pub use pointer::{PointerCapture, PointerUpdate, TouchUpdate};
pub use settings_source::SettingsSource;
#[cfg(all(
    feature = "steam",
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "windows", target_os = "macos")
))]
pub use steam::SteamSource;
pub use window::{
    DEFAULT_WINDOW_SIZE, ModeRequest, accept_close, open_shell, open_window, requested_window_size,
};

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
// Window bring-up
// ---------------------------------------------------------------------------

pub use crcbl_app::window::{CONFIGURE_TIMEOUT, ConfigureError, wait_for_configure};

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
