//! [`AppKitShell`] — the shell itself, the event pump, and the [`Shell`]
//! implementation.

use core::ptr::{self, NonNull};
use core::time::Duration;
use std::collections::VecDeque;
use std::rc::Rc;

use crcbl_core::{Pool, SurfaceTarget};

use crate::preedit::Composing;
use crate::{
    ClipboardContent, ClipboardOffer, ClipboardRequestId, CloseReply, CursorIcon, DisplayMode,
    LogicalSize, MimeType, MonitorId, MonitorInfo, PhysicalPoint, PhysicalRect, PointerMode,
    ReceivedMime, Shell, ShellBackend, ShellCaps, ShellError, ShellEvent, SizeConstraints,
    TextPurpose, WindowConfiguration, WindowDesc, WindowId, WindowState,
};

use super::TimeBase;
use super::app::{self, Delegate, Shared};
use super::events::RawEvent;
use super::ffi::{self, Id, NSRect, Pool as AutoreleasePool, Sel, value};
use super::geometry;
use super::input;
use super::keys::{self, Secure, SecureInput};
use super::monitors::{self, Screen};
use super::panel::Panel;
use super::pasteboard;
use super::pointer::Visibility;
use super::window;

/// Why [`AppKitShell::wait`] came back.
///
/// `nextEventMatchingMask:untilDate:inMode:dequeue:` answers `nil` on a timeout
/// and an `NSEvent` otherwise, and those two are *the same duration* when the
/// event was already queued. Naming them is what makes
/// [`EVENT_WAIT`](ShellCaps::EVENT_WAIT) assertable as a mechanism rather than
/// as a stopwatch reading — the lesson the Win32 half of P5C paid a CI round
/// trip for, transferred here rather than relearned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wake {
    /// The date passed with nothing to deliver: the wait slept, which is what
    /// [`EVENT_WAIT`](ShellCaps::EVENT_WAIT) promises is possible.
    TimedOut,
    /// An event was dequeued — either it arrived during the wait, or it was
    /// already there. Correct behaviour, and indistinguishable from a broken
    /// wait unless the queue is known to have been empty.
    Event,
    /// A [`ShellWaker`](crate::ShellWaker) rang: its event arrived during the
    /// wait, or a pump took it before the wait began.
    Woken,
}

/// The windowed style mask and frame a borderless window will be restored to.
///
/// Captured on the way into [`DisplayMode::Borderless`] and applied verbatim on
/// the way out; see [`window`] for why there is no `WINDOWPLACEMENT` equivalent
/// to save.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Saved {
    /// `styleMask` as it was.
    pub mask: usize,
    /// `frame` as it was, in AppKit points.
    pub frame: NSRect,
}

/// One window.
#[derive(Debug)]
pub(super) struct AppWindow {
    /// The `NSWindow`. Owned: released by `destroy_window` or `Drop`.
    pub window: Id,
    /// The content view, owned by the window.
    pub view: Id,
    /// The `CAMetalLayer`, which is what [`SurfaceTarget::AppKit`] carries.
    /// Retained by this shell as well as by the view.
    pub layer: Id,
    /// The same pointer as the integer the raw queue matches on.
    pub key: usize,
    title: String,
    /// The **windowed** size that was asked for. Kept because a window created
    /// borderless has no saved frame to be restored to, and
    /// [`apply_mode`](AppKitShell::apply_mode) has to build one.
    pub requested_size: LogicalSize,
    requested_mode: DisplayMode,
    requested_constraints: SizeConstraints,
    pub resizable: bool,
    /// `backingScaleFactor`. 1.0 or 2.0 and nothing between; see
    /// [`geometry::usable_scale`].
    pub scale: f64,
    configuration: Option<WindowConfiguration>,
    /// The configuration AppKit has already told us about, waiting to be
    /// published on the next [`pump`](Shell::pump).
    ///
    /// The same shape as the X11 and Win32 backends', and for the same reason:
    /// the size is known synchronously, and the only thing making the caller
    /// wait is that [`WindowState::size`] is defined as `None` until a
    /// [`Resized`](ShellEvent::Resized) has been delivered.
    pending: Option<WindowConfiguration>,
    /// The last configuration published, so that the notification storm of a
    /// live resize does not produce a run of identical
    /// [`Resized`](ShellEvent::Resized) events.
    last_config: Option<WindowConfiguration>,
    /// The mode in effect. On AppKit this is whatever was last applied — there
    /// is no window manager to disagree — but the *screen* in it is read back
    /// rather than assumed.
    pub effective_mode: DisplayMode,
    pub saved: Option<Saved>,
    /// The cursor last asked for, `None` for "never asked" and `Some(None)` for
    /// "hide it". See [`set_cursor`](AppKitShell::set_cursor).
    cursor: Option<Option<CursorIcon>>,
    /// The pointer mode in effect for this window.
    pub(super) pointer_mode: PointerMode,
    /// Whether [`WindowDesc::accept_drops`] was set.
    ///
    /// The system enforces this already — an unregistered view receives no
    /// `NSDraggingDestination` message at all — so this is the second half of
    /// the gate rather than the whole of it, for the case the system cannot
    /// cover: registration is a property of the *view*, and anything else in
    /// the process could register ours. See [`view`](super::view).
    pub(super) accept_drops: bool,
    /// Whether [`WindowDesc::transparent`] was set, and so whether the window
    /// and its layer were made non-opaque. Handed on in
    /// [`SurfaceTarget::AppKit`], so the presenter keeps the layer that way.
    transparent: bool,
    pub(super) focused: bool,
    close_pending: bool,
    /// What a panel was created with, or last given by
    /// [`set_panel`](Shell::set_panel), so it can be placed again; `None` for
    /// every other window. See [`panel`](super::panel).
    pub(super) panel: Option<Panel>,
    /// A panel's [`PanelDesc::namespace`](crate::PanelDesc::namespace), which
    /// places nothing here and is kept only so that `set_panel` refuses a
    /// change to it as every backend does. Empty for every other window.
    pub(super) panel_namespace: String,
    /// What a popup was created with, or last repositioned to: its input,
    /// which decides how it is shown and whether losing the keyboard
    /// dismisses it, and its parent, which destroys it when it goes. `None`
    /// for every other window. See [`popup`](super::popup).
    pub(super) popup: Option<crate::PopupDesc>,
}

impl AppWindow {
    /// Whether this window has asked for the cursor to be hidden.
    ///
    /// Distinct from "has never asked", which is why the field is a nested
    /// [`Option`]: a window that never called
    /// [`set_cursor`](Shell::set_cursor) wants the arrow, not nothing.
    pub(super) fn cursor_hidden(&self) -> bool {
        self.cursor == Some(None)
    }
}

/// A [`Shell`] backed by AppKit.
///
/// Constructed through [`open`](crate::open) or
/// [`open_backend`](crate::open_backend); see the [module docs](super) for what
/// this backend implements, what waits for M2 and M3, and where macOS differs
/// from every other implementation of this seam.
pub struct AppKitShell {
    /// The `NSApplication` singleton, which the runtime owns for the life of the
    /// process.
    app: Id,
    /// Whether this process was allowed to become a regular, focusable
    /// application. See [`app::Bootstrap`].
    policy_accepted: bool,
    /// The delegate, **declared before the [`Shared`] it points into**.
    ///
    /// Rust drops a struct's fields in declaration order, so this is what makes
    /// [`Delegate::drop`] — which removes the `DELEGATES` entry — run while the
    /// `Rc` below is still alive. The order is load-bearing rather than
    /// incidental: a delegate still in that table can be handed a [`Shared`]
    /// that has already been freed, and the two lines being the other way round
    /// is a use-after-free waiting for a callback to arrive between them.
    delegate: Delegate,
    /// What the delegate callbacks write into.
    ///
    /// An `Rc` because [`Delegate`] holds a raw pointer into it that must stay
    /// valid for as long as the delegate is registered, which the field above
    /// guarantees by being dropped first.
    shared: Rc<Shared>,
    windows: Pool<AppWindow>,
    /// The screens in AppKit's own space, for placement. See [`monitors`] for
    /// why both forms are kept.
    pub(super) screens: Vec<Screen>,
    monitors: Vec<MonitorInfo>,
    /// `CGDirectDisplayID` → the [`MonitorId`] it was given, so an id is never
    /// reused within a session — the obligation [`monitor`](crate::monitor)
    /// states.
    pub(super) monitor_ids: Vec<(u32, MonitorId)>,
    pub(super) next_monitor_id: u32,
    queue: VecDeque<ShellEvent>,
    /// The presentation options last written to `NSApplication`, so that the
    /// process-wide setting is touched only when it changes.
    presentation: usize,
    /// Puts `-[NSEvent timestamp]` on the engine's clock. See [`TimeBase`].
    pub(super) time: TimeBase,
    /// The `+[NSCursor hide]` count this shell holds, kept balanced.
    pub(super) visibility: Visibility,
    /// The next [`ClipboardRequestId`], which is unique for the session.
    ///
    /// A counter rather than a slot map: nothing outlives the
    /// [`clipboard_request`](Shell::clipboard_request) that issued it, because
    /// the answer is queued before that call returns — see there.
    next_request: u32,
    /// Whether this shell currently has the mouse disconnected from the cursor.
    ///
    /// Desktop-wide state, so it is tracked and handed back exactly as the
    /// presentation options are — see [`input`], which argues why losing focus
    /// releases it.
    pub(super) pointer_frozen: bool,
    /// The doorbell [`waker`](Shell::waker) hands out, made on the first ask.
    wake: Option<std::sync::Arc<super::wake::AppKitWake>>,
    /// Whether a drain took a ring's event since the last wait, which ends
    /// that wait at once — see [`wait`](Self::wait).
    woken: bool,
    /// The windows showing a pre-edit, so each composition ends once.
    pub(super) composing: Composing,
    /// The `EnableSecureEventInput` this shell holds, kept balanced. See
    /// [`refresh_secure_input`](Self::refresh_secure_input).
    secure_input: SecureInput,
    /// [`Shell::request_frame`]s the next pump answers; see
    /// [`caps`](Shell::caps) for why [`ShellCaps::FRAME_CALLBACK`] is clear.
    frames: crate::frame::FrameRequests,
    caps: ShellCaps,
}

impl core::fmt::Debug for AppKitShell {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AppKitShell")
            .field("windows", &self.windows.len())
            .field("monitors", &self.monitors.len())
            .field("queued_events", &self.queue.len())
            .field("policy_accepted", &self.policy_accepted)
            .finish()
    }
}

impl AppKitShell {
    /// Brings `NSApplication` up, builds the delegate and enumerates the
    /// screens.
    ///
    /// There is no connection to make in the Linux sense — the window server is
    /// reached by loading AppKit — so the things that can genuinely fail are the
    /// thread, the singleton and the runtime-built classes.
    ///
    /// # Errors
    ///
    /// [`ShellError::Backend`] if this is not the process's main thread — see
    /// [`app`], which is where that rule is argued and where the consequence
    /// for the test suite is written down — or [`ShellError::Connect`] if
    /// `NSApplication` is not in this image or its singleton could not be
    /// created, which is what a process with no WindowServer session looks
    /// like.
    pub fn open() -> Result<Self, ShellError> {
        app::require_main_thread()?;
        let _pool = AutoreleasePool::push();
        let bootstrap = app::bootstrap()?;
        let shared = Rc::new(Shared::default());
        let delegate = Delegate::new(Rc::as_ptr(&shared))?;

        let mut shell = Self {
            app: bootstrap.app,
            policy_accepted: bootstrap.policy_accepted,
            shared,
            delegate,
            windows: Pool::new(),
            screens: Vec::new(),
            monitors: Vec::new(),
            monitor_ids: Vec::new(),
            next_monitor_id: 1,
            queue: VecDeque::new(),
            presentation: value::PRESENTATION_DEFAULT,
            time: TimeBase::at(input::now_seconds()),
            visibility: Visibility::default(),
            next_request: 1,
            pointer_frozen: false,
            wake: None,
            woken: false,
            composing: Composing::default(),
            secure_input: SecureInput::default(),
            frames: crate::frame::FrameRequests::default(),
            caps: super::caps(),
        };
        // SAFETY: the main thread, with a pool in scope.
        let (screens, monitors) = unsafe { monitors::enumerate(&mut shell) };
        shell.screens = screens;
        shell.monitors = monitors;
        Ok(shell)
    }

    pub(super) fn window(&self, handle: WindowId) -> Result<&AppWindow, ShellError> {
        self.windows
            .get(handle.cast())
            .ok_or_else(|| ShellError::invalid_window(handle))
    }

    pub(super) fn window_mut(&mut self, handle: WindowId) -> Result<&mut AppWindow, ShellError> {
        self.windows
            .get_mut(handle.cast())
            .ok_or_else(|| ShellError::invalid_window(handle))
    }

    /// The [`WindowId`] owning an `NSWindow *`, for routing a raw event.
    fn window_by_key(&self, key: usize) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|(_, state)| state.key == key)
            .map(|(handle, _)| handle.cast())
    }

    /// Every live window, by the handle the seam names it with.
    pub(super) fn windows_iter(&self) -> impl Iterator<Item = (WindowId, &AppWindow)> {
        self.windows
            .iter()
            .map(|(handle, state)| (handle.cast(), state))
    }

    /// Queues an event for the current [`pump`](Shell::pump) to deliver.
    pub(super) fn queue_event(&mut self, event: ShellEvent) {
        self.queue.push_back(event);
    }

    /// Claims the oldest string the input method committed for a window.
    ///
    /// See [`events`](super::events): the marker keeps the commit's place in the
    /// stream and the string itself is queued beside it, because a `String`
    /// cannot live in a [`Copy`] enum.
    pub(super) fn shared_text(&self, window: usize) -> Option<String> {
        self.shared.take_text(window)
    }

    /// Claims the oldest pre-edit the input method set for a window, as text
    /// and a byte cursor — the pre-edit counterpart of
    /// [`shared_text`](Self::shared_text).
    pub(super) fn shared_preedit(&self, window: usize) -> Option<(String, Option<usize>)> {
        self.shared.take_preedit(window)
    }

    /// Records the `NSCursor` a window wants, for `cursorUpdate:` to apply.
    pub(super) fn record_cursor(&self, window: usize, cursor: usize) {
        self.shared.set_cursor(window, cursor);
    }

    /// Claims the paths of the oldest drop delivered on a window.
    ///
    /// The drop counterpart of [`shared_text`](Self::shared_text), and for the
    /// same reason: the marker keeps the drop's place in the stream and the
    /// paths are queued beside it, because a `Vec<PathBuf>` cannot live in a
    /// [`Copy`] enum.
    pub(super) fn shared_drop(&self, window: usize) -> Option<Vec<std::path::PathBuf>> {
        self.shared.take_drop(window)
    }

    /// Discards any queued answer to a clipboard read for `window`.
    ///
    /// The one case where an accepted read is not answered, and it is
    /// [obligation 1](Shell) winning over [obligation 4](Shell): an answer names
    /// the window it was asked for, and emitting one for a handle the consumer
    /// has already been told is stale is the stronger violation. The X11 and
    /// Win32 backends both name the same exception.
    fn drop_clipboard_answers(&mut self, window: WindowId) {
        self.queue.retain(|event| {
            !matches!(event, ShellEvent::ClipboardData { window: asked, .. } if *asked == window)
        });
    }

    /// The clipboard's content in `mime`, read now.
    ///
    /// The whole of the read, and it is synchronous because a pasteboard is
    /// *content the server holds* rather than an owner to negotiate with — see
    /// [`pasteboard`]. The three outcomes are the three
    /// [`ClipboardContent`] means:
    ///
    /// * **AppKit could not be reached at all** — no `NSPasteboard` class, no
    ///   general pasteboard, a type identifier that could not be made into an
    ///   `NSString` — is [`Unavailable`](ClipboardContent::Unavailable). There
    ///   may well be something on the pasteboard; we could not ask.
    /// * **The type is not there** — [`Empty`](ClipboardContent::Empty), which
    ///   the seam defines as merging "holds nothing" with "holds nothing in
    ///   that format". Both are true here and neither is a failure.
    /// * **Anything else** — [`Bytes`](ClipboardContent::Bytes), possibly
    ///   empty, which is a successful transfer of nothing.
    fn read_pasteboard(mime: MimeType) -> ClipboardContent {
        let kind = pasteboard::pasteboard_type(mime);
        if kind.contains('\0') {
            // A type identifier is an `NSString` built from a NUL-terminated
            // buffer, so an interior NUL would silently truncate it and read
            // some *other* format. Only `MimeType::Other` can carry one.
            crcbl_core::log::warn!(
                "the pasteboard type for {mime} contains a NUL byte and cannot be named"
            );
            return ClipboardContent::Unavailable;
        }
        // SAFETY: the main thread — a `Shell` is not `Send` — inside the pool
        // the caller holds.
        let Some(board) = (unsafe { pasteboard::general() }) else {
            crcbl_core::log::warn!(
                "+[NSPasteboard generalPasteboard] answered nil; nothing can be pasted"
            );
            return ClipboardContent::Unavailable;
        };
        // SAFETY: a live pasteboard, on the main thread with a pool in scope.
        match unsafe { pasteboard::get(board, kind) } {
            Some(bytes) => ClipboardContent::Bytes(bytes),
            None => ClipboardContent::Empty,
        }
    }

    /// Which of the enumerated screens a window is on.
    ///
    /// `None` when the window is off every screen — which AppKit reports as a
    /// `nil` `screen` and is a real state for a window ordered out — or when the
    /// display it names is one this shell has not enumerated, which is a hotplug
    /// between the two.
    /// AppKit or the shell asked for a window to go: `windowShouldClose:`, or
    /// a panel's screen being detached.
    ///
    /// One request until it is answered, as on the other backends.
    pub(super) fn close_requested(&mut self, handle: WindowId) {
        let Ok(state) = self.window_mut(handle) else {
            return;
        };
        if state.close_pending {
            return;
        }
        state.close_pending = true;
        self.queue
            .push_back(ShellEvent::CloseRequested { window: handle });
    }

    pub(super) fn screen_of(&self, window: Id) -> Option<MonitorId> {
        // SAFETY: a live window of this shell; `screen` is an accessor that may
        // answer nil.
        let screen = unsafe { ffi::msg(window, ffi::sel(c"screen")) };
        if screen.is_null() {
            return None;
        }
        // SAFETY: a live `NSScreen`, on the main thread, with a pool in scope —
        // every caller of this is inside one.
        let display = unsafe { monitors::display_id(screen) }?;
        self.monitor_ids
            .iter()
            .find(|(known, _)| *known == display)
            .map(|(_, id)| *id)
    }

    /// Puts the menu bar and the Dock where the current set of windows wants
    /// them.
    ///
    /// Presentation options are a **process** property — there is one menu bar —
    /// so they cannot be a per-window setting the way a style mask is. This is
    /// the Win32 backend's cursor-clip problem in a different costume, and it
    /// gets the same answer: the shell owns the desktop-wide state, derives it
    /// from all its windows, and hands it back on the way out.
    ///
    /// Written only when it changes, because `setPresentationOptions:` is a
    /// visible transition rather than an idempotent assignment.
    pub(super) fn refresh_presentation(&mut self) {
        let borderless = self
            .windows
            .iter()
            .any(|(_, state)| state.effective_mode.is_borderless());
        // Through `geometry` rather than inline, so the pairing rule — the
        // menu-bar bit is only legal beside a Dock bit, and an illegal
        // combination *raises* — is enforced in the one place that has a test.
        let wanted = geometry::presentation_options(if borderless {
            DisplayMode::Borderless { monitor: None }
        } else {
            DisplayMode::Windowed
        });
        if wanted == self.presentation {
            crcbl_core::log::debug!("presentation: already {wanted:#x}, nothing sent");
            return;
        }
        // **Printed before the send, not after.** `setPresentationOptions:`
        // raises on a combination it dislikes, and an Objective-C exception
        // unwinding into Rust aborts the process — so a line printed afterwards
        // is a line that never runs on the one occasion it is wanted. This
        // backend has already paid for a `crcbl_core::log::warn!` with no logger behind it
        // and for a duration where a value belonged; a diagnostic that reports
        // only on the paths that did not fail is the same defect again.
        crcbl_core::log::debug!(
            "presentation: setting {wanted:#x} (was {:#x}), borderless windows {borderless}, \
             {} window(s)",
            self.presentation,
            self.windows.len()
        );
        self.presentation = wanted;
        // SAFETY: `self.app` is the live `NSApplication` singleton, and `wanted`
        // is one of the two combinations `geometry::presentation_options`
        // produces — never the menu-bar bit on its own, which would raise.
        unsafe { ffi::msg_set_usize(self.app, ffi::sel(c"setPresentationOptions:"), wanted) };
        crcbl_core::log::debug!("presentation: {wanted:#x} accepted");
    }

    /// Holds secure event input while the window with the keyboard has a
    /// password or PIN field, and gives it back otherwise.
    ///
    /// Desktop-wide state again, with the presentation options' answer: derived
    /// from every window, written only when it changes, and handed back on the
    /// way out. Called wherever either input changes — a field set or cleared,
    /// the keyboard moving, a window going — so no exit path can leave the
    /// enable behind. [`keys::SecureInput`] is what keeps the session-wide
    /// count paired, and [`keys::wants_secure_input`] the rule.
    pub(super) fn refresh_secure_input(&mut self) {
        let wanted = self.windows.iter().any(|(_, state)| {
            keys::wants_secure_input(state.focused, self.shared.field_of(state.key))
        });
        Self::apply_secure_input(&mut self.secure_input, wanted);
    }

    /// Makes the call `secure` owes `wanted`, if any.
    ///
    /// A failed enable is not held: the system's count did not move, so a
    /// later disable would cancel somebody else's. The state is put back, the
    /// way [`refresh_pointer_capture`](Self::refresh_pointer_capture) puts its
    /// own back, and the failure is said out loud.
    fn apply_secure_input(secure: &mut SecureInput, wanted: bool) {
        let status = match secure.want(wanted) {
            Secure::Nothing => return,
            // SAFETY: takes nothing and returns an `OSStatus`; nothing of ours
            // is read.
            Secure::Enable => unsafe { ffi::EnableSecureEventInput() },
            // SAFETY: as above.
            Secure::Disable => unsafe { ffi::DisableSecureEventInput() },
        };
        if status != 0 {
            crcbl_core::log::warn!(
                "{} returned OSStatus {status}",
                if wanted {
                    "EnableSecureEventInput"
                } else {
                    "DisableSecureEventInput"
                }
            );
            if wanted {
                secure.want(false);
            }
        }
    }

    /// Recomputes a window's configuration from AppKit and queues it if it
    /// changed.
    ///
    /// **The whole of the resize path**, and it reads rather than being told:
    /// AppKit's geometry is state, so the notification only says "look again".
    /// See [`events`](super::events) for why that is the one place this backend
    /// is simpler than the Windows one.
    fn refresh_configuration(&mut self, handle: WindowId) {
        let Ok(state) = self.window(handle) else {
            return;
        };
        let (window, view, layer) = (state.window, state.view, state.layer);
        let effective_mode = state.effective_mode;
        // SAFETY: a live window and its live view, on the main thread.
        let scale = unsafe { window::backing_scale(window) };
        // SAFETY: the layer and its host are alive for as long as the window is.
        unsafe { window::size_layer(layer, view, scale) };
        // SAFETY: a live view whose window device exists.
        let size = unsafe { window::backing_size(view) };
        let mode = match effective_mode {
            DisplayMode::Borderless { monitor: recorded } => DisplayMode::Borderless {
                // The window may have moved: `windowDidChangeScreen:` fires when it
                // is dragged to another display, and `effective_mode` is written only
                // by `apply_mode` — so the recorded monitor goes stale, and when the
                // move leaves size and scale unchanged the `last_config` comparison
                // below would publish nothing. Re-derive it from the screen the
                // window is on now; a window on no screen keeps the last known
                // monitor rather than claiming it cannot say.
                monitor: self.screen_of(window).or(recorded),
            },
            other => other,
        };
        let Ok(state) = self.window_mut(handle) else {
            return;
        };
        state.scale = scale;
        let config = WindowConfiguration {
            size,
            scale_factor: scale,
            mode,
        };
        // A live resize delivers a notification per frame; only a *change* is an
        // event. Comparing the whole configuration rather than the size alone
        // is what makes a scale change with an unchanged pixel extent — a
        // window dragged between two displays that happen to agree — still
        // reportable.
        if state.last_config == Some(config) {
            return;
        }
        state.last_config = Some(config);
        state.pending = Some(config);
    }

    /// Turns what the delegate recorded into shell state and events.
    ///
    /// Takes the whole queue first, so no borrow is held while this calls back
    /// into AppKit — several of these branches do, and a callback re-entering
    /// [`Shared`] while it was borrowed would panic.
    fn translate(&mut self) {
        for event in self.shared.take_events() {
            let handle = event.window().and_then(|key| self.window_by_key(key));
            match event {
                RawEvent::Resized { .. } | RawEvent::BackingChanged { .. } => {
                    let Some(handle) = handle else { continue };
                    self.refresh_configuration(handle);
                }
                RawEvent::Focus { focused, .. } => {
                    let Some(handle) = handle else { continue };
                    if let Ok(state) = self.window_mut(handle) {
                        state.focused = focused;
                    }
                    // **Before the event is queued**, not after: the pointer
                    // freeze is desktop-wide, so a shell that let a background
                    // window keep it would take the cursor away from every
                    // other application for as long as the consumer took to
                    // notice. See `input`.
                    self.refresh_pointer_capture();
                    self.refresh_cursor_visibility();
                    self.refresh_secure_input();
                    self.queue.push_back(ShellEvent::Focus {
                        window: handle,
                        focused,
                    });
                    // A grabbing popup is dismissed by no longer being key: a
                    // click outside it made something else key.
                    let grabbing = self.window(handle).is_ok_and(|state| {
                        state
                            .popup
                            .is_some_and(|popup| popup.input == crate::PopupInput::Grab)
                    });
                    if !focused && grabbing {
                        self.close_requested(handle);
                    }
                }
                RawEvent::CloseRequested { .. } => {
                    let Some(handle) = handle else { continue };
                    self.close_requested(handle);
                }
                RawEvent::Closed { .. } => {
                    // Only reachable when the window went away without this
                    // shell asking — `destroy_window` clears the delegate
                    // *before* closing, so its own `windowWillClose:` is never
                    // recorded and no second `WindowDestroyed` is reported.
                    let Some(handle) = handle else { continue };
                    if let Some(removed) = self.windows.remove(handle.cast()) {
                        self.shared.forget(removed.key);
                        self.composing.forget(handle);
                        // SAFETY: the window is closing itself, so only this
                        // shell's own references are released here.
                        unsafe { release_window(removed.window, removed.layer, false) };
                        self.drop_clipboard_answers(handle);
                        self.queue
                            .push_back(ShellEvent::WindowDestroyed { window: handle });
                        self.refresh_presentation();
                        self.refresh_pointer_capture();
                        self.refresh_cursor_visibility();
                        self.refresh_secure_input();
                    }
                }
                RawEvent::ScreensChanged => {
                    let (screens, monitors) = {
                        // SAFETY: the main thread, inside the pool `pump` holds.
                        unsafe { monitors::enumerate(self) }
                    };
                    self.screens = screens;
                    let removed =
                        crate::monitor::queue_removed(&self.monitors, &monitors, &mut self.queue);
                    self.monitors = monitors;
                    self.place_panels(&removed);
                    self.queue.push_back(ShellEvent::MonitorsChanged);
                }
                RawEvent::Key { .. }
                | RawEvent::FlagsChanged { .. }
                | RawEvent::TextCommitted { .. }
                | RawEvent::Preedit { .. }
                | RawEvent::PointerMotion { .. }
                | RawEvent::PointerFocus { .. }
                | RawEvent::Button { .. }
                | RawEvent::FilesDropped { .. }
                | RawEvent::Scroll { .. } => self.translate_input(event, handle),
            }
        }
    }

    /// Publishes configurations AppKit has already told us about.
    ///
    /// A copy of the X11 and Win32 backends', for the reason they both give: a
    /// scale change is emitted **before** the resize it came with, because a
    /// consumer that recreates a swapchain on `Resized` must already know the
    /// scale it is recreating at.
    fn publish_configurations(&mut self) {
        let ready: Vec<(WindowId, WindowConfiguration)> = self
            .windows
            .iter_mut()
            .filter_map(|(handle, state)| {
                state.pending.take().map(|config| (handle.cast(), config))
            })
            .collect();
        for (handle, config) in ready {
            let previous = self
                .windows
                .get(handle.cast())
                .and_then(|state| state.configuration);
            if let Some(state) = self.windows.get_mut(handle.cast()) {
                state.configuration = Some(config);
            }
            if previous.is_some_and(|previous| {
                (previous.scale_factor - config.scale_factor).abs() > f64::EPSILON
            }) {
                self.queue.push_back(ShellEvent::ScaleFactorChanged {
                    window: handle,
                    scale_factor: config.scale_factor,
                    size: config.size,
                });
            }
            self.queue.push_back(ShellEvent::Resized {
                window: handle,
                size: config.size,
                scale_factor: config.scale_factor,
            });
        }
    }

    /// Dequeues and dispatches everything `NSApplication` has, without blocking.
    ///
    /// `dequeue: YES` with `untilDate:[NSDate distantPast]` is AppKit's
    /// "whatever is there, right now" — the same shape as `PeekMessageW` with
    /// `PM_REMOVE`. `sendEvent:` is what routes an event to its window and is
    /// therefore what causes the delegate callbacks to fire, synchronously,
    /// inside this loop.
    ///
    /// # Safety
    ///
    /// The main thread, with an autorelease pool in scope.
    unsafe fn drain_events(&mut self) {
        // SAFETY: `distantPast` is a class method returning an autoreleased
        // date, valid for the pool the caller holds.
        let Some(date_class) = ffi::class(c"NSDate") else {
            return;
        };
        // SAFETY: a live class.
        let past = unsafe { ffi::msg(date_class, ffi::sel(c"distantPast")) };
        loop {
            // SAFETY: `self.app` is the live singleton; the mask is
            // `NSEventMaskAny`, the date and the mode are live objects, and
            // `dequeue: YES` takes the event out of the queue.
            let event = unsafe { next_event(self.app, past) };
            if event.is_null() {
                break;
            }
            // SAFETY: an event this call just dequeued.
            if unsafe { self.take_wake(event) } {
                continue;
            }
            // SAFETY: an event this call just dequeued. This dispatches into the
            // delegate and the view re-entrantly, which is why nothing here
            // holds a borrow of `shared`.
            unsafe { dispatch(self.app, event) };
        }
        // What `-[NSApplication run]` does at the bottom of its loop, and the
        // only part of it this backend has to reproduce: it is what gives
        // windows a chance to update themselves after a batch of events.
        // SAFETY: the live singleton.
        unsafe { ffi::msg_void(self.app, ffi::sel(c"updateWindows")) };
    }

    /// [`wait_events`](Shell::wait_events), with the reason it came back.
    ///
    /// # Decision: drain first, then sleep
    ///
    /// The hazard is a wait that sleeps out its whole timeout with work already
    /// queued — an editor that called [`pump`](Shell::pump), was handed
    /// something that queued another event, and then went to sleep. Draining
    /// first closes it, and it is also what makes a [`Wake::TimedOut`] mean
    /// something: with the queue known empty, a timeout is evidence that this
    /// call genuinely blocks, which is the whole of
    /// [`EVENT_WAIT`](ShellCaps::EVENT_WAIT).
    ///
    /// Whatever the delegate recorded here is delivered by the next `pump`,
    /// exactly as if the events had been drained there. That is the same
    /// arrangement the Win32 backend arrived at, and it is written here rather
    /// than inherited because the two reached it from different directions:
    /// there it replaced a flag that could not be cleared, here it is the only
    /// way to know what a `nil` return means.
    fn wait(&mut self, timeout: Option<Duration>) -> Wake {
        let _pool = AutoreleasePool::push();
        // SAFETY: the main thread — a `Shell` is not `Send` — with the pool
        // above in scope.
        unsafe { self.drain_events() };
        // A ring the drain took — or a pump before it — ends the wait unslept.
        if core::mem::take(&mut self.woken) {
            return Wake::Woken;
        }
        let Some(date_class) = ffi::class(c"NSDate") else {
            return Wake::TimedOut;
        };
        // SAFETY: both are `NSDate` class methods returning autoreleased dates.
        let until = unsafe {
            match timeout {
                None => ffi::msg(date_class, ffi::sel(c"distantFuture")),
                Some(timeout) => {
                    let after: unsafe extern "C" fn(Id, Sel, f64) -> Id = ffi::msg_send();
                    after(
                        date_class,
                        ffi::sel(c"dateWithTimeIntervalSinceNow:"),
                        timeout.as_secs_f64(),
                    )
                }
            }
        };
        // SAFETY: the live singleton and a live date; this is the call that
        // blocks, and it is the whole of `EVENT_WAIT` on this platform.
        let event = unsafe { next_event(self.app, until) };
        if event.is_null() {
            return Wake::TimedOut;
        }
        // SAFETY: an event just dequeued.
        if unsafe { self.take_wake(event) } {
            self.woken = false;
            return Wake::Woken;
        }
        // SAFETY: an event just dequeued; dropping it would lose it, because
        // `dequeue: YES` already took it off the queue.
        unsafe { dispatch(self.app, event) };
        Wake::Event
    }

    /// Whether `event` is a ring's. If it is, the bell is unrung and the ring
    /// recorded in [`woken`](Self::woken), and the event is not dispatched:
    /// it is for the wait, not for any window.
    ///
    /// # Safety
    ///
    /// `event` is a live `NSEvent`.
    unsafe fn take_wake(&mut self, event: Id) -> bool {
        // SAFETY: the caller's.
        if !unsafe { super::wake::is_wake(event) } {
            return false;
        }
        if let Some(wake) = &self.wake {
            wake.taken();
        }
        self.woken = true;
        true
    }
}

/// `[NSApp sendEvent:]`, with the one event AppKit will not deliver routed by
/// hand.
///
/// # `keyUp:` is not delivered while Command is held
///
/// This is documented AppKit behaviour rather than a bug in this backend, and it
/// has been true for as long as anyone has been writing games on the platform:
/// `-[NSApplication sendEvent:]` swallows a key-up whose `modifierFlags` carry
/// Command instead of passing it to the key window's responder chain. A shell
/// that does nothing about it leaves **every key released during a `⌘` chord
/// stuck down** — the seam's own contract makes a consumer treat a missing
/// release as a held key, so the next `⌘S` leaves `S` held forever.
///
/// Every engine on this platform works around it and each does it where its own
/// loop is. GLFW subclasses `NSApplication`; that route needs the subclass to
/// exist before `sharedApplication` is first called, which an embedded shell
/// cannot promise. **This backend owns the dequeue**, so the cheapest correct
/// place is here: the event goes straight to the key window, which routes it to
/// the first responder exactly as `sendEvent:` would have.
///
/// # Safety
///
/// `app` must be the live `NSApplication` singleton and `event` a live `NSEvent`
/// this pump has just dequeued, on the main thread with a pool in scope.
unsafe fn dispatch(app: Id, event: Id) {
    // SAFETY: `type` and `modifierFlags` are `NSEvent` accessors returning
    // `NSUInteger`s.
    let (kind, flags) = unsafe {
        (
            ffi::msg_usize(event, ffi::sel(c"type")),
            ffi::msg_usize(event, ffi::sel(c"modifierFlags")),
        )
    };
    if kind == value::EVENT_TYPE_KEY_UP && flags & ffi::modifier::COMMAND != 0 {
        // SAFETY: `keyWindow` may answer nil — no window of ours is key — in
        // which case there is nobody the release belongs to and dropping it is
        // what `sendEvent:` would have done anyway.
        let key_window = unsafe { ffi::msg(app, ffi::sel(c"keyWindow")) };
        if !key_window.is_null() {
            // SAFETY: a live window; `sendEvent:` routes to its first
            // responder.
            unsafe { ffi::msg1_void(key_window, ffi::sel(c"sendEvent:"), event) };
            return;
        }
    }
    // SAFETY: the live singleton and a live event.
    unsafe { ffi::msg1_void(app, ffi::sel(c"sendEvent:"), event) };
}

/// `-[NSApplication nextEventMatchingMask:untilDate:inMode:dequeue:]`.
///
/// One helper because the signature is four arguments long and both callers need
/// exactly it — and because getting `dequeue:` wrong is an infinite loop rather
/// than an error.
///
/// # Safety
///
/// `app` must be the live `NSApplication` singleton and `until` a live `NSDate`,
/// on the main thread, with an autorelease pool in scope.
unsafe fn next_event(app: Id, until: Id) -> Id {
    // SAFETY: the signature written here is the method's.
    let send: unsafe extern "C" fn(Id, Sel, usize, Id, Id, ffi::ObjcBool) -> Id =
        unsafe { ffi::msg_send() };
    unsafe {
        send(
            app,
            ffi::sel(c"nextEventMatchingMask:untilDate:inMode:dequeue:"),
            value::EVENT_MASK_ANY,
            until,
            ffi::NSDefaultRunLoopMode,
            ffi::YES,
        )
    }
}

/// Gives back everything one window owns.
///
/// Takes the two pointers rather than the [`AppWindow`] they came out of, so
/// that [`AppKitShell::drop`] — which cannot move a window out of the pool while
/// it is iterating it — does not have to reconstruct one.
///
/// `close` is skipped for a window that is closing itself, because it is already
/// inside `windowWillClose:` and asking again is a re-entrant close.
///
/// # Safety
///
/// The main thread. Both objects must be live and must not be used afterwards.
unsafe fn release_window(window: Id, layer: Id, close: bool) {
    // SAFETY: live objects of this shell. The delegate is cleared *first*: a
    // window's `delegate` reference is unretained, so a window that outlived its
    // delegate — which cannot happen here, and which this order is what
    // guarantees — would message freed memory. Clearing it also means the close
    // below records nothing.
    unsafe {
        ffi::msg1_void(window, ffi::sel(c"setDelegate:"), ptr::null_mut());
        if close {
            ffi::msg_void(window, ffi::sel(c"close"));
        }
        // The retain `create_native_window` took, because this shell hands the
        // pointer out in `SurfaceTarget::AppKit`. The view holds its own.
        ffi::msg_void(layer, ffi::sel(c"release"));
        // The one retain `alloc` gave the window. `releasedWhenClosed` was
        // turned off at creation precisely so that this is the only release.
        ffi::msg_void(window, ffi::sel(c"release"));
    }
}

impl Shell for AppKitShell {
    fn backend(&self) -> ShellBackend {
        ShellBackend::AppKit
    }

    /// What this backend can do, fixed for the shell's lifetime.
    ///
    /// Each bit is a claim about code that exists in this slice:
    ///
    /// * [`MULTI_WINDOW`](ShellCaps::MULTI_WINDOW) — nothing about an
    ///   `NSWindow`, a delegate or the event queue is single-window.
    /// * [`EVENT_WAIT`](ShellCaps::EVENT_WAIT) —
    ///   [`wait_events`](Shell::wait_events) is
    ///   `nextEventMatchingMask:untilDate:` with a real date, which genuinely
    ///   blocks the thread in the run loop.
    /// * [`WINDOW_POSITION`](ShellCaps::WINDOW_POSITION) — one global
    ///   coordinate space, `setFrame:` moves a window in it, and a borderless
    ///   window is placed on a **named** screen by writing that screen's own
    ///   frame. See [`monitors`] for why the space being
    ///   *points* rather than pixels makes this bit more honest here than the
    ///   pixel rectangles in [`MonitorInfo::bounds`] would suggest.
    /// * [`SERVER_DECORATIONS`](ShellCaps::SERVER_DECORATIONS) — a windowed
    ///   window carries `NSWindowStyleMaskTitled`, so AppKit draws the title bar
    ///   and the UI layer must not.
    /// * [`ASPECT_HINT_HONORED`](ShellCaps::ASPECT_HINT_HONORED) —
    ///   `setContentAspectRatio:`, which the windowing rules name as
    ///   this platform's form of it, and which AppKit enforces during the drag
    ///   itself.
    /// * [`POINTER_LOCK`](ShellCaps::POINTER_LOCK) —
    ///   `CGAssociateMouseAndMouseCursorPosition(false)` plus `+[NSCursor hide]`.
    ///   The cursor stops dead and the deltas keep arriving, so this is the one
    ///   platform where the mode needs no clip and no recentring at all; see
    ///   [`input`].
    /// * [`POINTER_WARP`](ShellCaps::POINTER_WARP) —
    ///   `CGWarpMouseCursorPosition`, across the two reflections
    ///   [`warp_pointer`](Shell::warp_pointer) describes.
    /// * [`RAW_POINTER_MOTION`](ShellCaps::RAW_POINTER_MOTION) — **set, with a
    ///   caveat that belongs here rather than in a footnote.** `NSEvent`'s
    ///   `deltaX`/`deltaY` are a relative stream that is genuinely separate from
    ///   the absolute position and genuinely **unclamped by the screen edge**,
    ///   which is the half that decides whether a first-person camera works at
    ///   all: it keeps turning when a clipped `abs` would have stopped. What
    ///   they are *not* is unaccelerated. macOS applies pointer acceleration in
    ///   the HID system before the event is created and publishes no way to ask
    ///   for the pre-acceleration value; reaching IOKit for it is a slice of its
    ///   own. GLFW answers "not supported" on this platform for exactly that
    ///   reason. This backend answers differently and says why: clearing the bit
    ///   would oblige `raw_delta: None`, which — with `abs` also `None` under
    ///   [`Locked`](PointerMode::Locked) — makes mouselook *impossible* on macOS
    ///   rather than merely accelerated. `docs/backlog.md` carries the gap.
    /// * [`TEXT_COMPOSE`](ShellCaps::TEXT_COMPOSE) — the view conforms to
    ///   `NSTextInputClient` and every key event goes through
    ///   `interpretKeyEvents:`, so a dead key composes in the input context
    ///   and its result arrives as a commit, as does an input method's.
    /// * [`TEXT_IME`](ShellCaps::TEXT_IME) — for a window that named an
    ///   ordinary field with [`set_text_input`](Shell::set_text_input), marked
    ///   text arrives as [`TextPreedit`](crate::ShellEvent::TextPreedit) and
    ///   `firstRectForCharacterRange:` answers the area
    ///   [`set_text_input_area`](Shell::set_text_input_area) gave, so the
    ///   candidate window opens at the caret; with no field, or a password or
    ///   a PIN, the input context is held to the keyboard layouts. The
    ///   restriction is the documented lever and unverified against a real
    ///   input method; see [`view`](super::view).
    /// * [`CLIPBOARD`](ShellCaps::CLIPBOARD) — `NSPasteboard`, both directions,
    ///   with `public.utf8-plain-text` beside the engine's own format so a copy
    ///   reaches TextEdit and an engine-to-engine copy is lossless. The bytes
    ///   are handed to the pasteboard server outright rather than promised, so
    ///   this backend keeps nothing and needs no deadline; the whole argument,
    ///   including why `pasteboard:provideDataForType:` is structurally
    ///   unavailable here, is in [`pasteboard`].
    /// * [`DRAG_DROP`](ShellCaps::DRAG_DROP) — `registerForDraggedTypes:` and
    ///   the `NSDraggingDestination` methods on the content view, honouring
    ///   [`WindowDesc::accept_drops`](crate::WindowDesc::accept_drops). The bit
    ///   is **files in**, which is what the windowing rules scope
    ///   drag-and-drop to and what the other three backends implement:
    ///   *starting* a drag is out of scope on any platform. Registration is
    ///   what the system gates on, so a window created without the flag cannot
    ///   receive a drop even in principle.
    /// * [`PANEL`](ShellCaps::PANEL) — a non-activating `NSPanel` at its
    ///   layer's level; see [`panel`](super::panel).
    /// * [`POPUP`](ShellCaps::POPUP) — a child panel placed against its
    ///   parent and kept on its screen; see [`popup`](super::popup).
    /// * [`POPUP_REPOSITION`](ShellCaps::POPUP_REPOSITION) — the same frame
    ///   worked out again, and set with `setFrame:display:`.
    /// * [`TRANSPARENT`](ShellCaps::TRANSPARENT) — a window that is not opaque,
    ///   with a clear background, no shadow and a layer composited by its
    ///   alpha.
    /// * [`CURSOR_SHAPE`](ShellCaps::CURSOR_SHAPE) — `NSCursor`, set now and
    ///   again from `cursorUpdate:`; see [`set_cursor`](Shell::set_cursor).
    ///
    /// # What is clear, and why each one is a decision
    ///
    /// * [`FRACTIONAL_SCALE`](ShellCaps::FRACTIONAL_SCALE) — **macOS does not
    ///   have one.** `backingScaleFactor` is 1.0 or 2.0; a display running a
    ///   "scaled" HiDPI mode still answers 2.0 and changes the *point*
    ///   resolution instead, so the fractional part lands in the geometry rather
    ///   than in the scale. This is the one desktop backend where the bit is
    ///   clear, and it is a fact about the platform rather than a gap here.
    /// * [`HW_UPSCALE`](ShellCaps::HW_UPSCALE) — the platform *can*: a
    ///   `CAMetalLayer`'s `drawableSize` is independent of its bounds and Core
    ///   Animation scales the difference in hardware, which is exactly what
    ///   Wayland's `wp_viewport` buys. **The seam has no way to ask for it
    ///   yet** — nothing in [`Shell`] says "present a smaller buffer" — so
    ///   setting the bit would be a claim with no mechanism behind it and no
    ///   test. `docs/backlog.md` carries it.
    /// * [`POINTER_CONFINE`](ShellCaps::POINTER_CONFINE) — **macOS cannot
    ///   confine a pointer.** There is no `ClipCursor`, no
    ///   `XGrabPointer(confine_to)` and no `zwp_confined_pointer_v1`; the only
    ///   technique available is warping the cursor back after it has already
    ///   left, which runs a frame late, snaps visibly, and manufactures motion
    ///   events a consumer cannot tell from real ones. That is not confinement
    ///   and the bit is not set for it. This is the one desktop backend of the
    ///   four where the two capture modes come apart, and
    ///   [`set_pointer_mode`](Shell::set_pointer_mode) refuses
    ///   [`Confined`](PointerMode::Confined) by name.
    /// * [`PANEL_RESERVE`](ShellCaps::PANEL_RESERVE) — **macOS lets nothing
    ///   but the menu bar and the Dock reserve space.** A reserving panel is
    ///   built and overlaps what is behind it.
    /// * [`INPUT_REGION`](ShellCaps::INPUT_REGION) — **an `NSWindow` has no
    ///   input region.** A view's `hitTest:` only chooses among the window's
    ///   own views, so it cannot hand a click to another application, and
    ///   `ignoresMouseEvents` is all or nothing; toggling it as the pointer
    ///   crosses the shape would need the pointer watched from outside the
    ///   window, a frame late. Whether the window server lets a click through a
    ///   fully transparent pixel of a non-opaque window's Metal layer is
    ///   unverified, and nothing here relies on it.
    /// * [`FRAME_CALLBACK`](ShellCaps::FRAME_CALLBACK) — **nothing here asks
    ///   the system when to draw.** A display link (`CADisplayLink` from an
    ///   `NSView`, macOS 14) or the window's occlusion state could pace
    ///   [`FrameReady`](ShellEvent::FrameReady), and neither is wired, so it
    ///   comes at the next [`pump`](Shell::pump).
    ///   `docs/backlog/platform-scope-calls.md` carries it.
    fn caps(&self) -> ShellCaps {
        self.caps
    }

    /// Creates a window. **The window has no size yet.**
    ///
    /// # AppKit knows the size, and this still returns without one
    ///
    /// `initWithContentRect:` takes a rectangle and the content view's bounds
    /// answer immediately, so — as on X11 and Win32, and unlike Wayland — the
    /// size is known before this function returns. It is not *reported* before
    /// this function returns, because [`WindowState::size`] is defined as `None`
    /// until a [`Resized`](ShellEvent::Resized) has been delivered and
    /// delivering events is [`pump`](Shell::pump)'s job. The create-then-wait
    /// loop is real here as well; it just completes on the **first pump**.
    ///
    /// # `app_id` is validated and not applied
    ///
    /// macOS has no `WM_CLASS` and no per-window application identity: the
    /// equivalent is `CFBundleIdentifier` in an `Info.plist`, which is a
    /// property of the *bundle* and cannot be set by a running process at all.
    /// So [`WindowDesc::app_id`](crate::WindowDesc::app_id) is checked for a NUL
    /// byte — so that a descriptor rejected on the other backends is rejected
    /// here too — and is otherwise unused. Unlike the Win32 equivalent this is
    /// not a deferral; there is nothing to defer to.
    ///
    /// # Errors
    ///
    /// [`ShellError::NoSuchMonitor`] for a borderless request naming a display
    /// that is gone, [`ShellError::InvalidDescriptor`] for a title or app id
    /// containing a NUL byte, [`ShellError::Connect`] if a class is missing, and
    /// [`ShellError::WindowCreation`] if AppKit refused.
    fn create_window(&mut self, desc: &WindowDesc<'_>) -> Result<WindowId, ShellError> {
        let _pool = AutoreleasePool::push();
        crate::role::check(desc, self.caps(), self.backend(), |monitor| {
            self.monitor(monitor).is_some()
        })?;
        if let DisplayMode::Borderless {
            monitor: Some(monitor),
        } = desc.mode
            && self.monitor(monitor).is_none()
        {
            return Err(ShellError::NoSuchMonitor(monitor.0));
        }
        if desc.app_id.as_bytes().contains(&0) {
            return Err(ShellError::InvalidDescriptor(
                "app_id contains a NUL byte".to_string(),
            ));
        }
        let panel = match desc.role {
            crate::WindowRole::Panel(panel) => Some(Panel::new(&panel, desc.size)),
            _ => None,
        };
        let target = match (&panel, desc.mode) {
            (Some(panel), _) => self.panel_screen(panel),
            (
                None,
                DisplayMode::Borderless {
                    monitor: Some(monitor),
                },
            ) => self
                .screens
                .iter()
                .find(|screen| screen.id == monitor)
                .copied(),
            // Index zero is the menu-bar screen — macOS's primary.
            _ => self.screens.first().copied(),
        };

        let popup = match desc.role {
            crate::WindowRole::Popup(popup) => Some(popup),
            _ => None,
        };
        let kind = match (&panel, &popup) {
            (Some(panel), _) => window::Kind::Panel(panel),
            (None, Some(popup)) => window::Kind::Popup {
                frame: self.popup_frame_for(popup, geometry::points(desc.size))?,
                input: popup.input,
            },
            (None, None) => window::Kind::Window,
        };
        let created = self.create_native_window(desc, target.as_ref(), kind)?;
        let effective_mode = match desc.mode {
            // Neither a panel nor a popup has a full-screen state: see
            // `set_mode`.
            _ if panel.is_some() || popup.is_some() => DisplayMode::Windowed,
            DisplayMode::Windowed => DisplayMode::Windowed,
            DisplayMode::Borderless { .. } => DisplayMode::Borderless {
                monitor: self.screen_of(created.window),
            },
        };
        let config = WindowConfiguration {
            size: created.size,
            scale_factor: created.scale,
            mode: effective_mode,
        };
        let state = AppWindow {
            window: created.window,
            view: created.view,
            layer: created.layer,
            key: created.window as usize,
            title: desc.title.to_string(),
            requested_size: desc.size,
            requested_mode: desc.mode,
            requested_constraints: desc.constraints,
            resizable: desc.resizable,
            scale: created.scale,
            configuration: None,
            // Known now, delivered on the first pump; see the doc comment.
            pending: Some(config),
            last_config: Some(config),
            effective_mode,
            saved: None,
            cursor: None,
            pointer_mode: PointerMode::Free,
            accept_drops: desc.accept_drops,
            transparent: desc.transparent,
            focused: false,
            close_pending: false,
            panel,
            panel_namespace: match desc.role {
                crate::WindowRole::Panel(panel) => panel.namespace.to_string(),
                _ => String::new(),
            },
            popup,
        };
        let handle: WindowId = self.windows.insert(state).cast();
        if !created.focus_granted {
            self.queue
                .push_back(ShellEvent::FocusRefused { window: handle });
        }
        if desc.visible
            && let Some(popup) = popup
        {
            let parent = self.window(popup.parent)?.window;
            // SAFETY: the parent and the popup just created, both live windows
            // of this shell, on the main thread.
            unsafe { Self::show_popup(parent, created.window, popup.input) };
        }

        // **After the pool entry exists**, so that a delegate callback fired by
        // `setDelegate:` — AppKit sends nothing here today, but the ordering is
        // the invariant rather than the observation — finds a window to route to.
        // SAFETY: a live window and the live delegate this shell owns.
        unsafe {
            ffi::msg1_void(
                created.window,
                ffi::sel(c"setDelegate:"),
                self.delegate.object(),
            );
        }
        self.refresh_presentation();
        Ok(handle)
    }

    fn destroy_window(&mut self, handle: WindowId) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        // Its popups first, each with its own `WindowDestroyed`, as every
        // backend destroys a popup with its parent.
        let popups: Vec<WindowId> = self
            .windows_iter()
            .filter(|(_, state)| state.popup.is_some_and(|popup| popup.parent == handle))
            .map(|(id, _)| id)
            .collect();
        for popup in popups {
            self.destroy_window(popup)?;
        }
        let removed = self
            .windows
            .remove(handle.cast())
            .ok_or_else(|| ShellError::invalid_window(handle))?;
        self.shared.forget(removed.key);
        self.composing.forget(handle);
        // The pool entry is gone **before** the AppKit call, deliberately:
        // `close` posts `windowWillClose:` synchronously, and the
        // `RawEvent::Closed` that would produce must not find a live window and
        // report a second `WindowDestroyed` for it. Clearing the delegate inside
        // `release_window` is the belt to that braces.
        //
        // SAFETY: the objects are this shell's own and are not used afterwards.
        unsafe { release_window(removed.window, removed.layer, true) };
        self.drop_clipboard_answers(handle);
        self.queue
            .push_back(ShellEvent::WindowDestroyed { window: handle });
        self.refresh_presentation();
        // The window that held the pointer freeze and the cursor's hide is
        // gone, and both are desktop-wide: nothing else would ever give them
        // back. Same argument as `refresh_presentation` above it.
        self.refresh_pointer_capture();
        self.refresh_cursor_visibility();
        // And secure event input, which a password field in the window left
        // held: session-wide, so nothing else would give it back either.
        self.refresh_secure_input();
        Ok(())
    }

    fn window_state(&self, handle: WindowId) -> Result<WindowState, ShellError> {
        let state = self.window(handle)?;
        Ok(WindowState {
            configuration: state.configuration,
            requested_mode: state.requested_mode,
            requested_constraints: state.requested_constraints,
            focused: state.focused,
            // Asked rather than remembered: `orderOut:` and a miniaturised
            // window are both "not visible", and only AppKit knows.
            //
            // SAFETY: a live window; `isVisible` is an accessor.
            visible: unsafe { ffi::msg_bool(state.window, ffi::sel(c"isVisible")) },
            pointer_mode: state.pointer_mode,
            close_pending: state.close_pending,
        })
    }

    /// Sets the title bar text.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale, or
    /// [`ShellError::InvalidDescriptor`] if the title contains a NUL byte —
    /// which would silently truncate it, since `stringWithUTF8String:` takes a
    /// NUL-terminated buffer.
    fn set_title(&mut self, handle: WindowId, title: &str) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        let window = self.window(handle)?.window;
        // SAFETY: an autoreleased string, valid for the pool above.
        let Some(string) = (unsafe { ffi::nsstring(title) }) else {
            return Err(ShellError::InvalidDescriptor(
                "title contains a NUL byte".to_string(),
            ));
        };
        // SAFETY: a live window and a live string, which the window copies.
        unsafe { ffi::msg1_void(window, ffi::sel(c"setTitle:"), string) };
        self.window_mut(handle)?.title = title.to_string();
        Ok(())
    }

    /// Shows or hides the window — **really**, as on X11 and Win32 and unlike
    /// Wayland.
    ///
    /// `makeKeyAndOrderFront:` and `orderOut:` are a reversible pair with no
    /// state lost, so this is one of the places the desktop backends can do
    /// something the Wayland one documents that it cannot: there, a surface is
    /// mapped exactly while it has a buffer, and buffers belong to the renderer.
    ///
    /// [`WindowState::visible`] is read back from AppKit rather than set from
    /// the request, so a window that was miniaturised reports what happened.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    fn set_visible(&mut self, handle: WindowId, visible: bool) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        let state = self.window(handle)?;
        let window = state.window;
        if let (true, Some(panel)) = (visible, state.panel) {
            // SAFETY: a live panel of this shell, on the main thread.
            if !unsafe { Self::show_panel(window, panel.keyboard) } {
                self.queue
                    .push_back(ShellEvent::FocusRefused { window: handle });
            }
            return Ok(());
        }
        if let (true, Some(popup)) = (visible, state.popup) {
            let parent = self.window(popup.parent)?.window;
            // SAFETY: both are live windows of this shell, on the main thread.
            unsafe { Self::show_popup(parent, window, popup.input) };
            return Ok(());
        }
        // SAFETY: a live window; `nil` is the documented sender for both.
        unsafe {
            let selector = if visible {
                ffi::sel(c"makeKeyAndOrderFront:")
            } else {
                ffi::sel(c"orderOut:")
            };
            ffi::msg1_void(window, selector, ptr::null_mut());
        }
        Ok(())
    }

    /// Asks for windowed or borderless.
    ///
    /// A request in the seam's sense, and on this platform one that is always
    /// granted: there is no window manager to refuse it, because borderless is
    /// this process changing its own window's style mask and frame. What can
    /// still disagree with the request is the **display** —
    /// `Borderless { monitor: None }` means "wherever the window already is",
    /// and the answer names it — which is why
    /// [`mode_request_honoured`](WindowState::mode_request_honoured) compares
    /// with [`DisplayMode::satisfied_by`] rather than with `==`.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle,
    /// [`ShellError::NoSuchMonitor`] if the named display is gone, or
    /// [`ShellError::Backend`] if there is no display at all to be borderless
    /// on.
    fn set_mode(&mut self, handle: WindowId, mode: DisplayMode) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        if let DisplayMode::Borderless {
            monitor: Some(monitor),
        } = mode
            && self.monitor(monitor).is_none()
        {
            return Err(ShellError::NoSuchMonitor(monitor.0));
        }
        let state = self.window_mut(handle)?;
        state.requested_mode = mode;
        // Neither a panel nor a popup has a full-screen state, so the request
        // stays one: its effective mode is always windowed, as on the other
        // backends.
        if state.panel.is_some() || state.popup.is_some() {
            return Ok(());
        }
        self.apply_mode(handle, mode)?;

        // The `windowDidResize:` the frame change produced is already in the raw
        // queue and `translate` would find nothing new in it, because
        // `refresh_configuration` has to be told the *mode* changed too. So the
        // configuration is published from here instead, which also covers the
        // case where the two modes happen to have the same content size.
        let state = self.window(handle)?;
        // SAFETY: a live window and its live view.
        let config = unsafe { window::configuration_of(state) };
        let state = self.window_mut(handle)?;
        state.pending = Some(config);
        state.last_config = Some(config);
        Ok(())
    }

    /// Asks for resize limits and an aspect lock.
    ///
    /// Applied straight through to `setContentMinSize:`, `setContentMaxSize:`
    /// and `setContentAspectRatio:`, in the seam's own units — see
    /// [`geometry::content_limits`] for why there is no conversion to do here
    /// and there is on both other desktop backends.
    ///
    /// Nothing is resized. A constraint bounds what the *user* may drag to; a
    /// window already outside it stays there until it is next resized, which is
    /// what [`SizeConstraints`] documents as "hints, whose only observable
    /// effect is whatever size the window system reports next".
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    fn set_constraints(
        &mut self,
        handle: WindowId,
        constraints: SizeConstraints,
    ) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        let state = self.window_mut(handle)?;
        state.requested_constraints = constraints;
        let window = state.window;
        // SAFETY: a live window of this shell.
        unsafe { window::apply_constraints(window, constraints) };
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
        self.reconfigure_panel(window, size, panel)
    }

    fn monitors(&self) -> &[MonitorInfo] {
        &self.monitors
    }

    /// Runs the event queue and delivers what it produced.
    ///
    /// The order is the same as the other three native backends': the window
    /// system first, so that everything the delegate recorded during this drain
    /// is visible; then the translation into shell state; then the
    /// configurations, so a resize and its scale change land together; then
    /// delivery.
    ///
    /// **This does not return during a live resize drag**, and the reason is
    /// AppKit's rather than this loop's: `-[NSWindow setFrame:]` during a
    /// user-driven resize runs inside an event-tracking run-loop mode that
    /// `sendEvent:` does not return from until the mouse comes up. It is the
    /// same shape as the Win32 modal resize loop, and it costs the same thing —
    /// see the [module docs](super).
    fn pump(&mut self, sink: &mut dyn FnMut(ShellEvent)) {
        // Around the delivery as well as inside `keep_alive`, so a sink that
        // calls back into AppKit drains into a pool as it always did.
        let _pool = AutoreleasePool::push();
        self.keep_alive();
        let windows = &self.windows;
        self.queue.extend(
            self.frames
                .take_due(|window| windows.contains(window.cast())),
        );
        // Drain by count, not `while let`: a sink that creates a window must not
        // be able to spin this loop, and whatever it queued belongs to the next
        // frame — which is what the event queue would have done anyway.
        for _ in 0..self.queue.len() {
            let Some(event) = self.queue.pop_front() else {
                break;
            };
            sink(event);
        }
    }

    /// Runs the event queue and keeps what it produced.
    ///
    /// Taking events off `NSApp`'s queue is what keeps the window server from
    /// putting the spinning cursor over a busy application.
    fn keep_alive(&mut self) {
        let _pool = AutoreleasePool::push();
        // SAFETY: the main thread — a `Shell` is not `Send`, and `open` refused
        // anywhere else — with the pool above in scope.
        unsafe { self.drain_events() };
        self.translate();
        self.publish_configurations();
    }

    /// Blocks until an event arrives or `timeout` elapses.
    ///
    /// See [`wait`](Self::wait) for why the queue is drained first and why the
    /// reason it came back is a value rather than a duration. A frame that is
    /// due ends the wait before it starts: the next pump answers it, and no
    /// event would.
    fn wait_events(&mut self, timeout: Option<Duration>) {
        if self.frames.is_pending() {
            return;
        }
        match self.wait(timeout) {
            Wake::TimedOut | Wake::Event | Wake::Woken => {}
        }
    }

    /// An application-defined event posted to `NSApp` — see `appkit::wake`.
    /// Always `Some`: posting needs nothing made in advance.
    fn waker(&mut self) -> Option<crate::ShellWaker> {
        crate::waker::lazy_waker(&mut self.wake, "AppKit", || {
            Ok(super::wake::AppKitWake::default())
        })
    }

    /// The `CAMetalLayer` `crcbl-vk` needs for `VK_EXT_metal_surface`, and
    /// `crcbl-mtl` for its swapchain.
    ///
    /// Available the instant the window exists — AppKit creates a real, sized
    /// window synchronously, and this backend passes `defer: NO` so that the
    /// window device exists too — so a HAL surface can be created immediately
    /// and only the swapchain waits for the first
    /// [`Resized`](ShellEvent::Resized).
    ///
    /// **The layer, not the view**, which is the whole point:
    /// `crcbl_core::surface` states that the shell creates and owns it precisely
    /// so that no HAL backend ever has to touch AppKit. This shell keeps a
    /// retain on it for as long as the window lives.
    ///
    /// Lifetime: the layer lives as long as the [`WindowId`], so a HAL surface
    /// built from it must be destroyed before
    /// [`destroy_window`](Shell::destroy_window) and before the shell is
    /// dropped.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    fn surface_target(&self, handle: WindowId) -> Result<SurfaceTarget, ShellError> {
        let state = self.window(handle)?;
        let layer = NonNull::new(state.layer)
            .ok_or_else(|| ShellError::Backend("this window has no CAMetalLayer".to_string()))?;
        Ok(SurfaceTarget::AppKit {
            layer,
            transparent: state.transparent,
        })
    }

    /// Frees or locks the pointer. **[`Confined`](PointerMode::Confined) is
    /// refused, permanently.**
    ///
    /// # The two captured modes come apart here, and nowhere else
    ///
    /// Win32 and X11 both bound the pointer with one mechanism — a clip, a grab
    /// — and differ between the modes only in what they *report*. macOS has no
    /// such mechanism at all: nothing in Quartz or AppKit clips the cursor to a
    /// rectangle, so [`Confined`](PointerMode::Confined) has no honest
    /// implementation and [`POINTER_CONFINE`](ShellCaps::POINTER_CONFINE) is
    /// clear. What it *does* have is a way to stop the cursor moving entirely,
    /// which is what [`Locked`](PointerMode::Locked) wanted:
    ///
    /// 1. the cursor is warped to the middle of the window, so that unlocking
    ///    leaves it somewhere the player can find;
    /// 2. `CGAssociateMouseAndMouseCursorPosition(false)` disconnects the mouse
    ///    from it — the cursor stops dead and the deltas keep arriving;
    /// 3. `+[NSCursor hide]` takes it off the screen.
    ///
    /// There is no recentring, no margin and no fraction of the window, because
    /// a frozen cursor cannot drift. That is the one place this backend is
    /// simpler than both other desktop ones.
    ///
    /// The freeze is **desktop-wide**, so it follows the keyboard focus rather
    /// than the request: a background window that kept it would take the cursor
    /// away from every other application. See [`input`].
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle, or
    /// [`ShellError::Unsupported`] naming the mode — which for
    /// [`Confined`](PointerMode::Confined) is permanent, and which a caller that
    /// checked [`PointerMode::required_cap`] against [`caps`](Shell::caps) never
    /// sees.
    fn set_pointer_mode(&mut self, handle: WindowId, mode: PointerMode) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        self.window(handle)?;
        if !self.caps.contains(mode.required_cap()) {
            return Err(ShellError::Unsupported {
                backend: ShellBackend::AppKit,
                what: mode.as_str(),
            });
        }
        // The freeze is per shell rather than per window — there is one cursor —
        // so a second window taking it releases the first's, exactly as the
        // Win32 clip and the X11 grab do.
        let previous: Vec<WindowId> = self
            .windows_iter()
            .filter(|(other, state)| *other != handle && state.pointer_mode.is_captured())
            .map(|(other, _)| other)
            .collect();
        for held in previous {
            if let Ok(state) = self.window_mut(held) {
                state.pointer_mode = PointerMode::Free;
            }
        }
        // The warp goes **first**, while the mouse is still connected to the
        // cursor: afterwards it would move something nothing is going to draw.
        if mode == PointerMode::Locked {
            self.centre_pointer(handle);
        }
        self.window_mut(handle)?.pointer_mode = mode;
        self.refresh_pointer_capture();
        self.refresh_cursor_visibility();
        Ok(())
    }

    /// Sets the cursor shape, or hides the cursor with `None`.
    ///
    /// # Two mechanisms, because macOS asks two questions
    ///
    /// A *shape* is answered from `cursorUpdate:`, and it has to be: AppKit
    /// re-establishes the cursor from the tracking areas under the pointer on
    /// every movement, so a `[cursor set]` issued from here alone would be
    /// overwritten before the next frame. The chosen `NSCursor` is therefore
    /// recorded for the view — see [`view`](super::view) — *and* set now, so the
    /// change is visible in the frame it was asked for rather than in the frame
    /// after the player next moves the mouse.
    ///
    /// *Hiding* is `+[NSCursor hide]`, whose count is the same classic bug
    /// Win32's `ShowCursor` has and is kept balanced by
    /// [`pointer::Visibility`](super::pointer::Visibility) rather than by
    /// counting calls by hand. It applies while the **focused** window wants it
    /// hidden, which is what makes alt-tabbing out of a game give the desktop
    /// its pointer back.
    ///
    /// A named shape really is applied here, which
    /// [`CURSOR_SHAPE`](ShellCaps::CURSOR_SHAPE) reports: AppKit ships the
    /// cursors, so there is no theme to load and no dependency to take on. Four of the seam's shapes have no public equivalent and are
    /// approximated; [`pointer::cursor_selector`](super::pointer::cursor_selector)
    /// names which and to what.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    fn set_cursor(
        &mut self,
        handle: WindowId,
        cursor: Option<CursorIcon>,
    ) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        self.window_mut(handle)?.cursor = Some(cursor);
        if let Some(icon) = cursor {
            self.apply_cursor_shape(handle, icon);
        }
        self.refresh_cursor_visibility();
        Ok(())
    }

    /// Moves the pointer to a position in the window.
    ///
    /// `CGWarpMouseCursorPosition`, which is the capability
    /// [`POINTER_WARP`](ShellCaps::POINTER_WARP) names and which Wayland
    /// deliberately does not have. The warning on the trait method applies here
    /// as it does on Win32 and X11 and is worth repeating: a camera must not be
    /// built on this. A warp produces motion indistinguishable from the user's
    /// own, so a warp-based camera fights every real movement — which is why
    /// [`PointerMode::Locked`] exists.
    ///
    /// # Two reflections, which is one more than anywhere else
    ///
    /// The seam speaks in the window's pixels from its top-left. AppKit's window
    /// space is Y-**up**, its screen space is Y-**up** with the origin at the
    /// bottom-left of the primary display, and CoreGraphics — which is what
    /// actually moves the cursor — is Y-**down** from the top-left of the same
    /// display. So the position crosses `warp_source`, then
    /// `convertRectToScreen:`, then [`geometry::Flip::point`]. Skipping either
    /// flip lands the cursor the same distance on the wrong side of the middle,
    /// which is indistinguishable from a working warp until the target is not
    /// centred.
    ///
    /// The position is **clamped by the system** to the display arrangement, so
    /// a warp outside every screen lands on an edge rather than being refused.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale, or
    /// [`ShellError::Backend`] if there is no display to express a global
    /// position on, or if CoreGraphics refused the move.
    fn warp_pointer(
        &mut self,
        handle: WindowId,
        position: PhysicalPoint,
    ) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        self.warp_to_window(handle, position)
    }

    /// Puts input timestamps on the engine's clock.
    ///
    /// See [`TimeBase`], which is where the whole of this platform's rebasing
    /// lives and why it is a `double` of seconds rather than a millisecond
    /// counter.
    fn align_event_clock(&mut self, elapsed: Duration) {
        self.time.align_at(input::now_seconds(), elapsed);
    }

    fn reply_close_request(
        &mut self,
        handle: WindowId,
        reply: CloseReply,
    ) -> Result<(), ShellError> {
        let state = self.window_mut(handle)?;
        if !state.close_pending {
            return Err(ShellError::NoPendingCloseRequest { window: handle });
        }
        state.close_pending = false;
        match reply {
            CloseReply::Keep => Ok(()),
            CloseReply::Close => self.destroy_window(handle),
        }
    }

    /// Publishes content on the general pasteboard, or clears it with an empty
    /// slice.
    ///
    /// Every offer goes under its own pasteboard type —
    /// [`public.utf8-plain-text`](super::pasteboard::UTF8_PLAIN_TEXT) for text
    /// and the mime string itself for everything else — so a `[text, ron]` pair
    /// reaches TextEdit *and* round-trips through another Crucible losslessly.
    /// The reader picks; see [`pasteboard`].
    ///
    /// The claim and the declaration are one call, `declareTypes:owner:`, with
    /// **`owner:nil`**: nothing here is provided lazily, and that module argues
    /// at length why a lazy owner is structurally unavailable to this backend
    /// rather than merely unimplemented.
    ///
    /// # "Release" means "clear", because that is what a pasteboard has
    ///
    /// The seam says an empty slice "releases the clipboard, where the platform
    /// can express that". X11 and Wayland can: both have an *owner*, and giving
    /// it up leaves whatever the previous owner published in place. macOS has
    /// no owner to give up — a pasteboard is content the server holds — so an
    /// empty slice is `clearContents` and afterwards the pasteboard holds
    /// nothing rather than holding what it held before. The same answer the
    /// Win32 backend gives, for the same reason.
    ///
    /// # AppKit never returns `NeedsUserInteraction`, and that is complete
    ///
    /// [Obligation 6](Shell) says a backend on a platform with no
    /// user-interaction rule never returns
    /// [`ShellError::NeedsUserInteraction`]. macOS has no such rule for
    /// *writing*: any process may claim the general pasteboard at any time,
    /// with no serial, no timestamp and no focus involved — a background
    /// process can take it, which Wayland forbids by design. The same sentence
    /// the X11 and Win32 backends write, and for the same reason.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle, or
    /// [`ShellError::Backend`] if the general pasteboard could not be reached
    /// or refused every format — which is what a pasteboard claimed by another
    /// process between the declaration and the write looks like.
    fn clipboard_offer(
        &mut self,
        handle: WindowId,
        offers: &[ClipboardOffer<'_>],
    ) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        self.window(handle)?;
        // SAFETY: the main thread, with the pool above in scope.
        let Some(board) = (unsafe { pasteboard::general() }) else {
            return Err(ShellError::Backend(
                "+[NSPasteboard generalPasteboard] answered nil, so nothing can be published"
                    .to_string(),
            ));
        };

        // A type with an interior NUL cannot be named, and only
        // `MimeType::Other` can carry one. Dropped here rather than at the
        // write, so the declaration and the writes agree about the type list.
        let types: Vec<&str> = offers
            .iter()
            .map(|offer| pasteboard::pasteboard_type(offer.mime))
            .filter(|kind| {
                if kind.contains('\0') {
                    crcbl_core::log::warn!(
                        "the pasteboard type {kind:?} contains a NUL byte and is skipped"
                    );
                    return false;
                }
                true
            })
            .collect();

        if types.is_empty() {
            // Either a release, or a set of offers none of which could be
            // named. Both leave the pasteboard cleared, which is the honest
            // state: this process claimed it and published nothing, rather than
            // leaving somebody else's content under our ownership.
            //
            // SAFETY: a live pasteboard, on the main thread.
            unsafe { pasteboard::clear(board) };
            if offers.is_empty() {
                return Ok(());
            }
            return Err(ShellError::Backend(
                "no offered format could be named as a pasteboard type".to_string(),
            ));
        }

        // SAFETY: as above, with the pool in scope for the strings this builds.
        let declared = unsafe { pasteboard::declare(board, &types) };
        if declared.is_none() {
            return Err(ShellError::Backend(
                "declareTypes:owner: could not be built, so the pasteboard was not claimed"
                    .to_string(),
            ));
        }

        let mut published = 0usize;
        for offer in offers {
            let kind = pasteboard::pasteboard_type(offer.mime);
            if !types.contains(&kind) {
                continue;
            }
            if offer.mime == MimeType::TextUtf8 && core::str::from_utf8(offer.bytes).is_err() {
                // `ClipboardOffer` is explicit that it does not validate. Unlike
                // Win32's `CF_UNICODETEXT` there is no re-encoding to lose the
                // bytes in — an `NSData` under `public.utf8-plain-text` carries
                // them verbatim — but a reader decoding it as UTF-8 will not
                // get back what was copied, so it is said out loud.
                crcbl_core::log::warn!(
                    "a text/plain clipboard offer is not valid UTF-8; a reader decoding \
                     public.utf8-plain-text will not recover these bytes"
                );
            }
            // SAFETY: a live pasteboard this call has just declared `kind` on,
            // on the main thread with a pool in scope.
            if unsafe { pasteboard::put(board, kind, offer.bytes) } {
                published += 1;
            }
        }
        if published == 0 {
            return Err(ShellError::Backend(
                "the general pasteboard refused every declared format, so another process \
                 claimed it mid-write"
                    .to_string(),
            ));
        }
        Ok(())
    }

    /// Asks for the general pasteboard's content in `mime`.
    ///
    /// # Which obligations this satisfies, and how
    ///
    /// * **Exactly one answer** ([obligation 4](Shell)): the read happens inside
    ///   this call and its [`ClipboardData`](ShellEvent::ClipboardData) is
    ///   queued before it returns, so it is delivered by the next
    ///   [`pump`](Shell::pump). There is no list of outstanding reads to lose
    ///   one from. The single exception is the one the X11 and Win32 backends
    ///   name too — a window destroyed before that pump, where obligation 1
    ///   wins; see [`drop_clipboard_answers`](Self::drop_clipboard_answers).
    /// * **Within a bounded time** (also 4): there is **nothing to bound**.
    ///   `dataForType:` fetches bytes the pasteboard server already holds — the
    ///   writer copied them in at `setData:forType:` — so this backend has no
    ///   equivalent of X11's `INCR` deadline, Wayland's pipe timeout or Win32's
    ///   `OpenClipboard` retry budget. A pasteboard is versioned rather than
    ///   locked, so there is no exclusive open another process can be holding.
    /// * **Held rather than answered empty** ([obligation 5](Shell)): there is
    ///   nothing to hold. Any process may read the general pasteboard at any
    ///   time — **macOS has neither Wayland's focus gate nor its serial
    ///   requirement** — so "hold until answerable" collapses to "answer", and
    ///   the obligation is discharged by answering.
    ///   [`clipboard_readable`](Shell::clipboard_readable) is therefore left at
    ///   the trait's provided default, exactly as on X11 and Win32.
    ///
    /// # The answer names the format that was asked for
    ///
    /// [`ClipboardData::mime`](ShellEvent::ClipboardData) is "the format that
    /// was delivered, spelled the way the *other* application spelled it". A
    /// pasteboard type is a **UTI**: `public.utf8-plain-text` is not a mime
    /// type and a consumer comparing it with [`ReceivedMime::matches`] would
    /// find no match, so echoing it would break every paste handler for the sake
    /// of a string the peer did not choose either. There is no peer spelling in
    /// existence to report, which is the case [`ReceivedMime`] documents as
    /// answering the request.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle. An empty pasteboard is
    /// an answer, not an error.
    fn clipboard_request(
        &mut self,
        handle: WindowId,
        mime: MimeType,
    ) -> Result<ClipboardRequestId, ShellError> {
        let _pool = AutoreleasePool::push();
        self.window(handle)?;
        let request = ClipboardRequestId(self.next_request);
        self.next_request = self.next_request.wrapping_add(1);
        let content = Self::read_pasteboard(mime);
        // Queued rather than returned, even though it is known now: a consumer
        // written against the asynchronous shape is one that also works on X11,
        // where the answer is several round trips away.
        self.queue_event(ShellEvent::ClipboardData {
            window: handle,
            request,
            mime: ReceivedMime::from(mime),
            content,
        });
        Ok(request)
    }

    /// Recorded for `firstRectForCharacterRange:actualRange:` to answer from,
    /// and the input method told to ask again, so a candidate window already
    /// open follows the caret. See [`view`](super::view).
    fn set_text_input_area(
        &mut self,
        window: WindowId,
        area: Option<PhysicalRect>,
    ) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        let state = self.window(window)?;
        let (key, view) = (state.key, state.view);
        self.shared.set_area(key, area);
        // SAFETY: the live content view of a live window of this shell, on the
        // main thread.
        unsafe { super::view::invalidate_caret(view) };
        Ok(())
    }

    /// Every input method allowed in the view for an ordinary field, and only
    /// the keyboard layouts otherwise — with no field, as every window starts,
    /// and for a password or a PIN, as Win32 keeps its input context off for
    /// both. Typing and dead keys commit either way; see [`view`](super::view)
    /// for why the context is restricted rather than bypassed.
    ///
    /// A field that stops composing ends any pre-edit the consumer was shown,
    /// with an empty [`TextPreedit`](ShellEvent::TextPreedit), and drops what
    /// the input method had marked. A password or PIN field also holds secure
    /// event input while its window has the keyboard, so no other process can
    /// read what is typed into it; [`refresh_secure_input`](Self::refresh_secure_input)
    /// keeps that paired across every way out.
    fn set_text_input(
        &mut self,
        window: WindowId,
        field: Option<TextPurpose>,
    ) -> Result<(), ShellError> {
        let _pool = AutoreleasePool::push();
        let state = self.window(window)?;
        let (key, view) = (state.key, state.view);
        let composes = keys::field_composes(field);
        // **Before the input context is touched**: discarding marked text can
        // call back into `unmarkText`, and the pre-edit that ends there must
        // find the field already gone rather than queue one more.
        self.shared.set_field(key, field);
        // SAFETY: the live content view of a live window of this shell, on the
        // main thread, with the pool above in scope.
        unsafe { super::view::allow_input_methods(view, composes) };
        if !composes {
            self.shared.take_marked(key);
            if self.composing.report(window, "") {
                let time = self.event_time(input::now_seconds());
                self.queue_event(ShellEvent::TextPreedit {
                    window,
                    time,
                    text: String::new(),
                    cursor: None,
                });
            }
        }
        self.refresh_secure_input();
        Ok(())
    }

    /// Answered at the next pump; see [`caps`](Shell::caps) for why
    /// [`ShellCaps::FRAME_CALLBACK`] is clear.
    fn request_frame(&mut self, window: WindowId) -> Result<(), ShellError> {
        self.window(window)?;
        self.frames.request(window);
        Ok(())
    }
}

impl Drop for AppKitShell {
    /// Closes every window this shell still owns, hands the menu bar back, and
    /// then lets the delegate go.
    ///
    /// The order is the soundness argument for the raw pointer the delegate
    /// holds. `close` posts `windowWillClose:` **synchronously**, and the
    /// callback reads [`Shared`] through that pointer — so every window has to
    /// be gone while the `Rc` is still alive, which is what doing it here, before
    /// the fields are dropped, guarantees. [`Delegate::drop`] then removes the
    /// registry entry before the `Rc` itself is dropped, and Rust's field drop
    /// order is what puts it there — `delegate` is **declared before** `shared`
    /// for exactly this reason, and swapping the two declarations would undo
    /// this argument without touching a line of code inside this function.
    ///
    /// The **desktop-wide** state is handed back first, for the reason the
    /// Win32 backend gives about its cursor clip: a shell dropped by a host
    /// application that keeps running would otherwise leave that application
    /// with no menu bar, no visible cursor, a mouse disconnected from the
    /// pointer for every process on the machine, and secure event input held
    /// so that no other process can read the keyboard. The mouse survives the
    /// process — nothing but a login would put it back — which is why it is
    /// released here rather than left to the window teardown below.
    fn drop(&mut self) {
        let _pool = AutoreleasePool::push();
        if self.pointer_frozen {
            // SAFETY: takes an `int` by value; reconnecting is always legal.
            unsafe { ffi::CGAssociateMouseAndMouseCursorPosition(1) };
            self.pointer_frozen = false;
        }
        Self::show_cursor(self.visibility.want(false));
        Self::apply_secure_input(&mut self.secure_input, false);
        if self.presentation != value::PRESENTATION_DEFAULT {
            // SAFETY: the live singleton; `PRESENTATION_DEFAULT` is always a
            // legal combination.
            unsafe {
                ffi::msg_set_usize(
                    self.app,
                    ffi::sel(c"setPresentationOptions:"),
                    value::PRESENTATION_DEFAULT,
                );
            }
        }
        // Popups before the windows they belong to, deepest first.
        fn depth<'a>(windows: &'a Pool<AppWindow>, mut window: &'a AppWindow) -> usize {
            let mut depth = 0;
            while let Some(parent) = window
                .popup
                .and_then(|popup| windows.get(popup.parent.cast()))
            {
                depth += 1;
                window = parent;
            }
            depth
        }
        let mut windows: Vec<(usize, Id, Id)> = self
            .windows
            .iter()
            .map(|(_, state)| (depth(&self.windows, state), state.window, state.layer))
            .collect();
        windows.sort_by_key(|&(depth, _, _)| core::cmp::Reverse(depth));
        for (_, window, layer) in windows {
            // SAFETY: this shell's own windows, on the thread that created them
            // — a `Shell` is not `Send`, so this is that thread.
            unsafe { release_window(window, layer, true) };
        }
    }
}

/// Tests that need a real Mac, and are therefore the point of the
/// `macos` CI job.
///
/// **Nothing here is `#[ignore]`d**, on the same terms as the Win32 suite:
/// `docs/notes/process.md` calls a silently-skipped suite a known trap, and a
/// failure here is the runner's answer rather than a gap in the schedule.
///
/// # What this suite deliberately does **not** do, and why
///
/// It never creates a window. That is not a scoping choice — it is forced, and
/// the measurement is worth recording where the next person will look for it:
///
/// * AppKit is main-thread-only, and
///   `nextEventMatchingMask:untilDate:inMode:dequeue:` **raises** an
///   Objective-C exception when it is called anywhere else. An exception
///   unwinding through a Rust frame is undefined behaviour, so
///   [`AppKitShell::open`] refuses off the main thread rather than finding out.
/// * Rust's `libtest` runs a test body on a thread it **spawns**, always. That
///   was measured on this workspace's toolchain rather than assumed, both under
///   `cargo nextest` and by invoking the test binary directly with
///   `--test-threads=1`; the body is off the main thread in every case.
///
/// So a `#[test]` cannot drive a window on this platform, and the window-session
/// pass — open, pump to the first `Resized`, flip to borderless and back,
/// destroy — needs a target whose `main` this crate owns. `docs/backlog.md`
/// carries what that is and what it would take.
///
/// What is here instead is everything that genuinely can be checked from a
/// spawned thread, and it is not nothing: the **Objective-C runtime FFI itself**
/// — every `objc_msgSend` signature shape this backend transmutes, against
/// Foundation classes that are thread-safe, plus a class built and dispatched at
/// runtime the same way [`app`](super::app)'s delegate is. That is the single
/// highest-risk item in this backend, it is the one thing a Linux `cargo check`
/// cannot say anything about, and it is fully reachable here.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::super::ffi::{Imp, NSPoint, NSSize, ObjcBool};
    use super::*;
    use core::ffi::CStr;

    /// A rectangle no ABI would produce by accident, so a struct return that
    /// went through the wrong trampoline is visibly wrong rather than
    /// plausibly zero.
    const PROBE_RECT: NSRect = NSRect::new(-12.5, 37.25, 1280.75, 720.125);

    /// `(id, SEL) -> NSRect` — the shape that needs `objc_msgSend_stret` on
    /// x86_64 and must not use it on aarch64.
    ///
    /// # Safety
    ///
    /// Called only by the runtime, on an instance of the probe class.
    unsafe extern "C" fn probe_rect(_this: Id, _cmd: Sel) -> NSRect {
        PROBE_RECT
    }

    /// `(id, SEL, NSRect) -> f64` — a large struct **argument**, which is the
    /// other half of the same ABI question.
    ///
    /// # Safety
    ///
    /// Called only by the runtime, on an instance of the probe class.
    unsafe extern "C" fn probe_area(_this: Id, _cmd: Sel, rect: NSRect) -> f64 {
        rect.size.width * rect.size.height
    }

    /// `(id, SEL) -> BOOL`.
    ///
    /// # Safety
    ///
    /// Called only by the runtime, on an instance of the probe class.
    unsafe extern "C" fn probe_flag(_this: Id, _cmd: Sel) -> ObjcBool {
        ffi::YES
    }

    /// Builds the probe class once, exactly as `app::delegate_class` builds the
    /// delegate: allocate, add methods with their encodings, register.
    fn probe_class() -> Id {
        use std::sync::OnceLock;
        static PROBE: OnceLock<usize> = OnceLock::new();
        *PROBE.get_or_init(|| {
            let superclass = ffi::class(c"NSObject").expect("Foundation is linked");
            // SAFETY: a live superclass and a NUL-terminated literal name.
            let class =
                unsafe { ffi::objc_allocateClassPair(superclass, c"CrcblFfiProbe".as_ptr(), 0) };
            assert!(!class.is_null(), "objc_allocateClassPair refused the probe");
            let bool_encoding = std::ffi::CString::new(format!("{}@:", ffi::ENC_BOOL)).unwrap();
            let methods: [(&CStr, Imp, &CStr); 3] = [
                (
                    c"crcblProbeRect",
                    // SAFETY: a correctly-typed `extern "C"` function cast to
                    // the runtime's opaque IMP, with the matching encoding.
                    unsafe {
                        core::mem::transmute::<unsafe extern "C" fn(Id, Sel) -> NSRect, Imp>(
                            probe_rect,
                        )
                    },
                    c"{CGRect={CGPoint=dd}{CGSize=dd}}@:",
                ),
                (
                    c"crcblProbeArea:",
                    // SAFETY: as above.
                    unsafe {
                        core::mem::transmute::<unsafe extern "C" fn(Id, Sel, NSRect) -> f64, Imp>(
                            probe_area,
                        )
                    },
                    c"d@:{CGRect={CGPoint=dd}{CGSize=dd}}",
                ),
                (
                    c"crcblProbeFlag",
                    // SAFETY: as above.
                    unsafe {
                        core::mem::transmute::<unsafe extern "C" fn(Id, Sel) -> ObjcBool, Imp>(
                            probe_flag,
                        )
                    },
                    bool_encoding.as_c_str(),
                ),
            ];
            for (name, imp, types) in methods {
                // SAFETY: the class pair is allocated and not yet registered.
                let added =
                    unsafe { ffi::class_addMethod(class, ffi::sel(name), imp, types.as_ptr()) };
                assert_ne!(added, ffi::NO, "class_addMethod refused {name:?}");
            }
            // SAFETY: a complete, unregistered class pair.
            unsafe { ffi::objc_registerClassPair(class) };
            class as usize
        }) as Id
    }

    #[test]
    fn every_message_signature_this_backend_transmutes_dispatches_correctly() {
        // The aarch64 hazard, checked end to end: `objc_msgSend` has no variadic
        // ABI there, so a wrong signature reads its arguments out of the wrong
        // registers — it compiles, it links, it runs, and it is wrong. Both
        // sides of these calls are ours, so a mismatch is visible as a value
        // rather than as a crash somewhere later.
        let _pool = AutoreleasePool::push();
        let class = probe_class();
        // SAFETY: a registered class; `alloc`/`init` is how an `NSObject` is
        // made, and the object is released at the end of this test.
        let probe = unsafe {
            let allocated = ffi::msg(class, ffi::sel(c"alloc"));
            ffi::msg(allocated, ffi::sel(c"init"))
        };
        assert!(!probe.is_null(), "[[CrcblFfiProbe alloc] init] was nil");

        // A 32-byte struct **return**. On x86_64 this must go through
        // `objc_msgSend_stret` and on aarch64 it must not; getting it wrong on
        // either produces garbage rather than `PROBE_RECT`.
        // SAFETY: the probe implements this selector with this signature.
        let returned = unsafe { ffi::msg_rect(probe, ffi::sel(c"crcblProbeRect")) };
        assert_eq!(
            returned, PROBE_RECT,
            "an NSRect returned through the wrong msgSend trampoline"
        );

        // A 32-byte struct **argument**, which never uses the stret trampoline.
        // SAFETY: the probe implements this selector with this signature.
        let area = unsafe {
            let send: unsafe extern "C" fn(Id, Sel, NSRect) -> f64 = ffi::msg_send();
            send(probe, ffi::sel(c"crcblProbeArea:"), PROBE_RECT)
        };
        assert!(
            (area - PROBE_RECT.size.width * PROBE_RECT.size.height).abs() < 1e-9,
            "an NSRect argument arrived as something else: {area}"
        );

        // `BOOL`, which is `signed char` on one architecture and `_Bool` on the
        // other — the reason `ObjcBool` is `i8` and never Rust's `bool`.
        // SAFETY: the probe implements this selector with this signature.
        assert!(unsafe { ffi::msg_bool(probe, ffi::sel(c"crcblProbeFlag")) });

        // And the runtime's own answer about what it installed.
        // SAFETY: every object answers `respondsToSelector:`.
        unsafe {
            assert!(ffi::responds_to(probe, ffi::sel(c"crcblProbeRect")));
            assert!(!ffi::responds_to(probe, ffi::sel(c"crcblNoSuchMethod")));
            ffi::msg_void(probe, ffi::sel(c"release"));
        }
    }

    #[test]
    fn foundation_round_trips_through_the_named_message_wrappers() {
        // The other shapes, against classes whose behaviour is defined by
        // somebody else — so this checks the wrappers rather than checking a
        // probe against itself.
        let _pool = AutoreleasePool::push();

        // `msg_send` with a `*const c_char` argument, `msg` with no argument and
        // a pointer return, and the string helpers over both.
        // SAFETY: an autoreleased string, valid for the pool above.
        let string = unsafe { ffi::nsstring("59.94 Hz — ✓") }.expect("no interior NUL");
        // SAFETY: a live NSString.
        assert_eq!(
            unsafe { ffi::string_from_nsstring(string) }.as_deref(),
            Some("59.94 Hz — ✓"),
            "UTF-8 did not survive the round trip"
        );
        // SAFETY: a live NSString; a string with an interior NUL is refused
        // before any message is sent.
        assert!(unsafe { ffi::nsstring("bad\0title") }.is_none());

        // `msg_usize`: a count, in UTF-16 code units, which is what `length`
        // means and is not the byte length.
        // SAFETY: a live NSString.
        let length = unsafe { ffi::msg_usize(string, ffi::sel(c"length")) };
        assert_eq!(length, "59.94 Hz — ✓".encode_utf16().count());

        // `msg_f64`: a `CGFloat`/`double` return.
        // SAFETY: a live NSString; `doubleValue` parses its leading number.
        let parsed = unsafe { ffi::msg_f64(string, ffi::sel(c"doubleValue")) };
        assert!((parsed - 59.94).abs() < 1e-9, "doubleValue gave {parsed}");

        // A 16-byte struct return, which goes back in registers on both ABIs and
        // therefore must **not** use the stret trampoline — `msg_send` rather
        // than `msg_send_stret`, and the signature spelled out here because no
        // named wrapper has a second caller to earn one.
        let value_class = ffi::class(c"NSValue").expect("Foundation is linked");
        // SAFETY: `valueWithSize:` takes an `NSSize` and returns an
        // autoreleased `NSValue`; `sizeValue` reads it back.
        let (boxed, unboxed) = unsafe {
            let with_size: unsafe extern "C" fn(Id, Sel, NSSize) -> Id = ffi::msg_send();
            let boxed = with_size(
                value_class,
                ffi::sel(c"valueWithSize:"),
                NSSize::new(1280.0, 720.5),
            );
            let size_value: unsafe extern "C" fn(Id, Sel) -> NSSize = ffi::msg_send();
            (boxed, size_value(boxed, ffi::sel(c"sizeValue")))
        };
        assert!(!boxed.is_null());
        assert_eq!(unboxed, NSSize::new(1280.0, 720.5));

        // And `msg_rect` against Foundation rather than against our own probe,
        // so both halves of the stret decision are checked against code we did
        // not write.
        // SAFETY: `valueWithRect:` takes an `NSRect` and returns an
        // autoreleased `NSValue`; `rectValue` reads it back.
        let round_tripped = unsafe {
            let with_rect: unsafe extern "C" fn(Id, Sel, NSRect) -> Id = ffi::msg_send();
            let boxed = with_rect(value_class, ffi::sel(c"valueWithRect:"), PROBE_RECT);
            ffi::msg_rect(boxed, ffi::sel(c"rectValue"))
        };
        assert_eq!(round_tripped, PROBE_RECT);
        assert_eq!(round_tripped.origin, NSPoint { x: -12.5, y: 37.25 });
    }

    #[test]
    fn a_class_this_image_does_not_have_is_none_rather_than_nil() {
        // The difference between a diagnosis and a shell that sends messages to
        // `nil` forever, doing nothing and reporting zero.
        assert!(ffi::class(c"NSObject").is_some());
        assert!(ffi::class(c"NSApplication").is_some(), "AppKit is linked");
        assert!(
            ffi::class(c"CAMetalLayer").is_some(),
            "QuartzCore is linked"
        );
        assert!(ffi::class(c"NoSuchClassAnywhere").is_none());

        // Selectors always exist, because registering one is what asking for it
        // does — which is why `sel` has no `Option` and `class` does.
        assert!(!ffi::sel(c"description").is_null());
        assert_eq!(ffi::sel(c"description"), ffi::sel(c"description"));
        assert_ne!(ffi::sel(c"description"), ffi::sel(c"hash"));
    }

    #[test]
    fn opening_the_shell_off_the_main_thread_is_refused_by_name() {
        // The guard, exercised the way it will really be hit. AppKit raises an
        // Objective-C exception from `nextEventMatchingMask:` on a secondary
        // thread and an exception unwinding into Rust is undefined behaviour, so
        // "fails loudly" has to mean *before* the first AppKit call, not during
        // it.
        //
        // A thread is spawned explicitly rather than relying on the test body
        // already being on one: libtest's threading is not part of this
        // backend's contract, and a harness that ever ran bodies on the main
        // thread would silently turn this into a test of nothing.
        let outcome = std::thread::spawn(|| match AppKitShell::open() {
            Ok(_) => Err("a shell was opened on a spawned thread".to_string()),
            Err(error) => Ok(error.to_string()),
        })
        .join()
        .expect("the probe thread panicked");
        let message = outcome.expect("open() must refuse off the main thread");
        assert!(
            message.contains("main thread"),
            "the refusal has to name the rule, or nobody can act on it: {message}"
        );
    }

    #[test]
    fn the_runner_has_a_graphics_session_at_all() {
        // CoreGraphics rather than AppKit, deliberately: these calls are
        // documented thread-safe, so this is the one thing about the runner's
        // display that a spawned test body can ask. `0` is what a process with
        // no window server gets, and it is what a future window-session pass
        // would fail on first.
        let display = monitors::main_display();
        assert_ne!(
            display, 0,
            "CGMainDisplayID answered 0, so this runner has no graphics session and no \
             AppKit window could open on it either"
        );
        // Not asserted to be non-zero: CoreGraphics genuinely declines to state
        // a rate for some displays, and `MonitorInfo::refresh_millihertz`
        // documents zero as "cannot determine". Printed so that the first run
        // says which kind of display this is.
        let millihertz = monitors::refresh_millihertz(display);
        println!("main display {display}: {millihertz} mHz");
        assert!(millihertz == 0 || millihertz > 20_000, "{millihertz} mHz");
    }
}
