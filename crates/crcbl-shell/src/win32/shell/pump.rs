//! Message pump, blocking wait, and raw-event translation for [`Win32Shell`].

use core::ptr;
use core::time::Duration;

use crate::{
    PhysicalPoint,
    ShellEvent,
    WindowConfiguration,
    WindowId,
};
#[cfg(doc)]
use crate::{
    Shell,
    ShellCaps,
};

use super::super::events::RawEvent;
use super::super::ffi::{
    self,
    Handle,
    Msg,
    value,
};
use super::super::geometry;
use super::super::keys::{
    Utf16,
    result_text,
};
use super::super::proc;
use super::Win32Shell;

/// Why [`Win32Shell::wait`] came back.
///
/// `MsgWaitForMultipleObjectsEx` has four answers and three of them return
/// *immediately*, so the duration of a wait does not say which one happened —
/// a failed call and a wait that found a message already queued look identical
/// from a clock, and both look like a wait that simply did not work. This names
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wake {
    /// The timeout elapsed with nothing to do: the wait slept, which is what
    /// [`ShellCaps::EVENT_WAIT`] promises is possible.
    TimedOut,
    /// A [`ShellWaker`](crate::ShellWaker) rang, from this thread or another.
    Woken,
    /// A message is available — either it arrived during the wait, or it was
    /// already queued when the wait started and `MWMO_INPUTAVAILABLE` reported
    /// it. Correct behaviour, and indistinguishable from a broken wait unless
    /// the queue is known to have been empty.
    Message,
    /// The drain before the wait dispatched a message the window procedure
    /// made an event of, so the wait returned without sleeping: that event is
    /// the work the caller is waiting for.
    Recorded,
    /// `WAIT_FAILED`. Returns at once and sleeps not at all.
    Failed {
        /// `GetLastError` immediately afterwards.
        error: u32,
    },
    /// Something outside the documented set. With a handle count of zero
    /// `WAIT_ABANDONED` and `WAIT_IO_COMPLETION` should both be unreachable,
    /// which is exactly why one arriving is worth naming rather than folding
    /// into another arm.
    Unexpected {
        /// The raw return value.
        outcome: u32,
    },
}

impl Win32Shell {
    /// Runs every message queued for this thread through the window procedure.
    ///
    /// `PeekMessageW` with a null window takes messages for **every** window on
    /// this thread, which is where all of this shell's windows deliver — the
    /// thread affinity the module docs describe, used rather than worked
    /// around. It returns zero when the queue is empty, so this terminates:
    /// `WM_PAINT` is the one message that would repeat forever if it were left
    /// unhandled, and `DefWindowProc` validates it.
    ///
    /// # `TranslateMessage` is not optional, and leaving it out was silent
    ///
    /// A `WM_KEYDOWN` names a key; the **character** it produces is a separate
    /// message that only exists because `TranslateMessage` ran, and it is where
    /// dead keys, AltGr and an input method's commit all arrive. This loop did
    /// not call it, so `WM_CHAR` was never generated for a real keystroke: the
    /// `Char` branch of the window procedure, the surrogate reassembly in
    /// [`keys`](super::super::keys) and every
    /// [`TextCommit`](ShellEvent::TextCommit) were unreachable from a keyboard,
    /// and typing into a Crucible window on Windows produced no text at all.
    ///
    /// **Nothing in the in-crate suite could see it.** Those tests send
    /// `WM_CHAR` with `SendMessageW` — the real procedure, the real
    /// reassembly — and a message sent directly does not pass through the queue
    /// this call is part of. It took a keystroke injected from another process
    /// to reach the gap, which is what `tests/win32_e2e.rs` is for.
    ///
    /// It is called on every message rather than on key messages only, which is
    /// what `winuser.h` documents: it inspects the message itself and does
    /// nothing for the ones it does not translate.
    /// [`wait_events`](Shell::wait_events), with the reason it came back.
    ///
    /// # Why the return value exists at all
    ///
    /// `Shell::wait_events` returns `()`, so the first version of this dropped
    /// `MsgWaitForMultipleObjectsEx`'s answer on the floor. Three of its four
    /// outcomes are *immediate* — a message was already queued, one arrived, or
    /// the call failed outright — and discarding the value makes them
    /// indistinguishable from each other and from a wait that slept properly.
    /// The first CI run on Windows produced exactly that: three 50 ms waits in
    /// 47 ms, with nothing to say which of the three had happened.
    ///
    /// [`Wake`] is what a test asserts on, because
    /// [`EVENT_WAIT`](ShellCaps::EVENT_WAIT) is a claim about a *mechanism* —
    /// "this sleeps" — and a wall clock cannot tell a wait that slept from a
    /// wait that failed on a loaded runner. Nothing in the backend branches on
    /// it; the trait method still ignores it, because a caller has nothing to do
    /// differently either way.
    ///
    /// # Decision: drain first, and no `MWMO_INPUTAVAILABLE`
    ///
    /// **That diagnosis then named the cause, and this is the fix it pointed
    /// at.** The second CI run reported `Wake::Message` after 14 ms with the
    /// queue holding `0x0040` in both halves of `GetQueueStatus` — which is
    /// `QS_SENDMESSAGE`, a message *sent* to a window of this thread rather than
    /// posted to its queue.
    ///
    /// `PeekMessageW` **dispatches** a sent message but does not retrieve it, so
    /// the `QS_SENDMESSAGE` bit is still set when the wait starts. Asking for
    /// `MWMO_INPUTAVAILABLE` is asking to be woken by exactly that bit, so the
    /// wait returned immediately, every time, forever — a shell that never
    /// sleeps and says nothing about it.
    ///
    /// So this drains the queue itself and then sleeps with **no flags**.
    /// Draining is what clears the state, because `PeekMessageW` returning
    /// `FALSE` is what marks the queue as seen; sleeping with no flags waits for
    /// something genuinely new, which `QS_ALLINPUT` still covers — sent messages
    /// included. `MWMO_INPUTAVAILABLE` exists for a caller that does *not* drain
    /// before sleeping, and draining ourselves is strictly better: it removes
    /// the reason for the flag and the spurious wake in one move.
    ///
    /// # What the third run said, and what the instrumentation answered
    ///
    /// **That change did what it was expected to do, and was not the whole
    /// answer.** The third CI run reported `0x80008` — `QS_POSTMESSAGE` in both
    /// halves of `GetQueueStatus` — on a queue drained microseconds earlier. So
    /// the failure was instrumented rather than guessed at a third time:
    /// `peek_pending` was added to print the `MSG` itself
    /// beside the `QS_` word, on the reasoning that a message id is a number
    /// that can be looked up.
    ///
    /// The fourth run printed the observation that ended it:
    ///
    /// ```text
    /// it took 1.3311ms, the queue holds 0x400040,
    /// and the message still in it is None
    /// ```
    ///
    /// **A `QS_` bit is set and `PeekMessageW` has nothing to return.** That is
    /// documented behaviour rather than a defect in this code: `0x40` is
    /// `QS_SENDMESSAGE`, a message *sent* to a window of this thread, and
    /// `PeekMessageW` dispatches such a message without ever retrieving it — so
    /// it cannot report it and cannot clear its bit, while a wait that includes
    /// `QS_SENDMESSAGE` in its mask wakes on that bit at once. MSDN's own caveat
    /// covers it: a `QS_` flag being set does not guarantee that a subsequent
    /// `PeekMessage` will return a message. The third run's `0x80008` was the
    /// same phenomenon showing a different bit.
    ///
    /// # The fix: `QS_ALLEVENTS`, which is `QS_ALLINPUT` minus that bit
    ///
    /// The wait now asks for [`QS_ALL_EVENTS`](value::QS_ALL_EVENTS), which is
    /// exactly `QS_ALLINPUT` without `QS_SENDMESSAGE` — the one bit that cannot
    /// be cleared and therefore must not be waited on. Sent messages are still
    /// dispatched, by the `PeekMessageW` in
    /// [`drain_messages`](Self::drain_messages) on the next pump; what changes
    /// is that one arriving *during* a sleep waits out the timeout instead of
    /// cutting it short. [`QS_ALL_EVENTS`](value::QS_ALL_EVENTS) states that
    /// trade in full, and `queue_status` keeps asking for `QS_ALLINPUT`,
    /// because a diagnosis wants every bit including the one the wait ignores.
    ///
    /// **Nobody has run this on Windows yet.** The three previous rounds each
    /// looked like a fix too; what is different is that this one is a
    /// description of an observation rather than of a hypothesis. The next run
    /// says whether it is enough.
    pub(super) fn wait(&mut self, timeout: Option<Duration>) -> Wake {
        // Before the wait, not after: an undrained queue is what
        // `MWMO_INPUTAVAILABLE` was there for, and this is the same guarantee
        // without the bit that never clears. Whatever the window procedure
        // records here is delivered by the next `pump`, exactly as if the
        // messages had been drained there.
        self.drain_messages();
        // **And the wait does not start while that is owed.** A message the
        // drain dispatched may have been made an event of — a posted
        // `WM_MOUSELEAVE` arriving just after the pump, found by lyr: the leave
        // was recorded and then sat behind a sleep nothing ended, so a tooltip
        // stayed up until an unrelated wake. The next `pump` is what delivers
        // it, so the caller is sent there now.
        if self.shared.has_events() {
            return Wake::Recorded;
        }
        // **A timed wait sleeps on the high-resolution timer, not on its own
        // timeout.** `MsgWaitForMultipleObjectsEx`'s millisecond timeout expires
        // on the system clock tick, 15.6 ms by default, and nothing in this
        // process raises the resolution — so a 4 ms wait slept a whole tick
        // whenever no message arrived, capping a windowed game near 64 frames a
        // second (found by EW: 15.6 ms a frame windowed, 2.2 ms offscreen). The
        // timer is armed to the timeout in 100 ns units and waited on with no
        // timeout of its own; a zero timeout, or a system that refused the
        // timer, keeps the plain millisecond wait.
        let armed = match (timeout, self.wait_timer) {
            (Some(timeout), Some(timer)) if !timeout.is_zero() => {
                // Negative is relative. Saturating at `i64::MIN` is a wait of
                // some 29 000 years, which is "forever" for any caller.
                let due =
                    i64::try_from(timeout.as_nanos() / 100).map_or(i64::MIN, |ticks| -ticks.max(1));
                // SAFETY: `timer` is the live handle `open` created; `due` is a
                // live `i64` the call reads; no completion routine.
                let set = unsafe {
                    ffi::SetWaitableTimer(
                        timer.as_ptr(),
                        &raw const due,
                        0,
                        ptr::null(),
                        ptr::null(),
                        0,
                    )
                };
                (set != 0).then_some(timer.as_ptr())
            }
            _ => None,
        };
        let milliseconds = match (armed, timeout) {
            (Some(_), _) | (None, None) => value::INFINITE,
            // `INFINITE` is `u32::MAX`, so a timeout that saturates to it would
            // silently become "forever" — 49 days of sleep is close enough to
            // the caller's intent, but never waking is not.
            (None, Some(timeout)) => u32::try_from(timeout.as_millis())
                .unwrap_or(value::INFINITE - 1)
                .min(value::INFINITE - 1),
        };
        // The handle set: the armed timer, then the wake event, either of
        // which may be absent. A message is the index one past the last.
        let mut handle_array: [ffi::Handle; 2] = [ptr::null_mut(); 2];
        let mut handles = 0;
        let mut push = |handle: ffi::Handle| {
            handle_array[handles as usize] = handle;
            handles += 1;
            handles - 1
        };
        let timer_index = armed.map(&mut push);
        let wake_index = self.wake.as_ref().map(|wake| push(wake.handle()));
        // SAFETY: `handle_array` holds `handles` live handles — the timer this
        // shell owns and the wake event its `Arc` keeps alive — for the length
        // of the call. Zero flags is the documented "wait for a new message",
        // which is what the drain above makes correct.
        //
        // `QS_ALLEVENTS`, not `QS_ALLINPUT`: the difference is `QS_SENDMESSAGE`,
        // which `PeekMessageW` can neither return nor clear, so waiting on it is
        // waiting on a bit that is already set. See the doc comment.
        let outcome = unsafe {
            ffi::MsgWaitForMultipleObjectsEx(
                handles,
                handle_array.as_ptr(),
                milliseconds,
                value::QS_ALL_EVENTS,
                0,
            )
        };
        // `WAIT_OBJECT_0 + i` is handle `i` signalled, and `WAIT_OBJECT_0 +
        // handles` a message.
        let signalled = outcome.checked_sub(value::WAIT_OBJECT_0);
        match outcome {
            value::WAIT_TIMEOUT => Wake::TimedOut,
            _ if signalled.is_some() && signalled == timer_index => Wake::TimedOut,
            _ if signalled.is_some() && signalled == wake_index => Wake::Woken,
            message if message == value::WAIT_OBJECT_0 + handles => Wake::Message,
            // SAFETY: reading the calling thread's last error, immediately
            // after the call that set it.
            value::WAIT_FAILED => Wake::Failed {
                error: unsafe { ffi::GetLastError() },
            },
            other => Wake::Unexpected { outcome: other },
        }
    }

    /// Which kinds of message this thread's queue holds, as `QS_*` bits.
    ///
    /// Only ever called to *explain* a [`Wake::Message`] that should have been
    /// a [`Wake::TimedOut`] — so it is not on the wait path and costs a wait
    /// nothing. Kept beside [`wait`](Self::wait) because that is the only
    /// question it answers, and test-only because only a test knows what the
    /// queue was supposed to hold.
    #[cfg(test)]
    pub(super) fn queue_status() -> u32 {
        // SAFETY: reading the calling thread's own queue state. The call takes
        // no pointers and has no failure mode.
        unsafe { ffi::GetQueueStatus(value::QS_ALL_INPUT) }
    }

    /// The message at the head of this thread's queue, without taking it.
    ///
    /// The other half of the same question [`queue_status`](Self::queue_status)
    /// answers, and the half that ends an argument: a `QS_` word says a *posted
    /// message* is there, and this says **which** one — an id to look up rather
    /// than a bit to theorise about. `PM_NOREMOVE`, so asking changes nothing
    /// the next wait will see.
    ///
    /// Test-only for the same reason: only a test knows what the queue was
    /// supposed to hold, and nothing in the backend branches on the answer.
    #[cfg(test)]
    pub(super) fn peek_pending() -> Option<Msg> {
        let mut message = Msg::default();
        // SAFETY: `message` is a live, initialised `MSG` the call writes into;
        // a null window and a zero filter range ask for every window and thread
        // message, and `PM_NOREMOVE` leaves the queue exactly as it was found.
        let pending = unsafe {
            ffi::PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, value::PM_NOREMOVE)
        };
        (pending != 0).then_some(message)
    }

    pub(super) fn drain_messages(&mut self) {
        let mut message = Msg::default();
        loop {
            // SAFETY: `message` is a live, initialised `MSG` the call writes
            // into; a null window and a zero filter range ask for everything.
            let pending = unsafe {
                ffi::PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, value::PM_REMOVE)
            };
            if pending == 0 {
                break;
            }
            // SAFETY: `message` is the message this thread just took off its own
            // queue. `TranslateMessage` reads it and posts any `WM_CHAR` it
            // produces to the front of the same queue, where the next turn of
            // this loop picks it up; `DispatchMessageW` then calls the window
            // procedure re-entrantly, which is why nothing here holds a borrow
            // of `shared`.
            unsafe {
                ffi::TranslateMessage(&raw const message);
                ffi::DispatchMessageW(&raw const message);
            }
        }
    }

    /// Turns what the window procedure recorded into shell state and events.
    ///
    /// Takes the whole queue first, so no borrow is held while this calls back
    /// into the system — several of these branches do, and the procedure they
    /// re-enter would panic on a `RefCell` that was still borrowed.
    pub(super) fn translate(&mut self) {
        // The keyboard can move with no message to this thread saying so
        // (the foreground taken by another process while this one is busy
        // arrives as `WM_ACTIVATEAPP`, but nothing guarantees every case
        // does), so it is checked once per pump as well.
        let _ = self.shared.sync_focus(proc::foreground());
        for event in self.shared.take_events() {
            let window = event.hwnd().and_then(|key| self.window_by_key(key));
            match event {
                state @ (RawEvent::Resized { .. }
                | RawEvent::Minimized { .. }
                | RawEvent::DpiChanged { .. }
                | RawEvent::Focus { .. }
                | RawEvent::CloseRequested { .. }
                | RawEvent::Destroyed { .. }) => self.translate_window_state(state, window),

                payload @ (RawEvent::FilesDropped { .. }
                | RawEvent::Preedit { .. }
                | RawEvent::Commit { .. }) => self.translate_payload(payload, window),

                RawEvent::MonitorsChanged => {
                    let monitors = self.enumerate_monitors();
                    let removed =
                        crate::monitor::queue_removed(&self.monitors, &monitors, &mut self.queue);
                    self.monitors = monitors;
                    self.place_panels(&removed);
                    self.queue.push_back(ShellEvent::MonitorsChanged);
                }
                RawEvent::DeviceRemoved { device } => self.devices.remove(device),
                #[cfg(feature = "accesskit")]
                RawEvent::AccessibilityActivated { .. } => {
                    let Some(window) = window else { continue };
                    self.queue
                        .push_back(ShellEvent::AccessibilityActivated { window });
                }
                RawEvent::AppBar {
                    notification,
                    param,
                    ..
                } => match (
                    window,
                    super::super::panel::appbar_notice(notification, param),
                ) {
                    (Some(window), Some(super::super::panel::AppBarNotice::Moved)) => {
                        self.place_panel(window);
                    }
                    (
                        Some(window),
                        Some(super::super::panel::AppBarNotice::FullScreenApp(active)),
                    ) => {
                        self.queue
                            .push_back(ShellEvent::FullScreenApp { window, active });
                    }
                    _ => {}
                },

                // The input half, which needs the layout, the modifier snapshot
                // and this shell's own surrogate and raw-motion state — see
                // [`input`](super::super::input).
                input_event @ (RawEvent::Key { .. }
                | RawEvent::Char { .. }
                | RawEvent::PointerMotion { .. }
                | RawEvent::PointerFocus { .. }
                | RawEvent::Button { .. }
                | RawEvent::Wheel { .. }
                | RawEvent::Touch { .. }
                | RawEvent::RawMotion { .. }
                | RawEvent::RawKey { .. }) => self.translate_input(input_event, window),
            }
        }
    }

    /// Turns one recorded window-state or lifecycle event into shell state
    /// updates and [`ShellEvent`]s.
    fn translate_window_state(&mut self, event: RawEvent, window: Option<WindowId>) {
        let Some(window) = window else { return };
        match event {
            RawEvent::Resized { hwnd, size } => {
                let showing = Self::is_showing(hwnd as Handle);
                let Ok(state) = self.window_mut(window) else {
                    return;
                };
                state.visible = showing;
                // The `WM_SIZE` that `CreateWindowExW` and `SetWindowPos`
                // send is a restatement of a size this shell already
                // published; only a change is an event.
                if state.last_size == Some(size) {
                    return;
                }
                state.last_size = Some(size);
                // The window region is in window coordinates, so a new size
                // moves the frame it keeps. After the restatement check, so
                // nothing the rebuild itself sends can start it again; a
                // mode change, which keeps the size, rebuilds in `set_mode`.
                if let Some(region) = state.input_region.as_deref()
                    && let Err(error) = Self::apply_input_region(hwnd as Handle, Some(region))
                {
                    crcbl_core::log::warn!(
                        "the input region was not rebuilt for the new frame: {error}"
                    );
                }
                state.pending = Some(WindowConfiguration {
                    size,
                    scale_factor: state.scale_factor,
                    mode: state.effective_mode,
                });
            }
            RawEvent::Minimized { .. } => {
                if let Ok(state) = self.window_mut(window) {
                    // No size is published: a minimized window's client
                    // area is 0×0, and that is not an extent.
                    state.visible = false;
                }
            }
            RawEvent::DpiChanged { hwnd, dpi } => {
                let hwnd = hwnd as Handle;
                let size = Self::client_size_of(hwnd);
                let scale_factor = geometry::scale_from_dpi(dpi);
                let Ok(state) = self.window_mut(window) else {
                    return;
                };
                state.dpi = dpi;
                state.scale_factor = scale_factor;
                if let Some(icons) = &mut state.icons {
                    icons.set_dpi(hwnd, dpi);
                }
                // Set unconditionally, and after the `Resized` that the
                // procedure's own `SetWindowPos` produced: the two share
                // one `pending` slot, so the configuration published names
                // the new size *and* the new scale, which is the pairing
                // `WindowConfiguration` exists to keep together.
                state.last_size = Some(size);
                state.pending = Some(WindowConfiguration {
                    size,
                    scale_factor,
                    mode: state.effective_mode,
                });
                // The frame scales with the DPI, so the constraints the
                // window procedure enforces are now computed from a stale
                // one.
                if let Ok(state) = self.window(window) {
                    self.refresh_limits(state);
                }
                // A panel's size and margins are logical, so its place on
                // its monitor moved with the scale.
                self.place_panel(window);
            }
            RawEvent::Focus { focused, .. } => {
                if let Ok(state) = self.window_mut(window) {
                    state.focused = focused;
                }
                if !focused {
                    self.consumed.clear();
                }
                // The window procedure has already released or re-applied
                // the *clip*, because one frame of a hostage desktop is one
                // frame too many. Both are refreshed again here, and neither
                // is redundant: `refresh_clip` is what establishes a
                // confinement that was asked for **before** the window had
                // the keyboard, and the visibility is what makes alt-tabbing
                // out of mouselook give the pointer back. See
                // [`input`](super::super::input).
                self.refresh_clip();
                self.refresh_cursor_visibility();
                self.queue.push_back(ShellEvent::Focus { window, focused });
                // A grabbing popup is dismissed by losing the keyboard:
                // a click outside it activated what was clicked.
                let grabbing = self.window(window).is_ok_and(|state| {
                    state
                        .popup
                        .is_some_and(|popup| popup.input == crate::PopupInput::Grab)
                });
                if !focused && grabbing {
                    self.close_requested(window);
                }
            }
            RawEvent::CloseRequested { .. } => self.close_requested(window),
            RawEvent::Destroyed { .. } => {
                // Only reachable when the window went away without this
                // shell asking — `destroy_window` removes the pool entry
                // *before* calling `DestroyWindow`, so its own
                // `WM_DESTROY` finds nothing here and does not report a
                // second `WindowDestroyed`.
                if let Some(removed) = self.windows.remove(window.cast()) {
                    self.forget_window(window, removed.key);
                    self.queue.push_back(ShellEvent::WindowDestroyed { window });
                }
            }

            // Everything else is handled by `translate`, `translate_payload`,
            // or `translate_input`.
            RawEvent::FilesDropped { .. }
            | RawEvent::Preedit { .. }
            | RawEvent::Commit { .. }
            | RawEvent::MonitorsChanged
            | RawEvent::DeviceRemoved { .. }
            | RawEvent::AppBar { .. }
            | RawEvent::Key { .. }
            | RawEvent::Char { .. }
            | RawEvent::PointerMotion { .. }
            | RawEvent::PointerFocus { .. }
            | RawEvent::Button { .. }
            | RawEvent::Wheel { .. }
            | RawEvent::Touch { .. }
            | RawEvent::RawMotion { .. }
            | RawEvent::RawKey { .. } => {}
            #[cfg(feature = "accesskit")]
            RawEvent::AccessibilityActivated { .. } => {}
        }
    }

    /// Claims and translates a recorded drop, pre-edit, or commit payload.
    ///
    /// Every arm takes its payload from [`Shared`](super::super::proc::Shared)
    /// before checking `window`, so a payload for a stale or dropped window is
    /// still drained rather than left for the next marker.
    fn translate_payload(&mut self, event: RawEvent, window: Option<WindowId>) {
        match event {
            RawEvent::FilesDropped { hwnd, millis } => {
                // **Taken before anything can `return`.** The payload and
                // its marker are one drop; leaving the payload behind when
                // the marker is discarded would hand it to the next marker
                // for that window, which is a scene importing the assets
                // dropped on the previous one.
                let Some(dropped) = self.shared.take_drop(hwnd) else {
                    return;
                };
                let Some(window) = window else { return };
                if !self.window(window).is_ok_and(|state| state.accept_drops) {
                    // The system does not send `WM_DROPFILES` to a window
                    // without `WS_EX_ACCEPTFILES`, so this is the case
                    // where something outside this backend set the bit. The
                    // descriptor said no; that is the answer.
                    crcbl_core::log::debug!(
                        "discarding a drop of {} file(s) on a window created without \
                         accept_drops",
                        dropped.paths.len()
                    );
                    return;
                }
                let time = self.event_time(millis);
                let position = Some(PhysicalPoint::new(
                    f64::from(dropped.x),
                    f64::from(dropped.y),
                ));
                // One event per file, which is what `DroppedFile`
                // documents: a multi-file drop is several.
                for path in dropped.paths {
                    self.queue.push_back(ShellEvent::DroppedFile {
                        window,
                        time,
                        path,
                        position,
                    });
                }
            }
            RawEvent::Preedit { hwnd, millis } => {
                // Taken before anything can `return`, for the reason the
                // drop payload is.
                let Some(preedit) = self.shared.take_preedit(hwnd) else {
                    return;
                };
                let Some(window) = window else { return };
                let (text, cursor) = crate::preedit::preedit(&preedit.units, preedit.cursor);
                if !self.composing.report(window, &text) {
                    return;
                }
                let time = self.event_time(millis);
                self.queue.push_back(ShellEvent::TextPreedit {
                    window,
                    time,
                    text,
                    cursor,
                });
            }
            RawEvent::Commit { hwnd, millis } => {
                // Taken before anything can `return`, for the reason the
                // drop payload is.
                let Some(commit) = self.shared.take_commit(hwnd) else {
                    return;
                };
                // A result interrupts the `WM_CHAR` stream: a high
                // surrogate left pending there is dropped, as it is before
                // any other unit, rather than joined to a low one arriving
                // after the result.
                self.text = Utf16::default();
                let Some(window) = window else { return };
                let text = result_text(&commit.units);
                if text.is_empty() {
                    return;
                }
                let time = self.event_time(millis);
                self.queue
                    .push_back(ShellEvent::TextCommit { window, time, text });
            }

            // Everything else is handled by `translate`,
            // `translate_window_state`, or `translate_input`.
            RawEvent::Resized { .. }
            | RawEvent::Minimized { .. }
            | RawEvent::DpiChanged { .. }
            | RawEvent::Focus { .. }
            | RawEvent::CloseRequested { .. }
            | RawEvent::Destroyed { .. }
            | RawEvent::MonitorsChanged
            | RawEvent::DeviceRemoved { .. }
            | RawEvent::AppBar { .. }
            | RawEvent::Key { .. }
            | RawEvent::Char { .. }
            | RawEvent::PointerMotion { .. }
            | RawEvent::PointerFocus { .. }
            | RawEvent::Button { .. }
            | RawEvent::Wheel { .. }
            | RawEvent::Touch { .. }
            | RawEvent::RawMotion { .. }
            | RawEvent::RawKey { .. } => {}
            #[cfg(feature = "accesskit")]
            RawEvent::AccessibilityActivated { .. } => {}
        }
    }

    /// Turns the requests readers made into
    /// [`AccessibilityAction`](ShellEvent::AccessibilityAction)s.
    ///
    /// Read off the adapters' own queue rather than the window procedure's,
    /// because a request may be made on another thread; see
    /// [`access`](super::super::access). One for a window that has gone since is
    /// dropped, as every event naming a stale handle is.
    #[cfg(feature = "accesskit")]
    pub(super) fn translate_actions(&mut self) {
        for (hwnd, request) in self.shared.access().take_actions() {
            let Some(window) = self.window_by_key(hwnd) else {
                continue;
            };
            self.queue
                .push_back(ShellEvent::AccessibilityAction { window, request });
        }
    }

    /// Publishes configurations the system has already told us about.
    ///
    /// The one place Win32's synchronous geometry meets P0.4's asynchronous
    /// contract, and a copy of the X11 backend's for the same reason. A scale
    /// change is emitted **before** the resize it came with, because a consumer
    /// that recreates a swapchain on `Resized` must already know the scale it
    /// is recreating at.
    pub(super) fn publish_configurations(&mut self) {
        let ready: Vec<(WindowId, WindowConfiguration)> = self
            .windows
            .iter_mut()
            .filter_map(|(handle, window)| {
                window.pending.take().map(|config| (handle.cast(), config))
            })
            .collect();
        for (window, config) in ready {
            let previous = self
                .windows
                .get(window.cast())
                .and_then(|state| state.configuration);
            if let Some(state) = self.windows.get_mut(window.cast()) {
                state.configuration = Some(config);
            }
            if previous.is_some_and(|previous| {
                (previous.scale_factor - config.scale_factor).abs() > f64::EPSILON
            }) {
                self.queue.push_back(ShellEvent::ScaleFactorChanged {
                    window,
                    scale_factor: config.scale_factor,
                    size: config.size,
                });
            }
            self.queue.push_back(ShellEvent::Resized {
                window,
                size: config.size,
                scale_factor: config.scale_factor,
            });
        }
    }
}
