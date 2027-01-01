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

use crcbl_shell::wayland_test_support::VirtualInput;
use crcbl_shell::{
    ButtonState,
    CloseReply,
    KeyCode,
    LogicalPoint,
    LogicalRect,
    LogicalSize,
    PanelAnchor,
    PanelDesc,
    PanelKeyboard,
    PanelLayer,
    PopupDesc,
    PopupInput,
    PopupPlacement,
    ShellCaps,
    ShellError,
    ShellEvent,
    WindowDesc,
    WindowId,
    WindowRole,
};

use harness::{
    APP_ID,
    LAYOUT_SIZE,
    OUTPUT_SIZE,
    SECOND_OUTPUT_SIZE,
    Session,
    WAIT,
    desc,
    evdev,
    panel,
    wm_focus_first_output,
};

#[path = "wayland_e2e/clipboard.rs"]
mod clipboard;
#[path = "wayland_e2e/harness.rs"]
mod harness;
#[path = "wayland_e2e/input.rs"]
mod input;
#[path = "wayland_e2e/panels.rs"]
mod panels;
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
