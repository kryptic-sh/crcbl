//! [`Shell`] trait implementation for [`Win32Shell`].

use core::ptr::NonNull;
use core::time::Duration;
use std::rc::Rc;

use crcbl_core::SurfaceTarget;

#[cfg(doc)]
use crate::ClipboardContent;
use crate::{
    ClipboardOffer,
    ClipboardRequestId,
    CloseReply,
    CursorIcon,
    DisplayMode,
    MimeType,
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
    WebUrl,
    WindowConfiguration,
    WindowDesc,
    WindowId,
    WindowState,
};

use super::super::browser;
use super::super::clipboard::{
    self,
    Clipboard,
    Opened,
};
use super::super::ffi::{
    self,
    value,
};
use super::super::geometry;
use super::super::icon;
use super::super::input;
use super::super::panel::Panel;
use super::super::proc;
use super::pump::Wake;
use super::{
    Win32Shell,
    WinWindow,
};

impl Shell for Win32Shell {
    fn backend(&self) -> ShellBackend {
        ShellBackend::Win32
    }

    /// What this backend can do, fixed for the shell's lifetime.
    ///
    /// Each bit is a claim about code that exists in this backend:
    ///
    /// * [`MULTI_WINDOW`](ShellCaps::MULTI_WINDOW) — nothing about a window
    ///   class or a message queue is single-window.
    /// * [`EVENT_WAIT`](ShellCaps::EVENT_WAIT) —
    ///   [`wait_events`](Shell::wait_events) is
    ///   `MsgWaitForMultipleObjectsEx`, which genuinely blocks.
    /// * [`WINDOW_POSITION`](ShellCaps::WINDOW_POSITION) — one signed virtual
    ///   screen, `SetWindowPos` moves a window in it, and monitor bounds tile.
    ///   What that buys today is borderless on a *named* monitor, which the
    ///   Wayland backend can only hint at.
    /// * [`SERVER_DECORATIONS`](ShellCaps::SERVER_DECORATIONS) — a windowed
    ///   window is `WS_OVERLAPPEDWINDOW`, so the system draws the caption and
    ///   the borders and the UI layer must not.
    /// * [`FRACTIONAL_SCALE`](ShellCaps::FRACTIONAL_SCALE) — 125% is 120 DPI is
    ///   1.25, which is what the display settings offer and what
    ///   `GetDpiForWindow` reports.
    /// * [`ASPECT_HINT_HONORED`](ShellCaps::ASPECT_HINT_HONORED) — `WM_SIZING`,
    ///   named by the windowing rules as this platform's form of it,
    ///   and implemented in [`geometry`].
    /// * [`POINTER_CONFINE`](ShellCaps::POINTER_CONFINE) and
    ///   [`POINTER_LOCK`](ShellCaps::POINTER_LOCK) — `ClipCursor` over the
    ///   client rectangle, plus a hidden cursor and a recentre for the second.
    ///   Re-established when the window moves, resizes or regains focus, and
    ///   released the instant it loses it.
    /// * [`POINTER_WARP`](ShellCaps::POINTER_WARP) — `SetCursorPos`, which
    ///   Windows has and Wayland refuses to.
    /// * [`RAW_POINTER_MOTION`](ShellCaps::RAW_POINTER_MOTION) — `WM_INPUT`, and
    ///   the **only bit here that is genuinely latched**: it is set if and only
    ///   if `RegisterRawInputDevices` succeeded at [`open`](Self::open). An
    ///   absolute-reporting device (remote desktop, a tablet) is differenced
    ///   rather than misread, so the bit means the same thing on `mstsc` as it
    ///   does on a desk.
    /// * [`CLIPBOARD`](ShellCaps::CLIPBOARD) — `OpenClipboard` in both
    ///   directions, with `CF_UNICODETEXT` for text and a
    ///   `RegisterClipboardFormatW` format named after the mime for everything
    ///   else, so an engine-to-engine copy is lossless while Notepad still gets
    ///   the text. A constant rather than a latch: the calls are `user32`'s and
    ///   are present or the process did not start. See
    ///   [`clipboard`].
    /// * [`DRAG_DROP`](ShellCaps::DRAG_DROP) — `DragAcceptFiles` plus
    ///   `WM_DROPFILES`, honouring
    ///   [`WindowDesc::accept_drops`](crate::WindowDesc::accept_drops). The bit
    ///   is what [`DroppedFile`](ShellEvent::DroppedFile) documents it to be —
    ///   *files, in* — and no more: there is no drop cursor and no hover
    ///   feedback while a drag is in the air, because that is `IDropTarget` and
    ///   `IDropTarget` is COM. [`dnd`](super::super::dnd) gives the argument, and it is
    ///   a gap in *feedback* rather than in the capability the seam names.
    /// * [`TEXT_COMPOSE`](ShellCaps::TEXT_COMPOSE) — the system composes:
    ///   `TranslateMessage` turns a dead key and the next key into one
    ///   `WM_CHAR`, which arrives as [`TextCommit`](ShellEvent::TextCommit),
    ///   surrogate pairs joined. `win32_e2e`'s dead-key test proves the
    ///   composition on a real desktop.
    /// * [`TEXT_IME`](ShellCaps::TEXT_IME) — `imm32`. An IME's committed
    ///   string is read from `WM_IME_COMPOSITION` (`GCS_RESULTSTR`) and
    ///   delivered as one commit, however many characters it holds; the
    ///   composition in progress is read from the same message and reported as
    ///   [`TextPreedit`](ShellEvent::TextPreedit), and
    ///   [`set_text_input_area`](Shell::set_text_input_area) places the input
    ///   method's composition window and candidate list at the caret. The
    ///   input method's own composition window is kept down, since the field
    ///   draws the pre-edit. `win32_e2e`'s
    ///   `an_input_method_composition_is_a_pre_edit_and_its_result_a_commit`
    ///   proves the pre-edit, the commit, the placement and the absent window
    ///   against the Microsoft Japanese IME, weekly on CI's desktop.
    /// * [`TOUCH`](ShellCaps::TOUCH) — `WM_POINTERDOWN`/`UPDATE`/`UP` for
    ///   `PT_TOUCH` pointers, with a capture change or a cancelled release as
    ///   [`Cancelled`](crcbl_core::input::TouchPhase::Cancelled). The primary
    ///   contact reaches `DefWindowProc`, which synthesizes the mouse messages
    ///   the seam obliges a touch backend to deliver; a secondary one does not,
    ///   because given two fingers the default handler turns a pinch into a
    ///   synthesized Ctrl press. A constant, like the rest: a touchscreen
    ///   plugged in mid-session delivers pointer messages to a window that
    ///   never asked for them, so there is nothing to latch on.
    /// * [`PANEL`](ShellCaps::PANEL) — a frameless tool window placed by its
    ///   anchors; see [`panel`](super::super::panel).
    /// * [`PANEL_RESERVE`](ShellCaps::PANEL_RESERVE) — a reserving panel is an
    ///   appbar, which is how the taskbar reserves its edge too.
    /// * [`POPUP`](ShellCaps::POPUP) — an owned `WS_POPUP` placed against its
    ///   parent and kept on its monitor; see [`popup`](super::super::popup).
    /// * [`POPUP_REPOSITION`](ShellCaps::POPUP_REPOSITION) — the same placement
    ///   worked out again, and the window moved with `SetWindowPos`.
    /// * [`CURSOR_SHAPE`](ShellCaps::CURSOR_SHAPE) — the stock `user32`
    ///   cursors, answered from `WM_SETCURSOR`; see
    ///   [`set_cursor`](Shell::set_cursor).
    /// * [`TRANSPARENT`](ShellCaps::TRANSPARENT) — the window system's half: a
    ///   transparent window of any role is created with
    ///   `WS_EX_NOREDIRECTIONBITMAP`, a frameless one is given square corners
    ///   and no border, and its [`SurfaceTarget::Win32`] says `transparent`.
    ///   The frame's half is the GPU backend's, and only D3D12 has it: it
    ///   presents through a DirectComposition visual with premultiplied alpha.
    ///   Vulkan refuses such a surface by name in `create_surface`, which is
    ///   how a caller on that backend finds out; the shell cannot know which
    ///   backend will draw. A pixel of alpha zero is still hit by the pointer
    ///   (this is not a layered window); click-through to another program is
    ///   [`INPUT_REGION`](ShellCaps::INPUT_REGION)'s.
    /// * [`INPUT_REGION`](ShellCaps::INPUT_REGION) — a window region, which
    ///   Windows hit-tests before any window procedure is asked, so the pointer
    ///   outside it reaches the window beneath in any process.
    ///   `WM_NCHITTEST`'s `HTTRANSPARENT`, which
    ///   [`PopupInput::Passthrough`](crate::PopupInput::Passthrough) answers,
    ///   only reaches windows of the same thread. The region also clips what
    ///   the window draws, and keeps the frame of a captioned window; see
    ///   [`set_input_region`](Shell::set_input_region).
    /// * [`IDLE_INHIBIT`](ShellCaps::IDLE_INHIBIT) —
    ///   `SetThreadExecutionState` on the loop thread, held while any window
    ///   asks; see [`set_idle_inhibit`](Shell::set_idle_inhibit).
    /// * [`OPEN_URL`](ShellCaps::OPEN_URL) — `ShellExecuteW`, which starts
    ///   whatever is registered for `http` and `https`; see
    ///   [`open_url`](Shell::open_url).
    /// * [`ACCESSIBILITY`](ShellCaps::ACCESSIBILITY), only when built with the
    ///   `accesskit` feature — each window has a UI Automation adapter that
    ///   answers `WM_GETOBJECT` with the tree `update_accessibility` sent, and
    ///   turns a reader's requests into `AccessibilityAction`s. There is no
    ///   deactivation to report; see the `access` module. (Plain names, not
    ///   links: none of the three exists without the feature.)
    ///
    /// [`HW_UPSCALE`](ShellCaps::HW_UPSCALE) is clear for a reason rather than
    /// for want of work — a plain `HWND` presents at its own size, and the
    /// renderer does the upscale blit.
    /// [`PANEL_EXCLUSIVE_KEYBOARD`](ShellCaps::PANEL_EXCLUSIVE_KEYBOARD) is
    /// clear by decision: an exclusive panel takes the foreground when shown,
    /// and taking it back whenever the user clicks away would fight both the
    /// user and the system's foreground lock.
    fn caps(&self) -> ShellCaps {
        self.caps
    }

    /// Creates a window. **The window has no size yet.**
    ///
    /// # Windows knows the size, and this still returns without one
    ///
    /// `CreateWindowExW` takes a size and `GetClientRect` answers immediately,
    /// so — as on X11 and unlike Wayland — the size is known before this
    /// function returns. It is not *reported* before this function returns,
    /// because [`WindowState::size`] is defined as `None` until a
    /// [`Resized`](ShellEvent::Resized) has been delivered and delivering
    /// events is [`pump`](Shell::pump)'s job. The create-then-wait loop is real
    /// here as well; it just completes on the **first pump**.
    ///
    /// # `app_id` is the window's AppUserModelID
    ///
    /// Win32 has no `WM_CLASS`. The equivalent is the *Application User Model
    /// ID*, which decides taskbar grouping and which shortcut a window is
    /// matched to. [`WindowDesc::app_id`](crate::WindowDesc::app_id) is set as
    /// this window's own, never the process's — see
    /// [`app_id`](super::super::app_id) — and one Windows would not accept (longer
    /// than it allows, or with a space) is left off with a warning.
    ///
    /// # Errors
    ///
    /// [`ShellError::NoSuchMonitor`] for a borderless request naming a monitor
    /// that is gone, [`ShellError::InvalidDescriptor`] for a title or app id
    /// containing a NUL byte or a size that rounds to nothing, and
    /// [`ShellError::WindowCreation`] carrying the `GetLastError` code if the
    /// system refused.
    fn create_window(&mut self, desc: &WindowDesc<'_>) -> Result<WindowId, ShellError> {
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
        // Validated here as well as in `create_native_window`, because the app
        // id never reaches a system call and would otherwise be accepted with
        // a NUL in it on this backend and rejected on the other two.
        if ffi::wide(desc.app_id).is_none() {
            return Err(ShellError::InvalidDescriptor(
                "app_id contains a NUL byte".to_string(),
            ));
        }
        let target = match desc.mode {
            DisplayMode::Borderless {
                monitor: Some(monitor),
            } => self.monitor(monitor).cloned(),
            _ => self
                .monitors
                .iter()
                .find(|monitor| monitor.is_primary)
                .or_else(|| self.monitors.first())
                .cloned(),
        };
        let mut panel = match desc.role {
            crate::WindowRole::Panel(panel) => Some(Panel::new(&panel, desc.size)),
            _ => None,
        };
        let popup = match desc.role {
            crate::WindowRole::Popup(popup) => Some(popup),
            _ => None,
        };
        let created = match (&mut panel, &popup) {
            (Some(panel), _) => self.create_panel(desc, panel)?,
            (None, Some(popup)) => self.create_popup(desc, popup)?,
            (None, None) => self.create_native_window(desc, target.as_ref())?,
        };
        let Some(hwnd) = NonNull::new(created.hwnd) else {
            return Err(ShellError::WindowCreation(
                "CreateWindowExW returned null".to_string(),
            ));
        };
        let scale_factor = geometry::scale_from_dpi(created.dpi);
        let effective_mode = match desc.mode {
            // Neither a panel nor a popup has a full-screen state: see
            // `set_mode`.
            _ if panel.is_some() || popup.is_some() => DisplayMode::Windowed,
            DisplayMode::Windowed => DisplayMode::Windowed,
            DisplayMode::Borderless { .. } => DisplayMode::Borderless {
                monitor: self.monitor_of(created.hwnd),
            },
        };
        // Furniture has no caption and no taskbar button to show an icon in,
        // and a popup may be made and unmade every frame.
        let icons = match (&panel, &popup, &self.icon_source) {
            (None, None, Some(source)) => Some(icon::Icons::new(
                hwnd.as_ptr(),
                Rc::clone(source),
                created.dpi,
            )),
            _ => None,
        };
        let window = WinWindow {
            hwnd,
            key: proc::key(created.hwnd),
            title: desc.title.to_string(),
            requested_size: desc.size,
            requested_mode: desc.mode,
            requested_constraints: desc.constraints,
            resizable: desc.resizable,
            dpi: created.dpi,
            scale_factor,
            configuration: None,
            // Known now, delivered on the first pump; see the doc comment.
            pending: Some(WindowConfiguration {
                size: created.size,
                scale_factor,
                mode: effective_mode,
            }),
            last_size: Some(created.size),
            effective_mode,
            saved: None,
            cursor: None,
            pointer_mode: PointerMode::Free,
            focused: false,
            visible: Self::is_showing(created.hwnd),
            close_pending: false,
            accept_drops: desc.accept_drops,
            transparent: desc.transparent,
            panel,
            panel_namespace: match desc.role {
                crate::WindowRole::Panel(panel) => panel.namespace.to_string(),
                _ => String::new(),
            },
            popup,
            input_region: None,
            app_id: super::super::app_id::set(hwnd.as_ptr(), desc.app_id),
            icons,
        };
        if desc.transparent {
            Self::apply_transparent_chrome(hwnd.as_ptr());
        }
        let window = self.windows.insert(window).cast();
        // Here rather than in the window procedure: the adapter must exist, and
        // UI Automation be initialised, before the first `WM_GETOBJECT` is
        // answered, and must not be created while one is. The waker is what
        // gets a reader's request delivered while this thread is asleep. A
        // window shown as it was created took the focus before its adapter
        // existed, so the adapter starts from where the focus is now.
        #[cfg(feature = "accesskit")]
        {
            let waker = self.waker();
            // SAFETY: takes no arguments and only reads which window of this
            // thread has the keyboard focus. The foreground too, by the rule
            // `proc::shared::focus_change` states: thread focus alone is not
            // the keyboard.
            let focused = unsafe { ffi::GetFocus() } == hwnd.as_ptr()
                && proc::foreground() == proc::key(hwnd.as_ptr());
            self.shared.access().open(hwnd.as_ptr(), focused, waker);
        }
        let state = self.window(window)?;
        self.refresh_limits(state);
        if desc.visible
            && let Some(keyboard) = Self::furniture_keyboard(panel.as_ref(), popup.map(|p| p.input))
        {
            self.show_panel_window(window, keyboard)?;
        }
        Ok(window)
    }

    fn destroy_window(&mut self, window: WindowId) -> Result<(), ShellError> {
        // Its popups first, each with its own `WindowDestroyed`, as every
        // backend destroys a popup with its parent. The system would take
        // owned windows down with their owner anyway, but report nothing.
        let popups: Vec<WindowId> = self
            .windows_iter()
            .filter(|(_, state)| state.popup.is_some_and(|popup| popup.parent == window))
            .map(|(id, _)| id)
            .collect();
        for popup in popups {
            self.destroy_window(popup)?;
        }
        let removed = self
            .windows
            .remove(window.cast())
            .ok_or_else(|| ShellError::invalid_window(window))?;
        self.forget_window(window, removed.key);
        if removed.panel.is_some_and(|panel| panel.appbar) {
            self.remove_appbar(removed.raw());
        }
        if removed.app_id {
            super::super::app_id::clear(removed.raw());
        }
        // The pool entry is gone **before** the system call, deliberately:
        // `DestroyWindow` dispatches `WM_DESTROY` into the window procedure
        // synchronously, and the `RawEvent::Destroyed` that produces must not
        // find a live window and report a second `WindowDestroyed` for it.
        //
        // SAFETY: destroying this shell's own window, from the thread that
        // created it — which is this one, because a `Shell` is not `Send`.
        unsafe { ffi::DestroyWindow(removed.raw()) };
        // Only now, with the window gone, are its icons free to destroy.
        drop(removed);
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

    /// Sets the title bar text.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale, or
    /// [`ShellError::InvalidDescriptor`] if the title contains a NUL byte —
    /// which would silently truncate it, since every `*W` entry point takes a
    /// NUL-terminated string.
    fn set_title(&mut self, window: WindowId, title: &str) -> Result<(), ShellError> {
        let hwnd = self.window(window)?.raw();
        let wide = ffi::wide(title).ok_or_else(|| {
            ShellError::InvalidDescriptor("title contains a NUL byte".to_string())
        })?;
        // SAFETY: `wide` is NUL-terminated UTF-16 that outlives the call, which
        // copies it. This dispatches `WM_SETTEXT` into the window procedure
        // synchronously; nothing is borrowed here.
        unsafe { ffi::SetWindowTextW(hwnd, wide.as_ptr()) };
        self.window_mut(window)?.title = title.to_string();
        Ok(())
    }

    /// Shows or hides the window — **really**, as on X11 and unlike Wayland.
    ///
    /// `ShowWindow` is reversible with no state lost, so this is one of the
    /// places the two desktop backends can do something the Wayland one
    /// documents that it cannot: there, a surface is mapped exactly while it
    /// has a buffer, and buffers belong to the renderer.
    ///
    /// [`WindowState::visible`] is read back from the system rather than set
    /// from the request, so a `SW_SHOWNORMAL` that was overruled — by a policy,
    /// or by the window being minimized — reports what happened.
    fn set_visible(&mut self, window: WindowId, visible: bool) -> Result<(), ShellError> {
        let state = self.window(window)?;
        let hwnd = state.raw();
        if visible
            && let Some(keyboard) =
                Self::furniture_keyboard(state.panel.as_ref(), state.popup.map(|popup| popup.input))
        {
            return self.show_panel_window(window, keyboard);
        }
        let command = if visible {
            // `SW_SHOWNORMAL` rather than `SW_SHOW`: it also restores a window
            // that the user minimized, which is what "make it visible" means.
            value::SW_SHOW_NORMAL
        } else {
            value::SW_HIDE
        };
        // SAFETY: this shell's own window; dispatches `WM_SHOWWINDOW` and
        // possibly `WM_SIZE` into the window procedure synchronously.
        unsafe { ffi::ShowWindow(hwnd, command) };
        let showing = Self::is_showing(hwnd);
        self.window_mut(window)?.visible = showing;
        Ok(())
    }

    /// Asks for windowed or borderless.
    ///
    /// A request in the seam's sense, and on this platform one that is always
    /// granted: there is no window manager to refuse it, because borderless is
    /// this process changing its own window's style. What can still disagree
    /// with the request is the **monitor** — `Borderless { monitor: None }`
    /// means "wherever the window already is", and the answer names it — which
    /// is why [`mode_request_honoured`](WindowState::mode_request_honoured)
    /// compares with [`DisplayMode::satisfied_by`] rather than with `==`.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle,
    /// [`ShellError::NoSuchMonitor`] if the named monitor is gone, or
    /// [`ShellError::Backend`] if there is no monitor at all to be borderless
    /// on.
    fn set_mode(&mut self, window: WindowId, mode: DisplayMode) -> Result<(), ShellError> {
        if let DisplayMode::Borderless {
            monitor: Some(monitor),
        } = mode
            && self.monitor(monitor).is_none()
        {
            return Err(ShellError::NoSuchMonitor(monitor.0));
        }
        let state = self.window_mut(window)?;
        state.requested_mode = mode;
        // Neither a panel nor a popup has a full-screen state, so the request
        // stays one: its effective mode is always windowed, as on Wayland.
        if state.panel.is_some() || state.popup.is_some() {
            return Ok(());
        }
        self.apply_mode(window, mode)?;

        // The `WM_SIZE` the style change produced is already in the raw queue,
        // and `translate` will discard it as a restatement — so the
        // configuration is published from here instead, which also covers the
        // case where the two modes happen to have the same client size.
        let config = Self::configuration_of(self.window(window)?);
        let state = self.window_mut(window)?;
        state.pending = Some(config);
        state.last_size = Some(config.size);
        // The frame came or went, and the window region keeps it.
        if let Some(region) = state.input_region.as_deref() {
            Self::apply_input_region(state.raw(), Some(region))?;
        }
        Ok(())
    }

    /// Asks for resize limits and an aspect lock.
    ///
    /// Applied through the window procedure, which answers `WM_GETMINMAXINFO`
    /// and `WM_SIZING` from numbers this call precomputes — see [`geometry`].
    /// Unlike X11's `WM_NORMAL_HINTS`, there is nobody who might not read them:
    /// the enforcement is in this process.
    ///
    /// Nothing is resized here. A constraint bounds what the *user* may drag
    /// to; a window that is already outside it stays there until it is next
    /// resized, which is what every Windows application does and what
    /// [`SizeConstraints`] documents as "hints, whose only observable effect is
    /// whatever size the window system reports next".
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    fn set_constraints(
        &mut self,
        window: WindowId,
        constraints: SizeConstraints,
    ) -> Result<(), ShellError> {
        self.window_mut(window)?.requested_constraints = constraints;
        let state = self.window(window)?;
        self.refresh_limits(state);
        Ok(())
    }

    fn reposition_popup(
        &mut self,
        popup: WindowId,
        anchor: crate::LogicalRect,
        size: crate::LogicalSize,
    ) -> Result<(), ShellError> {
        self.move_popup(popup, anchor, size)
    }

    fn set_panel(
        &mut self,
        window: WindowId,
        size: crate::LogicalSize,
        panel: &crate::PanelDesc<'_>,
    ) -> Result<(), ShellError> {
        self.reconfigure_panel(window, size, panel)
    }

    fn monitors(&self) -> &[MonitorInfo] {
        &self.monitors
    }

    /// Runs the message queue and delivers what it produced.
    ///
    /// The order is the same as the two Linux backends': the system first, so
    /// that everything the window procedure recorded during this drain is
    /// visible; then the translation into shell state; then the configurations,
    /// so a resize and its scale change land together; then delivery.
    ///
    /// **This does not return during a user drag-resize.** That is a Win32
    /// fact, not a bug in this loop; the [module docs](super::super) state what it
    /// costs and why the alternative is a decision above this crate.
    fn pump(&mut self, sink: &mut dyn FnMut(ShellEvent)) {
        self.keep_alive();
        let windows = &self.windows;
        self.queue.extend(
            self.frames
                .take_due(|window| windows.contains(window.cast())),
        );
        // Drain by count, not `while let`: a sink that creates a window must
        // not be able to spin this loop, and whatever it queued belongs to the
        // next frame — which is what the message queue would have done anyway.
        for _ in 0..self.queue.len() {
            let Some(event) = self.queue.pop_front() else {
                break;
            };
            sink(event);
        }
    }

    /// Runs the message queue and keeps what it produced.
    ///
    /// The `PeekMessageW` inside [`drain_messages`](Self::drain_messages) is
    /// what the system times: a thread that makes one at least every five
    /// seconds is not hung, whatever it does in between.
    fn keep_alive(&mut self) {
        self.drain_messages();
        self.translate();
        #[cfg(feature = "accesskit")]
        self.translate_actions();
        self.publish_configurations();
    }

    /// Blocks until a message arrives or `timeout` elapses.
    ///
    /// The hazard is a wait that sleeps out its whole timeout with work already
    /// queued — an editor that called [`pump`](Shell::pump), was handed
    /// something that queued another message, and then went to sleep. What
    /// closes it is that [`wait`](Self::wait) **drains the queue before it
    /// sleeps**, so there is never work waiting when the sleep starts. See
    /// there for why that is the drain rather than `MWMO_INPUTAVAILABLE`, and
    /// for the CI run that decided it.
    ///
    /// A frame that is due is work of the same kind with no message behind
    /// it, so the wait returns at once while one is.
    fn wait_events(&mut self, timeout: Option<Duration>) {
        if self.frames.is_pending() {
            return;
        }
        // A wait that cannot wait turns an editor idling at zero frames per
        // second into one spinning a core, and says nothing while it does it.
        // Nothing can be done about it here — the caller has no alternative to
        // offer — so it is reported and the loop continues.
        match self.wait(timeout) {
            Wake::TimedOut | Wake::Woken | Wake::Message | Wake::Recorded => {}
            Wake::Failed { error } => {
                crcbl_core::log::warn!(
                    "MsgWaitForMultipleObjectsEx failed with error {error}; not sleeping"
                );
            }
            Wake::Unexpected { outcome } => {
                crcbl_core::log::warn!(
                    "MsgWaitForMultipleObjectsEx returned {outcome}, which is not one of its documented answers"
                );
            }
        }
    }

    /// An auto-reset event in the wait's handle set — see `win32::wake`.
    /// `None` only if the system refused an event, which is logged.
    fn waker(&mut self) -> Option<crate::ShellWaker> {
        crate::waker::lazy_waker(&mut self.wake, "Win32", super::super::wake::WakeEvent::new)
    }

    fn align_event_clock(&mut self, elapsed: Duration) {
        self.time.align_at(
            ffi::tick_nanos(),
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX),
        );
    }

    /// The handles `crcbl-vk` needs for `vkCreateWin32SurfaceKHR`.
    ///
    /// Available the instant the window exists — Win32 creates a real, sized
    /// window synchronously — so a HAL surface can be created immediately and
    /// only the swapchain waits for the first
    /// [`Resized`](ShellEvent::Resized).
    ///
    /// The `HINSTANCE` is the module that registered the window class, which is
    /// what the WSI extension wants: it identifies the class the `HWND` belongs
    /// to, not the thread.
    ///
    /// Lifetime: the window lives as long as the [`WindowId`], so a HAL surface
    /// built from these must be destroyed before
    /// [`destroy_window`](Shell::destroy_window) and before the shell is
    /// dropped.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    fn surface_target(&self, window: WindowId) -> Result<SurfaceTarget, ShellError> {
        let state = self.window(window)?;
        Ok(SurfaceTarget::Win32 {
            hinstance: self.instance,
            hwnd: state.hwnd,
            transparent: state.transparent,
        })
    }

    /// Frees, confines or locks the pointer.
    ///
    /// # Both captured modes are one `ClipCursor`
    ///
    /// [`Confined`](PointerMode::Confined) and [`Locked`](PointerMode::Locked)
    /// bound the pointer identically — the client rectangle, in screen
    /// coordinates — and differ in what is *reported*:
    ///
    /// * Confined keeps the cursor drawn and
    ///   [`abs`](ShellEvent::PointerMotion) flowing. The clip is the whole
    ///   implementation.
    /// * Locked additionally hides the cursor, suppresses `abs` — which
    ///   [`ShellEvent::PointerMotion`] documents as the invariant of the mode —
    ///   and recentres the pointer when it drifts, so leaving the mode does not
    ///   leave the cursor in a corner. The camera reads `WM_INPUT` instead, which
    ///   is unaffected by either the clip or the recentre.
    ///
    /// Unlike X11 there is no grab to be refused: `ClipCursor` is not a request
    /// to another client, so this cannot fail for a reason outside this
    /// process. It *can* stop being in effect, and does — see [`input`] and the
    /// window procedure, which release the clip the instant the window loses
    /// focus and re-establish it when focus returns, when the window moves and
    /// when it is resized.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle, or
    /// [`ShellError::Unsupported`] naming the mode — which is what a caller
    /// that checked [`PointerMode::required_cap`] against
    /// [`caps`](Shell::caps) never sees.
    fn set_pointer_mode(&mut self, window: WindowId, mode: PointerMode) -> Result<(), ShellError> {
        self.window(window)?;
        if !self.caps.contains(mode.required_cap()) {
            return Err(Self::unsupported(mode.as_str()));
        }
        // The clip is per shell rather than per window — there is one cursor —
        // so a second window taking it releases the first's, exactly as the X11
        // backend's grab does.
        let previous: Vec<WindowId> = self
            .windows_iter()
            .filter(|(handle, state)| *handle != window && state.pointer_mode.is_captured())
            .map(|(handle, _)| handle)
            .collect();
        for held in previous {
            if let Ok(state) = self.window_mut(held) {
                state.pointer_mode = PointerMode::Free;
            }
        }
        self.window_mut(window)?.pointer_mode = mode;
        self.refresh_clip();
        self.refresh_cursor_visibility();
        if mode == PointerMode::Locked
            && let Some(size) = self.window(window)?.configuration.map(|config| config.size)
        {
            // Start from the middle, so the first recentre is not immediate.
            //
            // Logged rather than propagated: the lock itself is established by
            // this point — the clip is applied and the cursor hidden — and the
            // centring is a convenience. Refusing the whole mode change because
            // the pointer could not be moved would report a lock that is in
            // fact in force.
            if let Err(why) = self.warp_to_client(
                window,
                i32::try_from(size.width / 2).unwrap_or(0),
                i32::try_from(size.height / 2).unwrap_or(0),
            ) {
                crcbl_core::log::warn!("the pointer lock could not start from the middle: {why}");
            }
        }
        Ok(())
    }

    /// Sets the cursor shape, or hides the cursor with `None`.
    ///
    /// # Two mechanisms, because Windows has two questions
    ///
    /// A *shape* is answered from `WM_SETCURSOR`, and only from there: the
    /// system asks on every pointer movement and applies the window class's
    /// cursor if nothing answers, so a `SetCursor` called from here would be
    /// overwritten before the next frame. The loaded `HCURSOR` is therefore
    /// recorded for the window procedure — see [`proc`] — and takes effect on
    /// the next movement, which is the first moment anything could have been
    /// drawn anyway.
    ///
    /// *Hiding* is `ShowCursor`, whose per-thread reference count is the classic
    /// bug in this API and is kept balanced by
    /// [`pointer::Visibility`](super::super::pointer::Visibility) rather than by
    /// counting calls by hand. It applies while the **focused** window wants it
    /// hidden; [`input`] states that rule and its one visible
    /// consequence.
    ///
    /// Unlike the X11 backend, a named shape really is applied here: Windows
    /// ships the stock cursor set in `user32`, so there is no theme to load and
    /// no dependency to take on. Three of the seam's shapes have no exact stock
    /// equivalent and are approximated;
    /// [`pointer::cursor_id`](super::super::pointer::cursor_id) names which and to what.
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
        if let Some(icon) = cursor {
            self.apply_cursor_shape(window, icon)?;
        }
        self.refresh_cursor_visibility();
        Ok(())
    }

    /// Moves the pointer to a position in the window.
    ///
    /// `ClientToScreen` then `SetCursorPos`, which is the capability
    /// [`POINTER_WARP`](ShellCaps::POINTER_WARP) names and which Wayland
    /// deliberately does not have. The warning on the trait method applies here
    /// as it does on X11 and is worth repeating: a camera must not be built on
    /// this. A warp produces a `WM_MOUSEMOVE` indistinguishable from the user's
    /// own, so a warp-based camera fights every real movement — which is why
    /// [`PointerMode::Locked`] plus `WM_INPUT` exists.
    ///
    /// The position is **clamped by the system** to the current clip rectangle
    /// and to the virtual screen, so a warp outside a confined window lands on
    /// its edge rather than being refused.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    fn warp_pointer(
        &mut self,
        window: WindowId,
        position: PhysicalPoint,
    ) -> Result<(), ShellError> {
        self.window(window)?;
        self.warp_to_client(window, position.x as i32, position.y as i32)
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
            CloseReply::Keep => Ok(()),
            CloseReply::Close => self.destroy_window(window),
        }
    }

    /// Publishes content, or empties the clipboard with an empty slice.
    ///
    /// Every offer is written under its own format — `CF_UNICODETEXT` for text
    /// and a registered format named after the mime for everything else — so a
    /// `[text, ron]` pair reaches Notepad *and* round-trips through another
    /// Crucible losslessly. The reader picks; see [`clipboard`]. A
    /// `text/uri-list` offer is published a second time as the `CF_HDROP` file
    /// list Explorer pastes, from the URIs in it that name Windows files.
    ///
    /// # "Release" means "empty", because that is what Win32 has
    ///
    /// The seam says an empty slice "releases the clipboard, where the platform
    /// can express that". X11 and Wayland can: both have an *owner*, and giving
    /// it up leaves whatever the previous owner published in place. Windows has
    /// no owner to give up — the clipboard is content, and the only thing a
    /// process can do to content it put there is discard it. So an empty slice
    /// is `EmptyClipboard`, and afterwards the clipboard holds nothing rather
    /// than holding what it held before this shell wrote to it.
    ///
    /// # Win32 never returns `NeedsUserInteraction`, and that is complete
    ///
    /// [Obligation 6](Shell) says a backend on a platform with no
    /// user-interaction rule never returns
    /// [`ShellError::NeedsUserInteraction`]. Windows has no such rule: any
    /// window of any process may open the clipboard at any time, with no serial,
    /// no timestamp and no focus involved. A background process can take the
    /// clipboard here, which Wayland forbids by design — a real difference in
    /// what the two platforms permit, not a gap in this backend. The same
    /// sentence the X11 backend writes, for the same reason.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle, or
    /// [`ShellError::Backend`] if the clipboard could not be opened within
    /// [`clipboard::OPEN_BUDGET`] — another process is holding it — or if the
    /// system refused every format.
    fn clipboard_offer(
        &mut self,
        window: WindowId,
        offers: &[ClipboardOffer<'_>],
    ) -> Result<(), ShellError> {
        let hwnd = self.window(window)?.raw();
        let board = Clipboard::open(hwnd).map_err(|refused| {
            ShellError::Backend(format!(
                "the clipboard could not be opened within {:?} ({refused:?}); another process is \
                 holding it",
                clipboard::OPEN_BUDGET
            ))
        })?;
        if let Opened::After { attempts } = board.opened() {
            crcbl_core::log::debug!(
                "the clipboard was held by another process for {attempts} attempts"
            );
        }
        // Required before a write, and the whole of a release. It also makes
        // this process the clipboard's owner, which is what lets the system
        // synthesize `CF_TEXT` from the `CF_UNICODETEXT` written below.
        if !board.empty() {
            return Err(ShellError::Backend(
                "EmptyClipboard was refused, so nothing could be published".to_string(),
            ));
        }
        if offers.is_empty() {
            return Ok(());
        }

        let mut published = 0usize;
        for offer in offers {
            let Some(format) = clipboard::format_id(offer.mime) else {
                continue;
            };
            let encoding = clipboard::encoding_for(offer.mime);
            if encoding == clipboard::Encoding::UnicodeText
                && core::str::from_utf8(offer.bytes).is_err()
            {
                // `ClipboardOffer` is explicit that it does not validate, and
                // `CF_UNICODETEXT` cannot carry a byte that is not a character.
                // Said out loud, because the replacement characters are
                // otherwise found by whoever pastes.
                crcbl_core::log::warn!(
                    "a text/plain clipboard offer is not valid UTF-8; the invalid bytes will \
                     paste as replacement characters"
                );
            }
            if board.put(format, &clipboard::payload_bytes(encoding, offer.bytes)) {
                published += 1;
            }
            // Explorer pastes files from `CF_HDROP` alone; see `clipboard`.
            if offer.mime == MimeType::UriList && board.put_file_list(offer.bytes) {
                published += 1;
            }
        }
        if published == 0 {
            // The clipboard has already been emptied, which is the honest state
            // to leave it in: this process claimed it and then published
            // nothing, rather than leaving somebody else's content under our
            // ownership.
            return Err(ShellError::Backend(
                "no offered format could be published to the clipboard".to_string(),
            ));
        }
        Ok(())
    }

    /// Asks for the clipboard's content in `mime`.
    ///
    /// # Which obligations this satisfies, and how
    ///
    /// * **Exactly one answer** ([obligation 4](Shell)): the read happens inside
    ///   this call and its [`ClipboardData`](ShellEvent::ClipboardData) is
    ///   queued before it returns, so it is delivered by the next
    ///   [`pump`](Shell::pump). There is no list of outstanding reads to lose
    ///   one from. The single exception is the one the X11 backend names too —
    ///   a window destroyed before that pump, where obligation 1 wins; see
    ///   [`drop_clipboard_answers`](Self::drop_clipboard_answers).
    /// * **Within a bounded time** (also 4): the only wait is
    ///   `OpenClipboard` being refused by a process that has it open, and that
    ///   is retried for [`clipboard::OPEN_BUDGET`]
    ///   and then answered [`Unavailable`](ClipboardContent::Unavailable). There
    ///   is no transfer to stall: `GetClipboardData` hands over memory rather
    ///   than starting a conversation with another process, so this backend has
    ///   no equivalent of X11's `INCR` deadline or Wayland's pipe timeout.
    /// * **Held rather than answered empty** ([obligation 5](Shell)): there is
    ///   nothing to hold. Any window may open the clipboard at any time —
    ///   **Win32 has neither Wayland's focus gate nor its serial requirement** —
    ///   so "hold until answerable" collapses to "answer", and the obligation is
    ///   discharged by answering. [`clipboard_readable`](Shell::clipboard_readable)
    ///   is therefore left at the trait's provided default, which that method's
    ///   own documentation names this platform as being right for.
    ///
    /// # The answer names the format that was asked for
    ///
    /// [`ClipboardData::mime`](ShellEvent::ClipboardData) is "the format that
    /// was delivered, spelled the way the *other* application spelled it". A
    /// Win32 clipboard format is a **number**, not a string: there is no peer
    /// spelling in existence to report, so the answer echoes the request. That
    /// is not a shortcut — it is what `ReceivedMime` documents for the case
    /// where there is nothing else to say.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle. An empty clipboard is
    /// an answer, not an error.
    fn clipboard_request(
        &mut self,
        window: WindowId,
        mime: MimeType,
    ) -> Result<ClipboardRequestId, ShellError> {
        let hwnd = self.window(window)?.raw();
        let request = ClipboardRequestId(self.next_request);
        self.next_request = self.next_request.wrapping_add(1);
        let content = self.read_clipboard(hwnd, mime);
        // Queued rather than returned, even though it is known now: a consumer
        // written against the asynchronous shape is one that also works on X11,
        // where the answer is several round trips away.
        self.queue_event(ShellEvent::ClipboardData {
            window,
            request,
            mime: ReceivedMime::from(mime),
            content,
        });
        Ok(request)
    }

    /// Places the input method's composition window at `area` and its
    /// candidate list beside it, now and at the start of every composition.
    ///
    /// Restated at `WM_IME_STARTCOMPOSITION` from the recorded area because an
    /// input method may reset a placement between compositions.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle.
    /// Hands the tree to the window's UI Automation adapter, which keeps it
    /// only once a reader has asked for the window — the
    /// [`AccessibilityActivated`](ShellEvent::AccessibilityActivated) — and
    /// raises what it changed for the reader.
    ///
    /// **Windows never says a reader stopped**, so
    /// [`AccessibilityDeactivated`](ShellEvent::AccessibilityDeactivated) is
    /// never raised here and trees keep being kept once a reader has asked.
    /// See [`access`](super::super::access).
    #[cfg(feature = "accesskit")]
    fn update_accessibility(
        &mut self,
        window: WindowId,
        update: crate::accesskit::TreeUpdate,
    ) -> Result<(), ShellError> {
        let key = self.window(window)?.key;
        self.shared.access().update(key, update);
        Ok(())
    }

    fn set_text_input_area(
        &mut self,
        window: WindowId,
        area: Option<PhysicalRect>,
    ) -> Result<(), ShellError> {
        let state = self.window(window)?;
        let hwnd = state.raw();
        let key = state.key;
        let area = area.map(geometry::rect_from);
        self.shared.set_input_area(key, area);
        input::place_ime(hwnd, area);
        Ok(())
    }

    /// A window region built from the rectangles and the window's frame, and
    /// built again on every resize and mode change, since it is in window
    /// coordinates and keeps the frame. A passthrough popup keeps answering `HTTRANSPARENT`
    /// everywhere and gets no region, which would only clip its drawing.
    fn set_input_region(
        &mut self,
        window: WindowId,
        region: Option<&[PhysicalRect]>,
    ) -> Result<(), ShellError> {
        let state = self.window_mut(window)?;
        if state
            .popup
            .is_some_and(|popup| popup.input == crate::PopupInput::Passthrough)
        {
            return Ok(());
        }
        Self::apply_input_region(state.raw(), region)?;
        state.input_region = region.map(<[PhysicalRect]>::to_vec);
        Ok(())
    }

    /// Answered at the next pump: nothing in a plain `HWND`'s messages paces
    /// presents, so [`ShellCaps::FRAME_CALLBACK`] is clear.
    fn request_frame(&mut self, window: WindowId) -> Result<(), ShellError> {
        self.window(window)?;
        self.frames.request(window);
        Ok(())
    }

    /// The window's default input context, given back for an ordinary field
    /// and taken away otherwise: a password or a PIN keeps the input method
    /// out, as a Windows password box does, so nothing typed into it reaches
    /// an input method's dictionary. A composition's start restates the caret
    /// area on whichever context it runs in, so nothing is placed here.
    fn set_text_input(
        &mut self,
        window: WindowId,
        field: Option<TextPurpose>,
    ) -> Result<(), ShellError> {
        let composes = field.is_some_and(|purpose| !purpose.is_sensitive());
        input::enable_ime(self.window(window)?.raw(), composes)
    }

    /// `ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED`, continuous, held on this
    /// thread while any window asks and released when the last one stops, is
    /// destroyed, or the shell is dropped. Whether the window is shown does
    /// not matter here. See [`awake`](super::super::awake) for why the thread's own
    /// state is the right one to hold.
    fn set_idle_inhibit(&mut self, window: WindowId, inhibit: bool) -> Result<(), ShellError> {
        self.window(window)?;
        self.idle.set(window, inhibit)
    }

    /// `ShellExecuteW` with the `open` verb and the window as its owner, in a
    /// COM apartment entered for the call. See [`browser`] for both.
    fn open_url(&mut self, window: WindowId, url: &WebUrl) -> Result<(), ShellError> {
        browser::open(self.window(window)?.raw(), url)
    }
}
