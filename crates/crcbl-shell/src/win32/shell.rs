//! [`Win32Shell`] — the shell itself and its window bookkeeping. The message
//! pump is in `pump`, and the [`Shell`] implementation in `seam`.

mod pump;
mod record;
mod seam;

#[cfg(test)]
use pump::Wake;
pub(super) use record::{
    Saved,
    WinWindow,
};

use core::ffi::c_void;
use core::ptr::{
    self,
    NonNull,
};
use std::collections::VecDeque;
use std::rc::Rc;

use crcbl_core::{
    EventTime,
    Pool,
};

use crate::preedit::Composing;
use crate::{
    ClipboardContent,
    MimeType,
    MonitorId,
    MonitorInfo,
    ShellBackend,
    ShellCaps,
    ShellError,
    ShellEvent,
    WindowId,
};
#[cfg(doc)]
use crate::{
    ClipboardRequestId,
    Shell,
    WindowState,
};

use super::TimeBase;
use super::clipboard::{
    self,
    Clipboard,
    Opened,
};
use super::devices::{
    Attribution,
    DeviceTable,
};
use super::ffi::{
    self,
    Handle,
    value,
};
use super::icon;
use super::input;
use super::input::Contact;
use super::keys::{
    Consumed,
    Utf16,
};
use super::panel::Panel;
use super::pointer::{
    RawMotion,
    Visibility,
};
use super::proc::Shared;
use super::window;

/// A [`Shell`] backed by Win32.
///
/// Constructed through [`open`](crate::open) or
/// [`open_backend`](crate::open_backend); see the [module docs](super) for what
/// this backend implements, what waits for W2 and W3, and where Windows differs
/// from every other implementation of this seam.
pub struct Win32Shell {
    /// `HINSTANCE` of the module that registered the window class.
    instance: NonNull<c_void>,
    /// What the window procedure reaches through `GWLP_USERDATA`.
    ///
    /// An `Rc` because the procedure holds a raw pointer into it that must stay
    /// valid for as long as any window exists — which [`drop`](Self::drop)
    /// guarantees by destroying every window first.
    shared: Rc<Shared>,
    windows: Pool<WinWindow>,
    pub(super) monitors: Vec<MonitorInfo>,
    /// Device name → the [`MonitorId`] it was given, so an id is never reused
    /// within a session — the obligation [`monitor`](crate::monitor) states.
    pub(super) monitor_ids: Vec<(String, MonitorId)>,
    pub(super) next_monitor_id: u32,
    queue: VecDeque<ShellEvent>,
    time: TimeBase,
    /// The half-finished surrogate pair `WM_CHAR` may be in the middle of.
    ///
    /// Shell-wide rather than per window because the messages are a stream on
    /// one thread and only the focused window receives them: two windows cannot
    /// interleave halves of a pair.
    pub(super) text: Utf16,
    /// The previous absolute raw sample, for a device that reports positions.
    pub(super) raw_motion: RawMotion,
    /// Every touch contact currently down, with where it was last seen.
    pub(super) contacts: Vec<Contact>,
    /// Raw input handles and the stable [`DeviceId`](crcbl_core::input::DeviceId)s
    /// behind them.
    pub(super) devices: DeviceTable,
    /// Raw reports waiting for the key and button messages they produced.
    pub(super) attribution: Attribution,
    /// The high-resolution waitable timer a timed [`wait`](Self::wait) sleeps
    /// on, or `None` where the system refused one (before Windows 10 1803), in
    /// which case the wait falls back to its own millisecond timeout.
    wait_timer: Option<NonNull<c_void>>,
    /// The doorbell [`waker`](Shell::waker) hands out, made on the first ask
    /// and in the wait's handle set from then on — see `win32::wake`.
    wake: Option<std::sync::Arc<super::wake::WakeEvent>>,
    /// The windows showing a pre-edit, so an input method that ends a
    /// composition twice over reports it once.
    pub(super) composing: Composing,
    /// The keys an input method consumed, whose releases are not reported
    /// either.
    pub(super) consumed: Consumed,
    /// `ShowCursor`'s reference count, kept balanced.
    pub(super) visibility: Visibility,
    /// The next [`ClipboardRequestId`], which is unique for the session.
    ///
    /// Every read is answered before
    /// [`clipboard_request`](Shell::clipboard_request) returns, so nothing is
    /// keyed by this — but the seam promises ids are unique within a shell, and
    /// a consumer with two reads in flight tells them apart by nothing else.
    next_request: u32,
    /// [`Shell::request_frame`]s the next pump answers: nothing in a plain
    /// `HWND`'s messages paces presents, so
    /// [`ShellCaps::FRAME_CALLBACK`] is clear.
    frames: crate::frame::FrameRequests,
    /// The windows [`set_idle_inhibit`](Shell::set_idle_inhibit) is keeping
    /// the display on for, and this thread's execution state that follows
    /// them; see [`awake`](super::awake).
    idle: super::awake::IdleInhibit,
    /// The executable's icon group, looked up once, that each window's
    /// [`Icons`](icon::Icons) load from; `None` when it embeds no icon.
    pub(super) icon_source: Option<Rc<icon::IconSource>>,
    caps: ShellCaps,
}

impl core::fmt::Debug for Win32Shell {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Win32Shell")
            .field("windows", &self.windows.len())
            .field("monitors", &self.monitors.len())
            .field("queued_events", &self.queue.len())
            .finish()
    }
}

/// Asks for per-monitor-v2 DPI awareness, once per process.
///
/// # Already set is not a failure
///
/// DPI awareness is a **process** property and something else may have set it
/// first — an application manifest, a host that embedded this engine, or an
/// earlier [`Win32Shell`] in the same process. All three answer
/// `ERROR_ACCESS_DENIED`, which means "it is already decided", not "it did not
/// work. Treating that as an error would make the second shell in a process
/// fail to open for a reason that is not a problem.
///
/// Anything else is logged and survived: a per-monitor-*v1* process still gets
/// correct scale factors, it just does not get `WM_DPICHANGED`'s suggested
/// rectangle, so a window dragged between monitors of different scales is left
/// for the user to resize. That is a degraded desktop, not a broken one, and
/// refusing to open a window over it would be worse.
fn set_dpi_awareness() {
    // SAFETY: the argument is a context pseudo-handle passed by value; the call
    // reads no memory of ours and cannot fail in a way that leaves state
    // half-changed.
    if unsafe { ffi::SetProcessDpiAwarenessContext(value::DPI_PER_MONITOR_AWARE_V2) } != 0 {
        crcbl_core::log::debug!("per-monitor-v2 DPI awareness is on");
        return;
    }
    // SAFETY: reads this thread's last error code, which the call above set.
    let error = unsafe { ffi::GetLastError() };
    if error == value::ERROR_ACCESS_DENIED {
        crcbl_core::log::debug!("the process DPI awareness was already set; leaving it alone");
        return;
    }
    crcbl_core::log::warn!(
        "SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) failed with Win32 error {error}; \
         window scale factors will still be reported, but a window dragged between monitors of \
         different scales will not be resized for the new one"
    );
}

impl Win32Shell {
    /// Sets up the process's DPI awareness, registers the window class and
    /// enumerates the monitors.
    ///
    /// There is no connection to make — the window system is the kernel this
    /// process is already running on — so the only thing that can genuinely
    /// fail is the class registration, which is what a process with no usable
    /// window station cannot do. That makes it the honest failure point, and
    /// its `GetLastError` code the honest diagnostic.
    ///
    /// # Errors
    ///
    /// [`ShellError::Connect`] if the module handle or the window class could
    /// not be obtained.
    pub fn open() -> Result<Self, ShellError> {
        set_dpi_awareness();

        // SAFETY: a null module name asks for the handle of the executable that
        // started the process, which is documented never to fail for the
        // current module and is a pseudo-handle that needs no release.
        let instance = unsafe { ffi::GetModuleHandleW(ptr::null()) };
        let Some(instance) = NonNull::new(instance) else {
            return Err(ShellError::Connect {
                backend: ShellBackend::Win32,
                detail: "GetModuleHandleW(NULL) returned null".to_string(),
            });
        };
        window::register_class(instance.as_ptr())?;
        // Before any window exists, because the registration is per process and
        // the capability set is latched from whether it took.
        let raw_motion = input::register_raw_input();

        let mut shell = Self {
            instance,
            shared: Rc::new(Shared::default()),
            windows: Pool::new(),
            monitors: Vec::new(),
            monitor_ids: Vec::new(),
            next_monitor_id: 1,
            queue: VecDeque::new(),
            time: TimeBase::at(ffi::tick_nanos()),
            text: Utf16::default(),
            raw_motion: RawMotion::default(),
            contacts: Vec::new(),
            devices: DeviceTable::default(),
            attribution: Attribution::default(),
            // SAFETY: null attributes and a null name ask for an unnamed timer
            // with default security; the flags and access mask are constants
            // the call documents. A null return is a refusal, kept as `None`.
            wait_timer: NonNull::new(unsafe {
                ffi::CreateWaitableTimerExW(
                    ptr::null(),
                    ptr::null(),
                    value::CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    value::TIMER_SET_AND_WAIT,
                )
            }),
            wake: None,
            composing: Composing::default(),
            consumed: Consumed::default(),
            visibility: Visibility::default(),
            next_request: 1,
            frames: crate::frame::FrameRequests::default(),
            idle: super::awake::IdleInhibit::default(),
            // SAFETY: `instance` is the executable's module, loaded for as
            // long as the process runs.
            icon_source: unsafe { icon::IconSource::of(instance.as_ptr()) }.map(Rc::new),
            caps: Self::latch_caps(raw_motion),
        };
        shell.monitors = shell.enumerate_monitors();
        Ok(shell)
    }

    /// The capability set, which on this platform is a constant but one.
    ///
    /// See the [module docs](super) for why there is almost nothing to compute
    /// it from: every API this backend uses is present above its version floor
    /// or the process would not have started. The exception is
    /// [`RAW_POINTER_MOTION`](ShellCaps::RAW_POINTER_MOTION), which is latched
    /// from whether `RegisterRawInputDevices` actually took — the one call in
    /// this backend that can be refused for a reason outside the version floor.
    /// Each bit set here is exercised by a test in this module.
    const fn latch_caps(raw_motion: bool) -> ShellCaps {
        let caps = ShellCaps::MULTI_WINDOW
            .union(ShellCaps::EVENT_WAIT)
            .union(ShellCaps::WINDOW_POSITION)
            .union(ShellCaps::SERVER_DECORATIONS)
            .union(ShellCaps::FRACTIONAL_SCALE)
            .union(ShellCaps::ASPECT_HINT_HONORED)
            .union(ShellCaps::POINTER_LOCK)
            .union(ShellCaps::POINTER_CONFINE)
            .union(ShellCaps::POINTER_WARP)
            .union(ShellCaps::CLIPBOARD)
            .union(ShellCaps::DRAG_DROP)
            .union(ShellCaps::TEXT_IME)
            .union(ShellCaps::TEXT_COMPOSE)
            .union(ShellCaps::TOUCH)
            .union(ShellCaps::PANEL)
            .union(ShellCaps::PANEL_RESERVE)
            .union(ShellCaps::POPUP)
            .union(ShellCaps::POPUP_REPOSITION)
            .union(ShellCaps::TRANSPARENT)
            .union(ShellCaps::CURSOR_SHAPE)
            .union(ShellCaps::INPUT_REGION)
            .union(ShellCaps::IDLE_INHIBIT)
            .union(ShellCaps::OPEN_URL);
        #[cfg(feature = "accesskit")]
        let caps = caps.union(ShellCaps::ACCESSIBILITY);
        if raw_motion {
            caps.union(ShellCaps::RAW_POINTER_MOTION)
        } else {
            caps
        }
    }

    pub(super) fn instance(&self) -> Handle {
        self.instance.as_ptr()
    }

    pub(super) fn shared(&self) -> &Shared {
        &self.shared
    }

    /// The pointer the window procedure will find in `GWLP_USERDATA`.
    ///
    /// Borrowed from the `Rc`, not leaked out of it: the shell owns the
    /// allocation and outlives every window that holds this pointer.
    pub(super) fn shared_ptr(&self) -> *mut c_void {
        Rc::as_ptr(&self.shared) as *mut c_void
    }

    pub(super) fn window(&self, window: WindowId) -> Result<&WinWindow, ShellError> {
        self.windows
            .get(window.cast())
            .ok_or_else(|| ShellError::invalid_window(window))
    }

    pub(super) fn window_mut(&mut self, window: WindowId) -> Result<&mut WinWindow, ShellError> {
        self.windows
            .get_mut(window.cast())
            .ok_or_else(|| ShellError::invalid_window(window))
    }

    /// The id a device name was given, if this session has seen it.
    pub(super) fn monitor_id_of(&self, device: &str) -> Option<MonitorId> {
        self.monitor_ids
            .iter()
            .find(|(known, _)| known == device)
            .map(|(_, id)| *id)
    }

    /// Every live window, by the handle the seam names it with.
    pub(super) fn windows_iter(&self) -> impl Iterator<Item = (WindowId, &WinWindow)> {
        self.windows
            .iter()
            .map(|(handle, window)| (handle.cast(), window))
    }

    /// A message's `GetMessageTime` on the engine's clock.
    ///
    /// The clock is read *now* rather than being cached, because
    /// [`TimeBase::widen`] resolves the message's 32 bits against a full-width
    /// reading and a stale one would resolve the wrap the wrong way for exactly
    /// as long as it was stale.
    pub(super) fn event_time(&self, millis: u32) -> EventTime {
        self.time.event_time_at(ffi::tick_nanos(), millis)
    }

    /// Queues an event for the current [`pump`](Shell::pump) to deliver.
    pub(super) fn queue_event(&mut self, event: ShellEvent) {
        self.queue.push_back(event);
    }

    /// Discards any clipboard answer queued for a window that has just died.
    ///
    /// [Obligation 4](Shell) is about *accepted* requests and
    /// [obligation 1](Shell) forbids an event naming a stale handle; where they
    /// meet, the stale handle wins, exactly as the X11 backend decides it. A
    /// consumer can see a handle it destroyed; it cannot see an answer it will
    /// never be given for a window it no longer has.
    ///
    /// The window here is narrow — this backend answers a read before
    /// [`clipboard_request`](Shell::clipboard_request) returns, so the answer is
    /// only ever queued for the length of one frame — but a consumer that reads
    /// the clipboard and then closes the window in the same frame is an ordinary
    /// "paste and dismiss the dialog", not a contrivance.
    fn drop_clipboard_answers(&mut self, window: WindowId) {
        self.queue.retain(|event| {
            !matches!(event, ShellEvent::ClipboardData { window: asked, .. } if *asked == window)
        });
    }

    /// Drops everything kept for a window just taken out of the pool, whether
    /// this shell destroyed it or the system did.
    fn forget_window(&mut self, window: WindowId, key: isize) {
        self.shared.forget(key);
        self.drop_clipboard_answers(window);
        self.forget_input(window);
        // The window is gone whatever this answers, so a refused release is
        // reported rather than failing the destroy; it is tried again on the
        // next change and when the shell is dropped.
        if let Err(error) = self.idle.forget(window) {
            crcbl_core::log::warn!("releasing the display for a destroyed window: {error}");
        }
    }

    /// The clipboard's content in `mime`, read now.
    ///
    /// The whole of the read, and it is synchronous because Win32's clipboard
    /// is content rather than an owner to negotiate with — see [`clipboard`].
    /// The three outcomes are the three [`ClipboardContent`] means:
    ///
    /// * **The format is not there** — [`Empty`](ClipboardContent::Empty),
    ///   which the seam defines as merging "holds nothing" with "holds nothing
    ///   in that format". Both are true here and neither is a failure.
    /// * **The clipboard could not be opened or locked** —
    ///   [`Unavailable`](ClipboardContent::Unavailable). There may well be
    ///   something on it; we could not get at it.
    /// * **Anything else** — [`Bytes`](ClipboardContent::Bytes), possibly
    ///   empty, which is a successful transfer of nothing.
    fn read_clipboard(&self, hwnd: Handle, mime: MimeType) -> ClipboardContent {
        let Some(format) = clipboard::format_id(mime) else {
            // The window station would not name the format, so nothing can have
            // published anything under it. `format_id` has already logged.
            return ClipboardContent::Unavailable;
        };
        let board = match Clipboard::open(hwnd) {
            Ok(board) => board,
            Err(refused) => {
                crcbl_core::log::warn!(
                    "the clipboard was not readable within {:?}: {refused:?}",
                    clipboard::OPEN_BUDGET
                );
                return ClipboardContent::Unavailable;
            }
        };
        if let Opened::After { attempts } = board.opened() {
            crcbl_core::log::debug!(
                "the clipboard was held by another process for {attempts} attempts"
            );
        }
        let Some(bytes) = board.get(format) else {
            // A file list with no registered `text/uri-list` beside it is what
            // Explorer's "copy" leaves, and it is answered as one. The
            // registered format is asked first; see `clipboard`'s module docs.
            if mime == MimeType::UriList
                && let Some(list) = board.file_uri_list()
            {
                return ClipboardContent::Bytes(list);
            }
            // `GetClipboardData` answering null is "no such format on the
            // clipboard", which is exactly `Empty`. A lock failure logs and
            // lands here too — rare enough that distinguishing it would mean
            // threading an outcome through for a case nobody has seen.
            return ClipboardContent::Empty;
        };
        match clipboard::encoding_for(mime) {
            clipboard::Encoding::UnicodeText => {
                ClipboardContent::Bytes(clipboard::utf8_from_utf16_bytes(&bytes))
            }
            clipboard::Encoding::Registered(_) => {
                ClipboardContent::Bytes(clipboard::trim_trailing_nuls(&bytes).to_vec())
            }
        }
    }

    /// The [`WindowId`] owning an `HWND`, for routing a raw event.
    /// The system or the shell asked for a window to go: `WM_CLOSE`, or a
    /// panel's monitor being unplugged.
    ///
    /// One request until it is answered, as on Wayland.
    pub(super) fn close_requested(&mut self, window: WindowId) {
        let Ok(state) = self.window_mut(window) else {
            return;
        };
        if state.close_pending {
            return;
        }
        state.close_pending = true;
        self.queue.push_back(ShellEvent::CloseRequested { window });
    }

    /// How a panel or a popup is shown: whether it takes the keyboard when it
    /// appears. `None` for every other window, which `set_visible` shows the
    /// ordinary way. A grabbing popup takes the keyboard as an exclusive
    /// panel does; every other popup is shown as a panel that takes none.
    fn furniture_keyboard(
        panel: Option<&Panel>,
        popup: Option<crate::PopupInput>,
    ) -> Option<crate::PanelKeyboard> {
        match (panel, popup) {
            (Some(panel), _) => Some(panel.keyboard),
            (None, Some(crate::PopupInput::Grab)) => Some(crate::PanelKeyboard::Exclusive),
            (None, Some(_)) => Some(crate::PanelKeyboard::None),
            (None, None) => None,
        }
    }

    /// Shows a panel through [`show_panel`](Self::show_panel), records
    /// whether it is now showing, and queues
    /// [`FocusRefused`](ShellEvent::FocusRefused) if the foreground it asked
    /// for was refused.
    fn show_panel_window(
        &mut self,
        window: WindowId,
        keyboard: crate::PanelKeyboard,
    ) -> Result<(), ShellError> {
        let hwnd = self.window(window)?.raw();
        let granted = Self::show_panel(hwnd, keyboard);
        self.window_mut(window)?.visible = Self::is_showing(hwnd);
        if !granted {
            self.queue.push_back(ShellEvent::FocusRefused { window });
        }
        Ok(())
    }

    fn window_by_key(&self, key: isize) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|(_, window)| window.key == key)
            .map(|(handle, _)| handle.cast())
    }

    fn unsupported(what: &'static str) -> ShellError {
        ShellError::Unsupported {
            backend: ShellBackend::Win32,
            what,
        }
    }

    /// Whether a window is on screen and not iconified.
    ///
    /// Asked rather than assumed, because `ShowWindow` does not always do what
    /// it was told: showing an already-visible window is a no-op that still
    /// returns, and a minimized window is `IsWindowVisible` **and** `IsIconic`.
    /// [`WindowState::visible`] is defined as "mapped and not minimized", which
    /// is exactly this expression.
    fn is_showing(hwnd: Handle) -> bool {
        // SAFETY: `hwnd` is a live window of this shell; both calls only read.
        unsafe { ffi::IsWindowVisible(hwnd) != 0 && ffi::IsIconic(hwnd) == 0 }
    }
}

impl Drop for Win32Shell {
    /// Destroys every window this shell still owns.
    ///
    /// The order is the whole soundness argument for the raw pointer in
    /// `GWLP_USERDATA`: `DestroyWindow` dispatches `WM_DESTROY` and
    /// `WM_NCDESTROY` into the window procedure **synchronously**, and the
    /// procedure reads [`Shared`] through that pointer. Both messages therefore
    /// have to run while this `Rc` is still alive, which is exactly what doing
    /// it here — before the field is dropped — guarantees.
    ///
    /// The window class is deliberately not unregistered; see [`window`].
    /// Neither is the raw-input registration; see [`input`].
    ///
    /// # Two pieces of desktop state have to be handed back
    ///
    /// Both are process- or thread-wide rather than per window, so destroying
    /// the windows does not undo them, and both are user-visible if they are
    /// left behind:
    ///
    /// * The **cursor clip**. A process that exits with the cursor clipped
    ///   leaves it clipped to a rectangle no window occupies. Windows does clean
    ///   this up when the *process* exits, which is exactly why it must be done
    ///   here — a shell dropped by a host application that keeps running would
    ///   otherwise hold the desktop hostage with no window to point at.
    /// * The **`ShowCursor` count**, for the same reason and with the same
    ///   asymmetry: one hide outstanding is an invisible cursor over every
    ///   window this thread owns afterwards.
    ///
    /// The thread's execution state, held while a window asked
    /// [`set_idle_inhibit`](Shell::set_idle_inhibit), is a third, and the
    /// `idle` field releases it when it is dropped after this.
    fn drop(&mut self) {
        input::release_clip();
        Self::show_cursor(self.visibility.want(false));
        // Popups before the windows they belong to, deepest first, so each is
        // destroyed by this shell rather than taken down with its owner.
        fn depth<'a>(windows: &'a Pool<WinWindow>, mut window: &'a WinWindow) -> usize {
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
        let mut windows: Vec<(usize, Handle)> = self
            .windows
            .iter()
            .map(|(_, window)| (depth(&self.windows, window), window.raw()))
            .collect();
        windows.sort_by_key(|&(depth, _)| core::cmp::Reverse(depth));
        let windows: Vec<Handle> = windows.into_iter().map(|(_, hwnd)| hwnd).collect();
        // The work area an appbar reserved outlives its window otherwise.
        for (_, window) in self.windows.iter() {
            if window.panel.is_some_and(|panel| panel.appbar) {
                self.remove_appbar(window.raw());
            }
            if window.app_id {
                super::app_id::clear(window.raw());
            }
        }
        for hwnd in windows {
            // SAFETY: destroying this shell's own windows from the thread that
            // created them — a `Shell` is not `Send`, so this is that thread.
            unsafe { ffi::DestroyWindow(hwnd) };
        }
        if let Some(timer) = self.wait_timer.take() {
            // SAFETY: the timer handle `open` created, closed once; no wait on
            // it can be in progress, because only `wait` waits on it and
            // `drop` has the shell exclusively.
            unsafe { ffi::CloseHandle(timer.as_ptr()) };
        }
    }
}

/// Tests that need a real desktop, and are therefore the point of the
/// `windows` CI job.
///
/// **Almost nothing here is `#[ignore]`d, and the exceptions are named where
/// they sit.** `docs/process.md` calls a silently-skipped suite a known
/// trap, and this slice is deliberately how the project finds out whether a
/// GitHub runner gives a process a usable window station: if it does not,
/// [`Win32Shell::open`] fails and every one of these says so, which is an
/// answer. A skipped test is not.
///
/// The exceptions are the three pointer tests whose precondition is a
/// foreground window on an uncontended desktop, which a shared runner does not
/// provide. They are not skipped — `run-win32-e2e.ps1` passes `--run-ignored
/// all` and runs on a real interactive desktop, which is the only place that
/// precondition holds. Each carries its own comment saying so.
#[cfg(all(test, target_os = "windows"))]
mod tests;
