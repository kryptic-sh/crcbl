//! Server timestamp widening and calibration against `CLOCK_MONOTONIC`.
//!
//! X11 stamps input with milliseconds since the server started, so [`TimeBase`]
//! calibrates the origin on the first timestamped event and widens 32-bit
//! wraparounds.

use core::time::Duration;

use crcbl_core::EventTime;

use super::ffi;

/// Puts X11 server timestamps on the engine's clock.
///
/// # Why this is harder than Wayland's
///
/// [`EventTime`] requires "a duration measured from the same origin as the
/// [`TimeSource`](crcbl_core::time::TimeSource) driving
/// [`FrameClock::update`](crcbl_core::FrameClock::update)". The Wayland backend
/// gets most of the way there for free, because `wl_pointer` and `wl_keyboard`
/// timestamps are `CLOCK_MONOTONIC` milliseconds — the same clock, just a
/// different zero.
///
/// X11 timestamps are milliseconds **since the X server started**. That is a
/// clock this process has never read and cannot read: there is no request for
/// "what is your uptime", the server may have been running for weeks, and over
/// a TCP connection it may be on another machine with another clock entirely.
/// So the offset between the two clocks has to be **calibrated**, and the only
/// calibration available is the first event that carries a timestamp: at the
/// moment it is received, `now` and `event.time` are the same instant to within
/// the time it took to arrive.
///
/// What that buys and what it costs:
///
/// * **Durations between two events are exact.** Both are on the server's
///   clock, and the offset cancels. That is what
///   tap-versus-hold timing subtracts, so the
///   part that has to be right is right.
/// * **The absolute offset carries one connection's worth of latency.** On a
///   local socket that is microseconds. On a remote display it is the network
///   round trip, and input-to-photon latency measured across it would be
///   understated by exactly that much. Stating it is the honest option;
///   pretending otherwise would put a wrong number in a measurement whose whole
///   purpose is to be right.
///
/// The 32-bit wrap is handled the same way as Wayland's, because it is the same
/// wrap: 49.7 days of server uptime, which is *routine* for an X server in a
/// way it is not for a compositor session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TimeBase {
    /// `CLOCK_MONOTONIC` nanoseconds at the engine epoch.
    epoch_nanos: u64,
    /// `CLOCK_MONOTONIC` nanoseconds that server-millisecond zero corresponds
    /// to, once an event has been seen. `None` until then.
    ///
    /// **Signed on purpose.** The server's clock counts from *its* start, on a
    /// machine that may not be this one, so millisecond zero can easily fall
    /// before this machine booted — an X server up longer than we have been is
    /// the ordinary remote-display case, and a freshly booted machine makes it
    /// the ordinary local case too. Unsigned arithmetic here saturates to zero
    /// and forwards every event by the difference; CI caught exactly that,
    /// reporting an event 3950s in the future on a runner with 49s of uptime.
    server_origin_nanos: Option<i128>,
    /// The widest server timestamp seen so far, for wrap detection.
    high_water_millis: u64,
}

impl TimeBase {
    /// An epoch of "now", which is the shell's creation.
    pub(super) fn now() -> Self {
        Self {
            epoch_nanos: ffi::monotonic_nanos(),
            server_origin_nanos: None,
            high_water_millis: 0,
        }
    }

    /// Moves the epoch so that this instant reads as `elapsed`.
    ///
    /// See [`X11Shell::align_event_clock`](crate::Shell::align_event_clock).
    pub(super) fn align(&mut self, elapsed: Duration) {
        let now = ffi::monotonic_nanos();
        self.epoch_nanos =
            now.saturating_sub(u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX));
    }

    /// Widens a 32-bit server timestamp against a running high-water mark.
    ///
    /// Pure, so the wrap is testable without waiting seven weeks. A timestamp
    /// that goes *backwards* by more than half the range is a wrap; one that
    /// goes backwards by less is an event delivered out of order, which X11
    /// permits and which must not advance the mark.
    fn widen(high_water_millis: u64, server_millis: u32) -> u64 {
        const WRAP: u64 = 1 << 32;
        let low = u64::from(server_millis);
        let candidate = (high_water_millis & !(WRAP - 1)) | low;
        if candidate + WRAP / 2 < high_water_millis {
            candidate + WRAP
        } else {
            candidate
        }
    }

    /// This base applied to a server millisecond timestamp.
    pub(super) fn event_time(&mut self, server_millis: u32) -> EventTime {
        self.event_time_at(ffi::monotonic_nanos(), server_millis)
    }

    /// [`event_time`](Self::event_time) with the clock passed in.
    ///
    /// Split out so calibration is testable without depending on this
    /// machine's uptime — the bug this shape prevents only appeared on a host
    /// whose `CLOCK_MONOTONIC` was smaller than the server's timestamp, which
    /// is not something a test can arrange by reading the real clock. Same rule
    /// as `crcbl-core`'s `TimeSource`: nothing reads a clock where a test needs
    /// to drive it.
    fn event_time_at(&mut self, now_nanos: u64, server_millis: u32) -> EventTime {
        let widened = Self::widen(self.high_water_millis, server_millis);
        self.high_water_millis = self.high_water_millis.max(widened);
        let server_nanos = i128::from(widened) * 1_000_000;
        let origin = *self
            .server_origin_nanos
            // Calibration: this event happened *now*, so millisecond zero was
            // `widened` milliseconds ago — possibly before this machine booted.
            .get_or_insert_with(|| i128::from(now_nanos) - server_nanos);
        let since_epoch = origin + server_nanos - i128::from(self.epoch_nanos);
        // An event before the epoch reads as the epoch: `EventTime` is a
        // duration since it, and there is no such thing as a negative one.
        EventTime::from_duration(Duration::from_nanos(
            u64::try_from(since_epoch.max(0)).unwrap_or(u64::MAX),
        ))
    }
}

// X11 sends `FocusIn`, `FocusOut` and `ConfigureNotify` with **no timestamp at
// all**, which on Wayland would need [`EventTime`]'s "stamp it with now" rule.
// It does not here, and the reason is a property of the seam rather than of the
// platform: the three events those turn into — [`ShellEvent::Focus`],
// [`ShellEvent::Resized`] and [`ShellEvent::ScaleFactorChanged`] — are the state
// transitions [`event`](crate::event) deliberately gives no timestamp to. So
// there is nothing to stamp, and no `event_time_now` here to match the Wayland
// backend's.

#[cfg(test)]
mod tests {
    use super::*;

    /// A `TimeBase` whose epoch is `uptime_nanos`, as if the shell had been
    /// created at that point on this machine's monotonic clock.
    fn base_at(uptime_nanos: u64) -> TimeBase {
        TimeBase {
            epoch_nanos: uptime_nanos,
            server_origin_nanos: None,
            high_water_millis: 0,
        }
    }

    #[test]
    fn the_server_clock_is_calibrated_on_the_first_event_and_not_before() {
        // The X11-specific problem: server milliseconds count from an origin
        // this process has never read. Calibration makes the *first* event read
        // as "now", and everything after it is exact relative to that.
        let mut base = base_at(9_000_000_000_000);
        assert_eq!(base.server_origin_nanos, None, "nothing to calibrate from");
        // The shell was created 3s ago; the server says 4000s.
        let first = base.event_time_at(9_003_000_000_000, 4_000_000);
        assert!(
            base.server_origin_nanos.is_some(),
            "the first timestamp calibrates"
        );
        assert_eq!(
            first.as_duration(),
            Duration::from_secs(3),
            "the first event reads as now, not as the server's uptime"
        );
    }

    #[test]
    fn a_server_clock_ahead_of_this_machines_uptime_still_calibrates() {
        // The case CI caught and a local run could not: a host booted 49s ago
        // talking to a server that has been up 4000s — ordinary for a remote
        // display, and ordinary locally on a fresh machine. Millisecond zero
        // then falls ~3951s before this machine booted, which is only
        // representable because the origin is signed. The unsigned form
        // saturated to zero and reported the event 3950.86s in the future.
        let mut base = base_at(49_000_000_000);
        let first = base.event_time_at(49_500_000_000, 4_000_000);
        assert_eq!(
            first.as_duration(),
            Duration::from_millis(500),
            "calibrated, not forwarded: {first:?}"
        );
        assert!(
            base.server_origin_nanos.expect("calibrated") < 0,
            "millisecond zero predates this machine's boot"
        );
    }

    #[test]
    fn an_event_stamped_before_the_epoch_reads_as_the_epoch() {
        // Alignment can move the epoch forward past an already-calibrated
        // origin. `EventTime` is a duration since the epoch, so there is no
        // negative to report; clamping is the honest answer and is what the
        // Wayland backend's pre-epoch case already does.
        let mut base = TimeBase {
            epoch_nanos: 10_000_000_000,
            server_origin_nanos: Some(0),
            high_water_millis: 0,
        };
        let early = base.event_time_at(10_000_000_000, 1_000);
        assert_eq!(early.as_duration(), Duration::ZERO);
    }

    #[test]
    fn durations_between_two_events_survive_calibration_exactly() {
        // The property that has to hold, because tap-versus-hold timing is a
        // subtraction between two of these.
        let mut base = TimeBase {
            epoch_nanos: 0,
            server_origin_nanos: Some(0),
            high_water_millis: 0,
        };
        let pressed = base.event_time(1_000);
        let released = base.event_time(1_180);
        assert_eq!(
            released.saturating_since(pressed),
            Duration::from_millis(180),
            "the offset cancels"
        );
    }

    #[test]
    fn a_thirty_two_bit_server_clock_wrap_does_not_go_backwards() {
        // 49.7 days of *server* uptime, which for an X server is routine — a
        // login session that has been open since the machine was last rebooted
        // hits this, where a compositor session rarely does.
        const WRAP: u64 = 1 << 32;
        // Just before the wrap, and just after.
        let before = TimeBase::widen(WRAP - 1_000, (WRAP - 1_000) as u32);
        assert_eq!(before, WRAP - 1_000);
        let after = TimeBase::widen(WRAP - 1_000, 500);
        assert_eq!(after, WRAP + 500, "the wrap is widened, not misread");
        assert!(after > before, "time never goes backwards across a wrap");

        // An event delivered slightly out of order is *not* a wrap and must not
        // add four billion milliseconds.
        assert_eq!(TimeBase::widen(10_000, 9_990), 9_990);
    }
}
