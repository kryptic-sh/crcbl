//! Touch contacts reaching the game and its menus.

use super::*;

/// **An on-screen control pauses the loop, and un-pauses it again.**
///
/// The half of the pause a phone can reach: no key is pressed anywhere in
/// this test, and the simulation stops and starts anyway. The tick counts on
/// either side are what says so — `is_paused` alone would pass on a flag the
/// loop set and then ignored.
#[test]
fn an_on_screen_control_can_pause_and_resume_the_loop() {
    let mut engine = hosted(None);
    // The first frame only establishes the clock's baseline, so it covers no
    // time and runs no ticks — the control below has to be told from *that*,
    // which is why the fixture is made to tick first.
    for _ in 0..3 {
        engine.frame().expect("the fake never fails");
    }
    assert!(
        engine.game().ticks > 0,
        "the fixture ticks when it is not paused",
    );

    engine.game_mut().pending_pause = true;
    engine.frame().expect("the fake never fails");
    engine.frame().expect("the fake never fails");
    assert!(engine.is_paused(), "the control's request was dropped");
    let ticks_paused = engine.game().ticks;
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.game().ticks,
        ticks_paused,
        "a paused frame ran the simulation",
    );
    assert_eq!(engine.menu_kind(), FakeMenu::Paused);

    // …and the request is *taken*, so holding the control down does not
    // toggle the pause once a frame.
    engine.frame().expect("the fake never fails");
    assert!(engine.is_paused(), "the pause toggled itself back off");

    engine.game_mut().pending_pause = true;
    engine.frame().expect("the fake never fails");
    assert!(!engine.is_paused(), "a second press did not resume");
    engine.frame().expect("the fake never fails");
    assert!(
        engine.game().ticks > ticks_paused,
        "the simulation did not start again",
    );
}

/// **The game is handed every contact, normalised, in order.**
///
/// The loop's half of the seam: two fingers land, one moves, and the game
/// sees three updates whose ids and positions are the fingers' own. The
/// positions are the surface's −1…1 with +Y up, like the pointer's — a game
/// that had to redo the DPI arithmetic per contact would get it wrong on the
/// displays nobody develops on.
#[test]
fn every_contact_reaches_the_game_normalised_to_the_surface() {
    use crcbl_core::input::{ContactId, TouchPhase};
    let mut engine = hosted(None);
    let window = engine.window();
    // The fixture's framebuffer, which is what the normalisation divides by.
    assert_eq!(engine.gpu().extent(), (640, 480));

    for (contact, phase, x, y) in [
        (1, TouchPhase::Began, 0.0, 0.0),
        (2, TouchPhase::Began, 640.0, 480.0),
        (2, TouchPhase::Moved, 320.0, 240.0),
    ] {
        engine
            .shell_mut()
            .touch(
                window,
                ContactId(contact),
                phase,
                crcbl_shell::PhysicalPoint { x, y },
            )
            .expect("the window is live");
    }
    engine.frame().expect("the fake never fails");

    assert_eq!(
        engine.game().touches,
        vec![
            // Top-left corner: −1 across, +1 up.
            TouchUpdate {
                contact: ContactId(1),
                phase: TouchPhase::Began,
                at: glam::Vec2::new(-1.0, 1.0),
            },
            // Bottom-right corner, which is the other sign in both axes —
            // a missing Y flip would put this at (1, -1)'s mirror.
            TouchUpdate {
                contact: ContactId(2),
                phase: TouchPhase::Began,
                at: glam::Vec2::new(1.0, -1.0),
            },
            TouchUpdate {
                contact: ContactId(2),
                phase: TouchPhase::Moved,
                at: glam::Vec2::ZERO,
            },
        ],
    );
    engine.finish(ExitReason::FrameBudget).expect("teardown");
}

/// **A finger still down when the window loses focus is cancelled.**
///
/// The contact's half of the obligation `held_keys` and `pointer_in_game`
/// discharge: no platform reports the end of a gesture that was interrupted
/// by the window going away, and a game left holding a finger keeps steering
/// with a stick nobody is touching.
///
/// **Cancelled and not ended**, because the player did not lift it — the
/// difference between a stick centring and a charged attack firing at
/// whatever the camera happened to be pointing at.
#[test]
fn a_contact_held_when_focus_is_lost_is_cancelled_where_it_was_last_seen() {
    use crcbl_core::input::{ContactId, TouchPhase};
    let mut engine = hosted(None);
    let window = engine.window();

    engine
        .shell_mut()
        .touch(
            window,
            ContactId(1),
            TouchPhase::Began,
            crcbl_shell::PhysicalPoint { x: 160.0, y: 120.0 },
        )
        .expect("the window is live");
    // A second finger that ends properly, so the cancel below cannot be a
    // blanket "cancel everything the game ever heard about".
    engine
        .shell_mut()
        .touch(
            window,
            ContactId(2),
            TouchPhase::Began,
            crcbl_shell::PhysicalPoint { x: 0.0, y: 0.0 },
        )
        .expect("the window is live");
    engine
        .shell_mut()
        .touch(
            window,
            ContactId(2),
            TouchPhase::Ended,
            crcbl_shell::PhysicalPoint { x: 0.0, y: 0.0 },
        )
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    let before = engine.game().touches.len();

    engine
        .shell_mut()
        .set_focus(window, false)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");

    assert_eq!(
        &engine.game().touches[before..],
        &[TouchUpdate {
            contact: ContactId(1),
            phase: TouchPhase::Cancelled,
            // Where it was last seen: (160, 120) of 640×480.
            at: glam::Vec2::new(-0.5, 0.5),
        }],
        "focus loss owed exactly one cancel, for the finger still down",
    );

    // And it is owed once: a second focus loss has nothing left to cancel.
    engine
        .shell_mut()
        .set_focus(window, true)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    engine
        .shell_mut()
        .set_focus(window, false)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.game().touches.len(),
        before + 1,
        "the loop cancelled a contact twice: {:?}",
        engine.game().touches,
    );
    engine.finish(ExitReason::FrameBudget).expect("teardown");
}

/// A whole tap of the primary finger **inside one pump**, which is what a
/// tap on a phone is: the press and the release of a real one arrive in the
/// same batch, and a check that spread them over two frames is checking a
/// gesture nobody makes.
fn primary_tap(
    engine: &mut Loop<crcbl_shell::HeadlessShell, FakeGame>,
    contact: u32,
    at: glam::Vec2,
) {
    use crcbl_core::input::TouchPhase;
    let window = engine.window();
    let point = crcbl_shell::PhysicalPoint {
        x: f64::from(at.x),
        y: f64::from(at.y),
    };
    let shell = engine.shell_mut();
    for (phase, state) in [
        (TouchPhase::Began, crcbl_shell::ButtonState::Pressed),
        (TouchPhase::Ended, crcbl_shell::ButtonState::Released),
    ] {
        shell
            .touch(window, crcbl_core::input::ContactId(contact), phase, point)
            .expect("the headless shell reports TOUCH");
        shell
            .button(
                window,
                crcbl_core::input::PointerButton::Left,
                state,
                Some(point),
            )
            .expect("the window is live");
    }
    engine.frame().expect("the fake never fails");
}

/// **A second finger presses a menu button while the first holds a
/// control.**
///
/// The lockout this routing exists for. Only the primary contact drives the
/// emulated pointer, so while a thumb is down on an on-screen stick the menu
/// hears nothing from any other finger — and a player who paused had to lift
/// the stick before `RESUME` could be tapped at all.
///
/// Both halves are asserted. The panel goes away, which is the second finger
/// having fired the button; and the first contact is **not disturbed** —
/// nothing is delivered for it, so the control it is holding keeps whatever
/// value it had, and it is still live afterwards.
#[test]
fn a_second_contact_presses_a_menu_while_the_first_holds_a_control() {
    use crcbl_core::input::{ContactId, TouchPhase};
    let mut engine = with_a_menu();

    // The thumb, on the field and down for the rest of this test. It is the
    // first contact of the gesture, so it is the one the platform emulates
    // the pointer with.
    primary_finger(
        &mut engine,
        1,
        TouchPhase::Began,
        glam::Vec2::new(40.0, 400.0),
    );
    pause_key(&mut engine);
    assert!(engine.is_paused(), "the panel never opened");
    assert_eq!(engine.menu_kind(), FakeMenu::Paused);
    let resume = menu_button(&engine);
    let held = engine.game().touches.len();

    // The other hand, on RESUME, with the thumb still down. No pointer
    // event anywhere: a second contact raises none, which is exactly why
    // this could not be done before.
    finger(&mut engine, 2, TouchPhase::Began, resume);
    assert!(engine.is_paused(), "a press is not a tap");
    finger(&mut engine, 2, TouchPhase::Ended, resume);
    assert!(
        !engine.is_paused(),
        "the second finger could not reach the panel: the run is still paused",
    );

    // The thumb was left alone: every contact delivered while the other
    // hand was pressing belongs to the second finger.
    assert!(
        engine.game().touches[held..]
            .iter()
            .all(|touch| touch.contact == ContactId(2)),
        "the menu tap disturbed the contact holding the control: {:?}",
        &engine.game().touches[held..],
    );
    // …and it is still the loop's live, primary contact, so its next move
    // reaches the game and nothing else has inherited the pointer.
    let moved = engine.game().touches.len();
    primary_finger(
        &mut engine,
        1,
        TouchPhase::Moved,
        glam::Vec2::new(60.0, 400.0),
    );
    assert_eq!(
        engine.game().touches[moved..]
            .iter()
            .map(|touch| (touch.contact, touch.phase))
            .collect::<Vec<_>>(),
        vec![(ContactId(1), TouchPhase::Moved)],
        "the thumb stopped being heard from",
    );
}

/// **One finger, one press.**
///
/// A tap arrives on both streams — the contact and the pointer the platform
/// emulates for it — and the button it lands on must fire *once*. The
/// observable is the game's own key log rather than a state that saturates:
/// `Serve::Launch` presses `SERVE_KEY` and releases it, so a button that
/// fired twice logs four events instead of two, and for a toggle like
/// `FULLSCREEN` the second fire would silently undo the first.
///
/// **The tap is one pump**, which is what makes this able to fail: with the
/// press and the release in separate batches the pointer's fire clears the
/// menu's capture before the contact reaches it, and the double fire hides.
#[test]
fn a_one_finger_tap_on_a_menu_button_fires_it_once() {
    let mut engine = with_a_menu();
    let play = menu_button(&engine);
    assert!(engine.game().keys.is_empty(), "nothing has been pressed");

    primary_tap(&mut engine, 1, play);
    assert!(engine.game().served, "the tap never fired the button");
    assert_eq!(
        engine.game().keys,
        vec![(SERVE_KEY, true), (SERVE_KEY, false)],
        "the button fired more than once for one finger",
    );
}

/// **A contact that landed before the panel presses nothing**, which is the
/// pointer's rule and has to be the finger's too.
///
/// The finger here is deliberately **not** the primary one — an anchor
/// contact is down first — so this is about the contact route rather than
/// about the pointer's `menu_owns_press`, which a primary contact would
/// have hidden behind.
#[test]
fn a_contact_that_landed_before_the_panel_fires_nothing() {
    use crcbl_core::input::TouchPhase;
    let mut engine = with_a_menu();
    // Anchor, so the finger under test is never the emulated pointer.
    primary_finger(&mut engine, 1, TouchPhase::Began, glam::Vec2::new(8.0, 8.0));
    pause_key(&mut engine);
    let resume = menu_button(&engine);
    pause_key(&mut engine);
    assert!(!engine.is_paused(), "the fixture would not un-pause");

    // Down on the field, where the panel is about to open, and lifted after
    // it has.
    finger(&mut engine, 2, TouchPhase::Began, resume);
    pause_key(&mut engine);
    assert!(engine.is_paused(), "the panel never opened");
    finger(&mut engine, 2, TouchPhase::Moved, resume);
    finger(&mut engine, 2, TouchPhase::Ended, resume);
    assert!(
        engine.is_paused(),
        "a finger that was down before the panel opened fired the button \
         that appeared under it",
    );

    // The control: a finger that lands *on* the panel still fires it, so
    // this is not a menu that stopped answering contacts.
    finger(&mut engine, 2, TouchPhase::Began, resume);
    finger(&mut engine, 2, TouchPhase::Ended, resume);
    assert!(
        !engine.is_paused(),
        "a tap made on the panel stopped working"
    );
}

/// **A gesture the system took away fires nothing, and frees the panel for
/// the next finger.**
///
/// The second half is the one that hides: a cancelled press that left the
/// menu's capture latched is invisible — the panel looks idle — and every
/// later tap does nothing.
#[test]
fn a_cancelled_contact_fires_nothing_and_leaves_the_menu_pressable() {
    use crcbl_core::input::TouchPhase;
    let mut engine = with_a_menu();
    primary_finger(&mut engine, 1, TouchPhase::Began, glam::Vec2::new(8.0, 8.0));
    pause_key(&mut engine);
    let resume = menu_button(&engine);

    finger(&mut engine, 2, TouchPhase::Began, resume);
    finger(&mut engine, 2, TouchPhase::Cancelled, resume);
    assert!(
        engine.is_paused(),
        "the system took the gesture away and the button fired anyway",
    );

    finger(&mut engine, 3, TouchPhase::Began, resume);
    finger(&mut engine, 3, TouchPhase::Ended, resume);
    assert!(
        !engine.is_paused(),
        "the cancelled press left the panel holding a capture nobody could \
         take, so the next tap did nothing",
    );
}

/// **A finger resting on the panel's background does not lock the other
/// hand out**, which is the failure a "the first contact while a panel is
/// up is the menu's" rule would have introduced in place of the one it fixed.
#[test]
fn a_contact_on_the_panels_background_leaves_the_buttons_pressable() {
    use crcbl_core::input::TouchPhase;
    let mut engine = with_a_menu();
    primary_finger(&mut engine, 1, TouchPhase::Began, glam::Vec2::new(8.0, 8.0));
    pause_key(&mut engine);
    let resume = menu_button(&engine);

    // A corner of the screen: on the panel's frame at most, on no button.
    finger(
        &mut engine,
        2,
        TouchPhase::Began,
        glam::Vec2::new(4.0, 470.0),
    );
    finger(&mut engine, 3, TouchPhase::Began, resume);
    finger(&mut engine, 3, TouchPhase::Ended, resume);
    assert!(
        !engine.is_paused(),
        "a finger resting off the buttons held the panel's press slot",
    );
}

/// **Focus lost with several contacts held cancels every one of them and drops
/// the menu's latched press**, not only the primary finger.
///
/// One finger holds the emulated pointer, one holds the start panel's `PLAY`
/// button and one rests off the panel; the focus loss is the only event in the
/// frame, and the game owes a cancel for each finger where it was last seen.
#[test]
fn focus_loss_with_several_contacts_held_cancels_them_all_and_drops_the_menus_press() {
    use crcbl_core::input::{ContactId, TouchPhase};
    let mut engine = with_a_menu();
    let window = engine.window();
    let extent = engine.gpu().extent();
    let play = menu_button(&engine);

    // The first contact is the one the platform emulates the pointer with, so
    // the second is the finger the menu hears.
    primary_finger(&mut engine, 1, TouchPhase::Began, glam::Vec2::new(8.0, 8.0));
    finger(&mut engine, 2, TouchPhase::Began, play);
    finger(
        &mut engine,
        3,
        TouchPhase::Began,
        glam::Vec2::new(320.0, 300.0),
    );
    assert!(
        engine.menus.press_captured(),
        "the finger on PLAY did not latch the menu's button"
    );
    assert!(
        !engine.game().served,
        "pressing PLAY fired it before the finger lifted"
    );
    let before = engine.game().touches.len();

    engine
        .shell_mut()
        .set_focus(window, false)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");

    assert_eq!(
        &engine.game().touches[before..],
        &[
            TouchUpdate {
                contact: ContactId(1),
                phase: TouchPhase::Cancelled,
                at: normalised(glam::Vec2::new(8.0, 8.0), extent),
            },
            TouchUpdate {
                contact: ContactId(2),
                phase: TouchPhase::Cancelled,
                at: normalised(play, extent),
            },
            TouchUpdate {
                contact: ContactId(3),
                phase: TouchPhase::Cancelled,
                at: normalised(glam::Vec2::new(320.0, 300.0), extent),
            },
        ],
        "focus loss did not cancel every held contact where it was last seen",
    );
    assert!(engine.is_paused(), "the focus loss did not pause");
    assert!(
        !engine.menus.press_captured(),
        "the menu kept the press its cancelled finger was holding"
    );
    assert!(
        !engine.game().served,
        "the cancelled finger still fired PLAY"
    );
}
