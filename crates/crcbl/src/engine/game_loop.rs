//! What a loop can be driven as, and the frame budget and helpers a driver uses.

use super::*;

/// A loop that can be stepped and torn down.
///
/// The two things a driver needs and the only two both drivers agree on: the
/// native [`drive`] below, and the browser's `crcbl::web::App`, which cannot
/// use `drive` because a browser main thread may not sit in a `loop {}`.
/// Declaring them once is what keeps the two paths stepping the same loop.
pub trait GameLoop: Sized {
    /// The game's error.
    type Error: core::fmt::Display;
    /// What a finished run reports.
    type Summary;

    /// One frame.
    ///
    /// # Errors
    ///
    /// [`Self::Error`] if the frame failed.
    fn frame(&mut self) -> Result<Flow, Self::Error>;

    /// Tears the loop down: the GPU, then the window.
    ///
    /// # Errors
    ///
    /// [`Self::Error`] if teardown failed.
    fn finish(self, exit: ExitReason) -> Result<Self::Summary, Self::Error>;
}

/// Steps `engine` until it stops, then tears it down.
///
/// The native driver. Every sample's `run` was this, and the part worth having
/// once is the error path: **a frame error is the one worth reporting**, so a
/// teardown failure on top of it is logged rather than allowed to replace it.
/// Teardown still runs — a loop that failed mid-frame still holds a device and a
/// window.
///
/// # Errors
///
/// The game's error, from the frame that failed or from teardown.
pub fn drive<L: GameLoop>(mut engine: L) -> Result<L::Summary, L::Error> {
    let outcome = loop {
        match engine.frame() {
            Ok(Flow::Continue) => {}
            Ok(Flow::Stop(reason)) => break Ok(reason),
            Err(error) => break Err(error),
        }
    };
    match outcome {
        Ok(reason) => engine.finish(reason),
        Err(error) => {
            if let Err(teardown) = engine.finish(ExitReason::Failed) {
                log::error!("teardown after a failed frame also failed: {teardown}");
            }
            Err(error)
        }
    }
}

/// Presented frames, the budget they are counted against, and the guard that
/// makes the budget reachable.
///
/// The three belong together because the third exists only for the first two. A
/// budget counts **presented** frames, so a swapchain that is permanently
/// suboptimal — or permanently out of date — would reconfigure forever, never
/// present, and `--frames N` would never terminate. See
/// [`MAX_CONSECUTIVE_RECONFIGURES`].
#[derive(Clone, Copy, Debug)]
pub struct FrameBudget {
    presented: u64,
    budget: Option<u64>,
    pub(super) reconfigures_in_a_row: u32,
}

impl FrameBudget {
    /// A budget of `Some(n)` frames, or `None` to run until something else
    /// stops the loop.
    #[must_use]
    pub const fn new(budget: Option<u64>) -> Self {
        Self {
            presented: 0,
            budget,
            reconfigures_in_a_row: 0,
        }
    }

    /// Whether the loop should stop before doing any more work this frame.
    #[must_use]
    pub const fn is_spent(&self) -> bool {
        match self.budget {
            Some(budget) => self.presented >= budget,
            None => false,
        }
    }

    /// Records what one frame did.
    ///
    /// # Errors
    ///
    /// [`LoopError::NeverPresented`] once [`MAX_CONSECUTIVE_RECONFIGURES`]
    /// frames in a row have failed to present. Four seconds of 60 Hz
    /// reconfiguring is far past "a resize storm" and squarely in "this surface
    /// will never present". A [`FrameOutcome::Held`] frame counts toward
    /// neither that streak nor the budget.
    pub fn record<G>(&mut self, outcome: FrameOutcome) -> Result<(), LoopError<G>> {
        match outcome {
            FrameOutcome::Presented => {
                self.presented += 1;
                self.reconfigures_in_a_row = 0;
            }
            FrameOutcome::Reconfigured => {
                self.reconfigures_in_a_row += 1;
                if self.reconfigures_in_a_row >= MAX_CONSECUTIVE_RECONFIGURES {
                    return Err(LoopError::NeverPresented);
                }
            }
            // **Neither presented nor failed.** The window system has not
            // asked for the frame, and a window that is not shown waits here
            // for as long as it stays hidden — no evidence against the
            // surface, so the streak above neither grows nor resets.
            FrameOutcome::Held => {}
        }
        Ok(())
    }

    /// How many frames have actually reached the screen.
    #[must_use]
    pub const fn presented(&self) -> u64 {
        self.presented
    }
}

/// Releases every held key, then pauses.
///
/// **The release is the load-bearing half.** A window that loses focus mid-input
/// leaves the game holding whatever was down — and a game that resumes still
/// believing the key is held flies into the wall until the player taps it again.
/// The keys go out as real release events, through the same path a player's
/// would take, so the action map's edges resolve exactly as they always do.
///
/// Idempotent on the pause: a batch carrying two focus losses logs once.
pub fn lose_focus(
    held: &mut Vec<crcbl_core::input::KeyCode>,
    paused: &mut bool,
    mut release: impl FnMut(crcbl_core::input::KeyCode),
) {
    for key in held.drain(..) {
        release(key);
    }
    if !*paused {
        *paused = true;
        log::info!("paused: input focus lost");
    }
}

/// Drains the fixed-step accumulator, and returns how many ticks ran.
///
/// The loop body every sample wrote out, with the game's own tick as the
/// closure. Zero when `paused`, because a paused frame **keeps the clock and
/// throws the ticks away**.
///
/// # Why a paused frame still drains
///
/// The three candidates differ only after a long pause, and only one resumes
/// without a lurch:
///
/// * *Stop calling `update`.* [`crcbl_core::FrameClock::update`] measures
///   `now - last_update`, so the first update after the pause covers the whole
///   of it. The catch-up cap discards the rest, so resuming spends one frame
///   running the cap's worth of simulation and the dropped-tick count climbs by
///   however long the player was away.
/// * *Update but do not drain.* The accumulator saturates at the same cap, so
///   resuming runs the same burst in one frame. No better.
/// * *Update and drain.* The accumulator holds only the sub-tick remainder when
///   the game resumes, so the first live frame runs the one tick it is owed.
///   This one.
///
/// Draining also keeps `render_dt` real while paused, which is what the debug
/// overlay records — a pause that froze the clock would show the frame graph
/// flatlining at whatever it read when Escape was pressed.
pub fn run_ticks(clock: &mut crcbl_core::FrameClock, paused: bool, mut tick: impl FnMut()) -> u64 {
    if paused {
        while clock.consume_tick() {}
        return 0;
    }
    let mut ran = 0;
    while clock.consume_tick() {
        ran += 1;
        tick();
    }
    ran
}

/// Whether a heartbeat that beats every `every` ticks beats on tick `ticks`.
///
/// The cadence gate every sample's heartbeat had spelled for itself, and it is
/// one rule rather than one per sample: the **value** stays each sample's own
/// `HEARTBEAT_TICKS` — a second of simulated time at the default rate for most
/// of them, faster in `apps/sparks` and `apps/shard` because what they report
/// moves faster — and so does the line, which is the whole of what a sample's
/// heartbeat is about.
///
/// **Tick zero is a beat.** A fixture that has ticked nowhere logs its opening
/// reading, which is what a browser gate reads to tell a page that booted from
/// one that did not — `apps/alcove`'s `the_heartbeat_names_the_view_the_frame_draws`
/// rests on it. The samples whose counter reaches the heartbeat as a
/// `Stats` snapshot pair this with a `ticks == 0` guard of their own, because
/// for them a zero means the snapshot has not been taken yet rather than that
/// the run has just started.
#[must_use]
pub const fn heartbeat_due(ticks: u64, every: u64) -> bool {
    ticks.is_multiple_of(every)
}

/// Why a loop stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitReason {
    /// The frame budget ran out. The only way a headless run ends.
    FrameBudget,
    /// The window system asked the window to close and it was allowed to.
    CloseRequested,
    /// The window went away without asking.
    WindowDestroyed,
    /// A frame failed. The loop stopped, and teardown still ran.
    Failed,
    /// The debug console's `quit` command asked the run to stop.
    ///
    /// A reason of its own rather than [`CloseRequested`](Self::CloseRequested),
    /// which is the window system's ask: the window is still there and still
    /// needs destroying, and a summary that reported a typed `quit` as a title
    /// bar click would be describing something that did not happen.
    Quit,
}

impl ExitReason {
    /// Whether the window still exists and therefore still needs destroying.
    #[must_use]
    pub const fn window_survives(self) -> bool {
        !matches!(self, Self::CloseRequested | Self::WindowDestroyed)
    }
}

/// What one turn of a loop decided about the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Keep going.
    Continue,
    /// Stop, for this reason.
    Stop(ExitReason),
}
