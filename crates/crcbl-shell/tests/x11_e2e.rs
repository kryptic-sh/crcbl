//! The X11 backend against a real X server.
//!
//! Run with `crates/crcbl-shell/tests/run-x11-e2e.sh`, which starts a private
//! headless `Xvfb` and turns these on. They are gated twice — behind the
//! `x11-e2e` feature *and* `#[ignore]` — so that
//! `cargo nextest run --workspace --all-features` stays green on a machine with
//! no display, which is every CI runner except the one job that launches one.
//! The harness fails when the suite reports zero tests run, which is the
//! counter-measure to `docs/process.md`'s "silently skipped e2e" trap.
//!
//! # What these are for
//!
//! `HeadlessShell` is a *model* of a window system, and the Wayland backend is
//! a second implementation of the same seam. These tests are the only thing
//! that can tell us where either is wrong about X11, so they assert against the
//! P0.4 contract rather than against the backend's own idea of itself, and they
//! go through [`crcbl_shell::open_backend`] and `dyn Shell` — no backend type is
//! named anywhere in this suite, exactly as a consumer would have it.
//!
//! # What "no window manager" means here, and why that is the default
//!
//! Bare `Xvfb` has no window manager, and on X11 that is not a degenerate case
//! — it is a genuine configuration, and it changes more behaviour than anything
//! else on this platform. The suite asserts what it implies rather than working
//! around it: no aspect-hint enforcement, no server-side decorations, no
//! reparenting, no focus policy, and a fullscreen request that is *made* and
//! never *honoured*. Several tests in this suite exist specifically to pin that down,
//! because the same code under a window manager behaves differently and a test
//! that hid the difference would be testing nothing.
//!
//! `run-x11-e2e.sh` documents the split and can start a window manager with
//! `CRCBL_E2E_X11_WM`; the tests read [`Session::has_window_manager`] rather
//! than assuming either way.

#![cfg(all(desktop_unix, feature = "x11-e2e"))]

#[cfg(feature = "accesskit")]
use std::time::{
    Duration,
    Instant,
};

#[cfg(feature = "accesskit")]
use crcbl_shell::ShellCaps;

#[cfg(feature = "accesskit")]
use harness::{
    Session,
    WAIT,
    desc,
};

#[path = "x11_e2e/clipboard.rs"]
mod clipboard;
#[path = "x11_e2e/drag.rs"]
mod drag;
#[path = "x11_e2e/harness.rs"]
mod harness;
#[path = "x11_e2e/input.rs"]
mod input;
#[path = "x11_e2e/monitors.rs"]
mod monitors;
#[path = "x11_e2e/panels.rs"]
mod panels;
#[path = "x11_e2e/popups.rs"]
mod popups;
#[path = "x11_e2e/waker.rs"]
mod waker;
#[path = "x11_e2e/window.rs"]
mod window;

/// S14 on X11: the same reader as the Wayland suite's, over the same AT-SPI.
/// Xvfb has no session bus of its own, so this one is a private bus as well;
/// see [`atspi`].
#[cfg(feature = "accesskit")]
#[path = "support/atspi.rs"]
mod atspi;

#[cfg(feature = "accesskit")]
#[test]
#[ignore = "needs an X server and a private AT-SPI bus; run tests/run-x11-e2e.sh"]
fn a_reader_presses_the_button_and_reads_the_field() {
    let bus = atspi::private_bus();
    let mut session = Session::open();
    assert!(session.shell.caps().contains(ShellCaps::ACCESSIBILITY));
    let window = session.window(&desc(atspi::WINDOW_LABEL));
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
