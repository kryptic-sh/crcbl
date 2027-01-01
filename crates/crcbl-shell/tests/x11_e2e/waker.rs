//! What ends a `wait_events`: the waker and events already queued.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::WindowDesc;
use crcbl_shell::x11_test_support::MAX_EVENTS_PER_PUMP;

use super::harness::{
    Session,
    WAIT,
    desc,
};

/// A burst past the per-pump cap does not leave `wait_events` asleep on events
/// that have already been decoded.
///
/// The backend drains the *socket* into libxcb's own event queue and stops at
/// [`MAX_EVENTS_PER_PUMP`]. Everything over the cap is then sitting in that
/// queue behind a descriptor with nothing readable on it — so a `wait_events`
/// that polls only the connection sleeps for its whole timeout with events
/// waiting, and an editor idling at zero frames per second does not see them
/// until the user does something else.
///
/// The setup is the case that actually produces it, and the round trip in the
/// middle is load-bearing rather than decoration. libxcb reads the socket a
/// buffer at a time, so a burst on its own leaves the remainder *on the
/// socket*, where a poll finds it and the backend is never caught out — with
/// the round trip taken out, an unfixed backend passes this test. What fills
/// the queue instead is a reply being waited for: libxcb queues every event it
/// reads on the way to one, and `create_window` ends in a `GetGeometry`.
///
/// The second half is what makes the first half mean anything: once the queue
/// is empty the same wait *does* sleep, so the quick return above was the cap
/// being noticed rather than a display that is merely chatty.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_burst_past_the_pump_cap_does_not_leave_wait_events_asleep() {
    /// How far past the cap the burst goes. Anything over one is enough; this
    /// is wide enough that the arrival of an unrelated event cannot close the
    /// gap.
    const OVER_CAP: usize = 64;
    /// What a wait on a quiet descriptor costs. Long enough that a backend
    /// which sleeps through it cannot be mistaken for a slow runner.
    const SLEEP: Duration = Duration::from_secs(2);
    /// The control wait: short enough to keep the test quick, long enough to be
    /// far outside the cost of the call itself.
    const CONTROL: Duration = Duration::from_millis(400);

    let mut session = Session::open();
    let window = session.window(&desc("burst"));
    session.settle();
    let xid = session.xid(window);

    session.peer.burst(xid, MAX_EVENTS_PER_PUMP + OVER_CAP);
    let probe = session
        .shell
        .create_window(&WindowDesc {
            visible: false,
            ..desc("burst probe")
        })
        .expect("create_window");
    session.windows.push(probe);

    // Interprets the cap and leaves the rest in libxcb's queue, with nothing
    // left on the socket for a poll to find.
    session.pump();

    let started = Instant::now();
    session.shell.wait_events(Some(SLEEP));
    let waited = started.elapsed();
    assert!(
        waited < SLEEP / 4,
        "wait_events slept {waited:?} of {SLEEP:?} with more than a pump's \
         worth of events already decoded"
    );

    // And now the control. The remainder is interpreted, the display is quiet,
    // and the same call sleeps — which is what says the return above came from
    // the events that were pending and not from a descriptor that is readable
    // whatever happens.
    session.settle();
    let started = Instant::now();
    session.shell.wait_events(Some(CONTROL));
    let waited = started.elapsed();
    assert!(
        waited >= CONTROL / 2,
        "with nothing pending, wait_events returned after {waited:?} of \
         {CONTROL:?} — the quick return above proves nothing"
    );
}

/// How long the waking thread lets the wait settle before it rings.
const RING_AFTER: Duration = Duration::from_millis(50);

/// How long a wait sleeps to show the queue is quiet: one that sleeps it out
/// found nothing pending, so a quicker return after it is the ring's.
const QUIET: Duration = Duration::from_millis(100);

/// Pumps until a short wait sleeps out its timeout, so nothing queued ends the
/// next wait for reasons of its own.
fn settle(session: &mut Session) {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        session.pump();
        let start = Instant::now();
        session.shell.wait_events(Some(QUIET));
        if start.elapsed() >= QUIET {
            return;
        }
    }
    panic!(
        "the queue never went quiet in {WAIT:?}; events: {:?}",
        session.names()
    );
}

#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_waker_ends_a_wait_from_another_thread_and_rings_coalesce() {
    let mut session = Session::open();
    let waker = session.shell.waker().expect("X11 has a waker");

    settle(&mut session);
    let ringer = waker.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(RING_AFTER);
        ringer.wake();
    });
    let start = Instant::now();
    session.shell.wait_events(Some(WAIT));
    let slept = start.elapsed();
    thread.join().expect("the ringing thread");
    assert!(
        slept < WAIT / 2,
        "a ring from another thread did not end the wait: it slept {slept:?}"
    );

    // A ring with no wait running ends the next one, and many are one: the
    // wait after that sleeps out its timeout.
    settle(&mut session);
    for _ in 0..3 {
        waker.wake();
    }
    session.pump();
    let start = Instant::now();
    session.shell.wait_events(Some(WAIT));
    assert!(
        start.elapsed() < WAIT / 2,
        "a ring rung before the wait did not end it: it slept {:?}",
        start.elapsed()
    );
    let start = Instant::now();
    session.shell.wait_events(Some(QUIET));
    assert!(
        start.elapsed() >= QUIET / 2,
        "three rings ended more than one wait: the next returned after {:?}",
        start.elapsed()
    );
}
