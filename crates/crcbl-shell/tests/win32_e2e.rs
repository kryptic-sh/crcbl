//! The Win32 backend against a real Windows desktop.
//!
//! Run with `crates/crcbl-shell/tests/run-win32-e2e.ps1`, which turns these on
//! and fails when the suite reports zero tests run — `docs/process.md`
//! calls a silently-skipped e2e job a known trap, and this is the
//! counter-measure. Like the Wayland and X11 suites they are gated twice, behind
//! the `win32-e2e` feature *and* `#[ignore]`, so that
//! `cargo nextest run --workspace --all-features` stays green everywhere else.
//!
//! # What these are for, over the suite that already exists
//!
//! `crcbl-shell`'s in-crate Windows tests reach the **real** window procedure
//! with `SendMessageW`, against the real cached keyboard state, the real
//! `MapVirtualKeyW`, the real `DragQueryFileW`. What they cannot reach is
//! anything that happens *between* processes or *in* the message queue, and that
//! is the whole of what is here:
//!
//! * **Input as a real message stream.** `SendInput` injects into the session's
//!   input stream and the stream follows the foreground window, so the sender
//!   has to be somewhere else — `tests/bin/send_input_win32.rs`, the Windows
//!   counterpart of the two Linux key senders. A message that arrives this way
//!   was posted, queued, translated and dispatched; one sent with `SendMessageW`
//!   was none of those things. The first run of this suite is what found
//!   `TranslateMessage` missing from the pump.
//! * **Mode flips and resize storms through the seam**, with the *system's* idea
//!   of the window rectangle as the judge rather than the backend's.
//! * **Monitors, DPI and focus** against the desktop the runner actually has.
//! * **A clipboard round trip between two processes**, which is the only
//!   arrangement that can tell "the window station has the bytes" from "the
//!   shell answered its own read out of a cache".
//!
//! Every test goes through [`crcbl_shell::open_backend`] and `dyn Shell`; no
//! backend type is named anywhere in this suite, exactly as a consumer would
//! have it.
//!
//! # What is deliberately not here
//!
//! **The sample-level pass.** The Linux suites drive a running game and press
//! F11 at it. What is missing is that suite, not a renderer to run it against:
//! `windows-latest` has had one since 2026-08-10, when CI began registering a
//! lavapipe ICD, and the `windows` job's D3D12 steps present through a real
//! `HWND` on WARP. It is recorded in
//! `docs/backlog/shell-platform-coverage.md` as the gap it is rather than
//! approximated here.
//!
//! Also absent: a **real** drag and drop (the shell allocates the `HDROP` in
//! the target's own context, so no test process can hand one over) and
//! multi-monitor behaviour (the runner has one display). The input-method test
//! needs a language the runner does not ship, so only the weekly `win32-ime`
//! job runs it.
//!
//! # Three facts about the runner that shaped every test in this suite
//!
//! * **The desktop is 1024×768.** Anything that assumes a default-sized window
//!   fits on it is wrong there, which is why the windows here are small and why
//!   nothing compares a clip rectangle against an unclamped client area.
//! * **The desktop is not idle.** A real cursor sits over the window, messages
//!   arrive that this process did not cause, and the foreground is something
//!   before this suite asks for it. Three CI round trips were spent learning
//!   that one assertion at a time, so no test assumes its own event is the first
//!   one, and every wait is a poll with a deadline.
//! * **The foreground is locked, and asking for it politely does not work.**
//!   `SetForegroundWindow` is granted to a process that already has the
//!   foreground or received the last input event, and under `nextest` every test
//!   is a fresh process that has neither. The first run of this suite lost three
//!   tests to twenty seconds each of being refused by the job's own console
//!   window. What defeats it is in [`desktop::take_foreground`], it is in this
//!   harness rather than in the backend, and that placement is argued there.
//!
//! # Nothing here has been run
//!
//! This suite was written on Linux, where it does not compile and cannot
//! execute. Every claim it makes about Windows is unverified until the runner
//! reports; the failure messages are written on that assumption, and carry the
//! queue word, the rectangle, the foreground handle and the helper's own output
//! rather than a duration.

#![cfg(all(target_os = "windows", feature = "win32-e2e"))]

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::{
    Shell,
    ShellEvent,
};

use harness::{
    Session,
    WAIT,
};

#[path = "win32_e2e/clipboard.rs"]
mod clipboard;
#[path = "win32_e2e/desktop.rs"]
mod desktop;
#[path = "win32_e2e/harness.rs"]
mod harness;
#[path = "win32_e2e/input.rs"]
mod input;
#[path = "win32_e2e/window.rs"]
mod window;

// `Witnessed` is read only by a `nested` row, and the only ones here are
// `CompositionForm`'s, which is behind the input-method feature.
#[cfg_attr(not(feature = "win32-ime-e2e"), allow(dead_code))]
#[path = "../src/win32/sdk_witness.rs"]
mod sdk_witness;

/// The structures [`desktop`] declares against the `windows` crate's
/// declarations of them; see `sdk_witness` for the rows. Not `#[ignore]`d:
/// they open nothing, and only read two sets of types.
mod sdk_layout {
    #[cfg(feature = "win32-ime-e2e")]
    use super::desktop::CompositionForm;
    use super::desktop::{
        Point,
        Rect,
    };
    use super::sdk_witness::{
        Witnessed,
        witness,
    };
    use windows::Win32::Foundation::{
        POINT,
        RECT,
    };
    #[cfg(feature = "win32-ime-e2e")]
    use windows::Win32::UI::Input::Ime::COMPOSITIONFORM;

    witness!(point_matches_the_sdk: struct Point => POINT {
        x: is x;
        y: is y;
    });
    witness!(rect_matches_the_sdk: struct Rect => RECT {
        left: is left;
        top: is top;
        right: is right;
        bottom: is bottom;
    });
    #[cfg(feature = "win32-ime-e2e")]
    witness!(composition_form_matches_the_sdk: struct CompositionForm => COMPOSITIONFORM {
        style: is dwStyle;
        position: nested ptCurrentPos;
        area: nested rcArea;
    });
}

// ---------------------------------------------------------------------------
// A long load on the window's thread
// ---------------------------------------------------------------------------

/// Holds the window's thread for up to `span` — a load — taking a
/// [`Shell::keep_alive`] turn every `every` when that is `Some`, while another
/// thread asks the desktop whether the window is hung.
///
/// Returns how far into the load the desktop first said so, and stops there;
/// `None` means it never did. The load sleeps rather than spins: what the
/// desktop times is how long the thread has gone without asking for a message,
/// and a sleeping thread asks for none, exactly like a busy one.
fn load(
    shell: &mut dyn Shell,
    hwnd: desktop::Handle,
    span: Duration,
    every: Option<Duration>,
) -> Option<Duration> {
    use std::sync::atomic::{
        AtomicBool,
        Ordering,
    };

    /// How often the observer asks, and how finely the load is sliced.
    const TURN: Duration = Duration::from_millis(20);

    let address = hwnd.expose_provenance();
    let hung = AtomicBool::new(false);
    let done = AtomicBool::new(false);
    let started = Instant::now();
    std::thread::scope(|scope| {
        let observer = scope.spawn(|| {
            while !done.load(Ordering::Acquire) {
                if desktop::is_hung(address) {
                    hung.store(true, Ordering::Release);
                    return Some(started.elapsed());
                }
                std::thread::sleep(TURN);
            }
            None
        });
        let mut last_turn = Instant::now();
        while started.elapsed() < span && !hung.load(Ordering::Acquire) {
            if every.is_some_and(|every| last_turn.elapsed() >= every) {
                shell.keep_alive();
                last_turn = Instant::now();
            }
            std::thread::sleep(TURN);
        }
        done.store(true, Ordering::Release);
        observer.join().expect("the observer thread panicked")
    })
}

/// A load that takes `keep_alive` turns is never ghosted as "Not Responding",
/// and loses nothing that arrived while it ran.
///
/// Reported by a game that loads its assets on the loop thread after opening
/// its window: under contention the load ran about fifteen seconds without a
/// pump, and the desktop ghosted the window. `IsHungAppWindow` is that verdict,
/// asked from another thread the way the desktop asks it.
///
/// **The control half is what makes the verdict worth trusting.** The same load
/// without the turns must be judged hung, or this desktop does not ghost at all
/// (`HungAppTimeout` raised, say) and the serviced half would pass having
/// proved nothing. Its time to hang is also what the serviced load is measured
/// against, so the test does not carry the desktop's timeout as a number.
///
/// Slow by nature: the control takes as long as the desktop's timeout, and the
/// serviced load half as long again.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_load_that_keeps_the_window_alive_is_never_hung_and_loses_nothing() {
    /// A few turns a second, as `Shell::keep_alive` recommends.
    const EVERY: Duration = Duration::from_millis(100);

    let mut session = Session::open();
    let window = session.window("loading");
    let hwnd = session.hwnd(window);
    // What creating and settling the window produced, so what is left after
    // the loads is theirs.
    session.events.clear();

    let hung_after = load(session.shell.as_mut(), hwnd, WAIT, None).unwrap_or_else(|| {
        panic!(
            "a thread that asked for no message for {WAIT:?} was never judged hung, so this \
             desktop does not ghost windows and the rest of this test would prove nothing"
        )
    });
    session.shell.keep_alive();
    assert!(
        !desktop::is_hung(hwnd.expose_provenance()),
        "one keep_alive turn is a message asked for, which ends the verdict; the window read as \
         hung after {hung_after:?} of not asking"
    );

    // A close request made during the load: kept, not answered and not lost.
    desktop::post_close(hwnd);
    let span = hung_after + hung_after / 2;
    let serviced = load(session.shell.as_mut(), hwnd, span, Some(EVERY));
    assert_eq!(
        serviced, None,
        "a load taking a keep_alive turn every {EVERY:?} was judged hung, against {hung_after:?} \
         for one taking none"
    );
    assert!(
        session.events.is_empty(),
        "keep_alive delivers nothing: {:?}",
        session.names()
    );
    session.pump();
    let closes = session
        .events
        .iter()
        .filter(
            |event| matches!(event, ShellEvent::CloseRequested { window: got } if *got == window),
        )
        .count();
    assert_eq!(
        closes,
        1,
        "the close request made during the load arrives on the first pump after it, once: {:?}",
        session.names()
    );
    session
        .shell
        .reply_close_request(window, crcbl_shell::CloseReply::Keep)
        .expect("the request is outstanding until it is answered");
}
