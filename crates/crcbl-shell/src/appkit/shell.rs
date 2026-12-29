//! [`AppKitShell`] — the shell itself and its window bookkeeping. The event
//! pump is in `pump`, and the [`Shell`] implementation in `seam`.

mod desktop;
mod pump;
mod record;
mod seam;

pub(super) use record::{
    AppWindow,
    Saved,
};

use core::ptr;
use std::collections::VecDeque;
use std::rc::Rc;

use crcbl_core::Pool;

use crate::preedit::Composing;
use crate::{
    ClipboardContent,
    MimeType,
    MonitorId,
    MonitorInfo,
    ShellCaps,
    ShellError,
    ShellEvent,
    WindowId,
};
#[cfg(doc)]
use crate::{
    ClipboardRequestId,
    Shell,
};

use super::TimeBase;
use super::app::{
    self,
    Delegate,
    Shared,
};
use super::ffi::{
    self,
    Id,
    Pool as AutoreleasePool,
    value,
};
use super::input;
use super::keys::SecureInput;
use super::monitors::{
    self,
    Screen,
};
use super::pasteboard;
use super::pointer::Visibility;

/// A [`Shell`] backed by AppKit.
///
/// Constructed through [`open`](crate::open) or
/// [`open_backend`](crate::open_backend); see the [module docs](super) for what
/// this backend implements, what waits for M2 and M3, and where macOS differs
/// from every other implementation of this seam.
pub struct AppKitShell {
    /// The `NSApplication` singleton, which the runtime owns for the life of the
    /// process.
    pub(super) app: Id,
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
    pub(super) delegate: Delegate,
    /// What the delegate callbacks write into.
    ///
    /// An `Rc` because [`Delegate`] holds a raw pointer into it that must stay
    /// valid for as long as the delegate is registered, which the field above
    /// guarantees by being dropped first.
    pub(super) shared: Rc<Shared>,
    pub(super) windows: Pool<AppWindow>,
    /// The screens in AppKit's own space, for placement. See [`monitors`] for
    /// why both forms are kept.
    pub(super) screens: Vec<Screen>,
    pub(super) monitors: Vec<MonitorInfo>,
    /// `CGDirectDisplayID` → the [`MonitorId`] it was given, so an id is never
    /// reused within a session — the obligation [`monitor`](crate::monitor)
    /// states.
    pub(super) monitor_ids: Vec<(u32, MonitorId)>,
    pub(super) next_monitor_id: u32,
    pub(super) queue: VecDeque<ShellEvent>,
    /// The presentation options last written to `NSApplication`, so that the
    /// process-wide setting is touched only when it changes.
    pub(super) presentation: usize,
    /// Puts `-[NSEvent timestamp]` on the engine's clock. See [`TimeBase`].
    pub(super) time: TimeBase,
    /// The `+[NSCursor hide]` count this shell holds, kept balanced.
    pub(super) visibility: Visibility,
    /// The next [`ClipboardRequestId`], which is unique for the session.
    ///
    /// A counter rather than a slot map: nothing outlives the
    /// [`clipboard_request`](Shell::clipboard_request) that issued it, because
    /// the answer is queued before that call returns — see there.
    pub(super) next_request: u32,
    /// Whether this shell currently has the mouse disconnected from the cursor.
    ///
    /// Desktop-wide state, so it is tracked and handed back exactly as the
    /// presentation options are — see [`input`], which argues why losing focus
    /// releases it.
    pub(super) pointer_frozen: bool,
    /// The doorbell [`waker`](Shell::waker) hands out, made on the first ask.
    pub(super) wake: Option<std::sync::Arc<super::wake::AppKitWake>>,
    /// Whether a drain took a ring's event since the last wait, which ends
    /// that wait at once — see [`wait`](Self::wait).
    pub(super) woken: bool,
    /// The windows showing a pre-edit, so each composition ends once.
    pub(super) composing: Composing,
    /// The `EnableSecureEventInput` this shell holds, kept balanced. See
    /// [`refresh_secure_input`](Self::refresh_secure_input).
    pub(super) secure_input: SecureInput,
    /// [`Shell::request_frame`]s the next pump answers; see
    /// [`caps`](Shell::caps) for why [`ShellCaps::FRAME_CALLBACK`] is clear.
    pub(super) frames: crate::frame::FrameRequests,
    pub(super) caps: ShellCaps,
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
    pub(super) fn window_by_key(&self, key: usize) -> Option<WindowId> {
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
    pub(super) fn drop_clipboard_answers(&mut self, window: WindowId) {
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
    pub(super) fn read_pasteboard(mime: MimeType) -> ClipboardContent {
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
pub(super) unsafe fn release_window(window: Id, layer: Id, close: bool) {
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
/// `docs/process.md` calls a silently-skipped suite a known trap, and a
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
/// destroy — needs a target whose `main` this crate owns, which is
/// `tests/appkit_session.rs`.
///
/// What is here instead is everything that genuinely can be checked from a
/// spawned thread, and it is not nothing: the **Objective-C runtime FFI itself**
/// — every `objc_msgSend` signature shape this backend transmutes, against
/// Foundation classes that are thread-safe, plus a class built and dispatched at
/// runtime the same way [`app`](super::app)'s delegate is. That is the single
/// highest-risk item in this backend, it is the one thing a Linux `cargo check`
/// cannot say anything about, and it is fully reachable here.
#[cfg(all(test, target_os = "macos"))]
mod tests;
