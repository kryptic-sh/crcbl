//! Keyboard, text, pointer, cursor and seat input from virtual devices.

use std::time::Duration;

use crcbl_shell::wayland_test_support::{
    InputMethod,
    VirtualInput,
    key_releases_dispatched,
};
use crcbl_shell::{
    ButtonState,
    CursorIcon,
    KeyCode,
    Keysym,
    Modifiers,
    PhysicalRect,
    PhysicalSize,
    PointerButton,
    PointerMode,
    ScrollDelta,
    ShellCaps,
    ShellEvent,
    TextPurpose,
    WindowId,
};

use super::harness::{
    LAYOUT_SIZE,
    OUTPUT_SIZE,
    Session,
    evdev,
    tiled,
};

// ---------------------------------------------------------------------------
// P0.5b — input, driven through the compositor by virtual devices
// ---------------------------------------------------------------------------

/// The headline of the slice: a real key press, through a real compositor,
/// arriving as the engine's own vocabulary.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_key_press_arrives_as_scancode_key_code_keysym_and_text() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e keys");

    input.tap(evdev::KEY_A);
    session.pump_until("the key press and release", |session| {
        session
            .keys()
            .iter()
            .filter(|key| !key.4)
            .any(|key| key.3 == ButtonState::Released)
    });

    let keys = session.keys();
    let press = keys.first().copied().expect("a press arrived");
    assert_eq!(press.0, Some(KeyCode::KeyA), "the physical key");
    assert_eq!(
        press.1,
        evdev::KEY_A,
        "the scancode is the raw evdev code, so a key we have no name for is \
         still bindable"
    );
    assert_eq!(
        press.2,
        Keysym::from_char('a'),
        "the layout's symbol, from the keymap the compositor sent"
    );
    assert_eq!(press.3, ButtonState::Pressed);
    assert!(!press.4, "a fresh press is not a repeat");

    // Text is a separate event, and it follows its key rather than preceding it.
    assert_eq!(session.text(), vec!["a".to_string()]);
    let order: Vec<&'static str> = session
        .events
        .iter()
        .map(ShellEvent::name)
        .filter(|name| *name == "Key" || *name == "TextCommit")
        .collect();
    assert_eq!(order, ["Key", "TextCommit", "Key"], "press, text, release");

    // Every input event is attributed and timestamped.
    let key = session
        .events
        .iter()
        .find(|event| event.name() == "Key")
        .expect("Key");
    assert_eq!(key.window(), Some(window));
    assert!(key.is_input());
    let ShellEvent::Key { device, .. } = key else {
        panic!("wrong variant");
    };
    assert_ne!(
        *device,
        crcbl_shell::DeviceId::UNKNOWN,
        "a real seat has a real device id"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Escape and Return commit no text, because a text field wants them as keys.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn control_characters_are_keys_and_not_committed_text() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e control");

    input.tap(evdev::KEY_ESC);
    session.pump_until("the escape key", |session| {
        session
            .keys()
            .iter()
            .any(|key| key.0 == Some(KeyCode::Escape))
    });
    session.settle(Duration::from_millis(150));

    assert!(
        session.text().is_empty(),
        "Escape produces \\u{{1b}} through XKB; a text field that received it \
         would insert a control character: {:?}",
        session.text()
    );
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Modifiers are stamped onto the event, and they change what the key means.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn modifiers_ride_on_each_event_and_shift_changes_the_keysym() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e modifiers");

    input.key(evdev::KEY_LEFTSHIFT, true);
    input.tap(evdev::KEY_A);
    input.key(evdev::KEY_LEFTSHIFT, false);
    session.pump_until("the shifted A", |session| {
        session
            .keys()
            .iter()
            .any(|key| key.2 == Keysym::from_char('A'))
    });
    session.settle(Duration::from_millis(150));

    let shifted = session
        .keys()
        .into_iter()
        .find(|key| key.0 == Some(KeyCode::KeyA) && key.3 == ButtonState::Pressed)
        .expect("the A press");
    assert_eq!(shifted.2, Keysym::from_char('A'), "Shift+A is the capital");
    assert!(
        shifted.5.contains(Modifiers::SHIFT),
        "the modifier is on the event, not delivered separately: {:?}",
        shifted.5
    );
    assert_eq!(
        shifted.5.chord(),
        Modifiers::SHIFT,
        "nothing else is held: {:?}",
        shifted.5
    );
    // The modifier key's *own* event carries the state as it was when the key
    // was struck, so the Shift press itself reports no Shift. That is the X11
    // convention the seam adopted, and it is what a chord matcher wants: `Ctrl`
    // going down is not `Ctrl+Ctrl`.
    let shift_press = session
        .keys()
        .into_iter()
        .find(|key| key.0 == Some(KeyCode::ShiftLeft) && key.3 == ButtonState::Pressed)
        .expect("the Shift press");
    assert!(!shift_press.5.contains(Modifiers::SHIFT));
    assert_eq!(session.text(), vec!["A".to_string()]);

    // Shift itself is a key with a name, and it is left/right-distinguished.
    assert!(
        session
            .keys()
            .iter()
            .any(|key| key.0 == Some(KeyCode::ShiftLeft)),
        "the modifier key is reported too: {:?}",
        session.keys()
    );
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// **Caps Lock changes `keysym` and leaves `shortcut_keysym` alone**, so
/// `Ctrl+a` with Caps Lock on still matches as `Ctrl+a`; Shift changes both.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn caps_lock_changes_the_keysym_and_not_the_shortcut_keysym() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e caps lock");
    // `(keysym, shortcut_keysym, modifiers)` of every A press so far.
    let a_presses = |session: &Session| -> Vec<(Keysym, Keysym, Modifiers)> {
        session
            .events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::Key {
                    key_code: Some(KeyCode::KeyA),
                    state: ButtonState::Pressed,
                    keysym,
                    shortcut_keysym,
                    modifiers,
                    ..
                } => Some((*keysym, *shortcut_keysym, *modifiers)),
                _ => None,
            })
            .collect()
    };

    input.tap(evdev::KEY_CAPSLOCK);
    input.tap(evdev::KEY_A);
    session.pump_until("the A with Caps Lock on", |session| {
        !a_presses(session).is_empty()
    });
    let (keysym, shortcut_keysym, modifiers) = a_presses(&session)[0];
    assert!(
        modifiers.contains(Modifiers::CAPS_LOCK),
        "Caps Lock is on: {modifiers:?}"
    );
    assert_eq!(
        keysym,
        Keysym::from_char('A'),
        "Caps Lock types the capital"
    );
    assert_eq!(
        shortcut_keysym,
        Keysym::from_char('a'),
        "a shortcut matches as if Caps Lock were off"
    );

    input.key(evdev::KEY_LEFTSHIFT, true);
    input.tap(evdev::KEY_A);
    input.key(evdev::KEY_LEFTSHIFT, false);
    input.tap(evdev::KEY_CAPSLOCK);
    input.key(evdev::KEY_LEFTSHIFT, true);
    input.tap(evdev::KEY_A);
    input.key(evdev::KEY_LEFTSHIFT, false);
    session.pump_until("the two shifted As", |session| {
        a_presses(session).len() == 3
    });
    let presses = a_presses(&session);
    assert_eq!(
        presses[1].1,
        Keysym::from_char('A'),
        "Shift is a shortcut's own modifier, Caps Lock on or not: {presses:?}"
    );
    assert!(!presses[2].2.contains(Modifiers::CAPS_LOCK), "{presses:?}");
    assert_eq!(
        (presses[2].0, presses[2].1),
        (Keysym::from_char('A'), Keysym::from_char('A')),
        "Shift with Caps Lock off: {presses:?}"
    );
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// **An input method composes only for a window that asks for one**, and
/// what it composes arrives as the seam's pre-edit and commit: the pre-edit
/// while it is in progress, then the commit with the pre-edit cleared.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn an_input_method_composes_for_a_window_that_asks_and_only_then() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e text input");
    let method = InputMethod::attach(&*session.shell, window).expect("an input method");

    session.settle(Duration::from_millis(200));
    assert!(
        !method.is_active(),
        "a window that has not asked has no input method"
    );

    session
        .shell
        .set_text_input(window, Some(TextPurpose::Normal))
        .expect("enable text input");
    session.pump_until("the input method to activate", |_| method.is_active());

    method.preedit(c"ka", 2);
    session.pump_until("the pre-edit", |session| !session.preedits().is_empty());
    assert_eq!(session.preedits(), vec![("ka".to_string(), Some(2))]);

    method.commit(c"か");
    session.pump_until("the commit", |session| !session.text().is_empty());
    session.pump_until("the pre-edit to clear", |session| {
        session.preedits().len() == 2
    });
    assert_eq!(session.text(), vec!["か".to_string()]);
    assert_eq!(
        session.preedits(),
        vec![("ka".to_string(), Some(2)), (String::new(), None)],
        "a commit sent without a pre-edit ends the pre-edit"
    );

    session
        .shell
        .set_text_input(window, None)
        .expect("disable text input");
    session.pump_until("the input method to deactivate", |_| !method.is_active());

    drop(method);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// A password field reaches the input method as one: `text-input-v3`'s
/// `password` purpose with the `hidden_text` and `sensitive_data` hints, the
/// values the protocol XML gives them, and an ordinary field as `normal` with
/// none.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_password_field_tells_the_input_method_to_keep_nothing() {
    const HIDDEN_TEXT: u32 = 0x40;
    const SENSITIVE_DATA: u32 = 0x80;
    const PURPOSE_NORMAL: u32 = 0;
    const PURPOSE_PASSWORD: u32 = 8;
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e password");
    let method = InputMethod::attach(&*session.shell, window).expect("an input method");

    session
        .shell
        .set_text_input(window, Some(TextPurpose::Normal))
        .expect("an ordinary field");
    session.pump_until("the input method to activate", |_| method.is_active());
    assert_eq!(method.content_type(), (0, PURPOSE_NORMAL));

    session
        .shell
        .set_text_input(window, Some(TextPurpose::Password))
        .expect("a password field");
    session.pump_until("the password's content type", |_| {
        method.content_type().1 == PURPOSE_PASSWORD
    });
    assert_eq!(
        method.content_type(),
        (HIDDEN_TEXT | SENSITIVE_DATA, PURPOSE_PASSWORD)
    );
    assert!(method.is_active(), "still composing, as a password field");

    drop(method);
    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// A dead key commits nothing and composes with the key after it, by the
/// table `run-wayland-e2e.sh` names in `XCOMPOSEFILE`; a key with no sequence
/// after the dead key cancels it and commits nothing.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_dead_key_composes_with_the_key_after_it() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e compose");

    for key in [
        evdev::KEY_APOSTROPHE,
        evdev::KEY_E,
        evdev::KEY_APOSTROPHE,
        evdev::KEY_A,
        evdev::KEY_A,
    ] {
        input.tap(key);
    }
    session.pump_until("every key's release", |session| {
        session
            .keys()
            .iter()
            .filter(|key| key.3 == ButtonState::Released)
            .count()
            == 5
    });
    assert_eq!(
        session.text(),
        vec!["é".to_string(), "a".to_string()],
        "the dead key and `e` compose, and `a` after a dead key cancels it"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// The shell synthesizes repeats from `repeat_info`, and flags every one.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_held_key_repeats_and_the_repeats_are_flagged() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e repeat");

    input.key(evdev::KEY_A, true);
    session.pump_until("the first synthesized repeat", |session| {
        session.keys().iter().any(|key| key.4)
    });
    // Long enough for several at any plausible rate.
    session.settle(Duration::from_millis(400));
    input.key(evdev::KEY_A, false);
    session.settle(Duration::from_millis(300));

    let keys = session.keys();
    let repeats: Vec<_> = keys.iter().filter(|key| key.4).collect();
    assert!(
        repeats.len() >= 2,
        "a held key repeats more than once: {keys:?}"
    );
    for repeat in &repeats {
        assert_eq!(repeat.0, Some(KeyCode::KeyA));
        assert_eq!(
            repeat.3,
            ButtonState::Pressed,
            "a repeat is a press; it never produces a release edge, which is \
             what keeps hold-pattern detection correct"
        );
    }
    // Exactly one real press and one real release, whatever happened in
    // between: the repeats must not have invented edges.
    let real: Vec<_> = keys.iter().filter(|key| !key.4).collect();
    assert_eq!(real.len(), 2, "one press, one release: {real:?}");
    assert_eq!(real[0].3, ButtonState::Pressed);
    assert_eq!(real[1].3, ButtonState::Released);

    // The key timestamps rise monotonically and are spaced by the compositor's
    // rate, not quantized to whenever `pump` happened to run.
    //
    // Collected *before* the clear below, which is the repeat sequence this is
    // about. Reading them after it — as this did — left the list empty and the
    // `windows(2)` check vacuously true, which reads as coverage and is not.
    //
    // Over `Key` events specifically, and that is not a narrowing: it is the
    // claim the comment above has always made. Mixing kinds does not test it,
    // because `wl_keyboard.key` carries a **millisecond** and `wl_pointer.enter`
    // carries no timestamp at all, so the backend stamps the latter from its own
    // clock at full precision. Two events in the same millisecond then order
    // either way — a truncation artefact of the protocol rather than anything
    // the backend chose, and an assertion that failed on it would be reporting
    // Wayland's units as a defect.
    let times: Vec<Duration> = session
        .events
        .iter()
        .filter(|event| matches!(event, ShellEvent::Key { .. }))
        .filter_map(|event| event.time().map(crcbl_shell::EventTime::as_duration))
        .collect();
    assert!(
        times.len() > repeats.len(),
        "every repeat carried a timestamp, and so did the press and release \
         around them: {times:?}"
    );
    assert!(
        times.windows(2).all(|pair| pair[1] >= pair[0]),
        "timestamps never go backwards: {times:?}"
    );

    // Each repeat types as its press did, and after it.
    assert_eq!(
        session.text(),
        vec!["a".to_string(); repeats.len() + 1],
        "the press and every repeat commit the key's text"
    );
    let order: Vec<&'static str> = session
        .events
        .iter()
        .map(ShellEvent::name)
        .filter(|name| *name == "Key" || *name == "TextCommit")
        .collect();
    assert!(
        order
            .windows(2)
            .all(|pair| pair != ["TextCommit", "TextCommit"]),
        "text follows its key, one commit per press: {order:?}"
    );

    // And repeats stop on release rather than running forever.
    session.events.clear();
    session.settle(Duration::from_millis(300));
    assert!(
        session.keys().is_empty(),
        "the release stopped the repeat: {:?}",
        session.keys()
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// **Dropping the devices waits for the compositor to read what they sent.** A
/// compositor that sees a client hang up discards what it has not read, a
/// key's release included, so a test that only flushed could leave that key
/// held for the next one. Asked without a pump, which would read the answer
/// itself and could be in time for it either way.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn input_sent_before_the_devices_are_dropped_has_been_answered() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e drop");
    // Keys reach this window before the one that is counted.
    input.tap(evdev::KEY_A);
    session.pump_until("the first release", |session| {
        session
            .keys()
            .iter()
            .any(|key| key.3 == ButtonState::Released)
    });
    let before = key_releases_dispatched();

    input.tap(evdev::KEY_A);
    drop(input);

    assert_eq!(
        key_releases_dispatched() - before,
        1,
        "the release had not come back when the drop returned"
    );
    session.shell.destroy_window(window).expect("destroy");
}

/// Pointer focus, motion, buttons — from a compositor that hit-tested them.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn pointer_focus_motion_and_buttons_come_back_in_window_pixels() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e pointer");

    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter the surface", |session| {
        session.names().contains(&"PointerFocus")
    });
    let entered = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::PointerFocus {
                entered: true,
                position,
                ..
            } => Some(*position),
            _ => None,
        })
        .expect("an enter with a position");
    let entered = entered.expect("the compositor said where");
    assert!(
        (entered.x - 960.0).abs() < 2.0 && (entered.y - 540.0).abs() < 2.0,
        "the pointer entered where it was put, in window pixels: {entered:?}"
    );

    session.take_names();
    input.move_to(200, 300, LAYOUT_SIZE);
    // Wait for the motion that carries the *new* position, not merely for any
    // motion: the enter above can still have one in flight, and a probe that
    // accepted it would pass on a stale value.
    session.pump_until("a motion event at the new position", |session| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerMotion { abs: Some(abs), .. } => {
                (abs.x - 200.0).abs() < 2.0 && (abs.y - 300.0).abs() < 2.0
            }
            _ => false,
        })
    });

    session.take_names();
    input.button(evdev::BTN_LEFT, true);
    input.button(evdev::BTN_LEFT, false);
    input.button(evdev::BTN_SIDE, true);
    input.button(evdev::BTN_SIDE, false);
    session.pump_until("four button events", |session| {
        session
            .events
            .iter()
            .filter(|event| event.name() == "Button")
            .count()
            >= 4
    });
    let buttons: Vec<(PointerButton, ButtonState)> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Button { button, state, .. } => Some((*button, *state)),
            _ => None,
        })
        .collect();
    assert_eq!(
        buttons,
        [
            (PointerButton::Left, ButtonState::Pressed),
            (PointerButton::Left, ButtonState::Released),
            (PointerButton::Back, ButtonState::Pressed),
            (PointerButton::Back, ButtonState::Released),
        ],
        "BTN_SIDE is the thumb 'back' button, not an anonymous index"
    );
    let position = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::Button { position, .. } => Some(*position),
            _ => None,
        })
        .expect("Button");
    assert!(
        position.is_some(),
        "a click carries where it happened; that is the whole event"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// The pointer outside an input region is not the window's: moving there
/// leaves the window as moving onto any other surface would, and `None` gives
/// the whole window back.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn the_pointer_outside_an_input_region_leaves_the_window() {
    let mut session = Session::open();
    assert!(
        session.shell.caps().contains(ShellCaps::INPUT_REGION),
        "wl_surface.set_input_region is core protocol"
    );
    let (window, input) = session.with_input("crcbl e2e input region");
    // The right half of the fullscreen window.
    let half = OUTPUT_SIZE.width / 2;
    let middle = OUTPUT_SIZE.height / 2;
    let region = [PhysicalRect::new(
        i32::try_from(half).expect("an output is narrower than i32::MAX"),
        0,
        OUTPUT_SIZE.width - half,
        OUTPUT_SIZE.height,
    )];
    session
        .shell
        .set_input_region(window, Some(&region))
        .expect("set_input_region");
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, window).expect("roundtrip");

    let at = |position: Option<crcbl_shell::PhysicalPoint>, x: u32| {
        position.is_some_and(|position| (position.x - f64::from(x)).abs() < 2.0)
    };
    let inside = half + half / 2;
    input.move_to(inside, middle, LAYOUT_SIZE);
    session.pump_until("the pointer over the region", |session| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerFocus {
                window: w,
                entered: true,
                position,
                ..
            } => *w == window && at(*position, inside),
            ShellEvent::PointerMotion { window: w, abs, .. } => *w == window && at(*abs, inside),
            _ => false,
        })
    });

    session.take_names();
    input.move_to(half / 2, middle, LAYOUT_SIZE);
    session.pump_until("the pointer to leave outside the region", |session| {
        session.events.iter().any(|event| {
            matches!(event, ShellEvent::PointerFocus { window: w, entered: false, .. } if *w == window)
        })
    });

    session.take_names();
    session
        .shell
        .set_input_region(window, None)
        .expect("the whole window back");
    crcbl_shell::wayland_test_support::roundtrip(&*session.shell, window).expect("roundtrip");
    let outside = half / 4;
    input.move_to(outside, middle, LAYOUT_SIZE);
    session.pump_until("the pointer to enter where the region was not", |session| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerFocus {
                window: w,
                entered: true,
                position,
                ..
            } => *w == window && at(*position, outside),
            _ => false,
        })
    });

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// **Crossing from one of our windows into another leaves the first before
/// entering the second.** The Wayland half of the Win32 fix in which the
/// second window's arrival swallowed the first's leave, so the first stayed
/// hovered: here `wl_pointer.leave` and `enter` name their surfaces, and each
/// must reach its own window, in that order.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn crossing_into_another_of_our_windows_leaves_the_first() {
    let mut session = Session::open();
    let first = session.create_mapped(&tiled("crcbl e2e left tile"));
    let second = session.create_mapped(&tiled("crcbl e2e right tile"));
    let half = PhysicalSize::new(OUTPUT_SIZE.width / 2, OUTPUT_SIZE.height);
    session.pump_until("two tiles side by side", |session| {
        session.size(first) == Some(half) && session.size(second) == Some(half)
    });
    let input = VirtualInput::attach(&*session.shell, first).expect("virtual devices");
    let middle = OUTPUT_SIZE.height / 2;
    let focus = |events: &[ShellEvent], of: WindowId, entered: bool| {
        events.iter().position(|event| {
            matches!(event, ShellEvent::PointerFocus { window, entered: e, .. }
                if *window == of && *e == entered)
        })
    };

    // sway puts the first tile on the left.
    input.move_to(half.width / 2, middle, LAYOUT_SIZE);
    session.pump_until("the pointer in the left tile", |session| {
        focus(&session.events, first, true).is_some()
    });
    session.events.clear();

    input.move_to(half.width + half.width / 2, middle, LAYOUT_SIZE);
    session.pump_until("the pointer in the right tile", |session| {
        focus(&session.events, second, true).is_some()
    });
    let left = focus(&session.events, first, false);
    let entered = focus(&session.events, second, true);
    assert!(
        left.is_some_and(|left| entered.is_some_and(|entered| left < entered)),
        "the left tile hears its leave before the right one its entry: {:?}",
        session.names()
    );

    drop(input);
    session.shell.destroy_window(second).expect("destroy");
    session.shell.destroy_window(first).expect("destroy");
}

/// A wheel detent is detents, not the pixel count the compositor made up.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_wheel_notch_is_reported_as_a_detent_not_as_pixels() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e wheel");

    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });
    session.take_names();

    input.wheel(1);
    session.pump_until("a wheel event", |session| {
        session.names().contains(&"Wheel")
    });
    // Everything else the compositor had queued has been delivered by now, so
    // the "exactly one Wheel" count below is counting this notch alone.
    session.settle(Duration::from_millis(150));
    let delta = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::Wheel { delta, .. } => Some(*delta),
            _ => None,
        })
        .expect("Wheel");
    match delta {
        ScrollDelta::Lines { x, y } => {
            assert!((x).abs() < f32::EPSILON, "a vertical notch has no x: {x}");
            assert!(
                (y.abs() - 1.0).abs() < 0.01,
                "one notch is one detent, not {y}"
            );
        }
        ScrollDelta::Pixels { .. } => panic!(
            "a notched wheel reported pixels; `ScrollDelta` exists precisely so \
             this cannot be collapsed: {delta:?}"
        ),
    }
    // Exactly one wheel event for one notch, even though the compositor sends
    // an `axis` and an `axis_value120` for it.
    assert_eq!(
        session
            .events
            .iter()
            .filter(|event| event.name() == "Wheel")
            .count(),
        1,
        "one notch is one event: {:?}",
        session.names()
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// The other half of [`ScrollDelta`]: a touchpad reports pixels.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_touchpad_scroll_is_reported_as_pixels_not_as_detents() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e touchpad");

    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });
    session.take_names();

    input.touchpad_scroll(13.0);
    session.pump_until("a wheel event", |session| {
        session.names().contains(&"Wheel")
    });
    let delta = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::Wheel { delta, .. } => Some(*delta),
            _ => None,
        })
        .expect("Wheel");
    match delta {
        ScrollDelta::Pixels { x, y } => {
            assert!(x.abs() < 1e-6, "a vertical scroll has no x: {x}");
            assert!(
                (y + 13.0).abs() < 0.5,
                "13 px down is -13 in the engine's away-from-the-user \
                 convention, got {y}"
            );
        }
        ScrollDelta::Lines { .. } => panic!(
            "a continuous scroll was rounded into detents; a touchpad has no \
             detents to round to: {delta:?}"
        ),
    }

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Pointer lock plus relative motion — the pair a first-person camera needs.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_locked_pointer_reports_raw_motion_and_no_absolute_position() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e lock");

    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });

    session
        .shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("pointer-constraints is advertised");
    assert_eq!(
        session
            .shell
            .window_state(window)
            .expect("live")
            .pointer_mode,
        PointerMode::Locked
    );
    session.settle(Duration::from_millis(200));
    session.take_names();

    input.move_by(12.0, -7.0);
    // Again, the *specific* delta rather than any relative motion: an absolute
    // move still in flight from before the lock also carries one.
    session.pump_until("the relative motion we sent", |session| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerMotion {
                raw_delta: Some((dx, dy)),
                ..
            } => (dx - 12.0).abs() < 1.0 && (dy + 7.0).abs() < 1.0,
            _ => false,
        })
    });
    for event in &session.events {
        if let ShellEvent::PointerMotion { abs, .. } = event {
            assert_eq!(
                *abs, None,
                "a locked pointer has no meaningful absolute position, and \
                 reporting the frozen one would make a camera appear to work"
            );
        }
    }

    // Unlocking restores absolute reporting.
    session
        .shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("free");
    session.settle(Duration::from_millis(200));
    session.take_names();
    input.move_to(400, 400, LAYOUT_SIZE);
    session.pump_until("absolute motion again", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { abs: Some(_), .. }))
    });

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Confinement is a separate capability and a separate constraint object.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn confining_the_pointer_is_accepted_and_reported_in_window_state() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e confine");

    session
        .shell
        .set_pointer_mode(window, PointerMode::Confined)
        .expect("pointer-constraints advertises confine too");
    assert_eq!(
        session
            .shell
            .window_state(window)
            .expect("live")
            .pointer_mode,
        PointerMode::Confined
    );
    // Switching straight from one constraint to the other must destroy the
    // first: `zwp_pointer_constraints_v1` raises `already_constrained` and
    // disconnects the client otherwise, which would show up as every later
    // assertion failing at once.
    session
        .shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("relock");
    session
        .shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("free");
    session.settle(Duration::from_millis(200));
    assert!(
        session.shell.window_state(window).is_ok(),
        "the connection survived three constraint changes"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Hiding the cursor needs no buffer, and a shape goes through
/// `cursor-shape-v1`, which sway offers.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn hiding_the_cursor_and_naming_every_shape_are_valid_protocol() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e cursor");
    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });

    // A shape the compositor's bound version lacks is `invalid_shape`, a
    // protocol error that disconnects the client, so every shape is sent.
    assert!(session.shell.caps().contains(ShellCaps::CURSOR_SHAPE));
    session.shell.set_cursor(window, None).expect("hide");
    for &shape in CursorIcon::ALL {
        session
            .shell
            .set_cursor(window, Some(shape))
            .expect("a shape is applied");
    }
    // A protocol error closes the connection, after which nothing arrives:
    // motion reaching the window is the proof none was raised.
    session.take_names();
    input.move_to(980, 560, LAYOUT_SIZE);
    session.pump_until(
        "motion after a null-surface set_cursor and every set_shape",
        |session| session.names().contains(&"PointerMotion"),
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// Unplugging the seat's devices mid-session is survivable.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn a_seat_that_loses_its_devices_drops_focus_and_keeps_running() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e hotplug");
    input.move_to(960, 540, LAYOUT_SIZE);
    session.pump_until("the pointer to enter", |session| {
        session.names().contains(&"PointerFocus")
    });
    session.take_names();

    // Unplug both. `wl_seat.capabilities` drops to zero, and the backend has to
    // release its `wl_pointer` and `wl_keyboard` without leaving the window
    // focused by a device that no longer exists.
    drop(input);
    session.pump_until("the pointer to leave with its device", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerFocus { entered: false, .. }))
    });
    session.settle(Duration::from_millis(200));
    assert!(
        session.shell.window_state(window).is_ok(),
        "losing every input device is not a disconnect"
    );

    // And plugging them back in works, which is the half that a shell that
    // only handled removal would fail.
    let input = VirtualInput::attach(&*session.shell, window).expect("replug");
    session.take_names();
    input.move_to(500, 500, LAYOUT_SIZE);
    session.pump_until("the pointer to come back", |session| {
        session.names().contains(&"PointerFocus")
    });

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}

/// The epoch contract, exercised through the seam rather than asserted about.
#[test]
#[ignore = "needs a Wayland compositor; run tests/run-wayland-e2e.sh"]
fn aligning_the_event_clock_moves_input_timestamps_onto_the_engine_epoch() {
    let mut session = Session::open();
    let (window, input) = session.with_input("crcbl e2e clock");

    // Pretend the engine clock has been running for a minute before the shell
    // was created. Every subsequent timestamp must be past that mark.
    session.shell.align_event_clock(Duration::from_secs(60));
    session.take_names();

    input.tap(evdev::KEY_A);
    session.pump_until("a timestamped input event", |session| {
        session.events.iter().any(ShellEvent::is_input)
    });
    let time = session
        .events
        .iter()
        .find_map(ShellEvent::time)
        .expect("an input event")
        .as_duration();
    assert!(
        time >= Duration::from_secs(60),
        "after alignment the compositor's clock reads as engine time, got {time:?}"
    );
    assert!(
        time < Duration::from_secs(600),
        "and it is not the raw CLOCK_MONOTONIC value, which is uptime: {time:?}"
    );

    drop(input);
    session.shell.destroy_window(window).expect("destroy");
}
