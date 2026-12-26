//! Driving a run: `GameLoop::drive`, budgets, teardown and exit.

use super::*;

/// **The heartbeat beats once a cadence, and tick zero is a beat.**
///
/// Both halves matter and each is one sample's behaviour: a gate that fired
/// every tick would flood a CI log and make every "the reading moved
/// between beats" claim in `web/tools/browser-e2e.mjs` meaningless, and a
/// gate that skipped zero would leave a fixture that has ticked nowhere
/// logging nothing at all.
#[test]
fn the_heartbeat_beats_once_a_cadence_and_zero_is_a_beat() {
    let beats: Vec<u64> = (0..121).filter(|tick| heartbeat_due(*tick, 60)).collect();
    assert_eq!(beats, [0, 60, 120]);
    assert_eq!(
        (0..30).filter(|tick| heartbeat_due(*tick, 15)).count(),
        2,
        "a faster cadence beats more often"
    );
}

/// A loop that stops or fails after a set number of frames, and can also
/// fail its teardown.
struct DrivenLoop {
    frames_left: u32,
    fail_frame: bool,
    fail_teardown: bool,
    torn_down: std::rc::Rc<std::cell::Cell<Option<ExitReason>>>,
}

#[derive(Debug, PartialEq, Eq)]
enum DrivenError {
    Frame,
    Teardown,
}

impl core::fmt::Display for DrivenError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl GameLoop for DrivenLoop {
    type Error = DrivenError;
    type Summary = u32;

    fn frame(&mut self) -> Result<Flow, Self::Error> {
        if self.frames_left == 0 {
            return if self.fail_frame {
                Err(DrivenError::Frame)
            } else {
                Ok(Flow::Stop(ExitReason::CloseRequested))
            };
        }
        self.frames_left -= 1;
        Ok(Flow::Continue)
    }

    fn finish(self, exit: ExitReason) -> Result<Self::Summary, Self::Error> {
        self.torn_down.set(Some(exit));
        if self.fail_teardown {
            return Err(DrivenError::Teardown);
        }
        Ok(0)
    }
}

/// **A frame error is what comes back, and teardown still runs.**
///
/// Both halves fail silently on their own. A driver that returned the
/// teardown error would replace the real cause with a consequence; one that
/// skipped teardown would leak a device and a window on every failed run.
#[test]
fn a_failed_frame_is_reported_and_the_loop_is_still_torn_down() {
    let torn_down = std::rc::Rc::new(std::cell::Cell::new(None));
    let error = drive(DrivenLoop {
        frames_left: 2,
        fail_frame: true,
        fail_teardown: true,
        torn_down: std::rc::Rc::clone(&torn_down),
    })
    .expect_err("the frame failed");

    assert_eq!(
        error,
        DrivenError::Frame,
        "the teardown error replaced the cause",
    );
    assert_eq!(
        torn_down.get(),
        Some(ExitReason::Failed),
        "a failed run must still release its device and window",
    );
}

/// **A clean stop tears down with the reason it stopped for.**
#[test]
fn a_loop_that_stops_cleanly_tears_down_with_its_own_reason() {
    let torn_down = std::rc::Rc::new(std::cell::Cell::new(None));
    drive(DrivenLoop {
        frames_left: 3,
        fail_frame: false,
        fail_teardown: false,
        torn_down: std::rc::Rc::clone(&torn_down),
    })
    .expect("a clean stop");
    assert_eq!(torn_down.get(), Some(ExitReason::CloseRequested));
}

/// **A swapchain that never presents fails the run instead of hanging it.**
///
/// The reason the reconfigure cap exists: `--frames N` counts *presented*
/// frames, so a surface that reconfigures forever would leave the budget
/// unreachable and the loop spinning with no error and no exit.
#[test]
fn a_surface_that_never_presents_gives_up_rather_than_spinning() {
    let mut budget = FrameBudget::new(Some(1));
    for i in 1..MAX_CONSECUTIVE_RECONFIGURES {
        budget
            .record::<core::convert::Infallible>(FrameOutcome::Reconfigured)
            .unwrap_or_else(|_| panic!("gave up after {i}, before the cap"));
    }
    let error = budget
        .record::<core::convert::Infallible>(FrameOutcome::Reconfigured)
        .expect_err("the cap was never reached");
    assert!(matches!(error, LoopError::NeverPresented), "{error}");
    assert!(
        !budget.is_spent(),
        "no frame ever presented, so none counted"
    );
}

/// **One presented frame clears the run**, so a resize storm that recovers
/// is not a failure.
#[test]
fn a_reconfigure_run_broken_by_a_present_starts_over() {
    let mut budget = FrameBudget::new(None);
    for _ in 0..MAX_CONSECUTIVE_RECONFIGURES - 1 {
        budget
            .record::<core::convert::Infallible>(FrameOutcome::Reconfigured)
            .expect("under the cap");
    }
    budget
        .record::<core::convert::Infallible>(FrameOutcome::Presented)
        .expect("a present is never a failure");
    assert_eq!(budget.presented(), 1);

    // The counter reset, so another near-full run is still fine.
    for _ in 0..MAX_CONSECUTIVE_RECONFIGURES - 1 {
        budget
            .record::<core::convert::Infallible>(FrameOutcome::Reconfigured)
            .expect("the run did not reset");
    }
}

/// **The budget counts presented frames, not attempts.**
#[test]
fn the_budget_is_spent_by_presented_frames_only() {
    let mut budget = FrameBudget::new(Some(2));
    assert!(!budget.is_spent());
    budget
        .record::<core::convert::Infallible>(FrameOutcome::Reconfigured)
        .expect("under the cap");
    assert!(!budget.is_spent(), "a reconfigure spent budget");
    for _ in 0..2 {
        budget
            .record::<core::convert::Infallible>(FrameOutcome::Presented)
            .expect("presenting never fails");
    }
    assert!(budget.is_spent());
}

/// **A focus loss releases every held key before it pauses.**
///
/// The half that matters: a game resuming while it still believes a key is
/// held flies into the wall until the player taps it again. Pausing without
/// releasing looks identical until someone actually holds a key over a
/// window switch.
#[test]
fn losing_focus_releases_what_was_held_before_pausing() {
    use crcbl_core::input::KeyCode;
    let mut held = vec![KeyCode::KeyA, KeyCode::KeyD];
    let mut paused = false;
    let mut released = Vec::new();

    lose_focus(&mut held, &mut paused, |key| released.push(key));

    assert_eq!(released, vec![KeyCode::KeyA, KeyCode::KeyD]);
    assert!(held.is_empty(), "the held list survived the focus loss");
    assert!(paused);

    // A second focus loss with nothing held changes nothing.
    lose_focus(&mut held, &mut paused, |_| panic!("nothing was held"));
    assert!(paused);
}

/// **A pause drains the accumulator instead of letting it fill.**
///
/// The whole reason `run_ticks` takes `paused` rather than the caller
/// skipping the call: a paused frame that stopped draining would bank the
/// pause and spend it in one burst on the frame the player resumes. Measured
/// as "the frame after a long pause runs the one tick it is owed, not a
/// catch-up storm".
#[test]
fn a_long_pause_costs_one_tick_on_resume_rather_than_a_burst() {
    let mut clock = crcbl_core::FrameClock::new(60);
    let step = Duration::from_nanos(1_000_000_000 / 60);
    let mut elapsed = Duration::ZERO;
    clock.update(elapsed);

    // Ten seconds of paused frames.
    for _ in 0..600 {
        elapsed += step;
        clock.update(elapsed);
        assert_eq!(run_ticks(&mut clock, true, || unreachable!()), 0);
    }

    // The first live frame.
    elapsed += step;
    clock.update(elapsed);
    let mut ran = 0;
    let count = run_ticks(&mut clock, false, || ran += 1);
    assert_eq!(count, 1, "resuming ran a catch-up burst of {count} ticks");
    assert_eq!(ran, 1, "the closure and the count disagree");
}

/// **The count is what actually ran, and the closure runs exactly that many
/// times.**
///
/// A frame long enough for several ticks must run several: anything stepped
/// once per frame instead has a speed proportional to the frame rate, which
/// a headless run — where a frame is pinned to exactly one tick — cannot
/// see.
#[test]
fn a_slow_frame_runs_every_tick_it_owes() {
    let mut clock = crcbl_core::FrameClock::new(60);
    clock.update(Duration::ZERO);
    // Four ticks' worth of wall time in one frame.
    clock.update(Duration::from_nanos(4 * 1_000_000_000 / 60));

    let mut ran = 0;
    let count = run_ticks(&mut clock, false, || ran += 1);
    assert_eq!(count, 4, "a four-tick frame ran {count}");
    assert_eq!(ran, 4);
}

/// A loop with nothing in it but the device, so [`drive`] stops for one
/// reason and there is only one reason it can be.
struct DeviceOnlyLoop {
    gpu: GpuContext,
    /// Frames actually attempted, shared with the test because `drive`
    /// consumes the loop and a failed run never reaches `finish`.
    frames: std::rc::Rc<std::cell::Cell<u64>>,
    stop_after: u64,
}

impl GameLoop for DeviceOnlyLoop {
    type Error = GpuError;
    type Summary = u64;

    fn frame(&mut self) -> Result<Flow, GpuError> {
        if self.frames.get() >= self.stop_after {
            return Ok(Flow::Stop(ExitReason::FrameBudget));
        }
        self.frames.set(self.frames.get() + 1);
        null_frame(&mut self.gpu)?;
        Ok(Flow::Continue)
    }

    fn finish(self, _exit: ExitReason) -> Result<u64, GpuError> {
        let frames = self.frames.get();
        self.gpu.destroy()?;
        Ok(frames)
    }
}

/// **The loop stops on a lost device — it does not spin, retry or heal.**
///
/// The end-to-end half of the decision above, through the native driver
/// rather than through one `GpuContext` call: the run ends after the frame
/// that hit the loss, with the driver's message, and with a budget it never
/// spent. The healthy run beside it is what proves the count could have
/// gone higher.
#[test]
fn a_lost_device_stops_the_driven_loop_with_an_error_naming_it() {
    const BUDGET: u64 = 4;

    let (mut shell, window, _recorder, gpu) = null_context("driven control", Pacing::Vsync);
    let frames = std::rc::Rc::new(std::cell::Cell::new(0));
    let ran = drive(DeviceOnlyLoop {
        gpu,
        frames: std::rc::Rc::clone(&frames),
        stop_after: BUDGET,
    })
    .expect("a healthy null device runs every frame it is given");
    assert_eq!(
        ran, BUDGET,
        "the fixture is able to run more than one frame"
    );
    assert_eq!(frames.get(), BUDGET);
    shell.destroy_window(window).expect("the window goes away");

    let (mut shell, window, recorder, gpu) = null_context("driven loss", Pacing::Vsync);
    recorder.lose_device("gpu hang: the driver reset the adapter");
    let frames = std::rc::Rc::new(std::cell::Cell::new(0));
    let error = drive(DeviceOnlyLoop {
        gpu,
        frames: std::rc::Rc::clone(&frames),
        stop_after: BUDGET,
    })
    .expect_err("a lost device is not something a loop drives through");
    assert!(
        matches!(
            error,
            GpuError::Surface(SurfaceError::Hal(HalError::DeviceLost(_)))
        ),
        "{error}"
    );
    assert!(
        error.to_string().contains("gpu hang"),
        "the loop stops with an error naming the loss: {error}"
    );
    assert_eq!(
        frames.get(),
        1,
        "it stopped on the frame that hit the loss, rather than retrying the other {}",
        BUDGET - 1
    );
    assert_eq!(
        reconfigures(&recorder),
        0,
        "and rebuilt nothing on the way out"
    );
    shell.destroy_window(window).expect("the window goes away");
}

/// **A loop handed suboptimal frames spends its whole budget**, rebuilding
/// once per suboptimal frame and presenting every one.
///
/// The driven half of `crcbl-app`'s
/// `a_suboptimal_frame_is_presented_and_then_the_swapchain_is_rebuilt`, so
/// the arm runs where it actually lives: inside a loop that has a budget
/// to spend and can therefore be seen failing to spend it.
/// `report_suboptimal_acquires` is *counted* rather than latched, so a loop
/// handed a few suboptimal frames rebuilds exactly that many times and then
/// runs out its budget. A latch would make this run reconfigure on every
/// frame until [`MAX_CONSECUTIVE_RECONFIGURES`] — a test that hangs where
/// it meant to fail — which is why the recorder counts.
#[test]
fn a_driven_loop_spends_its_budget_through_suboptimal_frames() {
    const BUDGET: u64 = 4;
    const SUBOPTIMAL: u32 = 2;

    let (mut shell, window, recorder, gpu) = null_context("driven suboptimal", Pacing::Vsync);
    recorder.report_suboptimal_acquires(SUBOPTIMAL);
    let frames = std::rc::Rc::new(std::cell::Cell::new(0));
    let ran = drive(DeviceOnlyLoop {
        gpu,
        frames: std::rc::Rc::clone(&frames),
        stop_after: BUDGET,
    })
    .expect("a swapchain the surface outgrew is not a run that failed");
    assert_eq!(
        ran, BUDGET,
        "the loop spent its whole budget rather than reconfiguring its way out of it"
    );
    assert_eq!(
        presents(&recorder),
        usize::try_from(BUDGET).expect("the budget fits a usize"),
        "and every frame reached the display, suboptimal or not"
    );
    assert_eq!(
        reconfigures(&recorder),
        usize::try_from(SUBOPTIMAL).expect("the injected count fits a usize"),
        "one rebuild per suboptimal frame, and none once the report ran out"
    );
    shell.destroy_window(window).expect("the window goes away");
}

/// **A loop whose display falls behind spends its whole budget**: every
/// frame whose pacing wait lapsed is still rendered and presented.
///
/// The driven half of `crcbl-app`'s
/// `a_timed_out_pacing_wait_still_renders_and_presents_the_frame`, so the
/// arm runs where it lives: inside a loop with a budget it can be seen
/// spending in full. The device is asked for
/// [`Features::PRESENT_FEEDBACK`] on an adapter built to have it, because
/// an injection on a device without it reaches nothing.
#[test]
fn a_driven_loop_spends_its_budget_through_late_presents() {
    use crcbl_hal::null::NullInstance;

    const BUDGET: u64 = 8;
    const TIMEOUTS: u32 = 2;

    let (mut shell, window, recorder, gpu) = null_context_with(
        NullInstance::gpu_driven().with_present_feedback(),
        "driven timed-out wait",
        Pacing::Vsync,
        Features::PRESENT_FEEDBACK,
    );
    recorder.report_present_wait_timeouts(TIMEOUTS);
    let frames = std::rc::Rc::new(std::cell::Cell::new(0));
    let ran = drive(DeviceOnlyLoop {
        gpu,
        frames: std::rc::Rc::clone(&frames),
        stop_after: BUDGET,
    })
    .expect("a compositor that fell behind is not a run that failed");
    assert_eq!(
        ran, BUDGET,
        "the loop spent its whole budget rather than stopping on a late display"
    );
    assert_eq!(
        timed_out_waits(&recorder),
        usize::try_from(TIMEOUTS).expect("the injected count fits a usize"),
        "both injected timeouts were spent by real waits, and no more were invented"
    );
    assert_eq!(
        presents(&recorder),
        usize::try_from(BUDGET).expect("the budget fits a usize"),
        "and every frame reached the display, waited-for or not"
    );
    assert_eq!(
        reconfigures(&recorder),
        0,
        "with nothing rebuilt on the way through"
    );
    shell.destroy_window(window).expect("the window goes away");
}

/// **The budget stops the run, and both halves of the summary agree.**
///
/// `run.ticks` is the loop's tally and `ticks_the_game_counted` is the
/// game's; they are counted in different places and a loop that dropped a
/// tick — or double-counted one — is what makes them disagree.
#[test]
fn the_frame_budget_stops_the_run_and_the_summary_reports_it() {
    let summary = drive(hosted(Some(3))).expect("the fake never fails");

    assert_eq!(summary.run.frames, 3, "the budget was not what stopped it");
    assert_eq!(summary.run.exit, ExitReason::FrameBudget);
    assert_eq!(
        summary.run.ticks, summary.ticks_the_game_counted,
        "the loop and the game disagree about how much simulation ran",
    );
    assert_eq!(summary.run.backend, crcbl_shell::ShellBackend::Headless);
}

/// **A game is told how its run ended, once, before its summary** — a
/// close the window system asked for, and a budget that ran out, each with
/// its own reason. What a save on close (`apps/towers`) stands on.
#[test]
fn the_game_hears_how_its_run_ended_once_before_its_summary() {
    let mut engine = hosted(None);
    let window = engine.window();
    engine.frame().expect("the fake never fails");
    engine
        .shell_mut()
        .request_close(window)
        .expect("the window is live");
    let flow = engine.frame().expect("the fake never fails");
    assert_eq!(flow, Flow::Stop(ExitReason::CloseRequested));
    let summary = engine.finish(ExitReason::CloseRequested).expect("teardown");
    assert_eq!(
        summary.exits_before_summary,
        [ExitReason::CloseRequested],
        "the game was not told its window closed, or was told twice"
    );

    let summary = drive(hosted(Some(3))).expect("the fake never fails");
    assert_eq!(summary.exits_before_summary, [ExitReason::FrameBudget]);
}
