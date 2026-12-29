//! [`Shell`] trait implementation for [`AppKitShell`].

use core::ptr::{
    self,
    NonNull,
};
use core::time::Duration;

use crcbl_core::SurfaceTarget;

use crate::{
    ClipboardOffer,
    ClipboardRequestId,
    CloseReply,
    CursorIcon,
    DisplayMode,
    LogicalSize,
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
    WindowConfiguration,
    WindowDesc,
    WindowId,
    WindowState,
};

#[cfg(doc)]
use super::super::TimeBase;
use super::super::ffi::{
    self,
    Pool as AutoreleasePool,
};
use super::super::geometry;
use super::super::input;
use super::super::keys;
#[cfg(doc)]
use super::super::monitors;
use super::super::panel::Panel;
use super::super::pasteboard;
use super::super::window;
use super::pump::Wake;
use super::{
    AppKitShell,
    AppWindow,
    release_window,
};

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
    ///   rather than merely accelerated. `docs/backends.md` records the
    ///   gap.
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
    ///   input method; see [`view`](super::super::view).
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
    ///   layer's level; see [`panel`](super::super::panel).
    /// * [`POPUP`](ShellCaps::POPUP) — a child panel placed against its
    ///   parent and kept on its screen; see [`popup`](super::super::popup).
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
    ///   test. `docs/backends.md` records it.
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
    /// see the [module docs](super::super).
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
            Ok(super::super::wake::AppKitWake::default())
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
    /// recorded for the view — see [`view`](super::super::view) — *and* set now, so the
    /// change is visible in the frame it was asked for rather than in the frame
    /// after the player next moves the mouse.
    ///
    /// *Hiding* is `+[NSCursor hide]`, whose count is the same classic bug
    /// Win32's `ShowCursor` has and is kept balanced by
    /// [`pointer::Visibility`](super::super::pointer::Visibility) rather than by
    /// counting calls by hand. It applies while the **focused** window wants it
    /// hidden, which is what makes alt-tabbing out of a game give the desktop
    /// its pointer back.
    ///
    /// A named shape really is applied here, which
    /// [`CURSOR_SHAPE`](ShellCaps::CURSOR_SHAPE) reports: AppKit ships the
    /// cursors, so there is no theme to load and no dependency to take on. Four of the seam's shapes have no public equivalent and are
    /// approximated; [`pointer::cursor_selector`](super::super::pointer::cursor_selector)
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
    /// [`public.utf8-plain-text`](super::super::pasteboard::UTF8_PLAIN_TEXT) for text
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
    /// open follows the caret. See [`view`](super::super::view).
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
        unsafe { super::super::view::invalidate_caret(view) };
        Ok(())
    }

    /// Every input method allowed in the view for an ordinary field, and only
    /// the keyboard layouts otherwise — with no field, as every window starts,
    /// and for a password or a PIN, as Win32 keeps its input context off for
    /// both. Typing and dead keys commit either way; see [`view`](super::super::view)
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
        unsafe { super::super::view::allow_input_methods(view, composes) };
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
