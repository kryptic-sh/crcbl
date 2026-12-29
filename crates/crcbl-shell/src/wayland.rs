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
mod configure;
mod connection;
mod constraints;
mod cursor_shape;
mod data;
mod data_device;
mod dispatch;
mod dmabuf;
mod fd;
pub mod ffi;
mod frame;
mod input;
mod layer;
mod outputs;
mod owed;
mod popup;
mod present;
pub mod protocol;
mod region;
mod registry;
mod repeat;
mod seat;
mod shell;
mod text_input;
mod time;
mod window;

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

use core::ptr;
use core::time::Duration;
#[cfg(doc)]
use crcbl_core::SurfaceTarget;
use std::collections::VecDeque;

use crcbl_core::Pool;
use crcbl_wayland::Display;

use crate::{
    LogicalSize,
    MonitorInfo,
    ShellBackend,
    ShellCaps,
    ShellError,
    ShellEvent,
    WindowId,
};
#[cfg(doc)]
use crate::{
    PointerMode,
    Shell,
    WindowConfiguration,
    WindowRole,
};

use configure::{
    round_logical,
    set_viewport,
};
use connection::{
    Conn,
    Singleton,
};
use data::{
    HeldRead,
    Transfer,
};
use dispatch::{
    ObjectKind,
    RawEvent,
    Sink,
};
use ffi::WlProxy;
use outputs::Output;
use protocol::fractional_scale::wp_fractional_scale_manager_v1;
use protocol::viewporter::wp_viewporter;
use protocol::wayland::wl_output;
use protocol::xdg_output::zxdg_output_v1;
use protocol::xdg_shell::xdg_wm_base;
#[cfg(doc)]
use registry::COMPOSITOR_VERSION;
use repeat::{
    Repeat,
    RepeatKeyRequest,
};
use seat::{
    PointerFrame,
    Seat,
    axis_slot,
};
#[cfg(doc)]
use shell::TRANSFER_POLL;
use time::TimeBase;
use window::{
    PendingConfigure,
    WlWindow,
    optional,
    retire_present,
};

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

#[cfg(test)]
mod tests;
