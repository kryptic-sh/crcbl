//! Clipboard round-trips, contention, and file drop tests for the Win32 shell.

use core::ptr;
use std::path::PathBuf;

use super::super::super::clipboard::Opened;
use super::super::super::ffi::{
    self,
    DropFiles,
    Handle,
    Point,
    msg,
    value,
};
use super::super::Win32Shell;
use super::desktop::shell;
use super::harness::{
    hwnd_of,
    window,
};
use crate::{
    ClipboardContent,
    ClipboardOffer,
    DisplayMode,
    LogicalSize,
    MimeType,
    PhysicalPoint,
    Shell,
    ShellEvent,
    WindowDesc,
    WindowId,
};

/// Whether any window of this process has the clipboard open.
///
/// The observable behind "closed on every path out": the guard's `Drop` is
/// what has to have run, and this is the only thing that can see whether it
/// did.
/// Whether *this* window holds the clipboard open.
///
/// This replaced a `clipboard_is_open` that asked `GetOpenClipboardWindow`
/// whether **anybody** holds it — a wider question than these tests are
/// asking. Every caller wanted "did our own guard give it back", and the
/// broad form answers that wrongly whenever a foreign process on a shared
/// desktop happens to hold the clipboard, which says nothing about our
/// code. That is a real CI flake, recorded in `docs/ci.md`.
fn clipboard_held_by(hwnd: *mut core::ffi::c_void) -> bool {
    // SAFETY: as above — a read of window-station state, no arguments.
    core::ptr::eq(unsafe { ffi::GetOpenClipboardWindow() }, hwnd)
}

/// A window that accepts file drops, which is off by default.
fn drop_window(shell: &mut Win32Shell) -> WindowId {
    shell
        .create_window(&WindowDesc {
            title: "crcbl P5C W3 — drops",
            accept_drops: true,
            ..WindowDesc::default()
        })
        .expect("creating a drop target")
}

/// Builds the `HDROP` a file manager's drop would have handed over.
///
/// CI has nobody to drag a file onto a window, so this is the drag: the
/// block is exactly what the shell puts behind an `HDROP`, and everything
/// downstream of it — `DragQueryFileW`, `DragQueryPoint`, `DragFinish`, the
/// window procedure, the shared drop queue and the translation — is the
/// real path. The handle is **not** freed here: `DragFinish` inside the
/// procedure owns it, and that is part of what this exercises.
fn make_hdrop(paths: &[&str], x: i32, y: i32) -> Handle {
    let mut list: Vec<u16> = Vec::new();
    for path in paths {
        list.extend(path.encode_utf16());
        list.push(0);
    }
    // The list itself is terminated by an empty entry, which is the second
    // NUL after the last path — and the whole list when there are none.
    list.push(0);

    let header = size_of::<DropFiles>();
    let bytes = header + list.len() * 2;
    // SAFETY: an allocation request by value. `GMEM_MOVEABLE` is what an
    // `HDROP` is, which is why `DragQueryFileW` can lock it.
    let mem = unsafe { ffi::GlobalAlloc(value::GMEM_MOVEABLE, bytes) };
    assert!(!mem.is_null(), "GlobalAlloc for a synthetic HDROP");
    // SAFETY: `mem` is a live moveable block this function owns until the
    // message is sent.
    let locked = unsafe { ffi::GlobalLock(mem) };
    assert!(!locked.is_null(), "GlobalLock of a synthetic HDROP");
    // SAFETY: `locked` points at `bytes` writable bytes, which is
    // `size_of::<DropFiles>()` followed by exactly `list.len()` code units;
    // `GlobalAlloc` returns at least 8-byte alignment, so both the header
    // write and the `u16` copy at the even offset `header` are aligned.
    unsafe {
        ptr::write_bytes(locked.cast::<u8>(), 0, bytes);
        locked.cast::<DropFiles>().write(DropFiles {
            p_files: header as u32,
            pt: Point { x, y },
            f_nc: 0,
            f_wide: 1,
        });
        ptr::copy_nonoverlapping(
            list.as_ptr(),
            locked.cast::<u8>().add(header).cast::<u16>(),
            list.len(),
        );
        ffi::GlobalUnlock(mem);
    }
    mem
}

/// Sends a `WM_DROPFILES` carrying a synthetic `HDROP`.
fn send_drop(hwnd: Handle, paths: &[&str], x: i32, y: i32) {
    let hdrop = make_hdrop(paths, x, y);
    // SAFETY: a drop message to this shell's own window, with the `wParam`
    // `shell32` documents for it. The procedure finishes the handle.
    unsafe { ffi::SendMessageW(hwnd, msg::DROP_FILES, hdrop as usize, 0) };
}

/// Every [`ShellEvent::DroppedFile`] one pump produced.
fn pump_drops(shell: &mut Win32Shell) -> Vec<(WindowId, PathBuf, Option<PhysicalPoint>)> {
    let mut dropped = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::DroppedFile {
            window,
            path,
            position,
            ..
        } = event
        {
            dropped.push((window, path, position));
        }
    });
    dropped
}

/// Reads the clipboard and pumps until the answer arrives.
///
/// One pump is always enough on this backend — the read happens inside
/// `clipboard_request` — and the loop is not a retry: it asserts that.
fn paste(shell: &mut Win32Shell, window: WindowId, requested: MimeType) -> ClipboardContent {
    let request = shell
        .clipboard_request(window, requested)
        .expect("CLIPBOARD is claimed");
    let mut answers = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::ClipboardData {
            window: asked,
            request: answered,
            mime,
            content,
        } = event
        {
            assert_eq!(asked, window, "the answer names the window that asked");
            assert_eq!(answered, request, "and the request it answers");
            assert!(
                mime.matches(requested),
                "a Win32 format is a number, so the answer echoes the request: {mime}"
            );
            answers.push(content);
        }
    });
    assert_eq!(
        answers.len(),
        1,
        "exactly one answer per accepted request, on the first pump: {answers:?}"
    );
    answers.remove(0)
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn both_offered_formats_round_trip_and_the_reader_picks() {
    // What `CLIPBOARD` claims, against the real window station: text for
    // everything else on the desktop, a registered format for the engine's
    // own, and both on the clipboard at once so the reader chooses. The RON
    // has to come back **byte for byte** — a blob carrying the heap's
    // padding would not parse.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});

    const RON: &str = "(kind:\"node\",id:7,name:\"日本語 🎮\")";
    shell
        .clipboard_offer(
            window,
            &[ClipboardOffer::text("hello 🎮"), ClipboardOffer::ron(RON)],
        )
        .expect("claiming the clipboard needs no user interaction on Win32");
    assert!(
        !clipboard_held_by(hwnd_of(&shell, window)),
        "the guard closed the clipboard on the way out of the offer"
    );

    assert_eq!(
        paste(&mut shell, window, MimeType::TextUtf8).text(),
        Some("hello 🎮"),
        "an astral codepoint survives the UTF-16 round trip"
    );
    assert_eq!(
        paste(&mut shell, window, MimeType::CrcblRon),
        ClipboardContent::Bytes(RON.as_bytes().to_vec()),
        "the engine's own format is lossless, padding and all"
    );
    assert!(
        !clipboard_held_by(hwnd_of(&shell, window)),
        "and on the way out of every read as well"
    );

    // A format that was not offered is `Empty` — "holds nothing in that
    // format", which the seam merges with an empty clipboard on purpose —
    // and emphatically not `Unavailable`, which would mean the read failed.
    assert_eq!(
        paste(&mut shell, window, MimeType::UriList),
        ClipboardContent::Empty
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn an_empty_offer_empties_the_clipboard_and_an_empty_payload_does_not() {
    // The two cases `ClipboardContent` exists to keep apart, and the one
    // place they are easy to conflate: releasing the clipboard and
    // publishing nothing.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});

    // A successful transfer of zero bytes. `Bytes(vec![])`, not `Empty` —
    // reporting `Empty` here tells an editor its paste failed when it did
    // not.
    shell
        .clipboard_offer(window, &[ClipboardOffer::text("")])
        .expect("an empty payload is a payload");
    assert_eq!(
        paste(&mut shell, window, MimeType::TextUtf8),
        ClipboardContent::Bytes(Vec::new())
    );

    // An empty *slice* is the release. Windows has no owner to give up, so
    // this is `EmptyClipboard` and afterwards there is nothing there.
    shell
        .clipboard_offer(window, &[])
        .expect("an empty slice releases");
    assert_eq!(
        paste(&mut shell, window, MimeType::TextUtf8),
        ClipboardContent::Empty
    );
    assert!(!clipboard_held_by(hwnd_of(&shell, window)));
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_read_is_answered_exactly_once_and_needs_no_second_pump() {
    // Obligation 4 in the form this backend takes: the read happens inside
    // `clipboard_request`, so the answer is queued before it returns and
    // there is no list of outstanding reads to lose one from. `paste`
    // asserts the "exactly one, on the first pump" half; this asserts that
    // nothing arrives afterwards, which is the half a duplicated answer
    // would break.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    shell
        .clipboard_offer(window, &[ClipboardOffer::text("once")])
        .expect("publish");

    let first = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted");
    let second = shell
        .clipboard_request(window, MimeType::CrcblRon)
        .expect("accepted");
    assert_ne!(first, second, "ids are unique within a shell");

    let mut answered = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::ClipboardData {
            request, content, ..
        } = event
        {
            answered.push((request, content));
        }
    });
    assert_eq!(answered.len(), 2, "one each: {answered:?}");
    assert_eq!(answered[0].0, first, "in the order they were asked");
    assert_eq!(answered[1].0, second);
    assert_eq!(answered[0].1.text(), Some("once"));
    assert_eq!(
        answered[1].1,
        ClipboardContent::Empty,
        "the RON format was not published"
    );

    let mut again = Vec::new();
    shell.pump(&mut |event| {
        if matches!(event, ShellEvent::ClipboardData { .. }) {
            again.push(event.name());
        }
    });
    assert!(
        again.is_empty(),
        "answered once, not once per pump: {again:?}"
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_window_destroyed_before_the_pump_is_not_answered_at_all() {
    // Where obligation 4 meets obligation 1, and the stronger of the two
    // wins: an answer naming a handle the consumer has already been told is
    // stale is worse than a request that ends without one, because the
    // consumer can see the stale handle and cannot see the missing answer.
    // The X11 backend decides this the same way.
    let mut shell = shell();
    let window = window(&mut shell);
    let survivor = shell
        .create_window(&WindowDesc {
            title: "crcbl P5C W3 — survivor",
            size: LogicalSize::new(640.0, 480.0),
            ..WindowDesc::default()
        })
        .expect("a second window");
    shell.pump(&mut |_| {});
    shell
        .clipboard_offer(window, &[ClipboardOffer::text("gone")])
        .expect("publish");

    let doomed = shell
        .clipboard_request(window, MimeType::TextUtf8)
        .expect("accepted while the window was live");
    let kept = shell
        .clipboard_request(survivor, MimeType::TextUtf8)
        .expect("accepted");
    shell.destroy_window(window).expect("destroy");

    let mut answered = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::ClipboardData { request, .. } = event {
            answered.push(request);
        }
    });
    assert_eq!(
        answered,
        [kept],
        "the dead window's answer went with it and the live one's did not"
    );
    assert_ne!(doomed, kept);
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_drop_becomes_one_event_per_file_at_the_position_it_landed() {
    // What `DRAG_DROP` claims, driven through the real `WM_DROPFILES` path:
    // shell32's `DragQueryFileW` reads a real `HDROP`, the procedure
    // finishes it, and the paths reach the pump through the side queue that
    // keeps them out of a `Copy` event.
    let mut shell = shell();
    let window = drop_window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);

    send_drop(
        hwnd,
        &[r"C:\assets\My Scene.ron", r"C:\assets\プロジェクト.png"],
        12,
        34,
    );
    let dropped = pump_drops(&mut shell);
    assert_eq!(dropped.len(), 2, "one event per file: {dropped:?}");
    assert_eq!(dropped[0].0, window);
    assert_eq!(dropped[0].1, PathBuf::from(r"C:\assets\My Scene.ron"));
    assert_eq!(
        dropped[1].1,
        PathBuf::from(r"C:\assets\プロジェクト.png"),
        "a non-ASCII name survives UTF-16 without a lossy step"
    );
    assert_eq!(
        dropped[0].2,
        Some(PhysicalPoint::new(12.0, 34.0)),
        "the drop point is in client pixels, which is what the seam means"
    );

    // Two drops in one pump stay two drops, and each marker claims its own
    // payload — the pairing that hands one scene the other's assets when it
    // is wrong.
    send_drop(hwnd, &[r"C:\a.png"], 1, 2);
    send_drop(hwnd, &[r"C:\b.png", r"C:\c.png"], 3, 4);
    let batch = pump_drops(&mut shell);
    let paths: Vec<PathBuf> = batch.iter().map(|(_, path, _)| path.clone()).collect();
    assert_eq!(
        paths,
        [
            PathBuf::from(r"C:\a.png"),
            PathBuf::from(r"C:\b.png"),
            PathBuf::from(r"C:\c.png")
        ],
        "in order: {batch:?}"
    );
    assert_eq!(batch[0].2, Some(PhysicalPoint::new(1.0, 2.0)));
    assert_eq!(
        batch[1].2,
        Some(PhysicalPoint::new(3.0, 4.0)),
        "the second drop's point, not the first's"
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_window_that_did_not_ask_for_drops_reports_none() {
    // `accept_drops` is off by default and load-bearing rather than
    // advisory. The system enforces it — no `WS_EX_ACCEPTFILES`, no
    // message — so the message here is one the system would never send, and
    // what is under test is the backend's own half of the gate.
    let mut shell = shell();
    let window = window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);

    send_drop(hwnd, &[r"C:\unwanted.png"], 5, 5);
    assert!(
        pump_drops(&mut shell).is_empty(),
        "the descriptor said no, and that is the answer"
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn the_drop_registration_survives_a_trip_through_borderless() {
    // `DragAcceptFiles` sets `WS_EX_ACCEPTFILES`, and a mode change
    // *rewrites the extended style word*. Carrying the bit is what stops
    // drops silently ceasing to arrive the first time a window goes
    // fullscreen — with nothing anywhere reporting it.
    let mut shell = shell();
    let window = drop_window(&mut shell);
    shell.pump(&mut |_| {});
    let hwnd = hwnd_of(&shell, window);
    let accepts = || {
        // SAFETY: reading this shell's own window's extended style.
        let ex_style = unsafe { ffi::GetWindowLongPtrW(hwnd, value::GWL_EX_STYLE) } as u32;
        ex_style & super::super::super::ffi::style::EX_ACCEPT_FILES
    };
    assert_ne!(accepts(), 0, "created with drops accepted");

    let primary = shell
        .monitors()
        .iter()
        .find(|monitor| monitor.is_primary)
        .expect("a primary monitor")
        .id;
    shell
        .set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(primary),
            },
        )
        .expect("borderless");
    assert_ne!(accepts(), 0, "the style rewrite carried the bit");
    shell
        .set_mode(window, DisplayMode::Windowed)
        .expect("and back");
    assert_ne!(accepts(), 0);
    shell.pump(&mut |_| {});

    // And it still works, which is the thing the bit is a proxy for.
    send_drop(hwnd, &[r"C:\after.ron"], 7, 8);
    let dropped = pump_drops(&mut shell);
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(dropped[0].1, PathBuf::from(r"C:\after.ron"));
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn opening_the_clipboard_reports_how_it_went_and_always_closes_it() {
    // The mechanism, not a wall clock: an open that took it first time and
    // one that retried seven times take indistinguishable amounts of time on
    // a loaded runner, and only `Opened` can say which happened. What is
    // asserted is that it was not *refused* and that the guard's `Drop` ran
    // — the second being what stops this process locking every other
    // application out of the clipboard.
    // Deliberately no "nothing is open before we start" precondition: this
    // test is *about* contention — it asserts the open was not refused —
    // and a foreign process holding the clipboard is the case the retry
    // budget exists for, not a reason to fail before starting.
    let mut shell = shell();
    let window = window(&mut shell);
    let hwnd = hwnd_of(&shell, window);

    let opened = {
        let board = super::super::super::clipboard::Clipboard::open(hwnd)
            .expect("an idle desktop lets a process open the clipboard");
        assert!(clipboard_held_by(hwnd), "held for the guard's lifetime");
        board.opened()
    };
    assert!(
        !clipboard_held_by(hwnd),
        "and given back the moment the guard leaves scope"
    );
    assert!(
        !matches!(opened, Opened::Refused { .. }),
        "another process held the clipboard for the whole budget: {opened:?}"
    );
    if let Opened::After { attempts } = opened {
        assert!(
            attempts <= super::super::super::clipboard::OPEN_ATTEMPTS,
            "the retry is bounded: {attempts}"
        );
    }
}
