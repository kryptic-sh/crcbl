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

use crcbl_shell::wayland_test_support::{
    DragSource,
    MAX_PENDING_CLIPBOARD_WRITES,
    VirtualInput,
};
use crcbl_shell::{
    ButtonState,
    CloseReply,
    DisplayMode,
    KeyCode,
    LogicalPoint,
    LogicalRect,
    LogicalSize,
    Margins,
    PanelAnchor,
    PanelDesc,
    PanelKeyboard,
    PanelLayer,
    PhysicalRect,
    PhysicalSize,
    PopupDesc,
    PopupInput,
    PopupPlacement,
    Reserve,
    Shell,
    ShellCaps,
    ShellError,
    ShellEvent,
    WindowDesc,
    WindowId,
    WindowRole,
};

use harness::{
    APP_ID,
    Compositor,
    LAYOUT_SIZE,
    OUTPUT_NAME,
    OUTPUT_SIZE,
    OutputScale,
    SECOND_OUTPUT_NAME,
    SECOND_OUTPUT_SIZE,
    SECOND_OUTPUT_X,
    SLOWEST_PUMP,
    Session,
    TILED_APP_ID,
    WAIT,
    compositor,
    desc,
    evdev,
    panel,
    tiled,
    wait_for_output,
    wm_focus,
    wm_focus_first_output,
    wm_output_enabled,
    wm_output_scale,
};

#[path = "wayland_e2e/harness.rs"]
mod harness;
#[path = "wayland_e2e/input.rs"]
mod input;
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

// ---------------------------------------------------------------------------
// P0.5c — clipboard and drag-and-drop, with a real second client
// ---------------------------------------------------------------------------

/// The `app_id` of the *peer* client, so `swaymsg` can tell the two apart when
/// a test has to move keyboard focus between them.
const PEER_APP_ID: &str = "sh.kryptic.crcbl.e2e.peer";

/// A window belonging to the peer client.
fn peer_desc(title: &str) -> WindowDesc<'_> {
    WindowDesc {
        title,
        app_id: PEER_APP_ID,
        size: LogicalSize::new(480.0, 320.0),
        ..WindowDesc::default()
    }
}

/// Moves keyboard focus to the named application, and fails if sway will not.
///
/// Focus is load-bearing rather than cosmetic here: `wl_data_device.selection`
/// is delivered **only** to the client with keyboard focus on that seat, so a
/// clipboard test that does not control focus is testing nothing.
fn focus_app(app_id: &str) {
    // Anchored, and with the dots escaped: sway matches criteria as **regular
    // expressions**, unanchored, so a bare `sh.kryptic.crcbl.e2e` also matches
    // `sh.kryptic.crcbl.e2e.peer` — and focusing "either of the two windows"
    // is not a test, it is a coin flip.
    assert!(
        wm_focus(app_id),
        "swaymsg could not focus {app_id}; the clipboard tests need it and must \
         not quietly pass without it"
    );
}

impl Session {
    /// Every file dropped so far.
    fn drops(&self) -> Vec<(std::path::PathBuf, Option<crcbl_shell::PhysicalPoint>)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::DroppedFile { path, position, .. } => Some((path.clone(), *position)),
                _ => None,
            })
            .collect()
    }

    /// A focused, mapped window with a keyboard on its seat, and **not**
    /// fullscreen.
    ///
    /// The clipboard needs focus (that is where `wl_data_device.selection` is
    /// delivered) and a serial (that is what `set_selection` quotes), and
    /// neither needs the pointer. Fullscreen is worse than unnecessary here: a
    /// fullscreen window on sway keeps focus when a second client maps a
    /// window, so a peer would never receive the selection at all.
    fn with_keyboard(&mut self, title: &str) -> (WindowId, VirtualInput) {
        let window = self.create_mapped(&desc(title, LogicalSize::new(640.0, 360.0)));
        let input = VirtualInput::attach(&*self.shell, window).expect("virtual devices");
        // Waited for by *typing*, not by reading `WindowState::focused`. The
        // flag is already true from `xdg_toplevel.state.activated`, which a
        // compositor sets before the seat even has a keyboard — and what a
        // clipboard write needs is not focus, it is a **serial**, which only a
        // real input event carries. A key that comes back is proof of both.
        let deadline = Instant::now() + WAIT;
        loop {
            input.tap(evdev::KEY_A);
            self.pump();
            if self
                .events
                .iter()
                .any(|event| matches!(event, ShellEvent::Key { .. }))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for a key to reach {title}, so the seat has \
                 no serial to claim the selection with"
            );
            self.shell.wait_events(Some(Duration::from_millis(20)));
        }
        self.take_names();
        (window, input)
    }

    /// A focused, mapped, fullscreen window with input devices, which either
    /// does or does not accept drops.
    fn dropping_window(&mut self, title: &str, accept_drops: bool) -> (WindowId, VirtualInput) {
        self.with_input_desc(&WindowDesc {
            accept_drops,
            ..desc(title, LogicalSize::new(640.0, 360.0))
        })
    }

    /// A mapped window on this connection that the compositor has focused.
    fn mapped_peer_window(&mut self, title: &str) -> WindowId {
        let window = self.create_mapped(&peer_desc(title));
        // Explicitly, rather than trusting sway's new-window focus policy,
        // which depends on what else is on the workspace.
        focus_app(PEER_APP_ID);
        self.pump_until("the peer window to be focused", |session| {
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.focused)
        });
        window
    }
}

/// Pumps two clients until `ready`, or fails naming what never happened.
///
/// Both have to be pumped: a clipboard transfer is one client writing while the
/// other reads, and a test that only drove the reader would deadlock against
/// its own peer — which is exactly the failure a blocking implementation has
/// against a real one.
fn pump_pair(
    ours: &mut Session,
    peer: &mut Session,
    what: &str,
    ready: impl Fn(&Session, &Session) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    loop {
        ours.pump();
        peer.pump();
        if ready(ours, peer) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT:?} waiting for {what}; ours: {:?}, peer: {:?}",
            ours.names(),
            peer.names()
        );
        ours.shell.wait_events(Some(Duration::from_millis(10)));
        peer.shell.wait_events(Some(Duration::from_millis(10)));
    }
}

/// Pastes once, and returns the bytes.
///
/// **There is no retry loop here, and that is the assertion.** Before P0.5c's
/// seam revision there had to be one: `wl_data_device.selection` is
/// asynchronous and focus-gated, so a request issued a moment early was
/// answered "there is nothing to paste", and only asking again got the bytes —
/// a loop no editor's paste command would ever contain. The backend now holds
/// the request until it can answer it, so one request is enough, and anything
/// other than [`ClipboardContent::Bytes`] here is a regression rather than a
/// reason to ask again.
fn paste_bytes(
    ours: &mut Session,
    mut peer: Option<&mut Session>,
    window: WindowId,
    mime: crcbl_shell::MimeType,
    what: &str,
) -> (crcbl_shell::ReceivedMime, Vec<u8>) {
    let request = ours
        .shell
        .clipboard_request(window, mime)
        .expect("clipboard capability");
    let deadline = Instant::now() + WAIT;
    loop {
        ours.pump();
        if let Some(peer) = peer.as_deref_mut() {
            peer.pump();
        }
        if let Some((spelling, content)) = ours.clipboard_answer(request) {
            let crcbl_shell::ClipboardContent::Bytes(bytes) = content else {
                panic!(
                    "{what} was answered {} on the first and only request; \
                     the seam is back to making consumers retry",
                    content.name()
                );
            };
            return (spelling, bytes);
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; events: {:?}",
            ours.names()
        );
        ours.shell.wait_events(Some(Duration::from_millis(10)));
        if let Some(peer) = peer.as_deref_mut() {
            peer.shell.wait_events(Some(Duration::from_millis(10)));
        }
    }
}

/// We publish a selection and a genuinely separate Wayland client reads it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_selection_we_publish_is_read_by_another_client() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e copy");

    // `set_selection` quotes an input serial, so a window that has never been
    // touched cannot claim the clipboard. This one has keyboard focus, which is
    // where its serial comes from.
    session
        .shell
        .clipboard_offer(
            window,
            &[
                crcbl_shell::ClipboardOffer::text("engine text"),
                crcbl_shell::ClipboardOffer::ron("(node:1)"),
            ],
        )
        .expect("claiming the selection");
    session.pump();

    // A second connection is a second client as far as the compositor is
    // concerned: its own `wl_data_device`, its own offers, its own everything.
    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e paste");

    // The peer only receives `wl_data_device.selection` once it has focus,
    // which mapping its window gave it.
    let (mime, data) = paste_bytes(
        &mut peer,
        Some(&mut session),
        peer_window,
        crcbl_shell::MimeType::CrcblRon,
        "the peer's paste",
    );
    assert_eq!(
        data, b"(node:1)",
        "the lossless engine format crossed the compositor intact"
    );
    assert_eq!(mime.as_str(), "application/x-crcbl+ron");

    // The other half of "offer both": a peer that wants text gets text, from
    // the same selection, without a second copy.
    let (_, text) = paste_bytes(
        &mut peer,
        Some(&mut session),
        peer_window,
        crcbl_shell::MimeType::TextUtf8,
        "the peer's text paste",
    );
    assert_eq!(text, b"engine text");

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// Another client publishes, we read — including a format this engine cannot
/// name and a spelling it would never produce.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_peers_selection_arrives_spelled_the_way_the_peer_spelled_it() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e paste");

    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e copy");
    // Bare `text/plain` — the spelling GTK and every X11 client use, and one
    // `MimeType::TextUtf8` never produces — plus a vendor format the engine has
    // no variant for at all. This is what `ReceivedMime` exists for.
    peer.shell
        .clipboard_offer(
            peer_window,
            &[
                crcbl_shell::ClipboardOffer {
                    mime: crcbl_shell::MimeType::Other("text/plain"),
                    bytes: b"from another application",
                },
                crcbl_shell::ClipboardOffer {
                    mime: crcbl_shell::MimeType::Other("application/vnd.some-editor.scene+json"),
                    bytes: b"{\"scene\":1}",
                },
            ],
        )
        .expect("the peer claims the selection");
    peer.pump();

    // The selection reaches us only when we have focus again.
    focus_app(APP_ID);
    pump_pair(&mut session, &mut peer, "focus to come back", |ours, _| {
        ours.shell
            .window_state(window)
            .is_ok_and(|state| state.focused)
    });

    let (mime, data) = paste_bytes(
        &mut session,
        Some(&mut peer),
        window,
        crcbl_shell::MimeType::TextUtf8,
        "our paste",
    );
    assert_eq!(data, b"from another application");
    assert_eq!(
        mime.as_str(),
        "text/plain",
        "the peer's spelling survives; canonicalizing it would make an X11 \
         backend answer a target atom nobody asked for"
    );
    assert!(
        mime.matches(crcbl_shell::MimeType::TextUtf8),
        "and a paste handler asking for utf-8 text still recognises it"
    );
    assert_ne!(
        mime,
        crcbl_shell::ReceivedMime::from(crcbl_shell::MimeType::TextUtf8),
        "which is not the same thing as being equal to our own spelling"
    );

    // A format the engine cannot name in its own source is still readable, and
    // still reported with the string the peer chose.
    let (mime, data) = paste_bytes(
        &mut session,
        Some(&mut peer),
        window,
        crcbl_shell::MimeType::Other("application/vnd.some-editor.scene+json"),
        "the foreign paste",
    );
    assert_eq!(data, b"{\"scene\":1}");
    assert_eq!(mime.recognized(), None, "not a format the engine knows");
    assert_eq!(mime.as_str(), "application/vnd.some-editor.scene+json");

    // A format nobody offered is an answer, not an error, and not a hang.
    let missing = session
        .shell
        .clipboard_request(window, crcbl_shell::MimeType::UriList)
        .expect("clipboard capability");
    pump_pair(&mut session, &mut peer, "the empty answer", |ours, _| {
        ours.clipboard_answer(missing).is_some()
    });
    assert_eq!(
        session.clipboard_answer(missing).expect("answered").1,
        crcbl_shell::ClipboardContent::Empty,
        "the clipboard is readable and holds no uri-list — an answer, not a failure"
    );

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// A peer that takes the descriptor and never writes must not stall the frame
/// loop — and must eventually answer.
///
/// This is the failure a blocking `read` on the event-loop thread turns into a
/// hang, and there is no protocol event for it: the transfer is over a pipe the
/// compositor only brokered.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_peer_that_never_writes_does_not_block_the_event_loop() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e stall");

    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e stall peer");
    peer.shell
        .clipboard_offer(
            peer_window,
            &[crcbl_shell::ClipboardOffer::text("never delivered")],
        )
        .expect("the peer claims the selection");
    peer.pump();

    focus_app(APP_ID);
    pump_pair(&mut session, &mut peer, "focus to come back", |ours, _| {
        ours.shell
            .window_state(window)
            .is_ok_and(|state| state.focused)
    });

    // From here the peer is never pumped again: its `wl_data_source.send`
    // arrives and is never serviced, so nothing is ever written to the pipe.
    let request = session
        .shell
        .clipboard_request(window, crcbl_shell::MimeType::TextUtf8)
        .expect("clipboard capability");

    session.slowest_pump = Duration::ZERO;
    let deadline = Instant::now() + Duration::from_secs(8);
    while session.clipboard_answer(request).is_none() {
        session.pump();
        assert!(
            Instant::now() < deadline,
            "a stalled transfer must answer rather than staying outstanding forever"
        );
        // A short blocking wait, which is what an editor idling at zero frames
        // per second does. It must not swallow the transfer's deadline.
        session.shell.wait_events(Some(Duration::from_millis(20)));
    }
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "no single pump may wait on the peer; the slowest took {:?}",
        session.slowest_pump
    );
    assert_eq!(
        session.clipboard_answer(request).expect("answered").1,
        crcbl_shell::ClipboardContent::Unavailable,
        "a transfer that never delivered is a failure, not an empty clipboard — \
         there is something on it, we just could not get it"
    );

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// A drop delivers a real path, parsed out of a `text/uri-list`.
///
/// The drag is started by [`DragSource`], which is harness scaffolding rather
/// than shell — see its docs for why the drag *source* is not in this slice.
/// The payload is transferred over a pipe between two objects on the same
/// connection, which is also the self-transfer case that deadlocks a backend
/// reading on its event-loop thread.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_drop_delivers_a_path_parsed_out_of_a_uri_list() {
    let mut session = Session::open();
    let (window, input) = session.dropping_window("crcbl e2e drop", true);
    let mut drag = DragSource::attach(&*session.shell, window).expect("drag origin");

    // The implicit grab: a press over our own surface, which is what a
    // compositor requires before it will start a drag at all.
    input.move_to(400, 300, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    session.pump_until("the button press to reach the drag origin", |_| {
        drag.press_serial() != 0
    });

    // Two files and a comment line, with a percent-encoded space: what a file
    // manager sends, rather than what is convenient to parse.
    let uri_list = b"#dropped\r\nfile:///tmp/crcbl%20e2e.ron\r\nfile:///tmp/second.png\r\n";
    drag.start(&*session.shell, window, c"text/uri-list", uri_list)
        .expect("start_drag");
    session.settle(Duration::from_millis(200));

    // Move under the grab so the compositor sends `enter`/`motion`, then let go.
    input.move_to(900, 500, LAYOUT_SIZE);
    session.settle(Duration::from_millis(100));
    input.button(evdev::BTN_LEFT, false);

    session.pump_until("the dropped files", |session| session.drops().len() >= 2);
    let drops = session.drops();
    assert_eq!(
        drops[0].0,
        std::path::PathBuf::from("/tmp/crcbl e2e.ron"),
        "percent-encoding is decoded and the comment line is not a file"
    );
    assert_eq!(drops[1].0, std::path::PathBuf::from("/tmp/second.png"));
    let position = drops[0].1.expect("a drop has a position");
    assert!(
        position.x > 0.0 && position.y > 0.0,
        "the drop position is where the pointer was, in window pixels: {position:?}"
    );
    assert!(
        drag.was_asked_for_data(),
        "the source was asked for the payload, so the transfer was real"
    );

    drop(drag);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// A window that did not ask for drops does not get them.
///
/// `WindowDesc::accept_drops` is off by default, and the reason it is a request
/// rather than a note is here: the source is told we accept nothing, so its
/// cursor says so, and the payload is never even read.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_window_that_did_not_ask_for_drops_receives_none() {
    let mut session = Session::open();
    let (window, input) = session.dropping_window("crcbl e2e no drop", false);
    let mut drag = DragSource::attach(&*session.shell, window).expect("drag origin");

    input.move_to(400, 300, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    session.pump_until("the button press to reach the drag origin", |_| {
        drag.press_serial() != 0
    });
    drag.start(
        &*session.shell,
        window,
        c"text/uri-list",
        b"file:///tmp/rejected.ron\r\n",
    )
    .expect("start_drag");
    session.settle(Duration::from_millis(200));
    input.move_to(900, 500, LAYOUT_SIZE);
    session.settle(Duration::from_millis(100));
    input.button(evdev::BTN_LEFT, false);

    // The only way to assert that something does *not* happen is to wait.
    session.settle(Duration::from_millis(800));
    assert!(
        session.drops().is_empty(),
        "a window without accept_drops must not receive DroppedFile: {:?}",
        session.drops()
    );
    assert!(
        !drag.was_asked_for_data(),
        "and the payload must never even be requested"
    );

    drop(drag);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Pasting our **own** selection, which is the case that deadlocks a backend
/// that reads on the event-loop thread.
///
/// The compositor asks *this* client for the bytes, over a pipe *this* client
/// is reading, on the connection it is pumping. A blocking read waits for a
/// write that only a later pump could perform, and a blocking write waits for a
/// read that only a later pump could perform; the payload here is eight times
/// the size of a pipe buffer, so both halves have to be interleaved for it to
/// complete at all. The windowing rules' clipboard notes
/// (`docs/backends.md`) name the same hazard for X11, where the owner answering its own `ConvertSelection` is the
/// textbook deadlock.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_client_can_paste_its_own_selection_without_deadlocking() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e self paste");

    // 512 KiB — a Linux pipe holds 64.
    let payload: String = core::iter::repeat_n("crcbl", 512 * 1024 / 5 + 1).collect();
    session
        .shell
        .clipboard_offer(window, &[crcbl_shell::ClipboardOffer::text(&payload)])
        .expect("claiming the selection");
    session.pump();

    session.slowest_pump = Duration::ZERO;
    let (mime, data) = paste_bytes(
        &mut session,
        None,
        window,
        crcbl_shell::MimeType::TextUtf8,
        "our own selection, pasted back",
    );
    assert_eq!(
        data.len(),
        payload.len(),
        "every byte came back, across as many pipe-fulls as it took"
    );
    assert_eq!(data, payload.as_bytes());
    assert!(mime.matches(crcbl_shell::MimeType::TextUtf8));
    assert!(
        session.slowest_pump < SLOWEST_PUMP,
        "no single pump may stall on the transfer; the slowest took {:?}",
        session.slowest_pump
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// A read issued while another client has focus is **held** until focus comes
/// back, and then answered with the bytes.
///
/// This is the exact race that used to be papered over by a retry loop in the
/// suite, driven deliberately instead: at the moment of asking, this client
/// cannot see the clipboard at all, and the seam's obligation 5 is that the
/// request waits rather than being answered "there is nothing to paste".
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_read_issued_before_the_clipboard_is_readable_is_held_not_answered_empty() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e held");

    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e held peer");
    peer.shell
        .clipboard_offer(
            peer_window,
            &[crcbl_shell::ClipboardOffer::text("published while focused")],
        )
        .expect("the peer claims the selection");
    peer.pump();

    // The peer has focus, so this client is not told what is on the clipboard.
    // The seam says so out loud rather than leaving it to be discovered.
    pump_pair(
        &mut session,
        &mut peer,
        "focus to move to the peer",
        |ours, _| !ours.shell.clipboard_readable(window),
    );
    assert!(
        !session.shell.clipboard_readable(window),
        "a background window cannot read the Wayland clipboard"
    );

    let request = session
        .shell
        .clipboard_request(window, crcbl_shell::MimeType::TextUtf8)
        .expect("a read is still accepted — it is held, not refused");
    // Held: several frames go by with no answer at all. Answering `Empty` here
    // would be the lie the whole revision exists to prevent.
    for _ in 0..10 {
        session.pump();
        peer.pump();
        assert!(
            session.clipboard_answer(request).is_none(),
            "an unreadable clipboard must not be answered as an empty one"
        );
        session.shell.wait_events(Some(Duration::from_millis(5)));
    }

    // Focus returns — which is all that was missing — and the *same* request
    // answers, with no second request from the caller.
    focus_app(APP_ID);
    pump_pair(
        &mut session,
        &mut peer,
        "the held read to answer",
        |ours, _| ours.clipboard_answer(request).is_some(),
    );
    let (_, content) = session.clipboard_answer(request).expect("answered");
    assert_eq!(
        content.bytes(),
        Some(&b"published while focused"[..]),
        "the held request was answered with the bytes, not with Empty"
    );
    assert!(
        session.shell.clipboard_readable(window),
        "and the clipboard reads as readable again"
    );

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// Claiming the clipboard without an input serial is refused by name.
///
/// Not a bug and not a backend quirk: a Wayland client may not take the
/// selection without a serial from real user input, which is what stops a
/// background process stealing the clipboard. The seam has a named error for it
/// so that a caller can tell "ask the user to press the key again" apart from
/// "this is broken", and so that an X11 backend which never returns it is
/// obviously correct.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn claiming_the_clipboard_without_user_input_is_refused_by_name() {
    let mut session = Session::open();
    // A window that exists and has never been touched: no key, no button, so
    // no serial on any seat.
    let window = session.create(&desc("crcbl e2e serial", LogicalSize::new(320.0, 240.0)));
    session.pump_until("the first configure", |session| {
        session.size(window).is_some()
    });

    let refused = session
        .shell
        .clipboard_offer(window, &[crcbl_shell::ClipboardOffer::text("stolen")]);
    assert!(
        matches!(refused, Err(ShellError::NeedsUserInteraction { .. })),
        "expected a named refusal, got {refused:?}"
    );

    session.shell.destroy_window(window).expect("destroy");
}

/// A peer that asks for the selection more times than this client will hold
/// payloads for is **answered every time** — and the requests past the cap are
/// answered with nothing.
///
/// `fd::Writes::push` refuses the *newest* payload once
/// [`MAX_PENDING_CLIPBOARD_WRITES`] are in flight and drops its `Writing`,
/// which closes the descriptor the compositor brokered. The peer reads
/// end-of-file with no bytes before it.
///
/// **The empty answer is the correct behaviour, not a bug**, and the two
/// alternatives are what make it so: a request left unanswered leaves the peer
/// blocked on a pipe until its own timeout, and evicting an *older* payload
/// instead would truncate a paste that was already arriving. What the cap
/// exists for is that the peer decides how many times to ask, so answering
/// faithfully multiplies this selection by another process's descriptor limit.
///
/// Which answer is which, and why each half is here:
///
/// * The first [`MAX_PENDING_CLIPBOARD_WRITES`] requests come back with every
///   byte of the selection. Without that half, a test where *nothing* was
///   delivered would pass just as well as one where the cap worked.
/// * The one past the cap comes back `Bytes` and **empty** — deliberately not
///   [`crcbl_shell::ClipboardContent::Empty`], which would mean the clipboard
///   does not hold this format and would be the answer if the request had
///   never become a `receive` at all, and not `Unavailable`, which would mean
///   the transfer broke.
/// * It comes back **first**, before any of the full ones. Its descriptor was
///   closed at the instant it was refused, while the other payloads were one
///   pipe-full into a selection that takes many. An empty answer arriving
///   *after* a full one would be a request that reached the owner late and was
///   accepted into a slot a finished payload had freed — an empty answer for a
///   different reason.
/// * And a paste issued after the storm drains comes back whole, so the cap is
///   a refusal while the list is full rather than a source this broke.
///
/// The concurrency is the point, and it is why this is not a loop around
/// [`paste_bytes`]: that asks once and waits, so it never has two payloads in
/// flight. Here every `wl_data_offer.receive` is issued before either client
/// is pumped again, and the two [`roundtrip`](crcbl_shell::wayland_test_support::roundtrip)s
/// are what make the order between the two connections a fact rather than a race.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_peer_asking_past_the_pending_write_cap_is_answered_with_nothing() {
    let mut session = Session::open();
    let (window, input) = session.with_keyboard("crcbl e2e write cap");

    // Bigger than a pipe, which is what keeps the payloads *pending*: one that
    // fitted would be written whole on the owner's first pass, finish, and
    // leave the list — freeing the slot this test needs filled. A Linux pipe
    // holds 64 KiB, so this is eight pipe-fulls.
    const PIPE_CAPACITY: usize = 64 * 1024;
    let payload: String = core::iter::repeat_n("crcbl", 8 * PIPE_CAPACITY / 5 + 1).collect();
    session
        .shell
        .clipboard_offer(window, &[crcbl_shell::ClipboardOffer::text(&payload)])
        .expect("claiming the selection");
    session.pump();

    let mut peer = Session::open();
    let peer_window = peer.mapped_peer_window("crcbl e2e write cap peer");
    // Readable *before* the first request, so every one of them issues a
    // `receive` on the spot. A request made while the clipboard is not readable
    // is held instead — see
    // `a_read_issued_before_the_clipboard_is_readable_is_held_not_answered_empty`
    // — and a held read is one that never reaches the cap at all.
    pump_pair(
        &mut session,
        &mut peer,
        "the peer to be told what is on the clipboard",
        |_, peer| peer.shell.clipboard_readable(peer_window),
    );

    session.slowest_pump = Duration::ZERO;
    peer.slowest_pump = Duration::ZERO;

    // One more than the cap, and every one of them issued before either client
    // is pumped: this is the shape the bound is about — several payloads in
    // flight at once — and a pump in this loop would let the peer drain a pipe.
    let requests: Vec<crcbl_shell::ClipboardRequestId> = (0..=MAX_PENDING_CLIPBOARD_WRITES)
        .map(|_| {
            peer.shell
                .clipboard_request(peer_window, crcbl_shell::MimeType::TextUtf8)
                .expect("clipboard capability")
        })
        .collect();
    assert_eq!(requests.len(), MAX_PENDING_CLIPBOARD_WRITES + 1);

    // The compositor has now processed all of them, so every
    // `wl_data_source.send` they produce is queued on the owner's connection…
    crcbl_shell::wayland_test_support::roundtrip(&*peer.shell, peer_window)
        .expect("peer roundtrip");
    // …and the owner has dispatched all of them into its event sink, so the
    // single pump below pushes every one through the cap in one batch. Without
    // this pair the test would be waiting on the compositor's scheduling to
    // deliver the last request before the peer starts draining, which is a race
    // rather than a test.
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, window).expect("owner roundtrip");
    session.pump();

    pump_pair(
        &mut session,
        &mut peer,
        "every clipboard request to be answered",
        |_, peer| {
            requests
                .iter()
                .all(|request| peer.clipboard_answer(*request).is_some())
        },
    );

    // Within the cap: the whole selection, every time.
    for (index, request) in requests[..MAX_PENDING_CLIPBOARD_WRITES].iter().enumerate() {
        let (mime, content) = peer.clipboard_answer(*request).expect("answered");
        assert_eq!(
            content.bytes().map(<[u8]>::len),
            Some(payload.len()),
            "request {index} is within the cap and must carry the whole selection, \
             got {} of {} bytes",
            content.bytes().map_or(0, <[u8]>::len),
            payload.len()
        );
        assert!(
            content.bytes() == Some(payload.as_bytes()),
            "request {index} came back the right length and the wrong bytes"
        );
        assert!(mime.matches(crcbl_shell::MimeType::TextUtf8));
    }

    // Past it: an answer, and an empty one.
    let refused = *requests.last().expect("one past the cap");
    let (mime, content) = peer.clipboard_answer(refused).expect("answered");
    assert!(
        matches!(&content, crcbl_shell::ClipboardContent::Bytes(bytes) if bytes.is_empty()),
        "the request past the cap is answered with a completed read of nothing — \
         Empty would mean the clipboard does not hold this format, and Unavailable \
         would mean the transfer broke; got {} carrying {} bytes",
        content.name(),
        content.bytes().map_or(0, <[u8]>::len)
    );
    assert!(
        mime.matches(crcbl_shell::MimeType::TextUtf8),
        "and it is answered on the format the peer asked for, which only a real \
         `receive` against a live offer produces: a request that never got that \
         far would have been answered Empty without one"
    );

    // The refusal closed its descriptor at push time, so its end-of-file was
    // waiting before the peer read a byte; the payloads that were accepted take
    // many pipe-fulls. So the empty answer is the *first* one, and one that
    // arrived later would be a request accepted into a freed slot instead.
    let arrivals: Vec<crcbl_shell::ClipboardRequestId> = peer
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::ClipboardData { request, .. } => Some(*request),
            _ => None,
        })
        .collect();
    assert_eq!(
        arrivals.first(),
        Some(&refused),
        "the refused request must answer before any accepted one; arrivals: {arrivals:?}, \
         refused: {refused:?}"
    );

    // The cap refuses while the list is full. It does not damage the selection:
    // with the storm drained, an ordinary paste is whole again.
    let (_, after) = paste_bytes(
        &mut peer,
        Some(&mut session),
        peer_window,
        crcbl_shell::MimeType::TextUtf8,
        "a paste after the storm cleared",
    );
    assert!(
        after == payload.as_bytes(),
        "the selection survived the refusal: got {} bytes of {}",
        after.len(),
        payload.len()
    );

    // And none of it was done by blocking the frame loop — a cap that answered
    // by waiting for a slot would show up here rather than in the bytes.
    assert!(
        session.slowest_pump < SLOWEST_PUMP && peer.slowest_pump < SLOWEST_PUMP,
        "no single pump may wait on the peer; ours {:?}, peer {:?}",
        session.slowest_pump,
        peer.slowest_pump
    );

    drop(input);
    peer.shell.destroy_window(peer_window).expect("destroy");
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

// ---------------------------------------------------------------------------
// Panels — wlr-layer-shell
// ---------------------------------------------------------------------------

/// Destroying a window takes it off the screen, which only the compositor
/// can say: a window freed on the client alone stays in sway's tree, still
/// holding its tile, until the connection closes.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_destroyed_window_gives_its_tile_back() {
    let mut session = Session::open();
    let first = session.create_mapped(&tiled("crcbl e2e tile one"));
    let second = session.create_mapped(&tiled("crcbl e2e tile two"));
    let half = PhysicalSize::new(OUTPUT_SIZE.width / 2, OUTPUT_SIZE.height);
    session.pump_until("two tiles side by side", |session| {
        session.size(first) == Some(half) && session.size(second) == Some(half)
    });

    session.shell.destroy_window(first).expect("destroy");
    session.pump_until("the survivor to take the whole output", |session| {
        session.size(second) == Some(OUTPUT_SIZE)
    });
    session.shell.destroy_window(second).expect("destroy");
}

/// The bar lyr is: a panel across the top that reserves its height, so tiled
/// windows stop below it, and gives the height back when it goes.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_reserving_panel_takes_its_edge_from_tiled_windows_and_gives_it_back() {
    const HEIGHT: u32 = 30;
    let mut session = Session::open();
    assert!(
        session
            .shell
            .caps()
            .contains(ShellCaps::PANEL | ShellCaps::PANEL_RESERVE),
        "sway implements wlr-layer-shell"
    );
    let window = session.create_mapped(&tiled("crcbl e2e beside the bar"));
    session.pump_until("the tiled window to fill the output", |session| {
        session.size(window) == Some(OUTPUT_SIZE)
    });

    let monitor = session.monitor_named(OUTPUT_NAME).id;
    let bar = session.create(&panel(
        "crcbl e2e bar",
        LogicalSize::new(0.0, f64::from(HEIGHT)),
        PanelDesc {
            namespace: "crcbl-e2e-bar",
            monitor: Some(monitor),
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            reserve: Reserve::OwnExtent,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(bar).is_some()
    });
    assert_eq!(
        session.size(bar),
        Some(PhysicalSize::new(OUTPUT_SIZE.width, HEIGHT)),
        "stretched across the output by the compositor, at the height asked for"
    );
    let state = session.shell.window_state(bar).expect("live panel");
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));

    session.map(bar);
    let below = PhysicalSize::new(OUTPUT_SIZE.width, OUTPUT_SIZE.height - HEIGHT);
    session.pump_until("tiled windows to give up the bar's height", |session| {
        session.size(window) == Some(below)
    });

    session.shell.destroy_window(bar).expect("destroy");
    session.pump_until("the edge to come back", |session| {
        session.size(window) == Some(OUTPUT_SIZE)
    });
    session.shell.destroy_window(window).expect("destroy");
}

/// **S21: a bar on a fractionally scaled output is drawn at that scale.** A
/// panel is a layer surface, not an `xdg_toplevel`, and gets the same
/// fractional-scale and viewport objects; the compositor's logical width
/// (1920 / 1.5 = 1280) and the height asked for both come back at 1.5x.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_panel_on_a_fractional_output_is_configured_at_its_scale() {
    const HEIGHT: f64 = 30.0;
    let _restore = OutputScale;
    assert!(
        wm_output_scale(OUTPUT_NAME, "1.5"),
        "sway scales an output through IPC"
    );
    let mut session = Session::open();
    session.pump_until("the output's fractional scale", |session| {
        (session.monitor_named(OUTPUT_NAME).scale_factor - 1.5).abs() < 1e-9
    });
    let monitor = session.monitor_named(OUTPUT_NAME).id;
    let bar = session.create(&panel(
        "crcbl e2e scaled bar",
        LogicalSize::new(0.0, HEIGHT),
        PanelDesc {
            namespace: "crcbl-e2e-scaled-bar",
            monitor: Some(monitor),
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the bar's first configure", |session| {
        session.size(bar).is_some()
    });
    session.map(bar);
    session.pump_until("the bar's preferred scale", |session| {
        session
            .shell
            .window_state(bar)
            .expect("live bar")
            .scale_factor()
            .is_some_and(|scale| (scale - 1.0).abs() > 1e-9)
    });
    let state = session.shell.window_state(bar).expect("live bar");
    let scale = state.scale_factor().expect("configured");
    assert!(
        (scale - 1.5).abs() < 1e-9,
        "fractional-scale-v1 reaches a layer surface too, not the integer 2; got {scale}"
    );
    assert_eq!(
        state.size(),
        Some(PhysicalSize::new(OUTPUT_SIZE.width, 45)),
        "the output's 1280 logical pixels and the 30 asked for, both at 1.5"
    );
    session.shell.destroy_window(bar).expect("destroy");
}

/// lyr's bar on reload: the same panel made taller in place, configured at
/// its new height, with the tiled window giving up the new height too; a
/// change of namespace, and a window that is not a panel, are refused.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_reconfigured_panel_is_configured_at_its_new_height_and_reserves_it() {
    const HEIGHT: u32 = 30;
    const TALLER: u32 = 50;
    let mut session = Session::open();
    let window = session.create_mapped(&tiled("crcbl e2e beside the growing bar"));
    session.pump_until("the tiled window to fill the output", |session| {
        session.size(window) == Some(OUTPUT_SIZE)
    });

    let monitor = session.monitor_named(OUTPUT_NAME).id;
    let desc = PanelDesc {
        namespace: "crcbl-e2e-growing-bar",
        monitor: Some(monitor),
        anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
        reserve: Reserve::OwnExtent,
        ..PanelDesc::default()
    };
    let bar = session.create(&panel(
        "crcbl e2e growing bar",
        LogicalSize::new(0.0, f64::from(HEIGHT)),
        desc,
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(bar) == Some(PhysicalSize::new(OUTPUT_SIZE.width, HEIGHT))
    });
    session.map(bar);
    session.pump_until("tiled windows to give up the bar's height", |session| {
        session.size(window)
            == Some(PhysicalSize::new(
                OUTPUT_SIZE.width,
                OUTPUT_SIZE.height - HEIGHT,
            ))
    });

    session
        .shell
        .set_panel(bar, LogicalSize::new(0.0, f64::from(TALLER)), &desc)
        .expect("set_panel");
    // sway configures a layer surface from the handler of the commit that
    // changed it, so one roundtrip has the configure queued and one pump
    // applies it. Polling instead passed with `set_panel`'s own commit
    // removed: a later configure's acknowledging commit carried the pending
    // layer state. The roundtrip only queues what it reads, so nothing this
    // client sends between `set_panel` and the pump can stand in for it.
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, bar).expect("roundtrip");
    session.pump();
    assert_eq!(
        session.size(bar),
        Some(PhysicalSize::new(OUTPUT_SIZE.width, TALLER)),
        "the configure that answers set_panel's commit"
    );
    session.pump_until("tiled windows to give up the new height", |session| {
        session.size(window)
            == Some(PhysicalSize::new(
                OUTPUT_SIZE.width,
                OUTPUT_SIZE.height - TALLER,
            ))
    });

    let renamed = PanelDesc {
        namespace: "crcbl-e2e-renamed-bar",
        ..desc
    };
    assert!(
        matches!(
            session
                .shell
                .set_panel(bar, LogicalSize::new(0.0, 1.0), &renamed),
            Err(ShellError::InvalidDescriptor(_))
        ),
        "a layer surface's namespace is fixed"
    );
    assert!(
        matches!(
            session
                .shell
                .set_panel(window, LogicalSize::new(0.0, 1.0), &desc),
            Err(ShellError::InvalidDescriptor(_))
        ),
        "a toplevel is not a panel"
    );
    session.shell.destroy_window(bar).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// The size the panel-size tests' menu starts at.
const MENU_BIG: PhysicalSize = PhysicalSize::new(200, 150);

/// What they shrink it to.
const MENU_SMALL: PhysicalSize = PhysicalSize::new(100, 50);

/// `size` at scale 1, as `set_panel` takes it.
fn logical_of(size: PhysicalSize) -> LogicalSize {
    LogicalSize::new(f64::from(size.width), f64::from(size.height))
}

/// An overlay menu of its own size on the first output, configured at
/// [`MENU_BIG`] and given a buffer by `present`, so it is on screen.
///
/// Not [`Session::map`]: that draws a window again at every `Resized`, and
/// these tests choose which frame comes when.
fn shrinking_menu(
    session: &mut Session,
    namespace: &'static str,
    present: fn(&dyn Shell, WindowId, PhysicalSize) -> Result<(), ShellError>,
) -> (WindowId, PanelDesc<'static>) {
    let desc = PanelDesc {
        namespace,
        monitor: Some(session.monitor_named(OUTPUT_NAME).id),
        anchor: PanelAnchor::TOP | PanelAnchor::LEFT,
        layer: PanelLayer::Overlay,
        ..PanelDesc::default()
    };
    let menu = session.create(&panel(namespace, logical_of(MENU_BIG), desc));
    session.pump_until("the panel's first configure", |session| {
        session.size(menu) == Some(MENU_BIG)
    });
    present(&*session.shell, menu, MENU_BIG).expect("the first frame");
    // The `wl_surface.enter` that puts it on screen, read before set_panel.
    answered(session, menu);
    (menu, desc)
}

/// Everything the compositor has answered so far, applied: as in the growing
/// bar's test, a configure answering a commit is queued by one roundtrip and
/// applied by one pump, so none after this means nothing committed for one.
fn answered(session: &mut Session, window: WindowId) {
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, window).expect("roundtrip");
    session.pump();
}

/// The size the compositor last configured `window` at: what it has applied,
/// where [`Session::size`] is what the window was told.
fn compositor_size(session: &Session, window: WindowId) -> Option<PhysicalSize> {
    crcbl_shell::wayland_test_support::last_configure(&*session.shell, window).expect("live")
}

/// Whether the window was told `size` by a `Resized` since the events were
/// last taken.
fn told(session: &Session, window: WindowId, size: PhysicalSize) -> bool {
    session.events.iter().any(|event| {
        matches!(event, ShellEvent::Resized { window: resized, size: new, .. }
            if *resized == window && *new == size)
    })
}

/// lyr's menu shrinking: a panel on screen given a new size of its own is
/// told it at once, and takes it with the frame drawn at that size, not
/// before, so the compositor never has the old frame to stretch over the new
/// rectangle.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_panel_on_screen_takes_its_new_size_with_its_next_frame() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-shrinking-menu",
        crcbl_shell::wayland_test_support::present_at,
    );
    session.events.clear();

    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    answered(&mut session, menu);
    assert!(
        told(&session, menu, MENU_SMALL),
        "the size is the panel's own, so it is told at once: {:?}",
        session.names()
    );
    assert_eq!(session.size(menu), Some(MENU_SMALL));
    assert_eq!(
        compositor_size(&session, menu),
        Some(MENU_BIG),
        "the new size waits for a frame drawn at it"
    );

    crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_SMALL)
        .expect("present");
    session.pump_until("the compositor to configure the frame's size", |session| {
        compositor_size(session, menu) == Some(MENU_SMALL)
    });
    session.shell.destroy_window(menu).expect("destroy");
}

/// **A frame drawn before the caller heard of the new size carries none of
/// it.** The loop's frame in flight when `set_panel` is made is at the old
/// size; presented, it keeps the old geometry, and the frame at the new size
/// still lands it after.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_frame_at_the_old_size_carries_nothing_of_a_new_one() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-old-frame-menu",
        crcbl_shell::wayland_test_support::present_at,
    );
    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_BIG)
        .expect("a frame at the old size");
    answered(&mut session, menu);
    assert_eq!(
        compositor_size(&session, menu),
        Some(MENU_BIG),
        "the old frame's commit did not carry the new size"
    );

    crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_SMALL)
        .expect("a frame at the new size");
    session.pump_until("the compositor to configure the frame's size", |session| {
        compositor_size(session, menu) == Some(MENU_SMALL)
    });
    session.shell.destroy_window(menu).expect("destroy");
}

/// A later `set_panel` replaces the request waiting for its frame: asking
/// for that size again, or changing only a margin while it waits, waits too,
/// and a stretched request replaces it and is committed at once, with its
/// configure.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_later_set_panel_replaces_the_one_waiting() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-twice-shrunk-menu",
        crcbl_shell::wayland_test_support::present_at,
    );
    let moved = PanelDesc {
        margins: Margins {
            top: 10.0,
            left: 10.0,
            ..Margins::default()
        },
        ..desc
    };
    for (what, again) in [("the same size again", desc), ("a new margin", moved)] {
        session
            .shell
            .set_panel(menu, logical_of(MENU_SMALL), &desc)
            .expect("set_panel");
        session
            .shell
            .set_panel(menu, logical_of(MENU_SMALL), &again)
            .expect("set_panel again");
        answered(&mut session, menu);
        assert_eq!(
            compositor_size(&session, menu),
            Some(MENU_BIG),
            "{what} leaves the new size waiting for a frame drawn at it"
        );

        crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_SMALL)
            .expect("present");
        session.pump_until("the size the frame was drawn at", |session| {
            compositor_size(session, menu) == Some(MENU_SMALL)
        });
        // Back to the big size for the next case, the frame with it.
        session
            .shell
            .set_panel(menu, logical_of(MENU_BIG), &desc)
            .expect("set_panel back");
        crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_BIG)
            .expect("present");
        session.pump_until("the big size again", |session| {
            compositor_size(session, menu) == Some(MENU_BIG)
        });
    }

    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    let across_the_top = PanelDesc {
        anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
        ..desc
    };
    session
        .shell
        .set_panel(
            menu,
            LogicalSize::new(0.0, f64::from(MENU_SMALL.height)),
            &across_the_top,
        )
        .expect("set_panel stretched");
    answered(&mut session, menu);
    let stretched = PhysicalSize::new(OUTPUT_SIZE.width, MENU_SMALL.height);
    assert_eq!(
        compositor_size(&session, menu),
        Some(stretched),
        "a stretched request is committed at once, the waiting size with it gone"
    );
    assert_eq!(
        session.size(menu),
        Some(stretched),
        "and told by its configure"
    );
    session.shell.destroy_window(menu).expect("destroy");
}

/// Moves `input`'s pointer to `(x, y)` on the first output until `seen`
/// holds, or fails naming `what`.
///
/// The pointer is moved again each round, a pixel apart, rather than once:
/// the seat gains its pointer asynchronously after `VirtualInput::attach`, so
/// a first motion can come before the backend has a `wl_pointer` to hear it,
/// and Hyprland sends no `enter` for a motion to where the cursor already is.
fn point_until(
    session: &mut Session,
    input: &VirtualInput,
    (x, y): (u32, u32),
    what: &str,
    seen: impl Fn(&Session) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    for round in 0u32.. {
        input.move_to(x + round % 2, y, LAYOUT_SIZE);
        session.pump();
        if seen(session) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT:?} waiting for {what}; events so far: {:?}",
            session.names()
        );
        session.shell.wait_events(Some(Duration::from_millis(20)));
    }
}

/// Whether the pointer entered `window` near surface-local `x`.
fn entered_at(session: &Session, window: WindowId, x: u32) -> bool {
    session.events.iter().any(|event| match event {
        ShellEvent::PointerFocus {
            window: w,
            entered: true,
            position,
            ..
        }
        | ShellEvent::PointerMotion {
            window: w,
            abs: position,
            ..
        } => *w == window && position.is_some_and(|at| (at.x - f64::from(x)).abs() < 2.0),
        _ => false,
    })
}

/// **An input region set while a new size waits goes with its frame**, as
/// the pointer shows: before the frame, a point on the old menu outside the
/// new region is still the menu's; after it, a point inside the small menu but
/// outside the region is not. Committing the region at once would make the
/// first point not the menu's, and used to commit the waiting size with it,
/// onto the old buffer.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_input_region_set_while_a_size_waits_rides_with_its_frame() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-region-menu",
        crcbl_shell::wayland_test_support::present_at,
    );
    let input = VirtualInput::attach(&*session.shell, menu).expect("virtual devices");
    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    // The left half of the small menu.
    let half = MENU_SMALL.width / 2;
    let region = [PhysicalRect::new(0, 0, half, MENU_SMALL.height)];
    session
        .shell
        .set_input_region(menu, Some(&region))
        .expect("set_input_region");
    answered(&mut session, menu);
    session.take_names();

    // On the big menu still up, outside the region waiting for its frame.
    let beyond = (MENU_BIG.width - 20, MENU_BIG.height - 20);
    point_until(
        &mut session,
        &input,
        beyond,
        "the pointer on the old menu, its whole surface still taking it",
        |session| entered_at(session, menu, beyond.0),
    );
    assert_eq!(
        compositor_size(&session, menu),
        Some(MENU_BIG),
        "the region's commit did not carry the new size"
    );

    crcbl_shell::wayland_test_support::present_at(&*session.shell, menu, MENU_SMALL)
        .expect("present");
    session.pump_until("the size the frame was drawn at", |session| {
        compositor_size(session, menu) == Some(MENU_SMALL)
    });

    session.take_names();
    let inside = (half / 2, MENU_SMALL.height / 2);
    point_until(
        &mut session,
        &input,
        inside,
        "the pointer in the region",
        |session| entered_at(session, menu, inside.0),
    );
    session.take_names();
    point_until(
        &mut session,
        &input,
        (half + half / 2, MENU_SMALL.height / 2),
        "the pointer to leave the small menu outside its region",
        |session| {
            session.events.iter().any(|event| {
                matches!(event, ShellEvent::PointerFocus { window, entered: false, .. }
                    if *window == menu)
            })
        },
    );
    drop(input);
    session.shell.destroy_window(menu).expect("destroy");
}

/// **A panel whose frames never come through its hook takes a new size at
/// once**, as it did before frames carried their geometry: nothing would
/// ever send a size left waiting for one, and the configure is what tells it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_panel_presented_without_its_hook_takes_a_new_size_at_once() {
    let mut session = Session::open();
    let (menu, desc) = shrinking_menu(
        &mut session,
        "crcbl-e2e-raw-menu",
        crcbl_shell::wayland_test_support::present_raw,
    );
    session
        .shell
        .set_panel(menu, logical_of(MENU_SMALL), &desc)
        .expect("set_panel");
    answered(&mut session, menu);
    assert_eq!(
        compositor_size(&session, menu),
        Some(MENU_SMALL),
        "committed at once, with no frame"
    );
    assert_eq!(
        session.size(menu),
        Some(MENU_SMALL),
        "told by the configure"
    );
    session.shell.destroy_window(menu).expect("destroy");
}

/// The launcher pikr is: an unanchored overlay that takes the keyboard when it
/// maps, so the keys typed the moment it appears are its own.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_exclusive_panel_takes_the_keyboard_when_it_maps() {
    let mut session = Session::open();
    let size = LogicalSize::new(400.0, 300.0);
    assert!(
        session.shell.caps().contains(ShellCaps::TRANSPARENT),
        "a Wayland compositor blends a surface by its alpha"
    );
    let launcher = session.create(&WindowDesc {
        transparent: true,
        ..panel(
            "crcbl e2e launcher",
            size,
            PanelDesc {
                layer: PanelLayer::Overlay,
                keyboard: PanelKeyboard::Exclusive,
                ..PanelDesc::default()
            },
        )
    });
    assert!(
        session
            .shell
            .surface_target(launcher)
            .expect("live panel")
            .transparent(),
        "the surface target says the panel is transparent, so GpuContext asks for \
         premultiplied alpha"
    );
    session.pump_until("the panel's first configure", |session| {
        session.size(launcher).is_some()
    });
    let scale = session
        .shell
        .window_state(launcher)
        .expect("live panel")
        .scale_factor()
        .expect("configured");
    assert_eq!(
        session.size(launcher),
        Some(size.to_physical(scale)),
        "an unanchored panel is the size it asked for"
    );

    session.map(launcher);
    let input = VirtualInput::attach(&*session.shell, launcher).expect("virtual devices");
    session.pump_until("the panel to take the keyboard", |session| {
        session
            .shell
            .window_state(launcher)
            .is_ok_and(|state| state.focused)
    });

    session.take_names();
    input.tap(evdev::KEY_A);
    session.pump_until("the key, delivered to the panel", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    window,
                    state: ButtonState::Pressed,
                    ..
                } if *window == launcher
            )
        })
    });

    // A held key repeats on a panel exactly as on a toplevel.
    input.key(evdev::KEY_A, true);
    session.pump_until("a repeat on the panel", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    window,
                    repeat: true,
                    ..
                } if *window == launcher
            )
        })
    });
    input.key(evdev::KEY_A, false);

    drop(input);
    session.shell.destroy_window(launcher).expect("destroy");
}

/// An on-demand panel takes the keyboard when clicked, like a window, and
/// gives it up when the user focuses one: pikr's focus gained and lost.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_on_demand_panel_takes_the_keyboard_on_a_click_and_gives_it_back() {
    let mut session = Session::open();
    let window = session.create_mapped(&tiled("crcbl e2e under the panel"));
    let panel_window = session.create(&panel(
        "crcbl e2e on-demand panel",
        LogicalSize::new(400.0, 300.0),
        PanelDesc {
            keyboard: PanelKeyboard::OnDemand,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(panel_window).is_some()
    });
    session.map(panel_window);
    let input = VirtualInput::attach(&*session.shell, panel_window).expect("virtual devices");
    let focused = |session: &Session, which: WindowId| {
        session
            .shell
            .window_state(which)
            .is_ok_and(|state| state.focused)
    };
    // Where the compositors part: sway leaves the keyboard with the tiled
    // window until the panel is clicked, and Hyprland gives an OnDemand panel
    // the keyboard as it maps (seen on 0.56.2). From the same state on both —
    // the tiled window focused — the click and the hand-back are tested alike.
    if compositor() == Compositor::Hyprland {
        session.pump_until(
            "Hyprland to give the mapped panel the keyboard",
            |session| focused(session, panel_window) && !focused(session, window),
        );
        assert!(
            wm_focus(TILED_APP_ID),
            "Hyprland focuses a window through IPC"
        );
    }
    session.pump_until("the tiled window to have the keyboard", |session| {
        focused(session, window)
    });

    // The panel is centred on the first output, so its middle is the output's.
    input.move_to(OUTPUT_SIZE.width / 2, OUTPUT_SIZE.height / 2, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the clicked panel to take the keyboard", |session| {
        focused(session, panel_window) && !focused(session, window)
    });

    assert!(wm_focus(TILED_APP_ID), "sway focuses a window through IPC");
    session.pump_until("the panel to give the keyboard back", |session| {
        !focused(session, panel_window) && focused(session, window)
    });

    drop(input);
    session.shell.destroy_window(panel_window).expect("destroy");
    session.shell.destroy_window(window).expect("destroy");
}

/// Turns the second output back on when dropped, so a failure part-way through the
/// unplug test does not leave every later test with one output.
struct OutputEnabled;

impl Drop for OutputEnabled {
    fn drop(&mut self) {
        wm_output_enabled(SECOND_OUTPUT_NAME, true);
        wait_for_output(SECOND_OUTPUT_NAME, |monitor| {
            monitor.bounds.x == SECOND_OUTPUT_X
                && monitor.bounds.y == 0
                && monitor.size() == SECOND_OUTPUT_SIZE
        });
        // An output coming back can take the focus with it, and the suite
        // opens every window on the focused workspace; see the sway config.
        wm_focus_first_output();
    }
}

/// A bar on a monitor that goes away is asked to close, and the monitor's
/// removal is an event naming it before the list that no longer has it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn unplugging_a_monitor_names_it_and_asks_its_panels_to_close() {
    let mut session = Session::open();
    let monitor = session.monitor_named(SECOND_OUTPUT_NAME).id;
    let bar = session.create(&panel(
        "crcbl e2e bar on the second output",
        LogicalSize::new(0.0, 30.0),
        PanelDesc {
            monitor: Some(monitor),
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(bar).is_some()
    });
    assert_eq!(
        session.size(bar).map(|size| size.width),
        Some(SECOND_OUTPUT_SIZE.width),
        "the panel is on the output it asked for"
    );
    session.map(bar);
    session.settle(Duration::from_millis(200));
    session.take_names();

    let _restore = OutputEnabled;
    assert!(
        wm_output_enabled(SECOND_OUTPUT_NAME, false),
        "sway disables an output through IPC, which withdraws its wl_output"
    );
    session.pump_until("the monitor list without the second output", |session| {
        session.names().contains(&"MonitorsChanged") && session.shell.monitor(monitor).is_none()
    });
    let removed = session
        .events
        .iter()
        .position(|event| *event == ShellEvent::MonitorRemoved { monitor })
        .expect("a MonitorRemoved named the output");
    let changed = session
        .events
        .iter()
        .rposition(|event| *event == ShellEvent::MonitorsChanged)
        .expect("a MonitorsChanged");
    assert!(removed < changed, "the removal comes before the new list");
    let closes = session
        .events
        .iter()
        .take(changed)
        .filter(|event| **event == ShellEvent::CloseRequested { window: bar })
        .count();
    assert_eq!(
        closes,
        1,
        "one close request by the new list, though the compositor and the \
         monitor list both say so: {:?}",
        session.names()
    );

    session
        .shell
        .reply_close_request(bar, CloseReply::Close)
        .expect("close");
}

// ---------------------------------------------------------------------------
// Popups — xdg_popup
// ---------------------------------------------------------------------------

/// A popup descriptor against `parent`, with everything else at its default.
fn popup<'a>(title: &'a str, size: LogicalSize, popup: PopupDesc) -> WindowDesc<'a> {
    WindowDesc {
        title,
        app_id: APP_ID,
        size,
        role: WindowRole::Popup(popup),
        ..WindowDesc::default()
    }
}

/// A menu below a button: the compositor configures it at the size it asked
/// for, and it goes when its window goes, before the window.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_menu_opens_at_its_size_and_goes_with_its_window() {
    let mut session = Session::open();
    assert!(session.shell.caps().contains(ShellCaps::POPUP));
    let window = session.create_mapped(&desc(
        "crcbl e2e menu owner",
        LogicalSize::new(500.0, 400.0),
    ));
    let size = LogicalSize::new(200.0, 150.0);
    let menu = session.create(&popup(
        "crcbl e2e menu",
        size,
        PopupDesc {
            parent: window,
            anchor: LogicalRect::new(LogicalPoint::new(10.0, 10.0), LogicalSize::new(100.0, 20.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Pointer,
        },
    ));
    session.pump_until("the menu's first configure", |session| {
        session.size(menu).is_some()
    });
    let scale = session
        .shell
        .window_state(menu)
        .expect("live menu")
        .scale_factor()
        .expect("configured");
    assert_eq!(session.size(menu), Some(size.to_physical(scale)));

    session.take_names();
    session.shell.destroy_window(window).expect("destroy");
    session.pump();
    let destroyed: Vec<WindowId> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::WindowDestroyed { window } => Some(*window),
            _ => None,
        })
        .collect();
    assert_eq!(
        destroyed,
        [menu, window],
        "the popup first, then its window"
    );
    assert!(session.shell.window_state(menu).is_err());
}

/// A menu moved to a new anchor at a new size: the compositor answers with a
/// configure at the size asked for. Where it went is the compositor's to
/// know, not a client's.
///
/// **Only where the compositor's `xdg_wm_base` reaches 3.** CI's sway, on
/// wlroots 0.17, offers less, so there this test holds the other half: the
/// capability is clear and the request is refused as `Unsupported` rather
/// than sent to a compositor that would kill the connection over it.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_repositioned_menu_is_configured_at_its_new_size_or_refused_without_v3() {
    let mut session = Session::open();
    let window = session.create_mapped(&desc(
        "crcbl e2e repositioned menu owner",
        LogicalSize::new(500.0, 400.0),
    ));
    let menu = session.create(&popup(
        "crcbl e2e repositioned menu",
        LogicalSize::new(200.0, 150.0),
        PopupDesc {
            parent: window,
            anchor: LogicalRect::new(LogicalPoint::new(10.0, 10.0), LogicalSize::new(100.0, 20.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Pointer,
        },
    ));
    session.pump_until("the menu's first configure", |session| {
        session.size(menu).is_some()
    });
    let scale = session
        .shell
        .window_state(menu)
        .expect("live menu")
        .scale_factor()
        .expect("configured");

    let moved = LogicalSize::new(240.0, 90.0);
    let result = session.shell.reposition_popup(
        menu,
        LogicalRect::new(LogicalPoint::new(60.0, 10.0), LogicalSize::new(100.0, 20.0)),
        moved,
    );
    if !session.shell.caps().contains(ShellCaps::POPUP_REPOSITION) {
        assert!(
            matches!(result, Err(ShellError::Unsupported { .. })),
            "without xdg_wm_base 3 the request is refused: {result:?}"
        );
        println!("crcbl wayland e2e: this compositor cannot reposition a popup; refused");
        session.shell.destroy_window(window).expect("destroy");
        return;
    }
    result.expect("reposition");
    session.pump_until("the menu's configure at its new size", |session| {
        session.size(menu) == Some(moved.to_physical(scale))
    });
    assert!(
        matches!(
            session.shell.reposition_popup(
                window,
                LogicalRect::new(LogicalPoint::new(0.0, 0.0), LogicalSize::new(1.0, 1.0)),
                moved,
            ),
            Err(ShellError::InvalidDescriptor(_))
        ),
        "a toplevel is not a popup"
    );
    session.shell.destroy_window(window).expect("destroy");
}

/// The calendar a bar opens: a popup whose parent is a layer surface, which
/// layer-shell adopts with `get_popup`.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_panel_opens_a_popup() {
    let mut session = Session::open();
    let bar = session.create(&panel(
        "crcbl e2e bar with a popup",
        LogicalSize::new(0.0, 30.0),
        PanelDesc {
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the bar's first configure", |session| {
        session.size(bar).is_some()
    });
    session.map(bar);
    let calendar = session.create(&popup(
        "crcbl e2e calendar",
        LogicalSize::new(300.0, 250.0),
        PopupDesc {
            parent: bar,
            anchor: LogicalRect::new(LogicalPoint::new(800.0, 0.0), LogicalSize::new(120.0, 30.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Passthrough,
        },
    ));
    session.pump_until("the calendar's first configure", |session| {
        session.size(calendar).is_some()
    });
    session.shell.destroy_window(bar).expect("destroy");
    assert!(session.shell.window_state(calendar).is_err());
}

/// Focuses workspace 1, the first output's, when dropped.
struct FirstOutputFocused;

impl Drop for FirstOutputFocused {
    fn drop(&mut self) {
        wm_focus_first_output();
    }
}

/// A grabbing popup — a menu — is dismissed by a click outside it, and the
/// dismissal is a close request the program answers.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_grabbing_popup_is_dismissed_by_a_click_outside_it() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e grab owner");
    // A click inside the window: the input serial the grab quotes.
    input.move_to(100, 100, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the click", |session| {
        session
            .events
            .iter()
            .filter(|event| event.name() == "Button")
            .count()
            >= 2
    });

    let menu = session.create(&popup(
        "crcbl e2e grabbing menu",
        LogicalSize::new(200.0, 100.0),
        PopupDesc {
            parent: window,
            anchor: LogicalRect::new(LogicalPoint::new(90.0, 90.0), LogicalSize::new(20.0, 20.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Grab,
        },
    ));
    session.pump_until("the menu's first configure", |session| {
        session.size(menu).is_some()
    });
    session.map(menu);
    session.settle(Duration::from_millis(200));
    session.take_names();

    // A click on an empty output focuses it, and the suite opens every window
    // on the focused workspace; the guard puts the focus back however this
    // test ends.
    let _refocus = FirstOutputFocused;
    // On the empty second output: a grab ends on a click outside **every**
    // surface of the client. A click on the program's own window reaches that
    // window and leaves the grab alone, which is wlroots' rule and the
    // protocol's intent.
    input.move_to(
        OUTPUT_SIZE.width + SECOND_OUTPUT_SIZE.width / 2,
        SECOND_OUTPUT_SIZE.height / 2,
        LAYOUT_SIZE,
    );
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the menu's dismissal", |session| {
        session
            .events
            .contains(&ShellEvent::CloseRequested { window: menu })
    });
    session
        .shell
        .reply_close_request(menu, CloseReply::Close)
        .expect("close");
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Escape on a grabbing popup: the popup hears the key, then a close request
/// it may answer `Keep` to, and the next Escape asks again.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn escape_on_a_grabbing_popup_is_delivered_then_asks_it_to_close() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e escape owner");
    // A click inside the window: the input serial the grab quotes.
    input.move_to(100, 100, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the click", |session| {
        session
            .events
            .iter()
            .filter(|event| event.name() == "Button")
            .count()
            >= 2
    });

    let menu = session.create(&popup(
        "crcbl e2e escaped menu",
        LogicalSize::new(200.0, 100.0),
        PopupDesc {
            parent: window,
            anchor: LogicalRect::new(LogicalPoint::new(90.0, 90.0), LogicalSize::new(20.0, 20.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Grab,
        },
    ));
    session.pump_until("the menu's first configure", |session| {
        session.size(menu).is_some()
    });
    session.map(menu);
    session.settle(Duration::from_millis(200));
    session.take_names();

    let asked = |session: &Session| {
        session
            .events
            .iter()
            .filter(|event| **event == ShellEvent::CloseRequested { window: menu })
            .count()
    };
    input.tap(evdev::KEY_ESC);
    session.pump_until("the menu's dismissal", |session| asked(session) == 1);
    let escape = session
        .events
        .iter()
        .position(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    window: target,
                    key_code: Some(KeyCode::Escape),
                    state: ButtonState::Pressed,
                    ..
                } if *target == menu
            )
        })
        .expect("the menu heard the Escape press");
    let request = session
        .events
        .iter()
        .position(|event| *event == ShellEvent::CloseRequested { window: menu })
        .expect("the request");
    assert!(
        escape < request,
        "the key comes first: {:?}",
        session.events
    );

    // Kept open, as a submenu backing out would be, and asked again.
    session
        .shell
        .reply_close_request(menu, CloseReply::Keep)
        .expect("keep");
    input.tap(evdev::KEY_ESC);
    session.pump_until("the second dismissal", |session| asked(session) == 2);
    session
        .shell
        .reply_close_request(menu, CloseReply::Close)
        .expect("close");
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// lyr's dropdown: a grabbing popup opened from a bar that holds the keyboard
/// exclusively. xdg-shell gives a grabbing popup the keyboard, and with this
/// suite's virtual keyboard both sway and Hyprland do.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_grabbing_popup_takes_the_keyboard_from_its_exclusive_panel() {
    let mut session = Session::open();
    let size = LogicalSize::new(0.0, 30.0);
    let bar = session.create(&panel(
        "crcbl e2e exclusive bar with a dropdown",
        size,
        PanelDesc {
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            layer: PanelLayer::Top,
            keyboard: PanelKeyboard::Exclusive,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the panel's first configure", |session| {
        session.size(bar).is_some()
    });
    session.map(bar);
    let input = VirtualInput::attach(&*session.shell, bar).expect("virtual devices");
    session.pump_until("the panel to take the keyboard", |session| {
        session
            .shell
            .window_state(bar)
            .is_ok_and(|state| state.focused)
    });

    // A click on the bar: the input serial the grab quotes.
    let _refocus = FirstOutputFocused;
    input.move_to(OUTPUT_SIZE.width / 2, 15, LAYOUT_SIZE);
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the click on the panel", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Button {
                    window,
                    state: ButtonState::Released,
                    ..
                } if *window == bar
            )
        })
    });

    let dropdown = session.create(&popup(
        "crcbl e2e dropdown",
        LogicalSize::new(200.0, 100.0),
        PopupDesc {
            parent: bar,
            anchor: LogicalRect::new(LogicalPoint::new(800.0, 0.0), LogicalSize::new(120.0, 30.0)),
            placement: PopupPlacement::Below,
            input: PopupInput::Grab,
        },
    ));
    session.pump_until("the dropdown's first configure", |session| {
        session.size(dropdown).is_some()
    });
    session.map(dropdown);
    session.settle(Duration::from_millis(200));
    session.take_names();

    input.tap(evdev::KEY_A);
    session.pump_until("the key press", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    state: ButtonState::Pressed,
                    ..
                }
            )
        })
    });
    let heard: Vec<WindowId> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Key {
                window,
                state: ButtonState::Pressed,
                ..
            } => Some(*window),
            _ => None,
        })
        .collect();
    assert_eq!(
        heard,
        [dropdown],
        "the grabbing popup hears the key, not its bar: {:?}",
        session.events
    );

    drop(input);
    session.shell.destroy_window(bar).expect("destroy");
}

/// A click on a panel — a notification's toast — gives an activation token,
/// which a daemon hands the program whose window the click should raise. The
/// compositor makes a fresh one for every request.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_click_on_a_panel_gives_an_activation_token() {
    let mut session = Session::open();
    let toast = session.create(&panel(
        "crcbl e2e toast",
        LogicalSize::new(0.0, 30.0),
        PanelDesc {
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            layer: PanelLayer::Top,
            ..PanelDesc::default()
        },
    ));
    session.pump_until("the toast's first configure", |session| {
        session.size(toast).is_some()
    });
    session.map(toast);
    let input = VirtualInput::attach(&*session.shell, toast).expect("virtual devices");
    input.move_to(OUTPUT_SIZE.width / 2, 15, LAYOUT_SIZE);
    // sway drops a button pressed before the pointer has entered the surface.
    session.pump_until("the pointer on the toast", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::PointerFocus { window, entered: true, .. } if *window == toast
            )
        })
    });
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    session.pump_until("the click on the toast", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Button {
                    window,
                    state: ButtonState::Released,
                    ..
                } if *window == toast
            )
        })
    });

    let first = session
        .shell
        .activation_token(toast)
        .expect("a token")
        .expect("the compositor has xdg-activation-v1");
    let second = session
        .shell
        .activation_token(toast)
        .expect("a token")
        .expect("the compositor has xdg-activation-v1");
    assert!(!first.is_empty());
    assert_ne!(first, second, "each request gets its own token");

    session.shell.destroy_window(toast).expect("destroy");
    assert!(matches!(
        session.shell.activation_token(toast),
        Err(ShellError::InvalidWindow { .. })
    ));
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
