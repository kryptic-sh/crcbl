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

use std::io::{
    BufRead,
    BufReader,
};
use std::path::PathBuf;
use std::process::{
    Child,
    Stdio,
};
use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::{
    ClipboardContent,
    ClipboardOffer,
    MimeType,
    Shell,
    ShellError,
    ShellEvent,
    parse_uri_list,
};

use harness::{
    Session,
    WAIT,
};

#[path = "win32_e2e/desktop.rs"]
mod desktop;
#[path = "win32_e2e/harness.rs"]
mod harness;
#[path = "win32_e2e/input.rs"]
mod input;
#[path = "win32_e2e/window.rs"]
mod window;

/// The most any single [`Session::pump`] may take before the frame loop is
/// judged to have blocked.
///
/// **Not a performance budget**, and it cannot be one — this process can be
/// descheduled mid-pump for as long as the scheduler likes. What it catches is
/// the failure it was written for: a clipboard read that waited on another
/// process is not late by a scheduling quantum, it is late by a whole
/// conversation. On Win32 there is no conversation to have, and that is exactly
/// the claim.
const SLOWEST_PUMP: Duration = Duration::from_millis(1_500);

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

/// Runs `crcbl-e2e-win32-clip` to completion and answers what it printed.
///
/// Blocking on purpose, and the blocking is half the test: nothing pumps this
/// process's message loop while the peer talks to the clipboard. On X11 or
/// Wayland that would deadlock, because there the copier *is* the server of the
/// bytes; on Win32 the window station holds them and there is nobody to answer.
fn clip(args: &[&str]) -> String {
    let output = crcbl_spawn::command(env!("CARGO_BIN_EXE_crcbl-e2e-win32-clip"))
        .args(args)
        .output()
        .expect("crcbl-e2e-win32-clip is a [[bin]] of this package under win32-e2e");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "the clipboard peer failed on {args:?} with {:?}; it said {stdout:?} and {:?}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
}

/// A running `crcbl-e2e-win32-clip hold`: another process with the clipboard
/// open.
struct Holder {
    child: Child,
    stdout: BufReader<std::process::ChildStdout>,
    /// When the peer said it had the clipboard open.
    since: Instant,
}

impl Holder {
    /// Starts the peer holding the clipboard for `span`, and returns once it
    /// says the clipboard is open.
    ///
    /// Read on this thread, blocking, rather than through a polled list as the
    /// input sender is: the time between the peer's `holding` line and this
    /// test acting on it is time the hold is running out, and a poll interval
    /// would be spent out of it for nothing.
    fn start(span: Duration) -> Self {
        let mut child = crcbl_spawn::command(env!("CARGO_BIN_EXE_crcbl-e2e-win32-clip"))
            .args(["hold", &span.as_millis().to_string()])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("crcbl-e2e-win32-clip is a [[bin]] of this package under win32-e2e");
        let mut stdout = BufReader::new(child.stdout.take().expect("stdout was piped"));
        let mut line = String::new();
        stdout
            .read_line(&mut line)
            .expect("the clipboard peer's stdout is readable");
        let since = Instant::now();
        if !line.contains("crcbl-e2e-win32-clip: holding") {
            let output = child.wait_with_output().expect("the peer exits");
            panic!(
                "the clipboard peer did not take the clipboard: it said {line:?}, then {:?}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Self {
            child,
            stdout,
            since,
        }
    }

    /// Waits for the peer to give the clipboard back and exit cleanly.
    fn finish(mut self) {
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut self.stdout, &mut rest)
            .expect("the clipboard peer's stdout is readable");
        let output = self.child.wait_with_output().expect("the peer exits");
        assert!(
            output.status.success() && rest.contains("crcbl-e2e-win32-clip: released"),
            "the clipboard peer did not release cleanly ({:?}): it said {rest:?} and {:?}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// The `text` line of a peer read, or `None` when the format was absent.
fn clip_text(args: &[&str]) -> Option<String> {
    let printed = clip(args);
    if printed.contains("crcbl-e2e-win32-clip: absent") {
        return None;
    }
    let line = printed
        .lines()
        .find_map(|line| line.strip_prefix("crcbl-e2e-win32-clip: text "))
        .unwrap_or_else(|| {
            panic!("the peer neither reported a format nor its absence: {printed:?}")
        });
    Some(line.to_owned())
}

// ---------------------------------------------------------------------------
// The clipboard, across a process boundary
// ---------------------------------------------------------------------------

/// Another process reads what we copied, while this one is not pumping at all.
///
/// **The claim this backend makes that neither Linux one can.**
/// `SetClipboardData` gives the bytes to the window station, so there is no
/// later conversation and this shell keeps nothing — which means the peer below
/// can read the copy with our message loop stopped dead. On X11 or Wayland the
/// same arrangement deadlocks, because there the copier is the *server* of the
/// bytes and has to be running to answer.
///
/// The pump count is how that is stated without a clock: not one turn of this
/// shell's loop happens between the copy and the peer's read.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn another_process_reads_what_we_copied_while_we_are_not_pumping() {
    let mut session = Session::open();
    let window = session.window("copy");

    session
        .shell
        .clipboard_offer(
            window,
            &[
                ClipboardOffer::text("copied from crcbl"),
                ClipboardOffer::ron("(entity: 1)"),
            ],
        )
        .expect("Win32 needs no recent user interaction to claim the clipboard");

    let before = session.pumps;
    assert_eq!(
        clip_text(&["get", "text"]).as_deref(),
        Some("copied from crcbl"),
        "CF_UNICODETEXT is what every other application on the desktop reads"
    );
    assert_eq!(
        clip_text(&["get", MimeType::CrcblRon.as_str()]).as_deref(),
        Some("(entity: 1)"),
        "the engine's own format is registered under its mime string, so a second Crucible \
         process interns the same id"
    );
    // A format never offered is absent rather than answered with the wrong
    // bytes.
    assert_eq!(
        clip_text(&["get", "image/png"]),
        None,
        "a format we did not publish is not on the clipboard"
    );
    assert_eq!(
        session.pumps, before,
        "the peer read all three with this shell's loop stopped; a backend that served its own \
         copy on demand could not have answered at all"
    );
}

/// We read what another process copied, and the answer arrives on the first
/// pump.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn we_read_what_another_process_copied() {
    let mut session = Session::open();
    let window = session.window("paste");

    clip(&["put", "text", "from", "the", "peer"]);
    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("CLIPBOARD is claimed");
    let before = session.pumps;
    let (mime, content) = session.clipboard_answer(request);
    assert_eq!(content.text(), Some("from the peer"));
    assert!(mime.matches(MimeType::TextUtf8));
    assert_eq!(
        session.pumps - before,
        1,
        "a Win32 read is answered inside clipboard_request, so exactly one pump delivers it — \
         there is no transfer to alternate with"
    );
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "and the frame loop never stalled: {:?}",
        session.slowest_pump
    );

    // The engine's own format across the same boundary, which is what an
    // editor-to-editor copy is.
    clip(&["put", MimeType::CrcblRon.as_str(), "(entity:", "7)"]);
    let request = session
        .shell
        .clipboard_request(window, MimeType::CrcblRon)
        .expect("CLIPBOARD is claimed");
    let (_, content) = session.clipboard_answer(request);
    assert_eq!(content.text(), Some("(entity: 7)"));
}

/// Files another process copied, the way Explorer copies them, read as a
/// `text/uri-list`.
///
/// Explorer's "copy" publishes `CF_HDROP` and no registered `text/uri-list`,
/// so before this was read a paste of copied files answered `Empty`. The two
/// names are the shapes a URI encoder gets wrong: a space, and a name outside
/// ASCII with an astral character in it. What has to hold is that
/// [`parse_uri_list`] — what a consumer calls — hands back the very paths the
/// peer copied.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn files_another_process_copied_read_as_a_uri_list() {
    const COPIED: [&str; 2] = [r"C:\crcbl e2e\My Scene.ron", r"C:\プロジェクト\café 🎮.png"];
    let mut session = Session::open();
    let window = session.window("paste files");

    clip(&["put-files", COPIED[0], COPIED[1]]);
    let request = session
        .shell
        .clipboard_request(window, MimeType::UriList)
        .expect("CLIPBOARD is claimed");
    let (mime, content) = session.clipboard_answer(request);
    assert!(mime.matches(MimeType::UriList));
    let list = content
        .text()
        .unwrap_or_else(|| panic!("a CF_HDROP answers a UTF-8 uri-list, not {content:?}"));
    assert!(
        list.starts_with("file:///C:/crcbl%20e2e/My%20Scene.ron\r\n"),
        "RFC 2483 lines, CRLF-terminated, with the space escaped: {list:?}"
    );
    assert!(
        list.is_ascii() && list.ends_with("\r\n") && list.lines().count() == COPIED.len(),
        "one URI per file, the non-ASCII name percent-encoded: {list:?}"
    );
    assert_eq!(
        parse_uri_list(list.as_bytes()),
        COPIED.map(PathBuf::from),
        "the URIs decode back to the paths that were copied"
    );

    // A registered `text/uri-list`, which is what a uri-list-aware
    // application publishes, is still read byte for byte.
    clip(&[
        "put",
        MimeType::UriList.as_str(),
        "file:///C:/registered.ron",
    ]);
    let request = session
        .shell
        .clipboard_request(window, MimeType::UriList)
        .expect("CLIPBOARD is claimed");
    let (_, content) = session.clipboard_answer(request);
    assert_eq!(content.text(), Some("file:///C:/registered.ron"));
}

/// The `file` lines of a peer `get-files`, and its `effect` line; `None` when
/// the clipboard held no `CF_HDROP`.
fn clip_files() -> Option<(Vec<String>, String)> {
    let printed = clip(&["get-files"]);
    if printed.contains("crcbl-e2e-win32-clip: absent") {
        return None;
    }
    let files = printed
        .lines()
        .filter_map(|line| line.strip_prefix("crcbl-e2e-win32-clip: file "))
        .map(str::to_owned)
        .collect();
    let effect = printed
        .lines()
        .find_map(|line| line.strip_prefix("crcbl-e2e-win32-clip: effect "))
        .unwrap_or_else(|| panic!("the peer read a CF_HDROP and reported no effect: {printed:?}"))
        .to_owned();
    Some((files, effect))
}

/// Files we copied as a `text/uri-list` are a `CF_HDROP` another process reads
/// with `DragQueryFileW`, which is what Explorer's paste does.
///
/// The list carries what a file list cannot — a comment line and an `https:`
/// URI — between the two files, and those are left out of the `CF_HDROP`
/// while the registered format beside it keeps every byte. The
/// `Preferred DropEffect` is `DROPEFFECT_COPY` (1), so a paste in Explorer
/// copies rather than moves. A list naming no Windows file at all publishes
/// no `CF_HDROP`, rather than an empty one.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn files_we_copied_as_a_uri_list_are_a_file_list_another_process_reads() {
    const LIST: &str = "file:///C:/crcbl%20e2e/My%20Scene.ron\r\n\
                        # a comment\r\n\
                        https://example.com/x\r\n\
                        file:///C:/%E3%83%97%E3%83%AD%E3%82%B8%E3%82%A7%E3%82%AF%E3%83%88/\
                        caf%C3%A9%20%F0%9F%8E%AE.png\r\n";
    let mut session = Session::open();
    let window = session.window("copy files");

    session
        .shell
        .clipboard_offer(
            window,
            &[ClipboardOffer {
                mime: MimeType::UriList,
                bytes: LIST.as_bytes(),
            }],
        )
        .expect("Win32 needs no recent user interaction to claim the clipboard");
    let (files, effect) =
        clip_files().expect("a uri-list naming Windows files is published as CF_HDROP");
    assert_eq!(
        files,
        [r"C:\crcbl e2e\My Scene.ron", r"C:\プロジェクト\café 🎮.png"],
        "each file: URI as the path it names, in order, and nothing for the comment or the URL"
    );
    assert_eq!(effect, "1", "Preferred DropEffect is DROPEFFECT_COPY");
    // Read as the whole of the peer's output rather than through `clip_text`,
    // which keeps one line and this payload is several.
    let printed = clip(&["get", MimeType::UriList.as_str()]);
    assert!(
        printed.ends_with(&format!("crcbl-e2e-win32-clip: text {LIST}\n")),
        "the registered format still carries the offer byte for byte: {printed:?}"
    );

    session
        .shell
        .clipboard_offer(
            window,
            &[ClipboardOffer {
                mime: MimeType::UriList,
                bytes: b"https://example.com/x\r\nfile:///tmp/posix\r\n",
            }],
        )
        .expect("the registered format alone is still a publish");
    assert_eq!(
        clip_files(),
        None,
        "no URI names a Windows file, so there is no file list to paste"
    );
    let printed = clip(&["get", MimeType::UriList.as_str()]);
    assert!(
        printed.ends_with(
            "crcbl-e2e-win32-clip: text https://example.com/x\r\nfile:///tmp/posix\r\n\n"
        ),
        "and the registered format is published without it: {printed:?}"
    );
}

/// When a registered `text/uri-list` and a `CF_HDROP` are both on the
/// clipboard, a `text/uri-list` read answers the registered one, as
/// `win32::clipboard`'s module docs decide.
///
/// The peer publishes the two in one write with different contents, so the
/// answer says which was read.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_registered_uri_list_is_read_in_preference_to_a_file_list_beside_it() {
    let mut session = Session::open();
    let window = session.window("paste both");

    clip(&[
        "put-uri-list-and-files",
        "file:///C:/registered.ron",
        r"C:\from the file list.ron",
    ]);
    // Both really are there, or the answer below says nothing about a choice.
    assert_eq!(
        clip_files().map(|(files, _)| files),
        Some(vec![r"C:\from the file list.ron".to_owned()]),
    );
    assert_eq!(
        clip_text(&["get", MimeType::UriList.as_str()]).as_deref(),
        Some("file:///C:/registered.ron"),
    );

    let request = session
        .shell
        .clipboard_request(window, MimeType::UriList)
        .expect("CLIPBOARD is claimed");
    let (mime, content) = session.clipboard_answer(request);
    assert!(mime.matches(MimeType::UriList));
    assert_eq!(
        content.text(),
        Some("file:///C:/registered.ron"),
        "the registered format wins over the CF_HDROP synthesis"
    );
}

/// An empty offer empties the clipboard for every process, not just for this
/// one.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn an_empty_offer_empties_the_clipboard_for_every_process() {
    let mut session = Session::open();
    let window = session.window("release");
    session
        .shell
        .clipboard_offer(window, &[ClipboardOffer::text("temporary")])
        .expect("claim");
    assert_eq!(
        clip_text(&["get", "text"]).as_deref(),
        Some("temporary"),
        "it was there to begin with, or the release below proves nothing"
    );

    session.shell.clipboard_offer(window, &[]).expect("release");
    assert_eq!(
        clip_text(&["get", "text"]),
        None,
        "the window station holds nothing, as seen from outside this process"
    );

    // And this shell agrees with the desktop about it.
    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted");
    let (_, content) = session.clipboard_answer(request);
    assert_eq!(
        content,
        ClipboardContent::Empty,
        "there is nothing on the clipboard, which is not the same as a read that failed"
    );
}

/// A clipboard another process holds for a moment is waited for, not reported
/// unavailable.
///
/// `win32::clipboard` retries a refused `OpenClipboard` for `OPEN_BUDGET`
/// because a clipboard manager or Explorer holding it for an instant is
/// routine. The peer holds it for a fraction of that budget, and the read has to
/// come back with the bytes.
///
/// Success alone would not show the retry ran: had the hold already ended when
/// the read began, the first attempt would take the clipboard. The backend logs
/// the attempt count when an open had to wait (`Opened::After`), and that line
/// is what the rounds below look for. A round whose read began after the hold
/// ended is repeated rather than failed, because on a loaded runner that is a
/// scheduling fact, not a backend one.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_clipboard_another_process_holds_briefly_is_waited_for() {
    /// Well inside `win32::clipboard::OPEN_BUDGET`, with room to spare for the
    /// peer oversleeping on a loaded runner.
    const SHORT_HOLD: Duration = Duration::from_millis(30);
    /// How many holds to try before concluding no read ever had to wait.
    const ROUNDS: u32 = 5;
    /// The start of the line the backend logs when an open succeeded on a
    /// retry.
    const WAITED: &str = "the clipboard was held by another process for";

    let mut session = Session::open();
    let window = session.window("contended");
    clip(&["put", "text", "under", "contention"]);

    let logs = crcbl_core::log::capture();
    let mut waited_in = None;
    for round in 1..=ROUNDS {
        let holder = Holder::start(SHORT_HOLD);
        let asked_after = holder.since.elapsed();
        let request = session
            .shell
            .clipboard_request(window, MimeType::TextUtf8)
            .expect("CLIPBOARD is claimed");
        holder.finish();
        let (_, content) = session.clipboard_answer(request);
        session.events.clear();
        assert_eq!(
            content.text(),
            Some("under contention"),
            "round {round}: a hold of {SHORT_HOLD:?} is inside the retry budget, so the read \
             waits it out; it was asked {asked_after:?} into the hold and answered {content:?}"
        );
        if logs
            .records()
            .iter()
            .any(|record| record.message.starts_with(WAITED))
        {
            waited_in = Some(round);
            break;
        }
    }
    assert!(
        waited_in.is_some(),
        "in {ROUNDS} rounds no read ever found the clipboard held, so the retry never ran; the \
         shell logged {:?}",
        logs.records()
    );

    // A write under the same contention publishes rather than failing.
    let holder = Holder::start(SHORT_HOLD);
    let offered = session
        .shell
        .clipboard_offer(window, &[ClipboardOffer::text("written under contention")]);
    holder.finish();
    offered.expect("a hold inside the retry budget is waited out by a write as well");
    assert_eq!(
        clip_text(&["get", "text"]).as_deref(),
        Some("written under contention")
    );
}

/// A clipboard another process will not let go of is answered `Unavailable`
/// within the budget, and a write fails with the backend's error rather than
/// waiting.
///
/// Obligation 4's bound, observed: the peer holds the clipboard far longer than
/// `win32::clipboard::OPEN_BUDGET`, and both calls must return while it still
/// holds it. A backend that retried without a bound would sit here until the
/// peer let go, and then answer with the bytes.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_clipboard_another_process_will_not_release_is_refused_within_the_budget() {
    /// Far beyond `win32::clipboard::OPEN_BUDGET`, even on a runner slow
    /// enough to stretch each of the backend's retry sleeps several times.
    const LONG_HOLD: Duration = Duration::from_secs(3);

    let mut session = Session::open();
    let window = session.window("refused");

    let holder = Holder::start(LONG_HOLD);
    let request = session
        .shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("a refused open is an answer, not an error");
    let offered = session
        .shell
        .clipboard_offer(window, &[ClipboardOffer::text("never published")]);
    let acted_within = holder.since.elapsed();
    let (_, content) = session.clipboard_answer(request);
    holder.finish();

    assert_eq!(
        content,
        ClipboardContent::Unavailable,
        "another process held the clipboard for {LONG_HOLD:?}, so the read gives up and says \
         so; both calls returned {acted_within:?} into the hold"
    );
    assert!(
        matches!(&offered, Err(ShellError::Backend(message))
            if message.contains("another process is holding it")),
        "a write that cannot open the clipboard is the backend error naming why: {offered:?}"
    );
    assert!(
        acted_within < LONG_HOLD,
        "both calls returned while the peer still held the clipboard, which is the bound: \
         {acted_within:?} of {LONG_HOLD:?}"
    );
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
