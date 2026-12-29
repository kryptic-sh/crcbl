//! The Wayland backend: connection, registry, `xdg-shell` window lifecycle,
//! `wl_seat` input, pointer constraints, fractional scale, decorations and
//! layer-shell panels.
//!
//! Not `pub`: [`backend`](crate::backend) is the only way to reach a real
//! shell, because `WaylandShell::new()` in a consumer's source is the platform
//! leak this whole seam exists to prevent. `#[cfg(desktop_unix)]` — Linux and
//! FreeBSD, which `build.rs` sets it for — rather than `#[cfg(unix)]`, because
//! macOS is a Unix with no Wayland.
//!
//! The windowing rules' Linux policy (`docs/backends.md`) in one sentence:
//! **libwayland-client owns the connection and the proxy objects; the protocol
//! layer above `wl_proxy_marshal_array_flags` is ours.** [`ffi`] is the first
//! half — hand-written `extern "C"` declarations, reached by `dlopen` for the
//! reasons that module states. [`protocol`] is the second — generated at build
//! time by `crcbl-wl-scanner` from the vendored XML. [`xkb`] applies the same
//! test to libxkbcommon and reaches the same answer, for reasons written out
//! there.
//!
//! # What is in this backend
//!
//! P0.5a landed the window lifecycle: connect, bind `wl_compositor` /
//! `xdg_wm_base` / `wl_output`, create `wl_surface` + `xdg_surface` +
//! `xdg_toplevel`, the configure/ack handshake, title, size constraints,
//! windowed ↔ borderless, the close request, and monitor enumeration.
//!
//! P0.5b added everything downstream of `wl_seat`:
//!
//! | Protocol | What it gives the engine |
//! | --- | --- |
//! | `wl_seat` / `wl_pointer` / `wl_keyboard` | [`ShellEvent::Key`], [`PointerMotion`](ShellEvent::PointerMotion), [`Button`](ShellEvent::Button), [`Wheel`](ShellEvent::Wheel), [`PointerFocus`](ShellEvent::PointerFocus), [`Focus`](ShellEvent::Focus), [`TextCommit`](ShellEvent::TextCommit) |
//! | `pointer-constraints-v1` | [`PointerMode::Locked`] and [`PointerMode::Confined`] |
//! | `relative-pointer-v1` | `raw_delta` — unaccelerated aim input |
//! | `fractional-scale-v1` + `wp_viewporter` | non-integer [`WindowConfiguration::scale_factor`] |
//! | `xdg-output-v1` | [`MonitorInfo::bounds`] that means something above scale 1 |
//! | `xdg-decoration-v1` | server-side title bars where the compositor does them |
//!
//! P0.5c added `wl_data_device_manager` and the three interfaces under it:
//!
//! | Protocol | What it gives the engine |
//! | --- | --- |
//! | `wl_data_device` + `wl_data_offer` | [`Shell::clipboard_request`] → [`ClipboardData`](ShellEvent::ClipboardData), and drops → [`DroppedFile`](ShellEvent::DroppedFile) |
//! | `wl_data_source` | [`Shell::clipboard_offer`] — we own the selection and produce the bytes on demand |
//!
//! Panels came with `wlr-layer-shell`:
//!
//! | Protocol | What it gives the engine |
//! | --- | --- |
//! | `zwlr_layer_shell_v1` + `zwlr_layer_surface_v1` | [`WindowRole::Panel`] — see [`layer`] |
//! | `xdg_popup` + `xdg_positioner` | [`WindowRole::Popup`] — see [`popup`] |
//!
//! And input methods with `text-input-v3`:
//!
//! | Protocol | What it gives the engine |
//! | --- | --- |
//! | `zwp_text_input_v3` | [`TextPreedit`](ShellEvent::TextPreedit) and composed [`TextCommit`](ShellEvent::TextCommit), for a window that named a field with [`Shell::set_text_input`] — see [`text_input`] |
//!
//! And a window's input region with core `wl_surface.set_input_region` — see
//! [`region`] and [`Shell::set_input_region`] — and frame pacing with core
//! `wl_surface.frame` — see [`frame`] and [`Shell::request_frame`].
//!
//! Still deliberately absent: touch, tablet, the *primary*
//! selection (`wp_primary_selection_v1` — middle-click paste, which the seam
//! has no vocabulary for) and starting a drag from one of our own windows. That
//! last one is a real gap and is stated as one: the destination half is here,
//! the origin half needs a seam request and a drag icon, and an icon is a
//! surface with a buffer, which is the renderer's. [`ShellCaps`] reflects all of
//! this exactly — see [`WaylandShell::caps`].
//!
//! # What a real compositor does that `HeadlessShell` does not model
//!
//! Findings from the nested-sway suite, in the order they cost time:
//!
//! 1. **The first configure usually carries no size.** `xdg-shell` says the
//!    compositor answers the initial commit with an `xdg_surface.configure`,
//!    and that a `0 × 0` in the accompanying `xdg_toplevel.configure` means
//!    "you choose". [`HeadlessShell`](crate::HeadlessShell) always dictates a
//!    size. Both shapes satisfy the seam's contract, but a backend has to
//!    supply the fallback, and this one falls back to
//!    [`WindowDesc::size`](crate::WindowDesc::size) scaled by the current
//!    factor.
//! 2. **Size arrives before scale.** A window's integer scale comes from
//!    `wl_surface.enter`, which a compositor only sends once the surface is
//!    *mapped* — and mapping requires a buffer. So the first configure is
//!    necessarily at scale 1.0 and the true scale arrives later as a
//!    [`ShellEvent::ScaleFactorChanged`]. `fractional-scale-v1` improves on
//!    this but does not fix it: `wp_fractional_scale_v1.preferred_scale` is
//!    also only sent for a mapped surface.
//! 3. **Configures arrive in two messages and take effect on the third.**
//!    `xdg_toplevel.configure` carries the size and the states,
//!    `xdg_surface.configure` carries the serial and means "that is the whole
//!    update", and `ack_configure` + `commit` is the reply. This backend
//!    accumulates and only publishes a [`WindowConfiguration`] on the
//!    `xdg_surface.configure`, which is what keeps a consumer from ever seeing
//!    a size without its states.
//! 4. **Configured is not the same as managed.** A surface is mapped exactly
//!    while it has a *buffer*, and an unmapped `xdg_toplevel` gets its one
//!    initial configure and nothing else ever again: no compositor-chosen
//!    geometry, no answer to `set_fullscreen`, no entry in the window
//!    manager's tree, **and no `wl_pointer.enter` or `wl_keyboard.enter`** —
//!    an unmapped surface cannot receive input, because there is nothing on
//!    screen to point at. Attaching a buffer is the renderer's job, so this
//!    backend cannot map a window on its own, by design; see
#![cfg_attr(feature = "wayland-e2e", doc = "   [`e2e`].")]
#![cfg_attr(
    not(feature = "wayland-e2e"),
    doc = "   `e2e`, behind the `wayland-e2e` feature."
)]
//! 5. **A seat can have no devices at all.** `wl_seat.capabilities` is `0` on
//!    a headless compositor and changes at runtime when a device is plugged
//!    in. There is no "the keyboard" — there is whatever the seat currently
//!    has, and it can go away mid-session.
//! 6. **The clipboard is focus-gated and arrives late.**
//!    `wl_data_device.selection` is delivered *only* to the client that has
//!    keyboard focus on that seat, and again whenever focus arrives — so a
//!    client's knowledge of the clipboard is acquired on focus and goes stale
//!    when focus leaves, and a background window cannot read the clipboard at
//!    all. This is what [`Shell::clipboard_readable`] reports and why
//!    [`clipboard_request`](Shell::clipboard_request) *holds* a read it cannot
//!    yet answer: answering "empty" would be indistinguishable from an empty
//!    clipboard, and the end-to-end suite proved the cost of that by needing a
//!    retry loop no editor would contain.
//!
//!    A corollary that only showed up once "held, not empty" was enforced:
//!    **claiming the selection invalidates what we know until the compositor
//!    echoes it back.** Between `set_selection` and the `selection` event it
//!    provokes, this client's own offer describes the clipboard it *replaced*
//!    — so pasting one's own copy answered `Empty` until
//!    [`clipboard_offer`](Shell::clipboard_offer) started clearing
//!    `selection_seen` too.
//! 7. **Claiming the selection needs an input serial.** A client that has
//!    received no input on a seat cannot take the clipboard, because
//!    `set_selection` quotes the serial of the event that caused it and a
//!    compositor checks it. That is a *feature* — it is what stops a background
//!    process stealing the clipboard — and it means
//!    [`clipboard_offer`](Shell::clipboard_offer) can legitimately fail on a
//!    window nobody has touched.
//!
//! # Decision: the shell synthesizes key repeats
//!
//! `wl_keyboard.repeat_info` hands the client a rate and a delay and **no
//! repeat events**: on Wayland, generating them is the client's job by
//! protocol design. The choice is therefore where in the client they are
//! generated, and this backend does it, marking every one
//! [`repeat: true`](ShellEvent::Key).
//!
//! The case for pushing it up to `crcbl-input`'s action layer is
//! real — a shell that fabricates edges can confuse hold-pattern detection —
//! and it loses on three counts:
//!
//! * **The seam already decided.** [`ShellEvent::Key`] carries `repeat`, and
//!   its documentation is explicit that filtering repeats at the source breaks
//!   text fields while dropping the flag breaks jump buttons, "so the fact is
//!   carried and the consumer decides".
//!   [`HeadlessShell::key_repeat`](crate::HeadlessShell::key_repeat) already
//!   produces them. A Wayland backend that never did would make the flag dead
//!   on the only real platform and `HeadlessShell` a model of nothing.
//! * **Hold patterns are protected by construction, not by luck.** A repeat is
//!   `repeat: true` and never `Released`, so `hold(400ms)` — which measures
//!   press edge to release edge — cannot see one. A pattern evaluator that
//!   keys on `repeat == false` is correct with no coordination.
//! * **Nobody else can do it better.** The timer has to live next to the
//!   socket. Repeats here are scheduled on `CLOCK_MONOTONIC` and stamped with
//!   the instant they were *due*, not the instant the queue was drained, so a
//!   16 ms frame does not quantize them — the exact property
//!   [`event`](crate::event) says timestamps exist for.
//!   [`wait_events`](Shell::wait_events) shortens its timeout to the next
//!   repeat, so an editor idling at zero frames per second still repeats.
//!
//! Guards, because a fabricated event stream needs them: no repeat is
//! generated for a key XKB says does not repeat (modifiers, Caps Lock); a
//! repeat stops on release, on focus loss, on the pointer's seat losing its
//! keyboard, and on a keymap change; and a run that falls more than four
//! intervals behind resynchronises instead of emitting the backlog.

mod activation;
mod cursor_shape;
mod data;
mod data_device;
mod dmabuf;
mod fd;
pub mod ffi;
mod frame;
mod input;
mod layer;
mod owed;
mod popup;
mod present;
pub mod protocol;
mod region;
mod text_input;

/// The evdev table and libxkbcommon, which are Linux facts rather than Wayland
/// ones and are therefore shared with the X11 backend.
///
/// Re-exported under this module's own namespace so that everything below
/// spells them `keymap::` and `xkb::` the way it always did; see
/// [`crate::linux`] for why they live one level up.
pub(crate) use crate::linux::{
    keymap,
    xkb,
};

/// Test-only: maps a window's surface with a stand-in buffer, and drives real
/// input through virtual devices.
///
/// Behind the `wayland-e2e` feature because it is scaffolding, not shell — see
/// the module's own docs for why the end-to-end suite cannot do without it and
/// why the shipping backend must not contain it.
#[cfg(feature = "wayland-e2e")]
pub mod e2e;

use core::ffi::{
    CStr,
    c_int,
    c_void,
};
use core::ptr::{
    self,
    NonNull,
};
use core::time::Duration;
use std::collections::VecDeque;
use std::ffi::CString;
use std::os::fd::AsRawFd as _;
use std::sync::Arc;

use crcbl_core::input::{
    DeviceId,
    Keysym,
    Modifiers,
    ScrollDelta,
};
use crcbl_core::{
    EventTime,
    KeyCode,
    Pool,
    SurfaceTarget,
};

use crate::{
    ClipboardContent,
    ClipboardOffer,
    ClipboardRequestId,
    CloseReply,
    CursorIcon,
    DisplayMode,
    LogicalSize,
    MimeType,
    MonitorId,
    MonitorInfo,
    PhysicalPoint,
    PhysicalRect,
    PointerMode,
    ReceivedMime,
    Shell,
    ShellBackend,
    ShellCaps,
    ShellError,
    ShellEvent,
    SizeConstraints,
    TextPurpose,
    WindowConfiguration,
    WindowDesc,
    WindowId,
    WindowRole,
    WindowState,
};

use crcbl_wayland::{
    Disconnected,
    Display,
};
use data::{
    Delivery,
    HeldRead,
    Resolution,
    Transfer,
};
use ffi::{
    Lib,
    WlArgument,
    WlMessage,
    WlProxy,
};
use protocol::cursor_shape::{
    wp_cursor_shape_device_v1,
    wp_cursor_shape_manager_v1,
};
use protocol::fractional_scale::{
    wp_fractional_scale_manager_v1,
    wp_fractional_scale_v1,
};
use protocol::layer_shell::{
    zwlr_layer_shell_v1,
    zwlr_layer_surface_v1,
};
use protocol::linux_dmabuf::{
    zwp_linux_dmabuf_feedback_v1,
    zwp_linux_dmabuf_v1,
};
use protocol::pointer_constraints::{
    zwp_locked_pointer_v1,
    zwp_pointer_constraints_v1,
};
use protocol::relative_pointer::{
    zwp_relative_pointer_manager_v1,
    zwp_relative_pointer_v1,
};
use protocol::text_input::zwp_text_input_manager_v3;
use protocol::viewporter::{
    wp_viewport,
    wp_viewporter,
};
use protocol::wayland::{
    wl_callback,
    wl_compositor,
    wl_data_device,
    wl_data_device_manager,
    wl_data_offer,
    wl_data_source,
    wl_keyboard,
    wl_output,
    wl_pointer,
    wl_region,
    wl_registry,
    wl_seat,
    wl_surface,
};
use protocol::xdg_activation::{
    xdg_activation_token_v1,
    xdg_activation_v1,
};
use protocol::xdg_decoration::{
    zxdg_decoration_manager_v1,
    zxdg_toplevel_decoration_v1,
};
use protocol::xdg_output::{
    zxdg_output_manager_v1,
    zxdg_output_v1,
};
use protocol::xdg_shell::{
    xdg_popup,
    xdg_surface,
    xdg_toplevel,
    xdg_wm_base,
};

/// Versions this backend binds globals at.
///
/// Capped at what the code actually implements, never at what the compositor
/// offers: binding a higher version means promising to handle events this build
/// has never seen. `wl_output` 4 is the lowest version that reports
/// [`wl_output.name`](protocol::wayland::wl_output), which is the only stable
/// identifier a monitor has.
const COMPOSITOR_VERSION: u32 = 4;
/// See [`COMPOSITOR_VERSION`]. `xdg_wm_base` 1 is all the window lifecycle
/// needs, and 3 adds `xdg_popup.reposition`, which
/// [`ShellCaps::POPUP_REPOSITION`] reports; 4 and 5 add `configure_bounds` and
/// `wm_capabilities`, which this backend does not act on. Neither 2 nor 3
/// sends an event a client did not ask for.
const WM_BASE_VERSION: u32 = 3;
/// See [`COMPOSITOR_VERSION`].
const OUTPUT_VERSION: u32 = 4;
/// `wl_seat` 8 is the lowest version whose `wl_pointer` sends
/// [`axis_value120`](protocol::wayland::wl_pointer) — the high-resolution wheel
/// event a smooth-scrolling UI needs, and the reason not to stop at 5.
///
/// 9 adds `axis_relative_direction` (which physical direction produced an
/// already-inverted value — informational) and 10 adds
/// `key_state.repeated`, a compositor-generated repeat. Neither is acted on
/// here, and binding 10 in particular would give this backend two repeat
/// sources with no way to reconcile them — see the [module docs](self).
const SEAT_VERSION: u32 = 8;
/// `zxdg_output_manager_v1` 2 deprecates `name`/`description` in favour of
/// `wl_output` 4's, and 3 stops sending `zxdg_output_v1.done` in favour of
/// `wl_output.done`. This backend settles outputs on `wl_output.done` either
/// way, so 3 is free.
const XDG_OUTPUT_VERSION: u32 = 3;
/// `zxdg_decoration_manager_v1` 1 is the whole protocol; 2 only adds an error
/// code for a case this backend cannot reach (it never orphans a decoration).
const DECORATION_VERSION: u32 = 1;
/// `wl_data_device_manager` 3 is the version that has drag-and-drop actions:
/// `wl_data_offer.set_actions`/`finish` and `wl_data_source.set_actions`. A
/// version-1 or -2 device works for the clipboard and negotiates no action at
/// all, which is why every `set_actions` below is version-guarded.
///
/// 4 adds only `wl_data_device_manager.release`, a destructor for the manager
/// itself. This backend destroys the manager proxy client-side at shutdown, on
/// a connection that is being closed in the same breath, so there is nothing to
/// tell the compositor and nothing to gain — see [`COMPOSITOR_VERSION`] for the
/// rule about binding versions the code does not implement.
const DATA_DEVICE_VERSION: u32 = 3;
/// `wp_fractional_scale_v1` reports scale as a fraction of this.
const FRACTIONAL_SCALE_DENOMINATOR: f64 = 120.0;
/// The longest [`wait_events`](Shell::wait_events) may sleep while a clipboard
/// transfer is in flight.
///
/// The descriptors are in the poll, so a peer that writes wakes the wait
/// immediately; this bounds only the case where nothing happens at all, so that
/// [`fd::TIMEOUT`] is reached instead of slept through.
const TRANSFER_POLL: Duration = Duration::from_millis(50);

// ---------------------------------------------------------------------------
// Timestamps
// ---------------------------------------------------------------------------

/// Converts Wayland's `CLOCK_MONOTONIC` milliseconds onto the engine epoch.
///
/// [`EventTime`] requires "a duration measured from the same origin as the
/// [`TimeSource`](crcbl_core::time::TimeSource) driving
/// [`FrameClock::update`](crcbl_core::FrameClock::update)". Wayland gives a
/// **32-bit** millisecond counter sampled from `CLOCK_MONOTONIC`, which is a
/// different origin *and* wraps every 49.7 days, so a backend that forwards it
/// produces an input pipeline that silently breaks after a month and a half of
/// uptime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TimeBase {
    /// `CLOCK_MONOTONIC` nanoseconds at the engine epoch.
    epoch_nanos: u64,
}

impl TimeBase {
    /// An epoch of "now", which is the shell's creation.
    fn now() -> Self {
        Self {
            epoch_nanos: ffi::monotonic_nanos(),
        }
    }

    /// Moves the epoch so that this instant reads as `elapsed`.
    ///
    /// See [`WaylandShell::align_event_clock`].
    fn align(&mut self, elapsed: Duration) {
        let now = ffi::monotonic_nanos();
        self.epoch_nanos =
            now.saturating_sub(u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX));
    }

    /// Widens a 32-bit Wayland timestamp and rebases it.
    ///
    /// Pure so it can be tested without a compositor, which matters because the
    /// wrap is unobservable in any session shorter than seven weeks.
    ///
    /// `wayland_millis` is a raw `u32` off the wire, carried by every pointer
    /// and keyboard event and validated by nobody, so the widening is written as
    /// "pick the nearest candidate that exists" rather than as an adjustment.
    /// The candidate one wrap *below* the current one only exists on a machine
    /// that has been up for 49.7 days; before that `now_millis` has no high bits
    /// and subtracting a wrap underflows — which is what the earlier
    /// `full -= WRAP` did, panicking in debug and producing a timestamp around
    /// 1.8 × 10¹⁹ ms in release for any event whose stamp merely ran ahead of
    /// our sample.
    fn rebase(epoch_nanos: u64, now_nanos: u64, wayland_millis: u32) -> EventTime {
        const WRAP: u64 = 1 << 32;
        let now_millis = now_nanos / 1_000_000;
        // An event is always within a few milliseconds of the present, so of
        // the reconstructions that are representable at all, the one nearest
        // `now` is the right one.
        let current = (now_millis & !(WRAP - 1)) | u64::from(wayland_millis);
        let full = [
            current.checked_sub(WRAP),
            Some(current),
            current.checked_add(WRAP),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|candidate| candidate.abs_diff(now_millis))
        .expect("the current wrap is always a candidate");
        let epoch_millis = epoch_nanos / 1_000_000;
        EventTime::from_millis(full.saturating_sub(epoch_millis))
    }

    /// This base applied to a compositor millisecond timestamp.
    ///
    /// What every `wl_pointer` and `wl_keyboard` event goes through.
    fn event_time(self, wayland_millis: u32) -> EventTime {
        Self::rebase(self.epoch_nanos, ffi::monotonic_nanos(), wayland_millis)
    }

    /// This base applied to a 64-bit `CLOCK_MONOTONIC` microsecond timestamp.
    ///
    /// `zwp_relative_pointer_v1.relative_motion` carries one, split across two
    /// `uint`s. It needs no wrap handling at all — 64 bits of microseconds is
    /// half a million years — which is why relative motion is the more accurate
    /// of the two clocks a pointer event can arrive on, and why a merged
    /// motion event prefers it.
    fn event_time_micros(self, micros: u64) -> EventTime {
        EventTime::from_micros(micros.saturating_sub(self.epoch_nanos / 1_000))
    }

    /// The current instant, on the engine epoch.
    ///
    /// For the events a compositor sends with **no timestamp at all**:
    /// `wl_pointer.enter` and `wl_pointer.leave` carry a serial and a position
    /// and no time, and neither does a focus change synthesized because a seat
    /// lost its pointer. [`EventTime`] states the rule for exactly this case —
    /// "it stamps the event with the *current* time rather than
    /// [`EventTime::ZERO`], because a zero timestamp reads as 'this happened at
    /// process start' to every consumer downstream".
    fn event_time_now(self) -> EventTime {
        self.event_time_nanos(ffi::monotonic_nanos())
    }

    /// This base applied to a raw `CLOCK_MONOTONIC` nanosecond reading.
    ///
    /// Used for synthesized key repeats, which are stamped with the instant
    /// they were *due* rather than the instant the queue happened to be
    /// drained.
    fn event_time_nanos(self, nanos: u64) -> EventTime {
        EventTime::from_duration(Duration::from_nanos(nanos.saturating_sub(self.epoch_nanos)))
    }
}

// ---------------------------------------------------------------------------
// The dispatcher's side of the world
// ---------------------------------------------------------------------------

/// Which interface a proxy we attached a dispatcher to belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObjectKind {
    Registry,
    WmBase,
    Output,
    XdgOutput,
    Surface,
    XdgSurface,
    XdgToplevel,
    XdgPopup,
    LayerSurface,
    Decoration,
    FractionalScale,
    /// A `wl_callback` from `wl_surface.frame`; see [`frame`].
    FrameCallback,
    /// The default `zwp_linux_dmabuf_feedback_v1`; see [`dmabuf`].
    DmabufFeedback,
    Seat,
    Pointer,
    Keyboard,
    RelativePointer,
    TextInput,
    DataDevice,
    DataOffer,
    DataSource,
    /// An `xdg_activation_token_v1`; see [`activation`].
    ActivationToken,
    /// A proxy whose events we deliberately do not read.
    ///
    /// Attaching a do-nothing dispatcher rather than leaving the proxy bare:
    /// libwayland logs a warning for every event delivered to a listener-less
    /// proxy, which buries the compositor log the e2e harness prints on failure.
    Ignored,
}

/// One decoded event, with every borrow already copied out.
///
/// The dispatcher runs *inside* libwayland, where strings and arrays point into
/// closure storage that dies when it returns. Copying here rather than
/// borrowing is what lets [`Sink`] be a plain queue that the pump drains
/// afterwards, with no reentrancy and no lifetimes crossing the FFI boundary.
#[derive(Clone, Debug)]
enum RawEvent {
    Global {
        name: u32,
        interface: String,
        version: u32,
    },
    GlobalRemove {
        name: u32,
    },
    Ping {
        serial: u32,
    },
    OutputGeometry {
        output: usize,
        x: i32,
        y: i32,
    },
    OutputMode {
        output: usize,
        flags: u32,
        width: i32,
        height: i32,
        refresh: i32,
    },
    OutputScale {
        output: usize,
        factor: i32,
    },
    OutputName {
        output: usize,
        name: String,
    },
    OutputDone {
        output: usize,
    },
    XdgOutputPosition {
        xdg_output: usize,
        x: i32,
        y: i32,
    },
    XdgOutputSize {
        xdg_output: usize,
        width: i32,
        height: i32,
    },
    XdgOutputName {
        xdg_output: usize,
        name: String,
    },
    SurfaceEnter {
        surface: usize,
        output: usize,
    },
    SurfaceLeave {
        surface: usize,
        output: usize,
    },
    FrameDone {
        callback: usize,
    },
    XdgSurfaceConfigure {
        xdg_surface: usize,
        serial: u32,
    },
    ToplevelConfigure {
        toplevel: usize,
        width: i32,
        height: i32,
        states: Vec<u32>,
    },
    ToplevelClose {
        toplevel: usize,
    },
    /// The size and place the compositor gave a popup; completed by the
    /// `xdg_surface.configure` that follows, as a toplevel's is.
    PopupConfigure {
        popup: usize,
        width: i32,
        height: i32,
    },
    /// The compositor dismissed a popup: a click outside a grabbing one, or its
    /// parent going.
    PopupDone {
        popup: usize,
    },
    LayerConfigure {
        layer_surface: usize,
        serial: u32,
        width: u32,
        height: u32,
    },
    /// The compositor will not show the panel again: its output went, or the
    /// user removed it.
    LayerClosed {
        layer_surface: usize,
    },
    DecorationConfigure {
        decoration: usize,
        mode: u32,
    },
    PreferredScale {
        object: usize,
        scale: u32,
    },
    SeatCapabilities {
        seat: usize,
        capabilities: u32,
    },
    PointerEnter {
        pointer: usize,
        serial: u32,
        surface: usize,
        x: i32,
        y: i32,
    },
    PointerLeave {
        pointer: usize,
        serial: u32,
        surface: usize,
    },
    PointerMotion {
        pointer: usize,
        time: u32,
        x: i32,
        y: i32,
    },
    PointerButton {
        pointer: usize,
        serial: u32,
        time: u32,
        button: u32,
        state: u32,
    },
    PointerAxis {
        pointer: usize,
        time: u32,
        axis: u32,
        value: i32,
    },
    PointerAxisSource {
        pointer: usize,
        source: u32,
    },
    PointerAxisDiscrete {
        pointer: usize,
        axis: u32,
        discrete: i32,
    },
    PointerAxisValue120 {
        pointer: usize,
        axis: u32,
        value120: i32,
    },
    PointerFrame {
        pointer: usize,
    },
    RelativeMotion {
        relative: usize,
        utime_hi: u32,
        utime_lo: u32,
        dx_unaccel: i32,
        dy_unaccel: i32,
    },
    TextInput {
        text_input: usize,
        event: text_input::Event,
    },
    DmabufMainDevice {
        feedback: usize,
        device: Option<u64>,
    },
    DmabufDone {
        feedback: usize,
    },
    KeyboardKeymap {
        keyboard: usize,
        format: u32,
        fd: i32,
        size: u32,
    },
    KeyboardEnter {
        keyboard: usize,
        serial: u32,
        surface: usize,
    },
    KeyboardLeave {
        keyboard: usize,
        serial: u32,
        surface: usize,
    },
    KeyboardKey {
        keyboard: usize,
        serial: u32,
        time: u32,
        key: u32,
        state: u32,
    },
    KeyboardModifiers {
        keyboard: usize,
        serial: u32,
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
    KeyboardRepeatInfo {
        keyboard: usize,
        rate: i32,
        delay: i32,
    },
    /// A `wl_data_offer` has been created. The dispatcher has already attached
    /// itself to it; see [`Sink::watch`].
    DataOffer {
        device: usize,
        offer: usize,
    },
    /// One `wl_data_offer.offer` — a mime type the peer can produce.
    OfferMime {
        offer: usize,
        mime: String,
    },
    /// The clipboard changed. `offer` is zero when it was cleared.
    Selection {
        device: usize,
        offer: usize,
    },
    DragEnter {
        device: usize,
        serial: u32,
        surface: usize,
        x: i32,
        y: i32,
        offer: usize,
    },
    DragLeave {
        device: usize,
    },
    DragMotion {
        device: usize,
        time: u32,
        x: i32,
        y: i32,
    },
    DragDrop {
        device: usize,
    },
    /// A peer wants the bytes behind a format we published.
    ///
    /// **Carries an owned file descriptor.** Every path out of
    /// [`WaylandShell::process_data`] either adopts it or closes it; a leak
    /// here is one descriptor per paste, in a process that may run for days.
    SourceSend {
        source: usize,
        mime: String,
        fd: i32,
    },
    /// Another client took the selection, so our source is dead.
    SourceCancelled {
        source: usize,
    },
    /// The compositor's answer to an activation token's `commit`, which
    /// [`activation`] takes out of the queue itself.
    ActivationDone {
        token: usize,
        value: String,
    },
}

/// Everything the C dispatcher touches.
///
/// Reached **only** through a raw pointer, never through a Rust reference held
/// by [`WaylandShell`]. That is deliberate: the dispatcher runs synchronously
/// inside `wl_display_dispatch_pending`, so if the shell held a live `&mut` to
/// this allocation at the same time the two would alias. Keeping the raw
/// pointer as the sole root means the shell's `&mut Sink` and the dispatcher's
/// exist at strictly disjoint times.
#[derive(Debug)]
struct Sink {
    /// libwayland, so that [`watch`](Self::watch) can be called from inside the
    /// dispatcher — see that method for the event that forces it.
    lib: &'static Lib,
    /// This allocation's own address, as it came out of `Box::into_raw`.
    ///
    /// The pointer every `wl_proxy_add_dispatcher` is given, and the reason it
    /// is a stored field rather than a `ptr::from_mut(self)` at the call site:
    /// `self` there is a transient reborrow — of `Conn::sink()`'s `&mut *self.sink`,
    /// or of the dispatcher's own `&mut *user_data` — and every *later*
    /// `Conn::sink()` re-derives from the raw root, which invalidates that
    /// reborrow and everything descended from it. libwayland would then be
    /// holding pointers whose provenance is dead, and the dispatcher's
    /// `&mut *user_data` would be undefined behaviour from the second `watch`
    /// onward. Handing over the root itself is what makes each dispatcher entry
    /// a fresh, valid derivation.
    root: *mut Sink,
    /// Proxies we have attached the dispatcher to, and what they are.
    objects: Vec<(usize, ObjectKind)>,
    /// Decoded events awaiting the pump.
    events: Vec<RawEvent>,
}

impl Sink {
    /// Allocates a sink and records its own address.
    ///
    /// Returns the raw pointer rather than the value because [`root`](Self::root)
    /// can only be filled in once the allocation has an address — which is the
    /// whole point of the field.
    fn boxed(lib: &'static Lib) -> *mut Sink {
        let raw = Box::into_raw(Box::new(Self {
            lib,
            root: ptr::null_mut(),
            objects: Vec::new(),
            events: Vec::new(),
        }));
        // SAFETY: `raw` was just returned by `Box::into_raw`, so it is live,
        // aligned and uniquely owned; nothing else refers to the allocation
        // yet.
        unsafe { (*raw).root = raw };
        raw
    }

    fn kind_of(&self, proxy: usize) -> Option<ObjectKind> {
        self.objects
            .iter()
            .find(|(candidate, _)| *candidate == proxy)
            .map(|(_, kind)| *kind)
    }

    fn forget(&mut self, proxy: usize) {
        self.objects.retain(|(candidate, _)| *candidate != proxy);
    }

    /// Starts routing `proxy`'s events, recording what it is.
    ///
    /// # Why this is on the sink rather than only on [`Conn`]
    ///
    /// Almost every object this backend owns is created by a request *it*
    /// sends, so the dispatcher can be attached from ordinary code with the
    /// connection in hand. `wl_data_offer` is the exception: the **compositor**
    /// creates it, with `wl_data_device.data_offer`, and then immediately sends
    /// the `wl_data_offer.offer` events listing its mime types — all inside the
    /// same `wl_display_dispatch_pending`. An offer whose dispatcher were
    /// attached afterwards, from `process_raw`, would have missed every one of
    /// them, and a clipboard offer with no mime types is a clipboard that is
    /// always empty.
    ///
    /// So the dispatcher attaches to the new object from inside itself, which
    /// is ordinary libwayland usage — `wl_proxy_add_dispatcher` is not
    /// reentrant into the client — and the reason the sink holds [`Lib`] at
    /// all.
    fn watch(&mut self, proxy: *mut WlProxy, kind: ObjectKind) {
        if proxy.is_null() {
            return;
        }
        self.objects.push((proxy as usize, kind));
        // SAFETY: `proxy` is live on this connection and has no dispatcher yet;
        // `dispatch` matches libwayland's `wl_dispatcher_func_t`; and the
        // `*mut Sink` handed over is `self.root` — the pointer `Box::into_raw`
        // produced, *not* a reborrow of the `&mut self` this method holds, so it
        // stays valid across every later `Conn::sink()`. The allocation outlives
        // every proxy, because `WaylandShell::drop` destroys them all before
        // freeing it.
        unsafe {
            (self.lib.proxy_add_dispatcher)(proxy, dispatch, self.root.cast(), ptr::null_mut());
        }
    }
}

/// libwayland's generic event dispatcher, for every object this backend owns.
///
/// One function rather than a listener struct per interface: `wl_proxy_add_dispatcher`
/// hands over the opcode and the raw argument array, so the *only* per-interface
/// code is the generated decoder. A listener struct would instead need one
/// `extern "C" fn` per event with a hand-written C signature — dozens of
/// hand-transcribed ABIs, each silently wrong if it drifts from the XML, which
/// is exactly what the generator exists to avoid.
unsafe extern "C" fn dispatch(
    user_data: *const c_void,
    target: *mut c_void,
    opcode: u32,
    message: *const WlMessage,
    args: *mut WlArgument,
) -> c_int {
    // SAFETY: `user_data` is `Sink::root` — the pointer `Box::into_raw`
    // produced in `Sink::boxed`, which every `watch` hands over verbatim and
    // which stays live until `WaylandShell::drop`. Deriving a `&mut` from the
    // allocation's root here is what keeps it valid across the shell's own
    // `Conn::sink()` reborrows. No Rust reference to the allocation is alive at
    // this point: each one the shell takes ends with the statement that takes
    // it, none of which dispatches. So whoever makes the libwayland call that
    // reaches this function, the shell or the `wayland-e2e` scaffolding (even
    // from inside `pump`'s callback), there is no other.
    let sink = unsafe { &mut *user_data.cast::<Sink>().cast_mut() };
    let proxy = target as usize;
    let Some(kind) = sink.kind_of(proxy) else {
        // An event for an object we already destroyed. libwayland can deliver
        // one that was in flight when the destructor was sent; dropping it is
        // the documented behaviour.
        return 0;
    };
    // SAFETY (all decoders): `kind` records which interface this proxy was
    // created as, so `args` is that interface's argument array for `opcode` —
    // which is exactly the dispatcher contract. The slice exists only inside
    // this closure, and `with_dispatcher_args` lets nothing borrowed from it
    // out, so every `&CStr`/`&[u8]` field is copied into `sink` before the
    // closure storage it points into is freed.
    let decode = |args: &[WlArgument]| match kind {
        ObjectKind::Ignored => {}
        ObjectKind::Registry => {
            if let Some(event) = unsafe { wl_registry::decode_event(opcode, args) } {
                sink.events.push(match event {
                    wl_registry::Event::Global {
                        name,
                        interface,
                        version,
                    } => RawEvent::Global {
                        name,
                        interface: interface.to_string_lossy().into_owned(),
                        version,
                    },
                    wl_registry::Event::GlobalRemove { name } => RawEvent::GlobalRemove { name },
                });
            }
        }
        ObjectKind::WmBase => {
            // SAFETY: see the note above the `match`.
            if let Some(xdg_wm_base::Event::Ping { serial }) =
                unsafe { xdg_wm_base::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::Ping { serial });
            }
        }
        ObjectKind::Output => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_output::decode_event(opcode, args) } {
                let raw = match event {
                    wl_output::Event::Geometry { x, y, .. } => Some(RawEvent::OutputGeometry {
                        output: proxy,
                        x,
                        y,
                    }),
                    wl_output::Event::Mode {
                        flags,
                        width,
                        height,
                        refresh,
                    } => Some(RawEvent::OutputMode {
                        output: proxy,
                        flags,
                        width,
                        height,
                        refresh,
                    }),
                    wl_output::Event::Scale { factor } => Some(RawEvent::OutputScale {
                        output: proxy,
                        factor,
                    }),
                    wl_output::Event::Name { name } => Some(RawEvent::OutputName {
                        output: proxy,
                        name: name.to_string_lossy().into_owned(),
                    }),
                    wl_output::Event::Done => Some(RawEvent::OutputDone { output: proxy }),
                    wl_output::Event::Description { .. } => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::XdgOutput => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { zxdg_output_v1::decode_event(opcode, args) } {
                let raw = match event {
                    zxdg_output_v1::Event::LogicalPosition { x, y } => {
                        Some(RawEvent::XdgOutputPosition {
                            xdg_output: proxy,
                            x,
                            y,
                        })
                    }
                    zxdg_output_v1::Event::LogicalSize { width, height } => {
                        Some(RawEvent::XdgOutputSize {
                            xdg_output: proxy,
                            width,
                            height,
                        })
                    }
                    // Deprecated from version 2 in favour of `wl_output.name`,
                    // but a compositor whose `wl_output` stops short of
                    // version 4 still reports the connector only here.
                    zxdg_output_v1::Event::Name { name } => Some(RawEvent::XdgOutputName {
                        xdg_output: proxy,
                        name: name.to_string_lossy().into_owned(),
                    }),
                    // `done` is deprecated from version 3: `wl_output.done` is
                    // the atomic signal, and this backend settles on that one
                    // for every version so the two paths cannot disagree.
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::Surface => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_surface::decode_event(opcode, args) } {
                let raw = match event {
                    wl_surface::Event::Enter { output } => Some(RawEvent::SurfaceEnter {
                        surface: proxy,
                        output: output as usize,
                    }),
                    wl_surface::Event::Leave { output } => Some(RawEvent::SurfaceLeave {
                        surface: proxy,
                        output: output as usize,
                    }),
                    // `preferred_buffer_scale`/`preferred_buffer_transform` are
                    // version 6; this backend binds 4 and never sees them.
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::DmabufFeedback => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { zwp_linux_dmabuf_feedback_v1::decode_event(opcode, args) }
            {
                sink.events.extend(dmabuf::decode_event(proxy, event));
            }
        }
        ObjectKind::FrameCallback => {
            // SAFETY: see the note above the `match`.
            if let Some(wl_callback::Event::Done { .. }) =
                unsafe { wl_callback::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::FrameDone { callback: proxy });
            }
        }
        ObjectKind::XdgSurface => {
            // SAFETY: see the note above the `match`.
            if let Some(xdg_surface::Event::Configure { serial }) =
                unsafe { xdg_surface::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::XdgSurfaceConfigure {
                    xdg_surface: proxy,
                    serial,
                });
            }
        }
        ObjectKind::XdgToplevel => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { xdg_toplevel::decode_event(opcode, args) } {
                let raw = match event {
                    xdg_toplevel::Event::Configure {
                        width,
                        height,
                        states,
                    } => Some(RawEvent::ToplevelConfigure {
                        toplevel: proxy,
                        width,
                        height,
                        states: decode_state_array(states),
                    }),
                    xdg_toplevel::Event::Close => Some(RawEvent::ToplevelClose { toplevel: proxy }),
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::XdgPopup => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { xdg_popup::decode_event(opcode, args) } {
                let raw = match event {
                    xdg_popup::Event::Configure { width, height, .. } => {
                        Some(RawEvent::PopupConfigure {
                            popup: proxy,
                            width,
                            height,
                        })
                    }
                    xdg_popup::Event::PopupDone => Some(RawEvent::PopupDone { popup: proxy }),
                    // `repositioned` answers `xdg_popup.reposition` with the
                    // token it was sent; the configure that follows it is what
                    // carries the new geometry, so nothing waits on this.
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::LayerSurface => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { zwlr_layer_surface_v1::decode_event(opcode, args) } {
                sink.events.push(match event {
                    zwlr_layer_surface_v1::Event::Configure {
                        serial,
                        width,
                        height,
                    } => RawEvent::LayerConfigure {
                        layer_surface: proxy,
                        serial,
                        width,
                        height,
                    },
                    zwlr_layer_surface_v1::Event::Closed => RawEvent::LayerClosed {
                        layer_surface: proxy,
                    },
                });
            }
        }
        ObjectKind::Decoration => {
            // SAFETY: see the note above the `match`.
            if let Some(zxdg_toplevel_decoration_v1::Event::Configure { mode }) =
                unsafe { zxdg_toplevel_decoration_v1::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::DecorationConfigure {
                    decoration: proxy,
                    mode,
                });
            }
        }
        ObjectKind::FractionalScale => {
            // SAFETY: see the note above the `match`.
            if let Some(wp_fractional_scale_v1::Event::PreferredScale { scale }) =
                unsafe { wp_fractional_scale_v1::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::PreferredScale {
                    object: proxy,
                    scale,
                });
            }
        }
        ObjectKind::Seat => {
            // SAFETY: see the note above the `match`.
            if let Some(wl_seat::Event::Capabilities { capabilities }) =
                unsafe { wl_seat::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::SeatCapabilities {
                    seat: proxy,
                    capabilities,
                });
            }
        }
        ObjectKind::Pointer => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_pointer::decode_event(opcode, args) } {
                sink.events.extend(decode_pointer(proxy, event));
            }
        }
        ObjectKind::Keyboard => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_keyboard::decode_event(opcode, args) } {
                #[cfg(feature = "wayland-e2e")]
                if matches!(
                    event,
                    wl_keyboard::Event::Key {
                        state: wl_keyboard::key_state::RELEASED,
                        ..
                    }
                ) {
                    e2e::record_key_release();
                }
                sink.events.extend(decode_keyboard(proxy, event));
            }
        }
        ObjectKind::DataDevice => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_data_device::decode_event(opcode, args) } {
                // `data_offer` introduces an object the compositor created for
                // us, and its mime types follow immediately — so the dispatcher
                // has to be attached here rather than after the drain. See
                // `Sink::watch`.
                if let wl_data_device::Event::DataOffer { id } = event {
                    sink.watch(id, ObjectKind::DataOffer);
                }
                sink.events.extend(decode_data_device(proxy, event));
            }
        }
        ObjectKind::DataOffer => {
            // SAFETY: see the note above the `match`.
            if let Some(wl_data_offer::Event::Offer { mime_type }) =
                unsafe { wl_data_offer::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::OfferMime {
                    offer: proxy,
                    mime: mime_type.to_string_lossy().into_owned(),
                });
            }
            // `source_actions` and `action` report which drag action the
            // compositor settled on. This backend asks for `copy` and nothing
            // else, so there is no negotiation to observe.
        }
        ObjectKind::DataSource => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { wl_data_source::decode_event(opcode, args) } {
                let raw = match event {
                    wl_data_source::Event::Send { mime_type, fd } => Some(RawEvent::SourceSend {
                        source: proxy,
                        mime: mime_type.to_string_lossy().into_owned(),
                        fd,
                    }),
                    wl_data_source::Event::Cancelled => {
                        Some(RawEvent::SourceCancelled { source: proxy })
                    }
                    // `target`, `dnd_drop_performed`, `dnd_finished` and
                    // `action` are all drag-*source* events, and this backend
                    // starts no drags outside its own test scaffolding.
                    _ => None,
                };
                sink.events.extend(raw);
            }
        }
        ObjectKind::ActivationToken => {
            // SAFETY: see the note above the `match`.
            if let Some(xdg_activation_token_v1::Event::Done { token }) =
                unsafe { xdg_activation_token_v1::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::ActivationDone {
                    token: proxy,
                    value: token.to_string_lossy().into_owned(),
                });
            }
        }
        ObjectKind::RelativePointer => {
            // SAFETY: see the note above the `match`.
            if let Some(zwp_relative_pointer_v1::Event::RelativeMotion {
                utime_hi,
                utime_lo,
                dx_unaccel,
                dy_unaccel,
                ..
            }) = unsafe { zwp_relative_pointer_v1::decode_event(opcode, args) }
            {
                sink.events.push(RawEvent::RelativeMotion {
                    relative: proxy,
                    utime_hi,
                    utime_lo,
                    dx_unaccel,
                    dy_unaccel,
                });
            }
        }
        ObjectKind::TextInput => {
            // SAFETY: see the note above the `match`.
            if let Some(event) = unsafe { text_input::decode(opcode, args) } {
                sink.events.push(RawEvent::TextInput {
                    text_input: proxy,
                    event,
                });
            }
        }
    };
    // SAFETY: `message` and `args` are the descriptor and closure argument
    // array libwayland handed this dispatcher, unchanged while it runs.
    unsafe { ffi::with_dispatcher_args(message, args, decode) };
    0
}

/// Splits `wl_pointer`'s ten events out of the dispatcher, purely so
/// [`dispatch`] stays readable.
fn decode_pointer(proxy: usize, event: wl_pointer::Event) -> Option<RawEvent> {
    Some(match event {
        wl_pointer::Event::Enter {
            serial,
            surface,
            surface_x,
            surface_y,
        } => RawEvent::PointerEnter {
            pointer: proxy,
            serial,
            surface: surface as usize,
            x: surface_x,
            y: surface_y,
        },
        wl_pointer::Event::Leave { serial, surface } => RawEvent::PointerLeave {
            pointer: proxy,
            serial,
            surface: surface as usize,
        },
        wl_pointer::Event::Motion {
            time,
            surface_x,
            surface_y,
        } => RawEvent::PointerMotion {
            pointer: proxy,
            time,
            x: surface_x,
            y: surface_y,
        },
        wl_pointer::Event::Button {
            serial,
            time,
            button,
            state,
        } => RawEvent::PointerButton {
            pointer: proxy,
            serial,
            time,
            button,
            state,
        },
        wl_pointer::Event::Axis { time, axis, value } => RawEvent::PointerAxis {
            pointer: proxy,
            time,
            axis,
            value,
        },
        wl_pointer::Event::AxisSource { axis_source } => RawEvent::PointerAxisSource {
            pointer: proxy,
            source: axis_source,
        },
        wl_pointer::Event::AxisDiscrete { axis, discrete } => RawEvent::PointerAxisDiscrete {
            pointer: proxy,
            axis,
            discrete,
        },
        wl_pointer::Event::AxisValue120 { axis, value120 } => RawEvent::PointerAxisValue120 {
            pointer: proxy,
            axis,
            value120,
        },
        wl_pointer::Event::Frame => RawEvent::PointerFrame { pointer: proxy },
        // `axis_stop` says a kinetic scroll ended, which produces no delta and
        // nothing this seam reports; `axis_relative_direction` is version 9,
        // which this backend does not bind.
        _ => return None,
    })
}

/// Splits `wl_keyboard`'s six events out of the dispatcher; see
/// [`decode_pointer`].
fn decode_keyboard(proxy: usize, event: wl_keyboard::Event<'_>) -> Option<RawEvent> {
    Some(match event {
        wl_keyboard::Event::Keymap { format, fd, size } => RawEvent::KeyboardKeymap {
            keyboard: proxy,
            format,
            fd,
            size,
        },
        // The `keys` array lists what was already held when focus arrived. It
        // is deliberately dropped: those presses happened before this window
        // had focus, and synthesizing edges for them would make the action
        // layer fire a jump for a key the player was holding in another
        // application. `ShellEvent::Focus` already tells a consumer to treat
        // focus as a clean slate.
        wl_keyboard::Event::Enter {
            serial, surface, ..
        } => RawEvent::KeyboardEnter {
            keyboard: proxy,
            serial,
            surface: surface as usize,
        },
        wl_keyboard::Event::Leave { serial, surface } => RawEvent::KeyboardLeave {
            keyboard: proxy,
            serial,
            surface: surface as usize,
        },
        wl_keyboard::Event::Key {
            serial,
            time,
            key,
            state,
        } => RawEvent::KeyboardKey {
            keyboard: proxy,
            serial,
            time,
            key,
            state,
        },
        wl_keyboard::Event::Modifiers {
            serial,
            mods_depressed,
            mods_latched,
            mods_locked,
            group,
        } => RawEvent::KeyboardModifiers {
            keyboard: proxy,
            serial,
            depressed: mods_depressed,
            latched: mods_latched,
            locked: mods_locked,
            group,
        },
        wl_keyboard::Event::RepeatInfo { rate, delay } => RawEvent::KeyboardRepeatInfo {
            keyboard: proxy,
            rate,
            delay,
        },
    })
}

/// Splits `wl_data_device`'s six events out of the dispatcher; see
/// [`decode_pointer`].
///
/// The proxy arguments are flattened to addresses here, exactly as the pointer
/// and keyboard decoders flatten surfaces: the raw pointer must not outlive the
/// dispatcher, and an address is all `process_data` needs to find the object
/// again.
fn decode_data_device(proxy: usize, event: wl_data_device::Event) -> Option<RawEvent> {
    Some(match event {
        wl_data_device::Event::DataOffer { id } => RawEvent::DataOffer {
            device: proxy,
            offer: id as usize,
        },
        wl_data_device::Event::Selection { id } => RawEvent::Selection {
            device: proxy,
            offer: id as usize,
        },
        wl_data_device::Event::Enter {
            serial,
            surface,
            x,
            y,
            id,
        } => RawEvent::DragEnter {
            device: proxy,
            serial,
            surface: surface as usize,
            x,
            y,
            offer: id as usize,
        },
        wl_data_device::Event::Leave => RawEvent::DragLeave { device: proxy },
        wl_data_device::Event::Motion { time, x, y } => RawEvent::DragMotion {
            device: proxy,
            time,
            x,
            y,
        },
        wl_data_device::Event::Drop => RawEvent::DragDrop { device: proxy },
    })
}

/// `xdg_toplevel.configure`'s states array is a `wl_array` of native-endian
/// `uint32_t`.
fn decode_state_array(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

// ---------------------------------------------------------------------------
// Connection
// ---------------------------------------------------------------------------

/// The connection and the globals bound on it.
struct Conn {
    lib: &'static Lib,
    /// The connection. Declared before nothing it outlives: `Drop` destroys
    /// every proxy and frees [`sink`](Self::sink) before the fields drop, and
    /// dropping this closes the display.
    display: Display,
    registry: *mut WlProxy,
    compositor: *mut WlProxy,
    wm_base: *mut WlProxy,
    xdg_output_manager: *mut WlProxy,
    decoration_manager: *mut WlProxy,
    fractional_scale_manager: *mut WlProxy,
    viewporter: *mut WlProxy,
    relative_pointer_manager: *mut WlProxy,
    pointer_constraints: *mut WlProxy,
    data_device_manager: *mut WlProxy,
    layer_shell: *mut WlProxy,
    text_input_manager: *mut WlProxy,
    cursor_shape_manager: *mut WlProxy,
    activation: *mut WlProxy,
    dmabuf: *mut WlProxy,
    /// Owned by the connection, reached only as a raw pointer; see [`Sink`].
    sink: *mut Sink,
}

/// A global this backend binds exactly **one** of.
///
/// [`Conn`]'s fields are bare pointers with no memory of where they came from,
/// and `wl_registry.global_remove` names only a registry id — so a shell that
/// wants to let go of a withdrawn global has to have written the two down
/// together. That is what [`WaylandShell::singletons`] holds and this names.
///
/// `wl_output` and `wl_seat` are not here: a compositor advertises many of
/// each, so they are kept in [`Output`] and [`Seat`] with their own `global`
/// fields, and removed one instance at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Singleton {
    Compositor,
    WmBase,
    Viewporter,
    FractionalScaleManager,
    XdgOutputManager,
    DecorationManager,
    RelativePointerManager,
    PointerConstraints,
    DataDeviceManager,
    LayerShell,
    TextInputManager,
    CursorShapeManager,
    Activation,
    Dmabuf,
}

impl Singleton {
    /// The [`Conn`] field this global is kept in.
    fn slot(self, conn: &mut Conn) -> &mut *mut WlProxy {
        match self {
            Self::Compositor => &mut conn.compositor,
            Self::WmBase => &mut conn.wm_base,
            Self::Viewporter => &mut conn.viewporter,
            Self::FractionalScaleManager => &mut conn.fractional_scale_manager,
            Self::XdgOutputManager => &mut conn.xdg_output_manager,
            Self::DecorationManager => &mut conn.decoration_manager,
            Self::RelativePointerManager => &mut conn.relative_pointer_manager,
            Self::PointerConstraints => &mut conn.pointer_constraints,
            Self::DataDeviceManager => &mut conn.data_device_manager,
            Self::LayerShell => &mut conn.layer_shell,
            Self::TextInputManager => &mut conn.text_input_manager,
            Self::CursorShapeManager => &mut conn.cursor_shape_manager,
            Self::Activation => &mut conn.activation,
            Self::Dmabuf => &mut conn.dmabuf,
        }
    }

    /// The interface's own name, taken from the generated descriptor rather
    /// than spelled again here.
    fn interface(self) -> &'static CStr {
        match self {
            Self::Compositor => wl_compositor::NAME,
            Self::WmBase => xdg_wm_base::NAME,
            Self::Viewporter => wp_viewporter::NAME,
            Self::FractionalScaleManager => wp_fractional_scale_manager_v1::NAME,
            Self::XdgOutputManager => zxdg_output_manager_v1::NAME,
            Self::DecorationManager => zxdg_decoration_manager_v1::NAME,
            Self::RelativePointerManager => zwp_relative_pointer_manager_v1::NAME,
            Self::PointerConstraints => zwp_pointer_constraints_v1::NAME,
            Self::DataDeviceManager => wl_data_device_manager::NAME,
            Self::LayerShell => zwlr_layer_shell_v1::NAME,
            Self::TextInputManager => zwp_text_input_manager_v3::NAME,
            Self::CursorShapeManager => wp_cursor_shape_manager_v1::NAME,
            Self::Activation => xdg_activation_v1::NAME,
            Self::Dmabuf => zwp_linux_dmabuf_v1::NAME,
        }
    }
}

impl Conn {
    /// The event queue, as a mutable reference.
    ///
    /// Takes `&mut self` even though the pointer would allow `&self`: the
    /// dispatcher's `&mut Sink` and this one must never overlap, and requiring
    /// a unique borrow of the connection to get one is the cheapest way to make
    /// that visible at every call site.
    fn sink(&mut self) -> &mut Sink {
        // SAFETY: `self.sink` came from `Box::into_raw` and is live for the
        // connection's lifetime. The dispatcher is the only other holder of a
        // reference to it, and it runs only inside a libwayland call that
        // dispatches the default queue: `Conn::drain`'s, or a round trip by
        // the `wayland-e2e` scaffolding. No such call is made while the
        // reference returned here is alive, since each use of it ends with the
        // statement that takes it.
        unsafe { &mut *self.sink }
    }

    /// Attaches the dispatcher to `proxy` and records what it is.
    fn watch(&mut self, proxy: *mut WlProxy, kind: ObjectKind) {
        self.sink().watch(proxy, kind);
    }

    /// Destroys a proxy client-side and stops routing its events.
    ///
    /// For an object whose interface has **no** destructor request. Anything
    /// with one must go through [`release`](Self::release) instead, or the
    /// compositor never learns the object is gone — which for a
    /// `zwp_locked_pointer_v1` means the pointer stays locked forever.
    fn destroy(&mut self, proxy: *mut WlProxy) {
        if proxy.is_null() {
            return;
        }
        self.sink().forget(proxy as usize);
        // SAFETY: `proxy` is live on this connection and is not used again —
        // every caller clears its own copy of the pointer.
        unsafe { (self.lib.proxy_destroy)(proxy) };
    }

    /// Sends a protocol destructor and stops routing the proxy's events.
    ///
    /// The generated destructor wrappers marshal with `WL_MARSHAL_FLAG_DESTROY`,
    /// which both tells the compositor and frees the proxy, so this must not be
    /// followed by a [`destroy`](Self::destroy).
    ///
    /// # Safety
    ///
    /// `destructor` must be the generated destructor request of `proxy`'s own
    /// interface, and `proxy` must be live on this connection.
    unsafe fn release(&mut self, proxy: *mut WlProxy, destructor: unsafe fn(*mut WlProxy)) {
        if proxy.is_null() {
            return;
        }
        self.sink().forget(proxy as usize);
        // SAFETY: the caller guarantees `destructor` belongs to this proxy's
        // interface and that the proxy is live.
        unsafe { destructor(proxy) };
    }

    /// [`release`](Self::release), but only if the proxy was bound at a
    /// version that has the destructor.
    ///
    /// `wl_pointer.release` and `wl_keyboard.release` arrived in `wl_seat`
    /// version 3. Sending a request a proxy's bound version does not have is a
    /// protocol error that disconnects the client — so on a hypothetical
    /// version-1 or -2 seat the proxy is dropped client-side instead. The
    /// server keeps its object until the seat goes, which is the same outcome
    /// those versions offered in the first place.
    ///
    /// # Safety
    ///
    /// As [`release`](Self::release).
    unsafe fn release_since(
        &mut self,
        proxy: *mut WlProxy,
        since: u32,
        destructor: unsafe fn(*mut WlProxy),
    ) {
        if proxy.is_null() {
            return;
        }
        // SAFETY: the caller guarantees the proxy is live.
        if unsafe { ffi::proxy_version(proxy) } >= since {
            // SAFETY: the caller guarantees `destructor` is this interface's.
            unsafe { self.release(proxy, destructor) };
        } else {
            self.destroy(proxy);
        }
    }

    fn display_proxy(&self) -> *mut WlProxy {
        self.display.as_proxy()
    }

    /// Sends everything queued.
    ///
    /// Best effort: a socket too full to take it all keeps the rest for the
    /// next flush, and a connection that has failed says so on the next
    /// [`drain`](Self::drain), which is where the shell can report it.
    fn flush(&self) {
        if let Err(error) = self.display.flush() {
            crcbl_core::log::trace!("wayland: flush left requests queued: {error}");
        }
    }

    /// A blocking round trip: send everything, then wait for the server to
    /// answer a `wl_display.sync`.
    ///
    /// Used during [`WaylandShell::open`], where blocking is correct — there
    /// is no frame loop yet, and the alternative is a shell that reports no
    /// monitors for the first few frames — and by
    /// [`activation_token`](WaylandShell::activation_token), whose answer
    /// comes only as an event.
    fn roundtrip(&self) -> Result<(), ShellError> {
        self.display.roundtrip().map(drop).map_err(disconnected)
    }

    /// Non-blocking read + dispatch. See [`WaylandShell::pump`].
    ///
    /// `aux` are clipboard-transfer pipes: they never drive the protocol, and
    /// they are in the wait so that a blocked editor wakes when a paste's bytes
    /// arrive rather than sleeping on them.
    ///
    /// libwayland's documented non-blocking read sequence, written out rather
    /// than replaced by `wl_display_dispatch`, which blocks.
    fn drain(&self, timeout_ms: c_int, aux: &[c_int]) -> Result<(), ShellError> {
        let display = &self.display;
        let mut dispatched = display.dispatch_pending().map_err(disconnected)?;
        // `prepare_read` fails while this thread still has queued events;
        // dispatch them and try again. Bounded by the queue, not by time.
        let read = loop {
            if let Some(read) = display.prepare_read() {
                break read;
            }
            dispatched += display.dispatch_pending().map_err(disconnected)?;
        };
        // **Events already in hand end the wait.** Another reader of this
        // display — Mesa's Vulkan WSI, during a present — moves our events off
        // the socket into the queue without dispatching them, so they are only
        // dispatched here, and the socket they came from is quiet. Sleeping on
        // it held a pointer press until the next unrelated event, up to a whole
        // timeout late.
        let timeout_ms = if dispatched > 0 { 0 } else { timeout_ms };
        if display.flush().is_err() && timeout_ms != 0 {
            // A full socket with nothing to read would otherwise block for the
            // whole timeout waiting for a peer that is waiting for us. Dropping
            // the guard cancels the read.
            return Ok(());
        }
        if ffi::poll_readable_with(display.as_raw_fd(), aux, timeout_ms) {
            read.read().map_err(disconnected)?;
        } else {
            drop(read);
        }
        display.dispatch_pending().map_err(disconnected)?;
        Ok(())
    }
}

/// The shell's error for a connection libwayland has marked dead.
fn disconnected(error: Disconnected) -> ShellError {
    ShellError::Disconnected {
        backend: ShellBackend::Wayland,
        detail: error.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Monitors
// ---------------------------------------------------------------------------

/// A `wl_output` and what it has told us so far.
#[derive(Debug)]
struct Output {
    proxy: usize,
    /// The matching `zxdg_output_v1`, or null before the manager was bound.
    xdg: *mut WlProxy,
    /// `wl_registry.global`'s name, for the matching `global_remove`.
    global: u32,
    id: MonitorId,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    refresh_millihertz: u32,
    scale: i32,
    /// `zxdg_output_v1.logical_position`, in the compositor's logical space.
    logical_x: i32,
    logical_y: i32,
    /// `zxdg_output_v1.logical_size`; zero until it arrives.
    logical_width: i32,
    logical_height: i32,
    /// `wl_output.name` once it arrives, else a `wl-output-N` placeholder.
    name: String,
    /// `wl_output.name` itself, which [`name`](Self::name) cannot tell apart
    /// from its placeholder: `None` until the event arrives, and forever on a
    /// compositor older than `wl_output` version 4.
    connector: Option<String>,
    /// Whether a `wl_output.done` has been seen, i.e. whether the fields above
    /// are a consistent snapshot rather than a half-applied update.
    settled: bool,
}

impl Output {
    /// The output's true scale, which is not necessarily `wl_output.scale`.
    ///
    /// `wl_output.scale` is an **integer**, so a compositor running an output
    /// at 150 % reports `2` — it is defined as the buffer scale a client should
    /// use, not as the desktop's scale. `xdg_output`'s logical size is the same
    /// output measured in the desktop's own units, so the ratio between the
    /// mode and it is the real number. This is how a monitor at 1.5 stops
    /// claiming to be at 2.
    fn scale_factor(&self) -> f64 {
        if self.logical_width > 0 && self.width > 0 {
            f64::from(self.width) / f64::from(self.logical_width)
        } else {
            f64::from(self.scale.max(1))
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "a desktop coordinate that overflows i32 after scaling would \
                  need a monitor layout billions of pixels wide; the clamp \
                  keeps it defined regardless"
    )]
    fn info(&self, is_primary: bool) -> MonitorInfo {
        let width = self.width.max(0).unsigned_abs();
        let height = self.height.max(0).unsigned_abs();
        let scale = self.scale_factor();
        // Position from `xdg_output`, scaled back into this output's device
        // pixels so that it and the size below are in one unit.
        //
        // The honest caveat, which nothing may paper over: on a desktop whose
        // outputs have *different* scales there is no single device-pixel
        // coordinate space, and these rectangles will not tile. The compositor's
        // logical space is the only globally coherent one, and `PhysicalRect`
        // cannot express it. `ShellCaps::WINDOW_POSITION` stays clear, so
        // nothing is entitled to treat this as a desktop layout — it is good
        // enough to name a monitor and to tell a settings screen which one is
        // on the left.
        let (x, y) = if self.logical_width > 0 {
            let to_pixels = |value: i32| (f64::from(value) * scale).round();
            (
                to_pixels(self.logical_x).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
                to_pixels(self.logical_y).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
            )
        } else {
            // No `xdg_output`: `wl_output.geometry`'s position is logical while
            // the size is physical, so they only agree at scale 1. Kept as the
            // fallback because it is what the protocol guarantees.
            (self.x, self.y)
        };
        MonitorInfo {
            id: self.id,
            name: self.name.clone(),
            connector: self.connector.clone(),
            bounds: PhysicalRect::new(x, y, width, height),
            // Wayland has no work-area protocol at all. `MonitorInfo` documents
            // that a backend which cannot find out reports the full area.
            work_area: PhysicalRect::new(x, y, width, height),
            scale_factor: scale,
            refresh_millihertz: self.refresh_millihertz,
            is_primary,
        }
    }
}

// ---------------------------------------------------------------------------
// Seats
// ---------------------------------------------------------------------------

/// One `wl_seat` and the devices it currently has.
///
/// # One [`DeviceId`] per seat, not per physical device
///
/// The input design wants per-device ids so that local multiplayer can
/// assign devices to players later. On Wayland the *seat* is that unit and
/// there is no finer one: libinput merges every physical keyboard on a seat
/// into one `wl_keyboard` and every mouse into one `wl_pointer`, and the
/// protocol exposes no device list at all. Reporting a made-up id per physical
/// device would be a fiction; reporting the seat is the true grouping, and a
/// multi-seat session — which is exactly how Linux does local multiplayer —
/// produces exactly the distinct ids that layer needs.
struct Seat {
    proxy: *mut WlProxy,
    global: u32,
    device: DeviceId,
    capabilities: u32,
    pointer: *mut WlProxy,
    keyboard: *mut WlProxy,
    relative_pointer: *mut WlProxy,
    /// This pointer's `wp_cursor_shape_device_v1`, once the manager global
    /// exists; see [`cursor_shape`].
    cursor_shape: *mut WlProxy,
    /// This seat's `wl_data_device`, once the manager global exists.
    ///
    /// One per seat, not one per shell: the clipboard *is* a seat's, and a
    /// multi-seat session has as many independent clipboards as it has seats.
    data: Option<data::Device>,
    /// The serial of the last `wl_pointer.enter`, which `set_cursor` and
    /// `set_shape` both have to quote.
    enter_serial: u32,
    /// The serial of the most recent input event of **any** kind on this seat.
    ///
    /// `wl_data_device.set_selection` takes "the serial of the event that
    /// triggered this request", and a compositor is entitled to check it —
    /// wlroots compares it against the serial of the selection currently in
    /// effect and drops a request that looks older, so a backend that passed
    /// zero would have its clipboard writes silently ignored. Tracking every
    /// serial the seat delivers is what makes "the user pressed Ctrl+C, so this
    /// copy is current" expressible from a seam that has no serials in it.
    last_serial: u32,
    /// The serial of the last pointer **press**, which is the implicit grab a
    /// `wl_data_device.start_drag` has to name. Distinct from
    /// [`last_serial`](Self::last_serial) because any later event would
    /// invalidate the grab.
    press_serial: u32,
    pointer_focus: Option<WindowId>,
    /// Last known position, in the focused window's device pixels.
    pointer_position: PhysicalPoint,
    frame: PointerFrame,
    keyboard_focus: Option<WindowId>,
    keymap: Option<xkb::Keymap>,
    modifiers: Modifiers,
    /// Held keys, for the degraded modifier path only; see [`xkb`].
    held: Vec<KeyCode>,
    repeat: Repeat,
    /// This seat's `zwp_text_input_v3`, once the manager global exists.
    text_input: Option<text_input::TextInput>,
}

impl core::fmt::Debug for Seat {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Seat")
            .field("device", &self.device)
            .field("capabilities", &self.capabilities)
            .field("keymap", &self.keymap.is_some())
            .field("data_device", &self.data.is_some())
            .finish()
    }
}

/// Everything a `wl_pointer` said between two `wl_pointer.frame`s.
///
/// The protocol groups pointer events into frames precisely so a client does
/// not treat one physical movement as several logical ones: a diagonal move
/// arrives as one `motion`, a wheel click as an `axis` plus an `axis_value120`
/// plus an `axis_source`, and a locked pointer's motion arrives on a *different
/// object* (`zwp_relative_pointer_v1`) inside the same frame. Accumulating and
/// emitting once per frame is what turns that into one
/// [`ShellEvent::PointerMotion`] and one [`ShellEvent::Wheel`].
#[derive(Clone, Copy, Debug, Default)]
struct PointerFrame {
    /// Compositor milliseconds, from whichever event carried one.
    time: u32,
    /// Surface-local position, in logical units.
    motion: Option<(f64, f64)>,
    /// Unaccelerated relative motion, in the device's own units.
    raw: Option<(f64, f64)>,
    /// `CLOCK_MONOTONIC` microseconds from `relative_motion`, which is the more
    /// precise of the two clocks a motion can arrive on.
    raw_micros: Option<u64>,
    /// `[vertical, horizontal]`, in 1/120ths of a detent.
    value120: [f64; 2],
    /// `[vertical, horizontal]`, in whole detents (`wl_pointer` 5 to 7).
    discrete: [f64; 2],
    /// `[vertical, horizontal]`, in surface-local units.
    continuous: [f64; 2],
    axis_source: Option<u32>,
    has_axis: bool,
}

impl PointerFrame {
    fn is_empty(&self) -> bool {
        self.motion.is_none() && self.raw.is_none() && !self.has_axis
    }

    /// The scroll this frame describes, or `None` when it describes none.
    ///
    /// # Detents versus pixels
    ///
    /// [`ScrollDelta`] refuses to collapse the two, and this is where the
    /// distinction is made. A notched wheel reports `axis_value120` (or
    /// `axis_discrete` before version 8) *in addition to* a continuous `axis`
    /// value, so preferring the discrete number is what stops a wheel click
    /// being reported as "15 pixels" — a number the compositor made up from its
    /// own scroll-speed setting. A touchpad reports only `axis`, and gets
    /// pixels, which is the truth about a touchpad.
    ///
    /// # Sign
    ///
    /// Wayland's vertical axis is positive **downwards** (content moves up as
    /// the value grows) and its horizontal axis positive rightwards.
    /// [`ScrollDelta`] documents positive `y` as "scrolls the content up (away
    /// from the user)", the convention every other platform uses, so both axes
    /// are negated here — once, in one place.
    fn scroll(&self, scale: f64) -> Option<ScrollDelta> {
        if !self.has_axis {
            return None;
        }
        let detents = |raw: [f64; 2], divisor: f64| ScrollDelta::Lines {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "ScrollDelta::Lines is f32 by seam definition; a detent \
                          count is a small integer"
            )]
            x: (-raw[1] / divisor) as f32,
            #[expect(clippy::cast_possible_truncation, reason = "as above")]
            y: (-raw[0] / divisor) as f32,
        };
        if self.value120 != [0.0, 0.0] {
            return Some(detents(self.value120, 120.0));
        }
        if self.discrete != [0.0, 0.0] {
            return Some(detents(self.discrete, 1.0));
        }
        if self.continuous != [0.0, 0.0] {
            return Some(ScrollDelta::Pixels {
                x: -self.continuous[1] * scale,
                y: -self.continuous[0] * scale,
            });
        }
        // An `axis_stop`, or a frame whose only axis content was a zero. The
        // seam's `ScrollDelta::is_zero` exists for consumers that want these;
        // producing one here would mean a `Wheel` event per kinetic-scroll
        // teardown, which is noise.
        None
    }
}

/// How many intervals a repeat may fall behind before the schedule restarts at
/// now rather than catching up.
///
/// A stall — a long frame, a breakpoint, a suspended laptop — must not release a
/// backlog of presses into the action layer; past this many intervals, catching
/// up stops being catching up and starts being a burst.
const REPEAT_STALL_INTERVALS: u64 = 4;

/// The most repeats one pump emits for one seat, however far behind it is.
const MAX_REPEATS_PER_PUMP: usize = 8;

/// Key-repeat parameters and the key currently repeating.
///
/// See the [module docs](self) for why this lives in the backend at all.
#[derive(Clone, Copy, Debug, Default)]
struct Repeat {
    /// Repeats per second; `0` disables repeat entirely, which is what
    /// `wl_keyboard.repeat_info` means by it.
    rate: i32,
    /// Milliseconds before the first repeat.
    delay: i32,
    key: Option<RepeatKey>,
    /// The time the last repeat was stamped with: what a key event from the
    /// compositor may not be stamped before. See [`Repeat::not_before`].
    last_emitted: Option<EventTime>,
}

/// The one key a seat is repeating.
#[derive(Clone, Copy, Debug)]
struct RepeatKey {
    window: WindowId,
    scancode: u32,
    key_code: Option<KeyCode>,
    keysym: Keysym,
    shortcut_keysym: Keysym,
    /// `CLOCK_MONOTONIC` nanoseconds at which the next repeat is due.
    next_nanos: u64,
    /// Nanoseconds between repeats.
    interval_nanos: u64,
}

impl Repeat {
    /// Starts repeating `key`, if repeat is enabled at all.
    fn start(&mut self, now_nanos: u64, key: RepeatKeyRequest) {
        if self.rate <= 0 {
            self.key = None;
            return;
        }
        let interval_nanos = 1_000_000_000 / u64::try_from(self.rate).unwrap_or(1).max(1);
        let delay_nanos = u64::try_from(self.delay.max(0)).unwrap_or(0) * 1_000_000;
        self.key = Some(RepeatKey {
            window: key.window,
            scancode: key.scancode,
            key_code: key.key_code,
            keysym: key.keysym,
            shortcut_keysym: key.shortcut_keysym,
            next_nanos: now_nanos.saturating_add(delay_nanos),
            interval_nanos,
        });
    }

    /// Stops repeating, if `scancode` is what is repeating.
    fn stop(&mut self, scancode: u32) {
        if self.key.is_some_and(|key| key.scancode == scancode) {
            self.key = None;
        }
    }

    /// `CLOCK_MONOTONIC` nanoseconds at which the next repeat is due.
    fn due_at(&self) -> Option<u64> {
        self.key.map(|key| key.next_nanos)
    }

    /// The repeats due by `now_nanos`, each stamped by `stamp` at the instant
    /// it was due, with the schedule moved past them and the last one's time
    /// kept for [`not_before`](Self::not_before).
    ///
    /// At most [`MAX_REPEATS_PER_PUMP`], and after a stall of more than
    /// [`REPEAT_STALL_INTERVALS`] the schedule restarts at now. The instant a
    /// repeat was *due*, not the one it was emitted at, so a slow frame does
    /// not smear the interval.
    fn take_due(&mut self, now_nanos: u64, stamp: impl Fn(u64) -> EventTime) -> Vec<EventTime> {
        let Some(key) = self.key.as_mut() else {
            return Vec::new();
        };
        if key.next_nanos > now_nanos {
            return Vec::new();
        }
        let behind = now_nanos.saturating_sub(key.next_nanos);
        if behind > key.interval_nanos.saturating_mul(REPEAT_STALL_INTERVALS) {
            key.next_nanos = now_nanos;
        }
        let mut due = Vec::new();
        while key.next_nanos <= now_nanos && due.len() < MAX_REPEATS_PER_PUMP {
            due.push(stamp(key.next_nanos));
            key.next_nanos = key.next_nanos.saturating_add(key.interval_nanos);
        }
        if let Some(&last) = due.last() {
            self.last_emitted = Some(last);
        }
        due
    }

    /// A compositor key event's time, moved no earlier than the last repeat.
    ///
    /// **The two clocks round differently.** A repeat is stamped at the
    /// nanosecond it came due; the compositor's `wl_keyboard.key` carries
    /// whole milliseconds, truncated. A repeat that came due in the
    /// millisecond a key was released, and was emitted before the release was
    /// dispatched, is stamped after the release's truncated time, and the
    /// seat's events would go back in time: by 26.5 µs on Linux, where
    /// `a_held_key_repeats_and_the_repeats_are_flagged` caught it (2026-10-29).
    /// The release did happen after that repeat, so its time is the repeat's
    /// at the least; this moves it by less than the millisecond it lost.
    fn not_before(&self, time: EventTime) -> EventTime {
        self.last_emitted.map_or(time, |last| time.max(last))
    }
}

/// What [`Repeat::start`] needs to know, so it does not take six arguments.
#[derive(Clone, Copy, Debug)]
struct RepeatKeyRequest {
    window: WindowId,
    scancode: u32,
    key_code: Option<KeyCode>,
    keysym: Keysym,
    shortcut_keysym: Keysym,
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

/// State accumulated from an `xdg_toplevel.configure` that has not been
/// completed by an `xdg_surface.configure` yet.
#[derive(Clone, Debug, Default)]
struct PendingConfigure {
    /// Logical size, or `None` when the compositor sent `0 × 0` — "you choose".
    size: Option<LogicalSize>,
    states: Vec<u32>,
}

/// One window and its surface stack: an `xdg_toplevel`, or a layer surface
/// for a panel.
///
/// The role objects of the other role are null, which every request on them
/// is guarded against: a request marshalled on a null proxy is a crash inside
/// libwayland.
#[derive(Debug)]
struct WlWindow {
    surface: *mut WlProxy,
    xdg_surface: *mut WlProxy,
    toplevel: *mut WlProxy,
    /// The `zwlr_layer_surface_v1` of a panel.
    layer_surface: *mut WlProxy,
    /// The `xdg_popup` of a popup.
    popup: *mut WlProxy,
    /// The window a popup belongs to, which destroys it when it goes.
    parent: Option<WindowId>,
    /// Where a popup is placed against its anchor, kept so it can be placed
    /// again when it is repositioned.
    placement: Option<crate::PopupPlacement>,
    /// What input a popup takes, which decides whether `Escape` dismisses it.
    popup_input: Option<crate::PopupInput>,
    /// What a panel was created with, or last given by [`Shell::set_panel`];
    /// its monitor's removal asks it to close. `None` for every other window.
    panel: Option<crate::role::KeptPanel>,
    decoration: *mut WlProxy,
    fractional_scale: *mut WlProxy,
    viewport: *mut WlProxy,
    /// The `wl_callback` of a [`Shell::request_frame`] not yet answered, or
    /// null; see [`frame`].
    frame_callback: *mut WlProxy,
    /// What the window owes its next frames, shared with its
    /// [`Shell::present_hook`]; see [`present`] and [`owed`].
    present: Arc<present::WlPresent>,
    title: String,
    requested_size: LogicalSize,
    requested_mode: DisplayMode,
    requested_constraints: SizeConstraints,
    /// [`WindowDesc::resizable`], kept because xdg-shell has no way to *ask*
    /// what it is: the flag is expressed as `min == max`, so every later
    /// `set_min_size`/`set_max_size` has to restate it. Without the field,
    /// `set_constraints` had to guess `true`, and a window created
    /// `resizable: false` became user-resizable the first time a caller touched
    /// its constraints — with no way back. The X11 backend keeps the same flag
    /// for the same reason.
    resizable: bool,
    configuration: Option<WindowConfiguration>,
    pending: PendingConfigure,
    /// Outputs the surface is on, in `wl_surface.enter` order. Empty until the
    /// surface is mapped, which is why the first configure is always scale 1.
    outputs: Vec<usize>,
    scale: i32,
    /// `wp_fractional_scale_v1.preferred_scale`, in 1/120ths, once it arrives.
    preferred_scale: Option<u32>,
    pointer_mode: PointerMode,
    /// Live `zwp_locked_pointer_v1`/`zwp_confined_pointer_v1` objects as
    /// `(the wl_pointer they name, the constraint)`.
    ///
    /// Keyed by the pointer because a constraint is a per-`(surface, pointer)`
    /// object: when one seat unplugs its mouse, only *its* constraint may be
    /// torn down, and another seat's has to keep working.
    constraints: Vec<(usize, *mut WlProxy)>,
    /// The cursor last asked for. The outer `Option` distinguishes "never set",
    /// where the compositor's default stands, from "set to hidden".
    cursor: Option<Option<CursorIcon>>,
    /// [`WindowDesc::accept_drops`], which this backend enforces rather than
    /// records: a window that did not ask for drops answers
    /// `wl_data_offer.accept(null)` and never reads the dropped data.
    accept_drops: bool,
    /// [`WindowDesc::transparent`], which [`surface_target`](Shell::surface_target)
    /// hands on. Nothing here changes for it: the compositor blends by the
    /// buffer's alpha either way, so the swapchain's alpha is the whole of it.
    transparent: bool,
    /// What a text field in the window asked of the input method; see
    /// [`text_input`].
    text_input: text_input::Field,
    focused: bool,
    visible: bool,
    close_pending: bool,
}

impl WlWindow {
    /// The logical size to use when the compositor declines to pick one.
    fn logical_size(&self) -> LogicalSize {
        self.pending.size.unwrap_or_else(|| {
            self.configuration.map_or(self.requested_size, |config| {
                LogicalSize::new(
                    f64::from(config.size.width) / config.scale_factor,
                    f64::from(config.size.height) / config.scale_factor,
                )
            })
        })
    }

    /// For a request the shell would commit at once that owes nothing to a
    /// frame: what a given-up window still owed, to send ahead of it (see
    /// [`present::Shared::settle_given_up`]), and whether to commit now. Not
    /// while a frame owes the window a new size: the commit could carry what
    /// a failed present left on the wire onto the old buffer, and the
    /// request's state rides that frame's commit instead.
    fn settle_for_commit(&self) -> (Option<owed::Batch<present::Region>>, bool) {
        let mut shared = self.present.lock();
        let settled = shared.settle_given_up();
        let waits = shared.presenting() && shared.owed.resizing();
        (settled, !waits)
    }

    /// The proxies [`present::send`] sends a batch on.
    const fn proxies(&self) -> present::Proxies {
        present::Proxies {
            surface: self.surface,
            xdg_surface: self.xdg_surface,
            layer_surface: self.layer_surface,
            viewport: self.viewport,
        }
    }

    /// Device pixels per logical unit for this window.
    ///
    /// `fractional-scale-v1` when the compositor offered it, and the integer
    /// `wl_surface.enter` scale otherwise. The two are mutually exclusive by
    /// protocol: a surface using a `wp_viewport` to express its size must not
    /// also set a buffer scale.
    ///
    /// **A fractionally scaled window ignores the integer scale while its
    /// `preferred_scale` is on the way.** `wl_output.scale` and
    /// `wl_surface.enter` arrive first, so following them meant a swapchain at
    /// the rounded-up integer scale, rebuilt again a moment later at the real
    /// one (Hyprland at 1.5: 1x, then 2x, then 1.5x).
    fn scale_factor(&self) -> f64 {
        match self.preferred_scale {
            Some(scale) if scale > 0 => f64::from(scale) / FRACTIONAL_SCALE_DENOMINATOR,
            None if self.is_fractional() => 1.0,
            _ => f64::from(self.scale.max(1)),
        }
    }

    /// Whether the compositor scales this window through `fractional-scale-v1`
    /// and a `wp_viewport`, which takes the place of `set_buffer_scale`.
    fn is_fractional(&self) -> bool {
        !self.fractional_scale.is_null() && !self.viewport.is_null()
    }
}

// ---------------------------------------------------------------------------
// The shell
// ---------------------------------------------------------------------------

/// A [`Shell`] backed by a real Wayland compositor.
///
/// Constructed through [`open`](crate::open) or
/// [`open_backend`](crate::open_backend); see the [module docs](self) for what
/// this backend implements and how a real compositor differs from
/// [`HeadlessShell`](crate::HeadlessShell).
pub struct WaylandShell {
    conn: Conn,
    windows: Pool<WlWindow>,
    outputs: Vec<Output>,
    seats: Vec<Seat>,
    monitors: Vec<MonitorInfo>,
    next_monitor_id: u32,
    next_device_id: u32,
    next_request_id: u32,
    /// Pipes being drained into a clipboard answer or a drop, and the payloads
    /// being fed into pipes a peer is reading. Both are serviced once per
    /// [`pump`](Shell::pump) and neither ever blocks; see [`fd`].
    transfers: Vec<Transfer>,
    writes: fd::Writes,
    /// Reads accepted while the clipboard was not readable; see [`HeldRead`].
    held: Vec<HeldRead>,
    /// The registry name every bound [`Singleton`] came from.
    ///
    /// Written by [`bind_global`](Self::bind_global) and read by
    /// [`withdraw_singleton`](Self::withdraw_singleton), which is the only way
    /// a `global_remove` — an integer and nothing else — can be matched to the
    /// proxy it withdrew.
    singletons: Vec<(u32, Singleton)>,
    queue: VecDeque<ShellEvent>,
    /// The epoch every event timestamp is measured from.
    time: TimeBase,
    /// Latched at [`open`](Self::open); see [`caps`](Shell::caps).
    caps: ShellCaps,
    /// The doorbell [`waker`](Shell::waker) hands out, made on the first ask
    /// and polled beside the connection from then on.
    wake: Option<std::sync::Arc<crate::linux::wake::WakePipe>>,
    lost: Option<String>,
    /// The windows a lost connection took away: already reported destroyed and
    /// out of `windows`, their proxies held until [`Drop`] rather than freed at
    /// the loss, because the program's swapchain may still name the
    /// `wl_surface` until it tears down.
    orphans: Vec<(WindowId, WlWindow)>,
    /// The default dmabuf feedback, and the main device its last whole batch
    /// named and the one its batch in flight names; see [`dmabuf`].
    dmabuf_feedback: *mut WlProxy,
    main_device: Option<u64>,
    pending_main_device: Option<u64>,
    /// Each window's AT-SPI adapter; see [`access`](crate::linux::access).
    #[cfg(feature = "accesskit")]
    access: crate::linux::access::Adapters,
}

impl core::fmt::Debug for WaylandShell {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WaylandShell")
            .field("windows", &self.windows.len())
            .field("monitors", &self.monitors.len())
            .field("seats", &self.seats.len())
            .field(
                "transfers",
                &(self.transfers.len() + self.writes.len() + self.held.len()),
            )
            .field("queued_events", &self.queue.len())
            .field("connected", &self.lost.is_none())
            .finish()
    }
}

impl WaylandShell {
    /// Connects to the compositor named by `WAYLAND_DISPLAY`.
    ///
    /// Binds every global this backend understands and round-trips twice: once
    /// for the registry listing, once for the properties of what was bound.
    /// Blocking here is correct — there is no frame loop yet, and the
    /// alternative is a shell that reports no monitors and no capabilities for
    /// the first few frames.
    ///
    /// # Errors
    ///
    /// [`ShellError::Connect`] if libwayland-client cannot be loaded, if there
    /// is no compositor socket, or if the compositor does not implement
    /// `xdg_wm_base` — a compositor without it cannot show a window at all, and
    /// pretending otherwise produces a process with an invisible window and no
    /// error.
    pub fn open() -> Result<Self, ShellError> {
        let display = Display::connect().map_err(|error| ShellError::Connect {
            backend: ShellBackend::Wayland,
            detail: error.to_string(),
        })?;
        let lib = ffi::lib();
        let conn = Conn {
            lib,
            display,
            registry: ptr::null_mut(),
            compositor: ptr::null_mut(),
            wm_base: ptr::null_mut(),
            xdg_output_manager: ptr::null_mut(),
            decoration_manager: ptr::null_mut(),
            fractional_scale_manager: ptr::null_mut(),
            viewporter: ptr::null_mut(),
            relative_pointer_manager: ptr::null_mut(),
            pointer_constraints: ptr::null_mut(),
            data_device_manager: ptr::null_mut(),
            layer_shell: ptr::null_mut(),
            text_input_manager: ptr::null_mut(),
            cursor_shape_manager: ptr::null_mut(),
            activation: ptr::null_mut(),
            dmabuf: ptr::null_mut(),
            sink: Sink::boxed(lib),
        };

        let mut shell = Self {
            conn,
            windows: Pool::new(),
            outputs: Vec::new(),
            seats: Vec::new(),
            monitors: Vec::new(),
            next_monitor_id: 1,
            next_device_id: 1,
            next_request_id: 1,
            transfers: Vec::new(),
            writes: fd::Writes::new(),
            held: Vec::new(),
            singletons: Vec::new(),
            queue: VecDeque::new(),
            time: TimeBase::now(),
            caps: ShellCaps::empty(),
            wake: None,
            lost: None,
            orphans: Vec::new(),
            dmabuf_feedback: ptr::null_mut(),
            main_device: None,
            pending_main_device: None,
            #[cfg(feature = "accesskit")]
            access: crate::linux::access::Adapters::default(),
        };

        // SAFETY: the display proxy is live and `wl_display.get_registry` takes
        // no arguments beyond the new object.
        shell.conn.registry =
            unsafe { protocol::wayland::wl_display::get_registry(shell.conn.display_proxy()) };
        if shell.conn.registry.is_null() {
            return Err(ShellError::Connect {
                backend: ShellBackend::Wayland,
                detail: "wl_display.get_registry failed".to_string(),
            });
        }
        let registry = shell.conn.registry;
        shell.conn.watch(registry, ObjectKind::Registry);

        // First round trip: the registry listing.
        shell.conn.roundtrip()?;
        shell.process_raw();
        // Second: the properties of everything bound in the first, including
        // the `xdg_output`s and the seat capabilities the first round created.
        shell.conn.roundtrip()?;
        shell.process_raw();

        if shell.conn.compositor.is_null() {
            return Err(ShellError::Connect {
                backend: ShellBackend::Wayland,
                detail: "the compositor does not advertise wl_compositor".to_string(),
            });
        }
        if shell.conn.wm_base.is_null() {
            return Err(ShellError::Connect {
                backend: ShellBackend::Wayland,
                detail: "the compositor does not advertise xdg_wm_base, so it cannot show \
                         a window"
                    .to_string(),
            });
        }
        shell.caps = shell.latch_caps();
        // The registry listing and the initial output properties are startup
        // facts, not events anyone asked for.
        shell.queue.clear();
        Ok(shell)
    }

    /// The capability set, computed once from the globals that actually bound.
    ///
    /// [`caps`](crate::caps) requires this to be latched: a Wayland compositor
    /// may advertise a global after startup, and a renderer that chose the blit
    /// path at init cannot be told mid-frame that it should have chosen the
    /// viewport path. So this runs at the end of [`open`](Self::open) and never
    /// again — a protocol that appears later stays unavailable until the next
    /// run.
    fn latch_caps(&self) -> ShellCaps {
        let mut caps = ShellCaps::MULTI_WINDOW | ShellCaps::EVENT_WAIT;
        caps.set(ShellCaps::HW_UPSCALE, !self.conn.viewporter.is_null());
        caps.set(
            ShellCaps::FRACTIONAL_SCALE,
            !self.conn.fractional_scale_manager.is_null() && !self.conn.viewporter.is_null(),
        );
        caps.set(
            ShellCaps::SERVER_DECORATIONS,
            !self.conn.decoration_manager.is_null(),
        );
        caps.set(
            ShellCaps::RAW_POINTER_MOTION,
            !self.conn.relative_pointer_manager.is_null(),
        );
        // `pointer-constraints` advertises both forms in one global; the seam
        // keeps them as separate bits because other platforms do not.
        let constraints = !self.conn.pointer_constraints.is_null();
        caps.set(ShellCaps::POINTER_LOCK, constraints);
        caps.set(ShellCaps::POINTER_CONFINE, constraints);
        // Both bits come from one global, because on Wayland they are one
        // protocol: a `wl_data_device` is the clipboard *and* the drop target,
        // and a compositor cannot offer one without the other. The seam keeps
        // them separate because other platforms can — a browser has a clipboard
        // behind a permission prompt and file drops without one.
        let data_device = !self.conn.data_device_manager.is_null();
        caps.set(ShellCaps::CLIPBOARD, data_device);
        caps.set(ShellCaps::DRAG_DROP, data_device);
        // Dead keys and Compose sequences are libxkbcommon's compose module,
        // so they need the library and nothing from the compositor. An input
        // method's pre-edit and commits come only through `text-input-v3`
        // (see `text_input`), which the registry listing has bound by now or
        // will not bind this run.
        caps.set(ShellCaps::TEXT_COMPOSE, xkb::available());
        caps.set(ShellCaps::TEXT_IME, !self.conn.text_input_manager.is_null());
        // A layer surface's exclusive zone is how it reserves an edge, so the
        // one global gives both.
        let layer_shell = !self.conn.layer_shell.is_null();
        caps.set(ShellCaps::PANEL, layer_shell);
        caps.set(ShellCaps::PANEL_RESERVE, layer_shell);
        // `keyboard_interactivity = exclusive`, which the compositor holds.
        caps.set(ShellCaps::PANEL_EXCLUSIVE_KEYBOARD, layer_shell);
        // Each pointer's shape device hangs off the manager, which the registry
        // listing has bound by now or will not bind this run.
        caps.set(
            ShellCaps::CURSOR_SHAPE,
            !self.conn.cursor_shape_manager.is_null(),
        );
        // A compositor blends every surface by its buffer's alpha unless the
        // client declares a region opaque, which this backend never does, so a
        // swapchain with premultiplied alpha is all a transparent window needs.
        caps.insert(ShellCaps::TRANSPARENT);
        // `wl_surface.set_input_region` is core protocol on every surface.
        caps.insert(ShellCaps::INPUT_REGION);
        // So is `wl_surface.frame`, which the compositor answers when it wants
        // the surface's next frame.
        caps.insert(ShellCaps::FRAME_CALLBACK);
        // `xdg_wm_base`, which `open` requires, has had popups from version 1,
        // and moves them from version 3.
        caps.insert(ShellCaps::POPUP);
        // AT-SPI is D-Bus, not Wayland: every window gets an adapter, which
        // reaches a reader whenever the session has an accessibility bus.
        #[cfg(feature = "accesskit")]
        caps.insert(ShellCaps::ACCESSIBILITY);
        caps.set(
            ShellCaps::POPUP_REPOSITION,
            !self.conn.wm_base.is_null()
                // SAFETY: a live proxy, checked non-null just above.
                && unsafe { ffi::proxy_version(self.conn.wm_base) } >= popup::REPOSITION_SINCE,
        );
        caps
    }

    /// Aligns event timestamps with an engine
    /// [`TimeSource`](crcbl_core::time::TimeSource).
    ///
    /// See [`Shell::align_event_clock`], which this implements.
    pub fn align_time_base(&mut self, elapsed: Duration) {
        self.time.align(elapsed);
    }

    fn window(&self, window: WindowId) -> Result<&WlWindow, ShellError> {
        self.windows
            .get(window.cast())
            .ok_or_else(|| ShellError::invalid_window(window))
    }

    fn window_mut(&mut self, window: WindowId) -> Result<&mut WlWindow, ShellError> {
        self.windows
            .get_mut(window.cast())
            .ok_or_else(|| ShellError::invalid_window(window))
    }

    fn unsupported(what: &'static str) -> ShellError {
        ShellError::Unsupported {
            backend: ShellBackend::Wayland,
            what,
        }
    }

    fn window_by_proxy(&self, proxy: usize, pick: fn(&WlWindow) -> usize) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|(_, window)| pick(window) == proxy)
            .map(|(handle, _)| handle.cast())
    }

    fn seat_index(&self, proxy: usize, pick: fn(&Seat) -> usize) -> Option<usize> {
        self.seats.iter().position(|seat| pick(seat) == proxy)
    }

    /// Binds one global, if it is one we want.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per protocol; splitting it would only move the same \
                  list somewhere a reader has to follow to"
    )]
    fn bind_global(&mut self, name: u32, interface: &str, version: u32) {
        let registry = self.conn.registry;
        /// Binds a global into a field of [`Conn`], at the version we cap it to.
        macro_rules! bind {
            ($field:ident, $module:path, $version:expr, $slot:expr) => {{
                use $module as target;
                if self.conn.$field.is_null() {
                    // SAFETY: `registry` is live, and `bind` marshals the
                    // interface descriptor's own name and the version asked for.
                    self.conn.$field = unsafe {
                        wl_registry::bind(registry, name, &target::INTERFACE, version.min($version))
                    };
                    if !self.conn.$field.is_null() {
                        // Which registry name this slot was filled from, so a
                        // later `global_remove` can be matched to it — see
                        // [`withdraw_singleton`](Self::withdraw_singleton).
                        self.singletons.push((name, $slot));
                    }
                }
            }};
        }
        match interface {
            "wl_compositor" => bind!(
                compositor,
                wl_compositor,
                COMPOSITOR_VERSION,
                Singleton::Compositor
            ),
            "xdg_wm_base" => {
                // Only watch the proxy the *first* time. A compositor may
                // advertise two globals of the same interface, and re-watching
                // an already-bound one pushed a duplicate into `Sink::objects`
                // and made libwayland log "proxy already has a dispatcher".
                let fresh = self.conn.wm_base.is_null();
                bind!(wm_base, xdg_wm_base, WM_BASE_VERSION, Singleton::WmBase);
                if fresh {
                    let proxy = self.conn.wm_base;
                    self.conn.watch(proxy, ObjectKind::WmBase);
                }
            }
            "wp_viewporter" => bind!(viewporter, wp_viewporter, 1, Singleton::Viewporter),
            "wp_fractional_scale_manager_v1" => {
                bind!(
                    fractional_scale_manager,
                    wp_fractional_scale_manager_v1,
                    1,
                    Singleton::FractionalScaleManager
                );
            }
            "zxdg_output_manager_v1" => {
                bind!(
                    xdg_output_manager,
                    zxdg_output_manager_v1,
                    XDG_OUTPUT_VERSION,
                    Singleton::XdgOutputManager
                );
            }
            "zxdg_decoration_manager_v1" => {
                bind!(
                    decoration_manager,
                    zxdg_decoration_manager_v1,
                    DECORATION_VERSION,
                    Singleton::DecorationManager
                );
            }
            "zwp_relative_pointer_manager_v1" => {
                bind!(
                    relative_pointer_manager,
                    zwp_relative_pointer_manager_v1,
                    1,
                    Singleton::RelativePointerManager
                );
            }
            "zwp_pointer_constraints_v1" => {
                bind!(
                    pointer_constraints,
                    zwp_pointer_constraints_v1,
                    1,
                    Singleton::PointerConstraints
                );
            }
            "wl_data_device_manager" => {
                bind!(
                    data_device_manager,
                    wl_data_device_manager,
                    DATA_DEVICE_VERSION,
                    Singleton::DataDeviceManager
                );
            }
            "zwlr_layer_shell_v1" => {
                bind!(
                    layer_shell,
                    zwlr_layer_shell_v1,
                    layer::LAYER_SHELL_VERSION,
                    Singleton::LayerShell
                );
            }
            "zwp_text_input_manager_v3" => {
                bind!(
                    text_input_manager,
                    zwp_text_input_manager_v3,
                    text_input::TEXT_INPUT_VERSION,
                    Singleton::TextInputManager
                );
            }
            // Below version 4 there is no feedback to read, and binding the
            // manager would buy nothing.
            "zwp_linux_dmabuf_v1" if version >= dmabuf::DMABUF_VERSION => {
                bind!(
                    dmabuf,
                    zwp_linux_dmabuf_v1,
                    dmabuf::DMABUF_VERSION,
                    Singleton::Dmabuf
                );
                self.add_dmabuf_feedback();
            }
            "wp_cursor_shape_manager_v1" => {
                bind!(
                    cursor_shape_manager,
                    wp_cursor_shape_manager_v1,
                    cursor_shape::CURSOR_SHAPE_VERSION,
                    Singleton::CursorShapeManager
                );
            }
            // Version 1 is the only one there is.
            "xdg_activation_v1" => {
                bind!(activation, xdg_activation_v1, 1, Singleton::Activation);
            }
            "wl_output" => {
                // SAFETY: `registry` is live; see the macro above.
                let proxy = unsafe {
                    wl_registry::bind(
                        registry,
                        name,
                        &wl_output::INTERFACE,
                        version.min(OUTPUT_VERSION),
                    )
                };
                if proxy.is_null() {
                    return;
                }
                self.conn.watch(proxy, ObjectKind::Output);
                let id = MonitorId(self.next_monitor_id);
                // Never reused within a session, which is the obligation
                // `monitor`'s docs put on a backend in place of a generation.
                self.next_monitor_id += 1;
                self.outputs.push(Output {
                    proxy: proxy as usize,
                    xdg: ptr::null_mut(),
                    global: name,
                    id,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    refresh_millihertz: 0,
                    scale: 1,
                    logical_x: 0,
                    logical_y: 0,
                    logical_width: 0,
                    logical_height: 0,
                    name: format!("wl-output-{}", id.0),
                    connector: None,
                    settled: false,
                });
            }
            "wl_seat" => {
                // SAFETY: `registry` is live; see the macro above.
                let proxy = unsafe {
                    wl_registry::bind(
                        registry,
                        name,
                        &wl_seat::INTERFACE,
                        version.min(SEAT_VERSION),
                    )
                };
                if proxy.is_null() {
                    return;
                }
                self.conn.watch(proxy, ObjectKind::Seat);
                let device = DeviceId(self.next_device_id);
                self.next_device_id += 1;
                self.seats.push(Seat {
                    proxy,
                    global: name,
                    device,
                    capabilities: 0,
                    pointer: ptr::null_mut(),
                    keyboard: ptr::null_mut(),
                    relative_pointer: ptr::null_mut(),
                    cursor_shape: ptr::null_mut(),
                    data: None,
                    enter_serial: 0,
                    last_serial: 0,
                    press_serial: 0,
                    pointer_focus: None,
                    pointer_position: PhysicalPoint::ORIGIN,
                    frame: PointerFrame::default(),
                    keyboard_focus: None,
                    keymap: None,
                    modifiers: Modifiers::empty(),
                    held: Vec::new(),
                    repeat: Repeat::default(),
                    text_input: None,
                });
            }
            _ => {}
        }
    }

    /// Lets go of a singleton global the compositor has withdrawn.
    ///
    /// **A withdrawn global is not a dead session, and the proxy must not stay
    /// in its slot.** `wl_registry.global_remove` says the bound object is
    /// inert from that point: requests to it are ignored. It is not null,
    /// though, so [`bind_global`](Self::bind_global)'s `is_null` guard would
    /// refuse to bind the *replacement* a compositor advertises when the same
    /// interface comes back — and every later request would go to the inert
    /// object. Clearing the slot is the whole of what makes a re-advertisement
    /// bind, and it is why the call sites that marshal on these read them for
    /// null: after this, "the compositor has one" is a question with two
    /// answers again.
    ///
    /// **Objects already created from the global are not affected**, which is
    /// each protocol's own wording for its destructor and the reason a window
    /// survives its factory going away. What a withdrawal costs is the ability
    /// to make *new* ones until it returns.
    ///
    /// [`caps`](Shell::caps) is latched at [`open`](Self::open) and is
    /// deliberately not recomputed here: the seam requires a capability set
    /// that does not move under a caller. So a withdrawal is never a bit going
    /// out. The two requests that cannot be served without their global —
    /// [`create_window`](Shell::create_window) and
    /// [`clipboard_offer`](Shell::clipboard_offer) — fail by name instead;
    /// the optional ones (a decoration, a viewport, a pointer constraint) go
    /// on reporting the capability and quietly doing nothing, which is what
    /// the inert proxy did before this and is a gap this does not close.
    fn withdraw_singleton(&mut self, name: u32) {
        let Some(index) = self.singletons.iter().position(|(bound, _)| *bound == name) else {
            return;
        };
        let (_, slot) = self.singletons.remove(index);
        // Taken out of the slot first: both destructors below free the proxy,
        // and a copy left in `Conn` would be a dangling pointer for whatever
        // reads the field next.
        let proxy = core::mem::replace(slot.slot(&mut self.conn), ptr::null_mut());
        match slot {
            // Neither has a destructor at the version this backend binds —
            // `wl_compositor.release` arrived in 7 and
            // `wl_data_device_manager.release` in 4, and see
            // [`COMPOSITOR_VERSION`] for why the cap is what the code
            // implements. The compositor keeps the object until the connection
            // closes, which is the same bargain `Drop` already makes for them.
            Singleton::Compositor | Singleton::DataDeviceManager => self.conn.destroy(proxy),
            // `xdg_wm_base.destroy` is a **protocol error** — `defunct_surfaces`,
            // which disconnects the client — while any `xdg_surface` made from
            // it is still alive, and every open window holds one. So the
            // destructor is sent only when there are none, and the proxy is
            // dropped client-side otherwise.
            Singleton::WmBase => {
                if self.windows.is_empty() {
                    // SAFETY: `proxy` is live on this connection and
                    // `destroy` is `xdg_wm_base`'s own destructor.
                    unsafe { self.conn.release(proxy, xdg_wm_base::destroy) };
                } else {
                    self.conn.destroy(proxy);
                }
            }
            // The rest each say, in their own protocol, that destroying the
            // manager leaves the objects it created alone.
            // SAFETY: `proxy` is live on this connection and each destructor is
            // its own interface's.
            Singleton::Viewporter => unsafe { self.conn.release(proxy, wp_viewporter::destroy) },
            Singleton::FractionalScaleManager => unsafe {
                self.conn
                    .release(proxy, wp_fractional_scale_manager_v1::destroy);
            },
            Singleton::XdgOutputManager => unsafe {
                self.conn.release(proxy, zxdg_output_manager_v1::destroy);
            },
            Singleton::DecorationManager => unsafe {
                self.conn
                    .release(proxy, zxdg_decoration_manager_v1::destroy);
            },
            Singleton::RelativePointerManager => unsafe {
                self.conn
                    .release(proxy, zwp_relative_pointer_manager_v1::destroy);
            },
            Singleton::PointerConstraints => unsafe {
                self.conn
                    .release(proxy, zwp_pointer_constraints_v1::destroy);
            },
            // `zwlr_layer_shell_v1.destroy` arrived in version 3.
            Singleton::LayerShell => unsafe {
                self.conn
                    .release_since(proxy, 3, zwlr_layer_shell_v1::destroy);
            },
            Singleton::TextInputManager => unsafe {
                self.conn.release(proxy, zwp_text_input_manager_v3::destroy);
            },
            Singleton::CursorShapeManager => unsafe {
                self.conn
                    .release(proxy, wp_cursor_shape_manager_v1::destroy);
            },
            Singleton::Activation => unsafe {
                self.conn.release(proxy, xdg_activation_v1::destroy);
            },
            // The feedback first: it was made from the manager, and the
            // device it named goes with it.
            Singleton::Dmabuf => {
                self.remove_dmabuf_feedback();
                // SAFETY: as above.
                unsafe { self.conn.release(proxy, zwp_linux_dmabuf_v1::destroy) };
            }
        }
        self.conn.flush();
        crcbl_core::log::warn!(
            "the compositor withdrew {}; it will be bound again if it is re-advertised",
            slot.interface().to_string_lossy()
        );
    }

    /// Gives every seat a `wl_data_device`, once there is a manager to make one
    /// with.
    ///
    /// Called after each registry batch for the same reason
    /// [`ensure_xdg_outputs`](Self::ensure_xdg_outputs) is: the order globals
    /// arrive in is the compositor's choice, and a `wl_seat` announced before
    /// `wl_data_device_manager` would otherwise never get a clipboard. A seat
    /// that appears *later* is covered too, because it goes through the same
    /// registry batch.
    fn ensure_data_devices(&mut self) {
        if self.conn.data_device_manager.is_null() {
            return;
        }
        let manager = self.conn.data_device_manager;
        for index in 0..self.seats.len() {
            if self.seats[index].data.is_some() {
                continue;
            }
            let seat = self.seats[index].proxy;
            // SAFETY: the manager and the seat are both live on this
            // connection; `get_data_device` creates the per-seat endpoint.
            let device = unsafe { wl_data_device_manager::get_data_device(manager, seat) };
            if device.is_null() {
                continue;
            }
            self.conn.watch(device, ObjectKind::DataDevice);
            self.seats[index].data = Some(data::Device::new(device));
        }
        self.conn.flush();
    }

    fn output_mut(&mut self, proxy: usize) -> Option<&mut Output> {
        self.outputs.iter_mut().find(|output| output.proxy == proxy)
    }

    /// Creates a `zxdg_output_v1` for every output that has none.
    ///
    /// Called after each registry batch rather than inside
    /// [`bind_global`](Self::bind_global) because the order globals arrive in
    /// is the compositor's choice: `wl_output` can and does precede
    /// `zxdg_output_manager_v1`, and an output bound before the manager would
    /// otherwise never get its logical geometry.
    fn ensure_xdg_outputs(&mut self) {
        if self.conn.xdg_output_manager.is_null() {
            return;
        }
        let manager = self.conn.xdg_output_manager;
        let pending: Vec<usize> = self
            .outputs
            .iter()
            .filter(|output| output.xdg.is_null())
            .map(|output| output.proxy)
            .collect();
        for proxy in pending {
            // SAFETY: the manager and the `wl_output` are both live on this
            // connection; `get_xdg_output` creates the add-on object.
            let xdg =
                unsafe { zxdg_output_manager_v1::get_xdg_output(manager, proxy as *mut WlProxy) };
            self.conn.watch(xdg, ObjectKind::XdgOutput);
            if let Some(output) = self.output_mut(proxy) {
                output.xdg = xdg;
            }
        }
    }

    /// Rebuilds [`monitors`](Shell::monitors) from the settled outputs.
    fn republish_monitors(&mut self) {
        let monitors: Vec<MonitorInfo> = self
            .outputs
            .iter()
            .filter(|output| output.settled)
            .enumerate()
            // Wayland has no primary-output concept, so the first one seen is
            // the default, exactly as `MonitorInfo::is_primary` prescribes.
            .map(|(index, output)| output.info(index == 0))
            .collect();
        if monitors != self.monitors {
            for monitor in crate::monitor::queue_removed(&self.monitors, &monitors, &mut self.queue)
            {
                // The compositor sends a layer surface on a removed output its
                // own `closed`, usually first; this covers one that does not,
                // and `close_requested` makes the two one request.
                let panels: Vec<WindowId> = self
                    .windows
                    .iter()
                    .filter(|(_, window)| {
                        window.panel.as_ref().and_then(|panel| panel.desc().monitor)
                            == Some(monitor)
                    })
                    .map(|(handle, _)| handle.cast())
                    .collect();
                for panel in panels {
                    self.close_requested(panel);
                }
            }
            self.monitors = monitors;
            self.queue.push_back(ShellEvent::MonitorsChanged);
        }
    }

    /// Turns everything the dispatcher queued into state changes and
    /// [`ShellEvent`]s.
    ///
    /// Runs *after* libwayland has returned, never inside it, so it can take
    /// `&mut self` freely.
    #[expect(
        clippy::too_many_lines,
        reason = "a flat routing table from wire events to handlers; every arm \
                  is one or two lines and splitting it hides the routing"
    )]
    fn process_raw(&mut self) {
        let events = core::mem::take(&mut self.conn.sink().events);
        let mut monitors_dirty = false;
        for event in events {
            match event {
                RawEvent::Global {
                    name,
                    interface,
                    version,
                } => self.bind_global(name, &interface, version),
                RawEvent::GlobalRemove { name } => {
                    if let Some(index) =
                        self.outputs.iter().position(|output| output.global == name)
                    {
                        let output = self.outputs.remove(index);
                        let proxy = output.proxy as *mut WlProxy;
                        // Both interfaces have a protocol destructor, which
                        // `Conn::destroy`'s own documentation forbids using it
                        // for: a client-side destroy frees the proxy without
                        // telling the compositor, so on every hotplug the
                        // compositor kept the object until we disconnected.
                        // `zxdg_output_v1.destroy` has existed since version 1;
                        // `wl_output.release` since 3, and this binds 4.
                        // SAFETY: both proxies are live, and each destructor is
                        // its own interface's.
                        unsafe {
                            self.conn.release(output.xdg, zxdg_output_v1::destroy);
                            self.conn.release_since(proxy, 3, wl_output::release);
                        }
                        monitors_dirty = true;
                    }
                    if let Some(index) = self.seats.iter().position(|seat| seat.global == name) {
                        self.remove_seat(index);
                    }
                    self.withdraw_singleton(name);
                }
                RawEvent::Ping { serial } => {
                    // Answer or be killed: a compositor that does not get a
                    // pong marks the client unresponsive. Nothing to answer
                    // with once the global has been withdrawn, and a request
                    // marshalled on the null that leaves behind would take the
                    // process down instead.
                    if !self.conn.wm_base.is_null() {
                        // SAFETY: `wm_base` is live and is what the ping arrived on.
                        unsafe { xdg_wm_base::pong(self.conn.wm_base, serial) };
                        self.conn.flush();
                    }
                }
                RawEvent::OutputGeometry { output, x, y } => {
                    if let Some(output) = self.output_mut(output) {
                        output.x = x;
                        output.y = y;
                    }
                }
                RawEvent::OutputMode {
                    output,
                    flags,
                    width,
                    height,
                    refresh,
                } => {
                    // Bit 0 is `current`; a compositor lists every mode it
                    // supports and only one of them is in effect.
                    if flags & wl_output::mode::CURRENT != 0
                        && let Some(output) = self.output_mut(output)
                    {
                        output.width = width;
                        output.height = height;
                        output.refresh_millihertz = refresh.max(0).unsigned_abs();
                    }
                }
                RawEvent::OutputScale { output, factor } => {
                    if let Some(output) = self.output_mut(output) {
                        output.scale = factor.max(1);
                    }
                }
                RawEvent::OutputName { output, name } => {
                    // An empty name names no connector.
                    if let Some(output) = self.output_mut(output).filter(|_| !name.is_empty()) {
                        output.connector = Some(name.clone());
                        output.name = name;
                        // The protocol sends the name once, before the first
                        // `wl_output.done`, which republishes anyway. This only
                        // matters for a compositor that sends it out of order,
                        // after the output settled, so a consumer matching on
                        // `connector` is not left with `None`.
                        monitors_dirty = true;
                    }
                }
                RawEvent::OutputDone { output } => {
                    if let Some(output) = self.output_mut(output) {
                        output.settled = true;
                        monitors_dirty = true;
                    }
                }
                // Both arms mark the monitor list dirty. On a version-3
                // manager that is belt and braces — the protocol requires a
                // `wl_output.done` after the `xdg_output` burst, and that is
                // what settles the output. On version 1 and 2 it is the only
                // thing that works: those send `zxdg_output_v1.done` instead,
                // which this backend does not listen for (it would be a second
                // settle signal that could disagree with the first), so without
                // this the monitor list would keep the pre-`xdg_output`
                // fallback for the whole session and every fractional scale
                // would read as an integer.
                RawEvent::XdgOutputPosition { xdg_output, x, y } => {
                    if let Some(output) = self.output_by_xdg(xdg_output) {
                        output.logical_x = x;
                        output.logical_y = y;
                        monitors_dirty = true;
                    }
                }
                RawEvent::XdgOutputSize {
                    xdg_output,
                    width,
                    height,
                } => {
                    if let Some(output) = self.output_by_xdg(xdg_output) {
                        output.logical_width = width;
                        output.logical_height = height;
                        monitors_dirty = true;
                    }
                }
                // The fallback for a `wl_output` older than version 4: it fills
                // only a connector that `wl_output.name` has not, and a later
                // `wl_output.name` replaces it.
                RawEvent::XdgOutputName { xdg_output, name } => {
                    if let Some(output) = self
                        .output_by_xdg(xdg_output)
                        .filter(|output| output.connector.is_none() && !name.is_empty())
                    {
                        output.connector = Some(name.clone());
                        output.name = name;
                        monitors_dirty = true;
                    }
                }
                RawEvent::SurfaceEnter { surface, output } => {
                    self.surface_output_changed(surface, output, true);
                }
                RawEvent::SurfaceLeave { surface, output } => {
                    self.surface_output_changed(surface, output, false);
                }
                RawEvent::FrameDone { callback } => self.frame_done(callback),
                RawEvent::ToplevelConfigure {
                    toplevel,
                    width,
                    height,
                    states,
                } => {
                    let Some(id) = self.window_by_proxy(toplevel, |w| w.toplevel as usize) else {
                        continue;
                    };
                    let Ok(window) = self.window_mut(id) else {
                        continue;
                    };
                    // `0 × 0` means "you choose" — the usual content of a first
                    // configure, and the single biggest difference from what
                    // `HeadlessShell` models.
                    window.pending.size = (width > 0 && height > 0)
                        .then(|| LogicalSize::new(f64::from(width), f64::from(height)));
                    window.pending.states = states;
                }
                RawEvent::XdgSurfaceConfigure {
                    xdg_surface,
                    serial,
                } => {
                    if let Some(id) = self.window_by_proxy(xdg_surface, |w| w.xdg_surface as usize)
                    {
                        self.apply_configure(id, serial);
                    }
                }
                RawEvent::LayerConfigure {
                    layer_surface,
                    serial,
                    width,
                    height,
                } => self.layer_configured(layer_surface, serial, width, height),
                RawEvent::PopupConfigure {
                    popup,
                    width,
                    height,
                } => {
                    if let Some(id) = self.window_by_proxy(popup, |w| w.popup as usize)
                        && let Ok(window) = self.window_mut(id)
                    {
                        window.pending.size = (width > 0 && height > 0)
                            .then(|| LogicalSize::new(f64::from(width), f64::from(height)));
                    }
                }
                RawEvent::PopupDone { popup } => {
                    if let Some(id) = self.window_by_proxy(popup, |w| w.popup as usize) {
                        self.close_requested(id);
                    }
                }
                RawEvent::ToplevelClose { toplevel } => {
                    if let Some(id) = self.window_by_proxy(toplevel, |w| w.toplevel as usize) {
                        self.close_requested(id);
                    }
                }
                RawEvent::LayerClosed { layer_surface } => {
                    if let Some(id) =
                        self.window_by_proxy(layer_surface, |w| w.layer_surface as usize)
                    {
                        self.close_requested(id);
                    }
                }
                RawEvent::DecorationConfigure { decoration, mode } => {
                    self.decoration_configured(decoration, mode);
                }
                RawEvent::PreferredScale { object, scale } => {
                    self.preferred_scale_changed(object, scale);
                }
                RawEvent::SeatCapabilities { seat, capabilities } => {
                    self.seat_capabilities_changed(seat, capabilities);
                }
                RawEvent::DmabufMainDevice { feedback, device } => {
                    self.dmabuf_main_device(feedback, device);
                }
                RawEvent::DmabufDone { feedback } => self.dmabuf_done(feedback),
                event @ (RawEvent::DataOffer { .. }
                | RawEvent::OfferMime { .. }
                | RawEvent::Selection { .. }
                | RawEvent::DragEnter { .. }
                | RawEvent::DragLeave { .. }
                | RawEvent::DragMotion { .. }
                | RawEvent::DragDrop { .. }
                | RawEvent::SourceSend { .. }
                | RawEvent::SourceCancelled { .. }) => self.process_data(event),
                RawEvent::TextInput { text_input, event } => {
                    self.text_input_event(text_input, event);
                }
                // `activation_token` takes its token's answer out of the queue
                // before returning, and destroys the token, so one here
                // belongs to no request.
                RawEvent::ActivationDone { .. } => {}
                other => self.process_input(other),
            }
        }
        self.ensure_xdg_outputs();
        self.ensure_data_devices();
        self.ensure_text_inputs();
        self.ensure_cursor_shapes();
        if monitors_dirty {
            self.republish_monitors();
        }
        // A compositor is not obliged to end a burst with a `wl_pointer.frame`
        // before the socket goes quiet — and a version-4 pointer has no frame
        // event at all. Flushing here as well means a motion is never held back
        // to the next pump.
        self.flush_pointer_frames();
    }

    /// The compositor asked for a window to go: an `xdg_toplevel.close`, a
    /// layer surface's `closed`, or a panel's monitor being removed.
    ///
    /// One request until it is answered: a panel whose output is unplugged is
    /// told by the compositor and by the monitor list, and a consumer must see
    /// one question, not two.
    fn close_requested(&mut self, id: WindowId) {
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        if window.close_pending {
            return;
        }
        window.close_pending = true;
        self.queue
            .push_back(ShellEvent::CloseRequested { window: id });
    }

    /// The window a key typed into `focused` belongs to: its innermost open
    /// [grabbing](crate::PopupInput::Grab) popup, or `focused` itself.
    ///
    /// An `xdg_popup` grab need not move keyboard focus: the protocol leaves
    /// the compositor free to keep `wl_keyboard` on the toplevel.
    /// `PopupInput::Grab` promises the popup the keyboard while it is open,
    /// so the routing is done here, whichever surface the compositor
    /// focused.
    fn keyboard_target(&self, focused: WindowId) -> WindowId {
        let mut target = focused;
        while let Some(child) = self
            .windows
            .iter()
            .filter(|(_, state)| {
                state.parent == Some(target) && state.popup_input == Some(crate::PopupInput::Grab)
            })
            .map(|(handle, _)| handle.cast())
            .last()
        {
            target = child;
        }
        target
    }

    fn output_by_xdg(&mut self, xdg: usize) -> Option<&mut Output> {
        self.outputs
            .iter_mut()
            .find(|output| output.xdg as usize == xdg)
    }

    // -----------------------------------------------------------------------
    // Scale, configure, cursor, constraints
    // -----------------------------------------------------------------------

    /// The monitor a surface is on, when there is exactly one answer.
    ///
    /// `entered` is a list of `wl_output` **proxies** — what
    /// `wl_surface.enter` carries — not indices into
    /// [`outputs`](Self::outputs).
    ///
    /// `None` when the surface is on no output (not mapped yet) or on more
    /// than one (straddling two displays): both are "the backend cannot say
    /// which", which is a different statement from a *request* that did not
    /// care. See [`DisplayMode::satisfied_by`].
    fn monitor_of(&self, entered: &[usize]) -> Option<MonitorId> {
        let [only] = entered else {
            return None;
        };
        self.outputs
            .iter()
            .find(|output| output.proxy == *only)
            .map(|output| output.id)
    }

    fn surface_output_changed(&mut self, surface: usize, output: usize, entered: bool) {
        let Some(id) = self.window_by_proxy(surface, |w| w.surface as usize) else {
            return;
        };
        // The scale of an output the surface is on, resolved before the
        // borrow of the window.
        let scales: Vec<(usize, i32)> = self
            .outputs
            .iter()
            .map(|output| (output.proxy, output.scale))
            .collect();
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        if entered {
            if !window.outputs.contains(&output) {
                window.outputs.push(output);
            }
        } else {
            window.outputs.retain(|candidate| *candidate != output);
        }
        // **A surface can change output without being reconfigured.** A window
        // fullscreened onto another monitor is configured at the new size
        // first; the `wl_surface.enter` for the monitor it landed on arrives
        // afterwards, and no further configure follows it. So the effective
        // mode's monitor is refreshed here as well as in `apply_configure`, or
        // it would be whatever the surface was on at the last configure —
        // which for the move that matters is the monitor it came *from*.
        let entered = window.outputs.clone();
        let monitor = self.monitor_of(&entered);
        if let Ok(window) = self.window_mut(id)
            && let Some(config) = window.configuration.as_mut()
            && config.mode.is_borderless()
        {
            config.mode = DisplayMode::Borderless { monitor };
        }
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        // Without `fractional-scale-v1` the only correct integer scale for a
        // surface spanning several outputs is the largest of them: anything
        // smaller is visibly blurry on the sharpest one.
        let scale = window
            .outputs
            .iter()
            .filter_map(|proxy| {
                scales
                    .iter()
                    .find(|(candidate, _)| candidate == proxy)
                    .map(|(_, scale)| *scale)
            })
            .max()
            .unwrap_or(1)
            .max(1);
        if scale == window.scale {
            return;
        }
        window.scale = scale;
        // `wl_surface.set_buffer_scale` and a `wp_viewport` destination are two
        // ways of saying the same thing, and the viewporter protocol forbids
        // using both. When the compositor is driving the scale fractionally,
        // the viewport is the one in effect — from the start, not only once
        // `preferred_scale` has arrived: a buffer scale set before it stayed
        // set, and a strict compositor refuses a buffer whose size is not a
        // multiple of it, which an odd width at 1.5 is.
        //
        // A window presenting through its hook sends it with the frame drawn at
        // the new scale, which `rescale` owes it: sent now, the next commit —
        // perhaps a frame still at the old scale — would apply it to a buffer
        // of the old size, the wrong size on screen and, at an odd size, one a
        // strict compositor refuses.
        let mut buffer_scale = None;
        if !window.is_fractional() {
            let mut shared = window.present.lock();
            // What a given-up window owed goes first, its older buffer scale
            // among it, so the one set here is the one in effect. It is
            // committed with the next commit, which `rescale` below makes or
            // leaves to the window's next frame.
            let settled = shared.settle_given_up();
            let owe = window.configuration.is_some() && shared.presenting();
            drop(shared);
            // SAFETY: the window's own live proxies, on the shell's thread.
            unsafe { present::send_settled(&window.proxies(), settled) };
            if owe {
                buffer_scale = Some(scale);
            } else {
                window.present.lock().owed.scale_sent(scale);
                let surface_proxy = window.surface;
                // SAFETY: the surface is live and `set_buffer_scale` takes one
                // int.
                unsafe { wl_surface::set_buffer_scale(surface_proxy, scale) };
            }
        }
        self.rescale(id, buffer_scale);
    }

    /// A `wp_fractional_scale_v1.preferred_scale`.
    fn preferred_scale_changed(&mut self, object: usize, scale: u32) {
        let Some(id) = self.window_by_proxy(object, |w| w.fractional_scale as usize) else {
            return;
        };
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        if window.preferred_scale == Some(scale) {
            return;
        }
        window.preferred_scale = Some(scale);
        self.rescale(id, None);
    }

    /// Republishes a window's configuration after its scale changed.
    ///
    /// `buffer_scale` is the integer scale [`surface_output_changed`] left for
    /// this to owe, which only a window presenting through its hook has.
    ///
    /// [`surface_output_changed`]: Self::surface_output_changed
    fn rescale(&mut self, id: WindowId, buffer_scale: Option<i32>) {
        let Ok(window) = self.window_mut(id) else {
            return;
        };
        let surface = window.surface;
        let Some(config) = window
            .configuration
            .filter(|config| (config.scale_factor - window.scale_factor()).abs() >= f64::EPSILON)
        else {
            // Not configured yet, where the scale folds into the first
            // configure rather than being announced on its own, or no change.
            // A buffer scale left for this goes now: nothing waits to carry it.
            // Reached with one when the compositor offers fractional scaling
            // but no viewporter: the factor follows `preferred_scale` there,
            // so an integer scale change alone does not move it.
            if let Some(scale) = buffer_scale {
                window.present.lock().owed.scale_sent(scale);
                // SAFETY: the surface is live and `set_buffer_scale` takes one
                // int.
                unsafe { wl_surface::set_buffer_scale(surface, scale) };
            }
            return;
        };
        let scale_factor = window.scale_factor();
        let present = Arc::clone(&window.present);
        let mut shared = present.lock();
        let settled = shared.settle_given_up();
        // A panel request waiting for its frame is the size the caller was
        // told, and stays it at the new scale.
        let logical = shared.owed.logical_for(window.logical_size());
        let size = logical.to_physical(scale_factor);
        window.configuration = Some(WindowConfiguration {
            size,
            scale_factor,
            mode: config.mode,
        });
        // Presenting through its hook on screen, the destination and the
        // buffer scale go with the frame drawn at the new scale, for
        // `apply_configure`'s reason; otherwise they go now, with whatever was
        // owed, and on screen the commit is left to the caller's next frame.
        let presenting = shared.presenting();
        let now = shared.owed.rescale(
            owed::Geometry { size, logical },
            buffer_scale,
            owed::WindowFacts {
                presenting,
                on_screen: !window.outputs.is_empty(),
                ..owed::WindowFacts::default()
            },
        );
        drop(shared);
        // SAFETY: the window's own live proxies, on the shell's thread; what
        // a given-up window owed goes ahead of what supersedes it, and rides
        // the same commit, or the window's next frame where this leaves it
        // to one.
        unsafe {
            present::send_settled(&window.proxies(), settled);
            if let Some(now) = now {
                present::send_now(&window.proxies(), now);
            }
        }
        self.queue.push_back(ShellEvent::ScaleFactorChanged {
            window: id,
            scale_factor,
            size,
        });
        self.conn.flush();
    }

    /// Completes a configure: acknowledge it, publish the new configuration,
    /// and commit.
    ///
    /// For either role. A layer surface has no states, so it is always
    /// [`DisplayMode::Windowed`], and its focus comes from `wl_keyboard`
    /// alone.
    ///
    /// **A configure that resizes a surface on screen is not committed here.**
    /// Its buffer is the old size, and a commit now would apply the new
    /// viewport destination to it, so the compositor would show the last frame
    /// squeezed or stretched into the new rectangle until a frame of that size
    /// arrived — lyr's shrinking menu, for up to 1.6 s on a nested Hyprland.
    /// For a window presenting through its hook, the acknowledgement and the
    /// destination are not even sent: they are owed to the frame drawn at the
    /// new size (see [`owed`]), so a frame still at the old size cannot carry
    /// them. For any other window they are sent and left uncommitted, for the
    /// caller's own next commit. A surface on no output has no buffer to
    /// distort, and a configure that fits the buffer on screen changes no
    /// geometry, so both are committed at once.
    fn apply_configure(&mut self, id: WindowId, serial: u32) {
        // **Which monitor a fullscreen surface ended up on is observable, even
        // though asking for one is only a hint.** `wl_surface.enter` names the
        // outputs the surface is on, and a fullscreen surface is on exactly
        // one — so the *answer* can name a monitor where the *request* could
        // only suggest it. Without this a request for `Borderless { monitor:
        // Some(second) }` was answered `Borderless { monitor: None }` and
        // `mode_request_honoured` said no, for a window covering exactly the
        // monitor that was asked for.
        //
        // Exactly one, deliberately: a surface straddling two outputs has no
        // single answer, and `None` there means "the backend cannot say", which
        // is what it is. See `DisplayMode::satisfied_by` for how the two
        // meanings of `None` differ.
        let on = {
            let Ok(window) = self.window(id) else {
                return;
            };
            self.monitor_of(window.outputs.as_slice())
        };
        let Ok(window) = self.window_mut(id) else {
            return;
        };

        let fullscreen = window
            .pending
            .states
            .contains(&xdg_toplevel::state::FULLSCREEN);
        let mode = if fullscreen {
            DisplayMode::Borderless { monitor: on }
        } else {
            DisplayMode::Windowed
        };
        let scale_factor = window.scale_factor();
        let present = Arc::clone(&window.present);
        let mut shared = present.lock();
        let settled = shared.settle_given_up();
        let on_screen = !window.outputs.is_empty();
        let presenting = shared.presenting();
        // Constraints are hints the compositor may ignore, so they are applied
        // here too — the same thing `SizeConstraints::apply` does for
        // `HeadlessShell`, and the reason the seam has no "effective
        // constraints".
        let configured = window.logical_size();
        #[cfg(feature = "wayland-e2e")]
        e2e::record_configure(
            window.surface,
            window
                .requested_constraints
                .apply(configured.to_physical(scale_factor), scale_factor),
        );
        let logical = if presenting && on_screen {
            shared.owed.logical_for(configured)
        } else {
            configured
        };
        let size = window
            .requested_constraints
            .apply(logical.to_physical(scale_factor), scale_factor);
        let config = WindowConfiguration {
            size,
            scale_factor,
            mode,
        };
        let changed = window.configuration != Some(config);
        let scale_changed = window
            .configuration
            .is_some_and(|previous| previous.scale_factor != scale_factor);
        let resized = window
            .configuration
            .is_some_and(|previous| previous.size != size || previous.scale_factor != scale_factor);
        window.configuration = Some(config);
        // `xdg_toplevel.state.activated` is a focus signal a compositor sets
        // even before a `wl_seat` has a keyboard. Compare against the previous
        // value rather than emitting on every configure: a compositor restates
        // the full state set every time.
        let focused = window
            .pending
            .states
            .contains(&xdg_toplevel::state::ACTIVATED);
        let toplevel = window.toplevel;
        let proxies = window.proxies();

        // What this configure does on the wire: nothing yet, owed to the frame
        // at its size, or acknowledged now with everything older; see
        // `Owed::configure`.
        let now = shared.owed.configure(
            serial,
            owed::Geometry { size, logical },
            owed::WindowFacts {
                presenting,
                on_screen,
                scale_changed,
                resized,
            },
        );
        drop(shared);
        // SAFETY: the window's own live proxies, on the shell's thread; the
        // configure came from whichever of the two role objects is not null,
        // which is the one `send_now` acknowledges on. What a given-up window
        // owed goes ahead of this configure's acknowledgement, which a
        // given-up window always has, and rides its commit, or the window's
        // next frame where a resize on screen leaves the commit to one.
        unsafe { present::send_settled(&proxies, settled) };
        if let Some(now) = now {
            // SAFETY: as above.
            unsafe { present::send_now(&proxies, now) };
            self.conn.flush();
        }

        if changed {
            if scale_changed {
                self.queue.push_back(ShellEvent::ScaleFactorChanged {
                    window: id,
                    scale_factor,
                    size,
                });
            }
            self.queue.push_back(ShellEvent::Resized {
                window: id,
                size,
                scale_factor,
            });
        }
        // `activated` is a toplevel state. A layer surface or a popup has none,
        // and reading its empty set as "not activated" would undo the focus
        // its `wl_keyboard.enter` gave it on every configure.
        if !toplevel.is_null() {
            self.set_focus(id, focused);
        }
    }

    /// Sends what a window given up as presenting through its hook — called
    /// off the shell's thread, or with no hook left — still owed, committed;
    /// see [`present`].
    fn settle_given_up_windows(&mut self) {
        let settled: Vec<*mut WlProxy> = self
            .windows
            .iter()
            .filter(|(_, window)| window.present.settle_given_up())
            .map(|(_, window)| window.surface)
            .collect();
        if settled.is_empty() {
            return;
        }
        for surface in settled {
            // SAFETY: the surface of a live window.
            unsafe { wl_surface::commit(surface) };
        }
        self.conn.flush();
    }

    /// Sends the cursor a window asked for on a seat that has just entered it.
    ///
    /// A shape needs the seat's `cursor-shape-v1` device; see
    /// [`Shell::set_cursor`].
    fn apply_cursor(&mut self, index: usize, window: WindowId) {
        let Ok(state) = self.window(window) else {
            return;
        };
        // Never set: the compositor's own cursor stays.
        let Some(cursor) = state.cursor else {
            return;
        };
        let seat = &self.seats[index];
        let (pointer, device, serial) = (seat.pointer, seat.cursor_shape, seat.enter_serial);
        if pointer.is_null() {
            return;
        }
        match cursor {
            // SAFETY: the pointer is live and a null surface argument is the
            // documented way to say "no cursor" in core Wayland.
            None => unsafe { wl_pointer::set_cursor(pointer, serial, ptr::null_mut(), 0, 0) },
            Some(icon) if !device.is_null() => {
                // SAFETY: the device is live, made from this seat's pointer,
                // and `shape_of` only names entries the bound version has.
                unsafe {
                    wp_cursor_shape_device_v1::set_shape(
                        device,
                        serial,
                        cursor_shape::shape_of(icon),
                    );
                }
            }
            // No device: `CURSOR_SHAPE` is clear, and the compositor's cursor
            // stays until the next `wl_pointer.enter` resets it.
            Some(_) => return,
        }
        self.conn.flush();
    }

    /// Rebuilds every window's pointer constraint against the current seats.
    ///
    /// Called when a mode changes and when a seat gains a pointer, because a
    /// constraint is a per-`(surface, pointer)` object and a pointer that did
    /// not exist yet could not have one.
    fn reapply_constraints(&mut self) {
        let windows: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, window)| window.pointer_mode.is_captured())
            .map(|(handle, _)| handle.cast())
            .collect();
        for window in windows {
            let mode = self
                .window(window)
                .map_or(PointerMode::Free, |w| w.pointer_mode);
            self.rebuild_constraint(window, mode);
        }
    }

    /// Destroys and recreates one window's constraints for `mode`.
    fn rebuild_constraint(&mut self, window: WindowId, mode: PointerMode) {
        let existing = match self.window_mut(window) {
            Ok(state) => {
                state.pointer_mode = mode;
                core::mem::take(&mut state.constraints)
            }
            Err(_) => return,
        };
        for (_, proxy) in existing {
            // SAFETY: each proxy is a live constraint object created below, and
            // the two interfaces share one destructor — see
            // `constraint_destructor`.
            unsafe { self.conn.release(proxy, constraint_destructor()) };
        }
        if mode == PointerMode::Free || self.conn.pointer_constraints.is_null() {
            self.conn.flush();
            return;
        }
        let Ok(surface) = self.window(window).map(|state| state.surface) else {
            return;
        };
        let manager = self.conn.pointer_constraints;
        let pointers: Vec<*mut WlProxy> = self
            .seats
            .iter()
            .map(|seat| seat.pointer)
            .filter(|pointer| !pointer.is_null())
            .collect();
        let mut created = Vec::with_capacity(pointers.len());
        for pointer in pointers {
            // A null region means "the whole surface", and `persistent` means
            // the constraint reactivates whenever the compositor is willing
            // again — the behaviour a game wants across an alt-tab, rather than
            // a one-shot that silently never comes back.
            // SAFETY: the manager, surface and pointer are all live on this
            // connection; a null region is the protocol's own "entire surface".
            let proxy = unsafe {
                match mode {
                    PointerMode::Locked => zwp_pointer_constraints_v1::lock_pointer(
                        manager,
                        surface,
                        pointer,
                        ptr::null_mut(),
                        zwp_pointer_constraints_v1::lifetime::PERSISTENT,
                    ),
                    _ => zwp_pointer_constraints_v1::confine_pointer(
                        manager,
                        surface,
                        pointer,
                        ptr::null_mut(),
                        zwp_pointer_constraints_v1::lifetime::PERSISTENT,
                    ),
                }
            };
            // The `locked`/`unlocked` and `confined`/`unconfined` events say
            // whether the constraint is currently active. Nothing in the seam
            // reports that — `WindowState::pointer_mode` is what was asked for
            // — so they are swallowed rather than left to warn.
            self.conn.watch(proxy, ObjectKind::Ignored);
            created.push((pointer as usize, proxy));
        }
        if let Ok(state) = self.window_mut(window) {
            state.constraints = created;
        }
        self.conn.flush();
    }

    /// Destroys the constraints that name a seat's pointer, because it is going
    /// away.
    ///
    /// Sent as the protocol destructor and sent **first**, before the
    /// `wl_pointer` itself is released: a constraint whose proxy is merely
    /// freed client-side leaves the server-side object alive for the rest of
    /// the session, and on a compositor that keys the lock off the object
    /// rather than the pointer that is a pointer that never comes back.
    ///
    /// Only this seat's constraints go — another seat's mouse is still plugged
    /// in and still locked. The windows keep their
    /// [`PointerMode`], so
    /// [`add_pointer`](Self::add_pointer) restores this seat's when a pointer
    /// reappears.
    fn drop_window_constraints_for_seat(&mut self, index: usize) {
        let pointer = self.seats[index].pointer as usize;
        let windows: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, window)| {
                window
                    .constraints
                    .iter()
                    .any(|(owner, _)| *owner == pointer)
            })
            .map(|(handle, _)| handle.cast())
            .collect();
        for window in windows {
            let doomed: Vec<*mut WlProxy> = match self.window_mut(window) {
                Ok(state) => {
                    let (mine, theirs) = state
                        .constraints
                        .iter()
                        .partition::<Vec<_>, _>(|(owner, _)| *owner == pointer);
                    state.constraints = theirs;
                    mine.into_iter().map(|(_, proxy)| proxy).collect()
                }
                Err(_) => continue,
            };
            for proxy in doomed {
                // SAFETY: each is a live constraint object created by
                // `rebuild_constraint`, destroyed exactly once.
                unsafe { self.conn.release(proxy, constraint_destructor()) };
            }
        }
        self.conn.flush();
    }

    /// What every new window gets once it is in the table: its AT-SPI
    /// adapter, behind the `accesskit` feature.
    fn opened(&mut self, window: WindowId) {
        #[cfg(feature = "accesskit")]
        {
            let waker = self.waker();
            self.access.open(window, waker);
        }
        #[cfg(not(feature = "accesskit"))]
        let _ = window;
    }

    /// Tears one window's objects down, innermost first.
    fn destroy_objects(&mut self, id: WindowId, window: &WlWindow) {
        // First, so no hook sends on a proxy released below.
        retire_present(window);
        #[cfg(feature = "wayland-e2e")]
        e2e::forget(window.surface, id);
        for (_, proxy) in &window.constraints {
            // SAFETY: each is a live constraint object; see `rebuild_constraint`.
            unsafe { self.conn.release(*proxy, constraint_destructor()) };
        }
        // SAFETY: each proxy is live and each destructor is its own interface's.
        unsafe {
            self.conn
                .release(window.decoration, zxdg_toplevel_decoration_v1::destroy);
            self.conn
                .release(window.fractional_scale, wp_fractional_scale_v1::destroy);
            self.conn.release(window.viewport, wp_viewport::destroy);
        }
        // An unanswered frame request goes with its window, and is never
        // answered: the seam promises no `FrameReady` for a destroyed window.
        // `wl_callback` has no destructor request, so this is client-side.
        self.conn.destroy(window.frame_callback);
        // Protocol destructors, not client-side frees: a `wl_surface` the
        // compositor was never told about stays on screen, with its last
        // buffer, until the connection closes. Order matters: the role object
        // before `xdg_surface` before `wl_surface`. Destroying a `wl_surface`
        // that still has a role object is a protocol error and disconnects the
        // client, and so is destroying an `xdg_toplevel` before its decoration,
        // which went above.
        // SAFETY: each proxy is null or live, and each destructor is its own
        // interface's.
        unsafe {
            self.conn
                .release(window.layer_surface, zwlr_layer_surface_v1::destroy);
            self.conn.release(window.popup, xdg_popup::destroy);
            self.conn.release(window.toplevel, xdg_toplevel::destroy);
            self.conn.release(window.xdg_surface, xdg_surface::destroy);
            self.conn.release(window.surface, wl_surface::destroy);
        }
        // A seat pointing at a window that no longer exists would keep
        // reporting motion into a stale handle. Only *this* window's focus is
        // cleared: destroying one window must not make a seat forget that it is
        // pointing at another.
        // A transfer whose answer names a window that no longer exists would
        // deliver an event with a stale handle, which the seam forbids. The
        // descriptors close with the transfer, and a drop's offer — which
        // nothing else owns once the drag became a transfer — is destroyed
        // rather than leaked.
        let doomed: Vec<usize> = self
            .transfers
            .iter()
            .filter(|transfer| transfer.delivery.window() == id)
            .filter_map(|transfer| transfer.delivery.drop_offer())
            .collect();
        self.transfers
            .retain(|transfer| transfer.delivery.window() != id);
        for offer in doomed {
            self.destroy_offer(&data::Offer::new(offer as *mut WlProxy));
        }
        let drags: Vec<data::Offer> = self
            .seats
            .iter_mut()
            .filter_map(|seat| {
                let device = seat.data.as_mut()?;
                let over_this_window = device
                    .drag
                    .as_ref()
                    .is_some_and(|drag| drag.window == Some(id));
                over_this_window.then(|| device.drag.take()).flatten()
            })
            .map(|drag| drag.offer)
            .collect();
        for offer in &drags {
            self.destroy_offer(offer);
        }
        for seat in &mut self.seats {
            if seat.pointer_focus == Some(id) {
                seat.pointer_focus = None;
                seat.frame = PointerFrame::default();
            }
            if seat.keyboard_focus == Some(id) {
                seat.keyboard_focus = None;
                seat.held.clear();
            }
            if seat.repeat.key.is_some_and(|key| key.window == id) {
                seat.repeat.key = None;
            }
        }
        self.forget_text_input_focus(id);
        self.conn.flush();
    }
}

/// The destructor request shared by both constraint interfaces.
///
/// `zwp_locked_pointer_v1.destroy` and `zwp_confined_pointer_v1.destroy` are
/// opcode 0 on both interfaces, take no arguments, and are the only requests
/// this backend ever sends on either — so one function genuinely serves both,
/// and which of the two names it is spelled with is a documentation choice, not
/// a dispatch. Nothing here can dispatch on the kind anyway:
/// [`WlWindow::constraints`] records the pointer and the proxy, not which
/// interface the proxy is. This used to carry a
/// `let _ = zwp_confined_pointer_v1::REQ_DESTROY;` that did nothing but make
/// the call sites' "named per kind" comments look substantiated.
const fn constraint_destructor() -> unsafe fn(*mut WlProxy) {
    zwp_locked_pointer_v1::destroy
}

/// `wl_pointer.axis`'s enum as an index into a `[vertical, horizontal]` pair.
const fn axis_slot(axis: u32) -> Option<usize> {
    match axis {
        wl_pointer::axis::VERTICAL_SCROLL => Some(0),
        wl_pointer::axis::HORIZONTAL_SCROLL => Some(1),
        _ => None,
    }
}

/// A logical length as the whole number the protocols take: rounded, and
/// clamped into `0..=i32::MAX`, with a non-finite value read as zero.
#[expect(
    clippy::cast_possible_truncation,
    reason = "clamped into i32's range before the cast, and a NaN casts to 0"
)]
fn round_logical(value: f64) -> i32 {
    value.round().clamp(0.0, f64::from(i32::MAX)) as i32
}

/// Ends a window's hooks before its objects go, and frees the input region it
/// still owed.
fn retire_present(window: &WlWindow) {
    if let Some(present::Region(region)) = window.present.retire().input_region
        && !region.is_null()
    {
        // SAFETY: a region `set_input_region` made on this connection and
        // nothing else holds, now that the hooks are retired.
        unsafe { wl_region::destroy(region) };
    }
}

/// Sets a viewport's destination to a logical size, if there is a viewport.
///
/// # Safety
///
/// `viewport` must be null or a live `wp_viewport`.
unsafe fn set_viewport(viewport: *mut WlProxy, logical: LogicalSize) {
    if viewport.is_null() {
        return;
    }
    // `wp_viewport` rejects a non-positive destination with `bad_value`, and a
    // window can legitimately be asked to be zero-sized before its first real
    // configure.
    let round = |value: f64| round_logical(value).max(1);
    // SAFETY: the caller guarantees the proxy is live; both arguments are
    // positive integers, which is what the protocol requires.
    unsafe { wp_viewport::set_destination(viewport, round(logical.width), round(logical.height)) };
}

impl WaylandShell {
    /// Latches a lost connection and reports every window destroyed.
    ///
    /// The compositor took every window with it, and
    /// [`WindowDestroyed`](ShellEvent::WindowDestroyed) is what the seam says
    /// when a window goes without being asked. Without it nothing told the
    /// program: a game whose compositor died ran on with no window, spinning on
    /// a wait that returns at once, until something killed it.
    fn lose(&mut self, error: &ShellError) {
        crcbl_core::log::error!("wayland connection lost: {error}");
        self.lost = Some(error.to_string());
        let windows: Vec<WindowId> = self
            .windows
            .iter()
            .map(|(handle, _)| handle.cast())
            .collect();
        for id in windows {
            if let Some(window) = self.windows.remove(id.cast()) {
                // Nothing a hook sends reaches the compositor any more.
                retire_present(&window);
                self.orphans.push((id, window));
                #[cfg(feature = "accesskit")]
                self.access.close(id);
                self.queue
                    .push_back(ShellEvent::WindowDestroyed { window: id });
            }
        }
    }
}

impl Drop for WaylandShell {
    fn drop(&mut self) {
        // Nothing reaches a compositor from here — libwayland sends no request
        // once the display holds an error — so the popups-first order below
        // has nothing to protect, and these go in any order.
        for (id, window) in std::mem::take(&mut self.orphans) {
            self.destroy_objects(id, &window);
        }
        // Popups before the windows they belong to, at every depth: a surface
        // destroyed under a live popup is a protocol error. Each pass takes
        // the windows nothing names as a parent.
        while !self.windows.is_empty() {
            let leaves: Vec<WindowId> = self
                .windows
                .iter()
                .filter(|(handle, _)| {
                    let id: WindowId = handle.cast();
                    !self
                        .windows
                        .iter()
                        .any(|(_, window)| window.parent == Some(id))
                })
                .map(|(handle, _)| handle.cast())
                .collect();
            for id in leaves {
                if let Some(window) = self.windows.remove(id.cast()) {
                    self.destroy_objects(id, &window);
                }
            }
        }
        for index in (0..self.seats.len()).rev() {
            self.remove_seat(index);
        }
        let outputs: Vec<(*mut WlProxy, *mut WlProxy)> = self
            .outputs
            .iter()
            .map(|output| (output.xdg, output.proxy as *mut WlProxy))
            .collect();
        for (xdg, output) in outputs {
            // SAFETY: both proxies are live and each destructor is its own
            // interface's; see the hotplug path for why these are protocol
            // destructors rather than `Conn::destroy`.
            unsafe {
                self.conn.release(xdg, zxdg_output_v1::destroy);
                self.conn.release_since(output, 3, wl_output::release);
            }
        }
        self.remove_dmabuf_feedback();
        let globals = [
            self.conn.dmabuf,
            self.conn.activation,
            self.conn.cursor_shape_manager,
            self.conn.layer_shell,
            self.conn.data_device_manager,
            self.conn.pointer_constraints,
            self.conn.relative_pointer_manager,
            self.conn.fractional_scale_manager,
            self.conn.viewporter,
            self.conn.decoration_manager,
            self.conn.xdg_output_manager,
            self.conn.wm_base,
            self.conn.compositor,
            self.conn.registry,
        ];
        for global in globals {
            self.conn.destroy(global);
        }
        self.conn.flush();
        // The display itself closes when `conn` drops, after this: no proxy
        // on it survives — every window, seat and output was destroyed above,
        // and the globals with them.
        // SAFETY: `sink` came from `Box::into_raw` in `open`, is freed exactly
        // once here, and no proxy that could dispatch into it is alive.
        drop(unsafe { Box::from_raw(self.conn.sink) });
    }
}

impl Shell for WaylandShell {
    fn backend(&self) -> ShellBackend {
        ShellBackend::Wayland
    }

    /// What the compositor and this build between them can actually do.
    ///
    /// Latched at connection time by [`latch_caps`](Self::latch_caps) — a bit
    /// here is a promise to every consumer that checked it at startup, so it
    /// never changes afterwards even though a Wayland global can appear
    /// mid-session.
    ///
    /// Two bits are absent permanently rather than pending:
    ///
    /// * [`POINTER_WARP`](ShellCaps::POINTER_WARP) — Wayland has no request to
    ///   move the cursor and will not grow one, because a client that can move
    ///   the cursor can spoof clicks.
    /// * [`WINDOW_POSITION`](ShellCaps::WINDOW_POSITION) — `xdg_output` now
    ///   gives a real *monitor* layout, but the bit is about *windows*, and a
    ///   Wayland client is neither told where its window is nor allowed to ask
    ///   to be moved. `xdg-shell` has no equivalent of `XMoveWindow` by design.
    ///
    /// [`ASPECT_HINT_HONORED`](ShellCaps::ASPECT_HINT_HONORED) is also absent
    /// permanently: `xdg_toplevel` has min and max size and no aspect hint, so
    /// the renderer letterboxes.
    ///
    /// [`CLIPBOARD`](ShellCaps::CLIPBOARD) and
    /// [`DRAG_DROP`](ShellCaps::DRAG_DROP) are one bit's worth of information
    /// on this platform — both come from `wl_data_device_manager` — and are
    /// set together or not at all.
    fn caps(&self) -> ShellCaps {
        self.caps
    }

    fn create_window(&mut self, desc: &WindowDesc<'_>) -> Result<WindowId, ShellError> {
        crate::role::check(desc, self.caps(), self.backend(), |monitor| {
            self.monitor(monitor).is_some()
        })?;
        let panel = match desc.role {
            WindowRole::Toplevel => None,
            WindowRole::Panel(panel) => Some(panel),
            WindowRole::Popup(popup) => return self.create_popup(desc, &popup),
        };
        if let DisplayMode::Borderless {
            monitor: Some(monitor),
        } = desc.mode
            && self.monitor(monitor).is_none()
        {
            return Err(ShellError::NoSuchMonitor(monitor.0));
        }
        let title = CString::new(desc.title)
            .map_err(|_| ShellError::InvalidDescriptor("title contains a NUL byte".to_string()))?;
        let app_id = CString::new(desc.app_id)
            .map_err(|_| ShellError::InvalidDescriptor("app_id contains a NUL byte".to_string()))?;
        let namespace = match panel {
            Some(panel) if !panel.namespace.is_empty() => {
                CString::new(panel.namespace).map_err(|_| {
                    ShellError::InvalidDescriptor("namespace contains a NUL byte".to_string())
                })?
            }
            _ => app_id.clone(),
        };

        // `open` refuses a compositor that has neither, but a global can also
        // be **withdrawn** mid-session — see
        // [`withdraw_singleton`](Self::withdraw_singleton). Marshalling a
        // request on a null proxy is a segfault inside libwayland, so the
        // globals this window is built out of are read for null here rather
        // than assumed. A panel's is checked where it is made.
        if self.conn.compositor.is_null() {
            return Err(ShellError::WindowCreation(
                "the compositor withdrew wl_compositor".to_string(),
            ));
        }
        if panel.is_none() && self.conn.wm_base.is_null() {
            return Err(ShellError::WindowCreation(
                "the compositor withdrew xdg_wm_base".to_string(),
            ));
        }
        // SAFETY: `compositor` was just checked non-null.
        let surface = unsafe { wl_compositor::create_surface(self.conn.compositor) };
        if surface.is_null() {
            return Err(ShellError::WindowCreation(
                "wl_compositor.create_surface failed".to_string(),
            ));
        }
        let roles = match panel {
            Some(panel) => self
                .create_layer_surface(surface, &panel, &namespace, desc.size)
                .map(|layer| (ptr::null_mut(), ptr::null_mut(), layer)),
            // SAFETY: `wm_base` was checked non-null above, and `surface` was
            // just created with no role.
            None => unsafe { self.create_toplevel(surface) }
                .map(|(xdg, toplevel)| (xdg, toplevel, ptr::null_mut())),
        };
        let (xdg, toplevel, layer_surface) = match roles {
            Ok(roles) => roles,
            Err(error) => {
                // SAFETY: `surface` is live and has no role object, so its own
                // destructor is the whole of it.
                unsafe { self.conn.release(surface, wl_surface::destroy) };
                return Err(error);
            }
        };
        self.conn.watch(surface, ObjectKind::Surface);
        self.conn.watch(xdg, ObjectKind::XdgSurface);
        self.conn.watch(toplevel, ObjectKind::XdgToplevel);
        self.conn.watch(layer_surface, ObjectKind::LayerSurface);

        // Every add-on object has to exist before the initial commit:
        // `xdg-decoration` says so explicitly, and a `wp_viewport` or
        // `wp_fractional_scale_v1` created afterwards would miss the first
        // configure — which is the one a swapchain is built from.
        // SAFETY: every manager is either null (checked inside each helper) or
        // a live global, and `surface`/`toplevel` were just created. A panel
        // has no toplevel and so no decoration.
        let (decoration, fractional_scale, viewport) = unsafe {
            (
                if toplevel.is_null() {
                    ptr::null_mut()
                } else {
                    optional(self.conn.decoration_manager, |manager| {
                        zxdg_decoration_manager_v1::get_toplevel_decoration(manager, toplevel)
                    })
                },
                optional(self.conn.fractional_scale_manager, |manager| {
                    wp_fractional_scale_manager_v1::get_fractional_scale(manager, surface)
                }),
                optional(self.conn.viewporter, |manager| {
                    wp_viewporter::get_viewport(manager, surface)
                }),
            )
        };
        self.conn.watch(decoration, ObjectKind::Decoration);
        self.conn
            .watch(fractional_scale, ObjectKind::FractionalScale);
        // `wp_viewport` has no events.
        self.conn.watch(viewport, ObjectKind::Ignored);

        let fullscreen_output = match desc.mode {
            DisplayMode::Windowed => None,
            DisplayMode::Borderless { monitor } => Some(self.output_proxy_for(monitor)),
        };

        // SAFETY: every proxy above is live on this connection, and the strings
        // outlive the marshalling call.
        unsafe {
            if !toplevel.is_null() {
                xdg_toplevel::set_title(toplevel, &title);
                xdg_toplevel::set_app_id(toplevel, &app_id);
                apply_constraints(toplevel, desc.constraints, desc.resizable, desc.size);
                if let Some(output) = fullscreen_output {
                    xdg_toplevel::set_fullscreen(toplevel, output);
                }
            }
            if !decoration.is_null() {
                // Always ask for server side. The seam has no per-window
                // decoration request, the engine has no renderer to draw
                // client-side decorations with until P1, and a compositor that
                // only does CSD answers `client_side` — which is then a known
                // state in `WindowState`, not a surprise.
                zxdg_toplevel_decoration_v1::set_mode(
                    decoration,
                    zxdg_toplevel_decoration_v1::mode::SERVER_SIDE,
                );
            }
            // The initial commit with **no buffer**: xdg-shell and layer-shell
            // both require it, and it is what makes the compositor answer with
            // the first configure.
            wl_surface::commit(surface);
        }
        self.conn.flush();

        let handle: WindowId = self
            .windows
            .insert(WlWindow {
                surface,
                xdg_surface: xdg,
                toplevel,
                layer_surface,
                popup: ptr::null_mut(),
                parent: None,
                placement: None,
                popup_input: None,
                panel: panel.as_ref().map(crate::role::KeptPanel::new),
                decoration,
                fractional_scale,
                viewport,
                frame_callback: ptr::null_mut(),
                present: Arc::new(present::WlPresent::new()),
                title: desc.title.to_string(),
                requested_size: desc.size,
                requested_mode: desc.mode,
                requested_constraints: desc.constraints,
                resizable: desc.resizable,
                // Unconfigured, and it stays that way until the compositor
                // answers — a round trip away. This is the contract P0.4 was
                // shaped around and the reason it was shaped that way.
                configuration: None,
                pending: PendingConfigure::default(),
                outputs: Vec::new(),
                scale: 1,
                preferred_scale: None,
                pointer_mode: PointerMode::Free,
                constraints: Vec::new(),
                cursor: None,
                accept_drops: desc.accept_drops,
                transparent: desc.transparent,
                text_input: text_input::Field::default(),
                focused: false,
                visible: desc.visible,
                close_pending: false,
            })
            .cast();
        self.opened(handle);
        Ok(handle)
    }

    /// Destroys the window and, first, every popup that belongs to it — each
    /// with its own [`ShellEvent::WindowDestroyed`]. Destroying a surface whose
    /// popups are still alive is a protocol error, and the seam promises a
    /// popup goes with its parent.
    fn destroy_window(&mut self, window: WindowId) -> Result<(), ShellError> {
        self.window(window)?;
        let popups: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, state)| state.parent == Some(window))
            .map(|(handle, _)| handle.cast())
            .collect();
        for popup in popups {
            self.destroy_window(popup)?;
        }
        let removed = self
            .windows
            .remove(window.cast())
            .ok_or_else(|| ShellError::invalid_window(window))?;
        self.destroy_objects(window, &removed);
        #[cfg(feature = "accesskit")]
        self.access.close(window);
        self.queue.push_back(ShellEvent::WindowDestroyed { window });
        Ok(())
    }

    fn window_state(&self, window: WindowId) -> Result<WindowState, ShellError> {
        let state = self.window(window)?;
        Ok(WindowState {
            configuration: state.configuration,
            requested_mode: state.requested_mode,
            requested_constraints: state.requested_constraints,
            focused: state.focused,
            visible: state.visible,
            pointer_mode: state.pointer_mode,
            close_pending: state.close_pending,
        })
    }

    fn set_title(&mut self, window: WindowId, title: &str) -> Result<(), ShellError> {
        let encoded = CString::new(title)
            .map_err(|_| ShellError::InvalidDescriptor("title contains a NUL byte".to_string()))?;
        let state = self.window_mut(window)?;
        state.title = title.to_string();
        let toplevel = state.toplevel;
        // A panel has no title to send; the one recorded is all it has.
        if toplevel.is_null() {
            return Ok(());
        }
        // SAFETY: the toplevel is live and the string outlives the call.
        unsafe { xdg_toplevel::set_title(toplevel, &encoded) };
        self.conn.flush();
        Ok(())
    }

    /// Records the requested visibility. **Intent only, and it will stay that
    /// way until P1.**
    ///
    /// Wayland has no hide request: a surface is mapped exactly while it has a
    /// buffer. Hiding is therefore `wl_surface.attach(null)` — which this
    /// backend *could* send today — and showing is attaching a real buffer,
    /// which it cannot, because buffers are the renderer's and the renderer is
    /// P1.
    ///
    /// Implementing only the direction that works would be worse than
    /// implementing neither: `xdg-shell` says an unmapped toplevel returns to
    /// its initial state and has to redo the whole configure handshake before
    /// it can be shown again, so a window hidden through this call would be a
    /// window that can never be shown again. So this records the intent,
    /// [`WindowState::visible`] reports it — matching
    /// [`HeadlessShell`](crate::HeadlessShell) — and the pair closes when the
    /// swapchain lands.
    fn set_visible(&mut self, window: WindowId, visible: bool) -> Result<(), ShellError> {
        self.window_mut(window)?.visible = visible;
        Ok(())
    }

    fn set_mode(&mut self, window: WindowId, mode: DisplayMode) -> Result<(), ShellError> {
        let output = match mode {
            DisplayMode::Windowed => None,
            DisplayMode::Borderless { monitor } => {
                if let Some(id) = monitor
                    && self.monitor(id).is_none()
                {
                    return Err(ShellError::NoSuchMonitor(id.0));
                }
                Some(self.output_proxy_for(monitor))
            }
        };
        let state = self.window_mut(window)?;
        // Recorded immediately because we said it; the *effective* mode changes
        // only when a configure arrives, and may never match.
        state.requested_mode = mode;
        let toplevel = state.toplevel;
        let surface = state.surface;
        // A panel has no full-screen state, so the request stays one: its
        // effective mode is always windowed.
        if toplevel.is_null() {
            return Ok(());
        }
        let (settled, commit) = state.settle_for_commit();
        let proxies = state.proxies();
        // SAFETY: both proxies are live; a null output means "the compositor
        // chooses", which is the only thing a Wayland client may ask for.
        // What a given-up window owed goes ahead, committed with it.
        unsafe {
            present::send_settled(&proxies, settled);
            match output {
                Some(output) => xdg_toplevel::set_fullscreen(toplevel, output),
                None => xdg_toplevel::unset_fullscreen(toplevel),
            }
            if commit {
                wl_surface::commit(surface);
            }
        }
        self.conn.flush();
        Ok(())
    }

    fn set_constraints(
        &mut self,
        window: WindowId,
        constraints: SizeConstraints,
    ) -> Result<(), ShellError> {
        let state = self.window_mut(window)?;
        state.requested_constraints = constraints;
        let toplevel = state.toplevel;
        let surface = state.surface;
        let requested = state.requested_size;
        let resizable = state.resizable;
        // A panel's size is the layer surface's; the constraints recorded are
        // applied to each configure, as for any window.
        if toplevel.is_null() {
            return Ok(());
        }
        let (settled, commit) = state.settle_for_commit();
        let proxies = state.proxies();
        // SAFETY: both proxies are live; the sizes are plain integers. What a
        // given-up window owed goes ahead, committed with it.
        unsafe {
            present::send_settled(&proxies, settled);
            apply_constraints(toplevel, constraints, resizable, requested);
            if commit {
                wl_surface::commit(surface);
            }
        }
        self.conn.flush();
        Ok(())
    }

    fn reposition_popup(
        &mut self,
        popup: WindowId,
        anchor: crate::LogicalRect,
        size: LogicalSize,
    ) -> Result<(), ShellError> {
        self.move_popup(popup, anchor, size)
    }

    fn set_panel(
        &mut self,
        window: WindowId,
        size: LogicalSize,
        panel: &crate::PanelDesc<'_>,
    ) -> Result<(), ShellError> {
        self.reconfigure_layer_surface(window, size, panel)
    }

    fn set_text_input(
        &mut self,
        window: WindowId,
        field: Option<TextPurpose>,
    ) -> Result<(), ShellError> {
        self.enable_text_input(window, field)
    }

    /// Handed to the window's AT-SPI adapter, which keeps it only while a
    /// reader is active.
    #[cfg(feature = "accesskit")]
    fn update_accessibility(
        &mut self,
        window: WindowId,
        update: crate::accesskit::TreeUpdate,
    ) -> Result<(), ShellError> {
        self.window(window)?;
        self.access.update(window, update);
        Ok(())
    }

    fn set_text_input_area(
        &mut self,
        window: WindowId,
        area: Option<PhysicalRect>,
    ) -> Result<(), ShellError> {
        self.place_text_input(window, area)
    }

    /// `wl_surface.set_input_region`, committed at once; see [`region`]. A
    /// passthrough popup keeps the empty region it was made with.
    fn set_input_region(
        &mut self,
        window: WindowId,
        region: Option<&[PhysicalRect]>,
    ) -> Result<(), ShellError> {
        self.apply_input_region(window, region)
    }

    fn request_frame(&mut self, window: WindowId) -> Result<(), ShellError> {
        self.request_frame_callback(window)
    }

    /// The window's own; see [`present`] for what it does with what it is
    /// told.
    fn present_hook(&self, window: WindowId) -> Result<Option<crate::PresentHook>, ShellError> {
        let state = self.window(window)?;
        // The proxies go to the hook state only now, from the window: nothing
        // sends on them before a hook exists.
        state.present.attach(state.proxies());
        // A window given up off the thread is settled before the new hook
        // trusts its frames again, as the pump would settle it.
        if state.present.settle_foreign() {
            // SAFETY: the window's live surface, on the shell's thread.
            unsafe { wl_surface::commit(state.surface) };
            self.conn.flush();
        }
        let present = Arc::clone(&state.present);
        Ok(Some(crate::PresentHook::new(Arc::new(
            present::WlHook::new(present),
        ))))
    }

    fn monitors(&self) -> &[MonitorInfo] {
        &self.monitors
    }

    /// Drains the socket without blocking, then delivers what arrived.
    ///
    /// The sequence is libwayland's `prepare_read`/`read_events` protocol
    /// rather than `wl_display_dispatch`, for one reason:
    /// `wl_display_dispatch` **blocks** when nothing is queued, and
    /// [`Shell::pump`] promises to be finite and non-blocking. `prepare_read`
    /// plus a zero-timeout `poll` gives the same delivery with a decision point
    /// in the middle — and it is the same sequence [`wait_events`](Shell::wait_events)
    /// runs with a real timeout, so the blocking and non-blocking paths cannot
    /// drift apart.
    ///
    /// Key repeats are generated here, after the socket and before delivery, so
    /// that a repeat and the real events around it arrive in one batch and in
    /// timestamp order.
    fn pump(&mut self, sink: &mut dyn FnMut(ShellEvent)) {
        self.keep_alive();
        // Drain by count, not `while let`: a sink that creates a window must
        // not be able to spin this loop, and whatever it queued belongs to the
        // next frame — which is what the socket would have done anyway.
        for _ in 0..self.queue.len() {
            let Some(event) = self.queue.pop_front() else {
                break;
            };
            // From here the caller has heard the size: the next frame carries
            // what waits for it, whatever its size; see `owed`.
            if let ShellEvent::Resized { window, size, .. }
            | ShellEvent::ScaleFactorChanged { window, size, .. } = event
                && let Ok(state) = self.window(window)
            {
                state.present.lock().owed.told(size);
            }
            sink(event);
        }
    }

    /// Drains the socket, answers what the compositor asked, and keeps the
    /// rest.
    ///
    /// The answer that matters for a long load is the `xdg_wm_base.pong` in
    /// [`process_raw`](Self::process_raw): a compositor that pings and hears
    /// nothing marks the client unresponsive.
    fn keep_alive(&mut self) {
        if self.lost.is_none()
            && let Err(error) = self.conn.drain(0, &[])
        {
            self.lose(&error);
        }
        // Before the events, for a given-up window that is idle: every
        // request and configure handled at once settles one first itself
        // (`Shared::settle_given_up`), so the order against the events is not
        // what keeps an older serial from following a newer one.
        self.settle_given_up_windows();
        self.process_raw();
        // After the socket, because a `wl_data_source.send` that arrived in
        // this batch is what a read of our own selection is waiting for, and
        // before delivery, so a transfer that completed here is answered in
        // the same frame it finished.
        self.service_transfers();
        // After the socket, so a `selection` that arrived in this batch has
        // already been recorded: a held read most often becomes answerable the
        // instant keyboard focus does.
        self.resolve_held_reads();
        self.drive_repeats();
        #[cfg(feature = "accesskit")]
        self.queue.extend(self.access.take_events());
    }

    /// Blocks until an event arrives, `timeout` elapses, or a key repeat comes
    /// due.
    ///
    /// The last clause is what makes repeat work for an editor that idles at
    /// zero frames per second: without it, holding Backspace in a text field
    /// would delete one character and then wait for an unrelated event.
    fn wait_events(&mut self, timeout: Option<Duration>) {
        if self.lost.is_some() {
            return;
        }
        let mut deadline = match (timeout, self.next_repeat_in()) {
            (Some(timeout), Some(repeat)) => Some(timeout.min(repeat)),
            (Some(timeout), None) => Some(timeout),
            (None, repeat) => repeat,
        };
        // A transfer in flight is waited on two ways: its descriptor goes into
        // the poll below, which wakes the moment a peer writes, and the wait is
        // capped so that a peer which *never* writes still has its deadline
        // checked. Without the cap, an editor idling with `timeout: None` would
        // sleep through a stalled paste's timeout and answer nothing.
        let mut aux = self.transfer_fds();
        if !aux.is_empty() || !self.writes.is_empty() || !self.held.is_empty() {
            deadline = Some(deadline.map_or(TRANSFER_POLL, |deadline| deadline.min(TRANSFER_POLL)));
        }
        let timeout_ms = deadline.map_or(-1, |deadline| {
            c_int::try_from(deadline.as_millis()).unwrap_or(c_int::MAX)
        });
        // The wake pipe joins the transfers after the cap is decided: a
        // waker that never rings must not turn an idle wait into a polling one.
        if let Some(wake) = &self.wake {
            aux.push(wake.fd());
        }
        if let Err(error) = self.conn.drain(timeout_ms, &aux) {
            self.lose(&error);
        }
        if let Some(wake) = &self.wake {
            wake.clear();
        }
    }

    /// A pipe polled beside the compositor connection — see
    /// [`wake`](crate::linux::wake). `None` only if the process is out of
    /// descriptors, which is logged.
    fn waker(&mut self) -> Option<crate::ShellWaker> {
        crate::waker::lazy_waker(&mut self.wake, "Wayland", crate::linux::wake::WakePipe::new)
    }

    /// The handles `crcbl-vk` needs for `vkCreateWaylandSurfaceKHR`.
    ///
    /// Both are available the instant the window exists — a `wl_surface` is
    /// created up front and only its *size* is pending — so a HAL surface can
    /// be created immediately and only the swapchain waits for the first
    /// configure. That is the split [`Shell::surface_target`] documents, and
    /// Wayland is the platform it was written for.
    ///
    /// Lifetime: the `wl_display` lives as long as this shell and the
    /// `wl_surface` as long as the window, so a HAL surface built from these
    /// must be destroyed before [`destroy_window`](Shell::destroy_window) and
    /// before the shell is dropped.
    fn surface_target(&self, window: WindowId) -> Result<SurfaceTarget, ShellError> {
        let state = self.window(window)?;
        let surface = NonNull::new(state.surface.cast::<c_void>())
            .ok_or_else(|| ShellError::invalid_window(window))?;
        Ok(SurfaceTarget::Wayland {
            display: self.conn.display.as_ptr().cast::<c_void>(),
            surface,
            transparent: state.transparent,
            main_device: self.main_device,
        })
    }

    /// Locks or confines the pointer through `pointer-constraints-v1`.
    ///
    /// The constraint is created per seat that currently has a pointer, and is
    /// rebuilt when one appears later — so a game that locks the pointer before
    /// a mouse is plugged in is locked the moment it is.
    ///
    /// `persistent` lifetime, not `oneshot`: the compositor deactivates a
    /// constraint whenever it wants (an alt-tab, a compositor keybinding) and a
    /// one-shot constraint would then be gone for good, leaving a first-person
    /// camera with a free cursor and no indication why.
    ///
    /// # Errors
    ///
    /// [`ShellError::Unsupported`] if the compositor has no
    /// `zwp_pointer_constraints_v1`, or [`ShellError::InvalidWindow`] for a
    /// stale handle.
    fn set_pointer_mode(&mut self, window: WindowId, mode: PointerMode) -> Result<(), ShellError> {
        self.window(window)?;
        if !self.caps.contains(mode.required_cap()) {
            return Err(Self::unsupported(mode.as_str()));
        }
        self.rebuild_constraint(window, mode);
        Ok(())
    }

    /// Hides the cursor with `None`, and names a shape through
    /// `cursor-shape-v1` where the compositor offers it.
    ///
    /// # Hiding works on every compositor
    ///
    /// `wl_pointer.set_cursor` with a **null** surface *is* "no cursor" in core
    /// Wayland. It needs no buffer, no theme and no extra protocol — which is
    /// the case a first-person game and [`PointerMode::Locked`] actually need.
    ///
    /// # A shape needs `cursor-shape-v1`
    ///
    /// `wp_cursor_shape_device_v1.set_shape` hands the compositor a name from
    /// the CSS vocabulary [`CursorIcon::as_css_name`] already speaks, and the
    /// compositor draws the user's own themed, correctly scaled cursor; the
    /// [`cursor_shape`] module says why that beats loading a theme here.
    /// [`ShellCaps::CURSOR_SHAPE`] is set when the manager was bound by the end
    /// of [`open`](Self::open). A shape also ends a hide, because the shape
    /// replaces the null surface.
    ///
    /// On a compositor without the protocol a shape is **accepted and
    /// recorded** rather than failed, and the cap being clear is the loud part:
    /// a UI calls this on every hover, and erroring there would make every
    /// caller handle it. The shape is not seen; a hide it follows lasts until
    /// the next `wl_pointer.enter`, where the compositor resets the cursor.
    /// [`WindowState`] does not claim otherwise, because the seam has no
    /// effective-cursor field.
    ///
    /// Either request is re-sent on every `wl_pointer.enter`, because a
    /// compositor resets the cursor when it crosses a surface boundary; a
    /// client that set it once would watch it flicker back on every re-entry.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    fn set_cursor(
        &mut self,
        window: WindowId,
        cursor: Option<CursorIcon>,
    ) -> Result<(), ShellError> {
        self.window_mut(window)?.cursor = Some(cursor);
        let focused: Vec<usize> = (0..self.seats.len())
            .filter(|index| self.seats[*index].pointer_focus == Some(window))
            .collect();
        for index in focused {
            self.apply_cursor(index, window);
        }
        Ok(())
    }

    fn warp_pointer(
        &mut self,
        window: WindowId,
        position: PhysicalPoint,
    ) -> Result<(), ShellError> {
        let _ = position;
        self.window(window)?;
        // Not "not yet" — never. A client that can move the cursor can spoof
        // clicks, so Wayland has no such request and will not grow one.
        Err(Self::unsupported("pointer warp"))
    }

    fn reply_close_request(
        &mut self,
        window: WindowId,
        reply: CloseReply,
    ) -> Result<(), ShellError> {
        let state = self.window_mut(window)?;
        if !state.close_pending {
            return Err(ShellError::NoPendingCloseRequest { window });
        }
        state.close_pending = false;
        match reply {
            CloseReply::Close => self.destroy_window(window),
            CloseReply::Keep => Ok(()),
        }
    }

    /// Claims the seat's selection and holds the bytes until somebody asks.
    ///
    /// # The serial, and why a window with no input cannot copy
    ///
    /// `wl_data_device.set_selection` takes "the serial of the event that
    /// triggered this request", and a compositor may check it — wlroots
    /// compares it against the serial of the selection currently in effect and
    /// silently drops anything that looks older. The seam has no serials in it,
    /// so this quotes the seat's most recent input serial, which is the one
    /// belonging to whatever the user did to cause the copy.
    ///
    /// A window that has never received input on any seat therefore cannot
    /// claim the selection, and this reports
    /// [`ShellError::NeedsUserInteraction`] rather than sending a request the
    /// compositor will ignore. That is not a limitation this backend invented:
    /// a Wayland client genuinely may not take the clipboard without user
    /// interaction, which is the whole point of the serial — it is what stops a
    /// background process stealing the clipboard, and the browser gates its own
    /// clipboard write the same way.
    ///
    /// An empty `offers` slice releases the selection.
    ///
    /// # Errors
    ///
    /// [`ShellError::Unsupported`] if the compositor has no
    /// `wl_data_device_manager`, [`ShellError::InvalidWindow`] for a stale
    /// handle, [`ShellError::NeedsUserInteraction`] if no seat can name a
    /// serial, or [`ShellError::Backend`] if there is no seat at all.
    fn clipboard_offer(
        &mut self,
        window: WindowId,
        offers: &[ClipboardOffer<'_>],
    ) -> Result<(), ShellError> {
        self.window(window)?;
        if !self.caps.contains(ShellCaps::CLIPBOARD) {
            return Err(Self::unsupported("clipboard"));
        }
        // The capability is latched and the seat's `wl_data_device` outlives
        // its manager, so neither of those answers whether the manager is
        // still there; a withdrawn one is null and must not be marshalled on.
        if self.conn.data_device_manager.is_null() {
            return Err(ShellError::Backend(
                "the compositor withdrew wl_data_device_manager".to_string(),
            ));
        }
        let index = *self
            .seats_for_window(window)
            .first()
            .ok_or_else(|| ShellError::Backend("no seat has a wl_data_device".to_string()))?;
        // Replacing our own selection: the old source is destroyed *after* the
        // new one is in effect, so nothing observes a moment with no clipboard.
        let previous = self.seats[index]
            .data
            .as_mut()
            .and_then(|device| device.source.take());

        let serial = self.seats[index].last_serial;
        let mut published = None;
        if !offers.is_empty() {
            if serial == 0 {
                if let Some(source) = previous.as_ref() {
                    // SAFETY: a live `wl_data_source` this backend created.
                    unsafe { self.conn.release(source.proxy, wl_data_source::destroy) };
                }
                if let Some(device) = self.seats[index].data.as_mut() {
                    device.source = None;
                }
                return Err(ShellError::NeedsUserInteraction {
                    backend: ShellBackend::Wayland,
                    what: "claiming the clipboard",
                });
            }
            let manager = self.conn.data_device_manager;
            // SAFETY: the manager is a live global; `create_data_source` takes
            // no arguments beyond the object it creates.
            let source = unsafe { wl_data_device_manager::create_data_source(manager) };
            if source.is_null() {
                // The previous source was `take`n out of the device above.
                // Returning without putting it back left the compositor still
                // believing we owned the selection while nothing on this side
                // did — so the next `wl_data_source.send` found no seat, and the
                // selection could never be released either. Nothing changed, so
                // nothing should have moved: put it back.
                if let Some(device) = self.seats[index].data.as_mut() {
                    device.source = previous;
                }
                return Err(ShellError::Backend(
                    "wl_data_device_manager.create_data_source failed".to_string(),
                ));
            }
            self.conn.watch(source, ObjectKind::DataSource);
            let mut payload = Vec::with_capacity(offers.len());
            for offer in offers {
                let Ok(mime) = CString::new(offer.mime.as_str()) else {
                    continue;
                };
                // SAFETY: the source is live and the string outlives the call.
                unsafe { wl_data_source::offer(source, &mime) };
                payload.push((offer.mime.as_str().to_string(), offer.bytes.to_vec()));
            }
            published = Some(data::Source {
                proxy: source,
                payload,
            });
        }

        let device = self.seats[index]
            .data
            .as_ref()
            .map_or(ptr::null_mut(), |device| device.proxy);
        let source = published
            .as_ref()
            .map_or(ptr::null_mut(), |source| source.proxy);
        // SAFETY: the device is live, and a null source is the protocol's own
        // way of releasing the selection.
        unsafe { wl_data_device::set_selection(device, source, serial) };
        self.conn.flush();
        if let Some(previous) = previous.as_ref() {
            // SAFETY: a live `wl_data_source` this backend created, destroyed
            // exactly once.
            unsafe { self.conn.release(previous.proxy, wl_data_source::destroy) };
        }
        if let Some(device) = self.seats[index].data.as_mut() {
            device.source = published;
            // We have just changed the clipboard and have **not** been told the
            // result. The offer this device still holds describes the *old*
            // selection, and answering a read from it — or worse, answering
            // `Empty` because the old one had no matching format — would report
            // a clipboard that no longer exists. The compositor echoes the new
            // selection back to us (a client sees its own, which is what makes
            // pasting one's own copy work at all), and that event is what makes
            // this true again.
            //
            // Found by the end-to-end suite the moment "held, not empty" was
            // enforced: pasting our own copy answered `Empty`, because the
            // answer was computed from what we knew a microsecond before we
            // changed it.
            device.selection_seen = false;
        }
        Ok(())
    }

    /// Starts reading the selection, over a pipe, without blocking.
    ///
    /// The answer arrives as [`ShellEvent::ClipboardData`] from a later
    /// [`pump`](Shell::pump) — never from this call, and never from a `read`
    /// on the event-loop thread. See [`fd`] for the mechanism and for what
    /// happens when the peer never writes.
    ///
    /// # There is nothing to read unless a window of ours has focus
    ///
    /// `wl_data_device.selection` is delivered only to the client with keyboard
    /// focus on that seat, and again whenever focus arrives — so a Wayland
    /// client's clipboard knowledge is *acquired on focus* and goes stale when
    /// focus leaves. A read issued while this shell has not been told what is
    /// on the clipboard is therefore **held** until it has been, and only then
    /// answered. It is not answered `Empty`, which would be indistinguishable
    /// from a clipboard that really is empty and is what forced a retry loop
    /// into the end-to-end suite before this was fixed.
    ///
    /// The wait is bounded by [`fd::TIMEOUT`], after which the answer is
    /// [`ClipboardContent::Unavailable`] — obligation 4 requires every accepted
    /// request to end. [`clipboard_readable`](Shell::clipboard_readable) is how
    /// a UI finds out in advance that the answer will not be immediate.
    ///
    /// # Errors
    ///
    /// [`ShellError::Unsupported`] if the compositor has no
    /// `wl_data_device_manager`, or [`ShellError::InvalidWindow`] for a stale
    /// handle. A clipboard that holds nothing compatible is *not* an error —
    /// it is an answer — and neither is one this client cannot see yet, which
    /// is a wait.
    fn clipboard_request(
        &mut self,
        window: WindowId,
        mime: MimeType,
    ) -> Result<ClipboardRequestId, ShellError> {
        self.window(window)?;
        if !self.caps.contains(ShellCaps::CLIPBOARD) {
            return Err(Self::unsupported("clipboard"));
        }
        let request = ClipboardRequestId(self.next_request_id);
        self.next_request_id += 1;

        match self.resolve_selection(window, mime) {
            Resolution::Ready { offer, spelling } => {
                let delivery = Delivery::Clipboard {
                    window,
                    request,
                    // The *peer's* spelling, not the one that was asked for: a
                    // peer offering bare `text/plain` answers a request for
                    // `text/plain;charset=utf-8`, and `ReceivedMime` exists so
                    // the difference survives to the consumer.
                    mime: ReceivedMime::new(&spelling),
                };
                if let Err(error) = self.start_receive(offer, &spelling, delivery) {
                    crcbl_core::log::warn!("clipboard read could not be started: {error}");
                    self.answer_read(
                        window,
                        request,
                        ReceivedMime::new(&spelling),
                        ClipboardContent::Unavailable,
                    );
                }
            }
            // Queued rather than returned, so that a consumer written against
            // the asynchronous shape takes the same path whether or not there
            // was anything on the clipboard.
            Resolution::Empty => self.answer_read(
                window,
                request,
                ReceivedMime::from(mime),
                ClipboardContent::Empty,
            ),
            // **Held**, not answered. See this method's docs and the seam's
            // obligation 5: answering `Empty` here would be a lie a consumer
            // cannot detect, and it is the lie that made the end-to-end suite
            // grow a retry loop no editor would contain.
            Resolution::Unknown => self.held.push(HeldRead {
                window,
                request,
                mime,
                deadline_nanos: ffi::monotonic_nanos()
                    .saturating_add(u64::try_from(fd::TIMEOUT.as_nanos()).unwrap_or(u64::MAX)),
            }),
        }
        Ok(request)
    }

    /// Whether a read issued now could be answered without waiting.
    ///
    /// True exactly when the compositor has told us what is on the clipboard
    /// and has not since taken keyboard focus away — which is the honest
    /// Wayland answer, and the reason this method is on the seam at all. A
    /// background window reports `false` and a paste button greys out, instead
    /// of a paste that appears to do nothing.
    fn clipboard_readable(&self, window: WindowId) -> bool {
        self.caps.contains(ShellCaps::CLIPBOARD)
            && self.window(window).is_ok()
            && self.seats_for_window(window).into_iter().any(|index| {
                self.seats[index]
                    .data
                    .as_ref()
                    .is_some_and(|device| device.selection_seen)
            })
    }

    fn activation_token(&mut self, window: WindowId) -> Result<Option<String>, ShellError> {
        WaylandShell::activation_token(self, window)
    }

    fn align_event_clock(&mut self, elapsed: Duration) {
        self.align_time_base(elapsed);
    }
}

impl WaylandShell {
    /// The `wl_output` proxy for a monitor, or null for "the compositor
    /// chooses".
    ///
    /// Null is not a fallback: `xdg_toplevel.set_fullscreen` takes a nullable
    /// output *by design*, and `DisplayMode::Borderless { monitor: None }`
    /// exists because that is the only thing a Wayland client can reliably ask
    /// for.
    /// Gives `surface` the `xdg_surface` and `xdg_toplevel` of an
    /// application window.
    ///
    /// # Safety
    ///
    /// `wm_base` must be live, and `surface` live with no role.
    unsafe fn create_toplevel(
        &mut self,
        surface: *mut WlProxy,
    ) -> Result<(*mut WlProxy, *mut WlProxy), ShellError> {
        // SAFETY: the caller guarantees both proxies; each request creates the
        // next object in the stack, and each is checked before use.
        unsafe {
            let xdg = xdg_wm_base::get_xdg_surface(self.conn.wm_base, surface);
            if xdg.is_null() {
                return Err(ShellError::WindowCreation(
                    "xdg_wm_base.get_xdg_surface failed".to_string(),
                ));
            }
            let toplevel = xdg_surface::get_toplevel(xdg);
            if toplevel.is_null() {
                self.conn.release(xdg, xdg_surface::destroy);
                return Err(ShellError::WindowCreation(
                    "xdg_surface.get_toplevel failed".to_string(),
                ));
            }
            Ok((xdg, toplevel))
        }
    }

    fn output_proxy_for(&self, monitor: Option<MonitorId>) -> *mut WlProxy {
        let Some(id) = monitor else {
            return ptr::null_mut();
        };
        self.outputs
            .iter()
            .find(|output| output.id == id)
            .map_or(ptr::null_mut(), |output| output.proxy as *mut WlProxy)
    }

    /// Records the compositor's answer to our `set_mode(server_side)`.
    ///
    /// Deliberately **not** exposed as state on the seam.
    /// [`ShellCaps::SERVER_DECORATIONS`] is the portable question — "can this
    /// session have server-side decorations at all" — and it is latched from
    /// whether `zxdg_decoration_manager_v1` bound. The per-window answer is a
    /// Wayland-shaped detail with no equivalent anywhere else, and adding a
    /// `u32` from an unstable protocol to [`WindowState`] would put a platform
    /// type in the seam this crate exists to keep platform-free.
    ///
    /// What matters is that a compositor answering `client_side` is a *known*
    /// state rather than a surprise when the UI layer starts drawing at P1, so
    /// it is logged at warning level — the engine has no client-side
    /// decorations, so on such a compositor a window has no title bar and no
    /// resize grips, and somebody has to be told why.
    fn decoration_configured(&mut self, decoration: usize, mode: u32) {
        let Some(window) = self.window_by_proxy(decoration, |state| state.decoration as usize)
        else {
            return;
        };
        if mode == zxdg_toplevel_decoration_v1::mode::SERVER_SIDE {
            crcbl_core::log::debug!("{window:?}: the compositor draws this window's decorations");
        } else {
            crcbl_core::log::warn!(
                "{window:?}: the compositor refused server-side decorations \
                 (xdg-decoration mode {mode}); this window has no title bar until \
                 the UI layer can draw one"
            );
        }
    }
}

/// Creates an add-on object, or nothing if the manager global was never bound.
///
/// # Safety
///
/// `manager` must be null or a live global, and `create` must marshal a request
/// on it.
unsafe fn optional(
    manager: *mut WlProxy,
    create: impl FnOnce(*mut WlProxy) -> *mut WlProxy,
) -> *mut WlProxy {
    if manager.is_null() {
        return ptr::null_mut();
    }
    create(manager)
}

/// Sends `set_min_size`/`set_max_size` for a constraint set.
///
/// Wayland has **no aspect hint**, which is why the backend does not set
/// [`ShellCaps::ASPECT_HINT_HONORED`] and why the renderer letterboxes instead.
/// `resizable: false` becomes min == max, which is the only way to say it.
///
/// # Safety
///
/// `toplevel` must be a live `xdg_toplevel`.
unsafe fn apply_constraints(
    toplevel: *mut WlProxy,
    constraints: SizeConstraints,
    resizable: bool,
    requested: LogicalSize,
) {
    // xdg-shell takes these in logical units, and zero means "no limit".
    let to_pair = |size: Option<LogicalSize>| {
        size.map_or((0, 0), |size| {
            (round_logical(size.width), round_logical(size.height))
        })
    };
    let (min, max) = if resizable {
        (to_pair(constraints.min), to_pair(constraints.max))
    } else {
        let fixed = to_pair(Some(requested));
        (fixed, fixed)
    };
    // SAFETY: the caller guarantees `toplevel` is live; both requests take two
    // plain integers.
    unsafe {
        xdg_toplevel::set_min_size(toplevel, min.0, min.1);
        xdg_toplevel::set_max_size(toplevel, max.0, max.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PhysicalSize;

    /// A handle to nothing, for the pure-logic tests: `Repeat` stores one and
    /// never dereferences it.
    fn window_id() -> WindowId {
        let mut pool: Pool<u8> = Pool::new();
        pool.insert(0).cast()
    }

    #[test]
    fn wayland_timestamps_rebase_onto_the_engine_epoch() {
        // The shell was opened 5s after the engine clock started, and the
        // compositor stamps an event 1.25s later still.
        let epoch = 95_000_000_000; // engine epoch, in CLOCK_MONOTONIC nanos
        let now = 101_250_000_000;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the value fits by construction"
        )]
        let stamp = (now / 1_000_000) as u32;
        assert_eq!(
            TimeBase::rebase(epoch, now, stamp),
            EventTime::from_millis(6_250),
            "6.25s after the engine epoch, not 101s after boot"
        );
    }

    #[test]
    fn a_wrapped_timestamp_is_widened_towards_now_not_forwarded_raw() {
        // 49.7 days of uptime: the compositor's 32-bit counter has just
        // wrapped, and the event's low bits are tiny while `now` is huge. A
        // backend that forwarded the raw value would report an event from
        // process start.
        const WRAP: u64 = 1 << 32;
        let now_millis = WRAP + 10;
        let now = now_millis * 1_000_000;
        let epoch = 0;
        assert_eq!(
            TimeBase::rebase(epoch, now, 5),
            EventTime::from_millis(WRAP + 5),
            "the event is 5ms after the wrap, not 5ms after boot"
        );

        // The other side of the wrap: an event stamped just *before* it, read
        // just after. Widening must not push it a whole period into the future.
        let now_millis = WRAP + 3;
        assert_eq!(
            TimeBase::rebase(epoch, now_millis * 1_000_000, u32::MAX),
            EventTime::from_millis(WRAP - 1),
        );
    }

    #[test]
    fn a_timestamp_ahead_of_now_before_the_first_wrap_does_not_underflow() {
        // The whole `time` argument is an unvalidated `u32` off the wire, and on
        // a machine with an uptime under 49.7 days there is no earlier wrap to
        // move a too-large stamp into. Subtracting one anyway panicked in debug
        // and produced ~1.8e19 ms in release — for a hostile compositor, and for
        // an honest one whose event merely ran a few milliseconds ahead of the
        // `CLOCK_MONOTONIC` sample taken here.
        let now = 60_000_000_000; // one minute of uptime, in nanoseconds
        assert_eq!(
            TimeBase::rebase(0, now, u32::MAX),
            EventTime::from_millis(u64::from(u32::MAX)),
            "the only reconstruction that exists is the raw value"
        );
        // The nearby, ordinary case is unaffected.
        assert_eq!(
            TimeBase::rebase(0, now, 60_001),
            EventTime::from_millis(60_001)
        );
    }

    #[test]
    fn timestamps_never_go_negative_when_an_event_predates_the_epoch() {
        // A compositor can stamp an event microseconds before the shell was
        // created. Saturation is the documented answer; `EventTime` is a
        // duration and has no negative values.
        assert_eq!(
            TimeBase::rebase(10_000_000_000, 10_000_000_000, 9_000),
            EventTime::ZERO
        );
    }

    #[test]
    fn events_the_protocol_gives_no_time_for_are_stamped_now_not_zero() {
        // `wl_pointer.enter` and `leave` carry a serial and no timestamp at
        // all. Stamping them with the last frame's time reads as "at process
        // start" before the pointer has ever moved — which is what
        // `EventTime`'s own rule about missing timestamps forbids.
        let base = TimeBase {
            epoch_nanos: ffi::monotonic_nanos().saturating_sub(3_000_000_000),
        };
        let stamped = base.event_time_now();
        assert!(
            stamped >= EventTime::from_millis(2_900),
            "an event with no compositor time is stamped now, got {stamped:?}"
        );
        assert_ne!(stamped, EventTime::ZERO);
    }

    #[test]
    fn the_microsecond_clock_needs_no_wrap_handling_and_keeps_its_precision() {
        // `relative_motion`'s 64-bit microseconds are the more precise of the
        // two clocks a pointer event arrives on, which is why a merged motion
        // event prefers them.
        let base = TimeBase {
            epoch_nanos: 5_000_000_000,
        };
        assert_eq!(
            base.event_time_micros(5_000_500),
            EventTime::from_micros(500),
            "half a millisecond after the epoch, not rounded to zero"
        );
        // A timestamp before the epoch saturates rather than wrapping.
        assert_eq!(base.event_time_micros(1), EventTime::ZERO);
    }

    #[test]
    fn aligning_the_time_base_moves_the_epoch_backwards() {
        // The contract `Shell::align_event_clock` exists for: after alignment,
        // "now" reads as the elapsed time the engine clock reports.
        let mut base = TimeBase::now();
        let before = base.epoch_nanos;
        base.align(Duration::from_secs(2));
        assert!(
            base.epoch_nanos <= before,
            "an epoch two seconds ago is earlier than one taken now"
        );
        assert!(
            before.saturating_sub(base.epoch_nanos) >= 1_900_000_000,
            "the shift is the elapsed time, give or take the call overhead"
        );
    }

    #[test]
    fn repeats_start_after_the_delay_and_then_run_at_the_rate() {
        let mut repeat = Repeat {
            rate: 25,
            delay: 600,
            key: None,
            last_emitted: None,
        };
        let now = 1_000_000_000;
        repeat.start(
            now,
            RepeatKeyRequest {
                window: window_id(),
                scancode: 30,
                key_code: Some(KeyCode::KeyA),
                keysym: Keysym::from_char('a'),
                shortcut_keysym: Keysym::from_char('a'),
            },
        );
        let key = repeat.key.expect("repeat armed");
        assert_eq!(
            key.next_nanos - now,
            600_000_000,
            "the first repeat waits the whole delay"
        );
        assert_eq!(key.interval_nanos, 40_000_000, "25 Hz is 40ms apart");

        // Releasing the key that is repeating stops it; releasing another does
        // not, which is what makes Shift+held-A keep repeating A.
        repeat.stop(31);
        assert!(repeat.key.is_some());
        repeat.stop(30);
        assert!(repeat.key.is_none());
    }

    /// A `RepeatKeyRequest` for the tests below.
    fn repeat_key() -> RepeatKeyRequest {
        RepeatKeyRequest {
            window: window_id(),
            scancode: 30,
            key_code: Some(KeyCode::KeyA),
            keysym: Keysym::from_char('a'),
            shortcut_keysym: Keysym::from_char('a'),
        }
    }

    /// Nanoseconds as an event time, the stamp the tests below take.
    fn at(nanos: u64) -> EventTime {
        EventTime::from_duration(Duration::from_nanos(nanos))
    }

    /// **A key event after a delivered repeat is never stamped before it.**
    /// The race CI's Linux run caught: a repeat due in the millisecond a key
    /// was released, emitted before the release was dispatched, stamped at its
    /// nanosecond, and then the release at the compositor's truncated
    /// millisecond, 26.5 µs earlier.
    ///
    /// Through [`Repeat::take_due`], which is what delivers a repeat, so it
    /// goes red if delivering stops remembering the time as surely as if the
    /// clamp stops applying it.
    #[test]
    fn a_key_event_after_a_delivered_repeat_is_never_stamped_before_it() {
        let mut repeat = Repeat {
            rate: 25,
            delay: 600,
            ..Repeat::default()
        };
        repeat.start(911_026_517, repeat_key());
        assert!(repeat.take_due(1_511_000_000, at).is_empty(), "not yet due");
        let due = repeat.take_due(1_511_100_000, at);
        assert_eq!(due, [at(1_511_026_517)], "the first repeat, at the delay");

        let release = at(1_511_000_000);
        assert!(release < due[0], "the truncated millisecond is the earlier");
        assert_eq!(repeat.not_before(release), due[0]);
        let later = at(1_600_000_000);
        assert_eq!(
            repeat.not_before(later),
            later,
            "a later time keeps its own"
        );
    }

    /// A stall of more than [`REPEAT_STALL_INTERVALS`] restarts the schedule at
    /// now rather than catching up, and within it every interval is emitted.
    ///
    /// [`MAX_REPEATS_PER_PUMP`] is not asserted: within the stall limit at most
    /// one more repeat than the limit's intervals can be due, so the cap never
    /// binds, and a test of it would pass whatever the cap was.
    #[test]
    fn a_stall_restarts_the_schedule_and_a_short_lag_catches_up() {
        let mut repeat = Repeat {
            rate: 25,
            delay: 0,
            ..Repeat::default()
        };
        let interval = 40_000_000;
        repeat.start(0, repeat_key());
        // Within the stall limit: caught up, one repeat per interval.
        let caught_up = repeat.take_due(3 * interval, at);
        assert_eq!(
            caught_up,
            [at(0), at(interval), at(2 * interval), at(3 * interval)]
        );
        // Far past it: one repeat now, not a burst of the backlog.
        let resumed = repeat.take_due(100 * interval, at);
        assert_eq!(resumed, [at(100 * interval)]);
    }

    #[test]
    fn a_zero_rate_disables_repeat_entirely() {
        // `wl_keyboard.repeat_info` defines rate 0 as "no repeat", and a user
        // who turned repeat off in their compositor must not get repeats from
        // us.
        let mut repeat = Repeat {
            rate: 0,
            delay: 300,
            key: None,
            last_emitted: None,
        };
        repeat.start(
            0,
            RepeatKeyRequest {
                window: window_id(),
                scancode: 30,
                key_code: Some(KeyCode::KeyA),
                keysym: Keysym::NONE,
                shortcut_keysym: Keysym::NONE,
            },
        );
        assert!(repeat.key.is_none());
        assert_eq!(repeat.due_at(), None);
    }

    #[test]
    fn value120_accumulates_into_detents_with_the_engine_sign_convention() {
        // One notch of a real wheel, scrolled away from the user: Wayland
        // reports -120 on the vertical axis, and the engine's convention is
        // that away-from-the-user is positive.
        let mut frame = PointerFrame {
            has_axis: true,
            ..PointerFrame::default()
        };
        frame.value120[0] = -120.0;
        assert_eq!(
            frame.scroll(1.0),
            Some(ScrollDelta::Lines { x: 0.0, y: 1.0 })
        );

        // A high-resolution wheel sends fractions of a detent, and they add up
        // across the frame rather than each becoming an event.
        let mut frame = PointerFrame {
            has_axis: true,
            ..PointerFrame::default()
        };
        frame.value120[0] = -30.0;
        frame.value120[0] += -30.0;
        assert_eq!(
            frame.scroll(1.0),
            Some(ScrollDelta::Lines { x: 0.0, y: 0.5 }),
            "two eighth-turns are a quarter of a detent, not two detents"
        );

        // Horizontal lands in `x`, and the sign flips there too.
        let mut frame = PointerFrame {
            has_axis: true,
            ..PointerFrame::default()
        };
        frame.value120[1] = 120.0;
        assert_eq!(
            frame.scroll(1.0),
            Some(ScrollDelta::Lines { x: -1.0, y: 0.0 })
        );
    }

    #[test]
    fn a_wheel_prefers_detents_and_a_touchpad_gets_pixels() {
        // The distinction `ScrollDelta` refuses to collapse. A notched wheel
        // sends both a discrete count and a continuous value; reporting the
        // continuous one would turn a click into whatever number the
        // compositor's scroll-speed setting produced.
        let mut frame = PointerFrame {
            has_axis: true,
            axis_source: Some(wl_pointer::axis_source::WHEEL),
            ..PointerFrame::default()
        };
        frame.value120[0] = -120.0;
        frame.continuous[0] = -15.0;
        assert_eq!(
            frame.scroll(1.0),
            Some(ScrollDelta::Lines { x: 0.0, y: 1.0 })
        );

        // A touchpad sends only the continuous value, and gets pixels — scaled
        // into device pixels, because the wire value is surface-local.
        let frame = PointerFrame {
            has_axis: true,
            axis_source: Some(wl_pointer::axis_source::FINGER),
            continuous: [-13.0, 0.0],
            ..PointerFrame::default()
        };
        assert_eq!(
            frame.scroll(2.0),
            Some(ScrollDelta::Pixels { x: 0.0, y: 26.0 })
        );

        // `axis_discrete` is the pre-version-8 spelling and behaves the same.
        let frame = PointerFrame {
            has_axis: true,
            discrete: [1.0, 0.0],
            ..PointerFrame::default()
        };
        assert_eq!(
            frame.scroll(1.0),
            Some(ScrollDelta::Lines { x: 0.0, y: -1.0 })
        );
    }

    #[test]
    fn an_axis_frame_with_no_movement_produces_no_wheel_event() {
        // `axis_stop` ends a kinetic scroll and carries no delta; emitting a
        // zero-length `Wheel` for it would be one event per touchpad lift.
        let frame = PointerFrame {
            has_axis: true,
            ..PointerFrame::default()
        };
        assert_eq!(frame.scroll(1.0), None);
        assert!(PointerFrame::default().is_empty());
        assert_eq!(PointerFrame::default().scroll(1.0), None);
    }

    #[test]
    fn a_frame_carrying_only_relative_motion_is_not_empty() {
        // The locked-pointer case: no `wl_pointer.motion` arrives at all, and a
        // flush that keyed on absolute motion would drop every aim sample.
        let frame = PointerFrame {
            raw: Some((3.0, -2.0)),
            ..PointerFrame::default()
        };
        assert!(!frame.is_empty());
    }

    #[test]
    fn axis_slots_are_vertical_then_horizontal() {
        assert_eq!(axis_slot(wl_pointer::axis::VERTICAL_SCROLL), Some(0));
        assert_eq!(axis_slot(wl_pointer::axis::HORIZONTAL_SCROLL), Some(1));
        assert_eq!(axis_slot(7), None, "an axis a later version might add");
    }

    #[test]
    fn an_outputs_scale_comes_from_the_logical_size_not_from_wl_output_scale() {
        // The finding `xdg_output` exists to fix. A 1920x1080 output run at
        // 150% reports `wl_output.scale = 2`, because that field is an integer
        // buffer scale and not the desktop's scale. The logical size says 1.5.
        let mut output = Output {
            proxy: 1,
            xdg: ptr::null_mut(),
            global: 1,
            id: MonitorId(1),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            refresh_millihertz: 60_000,
            scale: 2,
            logical_x: 0,
            logical_y: 0,
            logical_width: 1280,
            logical_height: 720,
            name: "HEADLESS-1".to_string(),
            connector: Some("HEADLESS-1".to_string()),
            settled: true,
        };
        assert!((output.scale_factor() - 1.5).abs() < 1e-9);
        let info = output.info(true);
        assert_eq!(
            info.size(),
            PhysicalSize::new(1920, 1080),
            "the size stays the mode, which is what a swapchain is built from"
        );

        // Without xdg_output there is nothing better than the integer.
        output.logical_width = 0;
        assert!((output.scale_factor() - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_monitors_position_is_scaled_out_of_the_logical_desktop_space() {
        // A second output placed to the right of a 1280-logical-wide first one,
        // itself at 2x. Its logical position is 1280; in its own device pixels
        // that is 2560. Reporting the raw 1280 next to a physical size would
        // put the two monitors on top of each other.
        let output = Output {
            proxy: 2,
            xdg: ptr::null_mut(),
            global: 2,
            id: MonitorId(2),
            x: 1280,
            y: 0,
            width: 3840,
            height: 2160,
            refresh_millihertz: 60_000,
            scale: 2,
            logical_x: 1280,
            logical_y: 0,
            logical_width: 1920,
            logical_height: 1080,
            name: "DP-2".to_string(),
            connector: Some("DP-2".to_string()),
            settled: true,
        };
        assert_eq!(output.info(false).bounds.x, 2560);
        assert_eq!(output.info(false).bounds.y, 0);
        assert_eq!(output.info(false).work_area, output.info(false).bounds);
    }

    /// A compositor that never sent `wl_output.name` leaves the placeholder
    /// as the name and no connector, so nothing matches `wl-output-N` against
    /// another protocol's view of the output.
    #[test]
    fn an_output_without_wl_output_name_has_no_connector() {
        let output = Output {
            proxy: 3,
            xdg: ptr::null_mut(),
            global: 3,
            id: MonitorId(3),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            refresh_millihertz: 60_000,
            scale: 1,
            logical_x: 0,
            logical_y: 0,
            logical_width: 0,
            logical_height: 0,
            name: "wl-output-3".to_string(),
            connector: None,
            settled: true,
        };
        let info = output.info(true);
        assert_eq!(info.name, "wl-output-3");
        assert_eq!(info.connector, None);
    }

    #[test]
    fn a_windows_scale_prefers_the_fractional_one() {
        let mut window = test_window();
        window.scale = 2;
        assert!((window.scale_factor() - 2.0).abs() < f64::EPSILON);
        // With `fractional-scale-v1` in use the integer scale is not a step
        // on the way: the window stays at 1 until `preferred_scale` says.
        window.fractional_scale = ptr::NonNull::<WlProxy>::dangling().as_ptr();
        window.viewport = ptr::NonNull::<WlProxy>::dangling().as_ptr();
        assert!(window.is_fractional());
        assert!((window.scale_factor() - 1.0).abs() < f64::EPSILON);
        // 150%, in the 1/120ths the protocol reports.
        window.preferred_scale = Some(180);
        assert!((window.scale_factor() - 1.5).abs() < 1e-9);
        // A compositor that sends a nonsense zero falls back rather than
        // dividing the window down to nothing.
        window.preferred_scale = Some(0);
        assert!((window.scale_factor() - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn the_toplevel_state_array_decodes_as_native_endian_u32s() {
        // `xdg_toplevel.configure` carries its states as a `wl_array` of
        // `uint32_t`. Reading it a byte at a time — or as big endian — would
        // make "fullscreen" indistinguishable from "maximized", which is
        // exactly the bit `WindowConfiguration::mode` is computed from.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&xdg_toplevel::state::ACTIVATED.to_ne_bytes());
        bytes.extend_from_slice(&xdg_toplevel::state::FULLSCREEN.to_ne_bytes());
        assert_eq!(
            decode_state_array(&bytes),
            vec![
                xdg_toplevel::state::ACTIVATED,
                xdg_toplevel::state::FULLSCREEN
            ]
        );
        assert!(decode_state_array(&[]).is_empty());
        // A trailing partial element is dropped rather than read past.
        assert_eq!(decode_state_array(&[1, 0, 0, 0, 9]).len(), 1);
    }

    #[test]
    fn the_protocol_descriptors_carry_the_names_the_registry_advertises() {
        // A sanity check that the generated code is wired to the right
        // interfaces at all: `bind_global` matches on these strings, and a
        // wrong one means a global is silently never bound.
        assert_eq!(wl_compositor::NAME, c"wl_compositor");
        assert_eq!(xdg_wm_base::NAME, c"xdg_wm_base");
        assert_eq!(wl_output::NAME, c"wl_output");
        assert_eq!(wl_seat::NAME, c"wl_seat");
        assert_eq!(zxdg_output_manager_v1::NAME, c"zxdg_output_manager_v1");
        assert_eq!(
            zxdg_decoration_manager_v1::NAME,
            c"zxdg_decoration_manager_v1"
        );
        assert_eq!(
            wp_fractional_scale_manager_v1::NAME,
            c"wp_fractional_scale_manager_v1"
        );
        assert_eq!(wp_viewporter::NAME, c"wp_viewporter");
        assert_eq!(
            zwp_relative_pointer_manager_v1::NAME,
            c"zwp_relative_pointer_manager_v1"
        );
        assert_eq!(
            zwp_pointer_constraints_v1::NAME,
            c"zwp_pointer_constraints_v1"
        );
        assert_eq!(zwlr_layer_shell_v1::NAME, c"zwlr_layer_shell_v1");
        assert_eq!(
            zwp_text_input_manager_v3::NAME,
            c"zwp_text_input_manager_v3"
        );
        assert_eq!(
            wp_cursor_shape_manager_v1::NAME,
            c"wp_cursor_shape_manager_v1"
        );
        assert_eq!(xdg_toplevel::state::FULLSCREEN, 2);
        assert_eq!(wl_output::mode::CURRENT, 1);
        assert_eq!(wl_seat::capability::POINTER, 1);
        assert_eq!(wl_seat::capability::KEYBOARD, 2);
        assert_eq!(wl_keyboard::keymap_format::XKB_V1, 1);
        assert_eq!(zxdg_toplevel_decoration_v1::mode::SERVER_SIDE, 2);
    }

    #[test]
    fn opening_without_a_compositor_fails_cleanly_rather_than_aborting() {
        // The property the whole `dlopen` decision exists for: on a machine
        // with no Wayland session this is an ordinary error the registry can
        // fall through, not a loader failure before `main`.
        //
        // Skipped when the machine *does* have a session, since then the
        // correct behaviour is to succeed — and opening a real connection in a
        // unit test is not this test's job.
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return;
        }
        let error = WaylandShell::open().expect_err("no compositor");
        assert!(
            matches!(
                error,
                ShellError::Connect {
                    backend: ShellBackend::Wayland,
                    ..
                }
            ),
            "{error}"
        );
    }

    /// A window with no proxies, for the pure-logic tests above.
    fn test_window() -> WlWindow {
        WlWindow {
            surface: ptr::null_mut(),
            xdg_surface: ptr::null_mut(),
            toplevel: ptr::null_mut(),
            layer_surface: ptr::null_mut(),
            popup: ptr::null_mut(),
            parent: None,
            placement: None,
            popup_input: None,
            panel: None,
            decoration: ptr::null_mut(),
            fractional_scale: ptr::null_mut(),
            viewport: ptr::null_mut(),
            frame_callback: ptr::null_mut(),
            present: Arc::new(present::WlPresent::new()),
            title: String::new(),
            requested_size: LogicalSize::new(640.0, 480.0),
            requested_mode: DisplayMode::Windowed,
            requested_constraints: SizeConstraints::default(),
            resizable: true,
            configuration: None,
            pending: PendingConfigure::default(),
            outputs: Vec::new(),
            scale: 1,
            preferred_scale: None,
            pointer_mode: PointerMode::Free,
            constraints: Vec::new(),
            cursor: None,
            accept_drops: false,
            transparent: false,
            text_input: text_input::Field::default(),
            focused: false,
            visible: true,
            close_pending: false,
        }
    }
}
