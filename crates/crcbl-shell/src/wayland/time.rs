//! Wayland `CLOCK_MONOTONIC` timestamp rebasing onto the engine epoch.

use core::time::Duration;

use crcbl_core::EventTime;

#[cfg(doc)]
use crate::Shell;

#[cfg(doc)]
use super::WaylandShell;
use super::ffi;

/// Converts Wayland's `CLOCK_MONOTONIC` milliseconds onto the engine epoch.
///
/// [`EventTime`] requires "a duration measured from the same origin as the
/// [`TimeSource`](crcbl_core::time::TimeSource) driving
/// [`FrameClock::update`](crcbl_core::FrameClock::update)". Wayland gives a
/// **32-bit** millisecond counter sampled from `CLOCK_MONOTONIC`, which is a
/// different origin *and* wraps every 49.7 days, so a backend that forwards it
/// produces an input pipeline that silently breaks after a month and a half of
/// uptime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TimeBase {
    /// `CLOCK_MONOTONIC` nanoseconds at the engine epoch.
    pub(super) epoch_nanos: u64,
}

impl TimeBase {
    /// An epoch of "now", which is the shell's creation.
    pub(super) fn now() -> Self {
        Self {
            epoch_nanos: ffi::monotonic_nanos(),
        }
    }

    /// Moves the epoch so that this instant reads as `elapsed`.
    ///
    /// See [`WaylandShell::align_event_clock`].
    pub(super) fn align(&mut self, elapsed: Duration) {
        let now = ffi::monotonic_nanos();
        self.epoch_nanos =
            now.saturating_sub(u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX));
    }

    /// Widens a 32-bit Wayland timestamp and rebases it.
    ///
    /// Pure so it can be tested without a compositor, which matters because the
    /// wrap is unobservable in any session shorter than seven weeks.
    ///
    /// `wayland_millis` is a raw `u32` off the wire, carried by every pointer
    /// and keyboard event and validated by nobody, so the widening is written as
    /// "pick the nearest candidate that exists" rather than as an adjustment.
    /// The candidate one wrap *below* the current one only exists on a machine
    /// that has been up for 49.7 days; before that `now_millis` has no high bits
    /// and subtracting a wrap underflows — which is what the earlier
    /// `full -= WRAP` did, panicking in debug and producing a timestamp around
    /// 1.8 × 10¹⁹ ms in release for any event whose stamp merely ran ahead of
    /// our sample.
    pub(super) fn rebase(epoch_nanos: u64, now_nanos: u64, wayland_millis: u32) -> EventTime {
        const WRAP: u64 = 1 << 32;
        let now_millis = now_nanos / 1_000_000;
        // An event is always within a few milliseconds of the present, so of
        // the reconstructions that are representable at all, the one nearest
        // `now` is the right one.
        let current = (now_millis & !(WRAP - 1)) | u64::from(wayland_millis);
        let full = [
            current.checked_sub(WRAP),
            Some(current),
            current.checked_add(WRAP),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|candidate| candidate.abs_diff(now_millis))
        .expect("the current wrap is always a candidate");
        let epoch_millis = epoch_nanos / 1_000_000;
        EventTime::from_millis(full.saturating_sub(epoch_millis))
    }

    /// This base applied to a compositor millisecond timestamp.
    ///
    /// What every `wl_pointer` and `wl_keyboard` event goes through.
    pub(super) fn event_time(self, wayland_millis: u32) -> EventTime {
        Self::rebase(self.epoch_nanos, ffi::monotonic_nanos(), wayland_millis)
    }

    /// This base applied to a 64-bit `CLOCK_MONOTONIC` microsecond timestamp.
    ///
    /// `zwp_relative_pointer_v1.relative_motion` carries one, split across two
    /// `uint`s. It needs no wrap handling at all — 64 bits of microseconds is
    /// half a million years — which is why relative motion is the more accurate
    /// of the two clocks a pointer event can arrive on, and why a merged
    /// motion event prefers it.
    pub(super) fn event_time_micros(self, micros: u64) -> EventTime {
        EventTime::from_micros(micros.saturating_sub(self.epoch_nanos / 1_000))
    }

    /// The current instant, on the engine epoch.
    ///
    /// For the events a compositor sends with **no timestamp at all**:
    /// `wl_pointer.enter` and `wl_pointer.leave` carry a serial and a position
    /// and no time, and neither does a focus change synthesized because a seat
    /// lost its pointer. [`EventTime`] states the rule for exactly this case —
    /// "it stamps the event with the *current* time rather than
    /// [`EventTime::ZERO`], because a zero timestamp reads as 'this happened at
    /// process start' to every consumer downstream".
    pub(super) fn event_time_now(self) -> EventTime {
        self.event_time_nanos(ffi::monotonic_nanos())
    }

    /// This base applied to a raw `CLOCK_MONOTONIC` nanosecond reading.
    ///
    /// Used for synthesized key repeats, which are stamped with the instant
    /// they were *due* rather than the instant the queue happened to be
    /// drained.
    pub(super) fn event_time_nanos(self, nanos: u64) -> EventTime {
        EventTime::from_duration(Duration::from_nanos(nanos.saturating_sub(self.epoch_nanos)))
    }
}
