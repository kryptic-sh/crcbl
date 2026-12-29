//! `Shell` trait implementation for `WaylandShell`.

use core::ffi::{
    c_int,
    c_void,
};
use core::ptr::{
    self,
    NonNull,
};
use core::time::Duration;
use std::ffi::CString;
use std::sync::Arc;

use crcbl_core::SurfaceTarget;

#[cfg(doc)]
use crate::HeadlessShell;
use crate::{
    ClipboardContent,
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
    WindowDesc,
    WindowId,
    WindowRole,
    WindowState,
};

use super::data::{
    self,
    Delivery,
    HeldRead,
    Resolution,
};
use super::protocol::fractional_scale::wp_fractional_scale_manager_v1;
use super::protocol::viewporter::wp_viewporter;
use super::protocol::wayland::{
    wl_compositor,
    wl_data_device,
    wl_data_device_manager,
    wl_data_source,
    wl_surface,
};
use super::protocol::xdg_decoration::{
    zxdg_decoration_manager_v1,
    zxdg_toplevel_decoration_v1,
};
use super::protocol::xdg_shell::xdg_toplevel;
use super::window::{
    apply_constraints,
    optional,
};
use super::{
    ObjectKind,
    PendingConfigure,
    WaylandShell,
    WlWindow,
    fd,
    ffi,
    present,
    text_input,
};

/// The longest [`wait_events`](Shell::wait_events) may sleep while a clipboard
/// transfer is in flight.
///
/// The descriptors are in the poll, so a peer that writes wakes the wait
/// immediately; this bounds only the case where nothing happens at all, so that
/// [`fd::TIMEOUT`] is reached instead of slept through.
pub(super) const TRANSFER_POLL: Duration = Duration::from_millis(50);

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

        let roles = self.create_role_objects(panel.as_ref(), &namespace, desc.size)?;
        // SAFETY: `roles` was just made, and nothing has been committed on it.
        let extras = unsafe { self.configure_surface_extras(&roles, desc, &title, &app_id) };

        let handle: WindowId = self
            .windows
            .insert(WlWindow {
                surface: roles.surface,
                xdg_surface: roles.xdg,
                toplevel: roles.toplevel,
                layer_surface: roles.layer_surface,
                popup: ptr::null_mut(),
                parent: None,
                placement: None,
                popup_input: None,
                panel: panel.as_ref().map(crate::role::KeptPanel::new),
                decoration: extras.decoration,
                fractional_scale: extras.fractional_scale,
                viewport: extras.viewport,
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
    /// [`HeadlessShell`] — and the pair closes when the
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

    /// `wl_surface.set_input_region`, committed at once; see [`region`](super::region). A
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
    /// [`cursor_shape`](super::cursor_shape) module says why that beats loading a theme here.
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

struct RoleObjects {
    surface: *mut ffi::WlProxy,
    xdg: *mut ffi::WlProxy,
    toplevel: *mut ffi::WlProxy,
    layer_surface: *mut ffi::WlProxy,
}

struct SurfaceExtras {
    decoration: *mut ffi::WlProxy,
    fractional_scale: *mut ffi::WlProxy,
    viewport: *mut ffi::WlProxy,
}

impl WaylandShell {
    /// Creates `wl_surface` and its role proxies (`xdg_surface`/`xdg_toplevel`
    /// or `zwlr_layer_surface_v1`), releasing `wl_surface` on error.
    fn create_role_objects(
        &mut self,
        panel: Option<&crate::PanelDesc<'_>>,
        namespace: &core::ffi::CStr,
        size: LogicalSize,
    ) -> Result<RoleObjects, ShellError> {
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
                .create_layer_surface(surface, panel, namespace, size)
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
        Ok(RoleObjects {
            surface,
            xdg,
            toplevel,
            layer_surface,
        })
    }

    /// Creates optional add-on objects, applies initial toplevel/decoration
    /// state, and performs the initial empty commit.
    ///
    /// # Safety
    ///
    /// The proxies in `roles` must be live, or null for a role the surface does
    /// not have; `roles.surface` must be live.
    unsafe fn configure_surface_extras(
        &mut self,
        roles: &RoleObjects,
        desc: &WindowDesc<'_>,
        title: &core::ffi::CStr,
        app_id: &core::ffi::CStr,
    ) -> SurfaceExtras {
        // Every add-on object has to exist before the initial commit:
        // `xdg-decoration` says so explicitly, and a `wp_viewport` or
        // `wp_fractional_scale_v1` created afterwards would miss the first
        // configure — which is the one a swapchain is built from.
        // SAFETY: every manager is either null (checked inside each helper) or
        // a live global, and the caller guarantees `roles.surface` and
        // `roles.toplevel`. A panel has no toplevel and so no decoration.
        let (decoration, fractional_scale, viewport) = unsafe {
            (
                if roles.toplevel.is_null() {
                    ptr::null_mut()
                } else {
                    optional(self.conn.decoration_manager, |manager| {
                        zxdg_decoration_manager_v1::get_toplevel_decoration(manager, roles.toplevel)
                    })
                },
                optional(self.conn.fractional_scale_manager, |manager| {
                    wp_fractional_scale_manager_v1::get_fractional_scale(manager, roles.surface)
                }),
                optional(self.conn.viewporter, |manager| {
                    wp_viewporter::get_viewport(manager, roles.surface)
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

        // SAFETY: every proxy in `roles` (and `decoration`, when non-null) is
        // live on this connection, and the strings outlive the marshalling call.
        unsafe {
            if !roles.toplevel.is_null() {
                xdg_toplevel::set_title(roles.toplevel, title);
                xdg_toplevel::set_app_id(roles.toplevel, app_id);
                apply_constraints(roles.toplevel, desc.constraints, desc.resizable, desc.size);
                if let Some(output) = fullscreen_output {
                    xdg_toplevel::set_fullscreen(roles.toplevel, output);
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
            wl_surface::commit(roles.surface);
        }
        self.conn.flush();

        SurfaceExtras {
            decoration,
            fractional_scale,
            viewport,
        }
    }
}
