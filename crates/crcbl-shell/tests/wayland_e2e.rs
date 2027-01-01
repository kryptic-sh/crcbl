//! The Wayland backend against a real compositor.
//!
//! Run with `crates/crcbl-shell/tests/run-wayland-e2e.sh`, which starts a
//! private headless sway and turns these on. They are gated twice — behind the
//! `wayland-e2e` feature *and* `#[ignore]` — so that
//! `cargo nextest run --workspace --all-features` stays green on a machine with
//! no compositor, which is every CI runner except the one job that launches one.
//! The harness fails when the suite reports zero tests run, which is the
//! counter-measure to `docs/process.md`'s "silently skipped e2e" trap.
//!
//! # What these are for
//!
//! `HeadlessShell` is a *model* of a compositor. These tests are the only thing
//! that can tell us where the model is wrong, so they assert against the P0.4
//! contract rather than against the backend's own idea of itself, and they go
//! through [`crcbl_shell::open_backend`] and `dyn Shell` — no backend type is
//! named anywhere in this suite, exactly as a consumer would have it.

#![cfg(all(desktop_unix, feature = "wayland-e2e"))]

use std::time::{
    Duration,
    Instant,
};

#[cfg(feature = "accesskit")]
use crcbl_shell::{
    LogicalSize,
    ShellCaps,
};

#[cfg(feature = "accesskit")]
use harness::desc;
use harness::{
    LAYOUT_SIZE,
    Session,
    WAIT,
    evdev,
};

#[path = "wayland_e2e/clipboard.rs"]
mod clipboard;
#[path = "wayland_e2e/harness.rs"]
mod harness;
#[path = "wayland_e2e/input.rs"]
mod input;
#[path = "wayland_e2e/panels.rs"]
mod panels;
#[path = "wayland_e2e/popups.rs"]
mod popups;
#[path = "wayland_e2e/window.rs"]
mod window;

/// **An event someone else read off the socket is not left waiting behind a
/// sleep.** Mesa's Vulkan WSI reads the shared display during a present, which
/// moves the shell's own pending events into libwayland's queue without
/// dispatching them; the next `wait_events` then has events in hand and a quiet
/// socket. It slept the whole timeout there, so a press reached `pump` only
/// with the next socket activity, up to a second late (lyr, on Hyprland).
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_event_already_read_off_the_socket_ends_the_wait() {
    /// Far longer than any wait that found its events at once can take.
    const LONG_WAIT: Duration = Duration::from_secs(3);
    /// What "at once" may cost, scheduler noise included.
    const PROMPT: Duration = Duration::from_millis(500);

    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e read elsewhere");
    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });
    session.take_names();

    input.button(evdev::BTN_LEFT, true);
    // Read what arrives into the queue the way the WSI would, dispatching
    // nothing, then wait: every wait here follows a read that found events, so
    // each has events in hand and must end at once. A motion still in flight
    // can arrive before the press, hence the loop until the press is out.
    let deadline = Instant::now() + WAIT;
    while !session.names().contains(&"Button") {
        assert!(
            Instant::now() < deadline,
            "the press never reached the shell"
        );
        if !crcbl_shell::wayland_test_support::read_without_dispatching(&*session.shell, window, 50)
            .expect("read")
        {
            continue;
        }
        let started = Instant::now();
        session.shell.wait_events(Some(LONG_WAIT));
        let waited = started.elapsed();
        assert!(
            waited < PROMPT,
            "wait_events held events it already had for {waited:?} of its {LONG_WAIT:?}"
        );
        session.pump();
    }

    input.button(evdev::BTN_LEFT, false);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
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
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_waker_ends_a_wait_from_another_thread_and_rings_coalesce() {
    let mut session = Session::open();
    let waker = session.shell.waker().expect("Wayland has a waker");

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

/// S14 on Wayland: a window's tree read and acted on over AT-SPI, the way Orca
/// would; see [`atspi`] for the reader and why it needs a private bus.
#[cfg(feature = "accesskit")]
#[path = "support/atspi.rs"]
mod atspi;

#[cfg(feature = "accesskit")]
#[test]
#[ignore = "needs a Wayland compositor and a private AT-SPI bus; run tests/run-wayland-e2e.sh"]
fn a_reader_presses_the_button_and_reads_the_field() {
    let bus = atspi::private_bus();
    let mut session = Session::open();
    assert!(session.shell.caps().contains(ShellCaps::ACCESSIBILITY));
    let window = session.create_mapped(&desc(atspi::WINDOW_LABEL, LogicalSize::new(320.0, 200.0)));
    let address = atspi::enable(&bus);
    session.pump_until("the reader's activation", |session| {
        session
            .events
            .iter()
            .any(|event| atspi::is_activation(event, window))
    });
    session
        .shell
        .update_accessibility(window, atspi::tree())
        .expect("a live window");
    let deadline = Instant::now() + WAIT;
    while let Err(error) = atspi::press_the_button(&address) {
        assert!(
            Instant::now() < deadline,
            "the reader never pressed: {error}"
        );
        session.pump();
        session.shell.wait_events(Some(Duration::from_millis(50)));
    }
    session.pump_until("the press as an action request", |session| {
        session
            .events
            .iter()
            .any(|event| atspi::is_press(event, window))
    });
    let deadline = Instant::now() + WAIT;
    let field = loop {
        match atspi::read_the_field(&address) {
            Ok(field) => break field,
            Err(error) => assert!(
                Instant::now() < deadline,
                "the reader never read the field: {error}"
            ),
        }
        session.pump();
        session.shell.wait_events(Some(Duration::from_millis(50)));
    };
    assert_eq!(
        field,
        (atspi::FIELD_TEXT.to_owned(), atspi::FIELD_CARET),
        "the reader hears the field's text, its caret in characters"
    );
    session.shell.destroy_window(window).expect("destroy");
}
