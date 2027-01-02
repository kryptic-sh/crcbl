//! A real AppKit window session, driven from the **process's main thread**.
//!
//! ```text
//! cargo test -p crcbl-shell --test appkit_session
//! ```
//!
//! # Why this is a `harness = false` target and not a `#[test]`
//!
//! **Rust's `libtest` always runs a test body on a thread it spawns**, and
//! AppKit is main-thread-only: `NSApplication` raises rather than returning an
//! error, and an Objective-C exception unwinding into Rust is undefined
//! behaviour. `crcbl-shell`'s AppKit backend therefore refuses to open off the
//! main thread on purpose (`appkit::app::require_main_thread`), which means a
//! `#[test]` can never drive an AppKit window — not with `--test-threads=1`, not
//! by invoking the binary directly. That was measured on this workspace's
//! toolchain rather than recalled: a probe asserting `gettid() == getpid()`
//! inside a `#[test]` fails both ways.
//!
//! So this target owns its `main`, which cargo and `nextest` run *as* the
//! process. It needs no feature gate and no workflow change: the existing
//! CI `macos` job picks it up, which is the whole point —
//! **the window lifecycle M1 wrote had no executable coverage at all without
//! it.**
//!
//! # It answers one question the rest of the suite cannot
//!
//! Whether a GitHub macOS runner gives a process a usable WindowServer session.
//! The Windows half of P5C asked the same question of its runner and the answer
//! was yes; nothing about that transfers, because a Mac denies windows to a
//! process in an SSH or launchd context in a way Windows does not. If this
//! fails on the first run, *that* is the finding, and it fails naming the step
//! it reached rather than dying quietly.
//!
//! # On every other platform it is a no-op that says so
//!
//! `harness = false` targets are built and run on **every** host, so this must
//! succeed on Linux and Windows. It prints why it did nothing rather than
//! reporting a pass it did not earn — a helper that reports success on a
//! platform where it cannot have done anything is the failure this whole suite
//! exists to avoid.
//!
//! # M4 extends this target rather than adding a second one
//!
//! The end-to-end pass could have been a `appkit_e2e` target of its own, on the
//! model of `tests/win32_e2e.rs`. It is here instead, and the reason is not
//! tidiness:
//!
//! * **`nextest` runs test binaries in parallel.** Two harness-less targets that
//!   each bootstrap an `NSApplication`, activate it and take the key window
//!   would be two processes fighting over which one is frontmost — and
//!   `CGEventPost` delivers to *whoever is frontmost*, so the loser would report
//!   that injected input never arrived. Serialising them means a test group in
//!   `.config/nextest.toml`, which is a configuration change for a problem one
//!   process does not have.
//! * **There is one `NSApplication` per process and it is not restartable.** A
//!   second target would repeat the bootstrap, the activation and the window,
//!   and would then be asserting the same M1 lifecycle a second time to get to
//!   its own subject.
//!
//! The cost is that this target is one `nextest` test, so a failure anywhere in
//! it reports the whole session as failed. That is paid for by every step
//! printing what it reached before the next one starts, which is what a
//! `harness = false` target has instead of a test name.
//!
//! # What M4 adds, and the one thing it cannot do
//!
//! * **Input the window system generated**, through `CGEventPost` — the macOS
//!   counterpart of `SendInput`. That is what reaches `interpretKeyEvents:`,
//!   which no test had ever reached: `appkit::view`'s module docs list five
//!   switches that decide
//!   whether an event is *generated or routed* rather than what a responder does
//!   with it, and every one of them is invisible to a test that calls the
//!   responder method itself. The Win32 half of P5C shipped a backend whose
//!   `TextCommit` was unreachable from a real keyboard for exactly that reason.
//! * **A pasteboard round trip against `pbcopy` and `pbpaste`**, which are
//!   Apple's own processes and have no `crcbl-shell` in them. A shell answering
//!   its own reads out of a cache passes an in-process round trip and fails this.
//! * **AppKit as the judge** of the first responder, the mouse-moved flag, the
//!   dragged types, the style mask, the frame and the screen —
//!   [`crcbl_shell::session_support::window_facts`] reads them off `NSWindow`
//!   rather than out of the backend's own record of what it asked for.
//!
//! # M5: only the injection needs the keyboard, and the runner may refuse it
//!
//! The first macOS run of M4 got as far as the key window and stopped there.
//! `-[NSApp keyWindow]` was nil, and the diagnostic beside it was decisive:
//! `can_become_key: true`, `visible: true`, one window with the right title and
//! the right class, `app_active: false`. The `canBecomeKeyWindow` override is
//! installed and answering; the **application** never becomes active, which is
//! what a GitHub runner does to an unbundled binary and which no backend can
//! fix. Three things follow, and they are this slice:
//!
//! * **The readback stops going through the key window.** Every fact M4 asserts
//!   — the three view switches, the geometry, the style mask, the backing scale
//!   — is an ordinary accessor that any window answers, active or not. They come
//!   from this process's own window, found by title among `-[NSApp windows]`, so
//!   they run on a runner that never activates instead of being discarded.
//! * **The harness asks for activation itself**, through
//!   [`macos::frontmost`] — exactly parallel to `tests/win32_e2e.rs`'s
//!   `desktop::take_foreground`, and in a harness for the same reason: a game
//!   does not get to steal the focus, so the lever must not live in
//!   `src/appkit/`.
//! * **If it is still refused, the injection is skipped out loud.**
//!   `CGEventPost` puts an event in the session's stream and the session gives
//!   it to whoever is frontmost, so it is the one part that cannot proceed.
//!   `docs/process.md` calls a silently-skipped end-to-end check a known
//!   trap, so the skip prints what did not run, why, and the evidence — and
//!   `docs/backlog/shell-appkit-unverified.md` carries what stays unverified.
//!
//! **The runner granted the activation**, so the skip branch is written and
//! unrun and the whole M4 judge passes. It also found the one thing M4 had
//! genuinely wrong: **a warp is not an event.**
//! `CGWarpMouseCursorPosition` moves the cursor and posts nothing, so a wait for
//! "the pointer to be reported after a warp" is a wait for something that does
//! not exist. It looked correct because [`macos::input::input`]'s warp crossed
//! the window's edge and AppKit re-evaluates its tracking areas against where
//! the cursor actually is — a `mouseEntered:`, not a report of the warp — while
//! [`macos::input::injected_input`]'s warp stayed inside the window, crossed
//! nothing and waited ten seconds. [`macos::input::wait_for_pointer`] now posts
//! a real `kCGEventMouseMoved` to ask the question, and the warp is left to do
//! only what it promises.
//!
//! **And a posted mouse event carries no delta unless the poster puts one on
//! it.** `CGEventCreateMouseEvent` places an event at an absolute location and
//! leaves `kCGMouseEventDeltaX`/`Y` at zero; `appkit::view` reads exactly those
//! fields into `raw_delta`, so the next run reported `(0.0, 0.0)` — faithfully.
//! The assertion had been checking a value this harness never supplied, and
//! could only ever have passed by accident. [`macos::quartz::move_mouse_by`]
//! now sets the field, so the seam is held to reporting *the* delta rather than
//! *a* delta, and the Y-up position against Y-down delta asymmetry that
//! `appkit::pointer` exists for is finally observable.
//!
//! What is **not** here is the pass at a *running game*: launching a sample,
//! pressing F11 at it and reading the mode it reports. `apps/sandbox` runs
//! windowed here on Metal now that `crcbl-mtl` exists, so such a pass is
//! reachable — what stops it is a measurement rather than a missing renderer.
//! **F11 does not reach this seam.** Posted through `CGEventPost` it is
//! swallowed whole, `PointerFocus` and no `Key` on every attempt, while `A`,
//! `ArrowUp` and `F1` arrive through the same path: macOS binds F11 to a system
//! shortcut (Show Desktop) and the session takes the key before any application
//! is offered it. A player's press goes the same way, so every sample's mode key
//! is out of reach on this platform unless that shortcut is turned off or the
//! key is pressed with `Fn`. `docs/backlog/platform-scope-calls.md` carries it,
//! and what to do about the binding is its decision rather than this harness's.
//!
//! # Owning `main` means owning libtest's command line, not only its body
//!
//! `cargo nextest` — which is what CI runs — enumerates a target by executing it
//! with `--list --format terse` and parsing `<name>: test` lines out of its
//! stdout. A harness that ignores argv answers that with prose, so the
//! *listing* step runs the whole session and then fails to parse it; that is how
//! this target broke three CI jobs at once on the run that introduced it. The
//! listing is therefore answered in [`main`] before anything else happens.
//!
//! # Why it is not called `appkit_e2e`
//!
//! By subject it belongs with `tests/wayland_e2e.rs`, `tests/x11_e2e.rs` and
//! `tests/win32_e2e.rs`: it is the macOS member of that family, driving a real
//! WindowServer and injecting real input. The name stops short of `_e2e` on
//! purpose, because in this crate that suffix has come to carry a second
//! meaning the reader relies on — every other `*_e2e.rs` here opens with a
//! crate-level `#![cfg(all(target_os = …, feature = "…-e2e"))]`, carries
//! `#[ignore]`, and is driven by a harness script of its own. None of that is
//! true of this file. It is behind no feature, it is not ignored, and the
//! ordinary CI `macos` sweep runs it.
//!
//! That is not an oversight to be tidied up later; it is the reason the target
//! exists. `.github/workflows/ci.yml` says so at its AppKit step: this is the
//! *only* executable coverage the AppKit backend has, so a gate would mean the
//! backend had none by default. A name promising a switch nobody has to throw
//! would be the more expensive kind of wrong — the reader would go looking for
//! the feature that turns it on and conclude, wrongly, that it is off.

/// The one test this target contains, under the name `nextest` reports it by.
const TEST_NAME: &str = "appkit_session";

fn main() {
    // libtest's list protocol, answered before any work: `--list` prints one
    // `<name>: test` line per test and exits. `--ignored` asks for the ignored
    // subset, and nothing here is `#[ignore]`d — on the same terms as the rest
    // of this crate's suites — so that listing is empty rather than the same
    // line again, which would enumerate one test twice.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--list") {
        if !args.iter().any(|arg| arg == "--ignored") {
            println!("{TEST_NAME}: test");
        }
        return;
    }

    #[cfg(not(target_os = "macos"))]
    {
        println!(
            "crcbl appkit session: skipped — AppKit is a macOS window system and \
             this is not macOS"
        );
    }
    #[cfg(target_os = "macos")]
    {
        macos::run();
    }
}

#[cfg(target_os = "macos")]
#[path = "appkit_session/macos.rs"]
mod macos;
