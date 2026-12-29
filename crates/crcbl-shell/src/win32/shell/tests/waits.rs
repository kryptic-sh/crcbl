//! Wait, waker, and message-drain tests for the Win32 shell.

use core::time::Duration;
use std::time::Instant;

use super::super::super::ffi::{
    self,
    msg,
};
use super::super::{
    Wake,
    Win32Shell,
};
use super::desktop::shell;
use super::harness::{
    hwnd_of,
    window,
};
use crate::{
    Shell,
    ShellEvent,
};

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_short_timed_wait_is_not_rounded_up_to_the_clock_tick() {
    // The frame loop's windowed idle is a few milliseconds; the default
    // system clock tick is 15.6 ms. A wait that ends on the tick instead of
    // its timeout capped a windowed game near 64 frames a second, which is
    // what the high-resolution timer in `wait` is for.
    //
    // No window: a thread with none gets no desktop traffic, so the waits
    // end by their timeout and the median below is a measurement of the
    // timer rather than of the desktop's mood. Only timed-out waits count.
    const TIMEOUT: Duration = Duration::from_millis(4);
    /// Well under the default tick and well over a timer that works, so a
    /// busy machine does not fail it and a tick-bound wait always does.
    const CEILING: Duration = Duration::from_millis(10);
    const ATTEMPTS: usize = 40;
    /// Timed-out waits needed before the median means anything.
    const SAMPLES: usize = 10;

    let mut shell = shell();
    let mut slept: Vec<Duration> = (0..ATTEMPTS)
        .filter_map(|_| {
            let start = std::time::Instant::now();
            (shell.wait(Some(TIMEOUT)) == Wake::TimedOut).then(|| start.elapsed())
        })
        .collect();
    assert!(
        slept.len() >= SAMPLES,
        "only {} of {ATTEMPTS} waits timed out on a thread with no window, too few to measure",
        slept.len()
    );
    slept.sort_unstable();
    let median = slept[slept.len() / 2];
    assert!(
        median < CEILING,
        "a {TIMEOUT:?} wait slept a median of {median:?} over {} timed-out waits; a wait \
             rounded to the system clock tick sleeps about 15.6 ms",
        slept.len()
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_waker_ends_a_wait_from_another_thread_and_rings_coalesce() {
    // No window, for the reason the clock-tick test gives: a thread with none
    // gets no desktop traffic, so the waits below end by a ring or by their
    // timeout and `Wake` says which.
    const RING_AFTER: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(20);
    let mut shell = shell();
    let waker = shell.waker().expect("the Win32 backend has a waker");

    let ringer = waker.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(RING_AFTER);
        ringer.wake();
    });
    let woke = shell.wait(Some(LONG));
    thread.join().expect("the ringing thread");
    assert!(
        matches!(woke, Wake::Woken),
        "expected the ring, got {woke:?}"
    );

    // Rung with no wait running, three times: the next wait is woken, and the
    // one after it is not — the event is auto-reset, so three rings were one.
    for _ in 0..3 {
        waker.wake();
    }
    let first = shell.wait(Some(LONG));
    assert!(
        matches!(first, Wake::Woken),
        "expected the ring, got {first:?}"
    );
    let second = shell.wait(Some(RING_AFTER));
    assert!(
        matches!(second, Wake::TimedOut),
        "three rings ended a second wait: {second:?}"
    );
}

/// **An event the wait's own drain records ends the wait.** lyr's stuck
/// tooltip: the pointer left, the posted `WM_MOUSELEAVE` arrived just after a
/// pump, the drain at the top of the next wait dispatched it and recorded the
/// leave, and the wait then slept on with the event undelivered.
///
/// **A posted `WM_CLOSE` stands in for the leave**, because a leave posted by
/// hand races the system's own. Entering arms `TrackMouseEvent`, and with the
/// desktop's real cursor elsewhere the system soon posts a `WM_MOUSELEAVE` of
/// its own; when that one landed in the pump before the test's, the test's was
/// stale, the drain recorded nothing, and the wait woke on the next message
/// (CI, twice: `Wake::Message` after 136 µs and 48.9 µs). Every posted
/// `WM_CLOSE` is recorded, as `CloseRequested`, and nothing else posts one, so
/// the drain is the only thing that can have recorded it.
#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn an_event_the_waits_own_drain_records_ends_the_wait() {
    const LONG: Duration = Duration::from_secs(20);
    let mut shell = shell();
    let window = window(&mut shell);
    let hwnd = hwnd_of(&shell, window);
    shell.pump(&mut |_| {});

    // SAFETY: a message posted to this shell's own window, with the zero
    // parameters `winuser.h` documents for it. Posted, not sent, so it waits
    // in the queue for the drain rather than running here.
    let posted = unsafe { ffi::PostMessageW(hwnd, msg::CLOSE, 0, 0) };
    assert_ne!(posted, 0, "the close is posted");
    let start = Instant::now();
    let woke = shell.wait(Some(LONG));
    let waited = start.elapsed();
    assert_eq!(
        woke,
        Wake::Recorded,
        "the drain recorded the close, so the wait must not sleep (returned after {waited:?})"
    );
    let mut asked = false;
    shell.pump(&mut |event| {
        asked |= matches!(event, ShellEvent::CloseRequested { window: w } if w == window);
    });
    assert!(asked, "the next pump delivers the close request");
    shell.destroy_window(window).expect("destroy");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn wait_events_genuinely_blocks() {
    // What `EVENT_WAIT` claims, asserted as the *mechanism* it is rather
    // than as a duration. The first version of this measured three 50 ms
    // waits against a wall clock and failed on the runner at 47 ms with
    // nothing to say why — a wait that found a queued message, a wait that
    // failed outright, and a wait that never slept are all instant, and a
    // clock cannot tell them apart. `Wake` can.
    //
    // A window that has just been created and shown has messages waiting,
    // so the queue is drained to quiescence first: `Wake::Message` before
    // that point is correct behaviour and asserting against it would be
    // asserting that the drain does not work.
    //
    // Whether it reached quiescence is *reported* rather than asserted, and
    // that is this test's second correction — see below. On a runner where
    // the desktop delivers messages unbidden every few milliseconds, "the
    // queue went quiet" is a fact about the machine's mood.
    let mut shell = shell();
    let _window = window(&mut shell);
    let mut settled = false;
    for _ in 0..16 {
        shell.pump(&mut |_| {});
        if shell.wait(Some(Duration::from_millis(0))) == Wake::TimedOut {
            settled = true;
            break;
        }
    }

    // # The observable is "it slept", not "it reached the timeout"
    //
    // **This assertion has been wrong twice, in the same direction, and the
    // evidence for the current shape is worth keeping so nobody tightens it
    // back.** It first measured a wall clock and failed at 47 ms of a 50 ms
    // timeout. It then asked for `Wake::TimedOut` on at least one of five
    // attempts — and a `windows-latest` run printed all five:
    //
    // ```text
    // attempt 0: Message after  5.7433ms, queue 0x80008, message id 799
    // attempt 1: Message after 16.0896ms, queue 0x400040, message None
    // attempt 2: Message after 31.6668ms, queue 0x400040, message None
    // attempt 3: Message after   299.7µs, queue 0x80008, message id 96
    // attempt 4: Message after 10.9571ms, queue 0x20002, message id 512
    // ```
    //
    // 799 is `WM_DWMNCRENDERINGCHANGED` and 512 is `WM_MOUSEMOVE`: the
    // desktop is delivering compositor notifications and **real mouse
    // movement** to this window every few milliseconds. An idle window with a
    // drained queue does not exist there, and no amount of draining will make
    // one.
    //
    // Read those numbers again, though, because they also say the wait
    // *works*: four of the five blocked for between 5.7 ms and 31.7 ms before
    // something woke them. That is what blocking looks like on a busy
    // desktop. Only attempt 3, at 299 µs, returned to an already-full queue.
    //
    // So the assertion is now the thing that actually separates a blocking
    // wait from a no-op one. [`ShellCaps::EVENT_WAIT`] claims the call
    // *sleeps until something happens*; it never claimed the machine would go
    // quiet. A wait that does nothing returns in microseconds **every single
    // time** — five of those in a row is unmistakable and is what fails here.
    // A wait woken after milliseconds slept, whatever woke it.
    //
    // Every attempt carries its evidence, because two of the CI rounds spent
    // on this were settled only by the failure printing more than the last
    // one did. The queue word says what kind of message woke it; the `MSG`
    // beside it says which one — an id, an `hwnd` and two parameters, which
    // is a thing that can be looked up rather than guessed at. `None` there,
    // with a bit set, is the observation that identified `QS_SENDMESSAGE`;
    // see [`Win32Shell::wait`].
    const ATTEMPTS: usize = 5;
    const TIMEOUT: Duration = Duration::from_millis(50);
    // The full timeout, loose on the low side because Windows' timer
    // granularity is 15.6 ms. Only a `TimedOut` is held to it: a
    // `WAIT_TIMEOUT` that arrived instantly would mean the timeout was not
    // the one that was asked for, so it is not evidence of sleeping.
    const FLOOR: Duration = Duration::from_millis(40);
    // The line between "it slept and was woken" and "it never slept", drawn
    // between the two populations the run above measured: 299 µs for a return
    // to a full queue, 5.7 ms for the shortest genuine block. An order of
    // magnitude of clearance on each side, and no dependence on the desktop
    // being quiet.
    const BLOCKED: Duration = Duration::from_millis(2);

    let mut slept = false;
    let mut woken = Vec::new();
    for attempt in 0..ATTEMPTS {
        let start = Instant::now();
        let woke = shell.wait(Some(TIMEOUT));
        let waited = start.elapsed();
        woken.push(format!(
            "attempt {attempt}: {woke:?} after {waited:?}, queue {:#06x}, message {:?}",
            Win32Shell::queue_status(),
            Win32Shell::peek_pending()
        ));
        slept = match woke {
            Wake::TimedOut => waited >= FLOOR,
            // Woken early, which on a live desktop is the ordinary case —
            // but a wait has to have slept to be woken out of.
            _ => waited >= BLOCKED,
        };
        if slept {
            break;
        }
        // Whatever woke it is still in the queue; leaving it there would
        // wake the next attempt too.
        shell.pump(&mut |_| {});
    }
    assert!(
        slept,
        "every one of {ATTEMPTS} waits came back inside {BLOCKED:?} without reaching its \
             {TIMEOUT:?} timeout, so this backend's EVENT_WAIT never sleeps at all (the queue \
             {}): {woken:#?}",
        if settled {
            "was drained to quiescence first"
        } else {
            "never went quiet in 16 drain-and-check rounds, so a return to a full queue is \
                 expected — but not five in a row, each in microseconds"
        }
    );
}
