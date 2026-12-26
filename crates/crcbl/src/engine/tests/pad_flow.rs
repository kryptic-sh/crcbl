//! The pad pump and its pause-panel flow.

use super::*;

/// **A pad button held when the window loses focus is released**, on the
/// map the game hands over, and stays released while the pad keeps
/// reporting it held — the pad half of `lose_focus`.
#[test]
fn a_pad_button_held_when_focus_is_lost_is_released() {
    use crate::input::{
        ActionDecl, ActionKind, Binding, GamepadEvent, GamepadId, GamepadSnapshot, PadButton,
        PadKind,
    };
    let mut engine = hosted(None);
    let window = engine.window();
    let pad = GamepadId(1);
    let held = GamepadEvent::State {
        id: pad,
        snapshot: GamepadSnapshot {
            buttons: [PadButton::South].into_iter().collect(),
            ..GamepadSnapshot::neutral(PadKind::Xbox)
        },
    };
    let actions = &mut engine.game_mut().actions.0;
    actions.declare(ActionDecl {
        name: "pad_jump".to_owned(),
        kind: ActionKind::Button,
        bindings: vec![Binding::PadButton(PadButton::South)],
    });
    actions.gamepad_event(&held);
    assert!(actions.button_held("pad_jump"));

    engine
        .shell_mut()
        .set_focus(window, false)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    let actions = &mut engine.game_mut().actions.0;
    assert!(!actions.button_held("pad_jump"), "focus loss released it");
    actions.gamepad_event(&held);
    assert!(
        !actions.button_held("pad_jump"),
        "and a pad still holding it has not pressed it again",
    );
    engine.finish(ExitReason::FrameBudget).expect("teardown");
}

/// **A scripted pad press reaches the game's hook, once and in order, and
/// the game's map resolves a pad binding from it.**
#[test]
fn a_scripted_pad_press_reaches_the_game_and_its_map() {
    use crate::input::{GamepadEvent, PadButton, PadKind};
    let mut engine = hosted(None);
    declare_pad_jump(&mut engine);
    let pads = scripted_pads(&mut engine);
    let connected = GamepadEvent::Connected {
        id: PAD,
        kind: PadKind::Xbox,
    };
    let pressed = pad_holding(&[PadButton::West]);
    pads.send(connected);
    pads.send(pressed);
    engine.frame().expect("the fake never fails");

    assert_eq!(engine.game().pads, [connected, pressed]);
    assert!(
        engine.game_mut().actions.0.just_pressed("pad_jump"),
        "the game's map never saw West go down",
    );
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.game().pads.len(),
        2,
        "an event was delivered twice: {:?}",
        engine.game().pads,
    );
    engine.finish(ExitReason::FrameBudget).expect("teardown");
}

/// **A pad alone pauses, walks the pause panel and resumes from it**:
/// Start opens it, the left stick moves the selection, and South's
/// release fires `RESUME`.
#[test]
fn a_scripted_pad_pauses_and_drives_the_pause_menu() {
    use crate::input::PadButton;
    let mut engine = playing();
    let pads = scripted_pads(&mut engine);

    pads.send(pad_holding(&[PAUSE_BUTTON]));
    engine.frame().expect("the fake never fails");
    assert!(engine.is_paused(), "Start did not pause");
    pads.send(pad_holding(&[]));
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.menu_kind(), FakeMenu::Paused);
    assert!(engine.is_paused(), "letting go of Start toggled it again");
    assert_eq!(selected_row(&engine), 0);

    pads.send(pad_stick_y(-1.0));
    engine.frame().expect("the fake never fails");
    assert_eq!(selected_row(&engine), 1, "the stick did not move down");
    pads.send(pad_stick_y(0.0));
    pads.send(pad_stick_y(1.0));
    engine.frame().expect("the fake never fails");
    assert_eq!(selected_row(&engine), 0, "the stick did not move up");
    pads.send(pad_stick_y(0.0));

    pads.send(pad_holding(&[PadButton::South]));
    engine.frame().expect("the fake never fails");
    assert!(engine.is_paused(), "a press is not a release");
    pads.send(pad_holding(&[]));
    engine.frame().expect("the fake never fails");
    assert!(!engine.is_paused(), "South's release did not fire RESUME");
}

/// **The d-pad walks the pause panel** as the stick does: down moves the
/// selection down a row, up moves it back.
#[test]
fn a_scripted_pad_dpad_moves_the_pause_selection() {
    use crate::input::PadButton;
    let mut engine = playing();
    let pads = scripted_pads(&mut engine);

    pads.send(pad_holding(&[PAUSE_BUTTON]));
    pads.send(pad_holding(&[]));
    engine.frame().expect("the fake never fails");
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.menu_kind(), FakeMenu::Paused);
    assert_eq!(selected_row(&engine), 0);

    pads.send(pad_holding(&[PadButton::DpadDown]));
    engine.frame().expect("the fake never fails");
    assert_eq!(selected_row(&engine), 1, "the d-pad did not move down");
    pads.send(pad_holding(&[]));
    pads.send(pad_holding(&[PadButton::DpadUp]));
    engine.frame().expect("the fake never fails");
    assert_eq!(selected_row(&engine), 0, "the d-pad did not move up");
    assert!(engine.is_paused(), "moving the selection resumed the game");
}

/// **East backs out of the pause panel**, which is what Escape does there
/// — and with no panel up it pauses nothing.
#[test]
fn east_backs_out_of_the_pause_panel_and_nothing_else() {
    use crate::input::PadButton;
    let mut engine = playing();
    let pads = scripted_pads(&mut engine);

    pads.send(pad_holding(&[PadButton::East]));
    pads.send(pad_holding(&[]));
    engine.frame().expect("the fake never fails");
    assert!(!engine.is_paused(), "East paused a game with no panel up");

    pads.send(pad_holding(&[PAUSE_BUTTON]));
    pads.send(pad_holding(&[]));
    engine.frame().expect("the fake never fails");
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.menu_kind(), FakeMenu::Paused);

    pads.send(pad_holding(&[PadButton::East]));
    engine.frame().expect("the fake never fails");
    assert!(!engine.is_paused(), "East did not resume from the panel");
}

/// **The panel's buttons are the panel's**: South and East pressed at the
/// pause panel never reach the game — not while it is up, and not on the
/// snapshots after the press closed it, until they are let go.
#[test]
fn a_button_the_pause_panel_takes_never_reaches_the_game() {
    use crate::input::{GamepadEvent, PadButton};
    let seen = |engine: &Hosted, button: PadButton| {
        engine.game().pads.iter().any(|event| {
            matches!(event, GamepadEvent::State { snapshot, .. } if snapshot.buttons.contains(button))
        })
    };
    let mut engine = playing();
    let pads = scripted_pads(&mut engine);
    let pause = |engine: &mut Hosted| {
        pads.send(pad_holding(&[PAUSE_BUTTON]));
        pads.send(pad_holding(&[]));
        engine.frame().expect("the fake never fails");
        engine.frame().expect("the fake never fails");
        assert_eq!(engine.menu_kind(), FakeMenu::Paused);
    };

    pause(&mut engine);
    pads.send(pad_holding(&[PadButton::South]));
    engine.frame().expect("the fake never fails");
    pads.send(pad_holding(&[]));
    engine.frame().expect("the fake never fails");
    assert!(!engine.is_paused(), "South's release did not fire RESUME");
    assert!(!seen(&engine, PadButton::South), "South reached the game");

    pause(&mut engine);
    pads.send(pad_holding(&[PadButton::East]));
    engine.frame().expect("the fake never fails");
    assert!(!engine.is_paused(), "East did not resume from the panel");
    // Still held, re-sent with the panel gone.
    pads.send(pad_holding(&[PadButton::East]));
    engine.frame().expect("the fake never fails");
    assert!(!seen(&engine, PadButton::East), "East reached the game");

    // Let go and pressed again with no panel: the game's.
    pads.send(pad_holding(&[]));
    pads.send(pad_holding(&[PadButton::East]));
    engine.frame().expect("the fake never fails");
    assert!(seen(&engine, PadButton::East), "a fresh East was withheld");
}

/// **An unfocused window hears no pad**: what a pad does while the player
/// is in another window reaches neither the game nor the pause panel, and
/// the pad is heard again once focus comes back.
#[test]
fn a_pad_is_not_heard_while_the_window_is_unfocused() {
    use crate::input::PadButton;
    let mut engine = playing();
    let window = engine.window();
    let pads = scripted_pads(&mut engine);
    engine
        .shell_mut()
        .set_focus(window, false)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    let before = engine.game().pads.len();

    pads.send(pad_holding(&[PadButton::West]));
    pads.send(pad_holding(&[PAUSE_BUTTON]));
    pads.send(pad_holding(&[]));
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.game().pads.len(), before, "the game heard a pad");
    let paused = engine.is_paused();

    engine
        .shell_mut()
        .set_focus(window, true)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.is_paused(),
        paused,
        "Start toggled the pause from the background"
    );
    pads.send(pad_holding(&[PadButton::West]));
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.game().pads.len(),
        before + 1,
        "the pad is heard again once focused"
    );
}

/// **Focus loss releases what the pump pressed**, and it stays released
/// once focus is back while the pad keeps reporting it — until the player
/// lets go and presses again.
#[test]
fn focus_loss_releases_a_pad_button_the_pump_pressed() {
    use crate::input::PadButton;
    let mut engine = hosted(None);
    let window = engine.window();
    declare_pad_jump(&mut engine);
    let pads = scripted_pads(&mut engine);

    pads.send(pad_holding(&[PadButton::West]));
    engine.frame().expect("the fake never fails");
    assert!(engine.game_mut().actions.0.button_held("pad_jump"));
    engine
        .shell_mut()
        .set_focus(window, false)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    assert!(
        !engine.game_mut().actions.0.button_held("pad_jump"),
        "a held pad button survived the focus loss",
    );

    // Back, and re-sent as a backend does when anything else on the pad
    // moves.
    engine
        .shell_mut()
        .set_focus(window, true)
        .expect("the window is live");
    pads.send(pad_holding(&[PadButton::West]));
    engine.frame().expect("the fake never fails");
    assert!(
        !engine.game_mut().actions.0.button_held("pad_jump"),
        "a pad still holding West pressed it again",
    );

    pads.send(pad_holding(&[]));
    pads.send(pad_holding(&[PadButton::West]));
    engine.frame().expect("the fake never fails");
    assert!(
        engine.game_mut().actions.0.button_held("pad_jump"),
        "a fresh press after letting go was withheld",
    );
    engine.finish(ExitReason::FrameBudget).expect("teardown");
}

/// **A headless loop has no pad source**, and a run of frames hands the
/// game no pad events at all.
#[test]
fn a_headless_loop_polls_no_pads() {
    let mut engine = hosted(None);
    assert!(engine.pads.is_none(), "a headless loop picked a pad source");
    for _ in 0..3 {
        engine.frame().expect("the fake never fails");
    }
    assert!(engine.game().pads.is_empty());
    engine.finish(ExitReason::FrameBudget).expect("teardown");
}
