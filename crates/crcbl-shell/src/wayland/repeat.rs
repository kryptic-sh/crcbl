//! Synthesized keyboard repeat scheduling for `wl_keyboard`.

use crcbl_core::input::Keysym;
use crcbl_core::{
    EventTime,
    KeyCode,
};

use crate::WindowId;

/// How many intervals a repeat may fall behind before the schedule restarts at
/// now rather than catching up.
///
/// A stall — a long frame, a breakpoint, a suspended laptop — must not release a
/// backlog of presses into the action layer; past this many intervals, catching
/// up stops being catching up and starts being a burst.
const REPEAT_STALL_INTERVALS: u64 = 4;

/// The most repeats one pump emits for one seat, however far behind it is.
const MAX_REPEATS_PER_PUMP: usize = 8;

/// Key-repeat parameters and the key currently repeating.
///
/// See the [module docs](super) for why this lives in the backend at all.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Repeat {
    /// Repeats per second; `0` disables repeat entirely, which is what
    /// `wl_keyboard.repeat_info` means by it.
    pub(super) rate: i32,
    /// Milliseconds before the first repeat.
    pub(super) delay: i32,
    pub(super) key: Option<RepeatKey>,
    /// The time the last repeat was stamped with: what a key event from the
    /// compositor may not be stamped before. See [`Repeat::not_before`].
    pub(super) last_emitted: Option<EventTime>,
}

/// The one key a seat is repeating.
#[derive(Clone, Copy, Debug)]
pub(super) struct RepeatKey {
    pub(super) window: WindowId,
    pub(super) scancode: u32,
    pub(super) key_code: Option<KeyCode>,
    pub(super) keysym: Keysym,
    pub(super) shortcut_keysym: Keysym,
    /// `CLOCK_MONOTONIC` nanoseconds at which the next repeat is due.
    pub(super) next_nanos: u64,
    /// Nanoseconds between repeats.
    pub(super) interval_nanos: u64,
}

impl Repeat {
    /// Starts repeating `key`, if repeat is enabled at all.
    pub(super) fn start(&mut self, now_nanos: u64, key: RepeatKeyRequest) {
        if self.rate <= 0 {
            self.key = None;
            return;
        }
        let interval_nanos = 1_000_000_000 / u64::try_from(self.rate).unwrap_or(1).max(1);
        let delay_nanos = u64::try_from(self.delay.max(0)).unwrap_or(0) * 1_000_000;
        self.key = Some(RepeatKey {
            window: key.window,
            scancode: key.scancode,
            key_code: key.key_code,
            keysym: key.keysym,
            shortcut_keysym: key.shortcut_keysym,
            next_nanos: now_nanos.saturating_add(delay_nanos),
            interval_nanos,
        });
    }

    /// Stops repeating, if `scancode` is what is repeating.
    pub(super) fn stop(&mut self, scancode: u32) {
        if self.key.is_some_and(|key| key.scancode == scancode) {
            self.key = None;
        }
    }

    /// `CLOCK_MONOTONIC` nanoseconds at which the next repeat is due.
    pub(super) fn due_at(&self) -> Option<u64> {
        self.key.map(|key| key.next_nanos)
    }

    /// The repeats due by `now_nanos`, each stamped by `stamp` at the instant
    /// it was due, with the schedule moved past them and the last one's time
    /// kept for [`not_before`](Self::not_before).
    ///
    /// At most [`MAX_REPEATS_PER_PUMP`], and after a stall of more than
    /// [`REPEAT_STALL_INTERVALS`] the schedule restarts at now. The instant a
    /// repeat was *due*, not the one it was emitted at, so a slow frame does
    /// not smear the interval.
    pub(super) fn take_due(
        &mut self,
        now_nanos: u64,
        stamp: impl Fn(u64) -> EventTime,
    ) -> Vec<EventTime> {
        let Some(key) = self.key.as_mut() else {
            return Vec::new();
        };
        if key.next_nanos > now_nanos {
            return Vec::new();
        }
        let behind = now_nanos.saturating_sub(key.next_nanos);
        if behind > key.interval_nanos.saturating_mul(REPEAT_STALL_INTERVALS) {
            key.next_nanos = now_nanos;
        }
        let mut due = Vec::new();
        while key.next_nanos <= now_nanos && due.len() < MAX_REPEATS_PER_PUMP {
            due.push(stamp(key.next_nanos));
            key.next_nanos = key.next_nanos.saturating_add(key.interval_nanos);
        }
        if let Some(&last) = due.last() {
            self.last_emitted = Some(last);
        }
        due
    }

    /// A compositor key event's time, moved no earlier than the last repeat.
    ///
    /// **The two clocks round differently.** A repeat is stamped at the
    /// nanosecond it came due; the compositor's `wl_keyboard.key` carries
    /// whole milliseconds, truncated. A repeat that came due in the
    /// millisecond a key was released, and was emitted before the release was
    /// dispatched, is stamped after the release's truncated time, and the
    /// seat's events would go back in time: by 26.5 µs on Linux, where
    /// `a_held_key_repeats_and_the_repeats_are_flagged` caught it (2026-10-29).
    /// The release did happen after that repeat, so its time is the repeat's
    /// at the least; this moves it by less than the millisecond it lost.
    pub(super) fn not_before(&self, time: EventTime) -> EventTime {
        self.last_emitted.map_or(time, |last| time.max(last))
    }
}

/// What [`Repeat::start`] needs to know, so it does not take six arguments.
#[derive(Clone, Copy, Debug)]
pub(super) struct RepeatKeyRequest {
    pub(super) window: WindowId,
    pub(super) scancode: u32,
    pub(super) key_code: Option<KeyCode>,
    pub(super) keysym: Keysym,
    pub(super) shortcut_keysym: Keysym,
}
