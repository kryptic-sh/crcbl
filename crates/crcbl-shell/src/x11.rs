//! The X11 backend: connection, window lifecycle, EWMH, RandR, XKB, XI2 raw
//! motion, pointer grabs and the selection protocol.
//!
//! Same terms as [`wayland`](crate::wayland): private, reached only through
//! [`open`](crate::open), and Linux-only. libxcb is loaded with `dlopen` for
//! the reason the registry exists — a hard link would kill the process in
//! `ld.so` on a machine with no X libraries and the Wayland entry before it
//! would never be tried.
//!
//! The windowing rules' Linux policy (`docs/backends.md`) applied to the other half:
//! **libxcb owns the connection and the wire encoding; the request/event layer
//! above it — core, EWMH atoms, RandR, XKB — is ours.** [`ffi`] is the first
//! part, `dlopen`'d for the reasons that module states. [`atoms`], [`keys`] and
//! [`selection`] are the second. [`xkb`] and [`keymap`](crate::linux::keymap)
//! are shared with the Wayland backend, because a keymap is a Linux fact rather
//! than a protocol one.
//!
//! # What is in this backend, and what was cut
//!
//! | Area | State |
//! | --- | --- |
//! | Window lifecycle: create, map, unmap, destroy, title, `WM_CLASS`, `WM_NORMAL_HINTS`, `WM_DELETE_WINDOW` | complete |
//! | Windowed ↔ borderless through `_NET_WM_STATE_FULLSCREEN`, on a named monitor | complete |
//! | Monitors: RandR CRTC enumeration, geometry, refresh, primary, work area | complete |
//! | Keyboard: XKB keymap from the server, keysyms, text, modifiers, repeat flag | complete |
//! | Pointer: motion, buttons, wheel, enter/leave, grabs, warp | complete |
//! | XI2 raw relative motion | complete |
//! | Clipboard: `TARGETS`, `INCR` both directions, own and read | complete |
//! | Drag and drop in: XDND version 5, the `accept_drops` gate | complete — [`DRAG_DROP`](ShellCaps::DRAG_DROP), see [`xdnd`] |
//! | Key repeat synthesis | not needed — the X server does it |
//! | Themed cursor shapes | complete where libxcb-cursor is installed — [`CURSOR_SHAPE`](ShellCaps::CURSOR_SHAPE), see [`cursor`]; recorded and not applied without it |
//! | Input region: a SHAPE input shape | complete where libxcb-shape is installed and the server has SHAPE 1.1 — [`INPUT_REGION`](ShellCaps::INPUT_REGION); not applied without them |
//! | The server's GPU, for the renderer's adapter choice: DRI3 `Open` | complete where libxcb-dri3 is installed and the server has DRI3 (not Xvfb); `main_device` is `None` without them |
//!
//! ## What was cut, and why that seam
//!
//! **Starting a drag.** [`xdnd`] implements the receiving half only: these
//! windows accept a drop and never begin one. A source needs a pointer grab, a
//! drag icon, an action menu and an offer the seam has no vocabulary for, and
//! nothing in this engine asks to drag a file *out* — the viewer and the
//! editor's asset browser both want files coming in.
//!
//! # What X11 does that neither Wayland nor `HeadlessShell` models
//!
//! In the order they cost time:
//!
//! 1. **A window has a size before anyone asks.** `CreateWindow` takes width
//!    and height and the server keeps them; there is no configure round trip
//!    and no "0 × 0 means you choose". The P0.4 contract still holds and is
//!    still honest — [`WindowState::size`] is `None` until the first
//!    [`Resized`](ShellEvent::Resized) — but the wait is **one
//!    [`pump`](Shell::pump)**, not a round trip, because the answer was already
//!    known when [`create_window`](Shell::create_window) returned. Nothing is
//!    delayed to look symmetrical with Wayland; see
//!    [`create_window`](X11Shell::create_window).
//! 2. **The event clock has an origin nobody can name.** Wayland stamps input
//!    with `CLOCK_MONOTONIC` milliseconds, so a backend knows the origin a
//!    priori. X11 stamps with milliseconds **since the server started**, which
//!    is a clock this process has never seen, on a machine that may not even be
//!    this one. So the offset has to be *calibrated* — see [`TimeBase`] — and
//!    on a remote connection that calibration silently absorbs the network
//!    latency, which is the honest answer rather than a wrong one.
//! 3. **The window manager is a separate program that may not exist.** Not a
//!    compositor detail: on X11 nothing about `_NET_WM_STATE`, reparenting,
//!    focus policy, or size hints happens unless some *other process* is
//!    running and implementing it. Under bare `Xvfb` there is no window
//!    manager, `WM_NORMAL_HINTS` is a property nobody reads, and
//!    `_NET_WM_STATE_FULLSCREEN` is a client message sent into the void. This
//!    backend detects it through `_NET_SUPPORTING_WM_CHECK` and latches
//!    [`ASPECT_HINT_HONORED`](ShellCaps::ASPECT_HINT_HONORED) and
//!    [`SERVER_DECORATIONS`](ShellCaps::SERVER_DECORATIONS) from the answer.
//!    Neither Wayland nor [`HeadlessShell`](crate::HeadlessShell) has anything
//!    like this: a Wayland compositor *is* the window manager and cannot be
//!    absent.
//! 4. **Hiding a window is real, and reversible.** `UnmapWindow` and
//!    `MapWindow` are a matched pair, so [`set_visible`](Shell::set_visible)
//!    genuinely works here — where the Wayland backend records intent it cannot
//!    act on until there is a renderer, because a Wayland surface is mapped
//!    exactly while it has a buffer.
//! 5. **There is exactly one device-pixel coordinate space.** Every monitor is
//!    a rectangle in the screen's pixels, so [`MonitorInfo::bounds`] tiles and
//!    means something — which the type's own documentation says is *not* true
//!    on Wayland at mixed scales. That is what makes
//!    [`DisplayMode::Borderless`] with a named monitor implementable, and it is
//!    why [`WINDOW_POSITION`](ShellCaps::WINDOW_POSITION) is set here for the
//!    first time; see [`caps`](X11Shell::caps) for exactly what that bit is
//!    and is not claiming.
//! 6. **Scale is a string in a property, not a protocol.** X11 has no
//!    per-monitor scale factor and no fractional-scale extension. What every
//!    toolkit actually reads is `Xft.dpi` out of the `RESOURCE_MANAGER`
//!    property on the root window — an X resource database, parsed as text.
//!    So the scale is global, it is a user preference rather than a hardware
//!    fact, and a monitor's physical millimetres (which RandR *does* report)
//!    are deliberately not used for it: deriving scale from DPI is how
//!    applications end up 1.6× on a laptop panel the user wanted at 1×.
//! 7. **The clipboard's owner is another process on the same socket.** A
//!    `SelectionRequest` for data we own arrives on the same connection a
//!    `ConvertSelection` of ours is waiting on, so any synchronous read of our
//!    own selection self-deadlocks — the failure P0.5c predicted would be worse
//!    here, and it is. [`selection`] states the shape that avoids it.
//! 8. **A stalled `INCR` transfer has no end.** The one obligation X11 did *not*
//!    get for free; see [`selection`]'s deadline discussion and the report in
//!    [`clipboard_request`](Shell::clipboard_request).
//!
//! # Decision: the server generates key repeats, so this backend does not
//!
//! The exact opposite of the Wayland backend, and for the exact opposite
//! reason. `wl_keyboard.repeat_info` hands a client a rate and a delay and no
//! events, so the client must synthesize. X11 auto-repeat is a *server*
//! feature: a held key produces `KeyPress`/`KeyRelease` pairs at the server's
//! configured rate, with real server timestamps, and there is nothing to
//! synthesize.
//!
//! What there *is* to do is recognize them, because the naive reading is that
//! the user is tapping the key very fast. A repeat is a `KeyPress` whose
//! keycode is already held, and [`ShellEvent::Key`] carries
//! [`repeat: true`](ShellEvent::Key) for it. The intervening `KeyRelease` is
//! **not delivered**, because it is not a release — the key is still down, and
//! forwarding it would make a jump button fire on every repeat interval.
//!
//! Getting it not to arrive at all is
//! [`Conn::setup_detectable_auto_repeat`], one XKB request at connect time.
//! The alternative every toolkit reaches for first — a one-event lookahead for
//! a `KeyRelease`/`KeyPress` pair at the same timestamp — is kept in
//! [`input`] as the fallback, and is documented there as unsound on its own:
//! the two halves are not guaranteed to be read together, and under load they
//! are not.

mod atoms;
pub mod ffi;
pub mod keys;
pub mod selection;

/// Test-only: a second connection that drives the shell from the outside.
///
/// Behind the `x11-e2e` feature because it is scaffolding, not shell. See the
/// module's own docs for why the end-to-end suite cannot do without it.
#[cfg(feature = "x11-e2e")]
pub mod e2e;

use core::ffi::{
    c_int,
    c_void,
};
use core::ptr::{
    self,
    NonNull,
};
use core::time::Duration;
use std::collections::VecDeque;

use crcbl_core::input::DeviceId;
use crcbl_core::{
    KeyCode,
    Pool,
};

use crate::linux::xkb;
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
    PhysicalSize,
    PointerMode,
    ReceivedMime,
    Shell,
    ShellBackend,
    ShellCaps,
    ShellError,
    ShellEvent,
    SizeConstraints,
    WindowConfiguration,
    WindowDesc,
    WindowId,
    WindowState,
};

use atoms::Atoms;
use connection::{
    Argb,
    Conn,
    read_wire,
};
use keys::{
    SizeHints,
    WmStateAction,
};
use selection::{
    Delivery,
    Read,
    Step,
    Write,
};
use time::TimeBase;
use xdnd::Drag;

/// Which keyboard and pointer an event came from.
///
/// Core X11 has exactly one of each — the *master* devices — and this backend
/// reads XInput 2 only for raw motion, not for device enumeration. So these are
/// constants rather than a table, and they are documented as such:
/// [`DeviceId`] exists so the P2 action layer can tell two mice apart, and on
/// this backend it cannot. A consumer that needs per-device input on X11 needs
/// XI2 device events, which is a later slice.
const KEYBOARD_DEVICE: DeviceId = DeviceId(1);
/// See [`KEYBOARD_DEVICE`].
const POINTER_DEVICE: DeviceId = DeviceId(2);

/// The scale a desktop with no `Xft.dpi` runs at.
const DEFAULT_SCALE: f64 = 1.0;
/// `Xft.dpi` is a DPI, and 96 is the number every toolkit calls 1×.
const BASE_DPI: f64 = 96.0;
/// The longest [`wait_events`](Shell::wait_events) may sleep while a selection
/// transfer is outstanding.
///
/// The X socket is in the poll, so a peer that answers wakes the wait
/// immediately; this bounds only the case where nothing happens at all, so that
/// [`selection::TIMEOUT`] is reached instead of slept through.
const TRANSFER_POLL: Duration = Duration::from_millis(50);
/// How far from the centre a locked pointer may drift before it is warped back.
///
/// A fraction of the window rather than a fixed margin, so the behaviour is the
/// same on a 640×480 window and a 4K one. See
/// [`set_pointer_mode`](Shell::set_pointer_mode).
const LOCK_RECENTRE_FRACTION: f64 = 0.25;

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

/// One X11 window.
#[derive(Debug)]
struct XWindow {
    /// The XID. Also what
    /// [`SurfaceTarget::Xcb`](crcbl_core::SurfaceTarget::Xcb) carries.
    id: u32,
    title: String,
    requested_size: LogicalSize,
    requested_mode: DisplayMode,
    requested_constraints: SizeConstraints,
    resizable: bool,
    configuration: Option<WindowConfiguration>,
    /// The configuration the server already told us about, waiting to be
    /// published on the next [`pump`](Shell::pump).
    ///
    /// This is the whole of X11's difference from Wayland's configure
    /// handshake: the size is known synchronously, and the *only* reason it is
    /// not published immediately is that [`WindowState::size`] is defined to be
    /// `None` until a [`Resized`](ShellEvent::Resized) has been delivered. So
    /// the wait is one pump rather than a round trip, and it is a real wait
    /// rather than an invented one.
    pending: Option<WindowConfiguration>,
    /// Last size the server reported, so a `ConfigureNotify` that only moved
    /// the window does not produce a spurious resize.
    last_size: Option<PhysicalSize>,
    /// Whether `_NET_WM_STATE` currently lists `_NET_WM_STATE_FULLSCREEN`.
    ///
    /// The *effective* mode, which only a window manager can state — and which
    /// stays `false` forever when there is none, however many requests are
    /// made. That is what [`WindowState::mode_request_honoured`] reports.
    effective_fullscreen: bool,
    /// Which monitor the window is actually on while borderless, worked out
    /// from its desktop origin rather than from what was asked for.
    effective_monitor: Option<MonitorId>,
    pointer_mode: PointerMode,
    /// The cursor last asked for. The outer [`Option`] distinguishes "never
    /// set", where the server's default stands, from "set to hidden".
    cursor: Option<Option<CursorIcon>>,
    /// Whether the pointer is inside — for suppressing a warp when it is not.
    pointer_inside: bool,
    focused: bool,
    visible: bool,
    mapped: bool,
    /// Whether a `MapWindow` request has been sent and not yet undone.
    ///
    /// Distinct from [`mapped`](Self::mapped), which follows `MapNotify`: a
    /// window manager begins managing a window when the map *request* reaches
    /// it, so between the request and the notify a window is managed and
    /// `mapped` is still false. `apply_fullscreen` needs the earlier boundary —
    /// see its docs for the fullscreen request that used to disappear into that
    /// gap.
    map_requested: bool,
    close_pending: bool,
    /// Whether [`WindowDesc::transparent`] was set: the window is on the
    /// connection's [`Argb`] visual rather than the root's.
    transparent: bool,
    /// What it was created as when it is a [`popup`]: its parent, the
    /// anchor it was last placed against, and its input.
    popup: Option<crate::PopupDesc>,
    /// What it was created as when it is a [`panel`].
    panel: Option<panel::Panel>,
    /// Whether [`WindowDesc::accept_drops`] was set.
    ///
    /// Recorded as well as advertised. `XdndAware` is a *window* property that
    /// anything in this process can write, so a window this backend was told
    /// not to accept drops for must not start reporting them because some host
    /// application or injected library published the property behind its back —
    /// the same second check the Win32 backend keeps over `WS_EX_ACCEPTFILES`.
    accept_drops: bool,
}

// ---------------------------------------------------------------------------
// The shell
// ---------------------------------------------------------------------------

/// A [`Shell`] backed by a real X server.
///
/// Constructed through [`open`](crate::open) or
/// [`open_backend`](crate::open_backend); see the [module docs](self) for what
/// this backend implements, what was cut, and where X11 differs from every
/// other implementation of this seam.
pub struct X11Shell {
    conn: Conn,
    windows: Pool<XWindow>,
    monitors: Vec<MonitorInfo>,
    /// RandR CRTC id → the [`MonitorId`] it was given, so an id is never reused
    /// within a session — the obligation [`monitor`](crate::monitor) states.
    monitor_ids: Vec<(u32, MonitorId)>,
    next_monitor_id: u32,
    next_request_id: u32,
    /// Device pixels per logical unit, from `Xft.dpi`. Global: X11 has no
    /// per-monitor scale.
    scale_factor: f64,
    keymap: Option<xkb::Keymap>,
    /// Keys currently held, for the degraded modifier path and for repeat
    /// detection.
    held: Vec<u8>,
    /// The most recent server timestamp seen, for requests that must quote one.
    last_server_time: u32,
    /// Whether the current timestamp probe's own `PropertyNotify` has arrived.
    ///
    /// `refresh_server_time` waits for this rather than for `last_server_time`
    /// to change: at ≥1 kHz event rates the server may stamp the probe with
    /// the same millisecond as the previous event, and the arrival of the
    /// probe is the one signal that does not depend on the stamp.
    timestamp_probe_seen: bool,
    /// Reads waiting on the selection owner; see [`selection`].
    reads: Vec<Read>,
    /// `INCR` transfers we are feeding to a peer.
    writes: Vec<Write>,
    /// What [`clipboard_offer`](Shell::clipboard_offer) published, and which
    /// window owns it.
    offers: Vec<(MimeType, Vec<u8>)>,
    owner_window: u32,
    /// The server timestamp the selection was acquired with.
    ///
    /// ICCCM's `TIMESTAMP` target answers with exactly this, and it must be the
    /// acquisition time rather than "now": a peer uses it to tell one ownership
    /// from the next.
    owner_time: u32,
    /// The one drag currently over this client, if any; see [`xdnd`].
    ///
    /// One, not a list: a drag is driven by a pointer grab the source holds and
    /// there is one core pointer, so a second `XdndEnter` before a `XdndLeave`
    /// is a protocol violation rather than a second drag.
    drag: Option<Drag>,
    /// A hidden cursor, created once and shared. `0` until something asks.
    blank_cursor: u32,
    /// The themed cursors loaded so far; see [`cursor`].
    cursors: cursor::Cursors,
    queue: VecDeque<ShellEvent>,
    time: TimeBase,
    caps: ShellCaps,
    /// Whether a window manager was running at startup.
    has_window_manager: bool,
    /// Whether `PropertyChange` is selected on the root, which the first
    /// panel does; see [`panel`].
    watching_root: bool,
    /// Whether the last drain stopped at its per-pump cap with libxcb's own
    /// event queue possibly still holding decoded events.
    ///
    /// The connection's descriptor cannot answer that question:
    /// `xcb_poll_for_event` drains the *socket* into that queue, so a burst
    /// past the cap leaves events waiting behind a descriptor with nothing
    /// readable on it. [`wait_events`](Shell::wait_events) reads this instead
    /// of sleeping on the poll; see [`input`].
    undrained_events: bool,
    /// The doorbell [`waker`](Shell::waker) hands out, made on the first ask
    /// and polled beside the connection from then on.
    wake: Option<std::sync::Arc<crate::linux::wake::WakePipe>>,
    /// [`Shell::request_frame`]s the next pump answers: X11 has no frame
    /// callback, so [`ShellCaps::FRAME_CALLBACK`] is clear.
    frames: crate::frame::FrameRequests,
    lost: Option<String>,
    /// Each window's AT-SPI adapter; see [`access`](crate::linux::access).
    #[cfg(feature = "accesskit")]
    access: crate::linux::access::Adapters,
}

impl core::fmt::Debug for X11Shell {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("X11Shell")
            .field("windows", &self.windows.len())
            .field("monitors", &self.monitors.len())
            .field("window_manager", &self.has_window_manager)
            .field("transfers", &(self.reads.len() + self.writes.len()))
            .field("queued_events", &self.queue.len())
            .field("connected", &self.lost.is_none())
            .finish()
    }
}

impl X11Shell {
    /// Connects to the server named by `DISPLAY`.
    ///
    /// Interns the atom table, queries RandR and XInput 2, reads the keymap and
    /// enumerates monitors — all before returning, and all with the request
    /// pipelining [`atoms`] describes, so the whole of it costs a handful of
    /// round trips rather than one per fact. Blocking here is correct: there is
    /// no frame loop yet, and the alternative is a shell that reports no
    /// monitors and no capabilities for the first few frames.
    ///
    /// # Errors
    ///
    /// [`ShellError::Connect`] if libxcb cannot be loaded, if `DISPLAY` names
    /// no server, or if the connection failed for any of the reasons
    /// [`Conn::has_error`] names.
    pub fn open() -> Result<Self, ShellError> {
        let lib = ffi::load().map_err(|detail| ShellError::Connect {
            backend: ShellBackend::X11,
            detail: detail.to_string(),
        })?;

        let mut screen_index: c_int = 0;
        // SAFETY: a null display name means "read `DISPLAY`", which is
        // `xcb_connect`'s documented behaviour, and `screen_index` is a live
        // local it writes the preferred screen number into.
        let connection = unsafe { (lib.connect)(ptr::null(), &raw mut screen_index) };
        // `xcb_connect` never returns null — it returns a connection with an
        // error latched — so the pointer is always valid to hand to
        // `xcb_disconnect`, and always has to be.
        let Some(connection) = NonNull::new(connection) else {
            return Err(ShellError::Connect {
                backend: ShellBackend::X11,
                detail: "xcb_connect returned null".to_string(),
            });
        };
        // SAFETY: the connection is live, whether or not it has an error.
        let error = unsafe { (lib.connection_has_error)(connection.as_ptr()) };
        if error != 0 {
            // SAFETY: the connection was returned by `xcb_connect` and is
            // released exactly once, here.
            unsafe { (lib.disconnect)(connection.as_ptr()) };
            return Err(ShellError::Connect {
                backend: ShellBackend::X11,
                detail: match std::env::var("DISPLAY") {
                    Ok(display) => format!("no X server at DISPLAY={display} (libxcb {error})"),
                    Err(_) => "DISPLAY is not set".to_string(),
                },
            });
        }

        // SAFETY: the connection is live and error-free, so the setup reply is
        // present and owned by libxcb for the connection's lifetime.
        let (screen, root, root_visual, screen_size, max_request_length) = unsafe {
            let setup = (lib.get_setup)(connection.as_ptr());
            if setup.is_null() {
                (lib.disconnect)(connection.as_ptr());
                return Err(ShellError::Connect {
                    backend: ShellBackend::X11,
                    detail: "the server sent no setup reply".to_string(),
                });
            }
            let mut iterator = (lib.setup_roots_iterator)(setup);
            for _ in 0..screen_index.max(0) {
                if iterator.rem <= 1 {
                    break;
                }
                (lib.screen_next)(&raw mut iterator);
            }
            if iterator.data.is_null() {
                (lib.disconnect)(connection.as_ptr());
                return Err(ShellError::Connect {
                    backend: ShellBackend::X11,
                    detail: "the server has no screens".to_string(),
                });
            }
            let screen = *iterator.data;
            (
                iterator.data,
                screen.root,
                screen.root_visual,
                PhysicalSize::new(
                    u32::from(screen.width_in_pixels),
                    u32::from(screen.height_in_pixels),
                ),
                (*setup).maximum_request_length,
            )
        };

        // SAFETY: the connection is live and error-free.
        let fd = unsafe { (lib.get_file_descriptor)(connection.as_ptr()) };
        // SAFETY: as above; `intern` only issues `InternAtom` requests.
        let atom_table = unsafe { Atoms::intern(lib, connection.as_ptr()) };

        let mut conn = Conn {
            lib,
            ext: ffi::load_ext(),
            connection,
            fd,
            root,
            root_visual,
            screen_size,
            atoms: atom_table,
            max_property_bytes: selection::max_property_bytes(max_request_length),
            randr_event_base: None,
            xi_opcode: None,
            shape: None,
            argb: None,
            main_device: None,
            detectable_auto_repeat: false,
        };
        conn.randr_event_base = conn.setup_randr();
        conn.xi_opcode = conn.setup_xinput2();
        conn.shape = conn.setup_shape();
        conn.argb = conn.setup_argb(screen, screen_index);
        conn.main_device = conn.dri3_device();
        conn.detectable_auto_repeat = conn.setup_detectable_auto_repeat();

        // SAFETY: the connection is live; libxkbcommon-x11 round-trips on it
        // and this shell is not `Send`, so nothing else can be using it.
        let keymap = unsafe { xkb::Keymap::from_x11_device(conn.raw().cast::<c_void>()) };

        let has_window_manager = conn.detect_window_manager();
        let scale_factor = conn.read_xft_scale();
        // SAFETY: the connection is live and error-free, and `screen` is the
        // screen from its setup reply, which libxcb keeps for as long as the
        // connection is open.
        let cursors = unsafe { cursor::Cursors::open(conn.ext.cursor, conn.raw(), screen) };

        let mut shell = Self {
            conn,
            windows: Pool::new(),
            monitors: Vec::new(),
            monitor_ids: Vec::new(),
            next_monitor_id: 1,
            next_request_id: 1,
            scale_factor,
            keymap,
            held: Vec::new(),
            last_server_time: ffi::value::CURRENT_TIME,
            timestamp_probe_seen: false,
            reads: Vec::new(),
            writes: Vec::new(),
            offers: Vec::new(),
            owner_window: 0,
            owner_time: ffi::value::CURRENT_TIME,
            drag: None,
            blank_cursor: 0,
            cursors,
            queue: VecDeque::new(),
            time: TimeBase::now(),
            caps: ShellCaps::empty(),
            has_window_manager,
            watching_root: false,
            undrained_events: false,
            wake: None,
            frames: crate::frame::FrameRequests::default(),
            lost: None,
            #[cfg(feature = "accesskit")]
            access: crate::linux::access::Adapters::default(),
        };
        shell.monitors = shell.enumerate_monitors();
        shell.caps = shell.latch_caps();
        shell.conn.flush();
        Ok(shell)
    }

    /// The capability set, computed once from what the server actually has.
    ///
    /// [`caps`](crate::caps) requires this to be latched, and X11 makes that
    /// easy in a way Wayland does not: an extension the server lacks at connect
    /// time cannot appear later, because extensions are a property of the
    /// server binary. What *can* change mid-session is the window manager —
    /// someone may start one — and that is exactly why the two window-manager
    /// bits are read here and never again. A renderer told at init that aspect
    /// hints are ignored must not be contradicted when a window manager
    /// appears three minutes in.
    fn latch_caps(&self) -> ShellCaps {
        let mut caps = ShellCaps::MULTI_WINDOW
            | ShellCaps::EVENT_WAIT
            | ShellCaps::CLIPBOARD
            // Every X11 client may move its own windows and is told where they
            // are, and — unlike Wayland — every monitor is a rectangle in one
            // device-pixel space. See `caps` on the trait impl for exactly what
            // this bit is claiming today.
            | ShellCaps::WINDOW_POSITION
            // `XWarpPointer`, which the seam names as this bit's X11 form.
            | ShellCaps::POINTER_WARP
            // `GrabPointer` with `confine_to` is confinement; lock is that plus
            // a hidden cursor and raw motion.
            | ShellCaps::POINTER_LOCK
            | ShellCaps::POINTER_CONFINE
            // `Xft.dpi` is an arbitrary integer, so 1.25 and 1.5 are ordinary
            // values here. See the module docs for how little of a *protocol*
            // that is.
            | ShellCaps::FRACTIONAL_SCALE;
        // A shape is applied through libxcb-cursor, so the bit needs the
        // library and a context on this connection; without them `set_cursor`
        // records a shape and applies nothing, and the clear bit says so.
        caps.set(ShellCaps::CURSOR_SHAPE, self.cursors.applies_shapes());
        // An input shape needs libxcb-shape and a server with SHAPE 1.1.
        caps.set(ShellCaps::INPUT_REGION, self.conn.shape.is_some());
        // A 32-bit visual, and something that blends by its alpha.
        caps.set(ShellCaps::TRANSPARENT, self.conn.argb.is_some());
        // Override-redirect windows this backend places itself, which need no
        // window manager; see [`popup`].
        caps.insert(ShellCaps::POPUP | ShellCaps::POPUP_REPOSITION);
        // Dock windows this backend places itself; only a window manager
        // reads a strut, so only one can reserve an edge. See [`panel`].
        caps.insert(ShellCaps::PANEL);
        caps.set(ShellCaps::PANEL_RESERVE, self.has_window_manager);

        // Both of these need a window manager, and a window manager is a
        // separate program that may simply not be running — the finding this
        // backend exists to record. Under bare `Xvfb` both are false and that
        // is the correct answer, not a degraded one.
        caps.set(ShellCaps::ASPECT_HINT_HONORED, self.has_window_manager);
        caps.set(ShellCaps::SERVER_DECORATIONS, self.has_window_manager);

        // XI2 is the only source of unaccelerated motion on X11; core
        // `MotionNotify` has pointer acceleration already applied and is
        // clamped at the screen edge, which is exactly what
        // `RAW_POINTER_MOTION` exists to distinguish.
        caps.set(ShellCaps::RAW_POINTER_MOTION, self.conn.xi_opcode.is_some());

        // Dead keys and Compose sequences, which need libxkbcommon **and** its
        // X11 companion resolved and the server to have had a keymap to give.
        // `TEXT_IME` stays clear: there is no XIM, IBus or Fcitx client here,
        // so no input method's pre-edit or commits ever reach this backend.
        caps.set(
            ShellCaps::TEXT_COMPOSE,
            xkb::x11_available() && self.keymap.is_some(),
        );

        // XDND, receiving. Unconditional and not latched from anything: the
        // protocol is client-to-client client messages plus a selection, so
        // there is no server extension and no window manager for it to depend
        // on — a drop works on a bare `Xvfb` with nothing else running. See
        // [`xdnd`].
        caps.insert(ShellCaps::DRAG_DROP);
        // AT-SPI is D-Bus, not X11: every window gets an adapter, which reaches
        // a reader whenever the session has an accessibility bus.
        #[cfg(feature = "accesskit")]
        caps.insert(ShellCaps::ACCESSIBILITY);
        // X11 has no viewporter and no equivalent: a client presents pixels at
        // the window's size, full stop. The renderer does the upscale blit.
        caps.remove(ShellCaps::HW_UPSCALE);
        caps
    }

    fn window(&self, window: WindowId) -> Result<&XWindow, ShellError> {
        self.windows
            .get(window.cast())
            .ok_or_else(|| ShellError::invalid_window(window))
    }

    fn window_mut(&mut self, window: WindowId) -> Result<&mut XWindow, ShellError> {
        self.windows
            .get_mut(window.cast())
            .ok_or_else(|| ShellError::invalid_window(window))
    }

    /// Drops everything a window that has gone away was carrying.
    ///
    /// Called from **both** ways a window dies — [`Shell::destroy_window`] and
    /// a server-driven `DestroyNotify` — because the two used to disagree, and
    /// each of them was wrong in its own direction: the explicit path dropped
    /// outstanding reads and left `writes` alone, and the `DestroyNotify` path
    /// left the reads *alive*, so two seconds later `service_transfers` emitted
    /// a [`ClipboardData`](ShellEvent::ClipboardData) naming a window it had
    /// already reported as [`WindowDestroyed`](ShellEvent::WindowDestroyed).
    ///
    /// # Why an outstanding read is dropped rather than answered
    ///
    /// [Obligation 4](Shell) is about *accepted* requests, and an answer has to
    /// name the window it was asked for. Emitting one for a handle the consumer
    /// has just been told is stale would break
    /// [obligation 1](Shell) — the stronger of the two, because a consumer can
    /// see a stale handle and cannot see a request that will never be answered
    /// on a window it no longer has. `HeadlessShell::resolve_reads` makes the
    /// same call for the same reason, and this is the two backends agreeing.
    fn forget_selection_state(&mut self, window: WindowId, xid: u32) {
        // A drop whose payload was still arriving is dropped like any other
        // read — and its *source* still has to be released. A source blocks its
        // own drag loop on `XdndFinished` and cannot see that the window it was
        // talking to has gone, so the one thing that must not happen here is
        // silence. The answer says the drop was not taken, which it was not.
        let orphaned: Vec<Delivery> = self
            .reads
            .iter()
            .filter(|read| read.window == window)
            .map(|read| read.delivery.clone())
            .collect();
        self.reads.retain(|read| read.window != window);
        for delivery in &orphaned {
            self.abandon_drop(xid, delivery);
        }
        // A drag still in the air over a window that has gone away. The same
        // argument: an `XdndStatus` naming a destroyed window is answered by
        // the server with a `BadWindow` nobody reads, and a `DroppedFile` for
        // it would break obligation 1.
        self.forget_drag(window);
        if self.owner_window == xid {
            // A selection owned by a window that has stopped existing is a
            // clipboard nobody can ever read: the server would keep naming a
            // dead window as the owner until some other client claimed it. The
            // outstanding writes are answers on that selection, so they go with
            // it — exactly as they do when `clipboard_offer` releases it.
            self.conn
                .set_selection_owner(ffi::value::NONE, self.last_server_time);
            self.offers.clear();
            self.writes.clear();
            self.owner_window = 0;
            self.owner_time = ffi::value::CURRENT_TIME;
        }
    }

    /// The window this shell currently holds the pointer grab for, if any.
    ///
    /// Derived rather than stored, because an X11 grab is *per client*: there
    /// is at most one, and [`XWindow::pointer_mode`] already records which
    /// window asked for it — set only after the `GrabPointer` succeeded. A
    /// separate field would be a second source of truth that a destroyed window
    /// could leave stale.
    fn grab_holder(&self) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|(_, state)| state.pointer_mode.is_captured())
            .map(|(handle, _)| handle.cast())
    }

    /// The [`WindowId`] owning an XID, for routing an incoming event.
    fn window_by_xid(&self, xid: u32) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|(_, window)| window.id == xid)
            .map(|(handle, _)| handle.cast())
    }

    fn unsupported(what: &'static str) -> ShellError {
        ShellError::Unsupported {
            backend: ShellBackend::X11,
            what,
        }
    }

    /// Aligns event timestamps with an engine
    /// [`TimeSource`](crcbl_core::time::TimeSource).
    ///
    /// See [`Shell::align_event_clock`], which this implements.
    pub fn align_time_base(&mut self, elapsed: Duration) {
        self.time.align(elapsed);
    }
}

mod connect;
mod connection;
mod cursor;
mod input;
mod monitors;
mod panel;
mod popup;
mod shell;
mod time;
mod window;
mod xdnd;
mod xselection;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_input_devices_are_distinct_and_not_the_unknown_one() {
        // `DeviceId::UNKNOWN` means "the backend could not say". This backend
        // can say which *kind*, even though core X11 cannot say which mouse.
        assert_ne!(KEYBOARD_DEVICE, POINTER_DEVICE);
        assert_ne!(KEYBOARD_DEVICE, DeviceId::UNKNOWN);
        assert_ne!(POINTER_DEVICE, DeviceId::UNKNOWN);
    }
}
