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
//! `docs/backends.md` says "**No manual barriers outside the graph, ever**",
//! and both are gone. What replaced them is a *declaration* — the swapchain
//! image is imported into the graph saying "it arrives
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
//! The loop was the first thing to drive both seams at once, and neither seam
//! was frozen then (`docs/backends.md` records when each froze). The findings
//! are kept here because this is where they were found.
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
//!    hand; later a real driver with validation on agreed.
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

use crate::adapter::{AdapterPick, PowerPreference};
use crate::backend::GpuBackend;
use crate::settings::VideoSettings;

use events::{fresh_press, game_captures, reserved_key_use, toggles_console};
use pointer::{logical_extent, normalised, surface_pixels};
use window::can_honour;

mod boot;
mod bundle;
mod clock;
pub mod confirm;
pub mod console_button;
mod context;
mod error;
mod events;
mod frame;
mod game_loop;
mod hosted;
pub mod menu;
mod menu_pump;
mod pad_claims;
pub mod pads;
pub mod page;
mod paths;
pub mod pause;
mod pointer;
mod requests;
mod settings_source;
#[cfg(all(
    feature = "steam",
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "windows", target_os = "macos")
))]
pub mod steam;
mod window;

pub use boot::{Booted, PolledBoot, PolledGpu, arm_screenshot};
pub use bundle::{GameGpu, GpuSurface, HoldsContext};
pub use clock::{Clock, FrameLimit, FramePacer, RealClock};
pub use console_button::ConsoleButton;
#[cfg(not(target_arch = "wasm32"))]
pub use context::ScreenshotRequest;
pub use context::{GpuContext, GpuContextDesc, GpuOptions, PendingGpuContext};
pub use error::{GpuError, LoopError};
pub use events::{
    CONSOLE_KEY, DEBUG_OVERLAY_KEY, FULLSCREEN_KEY, Handled, MENU_ACTIVATE_KEY, MENU_DOWN_KEY,
    MENU_LEFT_KEY, MENU_RIGHT_KEY, MENU_UP_KEY, PAUSE_BUTTON, PAUSE_KEY, Pending, TouchContact,
};
pub use game_loop::{
    ExitReason, Flow, FrameBudget, GameLoop, drive, heartbeat_due, lose_focus, run_ticks,
};
pub use hosted::{FrameInfo, HostedGame, LoopConfig, RunSummary};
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
// Window bring-up
// ---------------------------------------------------------------------------

pub use crcbl_app::window::{CONFIGURE_TIMEOUT, ConfigureError, wait_for_configure};

// ---------------------------------------------------------------------------
// The engine-owned loop
// ---------------------------------------------------------------------------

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
        // used to print, and what forced the shadow filter's measurement in the
        // shadows plan's (`docs/rendering.md`) eleventh decision to be medians
        // of five hand-run binaries. `PassStats` has been fed every distinct
        // frame; this is its p50 and p95 per pass.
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
