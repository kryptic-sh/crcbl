//! Event pump, blocking wait, and raw-event translation for [`AppKitShell`].

use core::time::Duration;

use crate::{
    DisplayMode,
    ShellEvent,
    WindowConfiguration,
    WindowId,
};
#[cfg(doc)]
use crate::{
    Shell,
    ShellCaps,
};

#[cfg(doc)]
use super::super::app::Shared;
use super::super::events::RawEvent;
use super::super::ffi::{
    self,
    Id,
    Pool as AutoreleasePool,
    Sel,
    value,
};
use super::super::monitors;
use super::super::window;
use super::{
    AppKitShell,
    release_window,
};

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

impl AppKitShell {
    /// Recomputes a window's configuration from AppKit and queues it if it
    /// changed.
    ///
    /// **The whole of the resize path**, and it reads rather than being told:
    /// AppKit's geometry is state, so the notification only says "look again".
    /// See [`events`](super::super::events) for why that is the one place this backend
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
    pub(super) fn translate(&mut self) {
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
    pub(super) fn publish_configurations(&mut self) {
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
    pub(super) unsafe fn drain_events(&mut self) {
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
    pub(super) fn wait(&mut self, timeout: Option<Duration>) -> Wake {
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
        if !unsafe { super::super::wake::is_wake(event) } {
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
