//! Capabilities, the window lifecycle, modes, frames and stale handles.

use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::{
    CloseReply,
    DisplayMode,
    LogicalSize,
    MimeType,
    PhysicalPoint,
    PhysicalSize,
    PointerMode,
    ShellCaps,
    ShellError,
    ShellEvent,
    SizeConstraints,
    SurfaceTarget,
    WindowDesc,
    WindowId,
};

use super::harness::{
    Session,
    desc,
};

// ---------------------------------------------------------------------------
// Connection and capabilities
// ---------------------------------------------------------------------------

/// The capability set is the platform's, not a convenient one.
///
/// Every bit below is asserted for a stated reason, because a capability that
/// overstates itself sends a consumer down a path that silently does nothing.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn the_capability_set_is_x11_shaped() {
    let session = Session::open();
    let caps = session.shell.caps();

    // Set here for the first time by any backend in this engine.
    assert!(
        caps.contains(ShellCaps::POINTER_WARP),
        "XWarpPointer exists, and Wayland forbids it"
    );
    assert!(
        caps.contains(ShellCaps::WINDOW_POSITION),
        "one device-pixel space, and ConfigureWindow moves a window in it"
    );
    assert!(
        caps.contains(ShellCaps::FRACTIONAL_SCALE),
        "Xft.dpi is a DPI"
    );
    assert!(
        caps.contains(ShellCaps::CURSOR_SHAPE),
        "libxcb-cursor is installed, so a shape is the theme's cursor for it"
    );
    assert!(
        caps.contains(ShellCaps::INPUT_REGION),
        "libxcb-shape is installed and Xvfb has SHAPE 1.1"
    );

    // Absent for reasons rather than for want of work.
    assert!(
        !caps.contains(ShellCaps::HW_UPSCALE),
        "X11 has no viewporter; the renderer blits"
    );
    assert!(
        !caps.contains(ShellCaps::TEXT_IME),
        "no XIM, IBus or Fcitx client, so no input method reaches this backend"
    );
    assert!(
        !caps.contains(ShellCaps::FRAME_CALLBACK),
        "X11 has no frame callback, so a frame is answered at the next pump"
    );
    // And one that depends on nothing at all: XDND is client-to-client client
    // messages plus a selection, with no extension and no window manager under
    // it. The bit is a claim, and the claim is cashed by
    // `a_file_dragged_from_another_client_arrives_as_a_dropped_file`, which
    // asserts it *and* performs a real drop in the same test.
    assert!(
        caps.contains(ShellCaps::DRAG_DROP),
        "XDND is implemented, receiving"
    );

    assert!(
        caps.contains(ShellCaps::POPUP) && caps.contains(ShellCaps::POPUP_REPOSITION),
        "override-redirect windows this backend places itself, with no window manager"
    );
    assert!(
        caps.contains(ShellCaps::PANEL),
        "dock windows this backend places"
    );
    assert_eq!(
        caps.contains(ShellCaps::PANEL_RESERVE),
        session.has_window_manager(),
        "only a window manager reads a strut"
    );
    assert!(
        !caps.contains(ShellCaps::TRANSPARENT),
        "nothing composites Xvfb, so a transparent window would be drawn opaque"
    );
    assert!(caps.contains(ShellCaps::CLIPBOARD));
    assert!(caps.contains(ShellCaps::MULTI_WINDOW));
    assert!(caps.contains(ShellCaps::EVENT_WAIT));
    assert!(
        caps.contains(ShellCaps::POINTER_LOCK) && caps.contains(ShellCaps::POINTER_CONFINE),
        "GrabPointer gives both, and the seam keeps them separate"
    );

    // The two that depend on a *separate program* being alive. This is the
    // finding the whole harness is arranged around: under bare Xvfb they are
    // false, and that is the honest answer rather than a CI artefact.
    assert_eq!(
        caps.contains(ShellCaps::ASPECT_HINT_HONORED),
        session.has_window_manager(),
        "an aspect hint is only honoured if something is running to honour it"
    );
    assert_eq!(
        caps.contains(ShellCaps::SERVER_DECORATIONS),
        session.has_window_manager()
    );

    // Raw motion needs XInput 2, which Xvfb has; without it there is no
    // mouselook and the helper says so rather than the test guessing.
    assert!(
        caps.contains(ShellCaps::RAW_POINTER_MOTION),
        "XInput 2 is available on every server this decade"
    );
    assert!(caps.has_mouselook());
}

/// Capabilities are latched, as implementor obligation 3 requires.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn capabilities_never_change_during_a_session() {
    let mut session = Session::open();
    let first = session.shell.caps();
    let window = session.window(&desc("caps"));
    session.focus(window);
    session
        .shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("set_mode");
    for _ in 0..10 {
        session.pump();
        assert_eq!(session.shell.caps(), first, "caps are latched at open");
    }
}

// ---------------------------------------------------------------------------
// The window lifecycle
// ---------------------------------------------------------------------------

/// A server that dies takes every window with it, and the program hears it.
///
/// Before, the shell logged the loss and said nothing more, so a game whose
/// server went away ran on with no window. A window the server takes away is
/// already a [`ShellEvent::WindowDestroyed`] here, so a lost connection says
/// it once per window, and both handles go stale.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_lost_connection_reports_every_window_destroyed() {
    let mut session = Session::open();
    let first = session.window(&desc("lost first"));
    let second = session.window(&desc("lost second"));
    session.events.clear();

    crcbl_shell::x11_test_support::sever(&*session.shell, first).expect("sever");
    let destroyed = |session: &Session, window: WindowId| {
        session
            .events
            .contains(&ShellEvent::WindowDestroyed { window })
    };
    session.pump_until("every window reported destroyed", |session| {
        destroyed(session, first) && destroyed(session, second)
    });
    for window in [first, second] {
        assert!(
            matches!(
                session.shell.window_state(window),
                Err(ShellError::InvalidWindow { .. })
            ),
            "a window the connection took is a stale handle"
        );
    }
}

/// The P0.4 contract holds on a platform that knew the answer all along.
///
/// X11's `CreateWindow` takes a size and the server keeps it, so there is no
/// round trip. The contract is still satisfied honestly: the size is `None`
/// until a `Resized` has been *delivered*, and that happens on the first pump
/// rather than after a round trip. Nothing is delayed to look symmetrical with
/// Wayland, and nothing skips the loop either.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_window_has_no_size_until_it_is_pumped() {
    let mut session = Session::open();
    // Created directly rather than through `Session::window`, which pumps —
    // and the whole subject here is the state *before* the first pump. The
    // handle is handed to the session all the same, so [`Drop`] still
    // withdraws and destroys it — see [`Session::windows`] for what `openbox`
    // does with the window a process abandons, and which later test pays for
    // it.
    let window = session
        .shell
        .create_window(&desc("unconfigured"))
        .expect("create_window");
    session.windows.push(window);

    let state = session.shell.window_state(window).expect("state");
    assert!(!state.is_configured(), "no event has been delivered yet");
    assert_eq!(state.size(), None);
    assert_eq!(state.scale_factor(), None);
    assert_eq!(state.effective_mode(), None);

    // The surface target, by contrast, exists immediately — the window is real
    // the moment it is created, and only the *swapchain* has to wait.
    assert!(matches!(
        session.shell.surface_target(window).expect("target"),
        SurfaceTarget::Xcb { .. }
    ));

    session.pump();
    let state = session.shell.window_state(window).expect("state");
    assert!(
        state.is_configured(),
        "X11 answers on the first pump: {:?}",
        session.names()
    );
    let size = state.size().expect("configured");
    assert!(!size.is_empty());
    assert_eq!(
        session.take_names(),
        ["Resized"],
        "one Resized, and nothing invented around it"
    );
}

/// A window created at 640×480 is 640×480, and a resize from outside is
/// reported once.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_resize_from_outside_is_reported_exactly_once() {
    let mut session = Session::open();
    let window = session.window(&desc("resize"));
    let xid = session.xid(window);
    let scale = session
        .shell
        .window_state(window)
        .expect("state")
        .scale_factor()
        .expect("configured");
    let expected = LogicalSize::new(640.0, 480.0).to_physical(scale);
    assert_eq!(
        session.shell.window_state(window).expect("state").size(),
        Some(expected),
        "X11 honours the requested size with no window manager to argue"
    );
    session.take_names();

    session.peer.resize(xid, 800, 600);
    session.pump_until("the resize", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| state.size() == Some(PhysicalSize::new(800, 600)))
    });
    // Counted by the size they carry, not by name. Under a window manager the
    // manager's own configures land in this window too — it reparents, frames
    // and focuses on its own schedule, and none of that is this resize — so a
    // count of every `Resized` is a count of the manager's housekeeping as well.
    // A backend that reported one configure twice still fails: both copies
    // would carry 800x600.
    let resizes = session
        .events
        .iter()
        .filter(|event| {
            matches!(
                event,
                ShellEvent::Resized { size, .. } if *size == PhysicalSize::new(800, 600)
            )
        })
        .count();
    assert_eq!(
        resizes,
        1,
        "one configure, one event: {:?}",
        session.names()
    );
}

/// Title, class and identity properties reach the server as a window manager
/// would read them.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn the_window_carries_the_properties_a_desktop_reads() {
    let mut session = Session::open();
    let window = session.window(&desc("Crucible e2e"));
    let xid = session.xid(window);

    assert_eq!(
        session.peer.window_property(xid, "_NET_WM_NAME").as_deref(),
        Some(&b"Crucible e2e"[..]),
        "the UTF-8 title every modern tool reads"
    );
    assert_eq!(
        session.peer.window_property(xid, "WM_NAME").as_deref(),
        Some(&b"Crucible e2e"[..]),
        "and the ICCCM one the old tools read"
    );
    // `WM_CLASS` is instance NUL class NUL — both terminators included.
    assert_eq!(
        session.peer.window_property(xid, "WM_CLASS").as_deref(),
        Some(&b"sh.kryptic.crcbl.e2e\0sh.kryptic.crcbl.e2e\0"[..])
    );
    // `WM_PROTOCOLS` must contain `WM_DELETE_WINDOW`, or a close is a SIGKILL.
    let delete = session.peer.atom("WM_DELETE_WINDOW");
    let protocols = session
        .peer
        .window_property(xid, "WM_PROTOCOLS")
        .expect("WM_PROTOCOLS");
    let protocols: Vec<u32> = protocols
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    assert!(protocols.contains(&delete), "{protocols:?}");

    // A rename is one client writing a property and another reading it, and
    // the two conversations are on **different connections**: X11 orders
    // requests within a connection and promises nothing between them, so the
    // peer's `GetProperty` may well be served before our `ChangeProperty`. A
    // fixed pump here is not "one pump is enough", it is a race that happens to
    // be won on an idle machine — it was lost outright on the first loaded run.
    session.shell.set_title(window, "renamed").expect("title");
    session.pump_until("the peer to see the new title", |session| {
        session.peer.window_property(xid, "_NET_WM_NAME").as_deref() == Some(&b"renamed"[..])
    });
}

/// The peer can find another process's window by the instance half of its
/// `WM_CLASS` — the read `run-x11-e2e.sh`'s toggle pass needs to close the
/// sandbox cleanly instead of SIGTERMing it, and a `WM_DELETE_WINDOW` has to
/// name the client's window, whose XID only the backend knows.
///
/// **With a window manager the window is reparented into a frame**, so a walk
/// that only looked at the root's children would find the frame, not the
/// window — which is why `Peer::find_window` descends. The suite runs under
/// `Xvfb` both with and without `openbox`, so both shapes are exercised.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn the_peer_can_find_a_window_by_its_wm_class() {
    let mut session = Session::open();
    let window = session.window(&WindowDesc {
        app_id: "sh.kryptic.crcbl.findme",
        ..desc("find me")
    });
    let xid = session.xid(window);

    assert_eq!(
        session.peer.find_window("sh.kryptic.crcbl.findme"),
        Some(xid),
        "the instance half of WM_CLASS is what a desktop matches a window to"
    );
    // And a window that is not there is not invented: `None` is the honest
    // answer, not the first window with *any* `WM_CLASS`.
    assert_eq!(
        session.peer.find_window("sh.kryptic.crcbl.does-not-exist"),
        None
    );
}

/// The aspect lock reaches `WM_NORMAL_HINTS`, which is the property that makes
/// `ASPECT_HINT_HONORED` possible at all.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn the_aspect_lock_is_written_into_wm_normal_hints() {
    let mut session = Session::open();
    let window = session.window(&WindowDesc {
        constraints: SizeConstraints {
            min: Some(LogicalSize::new(320.0, 180.0)),
            max: Some(LogicalSize::new(1600.0, 900.0)),
            aspect: Some(crcbl_shell::AspectRatio::WIDESCREEN),
        },
        ..desc("hints")
    });
    let xid = session.xid(window);
    let bytes = session
        .peer
        .window_property(xid, "WM_NORMAL_HINTS")
        .expect("WM_NORMAL_HINTS");
    assert_eq!(
        bytes.len(),
        72,
        "eighteen words, or it is ignored wholesale"
    );
    let words: Vec<i32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| i32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
        .collect();

    let scale = session
        .shell
        .window_state(window)
        .expect("state")
        .scale_factor()
        .expect("configured");
    let min = LogicalSize::new(320.0, 180.0).to_physical(scale);
    assert_eq!(
        (words[5], words[6]),
        (min.width as i32, min.height as i32),
        "min size, in pixels rather than logical units"
    );
    assert_eq!(
        &words[11..15],
        &[16, 9, 16, 9],
        "both aspect bounds equal — a lock, not a range"
    );

    // Whether the *window manager* enforces it is a different question, and the
    // capability answers it honestly.
    assert_eq!(
        session
            .shell
            .caps()
            .contains(ShellCaps::ASPECT_HINT_HONORED),
        session.has_window_manager()
    );
}

/// A close request is a question, and answering `Keep` keeps the window.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn the_close_request_is_a_question_not_a_notification() {
    let mut session = Session::open();
    let window = session.window(&desc("close"));
    let xid = session.xid(window);
    session.take_names();

    // Nothing has asked, so the reply is a caller bug and is named as one.
    assert!(matches!(
        session.shell.reply_close_request(window, CloseReply::Keep),
        Err(ShellError::NoPendingCloseRequest { .. })
    ));

    session.peer.request_close(xid);
    session.pump_until("the close request", |session| {
        session.names().contains(&"CloseRequested")
    });
    assert!(
        session
            .shell
            .window_state(window)
            .expect("still open")
            .close_pending
    );

    session
        .shell
        .reply_close_request(window, CloseReply::Keep)
        .expect("keep");
    session.pump();
    let state = session.shell.window_state(window).expect("kept open");
    assert!(!state.close_pending);

    session.take_names();
    session.peer.request_close(xid);
    session.pump_until("the second close request", |session| {
        session.names().contains(&"CloseRequested")
    });
    session
        .shell
        .reply_close_request(window, CloseReply::Close)
        .expect("close");
    session.pump();
    assert!(session.names().contains(&"WindowDestroyed"));
    // Obligation 1: a stale handle fails cleanly rather than acting on whatever
    // took the slot.
    assert!(matches!(
        session.shell.window_state(window),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(matches!(
        session.shell.set_title(window, "gone"),
        Err(ShellError::InvalidWindow { .. })
    ));
}

/// Hiding a window is real on X11 — and reversible, which is why the Wayland
/// backend cannot do it.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_window_can_be_unmapped_and_mapped_again() {
    let mut session = Session::open();
    let window = session.window(&desc("visibility"));
    assert!(session.shell.window_state(window).expect("state").visible);

    session.shell.set_visible(window, false).expect("hide");
    session.pump_until("the unmap", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| !state.visible)
    });

    // The reversibility is the point: on Wayland an unmapped toplevel has to
    // redo the whole configure handshake and cannot be shown again without a
    // buffer, so that backend records intent instead of acting.
    session.shell.set_visible(window, true).expect("show");
    session.pump_until("the remap", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| state.visible)
    });
    assert!(
        session
            .shell
            .window_state(window)
            .expect("state")
            .is_configured(),
        "and it still has its size"
    );
}

/// A borderless request is made, and with no window manager it is not honoured
/// — which is exactly what "requested versus effective" exists to express.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_mode_request_is_a_request_and_the_effective_mode_is_the_answer() {
    let mut session = Session::open();
    let window = session.window(&desc("mode"));
    let borderless = DisplayMode::Borderless { monitor: None };

    session
        .shell
        .set_mode(window, borderless)
        .expect("set_mode");
    session.pump();
    session.pump();
    let state = session.shell.window_state(window).expect("state");
    assert_eq!(
        state.requested_mode, borderless,
        "the request is recorded immediately, because we said it"
    );
    if session.has_window_manager() {
        session.pump_until("the window manager's answer", |session| {
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.mode_request_honoured())
        });
    } else {
        assert_eq!(
            state.effective_mode(),
            Some(DisplayMode::Windowed),
            "no window manager is running, so nothing answered"
        );
        assert!(
            !state.mode_request_honoured(),
            "a UI toggle must read this and not the request"
        );
    }
}

/// The same question asked of [`WindowDesc::mode`], which used to answer it
/// differently — and wrongly.
///
/// EWMH has the *client* write `_NET_WM_STATE` to request an initial state,
/// because before a window is mapped there is no window manager conversation to
/// have; a window manager then takes ownership of the property and rewrites it.
/// The backend worked out the effective mode by reading that property back, so
/// with **no** window manager it read back this process's own request and
/// reported it as the answer: `effective_mode()` said borderless, and
/// `mode_request_honoured()` said true, for a window still at its windowed size
/// that nothing had touched.
///
/// A game's `--fullscreen` flag takes exactly this path, so the summary line of
/// every WM-less run — every kiosk, every bare X session, this harness — claimed
/// a fullscreen it did not have.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_window_created_borderless_does_not_report_its_own_request_as_the_answer() {
    let mut session = Session::open();
    let borderless = DisplayMode::Borderless { monitor: None };
    let requested = LogicalSize::new(640.0, 360.0);
    let window = session.window(&WindowDesc {
        mode: borderless,
        size: requested,
        ..desc("born borderless")
    });
    session.pump();
    session.pump();

    let state = session.shell.window_state(window).expect("state");
    assert_eq!(
        state.requested_mode, borderless,
        "the request is recorded immediately, because we said it"
    );
    if session.has_window_manager() {
        session.pump_until("the window manager's answer", |session| {
            session
                .shell
                .window_state(window)
                .is_ok_and(|state| state.mode_request_honoured())
        });
    } else {
        assert_eq!(
            state.effective_mode(),
            Some(DisplayMode::Windowed),
            "nothing is running that could have honoured this",
        );
        assert!(!state.mode_request_honoured());
        // And the size agrees with the mode, which is what made the old answer
        // detectable from outside: a borderless window is the monitor's size.
        assert_eq!(
            state.size(),
            Some(requested.to_physical(state.scale_factor().expect("configured"))),
            "the window is still exactly as big as it asked to be",
        );
    }
}

/// A borderless request naming a monitor that is gone is a clean error.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_missing_monitor_is_named_rather_than_ignored() {
    let mut session = Session::open();
    let window = session.window(&desc("monitor"));
    let absent = crcbl_shell::MonitorId(9_999);
    assert!(matches!(
        session.shell.set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(absent)
            }
        ),
        Err(ShellError::NoSuchMonitor(9_999))
    ));
    assert!(matches!(
        session.shell.create_window(&WindowDesc {
            mode: DisplayMode::Borderless {
                monitor: Some(absent)
            },
            ..desc("monitor")
        }),
        Err(ShellError::NoSuchMonitor(9_999))
    ));
}

/// More than one window, which the capability claims.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn two_windows_are_independent() {
    let mut session = Session::open();
    let first = session.window(&desc("first"));
    let second = session.window(&desc("second"));
    assert_ne!(session.xid(first), session.xid(second));

    session.shell.destroy_window(first).expect("destroy");
    session.pump();
    assert!(session.shell.window_state(first).is_err());
    assert!(
        session
            .shell
            .window_state(second)
            .expect("still there")
            .is_configured(),
        "destroying one window does not disturb the other"
    );
}

/// A frame is answered at the next pump, once however many requests shared
/// it, a wait does not sleep while it is due, and a window destroyed first is
/// not answered at all.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_frame_is_answered_at_the_next_pump() {
    /// Far longer than a wait with nothing to sleep through takes.
    const LONG_WAIT: Duration = Duration::from_secs(30);

    let mut session = Session::open();
    let window = session.window(&desc("frame"));
    let frames = |events: &[ShellEvent], of: WindowId| {
        events
            .iter()
            .filter(|event| matches!(event, ShellEvent::FrameReady { window } if *window == of))
            .count()
    };
    session.pump();
    session.take_names();
    session.shell.request_frame(window).expect("a frame");
    session.shell.request_frame(window).expect("the same frame");
    let start = Instant::now();
    session.shell.wait_events(Some(LONG_WAIT));
    assert!(
        start.elapsed() < LONG_WAIT / 2,
        "slept {:?} with a frame due",
        start.elapsed()
    );
    session.pump();
    assert_eq!(frames(&session.events, window), 1, "{:?}", session.names());
    session.take_names();
    session.pump();
    assert_eq!(frames(&session.events, window), 0, "nothing asked again");

    session.shell.request_frame(window).expect("a frame");
    session.shell.destroy_window(window).expect("destroy");
    session.pump();
    assert_eq!(frames(&session.events, window), 0, "{:?}", session.names());
    assert!(matches!(
        session.shell.request_frame(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

/// Every method taking a stale handle fails cleanly — implementor obligation 1.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn every_call_rejects_a_stale_handle() {
    let mut session = Session::open();
    let window = session.window(&desc("stale"));
    session.shell.destroy_window(window).expect("destroy");
    session.pump();

    let stale = |result: Result<(), ShellError>| {
        assert!(
            matches!(result, Err(ShellError::InvalidWindow { .. })),
            "expected InvalidWindow, got {result:?}"
        );
    };
    stale(session.shell.set_title(window, "x"));
    stale(session.shell.set_visible(window, true));
    stale(session.shell.set_mode(window, DisplayMode::Windowed));
    stale(session.shell.set_constraints(window, SizeConstraints::NONE));
    stale(session.shell.set_pointer_mode(window, PointerMode::Free));
    stale(session.shell.set_cursor(window, None));
    stale(
        session
            .shell
            .warp_pointer(window, PhysicalPoint::new(0.0, 0.0)),
    );
    stale(session.shell.destroy_window(window));
    stale(session.shell.clipboard_offer(window, &[]));
    assert!(matches!(
        session.shell.clipboard_request(window, MimeType::TextUtf8),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(matches!(
        session.shell.window_state(window),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(matches!(
        session.shell.surface_target(window),
        Err(ShellError::InvalidWindow { .. })
    ));
    assert!(
        !session.shell.clipboard_readable(window),
        "a stale handle is not readable"
    );
}
