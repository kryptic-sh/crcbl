//! Presenting to a window: the device, the swapchain and the frame ring.
//!
//! [`Presenter`] is everything between a configured window and a presented
//! frame that does not depend on what is drawn: the backend walk with its
//! fall-through, the adapter pin, the composite alpha a transparent window
//! needs, the surface, the device, the swapchain, the ring of frames in flight
//! and the pacing against the display. A program that draws only a UI — a
//! status bar, a launcher — opens one of these and records its own frames
//! into it.
//!
//! The engine's `crcbl::engine::GpuContext` wraps one and adds what a game
//! needs on top: the player's `[engine.video]` settings, the renderer's
//! effect request and `--screenshot`. Those reach crates this one must not
//! link, which is why the split is here.
//!
//! The frame is:
//!
//! ```text
//! acquire → record → submit(wait acquire, signal present + timeline)
//!         → present(wait present) → retire the command buffer
//! ```
//!
//! # Frames in flight, not `wait_idle`
//!
//! [`Device::destroy_command_buffer`] may not be called until the submission
//! that used it has completed, and the seam offers exactly two ways to know
//! that: a timeline semaphore, or [`Device::wait_idle`] — which the seam itself
//! documents as "a shutdown and test primitive" that "destroys pipelining". So
//! [`Presenter`] keeps a ring keyed on a timeline semaphore value, and falls
//! back to `wait_idle` only on a device that has no timeline semaphores.
//!
//! # The caller's half of the swapchain rules
//!
//! `crcbl-hal`'s [`swapchain`](crcbl_hal::swapchain) module states the extent
//! rule as numbered backend obligations, and [`Presenter::request_open`] is the
//! reference implementation of the caller's half: the window system's size is
//! the request, and the extent [`AcquiredFrame::extent`] reports is the answer
//! rendered at. [`Presenter::resize`] reconfigures the swapchain and nothing
//! else, on every backend, and [`Presenter::destroy`] tears down in the order
//! the seam states — swapchain before surface, surface before the window the
//! caller owns.
//!
//! # Presenting when the window system asks
//!
//! A status bar on an output the compositor has turned off is never asked for
//! a frame there, and a FIFO present to it can block the loop — input, close
//! button and all — for as long as the output stays off. A loop that presents
//! only when asked does three things a frame, and the presenter keeps the
//! state between them:
//!
//! 1. Hands every event [`Shell::pump`] delivers to [`Presenter::observe`].
//! 2. Calls [`Presenter::request_frame`] after [`Presenter::acquire`] hands
//!    over a frame and before [`Presenter::submit_and_present`].
//! 3. Skips the frame when `acquire` hands over none. From a present that
//!    carried a request until the answer is observed, `acquire` answers
//!    `Ok(None)` without touching the device, and [`Presenter::frame_due`]
//!    says so ahead of time, for a loop that would rather sleep in
//!    [`Shell::wait_events`] than spin. A loop that counts its frames records
//!    that one as [`FrameOutcome::Held`], not as a reconfigure.
//!
//! A presenter whose caller never requests a frame presents exactly as it
//! always has. [`Presenter::frame_due`] says why the gate behaves the same
//! whether or not the shell has
//! [`ShellCaps::FRAME_CALLBACK`](crcbl_shell::ShellCaps::FRAME_CALLBACK).
//!
//! # Example
//!
//! ```
//! use crcbl_app::backend::GpuBackend;
//! use crcbl_app::present::{FrameOutcome, Presenter, PresenterDesc};
//! use crcbl_app::window::{open_window, wait_for_configure};
//! use crcbl_hal::CommandEncoderDesc;
//! use crcbl_shell::{HeadlessShell, Shell, WindowDesc};
//! use std::time::Duration;
//!
//! let mut shell = HeadlessShell::new();
//! let window = open_window(&mut shell, Duration::ZERO, &WindowDesc::default())?;
//! let mut events = 0;
//! let extent = wait_for_configure(&mut shell, window, &mut |_| events += 1)?;
//!
//! let desc = PresenterDesc {
//!     label: "launcher",
//!     backend: Some(GpuBackend::Null),
//!     ..PresenterDesc::default()
//! };
//! let mut presenter = Presenter::open(&shell, window, extent, &desc)?;
//! let mut presented = 0;
//! for _ in 0..3 {
//!     shell.pump(&mut |event| presenter.observe(&event));
//!     let Some(frame) = presenter.acquire()? else {
//!         continue;
//!     };
//!     let encoder = presenter.device().create_command_encoder(&CommandEncoderDesc {
//!         label: Some("launcher frame"),
//!         queue: presenter.queue(),
//!     });
//!     // Record into `frame.view` here.
//!     let commands = encoder.finish()?;
//!     presenter.request_frame(&mut shell)?;
//!     assert_eq!(
//!         presenter.submit_and_present(&frame, commands)?,
//!         FrameOutcome::Presented
//!     );
//!     presented += 1;
//! }
//! // No compositor holds the answer back here, so each came at the next pump.
//! assert_eq!(presented, 3);
//! presenter.destroy()?;
//! shell.destroy_window(window)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
use crcbl_hal::BufferHandle;
use crcbl_hal::{
    AcquiredFrame,
    CommandBufferHandle,
    CompositeAlpha,
    DeviceDesc,
    DisplayTiming,
    Features,
    Format,
    HalError,
    PresentInfo,
    PresentMode,
    QueueHandle,
    QueueKind,
    SemaphoreDesc,
    SemaphoreHandle,
    SemaphoreKind,
    SemaphoreSignal,
    SemaphoreWait,
    SubmitInfo,
    SurfaceError,
    SurfaceHandle,
    SwapchainDesc,
    SwapchainHandle,
};
use crcbl_hal::{
    Device,
    Instance,
};
use crcbl_shell::{
    PhysicalSize,
    PresentHook,
    Shell,
    ShellError,
    ShellEvent,
    WindowId,
};

use crate::adapter::{
    ADAPTER_ENV_VAR,
    AdapterPick,
    Choice,
    PinMiss,
    PowerPreference,
};
use crate::backend::{
    GpuBackend,
    PendingInstance,
};
use crate::gpu_choice::{
    ChoiceOutcome,
    GpuChoice,
    Ignored,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::readback::{
    ReadbackError,
    ReadbackLayout,
    Rgba8Frame,
    record_image_readback,
    to_rgba8,
    wait_for_readback,
};

use adapter_walk::StartRefusal;
use frame_gate::FrameGate;
use open_surface::OpenSurface;

// The adapter walk and the device build.
mod adapter_walk;

// The frame: acquire, submit, present, retire, resize and reconfigure.
mod frame;

// Whether the window may present again, between a frame request and its
// answer.
mod frame_gate;

// Opening a presenter: blocking wrappers, polled wait and shared device.
mod open;

// The surface an unfinished open owns, destroyed if the open ends early.
mod open_surface;

// Pacing presented frames against the display.
mod pacing;

pub use pacing::Pacing;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// How many frames may be in flight before the loop waits for the oldest: the
/// default for [`PresenterDesc::frames_in_flight`].
///
/// Two is the classic double-buffered default: one frame being recorded while
/// one is executing. The engine's renderer keeps a uniform ring of the same
/// depth — one buffer per frame in flight, or a spinning camera is a
/// read-after-write hazard across submissions — and the `crcbl` umbrella
/// asserts at compile time that its constant and this one agree.
pub const FRAMES_IN_FLIGHT: usize = 2;

/// How long a frame will wait for an older present to reach the display.
///
/// A bound rather than a pacing choice: the wait it guards normally returns
/// within a display period, and this only fires when something underneath has
/// stopped answering — a compositor that stopped drawing, a monitor being
/// re-plugged. Waiting forever there would hang the loop with no way out,
/// including its input handling and its close button, so the loop renders the
/// frame instead and asks again next time. Far longer than any panel's period
/// and far shorter than a user's patience.
pub const PRESENT_WAIT_TIMEOUT: Duration = Duration::from_millis(100);

/// The trace span around the swapchain wait inside [`Presenter::acquire`]:
/// the closed-loop present wait and the acquire itself, plus waits for old
/// submissions in [`Presenter::retire_to`]. Resource destruction stays counted
/// as CPU work.
///
/// Waiting, not working: `crcbl::perf::frame_cpu_time` subtracts it.
pub const PRESENT_WAIT_SPAN: &str = "present-wait";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// What can go wrong between the window and the device.
#[derive(Debug)]
pub enum PresentError {
    /// No GPU backend could be opened at all.
    NoBackend(crate::backend::GpuError),
    /// The backend has no adapter, no graphics queue, or no usable format.
    Unusable(&'static str),
    /// [`ADAPTER_ENV_VAR`] named no adapter here, or named one that cannot
    /// present to this window.
    ///
    /// Never a fallback, for the reason [`crate::adapter`] gives: a run on an
    /// adapter nobody asked for is a green result about the wrong device.
    AdapterPin(PinMiss),
    /// A HAL call failed.
    Hal(HalError),
    /// A surface or swapchain call failed.
    Surface(SurfaceError),
}

impl std::fmt::Display for PresentError {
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
        }
    }
}

impl std::error::Error for PresentError {}

impl From<crate::backend::GpuError> for PresentError {
    fn from(error: crate::backend::GpuError) -> Self {
        Self::NoBackend(error)
    }
}

impl From<HalError> for PresentError {
    fn from(error: HalError) -> Self {
        Self::Hal(error)
    }
}

impl From<PinMiss> for PresentError {
    fn from(error: PinMiss) -> Self {
        Self::AdapterPin(error)
    }
}

impl From<SurfaceError> for PresentError {
    fn from(error: SurfaceError) -> Self {
        Self::Surface(error)
    }
}

// ---------------------------------------------------------------------------
// Frame outcome
// ---------------------------------------------------------------------------

/// What one presented frame did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameOutcome {
    /// The frame was recorded, submitted and presented.
    Presented,
    /// The swapchain no longer matched the surface, so it was reconfigured and
    /// this frame was skipped. Expected traffic during a resize, not an error.
    Reconfigured,
    /// The window system has not asked for this frame yet, so nothing was
    /// acquired or presented: the last present carried a
    /// [`Presenter::request_frame`] whose
    /// [`FrameReady`](ShellEvent::FrameReady) has not been observed
    /// ([`Presenter::frame_due`] is `false`).
    ///
    /// **Not a failed present, and counted as neither kind.** A window on an
    /// output the compositor turned off is held here for as long as the output
    /// stays off, which is no reason to give up on the surface; a loop that
    /// counts frames that failed to present in a row leaves this out of the
    /// count, and one that counts presented frames leaves it out of that.
    /// [`acquire`](Presenter::acquire) reports it as `Ok(None)`, the answer it
    /// gives a reconfigure too, and `frame_due` is what tells the two apart.
    Held,
}

// ---------------------------------------------------------------------------
// Swapchain config
// ---------------------------------------------------------------------------

/// The swapchain parameters, kept so a reconfigure changes exactly one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SwapchainConfig {
    label: &'static str,
    format: Format,
    extent: (u32, u32),
    image_count: u32,
    present_mode: PresentMode,
    /// [`composite_alpha_for`]'s answer at open. Kept here, not recomputed,
    /// so a resize or a pacing change rebuilds the swapchain with the alpha it
    /// was opened with; D3D12 refuses a reconfigure that changes it.
    composite_alpha: CompositeAlpha,
}

impl SwapchainConfig {
    fn desc(self, surface: SurfaceHandle) -> SwapchainDesc<'static> {
        SwapchainDesc {
            label: Some(self.label),
            surface,
            format: self.format,
            extent: self.extent,
            image_count: self.image_count,
            present_mode: self.present_mode,
            composite_alpha: self.composite_alpha,
        }
    }
}

/// The swapchain a [`Presenter`] creates on a surface offering `caps`: the
/// preferred format, the present mode `pacing` asks for, one image more than
/// the minimum.
///
/// # Errors
///
/// [`PresentError::Unusable`] if the surface offers no format.
fn swapchain_config(
    caps: &crcbl_hal::SurfaceCaps,
    extent: (u32, u32),
    pacing: Pacing,
    composite_alpha: CompositeAlpha,
) -> Result<SwapchainConfig, PresentError> {
    let format = caps
        .preferred_format()
        .ok_or(PresentError::Unusable("the surface offers no format"))?;
    Ok(SwapchainConfig {
        label: "crcbl swapchain",
        format,
        extent,
        image_count: caps
            .min_image_count
            .saturating_add(1)
            .min(caps.max_image_count),
        present_mode: caps.choose_present_mode(pacing.preferences()),
        composite_alpha,
    })
}

/// One instance and device, shared by every [`Presenter`] opened on it.
///
/// From [`Presenter::shared`]; cloning it is cheap, and the device is torn down
/// only when every presenter on it and every handle are gone. A program with
/// windows that come and go — a bar per monitor, popups, toasts — keeps one of
/// these and opens each window with [`open`](Self::open), so no window's close
/// takes the device from the others. See
/// [`Presenter`'s docs](Presenter#one-device-for-several-windows) for why.
/// See `docs/known-issues.md`,
/// "NVIDIA's Wayland WSI crashes with a device per window".
#[derive(Clone, Debug)]
pub struct SharedGpu {
    instance: Arc<dyn Instance>,
    device: Arc<dyn Device>,
    adapter: crcbl_hal::AdapterId,
}

/// Why an adapter whose surface offers no premultiplied alpha cannot present a
/// transparent window. See [`composite_alpha_for`].
const NO_PREMULTIPLIED_ALPHA: &str =
    "the window is transparent, and the surface offers no premultiplied alpha to present it with";

/// The composite alpha a [`Presenter`] asks for, from whether the window is
/// transparent
/// ([`SurfaceTarget::transparent`](crcbl_hal::SurfaceTarget::transparent)) and
/// what the surface offers; `None` when it cannot present the window as it
/// was made.
///
/// A transparent window gets [`CompositeAlpha::PreMultiplied`], which is the
/// alpha `WindowDesc::transparent` promises and the one every window system
/// here composites by. A surface that does not offer it is refused rather than
/// drawn opaque: a window that silently is not what was asked is the failure
/// `crcbl-vk`'s refusal of a transparent Win32 window exists to prevent, and
/// unlike a pacing preference there is no fallback that still looks right.
/// A program that would rather have a solid background says so with
/// [`Transparency::Preferred`], which the adapter walk reads, not this.
///
/// An opaque window gets [`CompositeAlpha::Opaque`], as a presenter always
/// has, even where premultiplied is also offered: Vulkan on Wayland can offer
/// it for any surface, and an opaque window composited by whatever alpha the
/// renderer happened to write would show the desktop through it.
fn composite_alpha_for(transparent: bool, offered: &[CompositeAlpha]) -> Option<CompositeAlpha> {
    if !transparent {
        return Some(CompositeAlpha::Opaque);
    }
    offered
        .contains(&CompositeAlpha::PreMultiplied)
        .then_some(CompositeAlpha::PreMultiplied)
}

/// What a [`Presenter`] does with a transparent window that no adapter can
/// composite.
///
/// Read only for a window made with `WindowDesc::transparent`; an opaque
/// window is opaque whatever this says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Transparency {
    /// Refuse the open with [`PresentError::Unusable`], as a window that is
    /// silently not what was asked is worse than none. The default.
    #[default]
    Required,
    /// Fall back to the first adapter that can present the window at all, and
    /// present it opaque, with a warning in the log. For a program that would
    /// rather draw a solid background than no window; it asks
    /// [`Presenter::composite_alpha`] what it got.
    Preferred,
}

// ---------------------------------------------------------------------------
// Presenter
// ---------------------------------------------------------------------------

/// What [`Presenter::request_open`] should ask the device for.
///
/// Every field is a value the caller has already decided: which backend,
/// which adapter, which pacing. Nothing here reads a settings file or the
/// environment — the `crcbl` umbrella's `GpuContextDesc` is where a game's
/// settings become these values.
#[derive(Clone, Copy, Debug)]
pub struct PresenterDesc<'a> {
    /// The debug label for the device.
    pub label: &'a str,
    /// Which backend to open, or `None` to let [`crate::backend`]'s own table
    /// choose — and fall through past one that cannot present to the window.
    pub backend: Option<GpuBackend>,
    /// Which adapter class to open the device on, in
    /// [`ADAPTER_ENV_VAR`]'s vocabulary, or `None` to walk every adapter.
    ///
    /// [`adapter::pin`](crate::adapter::pin) is the process's own pin; a
    /// program that wants `CRCBL_ADAPTER` honoured passes
    /// `crcbl_app::adapter::pin().as_deref()` here. See [`Presenter::request_open`]
    /// for what a pin does to the walk.
    pub adapter_pin: Option<&'a str>,
    /// The adapter the program names itself, or `None` to let
    /// [`power_preference`](Self::power_preference) and the display rank them.
    /// [`adapter_pin`](Self::adapter_pin) wins over it.
    pub adapter_pick: Option<AdapterPick<'a>>,
    /// Which kind of adapter to rank first when nothing names one;
    /// [`PowerPreference::LowPower`] by default, because a program on this
    /// crate is an app. See [`crate::adapter::rank`].
    pub power_preference: PowerPreference,
    /// What to do with a transparent window no adapter can composite:
    /// [`Transparency::Required`] refuses the open, [`Transparency::Preferred`]
    /// presents it opaque.
    pub transparency: Transparency,
    /// Features the device must have. A device without them is an error.
    pub required_features: Features,
    /// Features to enable if present. Absent ones are simply not enabled — ask
    /// the returned [`Presenter::device`] what it got.
    pub optional_features: Features,
    /// How presented frames are paced against the display.
    ///
    /// The swapchain's present mode comes from this. A caller that wants to
    /// change it after start-up calls [`Presenter::set_pacing`], which rebuilds
    /// the swapchain: the mode is a swapchain property and cannot be edited in
    /// place.
    pub pacing: Pacing,
    /// How many frames may be in flight before a frame waits for the oldest;
    /// [`FRAMES_IN_FLIGHT`] by default. At least one.
    ///
    /// The depth of whatever per-frame ring the caller records into: a frame
    /// is recorded once the frame this many back has finished executing, so a
    /// ring this deep is never written while the device is reading it.
    pub frames_in_flight: usize,
    /// The GPU an earlier run saved from [`Presenter::gpu_choice`], to open on
    /// again; see [`crate::gpu_choice`]. [`Presenter::gpu_choice_outcome`]
    /// says what became of it. `None` by default.
    pub gpu_choice: Option<&'a GpuChoice>,
}

impl Default for PresenterDesc<'_> {
    fn default() -> Self {
        Self {
            label: "crcbl",
            backend: None,
            adapter_pin: None,
            adapter_pick: None,
            power_preference: PowerPreference::LowPower,
            transparency: Transparency::Required,
            required_features: Features::empty(),
            // `PRESENT_FEEDBACK` is asked for here because `acquire` already
            // calls `wait_until_presented` every frame: a device that has the
            // capability and was never asked for it answers that call
            // immediately forever, and the closed loop is dead code nothing can
            // reach. `PRESENT_TIMING` is the same argument for the same reason:
            // `submit_and_present` calls `display_timing` every frame, and
            // unasked-for it answers `Unknown` forever, so the presenter would
            // report every panel as unreadable and never negotiate the
            // extension chain that could have told it otherwise. Optional —
            // a device without them just keeps the open-loop frame limiter and
            // the `Unknown` cadence.
            optional_features: Features::PRESENT_FEEDBACK | Features::PRESENT_TIMING,
            pacing: Pacing::default(),
            frames_in_flight: FRAMES_IN_FLIGHT,
            gpu_choice: None,
        }
    }
}

/// A window's device and swapchain, driven entirely through the `crcbl-hal`
/// seam.
///
/// Nothing in this struct names a backend. [`Presenter::request_open`] asks
/// [`crate::backend`] for one **by value** and everything after it is
/// `dyn Instance` / `dyn Device` — which is what made the swap from the null
/// backend to `crcbl-vk` a change to one argument.
///
/// # One device for several windows
///
/// [`SharedGpu::open`] opens a second window's presenter on the first
/// one's instance and device, which both then hold: each window keeps its own
/// surface, swapchain and frames in flight, and the device goes when the last
/// of them does. Cheaper per window than a device each — measured on 2026-10-22
/// at about 110 ms and 25 MiB a window on NVIDIA's 615 driver, and 16 ms and
/// under 1 MiB on Mesa's ANV — and the only way to have two windows on NVIDIA
/// under Wayland that survives one of them closing: that driver crashes in the
/// second window's swapchain teardown once the first window's own device and
/// instance are gone.
#[derive(Debug)]
pub struct Presenter {
    instance: Arc<dyn Instance>,
    device: Arc<dyn Device>,
    queue: QueueHandle,
    surface: SurfaceHandle,
    /// The adapter the surface was matched against, kept so a pacing change can
    /// ask *this* surface which present modes it offers rather than choosing
    /// from a list cached at start-up.
    adapter: crcbl_hal::AdapterId,
    swapchain: SwapchainHandle,
    /// Everything `create_swapchain` was last called with, so a resize
    /// reconfigures with one field changed rather than a fresh guess.
    config: SwapchainConfig,
    /// `None` on a device without timeline semaphores; see the module docs.
    timeline: Option<SemaphoreHandle>,
    /// Submissions issued so far, and therefore the value the next one signals.
    ///
    /// Doubles as the present id: it is already monotonic and already one per
    /// frame, so the frame the display is being asked about and the frame the
    /// timeline is being asked about are the same number.
    submitted: u64,
    /// What the caller asked for, [`Pacing::Auto`] included. Kept apart from
    /// `effective_pacing` because "asked for `Auto` and the display turned out
    /// fixed" and "asked for `Vsync`" are different facts about a run, and
    /// because a later [`set_pacing`](Self::set_pacing) back to `Auto` resolves
    /// from here.
    pacing: Pacing,
    /// What is actually in force: `pacing` resolved against the one display
    /// observation, and therefore never [`Pacing::Auto`].
    ///
    /// This is the value the loop reads — the resolved [`PresentMode`] in
    /// `config` cannot answer whether waiting for the display is wanted at all,
    /// which [`Pacing::Off`] says it is not.
    effective_pacing: Pacing,
    /// [`PresenterDesc::frames_in_flight`].
    frames_in_flight: usize,
    in_flight: VecDeque<(u64, CommandBufferHandle)>,
    /// The extent the swapchain was last *configured* at, from
    /// [`AcquiredFrame::extent`]. Distinct from what the shell asked for.
    configured_extent: (u32, u32),
    /// The single cadence [`Device::display_timing`] reported, and the latch
    /// that stops it being asked twice.
    ///
    /// `None` is "not asked yet", which is a different thing from
    /// [`DisplayTiming::Unknown`] — "asked, and the display would not say".
    /// Collapsing them would make the query run every frame forever on every
    /// driver that answers `Unknown`, which today is every driver this repo can
    /// reach.
    ///
    /// Kept after the resolution rather than dropped, so that a later
    /// [`set_pacing`](Self::set_pacing) to [`Pacing::Auto`] can settle against
    /// the sample already taken instead of taking a second one.
    observed_timing: Option<DisplayTiming>,
    /// The window presented to, or `None` offscreen: what
    /// [`request_frame`](Self::request_frame) asks for and which
    /// [`FrameReady`](ShellEvent::FrameReady) [`observe`](Self::observe)
    /// takes as this presenter's answer.
    window: Option<WindowId>,
    /// Whether a frame request can be answered: `false` for a device that
    /// records rather than draws, presenting to a real window's surface.
    ///
    /// The answer to a request rides the commit a present makes, and the null
    /// device's present commits nothing, so on Wayland a request it carried
    /// would never be answered and the gate would stay shut for good. A
    /// headless window's target is
    /// [`Offscreen`](crcbl_hal::SurfaceTarget::Offscreen), where the shell
    /// answers at the next pump whatever the device did, so requests there are
    /// kept: they are how the gate is tested.
    answers_requests: bool,
    /// The window's [`Shell::present_hook`], told about every present: the
    /// size it was drawn at just before it, and that it went through after.
    ///
    /// `None` offscreen, where the shell has none, and wherever
    /// `answers_requests` is `false`, for the same reason: state the shell
    /// held for a frame would wait for a commit the null device's present
    /// never makes, where without the hook the shell commits it itself.
    present_hook: Option<PresentHook>,
    /// Where the window's frame request stands; see [`frame_gate`].
    frame: FrameGate,
    /// The choice of the adapter this presenter opened on, for the program to
    /// save; see [`Presenter::gpu_choice`].
    gpu_choice: GpuChoice,
    /// What became of the choice the program gave; see
    /// [`Presenter::gpu_choice_outcome`].
    gpu_choice_outcome: ChoiceOutcome,
    /// What chose this open's adapter over any saved choice; see
    /// [`Presenter::gpu_choice_overridden`].
    gpu_choice_overridden: Option<&'static str>,
    /// Scratch, reused every frame so a steady-state frame allocates nothing.
    waits: Vec<SemaphoreWait>,
    signals: Vec<SemaphoreSignal>,
    batch: Vec<CommandBufferHandle>,
}

// A presenter moves to whichever thread presents, so nothing it holds — the
// present hook above all, which a backend shares with its window — may take
// that away. Native only: on wasm the HAL's objects are not `Send` at all.
#[cfg(not(target_arch = "wasm32"))]
const _: () = {
    const fn send_and_sync<T: Send + Sync>() {}
    send_and_sync::<Presenter>();
};

/// How far [`PendingPresenter`] has got.
///
/// Exactly the two steps that can take longer than an instant, in order: the
/// backend instance (adapter enumeration is a promise on the web) and then the
/// device (`requestDevice` is a promise everywhere). Everything between them —
/// surface creation, surface-aware adapter selection, format and present-mode
/// choice — is synchronous on every backend and happens in one step when the
/// instance lands.
#[derive(Debug)]
enum OpenStage {
    Instance(PendingInstance),
    Device {
        adapter: crcbl_hal::AdapterId,
        config: SwapchainConfig,
        /// Ahead of `surface`, so the request goes before the surface it
        /// was made for.
        pending: Box<dyn crcbl_hal::PendingDevice>,
        surface: OpenSurface,
    },
    /// The presenter has been handed over, or a step failed.
    Done,
}

/// A [`Presenter`] being opened, one poll at a time.
///
/// From [`Presenter::request_open`]. Poll it until it yields; see
/// [`crcbl_hal::device`] for why start-up is shaped this way rather than
/// blocking, and [`crate::backend`] for the instance half of it.
///
/// Dropping one mid-flight abandons the open, and destroys the surface if one
/// was already created. A failed open destroys it too.
#[derive(Debug)]
pub struct PendingPresenter {
    stage: OpenStage,
    target: crcbl_hal::SurfaceTarget,
    /// The window `target` describes, or `None` offscreen.
    window: Option<WindowId>,
    /// The window's [`Shell::present_hook`], taken with `target` so the shell
    /// is not borrowed for the whole of start-up.
    present_hook: Option<PresentHook>,
    extent: (u32, u32),
    label: String,
    required_features: Features,
    optional_features: Features,
    /// Carried from the desc because the swapchain is built at the end of the
    /// open, several polls after the caller handed it over.
    pacing: Pacing,
    frames_in_flight: usize,
    /// [`PresenterDesc::adapter_pin`], owned because the open outlives the
    /// desc it came from.
    adapter_pin: Option<String>,
    /// [`PresenterDesc::adapter_pick`], owned for the same reason.
    adapter_pick: Option<OwnedPick>,
    /// [`PresenterDesc::power_preference`].
    power_preference: PowerPreference,
    /// [`PresenterDesc::transparency`].
    transparency: Transparency,
    /// [`PresenterDesc::backend`], kept to open again without a saved choice
    /// that turned out not to hold.
    backend: Option<GpuBackend>,
    /// The saved choice while it is still being tried: given, not ignored and
    /// not yet found stale.
    choice: Option<GpuChoice>,
    /// Whether the instance being opened holds the choice alone — its Vulkan
    /// driver, or its D3D12 adapter — so a refusal there means reopening
    /// without it.
    scoped: bool,
    /// What has become of the choice so far.
    outcome: ChoiceOutcome,
    /// The manifest of the Vulkan driver the instance being opened holds
    /// alone because it drives the window's display (`display_driver`), so
    /// a refusal there means reopening on every driver.
    display_driver: Option<std::path::PathBuf>,
}

/// An [`AdapterPick`] that owns its name, for a [`PendingPresenter`] that
/// outlives the desc the pick was borrowed from.
#[derive(Clone, Debug, PartialEq, Eq)]
enum OwnedPick {
    Class(crcbl_hal::DeviceType),
    Name(String),
}

impl OwnedPick {
    fn new(pick: AdapterPick<'_>) -> Self {
        match pick {
            AdapterPick::Class(class) => Self::Class(class),
            AdapterPick::Name(name) => Self::Name(name.to_owned()),
        }
    }

    fn borrow(&self) -> AdapterPick<'_> {
        match self {
            Self::Class(class) => AdapterPick::Class(*class),
            Self::Name(name) => AdapterPick::Name(name),
        }
    }
}

impl Presenter {
    /// A handle on this presenter's instance and device, for opening more
    /// windows on them with [`SharedGpu::open`]. See [the type's
    /// docs](Self#one-device-for-several-windows).
    #[must_use]
    pub fn shared(&self) -> SharedGpu {
        SharedGpu {
            instance: Arc::clone(&self.instance),
            device: Arc::clone(&self.device),
            adapter: self.adapter,
        }
    }

    /// The device, for building renderers and recording work.
    #[must_use]
    pub fn device(&self) -> &dyn Device {
        self.device.as_ref()
    }

    /// The device, shared, for work that outlives a borrow of this presenter:
    /// a renderer built on a worker thread while frames keep presenting.
    ///
    /// Sound because every [`Device`] method takes `&self` and each backend
    /// synchronises itself — see [`crcbl_hal::device`]. What the clone does not
    /// extend is the presenter's teardown: [`Presenter::destroy`] still drains
    /// and destroys the swapchain, so work holding a clone must be finished, and
    /// what it built destroyed, before then.
    #[must_use]
    pub fn shared_device(&self) -> Arc<dyn Device> {
        Arc::clone(&self.device)
    }

    /// The choice of the adapter this presenter opened on, for the program to
    /// save and give back as [`PresenterDesc::gpu_choice`] next time; see
    /// [`crate::gpu_choice`]. On Vulkan it carries the driver's manifest when
    /// the open used one; otherwise
    /// `GpuChoice::locate_vulkan_driver` finds it, off the start-up path.
    #[must_use]
    pub fn gpu_choice(&self) -> &GpuChoice {
        &self.gpu_choice
    }

    /// What became of [`PresenterDesc::gpu_choice`]: used, stale — save
    /// [`gpu_choice`](Self::gpu_choice) in its place — ignored, or not given.
    #[must_use]
    pub fn gpu_choice_outcome(&self) -> &ChoiceOutcome {
        &self.gpu_choice_outcome
    }

    /// What chose this open's adapter instead of any saved choice — the
    /// adapter pin, the program's pick or a Vulkan loader driver variable —
    /// **whether or not a choice was given**, or `None` if nothing did.
    ///
    /// The answer to "may I save [`gpu_choice`](Self::gpu_choice)?": an open
    /// something overrode is that override's adapter, and saving it would make
    /// a one-off pin the program's choice from then on. With no choice given,
    /// [`gpu_choice_outcome`](Self::gpu_choice_outcome) is `NotGiven` and does
    /// not say this; with one given, it is `Ignored(Overridden(_))` naming
    /// the same thing.
    #[must_use]
    pub fn gpu_choice_overridden(&self) -> Option<&'static str> {
        self.gpu_choice_overridden
    }

    /// The swapchain everything renders into, for a caller that wants the
    /// seam's present-feedback calls directly — `Device::wait_until_presented`
    /// is how a frame is held for the display.
    #[must_use]
    pub const fn swapchain(&self) -> SwapchainHandle {
        self.swapchain
    }

    /// The adapter this presenter opened its device on.
    ///
    /// **The only way an application can say which GPU it is running on.** Every
    /// other place that names one is inside a backend, writing to the log, so a
    /// caller that wants it on screen or in a test's output has nothing to read
    /// — and "which device produced this frame" is the first question asked of
    /// any measurement.
    ///
    /// `None` only if the adapter list changed under the presenter, which no
    /// backend does while a device is open.
    #[must_use]
    pub fn adapter(&self) -> Option<crcbl_hal::AdapterInfo> {
        self.instance
            .adapters()
            .into_iter()
            .find(|info| info.id == self.adapter)
    }

    /// The composite alpha the swapchain presents with:
    /// [`CompositeAlpha::PreMultiplied`] for a transparent window composited
    /// as it was made, [`CompositeAlpha::Opaque`] for an opaque one, or for a
    /// transparent one [`Transparency::Preferred`] let fall back.
    #[must_use]
    pub const fn composite_alpha(&self) -> CompositeAlpha {
        self.config.composite_alpha
    }

    /// The graphics queue everything is submitted to.
    #[must_use]
    pub const fn queue(&self) -> QueueHandle {
        self.queue
    }

    /// The format the swapchain was created with — what a pipeline rendering
    /// into it has to name.
    #[must_use]
    pub const fn format(&self) -> Format {
        self.config.format
    }

    /// The swapchain's current size — the one it was **configured** at.
    #[must_use]
    pub const fn extent(&self) -> (u32, u32) {
        self.configured_extent
    }

    /// How many frames may be in flight: [`PresenterDesc::frames_in_flight`].
    #[must_use]
    pub const fn frames_in_flight(&self) -> usize {
        self.frames_in_flight
    }

    /// What the caller asked for, [`Pacing::Auto`] included.
    ///
    /// Pair with [`effective_pacing`](Self::effective_pacing): this one is the
    /// request, that one is the answer.
    #[must_use]
    pub const fn pacing(&self) -> Pacing {
        self.pacing
    }

    /// What is actually pacing the frames. Never [`Pacing::Auto`].
    ///
    /// Equal to [`pacing`](Self::pacing) unless [`Pacing::Auto`] was asked for,
    /// in which case it is [`Pacing::Vsync`] or [`Pacing::Adaptive`] depending
    /// on what the display reported.
    ///
    /// # The observation behind it happens once
    ///
    /// After the first present — never before it, because
    /// `VK_EXT_present_timing` is specified to report nothing until an image
    /// has been presented — the display is asked exactly once, and the answer
    /// settles this for the life of the presenter. It is not re-read on a
    /// resize, a display-mode change, or a window dragged to another monitor,
    /// and [`set_pacing`](Self::set_pacing) does not re-read it either.
    ///
    /// **Once, rather than until it answers**, because a driver that only ever
    /// reports [`DisplayTiming::Unknown`] would otherwise be re-queried every
    /// frame for the life of the process — and that is every driver this repo
    /// has been able to test against. The known cost: a platform that needs
    /// more than one present before it will answer reads `Unknown` here and
    /// stays on [`Pacing::Vsync`], which is the documented fallback. A caller
    /// on such a platform asks for [`Pacing::Adaptive`] by name.
    ///
    /// # What has actually been observed
    ///
    /// Only [`DisplayTiming::Unknown`] has ever come back from a real driver in
    /// this repo — see `docs/backlog/gpu-windowed-present-coverage.md`. The
    /// [`Variable`](DisplayTiming::Variable), [`Stepped`](DisplayTiming::Stepped)
    /// and [`Fixed`](DisplayTiming::Fixed) paths through the resolution are
    /// exercised by unit tests and by nothing else on any machine.
    #[must_use]
    pub const fn effective_pacing(&self) -> Pacing {
        self.effective_pacing
    }

    /// Tears the swapchain and the surface down, in the order the seam
    /// requires. The device must already be idle — call [`Presenter::drain`]
    /// and release the caller's own objects first.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if a final wait failed, or if the device had an
    /// out-of-band error left to report.
    pub fn destroy(mut self) -> Result<(), PresentError> {
        self.drain()?;
        if let Some(semaphore) = self.timeline.take() {
            self.device.destroy_semaphore(semaphore);
        }
        // Swapchain before surface, surface before the window the caller owns;
        // the device is allowed to outlive its instance, so their drop order is
        // the one the struct declares.
        self.device.destroy_swapchain(self.swapchain);
        self.instance.destroy_surface(self.surface);

        // **The last chance anything has to read the out-of-band channel.**
        // `acquire` drains it at the top of every frame, which leaves the whole
        // of teardown uncovered: the final submit's errors do not arrive until
        // it has completed, and there is no frame after that to hear them. A
        // run that violated the specification on its way out used to exit 0.
        // After the destroys above rather than before, so the teardown calls
        // themselves are inside what this reports.
        if let Some(message) = self.device.take_error() {
            return Err(PresentError::Hal(HalError::Backend(message)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
