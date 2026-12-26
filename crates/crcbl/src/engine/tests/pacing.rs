//! Frame limits, pacers and clocks.

use super::*;
use crcbl_hal::PresentMode;

/// A thousand a second is a millisecond a frame.
#[test]
fn the_default_limit_is_a_millisecond_a_frame() {
    assert_eq!(FrameLimit::DEFAULT_FPS, 1000);
    assert_eq!(
        FrameLimit::default().period(),
        Some(Duration::from_millis(1))
    );
    assert_eq!(
        FrameLimit::fps(60).period(),
        Some(Duration::from_nanos(16_666_666))
    );
    assert_eq!(FrameLimit::unlimited().period(), None);
}

/// Zero frames a second is "no limit", not a divide by zero.
#[test]
fn a_limit_of_zero_is_no_limit() {
    assert_eq!(FrameLimit::fps(0), FrameLimit::unlimited());
    assert_eq!(FrameLimit::fps(0).period(), None);

    let mut pacer = FramePacer::new(FrameLimit::fps(0));
    pacer.start(Duration::ZERO);
    assert_eq!(pacer.wait(Duration::ZERO), None, "and it waits for nothing");
}

/// The first frame of a run does not wait.
#[test]
fn the_first_frame_never_waits() {
    let pacer = FramePacer::new(FrameLimit::fps(100));
    assert_eq!(pacer.wait(Duration::from_secs(9)), None);
}

/// An early frame waits exactly the remainder of its period.
#[test]
fn an_early_frame_waits_out_the_rest_of_its_period() {
    let limit = FrameLimit::fps(100); // 10ms
    let period = limit.period().expect("100 is a limit");
    let started = Duration::from_millis(50);

    let mut pacer = FramePacer::new(limit);
    pacer.start(started);
    assert_eq!(
        pacer.wait(started),
        Some(period),
        "no time spent yet leaves the whole period"
    );
    assert_eq!(
        pacer.wait(started + Duration::from_millis(4)),
        Some(Duration::from_millis(6)),
        "4ms into a 10ms period leaves 6"
    );
    assert_eq!(
        pacer.wait(started + period),
        None,
        "exactly on the deadline is not early"
    );
}

/// **A constant lateness shifts the grid once and never accumulates.**
///
/// The bug this is the fix for, and the one assertion that tells the two
/// limiters apart: a sleep returns late by roughly the same amount every
/// time, and anchoring the next deadline to the frame that woke adds that
/// amount to *every* period. The whole run then finishes
/// `frames × overshoot` late instead of one overshoot late, which is a
/// request for one rate observably running at a lower one.
#[test]
fn a_constant_overshoot_shifts_the_grid_once_rather_than_every_frame() {
    const FRAMES: u32 = 240;
    /// A plausible `std::thread::sleep` overshoot, well inside a period.
    const OVERSHOOT: Duration = Duration::from_micros(70);

    let limit = FrameLimit::fps(144);
    let period = limit.period().expect("144 is a limit");
    let mut pacer = FramePacer::new(limit);

    let first = Duration::from_secs(3);
    pacer.start(first);
    let mut starts = vec![first];
    for _ in 1..FRAMES {
        let now = *starts.last().expect("the run has a first frame");
        // Wake `OVERSHOOT` past the deadline that was waited for, which is
        // what a real sleep does.
        let began = now + pacer.wait(now).expect("the frame is early") + OVERSHOOT;
        pacer.start(began);
        starts.push(began);
    }

    let gaps: Vec<Duration> = starts.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert_eq!(
        gaps[0],
        period + OVERSHOOT,
        "the first frame is the one that carries the lateness",
    );
    assert!(
        gaps[1..].iter().all(|gap| *gap == period),
        "a later frame paid the overshoot again: {gaps:?}",
    );
    assert_eq!(
        starts.last().copied().expect("the run has a last frame") - first,
        period * (FRAMES - 1) + OVERSHOOT,
        "a whole run is one overshoot late, not one per frame",
    );
}

/// **A lateness under a period is absorbed by the next frame's wait.**
#[test]
fn a_frame_less_than_a_period_late_is_caught_up_by_the_next() {
    let limit = FrameLimit::fps(100);
    let period = limit.period().expect("100 is a limit");
    let late = period / 4;

    let mut pacer = FramePacer::new(limit);
    let started = Duration::from_millis(50);
    pacer.start(started);

    let began = started + period + late;
    assert_eq!(pacer.wait(began), None, "past its deadline, so it runs");
    pacer.start(began);
    assert_eq!(
        pacer.wait(began),
        Some(period - late),
        "the next wait is short by exactly what the last frame was late by",
    );
}

/// **A stall of a whole period or more re-bases the grid.**
///
/// The failure this guards is a burst: a limiter that absorbed lateness
/// without bound would repay a second lost to a shader compile by running
/// frames back to back until it had caught up, which is the opposite of
/// what a limiter is for. So the frame after a stall runs at once — it is
/// already late — and the one after *that* waits a whole period.
#[test]
fn a_stall_of_a_whole_period_re_bases_the_grid() {
    let limit = FrameLimit::fps(100);
    let period = limit.period().expect("100 is a limit");

    let mut pacer = FramePacer::new(limit);
    let started = Duration::from_millis(50);
    pacer.start(started);

    let stalled = started + period * 5;
    assert_eq!(pacer.wait(stalled), None, "five periods late, so it runs");
    pacer.start(stalled);

    assert_eq!(
        pacer.wait(stalled),
        None,
        "the frame after the stall runs at once: the grid restarted from \
         where the loop actually is, not from where it was",
    );
    pacer.start(stalled);
    assert_eq!(
        pacer.wait(stalled),
        Some(period),
        "and the one after it waits a whole period rather than being one \
         of four frames repaying the stall",
    );
}

/// **No limit never waits, and forgets the deadline it was holding.**
#[test]
fn an_unlimited_pacer_never_waits_and_drops_its_deadline() {
    let mut pacer = FramePacer::new(FrameLimit::fps(100));
    let started = Duration::from_millis(50);
    pacer.start(started);
    assert!(
        pacer.wait(started).is_some(),
        "the fixture needs a deadline for the next line to drop",
    );

    pacer.set_limit(FrameLimit::unlimited());
    assert_eq!(pacer.limit(), FrameLimit::unlimited());
    pacer.start(started);
    assert_eq!(pacer.wait(started), None);
    assert_eq!(
        pacer.wait(Duration::ZERO),
        None,
        "and not at a time before the old deadline either, which is what a \
         deadline left in place would still be holding",
    );
}

/// **The browser's two cases, as arithmetic.**
///
/// `crate::web::App::frame` runs this same pacer over `performance.now()`
/// and skips the `requestAnimationFrame` ticks it is still holding a
/// deadline for, so what the page does is decided here and can be asserted
/// without a browser.
///
/// A cap at the display's rate must not thin the ticks, and that is not
/// free: a tick that arrives a little early is inside the slot the last
/// frame claimed and is dropped. It happens once — `start` takes the later
/// of the grid and now, so the grid settles behind the ticks and stays
/// there.
#[test]
fn a_browser_cap_at_the_display_rate_keeps_every_tick_and_a_lower_one_thins_them() {
    /// Long enough that a grid drifting against the ticks would have shown
    /// up as a second skip.
    const TICKS: usize = 600;
    /// A 60 Hz display's tick, which is not the truncated whole
    /// nanoseconds `FrameLimit::period` reports for the same rate.
    const DISPLAY_TICK: Duration = Duration::from_nanos(16_666_667);
    /// Deterministic timestamp jitter, in nanoseconds, cycled over the
    /// ticks. Signed: the negative entries are what puts a tick inside a
    /// claimed slot.
    const JITTER: [i64; 7] = [0, 300_000, -500_000, 120_000, -200_000, 450_000, -100_000];

    let mut pacer = FramePacer::new(FrameLimit::fps(60));
    let mut skipped = Vec::new();
    for tick in 0..TICKS {
        let nominal = DISPLAY_TICK * u32::try_from(tick).expect("the run is short");
        let jitter = JITTER[tick % JITTER.len()];
        let now = if jitter < 0 {
            nominal - Duration::from_nanos(jitter.unsigned_abs())
        } else {
            nominal + Duration::from_nanos(jitter.unsigned_abs())
        };
        if pacer.wait(now).is_some() {
            skipped.push(tick);
            continue;
        }
        pacer.start(now);
    }
    assert_eq!(
        skipped,
        vec![2],
        "a 60 fps cap on a 60 Hz display must cost one tick while the grid \
         settles behind them, and none after that",
    );

    // And a cap under the display's rate keeps the rate it was asked for,
    // rather than the nearest divisor of the refresh rate.
    let ticks_144 = FrameLimit::fps(144).period().expect("144 is a limit");
    let mut pacer = FramePacer::new(FrameLimit::fps(60));
    let mut ran = 0_u32;
    for tick in 0..144_u32 {
        let now = ticks_144 * tick;
        if pacer.wait(now).is_some() {
            continue;
        }
        pacer.start(now);
        ran += 1;
    }
    assert_eq!(
        ran, 60,
        "a 60 fps cap on a 144 Hz display must draw on 60 of one second's \
         ticks",
    );
}

/// A manual clock remembers a limit and is not paced by it.
///
/// Both halves matter and they pull in opposite directions. It has to
/// *hold* one, because the browser builds on a manual clock and the page is
/// what obeys the cap — a clock that answered "no limit" would leave
/// `--fps` unapplied there, which is what it used to do. It must not *wait*
/// on one: a manual clock has no wall clock to wait against, and a headless
/// run that quietly obeyed a limit would stop being deterministic and CI
/// would take a thousand times longer to say so.
#[test]
fn a_manual_clock_holds_a_limit_and_is_not_paced_by_it() {
    let mut clock = Clock::new(true);
    assert_eq!(clock.limit(), FrameLimit::default());

    clock.set_limit(FrameLimit::fps(1));
    assert_eq!(
        clock.limit(),
        FrameLimit::fps(1),
        "the browser reads this back to pace the page with",
    );

    // One frame a second is a period a paced clock could not possibly hide
    // inside the suite's runtime.
    let started = std::time::Instant::now();
    let first = clock.advance();
    let second = clock.advance();
    assert_eq!(
        second - first,
        HEADLESS_FRAME_STEP,
        "it still steps by exactly one frame",
    );
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "and it still steps at once: two frames at a one-a-second limit \
         took {:?}",
        started.elapsed(),
    );
}

/// A real clock starts at the default limit and takes a new one.
#[test]
fn a_real_clock_starts_limited_and_can_be_changed() {
    let mut clock = Clock::new(false);
    assert_eq!(clock.limit(), FrameLimit::default());

    clock.set_limit(FrameLimit::unlimited());
    assert_eq!(clock.limit(), FrameLimit::unlimited());

    clock.set_limit(FrameLimit::fps(30));
    assert_eq!(clock.limit(), FrameLimit::fps(30));
}

/// A ceiling only ever holds a limit down, and unlimited is the top of the
/// order rather than the bottom.
///
/// The pair that would break a `min` on [`FrameLimit::rate`]: zero is the
/// smallest `u32` and the largest limit, so a ceiling of unlimited must
/// leave a cap alone and a value of unlimited must take any ceiling there
/// is. Both directions, because each passes on its own for an
/// implementation that is wrong in the other.
#[test]
fn a_ceiling_holds_a_frame_limit_down_and_never_lifts_one() {
    let cap = FrameLimit::fps(60);
    assert_eq!(FrameLimit::fps(144).clamped_to(cap), cap);
    assert_eq!(FrameLimit::fps(30).clamped_to(cap), FrameLimit::fps(30));
    assert_eq!(cap.clamped_to(cap), cap);

    assert_eq!(FrameLimit::unlimited().clamped_to(cap), cap);
    assert_eq!(
        FrameLimit::fps(30).clamped_to(FrameLimit::unlimited()),
        FrameLimit::fps(30)
    );
    assert_eq!(
        FrameLimit::unlimited().clamped_to(FrameLimit::unlimited()),
        FrameLimit::unlimited()
    );
}

/// The rate survives the round trip, and says itself out loud.
///
/// [`FrameLimit`] stores the rate and derives the period precisely so that
/// the number a log prints is the number that was asked for: recovering 30
/// from a 33.333333 ms period is a division that rounds, and a run reporting
/// `29 fps` for a `--fps 30` would be a diagnostic that lies.
#[test]
fn a_frame_limit_reports_the_rate_it_was_asked_for() {
    for fps in [1, 30, 60, 144, 1000, FrameLimit::DEFAULT_FPS, u32::MAX] {
        let limit = FrameLimit::fps(fps);
        assert_eq!(limit.rate(), fps);
        assert_eq!(limit.to_string(), format!("{fps} fps"));
    }
    assert_eq!(FrameLimit::unlimited().rate(), 0);
    assert_eq!(FrameLimit::unlimited().to_string(), "unlimited");
    assert_eq!(FrameLimit::fps(0).to_string(), "unlimited");
    assert_eq!(FrameLimit::default().to_string(), "1000 fps");
}

/// **The loop applies [`LoopConfig::limit`] to the clock it was handed.**
///
/// The mechanism `--fps` arrives through, and one nothing else can observe:
/// a [`Loop::new`] that ignored the field would build an identical loop, run
/// identically in every headless test — where the clock is manual and takes
/// no limit at all — and only ever be wrong on a machine with a window.
#[test]
fn a_hosted_loop_takes_its_frame_limit_from_the_config_and_can_be_changed() {
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let mut engine: Loop<_, FakeGame> = Loop::new(
        Booted {
            shell: Box::new(shell),
            window,
            gpu: FakeGpu::at((640, 480)),
            // A *real* clock, because the limiter lives on that one: a
            // manual clock would report `None` however this went.
            clock_source: Clock::new(false),
            events: 0,
        },
        FakeGame::default(),
        LoopConfig {
            limit: FrameLimit::fps(30),
            ..hosted_config(None)
        },
    );
    assert_eq!(engine.clock_source().limit(), FrameLimit::fps(30));

    // And the settings-screen half: a game that offers an fps cap changes it
    // while the loop is running, not only when it is built.
    engine.clock_source_mut().set_limit(FrameLimit::unlimited());
    assert_eq!(
        engine.clock_source().limit(),
        FrameLimit::unlimited(),
        "a mid-run change did not reach the clock",
    );
}

/// **The player's `[engine.video] frame_limit` reaches the clock, and only
/// ever downward.**
///
/// Three directions off one fake, because each passes on its own for a
/// `Loop::new` that is wrong in the others: a ceiling under the game's
/// value must win, a ceiling over it must not raise it, and a file that
/// says nothing must leave it exactly where the command line put it. The
/// third is the one a naive `min` on the rate fails, since unlimited is
/// spelled zero.
///
/// This is the only place the loop's own application of `[engine.video]`
/// can be observed: a real bundle reads it from a `GpuContext`, which needs
/// a device no headless runner has.
#[test]
fn a_hosted_loop_holds_its_frame_limit_under_the_players_ceiling() {
    for (asked, ceiling, wanted) in [
        (
            FrameLimit::fps(144),
            FrameLimit::fps(60),
            FrameLimit::fps(60),
        ),
        (
            FrameLimit::fps(30),
            FrameLimit::fps(60),
            FrameLimit::fps(30),
        ),
        (
            FrameLimit::fps(144),
            FrameLimit::unlimited(),
            FrameLimit::fps(144),
        ),
    ] {
        let mut shell = crcbl_shell::HeadlessShell::new();
        let window = shell
            .create_window(&crcbl_shell::WindowDesc::default())
            .expect("headless always creates a window");
        let engine: Loop<_, FakeGame> = Loop::new(
            Booted {
                shell: Box::new(shell),
                window,
                gpu: FakeGpu::capped_at((640, 480), ceiling),
                clock_source: Clock::new(false),
                events: 0,
            },
            FakeGame::default(),
            LoopConfig {
                limit: asked,
                ..hosted_config(None)
            },
        );
        assert_eq!(
            engine.clock_source().limit(),
            wanted,
            "a game asking for {asked} under a ceiling of {ceiling}",
        );
    }
}

/// A settings row's change reaches the clock: the loop applies what
/// [`HostedGame::take_pending_frame_limit`] hands it on the frame the row
/// fired, and takes the request so a later frame does not re-apply it.
#[test]
fn the_loop_applies_a_games_pending_frame_limit_to_its_clock() {
    let mut shell = crcbl_shell::HeadlessShell::new();
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let mut engine: Loop<_, FakeGame> = Loop::new(
        Booted {
            shell: Box::new(shell),
            window,
            gpu: FakeGpu::at((640, 480)),
            clock_source: Clock::new(false),
            events: 0,
        },
        FakeGame::default(),
        hosted_config(None),
    );
    // The settings screen asks for a new cap on this frame.
    engine.game_mut().pending_limit = Some(FrameLimit::fps(30));
    engine.frame().expect("a frame");
    assert_eq!(
        engine.clock_source().limit(),
        FrameLimit::fps(30),
        "the taken request did not reach the clock",
    );
    assert_eq!(
        engine.game().pending_limit,
        None,
        "the request was taken, not left for the next frame",
    );
    engine.finish(ExitReason::FrameBudget).expect("teardown");
}

/// The limiter actually holds a real clock back.
///
/// One of the two tests here that spend wall time, and one of the two that
/// observe the *mechanism* rather than the arithmetic: every other limiter
/// test asks [`FramePacer`] what it would do, which passes identically
/// whether [`Clock::advance`] consults it or ignores it.
///
/// Asserts a lower bound only. A limiter can slow a loop and can never
/// speed one up, so "at least the period" is the whole promise — an upper
/// bound would be a test of this machine's scheduler.
#[test]
fn a_limited_real_clock_holds_the_next_frame_back() {
    /// Long enough to be unmistakable against scheduler noise, short
    /// enough that the suite does not notice: two frames of it.
    const PERIOD: Duration = Duration::from_millis(20);

    let mut clock = Clock::new(false);
    clock.set_limit(FrameLimit::fps(50)); // 20ms

    let first = clock.advance();
    let second = clock.advance();
    assert!(
        second - first >= PERIOD,
        "the second frame started {:?} after the first, which is less than \
         the {PERIOD:?} the limit asks for — advance() is not waiting",
        second - first
    );

    let mut unlimited = Clock::new(false);
    unlimited.set_limit(FrameLimit::unlimited());
    let first = unlimited.advance();
    let second = unlimited.advance();
    assert!(
        second - first < PERIOD,
        "an unlimited clock waited {:?}, so something is pacing it that \
         should not be",
        second - first
    );
}

/// **A clock offers an idle only up to its next deadline.**
///
/// The bound [`Loop::frame`] hands to [`Shell::wait_events`]: a wait that
/// ran past the deadline would make the frame late however the limiter
/// then paced it, and one offered with no limit, before the first frame or
/// after the deadline is time added to a frame that may already start.
#[test]
fn a_clocks_idle_ends_at_its_next_deadline() {
    let mut clock = Clock::new(false);
    clock.set_limit(FrameLimit::fps(50)); // 20ms
    let period = FrameLimit::fps(50).period().expect("50 is a limit");
    assert_eq!(clock.idle(), None, "no frame has started, so none may wait");
    clock.advance();
    let idle = clock
        .idle()
        .expect("the next deadline is a whole period away, so there is time to idle");
    assert!(
        idle < period,
        "offered {idle:?} of idle, more than the {period:?} to the next deadline",
    );

    // Past the deadline: the frame is due, and idling would only delay it.
    let mut due = Clock::new(false);
    due.set_limit(FrameLimit::fps(1000)); // 1ms
    due.advance();
    std::thread::sleep(Duration::from_millis(2));
    assert_eq!(due.idle(), None, "the deadline has passed");

    let mut unlimited = Clock::new(false);
    unlimited.set_limit(FrameLimit::unlimited());
    unlimited.advance();
    assert_eq!(
        unlimited.idle(),
        None,
        "no limit means no deadline to idle to"
    );

    let mut manual = Clock::manual(HEADLESS_FRAME_STEP);
    manual.advance();
    assert_eq!(manual.idle(), None, "a manual clock never waits");
}

/// **A windowed loop does not idle while nothing asks it to.**
///
/// The defect this guards: [`Loop::frame`] used to hand a fixed
/// [`WINDOWED_IDLE`] to [`Shell::wait_events`] on every windowed frame,
/// and on Win32 and X11 only input ends that wait early — so a rendering
/// game paid all of it on top of every frame. Observed through the headless
/// shell's own count of waits, which that fixed idle raised once a frame.
///
/// With a limit the idle is still taken, up to the deadline, so input can
/// arrive during time the limiter would have slept anyway. Two frames: the
/// first has no deadline behind it, the second has a whole period ahead.
#[test]
fn a_windowed_loop_idles_only_until_its_frame_limiters_deadline() {
    for (limit, frames, waits) in [(FrameLimit::unlimited(), 5, 0), (FrameLimit::fps(50), 2, 1)] {
        let mut shell = crcbl_shell::HeadlessShell::new();
        let window = shell
            .create_window(&crcbl_shell::WindowDesc::default())
            .expect("headless always creates a window");
        let mut engine: Loop<_, FakeGame> = Loop::new(
            Booted {
                shell: Box::new(shell),
                window,
                gpu: FakeGpu::at((640, 480)),
                // Real, because the limiter's deadline lives on that one.
                clock_source: Clock::new(false),
                events: 0,
            },
            FakeGame::default(),
            LoopConfig {
                windowed: true,
                limit,
                ..hosted_config(None)
            },
        );
        for _ in 0..frames {
            engine.frame().expect("a frame");
        }
        assert_eq!(
            engine.shell_mut().wait_count(),
            waits,
            "{frames} windowed frames at {limit} waited on the shell a \
             different number of times than the limiter's deadlines allow",
        );
        engine.finish(ExitReason::FrameBudget).expect("teardown");
    }
}

/// **A run of frames is never faster than the cap.**
///
/// The rate claim proper belongs to
/// [`a_constant_overshoot_shifts_the_grid_once_rather_than_every_frame`],
/// which can assert it exactly. What that one cannot see is whether
/// [`Clock::advance`] waits the way the grid says — and in particular
/// whether cutting the sleep short by the learned slack and spinning out
/// the rest ever lands a frame *early*, which is the failure the whole
/// sleep-short-and-spin arrangement could introduce and which no amount of
/// arithmetic would catch.
///
/// A lower bound only, and deliberately: CI runners are loaded and macOS
/// sleeps late, so an upper bound here would be a test of the runner's
/// scheduler. Sized so the whole thing costs the suite well under a second.
#[test]
fn a_run_of_limited_frames_is_never_faster_than_the_cap() {
    const FRAMES: u32 = 40;
    const LIMIT: FrameLimit = FrameLimit::fps(200);

    let mut clock = Clock::new(false);
    clock.set_limit(LIMIT);
    let period = LIMIT.period().expect("200 is a limit");

    let first = clock.advance();
    let mut last = first;
    for _ in 1..FRAMES {
        last = clock.advance();
    }

    // `FRAMES - 1` intervals between `FRAMES` starts. The first `advance`
    // has no deadline to wait for and is not one of them.
    let floor = period * (FRAMES - 1);
    assert!(
        last - first >= floor,
        "{FRAMES} frames at {LIMIT} took {:?}, which is under the {floor:?} \
         the cap asks for — the spin is landing frames early",
        last - first,
    );
}

/// Every pacing choice ends in a mode the surface must support.
///
/// `choose_present_mode` walks the list and falls back to `Fifo` if nothing
/// matches, so a list that omitted it would still work — but only by
/// accident, and a caller reading the list would not know the last entry
/// was the guaranteed one. Fifo is the only mode Vulkan requires and the
/// only one WebGPU has.
#[test]
fn every_pacing_ends_in_the_mode_that_always_exists() {
    for pacing in [Pacing::Auto, Pacing::Vsync, Pacing::Adaptive, Pacing::Off] {
        let modes = pacing.preferences();
        assert!(!modes.is_empty(), "{pacing:?} offers no mode at all");
        assert_eq!(
            modes.last(),
            Some(&PresentMode::Fifo),
            "{pacing:?} does not end in Fifo, so a surface offering only \
             Fifo would be matched by luck rather than by the list"
        );
    }
}

/// The four pacings are four different requests.
///
/// Vsync asks for exactly one mode — it is the one case where a fallback
/// would silently give the caller the opposite of what they asked for. Auto
/// asks for the same one, because the swapchain it opens really is a vsync
/// swapchain; what makes it a different request is the resolution after the
/// first present, which
/// `auto_is_the_only_pacing_the_display_can_change` covers.
#[test]
fn vsync_asks_for_vsync_and_nothing_else() {
    assert_eq!(Pacing::Vsync.preferences(), &[PresentMode::Fifo]);
    assert_eq!(Pacing::Auto.preferences(), &[PresentMode::Fifo]);
    assert_eq!(Pacing::default(), Pacing::Auto);

    assert_eq!(
        Pacing::Adaptive.preferences().first(),
        Some(&PresentMode::FifoRelaxed),
        "adaptive prefers the mode that tears only when late"
    );
    assert_eq!(
        Pacing::Off.preferences().first(),
        Some(&PresentMode::Mailbox),
        "off prefers the untorn uncapped mode before the torn one"
    );
}

/// Every pacing has a name a command line can spell, and nothing else does.
///
/// The `vrr` case is the one worth pinning: it is the word a player knows,
/// it is **not** the word this enum uses, and a parser that quietly accepted
/// it would leave `--pacing vrr` meaning `adaptive` here and nothing
/// anywhere else. Rejected, and `crcbl::args` names the alternative.
#[test]
fn every_pacing_has_a_name_and_only_its_own() {
    for (name, pacing) in [
        ("auto", Pacing::Auto),
        ("vsync", Pacing::Vsync),
        ("adaptive", Pacing::Adaptive),
        ("off", Pacing::Off),
    ] {
        assert_eq!(Pacing::from_name(name), Some(pacing));
        assert_eq!(
            Pacing::from_name(&format!(" {} ", name.to_uppercase())),
            Some(pacing),
            "trimmed and case-folded, like --backend",
        );
    }
    for name in ["vrr", "freesync", "g-sync", "fifo", "on", "none", ""] {
        assert_eq!(Pacing::from_name(name), None, "{name} is not a pacing");
    }
}

#[test]
fn a_headless_clock_advances_by_exactly_one_frame_step() {
    let mut clock = Clock::new(true);
    assert_eq!(clock.elapsed(), Duration::ZERO);
    assert_eq!(clock.advance(), HEADLESS_FRAME_STEP);
    assert_eq!(clock.advance(), HEADLESS_FRAME_STEP * 2);
}

#[test]
fn a_manual_clock_takes_any_frame_rate() {
    let step = Duration::from_nanos(1_000_000_000 / 240);
    let mut clock = Clock::manual(step);
    for i in 1..=240u32 {
        assert_eq!(clock.advance(), step * i);
    }
}

#[test]
fn a_real_clock_only_moves_forward() {
    let mut clock = Clock::new(false);
    let first = clock.advance();
    let second = clock.advance();
    assert!(second >= first);
}

/// The start of the frame-limit line [`RealClock::set_limit`] writes — the
/// prefix `crates/crcbl-shell/tests/run-wayland-e2e.sh` greps for.
const FRAME_LIMIT_LINE: &str = "engine: the frame limit is ";

fn is_frame_limit_line(record: &crcbl_core::log::CapturedRecord) -> bool {
    record.message.starts_with(FRAME_LIMIT_LINE)
}

/// **What is capping the loop is only ever said here**, and until now the
/// only thing reading it was an e2e script that needs a Wayland compositor,
/// so on every other machine the line could have been deleted with the suite
/// staying green.
///
/// Three claims in one test because they are three parts of one behaviour:
/// constructing a real clock is not news, setting a limit is, and a manual
/// clock has no limiter to report. The middle one is also this test's
/// anti-vacuity anchor — a capture that saw nothing at all would fail it,
/// which is what keeps the two silences from passing on an empty buffer.
#[test]
fn only_a_real_clock_says_what_is_capping_it() {
    let logs = crcbl_core::log::capture();
    let mut clock = Clock::new(false);
    assert!(
        !logs.records().iter().any(is_frame_limit_line),
        "constructing a clock at the default limit is not news: {:?}",
        logs.records()
    );

    clock.set_limit(FrameLimit::fps(30));
    clock.set_limit(FrameLimit::unlimited());
    let records = logs.records();
    let said: Vec<_> = records.iter().filter(|r| is_frame_limit_line(r)).collect();
    assert_eq!(said.len(), 2, "one line per call: {records:?}");
    assert!(said.iter().all(|record| record.level == log::Level::Info));
    assert_eq!(said[0].message, "engine: the frame limit is 30 fps");
    assert_eq!(
        said[1].message, "engine: the frame limit is unlimited",
        "no limit is a limit worth reporting, not a silence",
    );

    // A headless run is stepped by its caller and never waits, so there is
    // nothing to obey and nothing to say.
    let mut headless = Clock::new(true);
    headless.set_limit(FrameLimit::fps(30));
    assert_eq!(
        headless.limit(),
        FrameLimit::fps(30),
        "the limit is held even though nothing here waits on it",
    );
    assert_eq!(
        logs.records()
            .iter()
            .filter(|r| is_frame_limit_line(r))
            .count(),
        said.len(),
        "the manual clock added a line: {:?}",
        logs.records()
    );
}
