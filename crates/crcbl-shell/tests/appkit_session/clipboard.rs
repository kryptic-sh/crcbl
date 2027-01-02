//! The general pasteboard, in process and against `pbcopy` and `pbpaste`.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::{
    ClipboardContent,
    ClipboardOffer,
    MimeType,
    ReceivedMime,
    Shell,
    ShellCaps,
    ShellEvent,
    WindowId,
};

use super::harness::DEADLINE;

/// The M3 half: a real round trip through the **system** pasteboard, in
/// both formats, through the seam rather than through the FFI.
///
/// # What this earns over `session_support::pasteboard_round_trip`
///
/// That one proves the pasteboard calls work and that the change count
/// advances. This one proves the *seam* does: that
/// [`clipboard_offer`](Shell::clipboard_offer) publishes both formats under
/// types the reader half finds, that
/// [`clipboard_request`](Shell::clipboard_request) answers **exactly once**
/// per accepted read with the id it returned, and that the three
/// [`ClipboardContent`] outcomes are told apart — a backend that answered
/// `Empty` for "I did not look" would pass a bytes-only check and violate
/// obligation 5.
///
/// It ends by clearing the pasteboard, which is what an empty offer means
/// on this platform and is also the state to leave a shared runner in.
pub(super) fn clipboard(shell: &mut Box<dyn Shell>, window: WindowId) {
    const TEXT: &str = "crcbl M3 — clipboard 🎮";
    const RON: &str = "(kind:\"node\",id:7)";

    let caps = shell.caps();
    assert!(caps.contains(ShellCaps::CLIPBOARD), "{caps:?}");
    assert!(caps.contains(ShellCaps::DRAG_DROP), "{caps:?}");
    assert!(
        shell.clipboard_readable(window),
        "any process may read the general pasteboard at any time, so this backend has \
         nothing to gate on and must say so"
    );

    // Both formats at once, which is what the windowing rules specify: the
    // text is what TextEdit pastes and the RON is what another Crucible
    // pastes, from one write.
    shell
        .clipboard_offer(
            window,
            &[ClipboardOffer::text(TEXT), ClipboardOffer::ron(RON)],
        )
        .expect("clipboard_offer");

    let (mime, content) = paste(shell, window, MimeType::TextUtf8);
    assert_eq!(
        content.text(),
        Some(TEXT),
        "the general pasteboard answered {content:?} for the text that was just written"
    );
    assert!(
        mime.matches(MimeType::TextUtf8),
        "a pasteboard type is a UTI and not a mime, so the answer must name the format \
         that was asked for: {mime}"
    );

    let (_, content) = paste(shell, window, MimeType::CrcblRon);
    assert_eq!(
        content.bytes(),
        Some(RON.as_bytes()),
        "the engine's own format has to be byte-exact or a pasted scene node will not \
         parse: {content:?}"
    );

    // A format nobody published. `Empty` and not `Unavailable`: the
    // pasteboard was read and holds nothing in that type, which
    // `ClipboardContent` is explicit is not a failure.
    let (_, content) = paste(shell, window, MimeType::UriList);
    assert_eq!(
        content,
        ClipboardContent::Empty,
        "a type nobody wrote is an empty answer, not a failed read"
    );

    // An empty offer, which on this platform can only mean "clear" — there
    // is no owner to give up.
    shell
        .clipboard_offer(window, &[])
        .expect("an empty offer clears the pasteboard");
    let (_, content) = paste(shell, window, MimeType::TextUtf8);
    assert_eq!(
        content,
        ClipboardContent::Empty,
        "clearContents left {content:?} behind"
    );

    println!("crcbl appkit session: both formats round-tripped through the system pasteboard");
}

// -----------------------------------------------------------------------
// M4: the pasteboard, against processes that are not this one
// -----------------------------------------------------------------------

/// A round trip through the system pasteboard with **another process** on
/// the far side, in both directions.
///
/// # What this earns over [`clipboard`]
///
/// That one writes with `NSPasteboard` and reads with `NSPasteboard`, from
/// one process. It would pass unchanged against a shell that never touched
/// the pasteboard server at all and answered its own reads out of a cache —
/// which is precisely the failure the Win32 suite added a second binary to
/// rule out. Only a reader with no `crcbl-shell` in it can tell those apart.
///
/// # Decision: `pbcopy` and `pbpaste`, not a helper binary of ours
///
/// The Win32 suite ships `crcbl-e2e-win32-clip` because Windows has no stock
/// command-line clipboard client. macOS has two, in `/usr/bin`, installed on
/// every Mac and written by Apple — so a peer of our own would be a second
/// hand-written Objective-C FFI whose only advantage over Apple's is that we
/// maintain it. It would also have to be a `[[bin]]` with no
/// `required-features`, since this target has none, and would therefore be
/// built on Linux, Windows and `wasm32` by every `--all-features` job to do
/// nothing there.
///
/// What the substitution costs is the **engine's own format**: `pbpaste`
/// reads text and cannot be asked for `application/x-crcbl+ron`. So the
/// cross-process claim is made about the format another application would
/// actually read, and the RON half stays covered in-process by [`clipboard`].
/// That is a difference, not parity.
pub(super) fn clipboard_peer(shell: &mut Box<dyn Shell>, window: WindowId) {
    const OURS: &str = "crcbl M4 — written by the shell 🎮";
    const THEIRS: &str = "crcbl M4 — written by pbcopy 🎮";

    // Out: the shell writes, and a process with none of this code in it
    // reads what the shell wrote.
    shell
        .clipboard_offer(window, &[ClipboardOffer::text(OURS)])
        .expect("clipboard_offer");
    assert_eq!(
        pbpaste().trim_end_matches('\n'),
        OURS,
        "another process read the general pasteboard and did not find what this shell put \
         there, so the bytes never reached the pasteboard server"
    );

    // In: the same, the other way round. `pbcopy` is a whole process
    // starting, claiming the pasteboard and exiting, none of which this one
    // pumped for — which on X11 or Wayland would be a conversation this shell
    // had to take part in, and here is nobody's business but the server's.
    pbcopy(THEIRS);
    let (_, content) = paste(shell, window, MimeType::TextUtf8);
    assert_eq!(
        content.text(),
        Some(THEIRS),
        "the shell read {content:?} rather than what pbcopy had just written, so it is \
         answering out of its own cache rather than from the pasteboard server"
    );

    // Left empty, which is the state to leave a shared runner in.
    shell
        .clipboard_offer(window, &[])
        .expect("an empty offer clears the pasteboard");
    println!("crcbl appkit session: pbcopy and pbpaste both agree with the seam");
}

/// Everything `/usr/bin/pbpaste` prints, or a failure naming why it could
/// not be asked.
fn pbpaste() -> String {
    let output = crcbl_spawn::command("/usr/bin/pbpaste")
        .output()
        .expect("pbpaste is part of a stock macOS");
    assert!(
        output.status.success(),
        "pbpaste failed with {:?}: {:?}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Hands `text` to `/usr/bin/pbcopy` and waits for it to exit.
///
/// Waiting matters: the pasteboard is claimed while `pbcopy` runs, so a read
/// issued before it exits is a race rather than a test.
fn pbcopy(text: &str) {
    use std::io::Write as _;
    let mut child = crcbl_spawn::command("/usr/bin/pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("pbcopy is part of a stock macOS");
    child
        .stdin
        .take()
        .expect("stdin was piped")
        .write_all(text.as_bytes())
        .expect("pbcopy reads its stdin");
    let status = child.wait().expect("pbcopy exits");
    assert!(status.success(), "pbcopy failed with {status:?}");
}

/// Issues one read and pumps until its answer arrives, asserting there is
/// **exactly one**.
///
/// The pump after the answer is the half that has teeth: obligation 4 is
/// "exactly once", and a backend that queued its answer twice would satisfy
/// a loop that stopped at the first one.
fn paste(
    shell: &mut Box<dyn Shell>,
    window: WindowId,
    mime: MimeType,
) -> (ReceivedMime, ClipboardContent) {
    let request = shell
        .clipboard_request(window, mime)
        .expect("clipboard_request");
    let started = Instant::now();
    let mut answers = Vec::new();
    let mut seen = Vec::new();
    let collect = |event: ShellEvent, answers: &mut Vec<_>, seen: &mut Vec<_>| {
        seen.push(event.name());
        if let ShellEvent::ClipboardData {
            window: asked,
            request: id,
            mime,
            content,
        } = event
        {
            assert_eq!(asked, window, "an answer named a window nobody asked about");
            assert_eq!(id, request, "an answer named a request nobody issued");
            answers.push((mime, content));
        }
    };
    loop {
        shell.pump(&mut |event| collect(event, &mut answers, &mut seen));
        if !answers.is_empty() {
            break;
        }
        assert!(
            started.elapsed() < DEADLINE,
            "crcbl appkit session: waited {DEADLINE:?} for the answer to {request} \
             ({mime}) and nothing arrived; the events that did were {seen:?}"
        );
        shell.wait_events(Some(Duration::from_millis(20)));
    }
    // One more turn, collecting the same way, so a **second** answer is
    // caught here rather than left in the queue for whatever pumps next.
    shell.pump(&mut |event| collect(event, &mut answers, &mut seen));
    assert_eq!(
        answers.len(),
        1,
        "{request} was answered {} times, and obligation 4 says exactly once: {answers:?}",
        answers.len()
    );
    answers.remove(0)
}
