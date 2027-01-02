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

#[path = "win32_e2e/clipboard.rs"]
mod clipboard;
#[path = "win32_e2e/desktop.rs"]
mod desktop;
#[path = "win32_e2e/harness.rs"]
mod harness;
#[path = "win32_e2e/input.rs"]
mod input;
#[path = "win32_e2e/load.rs"]
mod load;
#[path = "win32_e2e/window.rs"]
mod window;

#[cfg_attr(
    not(feature = "win32-ime-e2e"),
    expect(
        dead_code,
        reason = "`Witnessed` is read only by a `nested` row, and the only ones \
                  here are `CompositionForm`'s, which is behind the \
                  input-method feature"
    )
)]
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
