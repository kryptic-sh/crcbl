//! Input folding: pointers, contacts, keys and captured input.

use super::*;

/// **A click faster than one frame still latches and fires.**
///
/// The exception in [`PointerCapture::resolve`], and the one a naive "down
/// is false on the release frame" rule gets wrong: a tap that arrives as one
/// event pair must be `down` *and* `released` in the same batch, or
/// `UiState::interact` never sees a press and the button does nothing.
#[test]
fn a_press_and_release_in_one_batch_is_still_a_click() {
    let mut capture = PointerCapture::new();
    let mut pending = capture.pending();
    pending.pointer_pressed = true;
    pending.pointer_released = true;

    let input = capture.resolve(&pending);
    assert!(input.down, "a tap inside one frame must latch");
    assert!(input.released, "and fire in the same call");
}

/// **A press held across frames stays down until the release, and the
/// release frame is not down.**
///
/// The other half of the same rule. A release frame that still reported
/// `down` would credit the press to whatever the cursor was over at release,
/// which is the bug press capture exists to prevent.
#[test]
fn a_press_held_across_frames_goes_down_then_up_exactly_once() {
    let mut capture = PointerCapture::new();

    let mut press = capture.pending();
    press.pointer_pressed = true;
    let input = capture.resolve(&press);
    assert!(input.down && !input.released, "the press frame");

    // A still frame in between: no pointer events at all.
    let idle = capture.pending();
    let input = capture.resolve(&idle);
    assert!(input.down && !input.released, "the button is still held");

    let mut release = capture.pending();
    release.pointer_released = true;
    let input = capture.resolve(&release);
    assert!(
        !input.down && input.released,
        "the release frame must not also be down",
    );

    // …and the capture is clear afterwards, or the next still frame would
    // report a button nobody is pressing.
    let idle = capture.pending();
    let input = capture.resolve(&idle);
    assert!(!input.down && !input.released, "the capture did not clear");
}

/// **The secondary button's press is a one-frame edge**: the batch that
/// carried a right press says so, its release and a middle press do not,
/// and the next batch is quiet again — and it leaves the primary's flags
/// alone.
#[test]
fn a_right_press_is_a_secondary_press_for_one_frame() {
    use crcbl_core::input::PointerButton;
    let mut capture = PointerCapture::new();

    let mut press = capture.pending();
    press.buttons.push((PointerButton::Right, true));
    let input = capture.resolve(&press);
    assert!(input.secondary_pressed, "the right press was not reported");
    assert!(
        !input.down && !input.released,
        "it moved the primary's flags"
    );

    let idle = capture.pending();
    assert!(
        !capture.resolve(&idle).secondary_pressed,
        "it was held over"
    );

    for (button, pressed) in [(PointerButton::Right, false), (PointerButton::Middle, true)] {
        let mut other = capture.pending();
        other.buttons.push((button, pressed));
        assert!(
            !capture.resolve(&other).secondary_pressed,
            "{button:?} {pressed} was reported as a secondary press",
        );
    }
}

/// **A cursor that has never been in the window is nowhere, not at the
/// origin** — which is a real pixel, and in every sample sits inside the HUD.
#[test]
fn a_pointer_that_has_never_arrived_is_not_at_the_origin() {
    let mut capture = PointerCapture::new();
    let pending = capture.pending();
    let input = capture.resolve(&pending);
    assert!(input.pos.x.is_infinite() && input.pos.x.is_sign_negative());
    assert_eq!(capture.at(), None);
}

/// **The position carries across a batch that had no pointer event.**
#[test]
fn a_still_frame_does_not_forget_where_the_cursor_is() {
    let mut capture = PointerCapture::new();
    let mut moved = capture.pending();
    moved.pointer = Some(glam::Vec2::new(12.0, 34.0));
    capture.resolve(&moved);

    let idle = capture.pending();
    let input = capture.resolve(&idle);
    assert_eq!(input.pos, glam::Vec2::new(12.0, 34.0));
}

/// Drains the shell into a `Pending`, and reports what each event was
/// judged to be.
fn drain(shell: &mut crcbl_shell::HeadlessShell, pending: &mut Pending) -> Vec<Handled> {
    let mut verdicts = Vec::new();
    shell.pump(&mut |event| verdicts.push(pending.observe(&event)));
    verdicts
}

/// **A batch with no pointer event has not moved the pointer.**
///
/// The reason [`Pending::carrying`] exists at all, and the reason it is not
/// `Default::default()`: a menu's hover state is resolved from
/// `pending.pointer` every frame, so a loop that forgot the cursor between
/// frames would light a button under the mouse and drop it again on the
/// first frame the mouse held still.
#[test]
fn a_batch_with_no_pointer_event_keeps_the_pointer_it_started_with() {
    let (mut shell, window) = shell();
    let last = Some(glam::Vec2::new(120.0, 40.0));

    shell
        .key(
            window,
            crcbl_core::input::KeyCode::KeyA,
            crcbl_shell::ButtonState::Pressed,
        )
        .expect("the window is live");
    let mut quiet = Pending::carrying(last);
    assert!(drain(&mut shell, &mut quiet).contains(&Handled::Game));
    assert_eq!(
        quiet.pointer, last,
        "a frame of keyboard events forgot where the cursor was"
    );

    // …and a batch that *does* carry motion takes the new position.
    shell
        .move_pointer(
            window,
            crcbl_shell::PhysicalPoint { x: 7.0, y: 9.0 },
            (0.0, 0.0),
        )
        .expect("the window is live");
    let mut moved = Pending::carrying(last);
    drain(&mut shell, &mut moved);
    assert_eq!(moved.pointer, Some(glam::Vec2::new(7.0, 9.0)));
}

/// **The unaccelerated delta is what a batch reports, not the difference of
/// the positions.**
///
/// Written so the two answers cannot agree: the shell is handed a `raw_delta`
/// that is deliberately not the step between the two absolute positions, so
/// a fold that differenced `abs` — the thing
/// [`ShellEvent::PointerMotion`] tells a camera never to do — would report
/// the other number.
#[test]
fn a_batch_reports_the_unaccelerated_delta_and_not_the_positions_step() {
    let (mut shell, window) = shell();
    let point = |x: f64, y: f64| crcbl_shell::PhysicalPoint { x, y };
    for (at, raw) in [
        (point(100.0, 100.0), (4.0, -1.0)),
        (point(140.0, 90.0), (6.0, -3.0)),
    ] {
        shell
            .move_pointer(window, at, raw)
            .expect("the window is live");
    }

    let mut pending = Pending::carrying(Some(glam::Vec2::new(10.0, 10.0)));
    let verdicts = drain(&mut shell, &mut pending);
    assert!(
        verdicts.iter().all(|verdict| *verdict == Handled::Loop),
        "motion was handed to the game raw: {verdicts:?}",
    );
    assert_eq!(
        pending.motion,
        Some(glam::Vec2::new(10.0, -4.0)),
        "the two raw deltas must sum; the positions' step is (130, 80)",
    );
    assert_eq!(pending.pointer, Some(glam::Vec2::new(140.0, 90.0)));
}

/// **A backend with no relative motion still reports a movement**, from the
/// difference of successive positions — and a pointer that left the window
/// and came back somewhere else is not one enormous drag across it.
///
/// The browser is that backend: it does not set
/// [`ShellCaps::RAW_POINTER_MOTION`](crcbl_shell::ShellCaps::RAW_POINTER_MOTION),
/// and a fold that only ever read `raw_delta` would leave every drag there
/// silently doing nothing.
#[test]
fn a_backend_with_no_raw_motion_differences_positions_and_forgets_on_leave() {
    let mut shell = crcbl_shell::HeadlessShell::new()
        .with_caps(crcbl_shell::ShellCaps::DESKTOP - crcbl_shell::ShellCaps::RAW_POINTER_MOTION);
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let point = |x: f64, y: f64| crcbl_shell::PhysicalPoint { x, y };

    // The first position of a run establishes where the pointer is; only the
    // second is a movement.
    shell
        .move_pointer(window, point(200.0, 50.0), (999.0, 999.0))
        .expect("the window is live");
    shell
        .move_pointer(window, point(230.0, 70.0), (999.0, 999.0))
        .expect("the window is live");
    let mut pending = Pending::default();
    drain(&mut shell, &mut pending);
    assert_eq!(
        pending.motion,
        Some(glam::Vec2::new(30.0, 20.0)),
        "the raw delta this backend does not have must not be invented",
    );

    // Out of one edge and back in at another. The leave drops the position,
    // so the first motion afterwards has nothing to difference against.
    shell
        .set_pointer_focus(window, false, None)
        .expect("the window is live");
    shell
        .move_pointer(window, point(10.0, 400.0), (999.0, 999.0))
        .expect("the window is live");
    let mut returned = Pending::carrying(pending.pointer);
    drain(&mut shell, &mut returned);
    assert_eq!(
        returned.motion, None,
        "re-entering the window arrived as a drag across it",
    );
}

/// **Every non-primary button and every scroll survives the fold, in order
/// and unmerged.**
///
/// Both used to fall through `observe`'s `_` arm, so a hosted game could not
/// be told about them at all. The primary button still collapses to the two
/// flags a menu reads as a level, and that is asserted here too — a fold that
/// appended all five would have moved the menu's arbitration out from under
/// it.
#[test]
fn the_wheel_and_the_non_primary_buttons_survive_the_fold() {
    use crcbl_core::input::{PointerButton, ScrollDelta};
    let (mut shell, window) = shell();
    let at = Some(crcbl_shell::PhysicalPoint { x: 5.0, y: 6.0 });
    for (button, state) in [
        (PointerButton::Middle, crcbl_shell::ButtonState::Pressed),
        (PointerButton::Right, crcbl_shell::ButtonState::Pressed),
        (PointerButton::Left, crcbl_shell::ButtonState::Pressed),
        (PointerButton::Middle, crcbl_shell::ButtonState::Released),
    ] {
        shell
            .button(window, button, state, at)
            .expect("the window is live");
    }
    for delta in [
        ScrollDelta::Lines { x: 0.0, y: 1.0 },
        ScrollDelta::Pixels { x: 0.0, y: 53.0 },
    ] {
        shell.scroll(window, delta, at).expect("the window is live");
    }

    let mut pending = Pending::default();
    let verdicts = drain(&mut shell, &mut pending);
    assert!(
        verdicts.iter().all(|verdict| *verdict == Handled::Loop),
        "a button or a scroll was handed to the game raw: {verdicts:?}",
    );
    assert_eq!(
        pending.buttons,
        vec![
            (PointerButton::Middle, true),
            (PointerButton::Right, true),
            (PointerButton::Middle, false),
        ],
        "the primary button belongs to the flags, and the rest to the list",
    );
    assert!(pending.pointer_pressed && !pending.pointer_released);
    assert_eq!(
        pending.scrolls,
        vec![
            ScrollDelta::Lines { x: 0.0, y: 1.0 },
            ScrollDelta::Pixels { x: 0.0, y: 53.0 },
        ],
        "detents and pixels must not be collapsed into one number here",
    );
}

/// **Two contacts arrive as two, and moving one moves only that one.**
///
/// The claim the whole seam exists for, made where it can be checked without
/// a device: a batch carrying two fingers keeps them apart by id, a move
/// updates the finger it names, and the finger that did not move produces
/// nothing.
#[test]
fn a_batch_carries_every_contact_and_a_move_names_the_one_that_moved() {
    use crcbl_core::input::{ContactId, TouchPhase};
    let (mut shell, window) = shell();
    let point = |x: f64, y: f64| crcbl_shell::PhysicalPoint { x, y };

    for (contact, phase, at) in [
        (1, TouchPhase::Began, point(100.0, 200.0)),
        (2, TouchPhase::Began, point(500.0, 40.0)),
        (2, TouchPhase::Moved, point(520.0, 60.0)),
    ] {
        shell
            .touch(window, ContactId(contact), phase, at)
            .expect("the window is live");
    }

    let mut pending = Pending::default();
    let verdicts = drain(&mut shell, &mut pending);
    assert!(
        verdicts.iter().all(|verdict| *verdict == Handled::Loop),
        "a contact was handed to the game raw: {verdicts:?}",
    );
    assert_eq!(
        pending.touches,
        vec![
            TouchContact {
                contact: ContactId(1),
                phase: TouchPhase::Began,
                at: glam::Vec2::new(100.0, 200.0),
            },
            TouchContact {
                contact: ContactId(2),
                phase: TouchPhase::Began,
                at: glam::Vec2::new(500.0, 40.0),
            },
            TouchContact {
                contact: ContactId(2),
                phase: TouchPhase::Moved,
                at: glam::Vec2::new(520.0, 60.0),
            },
        ],
    );
    // The finger that held still reported once and is still where it landed
    // — a batch that credited the move to the wrong contact would put it at
    // the other's position.
    let first: Vec<glam::Vec2> = pending
        .touches
        .iter()
        .filter(|touch| touch.contact == ContactId(1))
        .map(|touch| touch.at)
        .collect();
    assert_eq!(first, vec![glam::Vec2::new(100.0, 200.0)]);

    // And a contact is not a pointer: the menu's hover state and the
    // button's edges are the pointer stream's, and a finger must not move
    // either of them on a backend where both arrive.
    assert_eq!(pending.pointer, None);
    assert!(!pending.pointer_pressed && !pending.pointer_released);
}

/// **A tap is a press and a release in one batch, and both survive.**
///
/// The case a per-contact fold would lose: on a phone a finger is on the
/// glass for a fraction of a frame, so `Began` and `Ended` reach the engine
/// in the same pump. Keeping only each contact's latest state would report a
/// finger that was never down.
#[test]
fn a_tap_inside_one_batch_keeps_both_of_its_phases() {
    use crcbl_core::input::{ContactId, TouchPhase};
    let (mut shell, window) = shell();
    let at = crcbl_shell::PhysicalPoint { x: 8.0, y: 9.0 };
    shell
        .touch(window, ContactId(4), TouchPhase::Began, at)
        .expect("the window is live");
    shell
        .touch(window, ContactId(4), TouchPhase::Ended, at)
        .expect("the window is live");

    let mut pending = Pending::default();
    drain(&mut shell, &mut pending);
    assert_eq!(
        pending
            .touches
            .iter()
            .map(|touch| touch.phase)
            .collect::<Vec<_>>(),
        vec![TouchPhase::Began, TouchPhase::Ended],
    );
}

/// The three reserved keys are the loop's and must not reach the game: one
/// recorded into a tick's input would change what a seeded, scripted run
/// replays.
#[test]
fn the_reserved_keys_are_claimed_and_every_other_key_is_not() {
    let (mut shell, window) = shell();
    for code in [DEBUG_OVERLAY_KEY, PAUSE_KEY, FULLSCREEN_KEY] {
        shell
            .key(window, code, crcbl_shell::ButtonState::Pressed)
            .expect("the window is live");
    }
    let mut pending = Pending::default();
    assert!(
        drain(&mut shell, &mut pending)
            .iter()
            .all(|verdict| *verdict == Handled::Loop),
        "a reserved key was handed to the game"
    );
    assert!(pending.toggle_debug_overlay);
    assert!(pending.toggle_pause);
    assert!(pending.toggle_fullscreen);

    for code in [
        crcbl_core::input::KeyCode::Space,
        crcbl_core::input::KeyCode::KeyW,
        crcbl_core::input::KeyCode::Enter,
    ] {
        shell
            .key(window, code, crcbl_shell::ButtonState::Pressed)
            .expect("the window is live");
    }
    // Only the key events are the claim here: a pump batch can carry other
    // events the loop legitimately owns, and asserting over all of them
    // would be asserting about the shell rather than about `observe`.
    let mut game_keys = Pending::default();
    let mut verdicts = Vec::new();
    shell.pump(&mut |event| {
        if matches!(event, ShellEvent::Key { .. }) {
            verdicts.push(game_keys.observe(&event));
        } else {
            game_keys.observe(&event);
        }
    });
    assert_eq!(verdicts.len(), 3, "the three game keys did not arrive");
    assert!(
        verdicts.iter().all(|verdict| *verdict == Handled::Game),
        "the loop swallowed a game key: {verdicts:?}"
    );
    assert!(!game_keys.toggle_pause, "a game key moved a reserved flag");
}

/// A held key repeats, and a display-mode toggle driven at the keyboard's
/// repeat rate is a window flickering between modes. A release must not
/// toggle either, or every press would fire twice.
#[test]
fn only_a_real_press_of_a_reserved_key_toggles() {
    let (mut shell, window) = shell();

    shell
        .key_repeat(window, FULLSCREEN_KEY)
        .expect("the window is live");
    shell
        .key(window, FULLSCREEN_KEY, crcbl_shell::ButtonState::Released)
        .expect("the window is live");
    let mut pending = Pending::default();
    drain(&mut shell, &mut pending);
    assert!(
        !pending.toggle_fullscreen,
        "a repeat or a release toggled the display mode"
    );

    shell
        .key(window, FULLSCREEN_KEY, crcbl_shell::ButtonState::Pressed)
        .expect("the window is live");
    drain(&mut shell, &mut pending);
    assert!(pending.toggle_fullscreen, "a real press did not toggle");
}

/// **Contacts and pointers survive the round trip through the surface**, so a
/// widget hit-testing pixels and the loop normalising them agree.
///
/// The pair is one convention with two halves, and the failure it guards is
/// silent: a `pixels` that dropped the Y flip would put every on-screen
/// control's hit rect in the mirror image of where it was drawn, and every
/// existing test would still pass.
#[test]
fn contacts_and_pointers_survive_the_round_trip_through_the_surface() {
    use crcbl_core::input::{ContactId, TouchPhase};
    const EXTENT: (u32, u32) = (960, 720);

    // Named corners, so a mirrored conversion fails on the value rather
    // than on a tolerance.
    for (pixels, want) in [
        (glam::Vec2::new(0.0, 0.0), glam::Vec2::new(-1.0, 1.0)),
        (glam::Vec2::new(960.0, 720.0), glam::Vec2::new(1.0, -1.0)),
        (glam::Vec2::new(480.0, 360.0), glam::Vec2::ZERO),
        (glam::Vec2::new(240.0, 540.0), glam::Vec2::new(-0.5, -0.5)),
    ] {
        let at = normalised(pixels, EXTENT);
        assert_eq!(at, want, "{pixels} normalised wrong");
        let touch = TouchUpdate {
            contact: ContactId(1),
            phase: TouchPhase::Moved,
            at,
        }
        .pixels(EXTENT);
        assert_eq!(touch, pixels, "touch {at} did not come back as {pixels}");
        let pointer = PointerUpdate {
            at: Some(at),
            motion: None,
            pressed: false,
            released: false,
        }
        .pixels(EXTENT);
        assert_eq!(
            pointer,
            Some(pixels),
            "pointer {at} did not come back as {pixels}"
        );
    }
    assert_eq!(
        PointerUpdate {
            at: None,
            motion: Some(glam::Vec2::X),
            pressed: false,
            released: false,
        }
        .pixels(EXTENT),
        None,
        "relative motion does not create an absolute position",
    );
}

/// **While the game captures input, the menu and the pause take
/// nothing**: ENTER, Escape, the pad's Start and South and a click on
/// `PLAY` all reach the game as input and none of them presses, pauses or
/// is withheld. The control at the end is the same ENTER with the capture
/// over, which does press `PLAY` — so the first half is not passing on a
/// menu that never had the key.
#[test]
fn a_capturing_game_hears_every_input_and_the_menu_none() {
    use crate::input::{GamepadEvent, PadButton};
    let mut engine = with_a_menu();
    let pads = scripted_pads(&mut engine);
    let play = menu_button(&engine);
    engine.game_mut().captures = true;

    tap(&mut engine, MENU_ACTIVATE_KEY);
    tap(&mut engine, PAUSE_KEY);
    engine.frame().expect("the fake never fails");
    let held = |engine: &Hosted, key| engine.game().keys.contains(&(key, true));
    assert!(
        held(&engine, MENU_ACTIVATE_KEY),
        "ENTER did not reach the game"
    );
    assert!(held(&engine, PAUSE_KEY), "Escape did not reach the game");
    assert!(!engine.is_paused(), "Escape paused under a capture");

    let start = pad_holding(&[PAUSE_BUTTON, PadButton::South]);
    pads.send(start);
    engine.frame().expect("the fake never fails");
    pads.send(pad_holding(&[]));
    engine.frame().expect("the fake never fails");
    assert!(!engine.is_paused(), "Start paused under a capture");
    assert!(
        engine.game().pads.contains(&start),
        "a button was withheld from the game: {:?}",
        engine.game().pads,
    );
    assert!(matches!(engine.game().pads[0], GamepadEvent::State { .. }));

    click(&mut engine, play);
    assert!(
        !engine.game().served,
        "the menu pressed PLAY under a capture"
    );
    assert!(
        engine.game().pointers.iter().any(|update| update.pressed),
        "the click did not reach the game",
    );

    engine.game_mut().captures = false;
    engine.frame().expect("the fake never fails");
    tap(&mut engine, MENU_ACTIVATE_KEY);
    engine.frame().expect("the fake never fails");
    assert!(engine.game().served, "ENTER does not press PLAY at all");
}
