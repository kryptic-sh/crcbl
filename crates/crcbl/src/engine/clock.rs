//! The frame limit, its pacer, and the engine's real and manual clocks.

#[cfg(doc)]
use crcbl_hal::PresentMode;

use super::*;

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

/// The most frames a second a real-time loop will run.
///
/// # Why a limit at all, and why this one
///
/// A loop with nothing to wait for runs as fast as the machine can draw, which
/// on a menu or a paused game means a pegged GPU and audible fans for frames
/// nobody sees. The default here is deliberately *high* — high enough that no
/// display or hand can tell, so it is a runaway guard rather than a pacing
/// policy — and a game that wants a real cap says so.
///
/// # This is a floor on the frame period, not a promise about it
///
/// [`FramePacer`] holds the *average* interval at the period even though every
/// individual wait overruns, and [`Clock::advance`] spins out the last stretch
/// so an individual one barely does. Neither can conjure time back: a frame
/// that took longer than its period to draw is late, and the rate a loaded
/// machine reaches can sit under the limit however the waiting is done. That is
/// the honest behaviour for a limiter — it can slow a loop down and can never
/// speed one up.
///
/// # Under vsync it usually does nothing
///
/// With [`PresentMode::Fifo`] the present itself blocks on vblank, so the frame
/// period is already the display's and this never fires. It earns its keep on
/// [`Pacing::Adaptive`] and [`Pacing::Off`], where nothing else is pacing the
/// loop.
///
/// # It stores the rate, and derives the period
///
/// The other way round loses the only number anybody typed: a period recovers
/// its rate by a division that is exact for the rates a display has and off by
/// one for the rates it does not, so a run reporting what it was asked for would
/// be reporting an approximation of it. The period is a division away and is
/// wanted once a frame; the rate is wanted whenever a human reads a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameLimit {
    /// Frames a second, or zero for no limit — see [`fps`](Self::fps).
    fps: u32,
}

impl FrameLimit {
    /// The default ceiling: a thousand frames a second.
    pub const DEFAULT_FPS: u32 = 1000;

    /// A limit of `fps` frames a second.
    ///
    /// Zero is [`unlimited`](Self::unlimited) rather than an error or a divide
    /// by zero: "no frames per second" is not a rate anyone means, and the only
    /// other reading of it — a loop that never runs — is not something a caller
    /// would ask for by accident.
    #[must_use]
    pub const fn fps(fps: u32) -> Self {
        Self { fps }
    }

    /// No limit: run as fast as the loop can.
    #[must_use]
    pub const fn unlimited() -> Self {
        Self { fps: 0 }
    }

    /// The rate this was asked for, or zero when there is no limit.
    #[must_use]
    pub const fn rate(self) -> u32 {
        self.fps
    }

    /// This limit, held under `ceiling` — the lower of the two rates.
    ///
    /// **[`unlimited`](Self::unlimited) sits *above* every rate, not below
    /// it**, which is the part a plain `min` on [`rate`](Self::rate) gets
    /// backwards: zero is the smallest `u32` and the largest limit. So an
    /// unlimited ceiling holds nothing down and an unlimited value is held down
    /// by any ceiling there is.
    ///
    /// This is what a player's `[engine.video] frame_limit` means — see
    /// [`crate::settings::frame_limit`], whose whole section may only clamp
    /// downward — and it is here rather than there because the ordering is a
    /// fact about the type.
    #[must_use]
    pub const fn clamped_to(self, ceiling: Self) -> Self {
        match (self.fps, ceiling.fps) {
            (_, 0) => self,
            (0, _) => ceiling,
            (fps, cap) if cap < fps => ceiling,
            _ => self,
        }
    }

    /// The least time one frame may take, if there is a limit.
    ///
    /// Truncated to whole nanoseconds, which is the resolution a [`Duration`]
    /// has: at 60 the period is 16.666666 ms rather than a recurring decimal, so
    /// the limiter's ceiling is a hair *above* the rate rather than below it.
    #[must_use]
    pub fn period(self) -> Option<Duration> {
        (self.fps != 0).then(|| Duration::from_secs(1) / self.fps)
    }
}

impl Default for FrameLimit {
    fn default() -> Self {
        Self::fps(Self::DEFAULT_FPS)
    }
}

impl std::fmt::Display for FrameLimit {
    /// How a log says what is capping a loop: `1000 fps`, or `unlimited`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.fps {
            0 => f.write_str("unlimited"),
            fps => write!(f, "{fps} fps"),
        }
    }
}

/// The grid of deadlines a limited loop starts its frames on.
///
/// Pure arithmetic over a [`FrameLimit`] and one timestamp — the part of a
/// limiter that knows *when* the next frame may start, with nothing in it that
/// waits. That split is what lets the two platforms share one answer:
/// [`RealClock`] sleeps until [`wait`](Self::wait) is satisfied, and
/// [`crate::web::App`] drops a `requestAnimationFrame` tick instead. It is also
/// what lets a test ask what a limiter *would* do and get an answer in
/// nanoseconds rather than in seconds of suite runtime.
///
/// # Why a grid, and not "a period since the last frame"
///
/// The obvious limiter holds each frame back until a period has passed since
/// the previous one *started*, and it is wrong by the sleep's overshoot — an OS
/// sleep returns late, by the timer's granularity plus however long the
/// scheduler took to come back. Anchoring the next deadline to a start that was
/// already late adds that overshoot to *every* period instead of to one, so the
/// observed rate sits under the requested rate for as long as the run lasts.
///
/// A grid anchors the next deadline to the previous *deadline*. A constant
/// lateness then shifts every start by the same amount and leaves the intervals
/// at exactly one period, so the average rate is the rate that was asked for; a
/// one-off lateness under a period is absorbed by the next frame, whose wait is
/// that much shorter.
///
/// # A stall re-bases the grid, so it is never followed by a burst
///
/// Absorbing lateness without bound would be the failure a limiter exists to
/// prevent: a loop that lost a second to a shader compile would repay it by
/// running frames back to back until it caught up. So [`start`](Self::start)
/// takes the later of "the previous deadline plus a period" and "now", and a
/// loop that has fallen a whole period or more behind starts its grid again
/// from where it actually is. The frame after a stall runs at once and the one
/// after that waits a whole period — which is what a limiter anchored to the
/// last frame did after a stall too. The two differ only in the case the old
/// one got wrong.
#[derive(Debug)]
pub struct FramePacer {
    limit: FrameLimit,
    /// When the next frame may start, or `None` before the first frame and
    /// whenever there is no limit.
    deadline: Option<Duration>,
}

impl FramePacer {
    /// A pacer at `limit`, with no frame started yet.
    #[must_use]
    pub const fn new(limit: FrameLimit) -> Self {
        Self {
            limit,
            deadline: None,
        }
    }

    /// The limit in force.
    #[must_use]
    pub const fn limit(&self) -> FrameLimit {
        self.limit
    }

    /// Changes the limit, from the next [`start`](Self::start) on.
    ///
    /// The deadline already in hand stands rather than being recomputed: it is
    /// at most one old period away, and `start` bounds the new grid against
    /// `now` regardless, so a mid-run change costs at most one frame paced by
    /// the rate that was in force when it was asked for.
    pub const fn set_limit(&mut self, limit: FrameLimit) {
        self.limit = limit;
    }

    /// How long a frame arriving at `now` has to wait, if it has to wait.
    ///
    /// `Some(deadline - now)` while the deadline is ahead; `None` when there is
    /// no limit, when no frame has started yet, or when the deadline has
    /// passed — the three a caller treats identically, by running the frame.
    #[must_use]
    pub fn wait(&self, now: Duration) -> Option<Duration> {
        self.deadline?
            .checked_sub(now)
            .filter(|wait| !wait.is_zero())
    }

    /// Records that a frame starts at `now`, and moves the grid on.
    ///
    /// The next deadline is the previous one plus a period, held up to `now`
    /// when the loop has fallen a whole period or more behind — the clamp the
    /// type's docs argue for. The first frame of a run has no previous deadline
    /// and takes `now` plus a period. No limit clears the deadline instead, so
    /// [`wait`](Self::wait) answers `None` from here on.
    pub fn start(&mut self, now: Duration) {
        let Some(period) = self.limit.period() else {
            self.deadline = None;
            return;
        };
        self.deadline = Some(match self.deadline {
            Some(deadline) => deadline.saturating_add(period).max(now),
            None => now.saturating_add(period),
        });
    }
}

/// Blocks the calling thread for `wait`.
///
/// Split out for the browser, where it does **nothing**. A wasm module runs on
/// the page's only thread, so sleeping there does not pace a frame — it freezes
/// the tab, input and all, until the sleep ends. The browser paces frames with
/// `requestAnimationFrame`, the shim drives the loop from it, and the limit is
/// applied by choosing which of those ticks to draw on — see
/// [`crate::web::App::frame`]. Every wasm entry point builds a
/// [`Clock::Manual`] and never reaches this; the no-op is a backstop for a
/// caller that constructs a real clock anyway.
///
/// # Sub-millisecond sleeps are honoured on all three desktops
///
/// [`RealClock::advance`](RealClock) asks for a sleep that is short of the
/// deadline and spins out the rest, which is only worth doing if the short
/// sleep is granted. Linux takes a nanosecond-resolution deadline through
/// `clock_nanosleep` and macOS a nanosecond-resolution interval through
/// `nanosleep` (the standard library's `sys/thread/unix.rs` picks between
/// them); Windows used to round to the ~15.6 ms scheduler
/// tick and no longer does — Rust's own implementation switched to a
/// high-resolution waitable timer, which the standard library's
/// `library/std/src/sys/thread/windows.rs` spells out in `high_precision_sleep`.
#[cfg(not(target_arch = "wasm32"))]
fn sleep(wait: Duration) {
    std::thread::sleep(wait);
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::needless_pass_by_value)]
fn sleep(_wait: Duration) {}

/// Burns CPU until `time` reads `deadline`.
///
/// The other half of [`sleep`], and the reason a limited loop hits its rate: a
/// sleep gives a core back but returns late, so the last stretch before a
/// deadline is spun rather than slept. Bounded by [`RealClock`]'s learned
/// slack, which is tens of microseconds on a desktop kernel.
///
/// **Nothing on the browser, for [`sleep`]'s reason and more sharply.** A spin
/// on the page's only thread does not wait for a deadline, it hangs the tab
/// until one arrives — and a `wasm32` build has no real clock to spin against
/// in the first place, because [`std::time::Instant::now`] panics there.
#[cfg(not(target_arch = "wasm32"))]
fn spin_until(time: &MonotonicTime, deadline: Duration) {
    while time.elapsed() < deadline {
        core::hint::spin_loop();
    }
}

#[cfg(target_arch = "wasm32")]
fn spin_until(_time: &MonotonicTime, _deadline: Duration) {}

/// One new overshoot sample's share of [`RealClock`]'s running estimate.
///
/// Small, because what it is estimating — the granularity of this machine's
/// timer and how promptly its scheduler comes back — changes slowly if at all,
/// and one descheduled sleep should not move it far. A power of two so the
/// update is a shift.
const SLACK_EMA_WEIGHT: u32 = 8;

/// Held back from every sleep on top of the measured overshoot, so the wake
/// lands *before* the deadline rather than around it.
///
/// What it buys: [`spin_until`] can only ever wait out the remainder, so a
/// deadline is met instead of being missed half the time — which is the whole
/// point, since a missed deadline is lateness the grid has to absorb. What it
/// costs: this much of every limited frame is spent spinning on a core rather
/// than sleeping on it.
const SPIN_GUARD: Duration = Duration::from_micros(100);

/// The largest share of one period the spin may claim: one part in this.
///
/// Without it a machine with a coarse timer, or a limit high enough that the
/// period approaches the timer's granularity, would spin away most of every
/// frame — the limiter would stop saving the power it exists to save. The
/// deadline is still met in that case; it is met by spinning less far ahead of
/// it and sleeping the rest.
const SLACK_PERIOD_SHARE: u32 = 2;

/// The real clock, plus the frame limiter that paces it.
///
/// A struct behind [`Clock::Real`] rather than more fields on the variant, so
/// the `Clock::Real(_)` patterns the samples already match on keep compiling.
#[derive(Debug)]
pub struct RealClock {
    time: MonotonicTime,
    /// The deadline grid this clock waits on.
    pacer: FramePacer,
    /// How far short of a deadline the sleep is cut: this machine's measured
    /// sleep overshoot, smoothed, plus [`SPIN_GUARD`].
    ///
    /// Learned rather than assumed, because it is a property of the kernel, the
    /// timer hardware and the load — none of which the engine can read, and all
    /// of which differ by an order of magnitude across the three desktops.
    slack: Duration,
}

impl RealClock {
    /// A real clock limited to [`FrameLimit::DEFAULT_FPS`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            time: MonotonicTime::new(),
            pacer: FramePacer::new(FrameLimit::default()),
            slack: SPIN_GUARD,
        }
    }

    /// The limit in force.
    #[must_use]
    pub const fn limit(&self) -> FrameLimit {
        self.pacer.limit()
    }

    /// Holds the calling thread until this frame's deadline, and learns from
    /// the sleep it took to get there.
    ///
    /// Sleeps for all but [`slack`](Self::slack) of the wait and spins out the
    /// rest. Handing the whole wait to [`sleep`] is what put a limited loop
    /// under its own rate: the sleep returns late, and a limiter that starts
    /// the next period from the frame it woke for adds that lateness to every
    /// period. [`FramePacer`] fixes the accumulation; this is what shrinks the
    /// single-frame error that is left, and with it the jitter, to whatever the
    /// spin's resolution is.
    ///
    /// The measurement is of the sleep that just happened — how far past the
    /// moment it was asked to end the thread actually resumed — which is the
    /// only sample this can take without spending a frame on it.
    fn wait_for_deadline(&mut self) {
        let now = self.time.elapsed();
        let Some(wait) = self.pacer.wait(now) else {
            return;
        };
        let deadline = now.saturating_add(wait);
        let asked = wait.saturating_sub(self.slack);
        if !asked.is_zero() {
            let due = now.saturating_add(asked);
            sleep(asked);
            let sample = self
                .time
                .elapsed()
                .saturating_sub(due)
                .saturating_add(SPIN_GUARD);
            // Whole nanoseconds throughout: that is what a `Duration` already
            // is, and a float round trip would be precision spent for nothing.
            let nanos = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
            let weight = u64::from(SLACK_EMA_WEIGHT);
            self.slack = Duration::from_nanos(
                nanos(self.slack)
                    .saturating_mul(weight - 1)
                    .saturating_add(nanos(sample))
                    / weight,
            );
            if let Some(period) = self.pacer.limit().period() {
                self.slack = self.slack.min(period / SLACK_PERIOD_SHARE);
            }
        }
        spin_until(&self.time, deadline);
    }

    /// How long the loop may idle before [`wait_for_deadline`] has to take
    /// over, or `None` when the next frame may start now.
    ///
    /// The wait still ahead, less [`slack`](Self::slack): an idle that ends
    /// there leaves the spin its whole stretch, so a wake that lands on time
    /// costs the deadline nothing. `None` without a limit, before the first
    /// frame and once the deadline is (nearly) due — [`FramePacer::wait`]'s
    /// three cases, each one where idling would only make the frame late.
    ///
    /// [`wait_for_deadline`]: Self::wait_for_deadline
    fn idle(&self) -> Option<Duration> {
        self.pacer
            .wait(self.time.elapsed())
            .map(|wait| wait.saturating_sub(self.slack))
            .filter(|idle| !idle.is_zero())
    }

    /// Changes the limit. Takes effect on the next frame.
    ///
    /// # The log line
    ///
    /// One line per call, here rather than at the call sites, because there are
    /// three kinds of caller — [`Loop::new`] applying
    /// [`LoopConfig::limit`], a hand-written loop like `apps/bare`, and a game
    /// changing it mid-run from a settings screen — and a run that does not say
    /// what is capping it leaves "the frame rate is wrong" with nothing to read.
    /// It leads with `engine: the frame limit is `, which
    /// `crates/crcbl-shell/tests/run-wayland-e2e.sh` greps for; keep that prefix
    /// first if the line is ever reworded.
    ///
    /// [`RealClock::new`] does *not* log: the default is not news, and a run
    /// that never touches this reports the default through [`Loop::new`]
    /// anyway.
    pub fn set_limit(&mut self, limit: FrameLimit) {
        self.pacer.set_limit(limit);
        log::info!("engine: the frame limit is {limit}");
    }
}

impl Default for RealClock {
    fn default() -> Self {
        Self::new()
    }
}

/// A time source a loop can drive, whichever kind it is.
///
/// The variants exist so the *loop* stays free of `if headless`: it calls
/// [`Clock::advance`] once per frame and gets a timestamp, and the difference
/// between "read the real clock" and "step the fake one" lives here. A headless
/// run therefore produces the same frame and tick counts on every machine,
/// which is the whole reason CI can assert them.
///
/// The limiter *waits* on [`Real`](Self::Real) alone, which is what makes a
/// headless run unpaced **by construction** rather than by a check somebody has
/// to remember: there is no wall clock to sleep against, and a manual clock's
/// frames are supposed to be as fast as the machine can produce them.
///
/// Both variants nevertheless *hold* a [`FrameLimit`], because a manual clock is
/// stepped from outside and whoever is stepping it may well be the thing that
/// has to obey the limit. That is exactly the browser: a wasm build has no
/// [`Instant`](std::time::Instant) and so no real clock, the page drives one
/// engine frame per `requestAnimationFrame`, and [`crate::web::App::frame`]
/// reads the limit back off the loop to decide which of those ticks to draw on.
/// A limit set on a manual clock therefore changes nothing here — it is read,
/// not obeyed — and a headless run stays deterministic.
#[derive(Debug)]
pub enum Clock {
    /// The real monotonic clock, paced by a [`FrameLimit`].
    Real(RealClock),
    /// A fake clock stepped by a fixed amount each frame.
    Manual {
        /// The current reading.
        time: ManualTime,
        /// How far one frame advances it.
        step: Duration,
        /// The limit this clock reports, for whoever is pacing it from
        /// outside. Nothing here waits on it — see the type's docs.
        limit: FrameLimit,
    },
}

impl Clock {
    /// A real clock, or a manual one stepping [`HEADLESS_FRAME_STEP`].
    #[must_use]
    pub fn new(headless: bool) -> Self {
        if headless {
            Self::manual(HEADLESS_FRAME_STEP)
        } else {
            Self::Real(RealClock::new())
        }
    }

    /// The frame limit in force.
    ///
    /// A manual clock answers too, and answers with the limit it was given
    /// rather than with "unlimited" or with nothing: the question is what the
    /// run was asked to cap at, and the browser needs that answer off a clock
    /// that is always [`Manual`](Self::Manual). What differs between the
    /// variants is who obeys it — see the type's docs.
    #[must_use]
    pub const fn limit(&self) -> FrameLimit {
        match self {
            Self::Real(real) => real.limit(),
            Self::Manual { limit, .. } => *limit,
        }
    }

    /// Sets the frame limit.
    ///
    /// Stored on either variant, so a game that sets a limit during setup does
    /// not have to ask whether it is running headless or in a browser. Only a
    /// real clock *waits* on it, and only a real clock logs the change: a
    /// headless run has no frame limit to report and would stop being
    /// deterministic if it obeyed one.
    pub fn set_limit(&mut self, limit: FrameLimit) {
        match self {
            Self::Real(real) => real.set_limit(limit),
            Self::Manual { limit: held, .. } => *held = limit,
        }
    }

    /// A manual clock with an explicit per-frame step, for a test that wants to
    /// drive the loop at a frame rate other than 60.
    #[must_use]
    pub fn manual(step: Duration) -> Self {
        Self::Manual {
            time: ManualTime::new(),
            step,
            limit: FrameLimit::default(),
        }
    }

    /// The current reading, without advancing anything.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        match self {
            Self::Real(real) => real.time.elapsed(),
            Self::Manual { time, .. } => time.elapsed(),
        }
    }

    /// How long a windowed loop may hand to [`Shell::wait_events`] before this
    /// frame, or `None` when it should not wait at all.
    ///
    /// Bounded by the [`FramePacer`]'s next deadline on a real clock, so an
    /// event still wakes the loop early and [`advance`](Self::advance) waits
    /// out whatever the idle left; `None` when there is no limit or the
    /// deadline has passed, because a wait there is time added to a frame the
    /// limiter would already have let start. A manual clock never waits, so it
    /// always answers `None`.
    #[must_use]
    pub fn idle(&self) -> Option<Duration> {
        match self {
            Self::Real(real) => real.idle(),
            Self::Manual { .. } => None,
        }
    }

    /// Moves to the next frame's timestamp and returns it.
    ///
    /// **On a real clock this may sleep**, until the [`FramePacer`]'s next
    /// deadline. It is the one call every loop already makes once per frame,
    /// which is why the limiter lives here rather than in a copy per loop — and
    /// why a game gets it without asking.
    ///
    /// A manual clock never waits, whatever limit it is holding: there is no
    /// wall clock to wait against, and a headless run's frames are meant to
    /// arrive as fast as they can.
    pub fn advance(&mut self) -> Duration {
        match self {
            Self::Real(real) => {
                real.wait_for_deadline();
                let now = real.time.elapsed();
                real.pacer.start(now);
                now
            }
            Self::Manual { time, step, .. } => {
                time.advance(*step);
                time.elapsed()
            }
        }
    }
}
