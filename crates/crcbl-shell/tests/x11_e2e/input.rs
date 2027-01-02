//! Keyboard, text, pointer and cursor input.

use crcbl_shell::x11_test_support::CursorImage;
use crcbl_shell::{
    ButtonState,
    CursorIcon,
    KeyCode,
    Modifiers,
    PhysicalPoint,
    PhysicalRect,
    PointerButton,
    PointerMode,
    ScrollDelta,
    ShellCaps,
    ShellEvent,
    WindowId,
};

use super::harness::{
    Session,
    desc,
    keycode,
};

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

/// A keystroke arrives with all three views of it, and commits text.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_keystroke_carries_the_keycode_the_keysym_and_the_text() {
    let mut session = Session::open();
    let window = session.window(&desc("keys"));
    session.focus(window);
    session.take_names();

    session.peer.key(keycode::A, true);
    session.peer.key(keycode::A, false);
    session.pump_until("the keystroke", |session| {
        session
            .events
            .iter()
            .filter(|event| matches!(event, ShellEvent::Key { .. }))
            .count()
            >= 2
    });

    let keys: Vec<_> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Key {
                scancode,
                key_code,
                keysym,
                state,
                repeat,
                ..
            } => Some((*scancode, *key_code, *keysym, *state, *repeat)),
            _ => None,
        })
        .collect();
    let (scancode, key_code, keysym, state, repeat) = keys[0];
    assert_eq!(
        scancode.0, 30,
        "the raw code is evdev's, so it matches the Wayland backend"
    );
    assert_eq!(key_code, Some(KeyCode::KeyA), "the physical position");
    assert_eq!(state, ButtonState::Pressed);
    assert!(!repeat, "the first press is not a repeat");
    if session.shell.caps().contains(ShellCaps::TEXT_COMPOSE) {
        assert_eq!(
            keysym,
            crcbl_shell::Keysym::from_char('a'),
            "the layout's symbol"
        );
        assert!(
            session.names().contains(&"TextCommit"),
            "a printable key commits text: {:?}",
            session.names()
        );
    }
    assert_eq!(keys[1].3, ButtonState::Released);
    assert!(!keys[1].4);
}

/// Runs `setxkbmap` with `args` against the harness's display.
fn setxkbmap(args: &[&str]) {
    let status = crcbl_spawn::command("setxkbmap")
        .args(args)
        .status()
        .expect("setxkbmap is installed");
    assert!(status.success(), "setxkbmap {args:?} failed: {status}");
}

/// The server's layout as `us(intl)`, where the apostrophe is `dead_acute`,
/// until dropped, when it is plain `us` again for every test after this one.
struct DeadKeyLayout;

impl DeadKeyLayout {
    fn set() -> Self {
        setxkbmap(&["-layout", "us", "-variant", "intl"]);
        Self
    }
}

impl Drop for DeadKeyLayout {
    fn drop(&mut self) {
        setxkbmap(&["-layout", "us", "-variant", ""]);
    }
}

/// **A dead key commits nothing and composes with the key after it**, through
/// the server's own keymap and the table `run-x11-xorg-e2e.sh` names in
/// `XCOMPOSEFILE`; a key with no sequence after the dead key cancels it and
/// commits nothing. The X11 half of the sway suite's
/// `a_dead_key_composes_with_the_key_after_it`, and an `xorg_` test because
/// Xvfb 21.1 compiles a layout `setxkbmap` sends it and keeps its own.
#[test]
#[ignore = "needs Xorg; run tests/run-x11-xorg-e2e.sh"]
fn xorg_a_dead_key_composes_with_the_key_after_it() {
    // Set before the shell connects, so the keymap it loads is this one.
    let _layout = DeadKeyLayout::set();
    let mut session = Session::open();
    assert!(
        session.shell.caps().contains(ShellCaps::TEXT_COMPOSE),
        "libxkbcommon-x11 is loaded"
    );
    let window = session.window(&desc("compose"));
    session.focus(window);
    session.take_names();

    for code in [
        keycode::APOSTROPHE,
        keycode::E,
        keycode::APOSTROPHE,
        keycode::A,
        keycode::A,
    ] {
        session.peer.key(code, true);
        session.peer.key(code, false);
    }
    let released = |session: &Session| {
        session
            .events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    ShellEvent::Key {
                        state: ButtonState::Released,
                        ..
                    }
                )
            })
            .count()
    };
    session.pump_until("every key's release", |session| released(session) == 5);
    let text: Vec<&str> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::TextCommit { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        text,
        ["é", "a"],
        "the dead key and `e` compose, and `a` after a dead key cancels it"
    );
}

/// A held key repeats, the repeats say so, and there are no phantom releases.
///
/// The X11-specific finding: auto-repeat is the *server's*, so unlike Wayland
/// there is nothing to synthesize — but without detectable auto-repeat it
/// arrives as a `KeyRelease` immediately followed by a `KeyPress` at the same
/// millisecond, and a backend that forwards both makes a jump button fire
/// thirty times a second while held.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_held_key_repeats_and_the_repeats_are_flagged() {
    let mut session = Session::open();
    let window = session.window(&desc("repeat"));
    session.focus(window);
    session.take_names();

    session.peer.key(keycode::A, true);
    session.pump_until("an auto-repeat", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Key { repeat: true, .. }))
    });
    session.peer.key(keycode::A, false);
    // Demands the release as the **last** key event, not merely as one of them.
    // `any` is satisfied by a release that was already in the list, which is
    // exactly what a backend forwarding the fake release in front of an
    // auto-repeat produces — so the probe would stop mid-repeat, and the
    // assertions below would be describing the wrong moment. Insisting on the
    // terminal element means this waits for the release it asked for.
    session.pump_until("the real release, last", |session| {
        matches!(
            session.events.iter().rev().find_map(|event| match event {
                ShellEvent::Key { state, .. } => Some(*state),
                _ => None,
            }),
            Some(ButtonState::Released)
        )
    });

    let keys: Vec<_> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Key { state, repeat, .. } => Some((*state, *repeat)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys.first(),
        Some(&(ButtonState::Pressed, false)),
        "the first press is a press"
    );
    assert_eq!(
        keys.last(),
        Some(&(ButtonState::Released, false)),
        "and the last release is a release"
    );
    assert!(
        keys.len() > 2,
        "the server repeated at least once: {keys:?}"
    );
    // The whole point: every event in between is a flagged repeat, and none of
    // them is a release. A pattern evaluator keying on `repeat == false` is
    // correct with no coordination, exactly as the seam promises.
    for (state, repeat) in &keys[1..keys.len() - 1] {
        assert_eq!(*state, ButtonState::Pressed, "no phantom release: {keys:?}");
        assert!(*repeat, "and every one is flagged: {keys:?}");
    }
}

/// A control key is a key and commits no text.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_control_key_is_a_key_and_not_committed_text() {
    let mut session = Session::open();
    if !session.shell.caps().contains(ShellCaps::TEXT_COMPOSE) {
        return;
    }
    let window = session.window(&desc("escape"));
    session.focus(window);
    session.take_names();

    session.peer.key(keycode::ESCAPE, true);
    session.peer.key(keycode::ESCAPE, false);
    session.pump_until("the escape key", |session| {
        session
            .events
            .iter()
            .filter(|event| matches!(event, ShellEvent::Key { .. }))
            .count()
            >= 2
    });
    assert!(
        session.events.iter().any(|event| matches!(
            event,
            ShellEvent::Key {
                key_code: Some(KeyCode::Escape),
                ..
            }
        )),
        "{:?}",
        session.names()
    );
    assert!(
        !session.names().contains(&"TextCommit"),
        "a text field wants Escape as a key that moves a cursor, not as a \
         literal control character in its buffer: {:?}",
        session.names()
    );
}

/// Modifiers are stamped onto the event they modify, not delivered separately.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn modifiers_are_stamped_on_the_event_they_modify() {
    let mut session = Session::open();
    let window = session.window(&desc("modifiers"));
    session.focus(window);
    session.take_names();

    session.peer.key(keycode::LEFT_SHIFT, true);
    session.peer.key(keycode::A, true);
    // Waits for *the A press*, not for two key events of any kind. Counting is
    // the trap: hold Shift long enough — which a loaded machine does for you —
    // and the server's own auto-repeat supplies the second event, the count is
    // satisfied with no A in sight, and the `expect` below fires on a backend
    // that was about to be right.
    session.pump_until("shift+a", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    key_code: Some(KeyCode::KeyA),
                    ..
                }
            )
        })
    });
    let shifted = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::Key {
                key_code: Some(KeyCode::KeyA),
                modifiers,
                keysym,
                ..
            } => Some((*modifiers, *keysym)),
            _ => None,
        })
        .expect("the A press");
    session.peer.key(keycode::A, false);
    session.peer.key(keycode::LEFT_SHIFT, false);
    session.pump();

    if session.shell.caps().contains(ShellCaps::TEXT_COMPOSE) {
        assert!(
            shifted.0.contains(Modifiers::SHIFT),
            "Shift was held when A went down: {:?}",
            shifted.0
        );
        assert_eq!(
            shifted.1,
            crcbl_shell::Keysym::from_char('A'),
            "and the keysym is the shifted one"
        );
    }
}

/// **Caps Lock changes `keysym` and leaves `shortcut_keysym` alone**, so
/// `Ctrl+a` with Caps Lock on still matches as `Ctrl+a`.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn caps_lock_changes_the_keysym_and_not_the_shortcut_keysym() {
    let mut session = Session::open();
    let window = session.window(&desc("caps lock"));
    session.focus(window);
    session.take_names();
    // `(keysym, shortcut_keysym, modifiers)` of every A press so far.
    let a_presses =
        |session: &Session| -> Vec<(crcbl_shell::Keysym, crcbl_shell::Keysym, Modifiers)> {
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
    /// The session while the X server's Caps Lock is on. The lock outlives
    /// this test, so dropping this turns it off again — on a panic's unwind
    /// too — rather than leaving the rest of the suite typing capitals.
    struct CapsLockOn(Option<Session>);
    impl CapsLockOn {
        fn lock(session: Session) -> Self {
            tap(&session, keycode::CAPS_LOCK);
            Self(Some(session))
        }
        fn session(&mut self) -> &mut Session {
            self.0.as_mut().expect("still locked")
        }
        /// Turns Caps Lock off and hands the session back.
        fn unlock(mut self) -> Session {
            let session = self.0.take().expect("still locked");
            tap(&session, keycode::CAPS_LOCK);
            session
        }
    }
    impl Drop for CapsLockOn {
        fn drop(&mut self) {
            if let Some(session) = &self.0 {
                tap(session, keycode::CAPS_LOCK);
            }
        }
    }
    fn tap(session: &Session, keycode: u8) {
        session.peer.key(keycode, true);
        session.peer.key(keycode, false);
    }

    let mut locked = CapsLockOn::lock(session);
    tap(locked.session(), keycode::A);
    locked
        .session()
        .pump_until("the A with Caps Lock on", |session| {
            !a_presses(session).is_empty()
        });
    let mut session = locked.unlock();
    tap(&session, keycode::A);
    session.pump_until("the A with Caps Lock off", |session| {
        a_presses(session).len() == 2
    });

    let presses = a_presses(&session);
    if session.shell.caps().contains(ShellCaps::TEXT_COMPOSE) {
        assert!(
            presses[0].2.contains(Modifiers::CAPS_LOCK),
            "Caps Lock was on: {presses:?}"
        );
        assert_eq!(
            presses[0].0,
            crcbl_shell::Keysym::from_char('A'),
            "Caps Lock types the capital: {presses:?}"
        );
        assert_eq!(
            presses[0].1,
            crcbl_shell::Keysym::from_char('a'),
            "a shortcut matches as if Caps Lock were off: {presses:?}"
        );
        assert!(!presses[1].2.contains(Modifiers::CAPS_LOCK), "{presses:?}");
        assert_eq!(
            (presses[1].0, presses[1].1),
            (
                crcbl_shell::Keysym::from_char('a'),
                crcbl_shell::Keysym::from_char('a')
            ),
            "Caps Lock off: {presses:?}"
        );
    }
}

/// The pointer outside an input shape is not the window's: moving there
/// leaves the window, as moving onto any other window would, and `None`
/// restores the whole window.
///
/// With no window manager the pointer outside goes to the root; under one, to
/// the frame the client sits in. Either way it is not this window's.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn the_pointer_outside_an_input_region_leaves_the_window() {
    let mut session = Session::open();
    let window = session.window(&desc("input region"));
    let size = session
        .shell
        .window_state(window)
        .expect("live window")
        .size()
        .expect("configured");
    let (width, height) = (
        i16::try_from(size.width).expect("a test window fits in an i16"),
        i16::try_from(size.height).expect("a test window fits in an i16"),
    );
    let half = width / 2;
    let inside = session.point_in(window, half + half / 2, height / 2);
    let outside = session.point_in(window, half / 2, height / 2);
    let elsewhere = session.point_in(window, half / 4, height / 2);
    session
        .shell
        .set_input_region(
            window,
            Some(&[PhysicalRect::new(
                i32::from(half),
                0,
                size.width - u32::from(half.unsigned_abs()),
                size.height,
            )]),
        )
        .expect("set_input_region");
    session.pump();
    session.take_names();

    let ours = |session: &Session, entered: bool| {
        session.events.iter().any(|event| match event {
            ShellEvent::PointerFocus {
                window: w,
                entered: e,
                ..
            } => *w == window && *e == entered,
            ShellEvent::PointerMotion { window: w, .. } => entered && *w == window,
            _ => false,
        })
    };
    session.peer.motion(inside.0, inside.1);
    session.pump_until("the pointer over the region", |session| ours(session, true));
    session.take_names();
    session.peer.motion(outside.0, outside.1);
    session.pump_until("the pointer to leave outside the region", |session| {
        ours(session, false)
    });

    session
        .shell
        .set_input_region(window, None)
        .expect("the whole window back");
    session.pump();
    session.take_names();
    session.peer.motion(elsewhere.0, elsewhere.1);
    session.pump_until("the pointer back where the region was not", |session| {
        ours(session, true)
    });
}

/// The pointer's three event kinds, including the wheel that X11 spells as
/// buttons 4 and 5.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn pointer_motion_buttons_and_the_wheel_all_arrive() {
    let mut session = Session::open();
    let window = session.window(&desc("pointer"));
    session.focus(window);
    session.take_names();

    // Into the window, not to a screen coordinate that is only inside it when
    // nothing has placed it — see `Session::point_in`.
    let (x, y) = session.point_in(window, 100, 100);
    session.peer.motion(x, y);
    session.pump_until("the pointer to enter", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::PointerFocus { entered: true, .. } | ShellEvent::PointerMotion { .. }
            )
        })
    });

    session.peer.button(1, true);
    session.peer.button(1, false);
    session.pump_until("the click", |session| {
        session
            .events
            .iter()
            .filter(|event| matches!(event, ShellEvent::Button { .. }))
            .count()
            >= 2
    });
    let buttons: Vec<_> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Button { button, state, .. } => Some((*button, *state)),
            _ => None,
        })
        .collect();
    assert_eq!(buttons[0], (PointerButton::Left, ButtonState::Pressed));
    assert_eq!(buttons[1], (PointerButton::Left, ButtonState::Released));

    session.events.clear();
    // Button 4 is a wheel notch, and its *release* must not double it.
    session.peer.button(4, true);
    session.peer.button(4, false);
    session.pump_until("the wheel", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Wheel { .. }))
    });
    let wheels: Vec<_> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Wheel { delta, .. } => Some(*delta),
            _ => None,
        })
        .collect();
    assert_eq!(
        wheels,
        vec![ScrollDelta::Lines { x: 0.0, y: 1.0 }],
        "one notch, one event — the release half carries nothing"
    );
    assert!(
        !session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Button { .. })),
        "a wheel notch is not a button press: {:?}",
        session.names()
    );
}

/// Raw, unaccelerated relative motion — the thing a first-person camera reads.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn raw_relative_motion_is_delivered_for_mouselook() {
    let mut session = Session::open();
    assert!(session.shell.caps().has_mouselook());
    let window = session.window(&desc("mouselook"));
    session.focus(window);
    // The pointer has to be *parked* before the measured move, not merely
    // asked to park: a single pump that did not yet contain the first motion
    // leaves it to arrive after the clear, and the delta then measured is the
    // one from wherever the pointer started — which points in no particular
    // direction and fails the sign check at random.
    session.peer.motion(300, 300);
    session.pump_until("the pointer to park", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    });
    session.events.clear();

    session.peer.motion(340, 320);
    session.pump_until("raw motion", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::PointerMotion {
                    raw_delta: Some(_),
                    ..
                }
            )
        })
    });
    let (dx, dy) = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::PointerMotion {
                raw_delta: Some(delta),
                ..
            } => Some(*delta),
            _ => None,
        })
        .expect("just waited for it");
    assert!(
        dx > 0.0 && dy > 0.0,
        "the pointer moved right and down: ({dx}, {dy})"
    );
}

/// Locking the pointer suppresses the absolute position, which is the
/// invariant `PointerMotion` documents for that mode.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_locked_pointer_reports_no_absolute_position() {
    let mut session = Session::open();
    let window = session.window(&desc("lock"));
    session.focus(window);
    // Drained before the lock, not merely pumped once: a motion produced while
    // the pointer was still free carries a position, and one still in flight
    // when `events` is cleared below would be read as a locked-pointer motion
    // that leaked an absolute position — a failure of a passing backend.
    session.peer.motion(300, 300);
    session.pump_until("the pointer to park", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    });

    session
        .shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("the server had no other grab");
    assert_eq!(
        session
            .shell
            .window_state(window)
            .expect("state")
            .pointer_mode,
        PointerMode::Locked
    );
    session.events.clear();

    for step in 1..=8 {
        session.peer.motion(300 + step * 7, 300 + step * 5);
        session.pump();
    }
    // Waiting for at least one is what makes the loop below an assertion rather
    // than a formality: eight fixed pumps on a loaded machine can deliver
    // nothing at all, and a `for` over an empty list passes without having
    // looked at anything.
    session.pump_until("motion while locked", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    });
    for event in &session.events {
        if let ShellEvent::PointerMotion { abs, .. } = event {
            assert_eq!(*abs, None, "a locked pointer has no meaningful position");
        }
    }

    session
        .shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("ungrab");
    assert_eq!(
        session
            .shell
            .window_state(window)
            .expect("state")
            .pointer_mode,
        PointerMode::Free
    );
}

/// A locked pointer that nears an edge is put back in the middle, so it never
/// comes to rest against one.
///
/// Read after unlocking, by nudging it: a locked pointer reports no position.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_locked_pointer_near_an_edge_is_warped_back_to_the_middle() {
    let mut session = Session::open();
    let window = session.window(&desc("recentre"));
    session.focus(window);
    let size = session
        .shell
        .window_state(window)
        .expect("state")
        .size()
        .expect("configured");
    let width = i16::try_from(size.width).expect("a test window fits in an i16");
    let height = i16::try_from(size.height).expect("a test window fits in an i16");
    let moved = |session: &Session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    };

    session
        .shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("the server had no other grab");
    session.settle();
    session.events.clear();
    let (x, y) = session.point_in(window, width - 4, height / 2);
    session.peer.motion(x, y);
    session.pump_until("motion towards the edge", |session| moved(session));
    // The event waited for is the raw one, while the recentring runs on the core
    // `MotionNotify`, which can still be on its way. Unlocked before it arrives,
    // it would be read as free motion and nothing would warp.
    session.settle();

    session
        .shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("ungrab");
    session.settle();
    session.events.clear();
    session.peer.nudge(1, 0);
    // Waited for by its position: a raw event whose position query failed has
    // none.
    let position = |session: &Session| {
        session.events.iter().find_map(|event| match event {
            ShellEvent::PointerMotion { abs: Some(at), .. } => Some(*at),
            _ => None,
        })
    };
    session.pump_until("the nudged pointer's position", |session| {
        position(session).is_some()
    });
    let landed = position(&session).expect("just waited for it");
    let middle = f64::from(width / 2);
    assert!(
        (landed.x - middle - 1.0).abs() < 2.0,
        "the pointer was left at {landed:?}, not warped to the middle ({middle})"
    );
}

/// Warping moves the pointer — the capability Wayland deliberately lacks.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn warping_the_pointer_moves_it() {
    let mut session = Session::open();
    let window = session.window(&desc("warp"));
    session.focus(window);
    // Parked and drained before the warp: a motion from this move still in
    // flight when `events` is cleared is indistinguishable from the warp's own,
    // and the assertion below would then be checking that the pointer landed at
    // (500, 500) — which it did, at the wrong step.
    session.peer.motion(500, 500);
    session.pump_until("the pointer to park", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    });
    session.events.clear();

    session
        .shell
        .warp_pointer(window, PhysicalPoint::new(40.0, 60.0))
        .expect("warp");
    session.pump_until("the warp's motion event", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { abs: Some(_), .. }))
    });
    let landed = session
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            ShellEvent::PointerMotion { abs: Some(at), .. } => Some(*at),
            _ => None,
        })
        .expect("just waited for it");
    assert!(
        (landed.x - 40.0).abs() < 2.0 && (landed.y - 60.0).abs() < 2.0,
        "the pointer landed at {landed:?}"
    );
}

/// A cursor shape is the cursor the server shows over the window, loaded once
/// per shape, and hiding shows the blank cursor.
///
/// Read back through XFixes from the peer, which sees what the user would: a
/// window's `CWCursor` is write-only from outside, but the cursor it makes the
/// server display is not. Each cursor resource carries its own serial, so a
/// shape that came back as the *same* serial is the same cursor — the cache,
/// observed from another process — and one reloaded would be a new serial.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn a_cursor_shape_is_shown_over_the_window_and_loaded_once() {
    let mut session = Session::open();
    assert!(session.shell.caps().contains(ShellCaps::CURSOR_SHAPE));
    let window = session.window(&desc("cursor"));
    let (x, y) = session.point_in(window, 100, 100);
    session.peer.motion(x, y);
    session.pump_until("the pointer to enter", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::PointerFocus { entered: true, .. } | ShellEvent::PointerMotion { .. }
            )
        })
    });
    /// The cursor the peer sees the server showing.
    fn shown(session: &mut Session) -> CursorImage {
        session
            .peer
            .cursor_image()
            .expect("libxcb-xfixes and XFixes 2 on the server")
    }
    /// Sets `cursor` and waits for the server to show a cursor other than
    /// `before`.
    ///
    /// A wait for the serial to move rather than one read: the shell's request
    /// and the peer's query travel on different connections, and the server
    /// owes no order between them.
    fn set(
        session: &mut Session,
        window: WindowId,
        cursor: Option<CursorIcon>,
        before: u32,
    ) -> CursorImage {
        session
            .shell
            .set_cursor(window, cursor)
            .expect("set_cursor");
        let mut now = None;
        session.pump_until_reporting(
            "the server to show the new cursor",
            |session| {
                let image = shown(session);
                let moved = image.serial != before;
                now = Some(image);
                moved
            },
            |_| format!("; still serial {before} after {cursor:?}"),
        );
        now.expect("the wait read it")
    }
    let inherited = shown(&mut session);

    let text = set(
        &mut session,
        window,
        Some(CursorIcon::Text),
        inherited.serial,
    );
    assert!(
        !text.is_invisible(),
        "the text cursor draws something: {}x{}",
        text.width,
        text.height
    );
    let pointer = set(&mut session, window, Some(CursorIcon::Pointer), text.serial);
    assert_ne!(
        pointer.serial, inherited.serial,
        "a shape is not the root's"
    );
    assert_ne!(pointer.pixels, text.pixels, "two shapes, two images");

    let again = set(&mut session, window, Some(CursorIcon::Text), pointer.serial);
    assert_eq!(
        again.serial, text.serial,
        "the second Text is the cursor loaded for the first, not a reload"
    );

    let hidden = set(&mut session, window, None, again.serial);
    assert_eq!(
        (hidden.width, hidden.height),
        (1, 1),
        "hiding shows the blank cursor"
    );
    assert!(
        hidden.is_invisible(),
        "the blank cursor draws nothing: {:?}",
        hidden.pixels
    );
}

/// **Crossing from one of our windows into another leaves the first before
/// entering the second.** The X11 half of the Win32 fix where the second
/// window's arrival swallowed the first's leave. The second window is placed
/// clear of the first, and the pointer moved from the middle of one to the
/// middle of the other.
#[test]
#[ignore = "needs an X server; run tests/run-x11-e2e.sh"]
fn crossing_into_another_of_our_windows_leaves_the_first() {
    let mut session = Session::open();
    let first = session.window(&desc("left"));
    let second = session.window(&desc("right"));
    let xid = session.xid(second);
    session.peer.place(xid, 800, 0);
    session.pump_until("the right window to move clear of the left", |session| {
        session
            .peer
            .window_origin(xid)
            .is_some_and(|(x, _)| x >= 800)
    });
    let left = session.point_in(first, 320, 240);
    let right = session.point_in(second, 320, 240);
    let focus = |events: &[ShellEvent], of: WindowId, entered: bool| {
        events.iter().position(|event| {
            matches!(event, ShellEvent::PointerFocus { window, entered: e, .. }
                if *window == of && *e == entered)
        })
    };

    session.peer.motion(left.0, left.1);
    session.pump_until("the pointer in the left window", |session| {
        focus(&session.events, first, true).is_some()
    });
    session.take_names();
    session.peer.motion(right.0, right.1);
    session.pump_until("the pointer in the right window", |session| {
        focus(&session.events, second, true).is_some()
    });
    let left = focus(&session.events, first, false);
    let entered = focus(&session.events, second, true);
    assert!(
        left.is_some_and(|left| entered.is_some_and(|entered| left < entered)),
        "the left window hears its leave before the right one its entry: {:?}",
        session.names()
    );
}
