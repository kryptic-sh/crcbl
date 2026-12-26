//! Menu keys, actions and the `ui` input context.

use super::*;

/// **The loop's three actions round-trip, and a game's own do too.**
///
/// `from_id` has to work on a layout the loop did not build, so the ids it
/// owns are fixed and everything else is asked of the game.
#[test]
fn a_menu_action_round_trips_through_its_widget_id() {
    let game_id = |_: &Serve| FIRST_GAME_ID;
    let from_game = |id| (id == FIRST_GAME_ID).then_some(Serve::Launch);

    for action in [
        MenuAction::Resume,
        MenuAction::Fullscreen,
        MenuAction::DebugOverlay,
        MenuAction::Game(Serve::Launch),
    ] {
        let id = action.id(game_id);
        assert_eq!(
            MenuAction::from_id(id, from_game),
            Some(action),
            "id {id} did not come back as the action that produced it",
        );
    }

    // The loop's three ids are distinct from each other and from the game's.
    let ids: Vec<_> = [
        MenuAction::Resume,
        MenuAction::Fullscreen,
        MenuAction::DebugOverlay,
        MenuAction::Game(Serve::Launch),
    ]
    .iter()
    .map(|action| action.id(game_id))
    .collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "two actions share an id: {ids:?}");
}

/// **An id from another menu system is not an action.**
///
/// The property that lets a loop point at a layout it did not build without
/// firing something at random.
#[test]
fn an_unknown_id_names_no_action() {
    let from_game = |_| None::<Serve>;
    assert_eq!(MenuAction::from_id(9_999, from_game), None);
    // …and a reserved id the loop does not own is refused without the game
    // ever being asked, so a game cannot claim one by accident.
    assert_eq!(
        MenuAction::from_id(FIRST_GAME_ID - 1, |_| Some(Serve::Launch)),
        None,
        "a reserved id reached the game's mapping",
    );
}

/// **A game that numbers a button into the reserved range is caught.**
///
/// Silently, this is a button that un-pauses instead of doing what its label
/// says — the symptom is in the wrong place entirely, so it is worth a
/// panic at the point the id is produced.
#[test]
#[should_panic(expected = "claimed the reserved id")]
fn a_game_action_numbered_into_the_reserved_range_panics() {
    let _ = MenuAction::Game(Serve::Launch).id(|_: &Serve| RESUME_ID);
}

/// **A menu key reaches the menu and NOT the game; every other key reaches
/// the game.**
///
/// The half that matters is the second: the menu takes Up, Down and Enter
/// only while it is showing, so a game that binds Up to something keeps it
/// on every frame with no menu on screen. A pump that swallowed them
/// unconditionally would be a control that silently stopped working.
#[test]
fn the_menu_keys_are_taken_only_while_a_menu_is_showing() {
    let (mut shell, window) = shell();
    let mut set = menus();
    let mut held = Vec::new();
    let mut actions = menu_actions();

    for showing in [true, false] {
        shell.key_press(window, MENU_DOWN_KEY).expect("live");
        shell.key_release(window, MENU_DOWN_KEY).expect("live");
        shell
            .key_press(window, crcbl_core::input::KeyCode::KeyW)
            .expect("live");
        shell
            .key_release(window, crcbl_core::input::KeyCode::KeyW)
            .expect("live");

        let selected = |set: &crcbl_ui::menu::MenuSet<Panel>| {
            set.current()
                .and_then(crcbl_ui::menu::Menu::selected_item)
                .map(|item| item.id)
        };
        let before = selected(&set);

        let mut forwarded = Vec::new();
        let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, showing, false, 0.0);
        shell.pump(&mut |event| {
            if let Some(key) = pump.observe(&event) {
                forwarded.push(key);
            }
        });

        let seen: Vec<_> = forwarded.iter().map(|(code, _)| *code).collect();
        assert!(
            seen.contains(&crcbl_core::input::KeyCode::KeyW),
            "a game key must always reach the game (showing={showing})",
        );
        assert_eq!(
            seen.contains(&MENU_DOWN_KEY),
            !showing,
            "the menu key must reach the game only when no menu is up",
        );
        // …and it must have *done* something, or a pump that dropped the key
        // on the floor would pass the check above. Compared against the
        // selection before this pass, because it persists between them.
        assert_eq!(
            selected(&set) != before,
            showing,
            "Down moved the selection only when the menu had the key",
        );
    }
}

/// **A slider answers the arrow keys, and only while its menu is up.**
///
/// The keyboard's half of a slider row: [`crcbl_ui::menu::Menu::activate`]
/// reports nothing for a slider, so before these two keys a player with no
/// pointer could select a volume and had nothing that would change it. The
/// second half of the claim is the same one the test above makes about Down
/// — a game that binds Right keeps it on every frame with no menu on
/// screen.
#[test]
fn the_arrow_keys_move_a_slider_only_while_its_menu_is_showing() {
    const DIAL: crcbl_ui::WidgetId = 3;
    let (mut shell, window) = shell();
    let mut set = crcbl_ui::menu::MenuSet::new(
        Panel::None,
        vec![(
            Panel::Shown,
            crcbl_ui::menu::Menu::new(
                "PAUSED",
                vec![
                    crcbl_ui::menu::MenuItem::new(1, "RESUME", "ESC"),
                    crcbl_ui::menu::MenuItem::new(2, "QUIT", "Q"),
                    crcbl_ui::menu::MenuItem::slider(DIAL, "VOLUME", "50%", 0.5),
                ],
            ),
        )],
    );
    set.show(Panel::Shown);
    let mut held = Vec::new();
    let mut actions = menu_actions();

    // The slider is the third row, so it takes two Downs to highlight —
    // and those go through the same pump, which is the point: this drives
    // the keyboard exactly as a player would.
    for showing in [true, false] {
        for key in [MENU_DOWN_KEY, MENU_DOWN_KEY, MENU_RIGHT_KEY] {
            shell.key_press(window, key).expect("live");
            shell.key_release(window, key).expect("live");
        }

        let before = set
            .get_mut(Panel::Shown)
            .and_then(|menu| menu.slider(DIAL))
            .expect("the row is a slider");

        let mut forwarded = Vec::new();
        let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, showing, false, 0.0);
        shell.pump(&mut |event| {
            if let Some(key) = pump.observe(&event) {
                forwarded.push(key);
            }
        });

        let seen: Vec<_> = forwarded.iter().map(|(code, _)| *code).collect();
        assert_eq!(
            seen.contains(&MENU_RIGHT_KEY),
            !showing,
            "Right must reach the game only when no menu is up",
        );
        let after = set
            .get_mut(Panel::Shown)
            .and_then(|menu| menu.slider(DIAL))
            .expect("the row is a slider");
        assert_eq!(
            after > before,
            showing,
            "Right moved the handle only when the menu had the key \
             ({before} -> {after})",
        );
    }

    // **And the narrower half: a panel showing does not take the arrows
    // from a game whose highlighted row is a button.** `apps/asteroids`
    // turns with these two keys and its start panel is a list of buttons,
    // so claiming them per-panel rather than per-row swallowed its turn key
    // — `losing_focus_releases_the_keys_the_game_still_thinks_are_down`
    // there is what caught it.
    assert!(
        set.get_mut(Panel::Shown)
            .expect("the panel is in the set")
            .select_id(1),
        "RESUME is a row of this panel",
    );
    shell.key_press(window, MENU_RIGHT_KEY).expect("live");
    shell.key_release(window, MENU_RIGHT_KEY).expect("live");
    let mut forwarded = Vec::new();
    let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, true, false, 0.0);
    shell.pump(&mut |event| {
        if let Some(key) = pump.observe(&event) {
            forwarded.push(key);
        }
    });
    assert!(
        forwarded.iter().any(|(code, _)| *code == MENU_RIGHT_KEY),
        "a button row kept the arrow key from the game",
    );
}

/// **A cycler answers the arrow keys the way a slider does, and only while
/// its menu is up.** The commit key steps a cycler forward, so this pair is
/// the only way back through its list; and a game bound to Right keeps it
/// on every frame with no menu on screen, as the test above says of a
/// slider.
#[test]
fn the_arrow_keys_step_a_cycler_only_while_its_menu_is_showing() {
    const MODE: crcbl_ui::WidgetId = 4;
    let (mut shell, window) = shell();
    let mut set = crcbl_ui::menu::MenuSet::new(
        Panel::None,
        vec![(
            Panel::Shown,
            crcbl_ui::menu::Menu::new(
                "OPTIONS",
                vec![
                    crcbl_ui::menu::MenuItem::new(1, "BACK", "ESC"),
                    crcbl_ui::menu::MenuItem::cycler(MODE, "DISPLAY", "windowed", 3, 0),
                ],
            ),
        )],
    );
    set.show(Panel::Shown);
    let mut held = Vec::new();
    let mut actions = menu_actions();

    for showing in [true, false] {
        let before = set
            .get_mut(Panel::Shown)
            .and_then(|menu| menu.cycler(MODE))
            .expect("the row is a cycler");
        // One Down to highlight the cycler, then a step forward.
        for key in [MENU_DOWN_KEY, MENU_RIGHT_KEY] {
            shell.key_press(window, key).expect("live");
            shell.key_release(window, key).expect("live");
        }

        let mut forwarded = Vec::new();
        let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, showing, false, 0.0);
        shell.pump(&mut |event| {
            if let Some(key) = pump.observe(&event) {
                forwarded.push(key);
            }
        });

        assert_eq!(
            forwarded.iter().any(|(code, _)| *code == MENU_RIGHT_KEY),
            !showing,
            "Right must reach the game only when no menu is up",
        );
        let after = set
            .get_mut(Panel::Shown)
            .and_then(|menu| menu.cycler(MODE))
            .expect("the row is a cycler");
        assert_eq!(
            after == before + 1,
            showing,
            "Right stepped the cycler only when the menu had the key \
             ({before} -> {after})",
        );
    }
}

/// **Every press in a batch is a step of its own, and only one.** A
/// browser frame can carry two presses of Down, and the map's edges are one
/// frame's: read once after the batch the second would be lost, and read
/// after every key without clearing them, the key after it would step
/// again.
#[test]
fn two_taps_in_one_batch_move_the_selection_twice() {
    let (mut shell, window) = shell();
    let mut set = crcbl_ui::menu::MenuSet::new(
        Panel::None,
        vec![(Panel::Shown, crate::engine::pause_menu())],
    );
    set.show(Panel::Shown);
    let mut held = Vec::new();
    let mut actions = menu_actions();
    shell.key_press(window, MENU_DOWN_KEY).expect("live");
    shell.key_release(window, MENU_DOWN_KEY).expect("live");
    shell.key_press(window, MENU_DOWN_KEY).expect("live");
    // A key the panel does not bind, with Down still held: it must not read
    // the second press's edge a second time.
    shell
        .key_press(window, crcbl_core::input::KeyCode::KeyW)
        .expect("live");
    let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, true, false, 0.0);
    shell.pump(&mut |event| {
        pump.observe(&event);
    });
    assert_eq!(
        set.current().map(crcbl_ui::menu::Menu::selected),
        Some(2),
        "two taps in one batch did not move two rows"
    );
}

/// **The commit key fires on release, not on press.**
///
/// So the pressed frame of the skin is on screen for as long as the key is
/// held. A pump that activated on press would light the button and act in
/// the same frame, which reads as a missed press.
#[test]
fn the_commit_key_activates_on_release() {
    let (mut shell, window) = shell();
    let mut set = menus();
    let mut held = Vec::new();
    let mut actions = menu_actions();

    shell.key_press(window, MENU_ACTIVATE_KEY).expect("live");
    let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, true, false, 0.0);
    shell.pump(&mut |event| {
        pump.observe(&event);
    });
    assert_eq!(pump.activated, None, "pressing must not commit");

    shell.key_release(window, MENU_ACTIVATE_KEY).expect("live");
    let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, true, false, 0.0);
    shell.pump(&mut |event| {
        pump.observe(&event);
    });
    assert_eq!(
        pump.activated,
        Some(1),
        "releasing must commit the selected item",
    );
}

/// **A key released while a menu ate it still comes off the held list.**
///
/// The bookkeeping runs for menu keys too, or a key held as a menu opened
/// would stay "held" forever and the game would read it as stuck down.
#[test]
fn a_key_is_tracked_as_held_between_its_press_and_its_release() {
    let (mut shell, window) = shell();
    let mut set = menus();
    let mut held = Vec::new();
    let mut actions = menu_actions();

    shell
        .key_press(window, crcbl_core::input::KeyCode::KeyW)
        .expect("live");
    let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, false, false, 0.0);
    shell.pump(&mut |event| {
        pump.observe(&event);
    });
    assert_eq!(held, vec![crcbl_core::input::KeyCode::KeyW]);

    shell
        .key_release(window, crcbl_core::input::KeyCode::KeyW)
        .expect("live");
    let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, false, false, 0.0);
    shell.pump(&mut |event| {
        pump.observe(&event);
    });
    assert!(held.is_empty(), "the release did not clear it: {held:?}");
}

/// **A menu key pressed before the menu opened is released to the game,
/// not only from the held list.**
///
/// Clearing the list alone is not the fix it looks like: the list is only
/// read on focus loss, so a game told about the press and never about the
/// release goes on steering. Holding Down through a level-up and picking an
/// upgrade left the horde's wizard walking south with nothing pressed —
/// the menu's early return dropped the release on the floor.
#[test]
fn a_menu_key_held_when_the_menu_opens_is_released_to_the_game() {
    let (mut shell, window) = shell();
    let mut set = menus();
    let mut held = Vec::new();
    let mut actions = menu_actions();

    // Pressed while no menu is up: forwarded, and tracked as held.
    shell.key_press(window, MENU_UP_KEY).expect("live");
    let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, false, false, 0.0);
    let mut forwarded = Vec::new();
    shell.pump(&mut |event| {
        if let Some(key) = pump.observe(&event) {
            forwarded.push(key);
        }
    });
    assert_eq!(forwarded, vec![(MENU_UP_KEY, true)]);
    assert_eq!(held, vec![MENU_UP_KEY]);

    // Released while the menu is up: the menu is claiming that key, and the
    // release reaches the game anyway.
    shell.key_release(window, MENU_UP_KEY).expect("live");
    let mut pump = MenuPump::new(&mut set, &mut held, &mut actions, true, false, 0.0);
    let mut forwarded = Vec::new();
    shell.pump(&mut |event| {
        if let Some(key) = pump.observe(&event) {
            forwarded.push(key);
        }
    });
    assert_eq!(
        forwarded,
        vec![(MENU_UP_KEY, false)],
        "the game was never told the key came up",
    );
    assert!(
        !held.contains(&MENU_UP_KEY),
        "the menu key is still held: {held:?}",
    );
}

/// **A press made before a panel opened does not fire that panel's
/// buttons.**
///
/// The pointer is held down over the field, a menu opens under it, and the
/// release lands on a button the player never pressed. With a mouse it takes
/// a deliberate press-and-hold; on a phone it is the ordinary case, because
/// the thumb holding an on-screen stick *is* the emulated pointer and every
/// menu opened with the other hand opens under a held press. Found exactly
/// that way — `web/tools/browser-e2e.mjs` watched horde ask for fullscreen
/// when a thumb lifted off a pause menu it had never touched.
///
/// The second half is the control: a press made *while* the panel is up
/// still fires it, so this is not a menu that stopped answering the pointer.
#[test]
fn a_press_made_before_a_panel_opened_does_not_fire_its_buttons() {
    let mut engine = hosted(None);
    // Frames first: the fixture's swapchain settles at its final extent a
    // frame or two in, and a menu laid out before that is laid out for a
    // surface that is about to change size.
    for _ in 0..3 {
        engine.frame().expect("the fake never fails");
    }
    let pause = |engine: &mut Loop<crcbl_shell::HeadlessShell, FakeGame>| {
        let window = engine.window();
        for state in [
            crcbl_shell::ButtonState::Pressed,
            crcbl_shell::ButtonState::Released,
        ] {
            engine
                .shell_mut()
                .key(window, PAUSE_KEY, state)
                .expect("the window is live");
        }
        engine.frame().expect("the fake never fails");
    };
    let button = |engine: &mut Loop<crcbl_shell::HeadlessShell, FakeGame>, at, state| {
        let window = engine.window();
        engine
            .shell_mut()
            .button(
                window,
                crcbl_core::input::PointerButton::Left,
                state,
                Some(at),
            )
            .expect("the window is live");
        engine.frame().expect("the fake never fails");
    };

    // Where RESUME will be, read off the panel itself and then put away
    // again: the press below has to land on a button that is not there yet.
    pause(&mut engine);
    let layout = engine.menu_layout().expect("the pause menu");
    let item = layout.items()[0];
    let centre = (item.min + item.max) * 0.5;
    let over = crcbl_shell::PhysicalPoint {
        x: f64::from(centre.x),
        y: f64::from(centre.y),
    };
    pause(&mut engine);
    assert!(!engine.is_paused(), "the fixture would not un-pause");

    // Press on the field, open the panel under the held press, hold it
    // there for a few frames, lift. **The held frames are the bug**: the
    // press itself lands before the panel exists, and it is the frames
    // after it — pointer still down, button now underneath — that latch it.
    button(&mut engine, over, crcbl_shell::ButtonState::Pressed);
    pause(&mut engine);
    assert!(engine.is_paused(), "the panel never opened");
    for _ in 0..2 {
        engine.frame().expect("the fake never fails");
    }
    button(&mut engine, over, crcbl_shell::ButtonState::Released);
    assert!(
        engine.is_paused(),
        "a press that predates the panel fired the button under it",
    );

    // The control: pressed *on* the panel, the same button still fires.
    button(&mut engine, over, crcbl_shell::ButtonState::Pressed);
    button(&mut engine, over, crcbl_shell::ButtonState::Released);
    assert!(
        !engine.is_paused(),
        "a press made on the panel stopped working",
    );
}

/// **A menu button of the game's reaches the game as its own action.**
///
/// And the key that fired it does *not*: the menu's three keys are consumed
/// while a menu is showing, so a game that also bound Enter would not see a
/// press it never meant to receive.
#[test]
fn a_game_menu_button_reaches_the_game_as_a_key() {
    let mut engine = hosted(None);
    let window = engine.window();
    // The first frame is what puts the start menu on screen; the pump reads
    // the menu that was showing when the key was pressed.
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.menu_kind(), FakeMenu::Start);

    engine
        .shell_mut()
        .key_press(window, MENU_ACTIVATE_KEY)
        .expect("the window is live");
    engine
        .shell_mut()
        .key_release(window, MENU_ACTIVATE_KEY)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");

    assert!(engine.game().served, "the PLAY button did not serve");
    assert!(
        engine.game().keys.contains(&(SERVE_KEY, true))
            && engine.game().keys.contains(&(SERVE_KEY, false)),
        "the button did not arrive as a press *and* a release: {:?}",
        engine.game().keys,
    );
    assert!(
        !engine
            .game()
            .keys
            .iter()
            .any(|(key, _)| *key == MENU_ACTIVATE_KEY),
        "the menu's commit key was forwarded to the game as well",
    );
}

/// **The loop answers its own widget ids without asking the game.**
///
/// `FakeGame::menu_action` asserts on a reserved id, so a `from_id` that
/// forwarded everything would panic here rather than quietly re-pointing
/// the resume button.
#[test]
fn a_reserved_menu_button_is_the_loops_and_resumes_without_the_game() {
    let mut engine = hosted(None);
    let window = engine.window();
    engine
        .shell_mut()
        .key_press(window, PAUSE_KEY)
        .expect("the window is live");
    engine
        .shell_mut()
        .key_release(window, PAUSE_KEY)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    assert!(engine.is_paused(), "the fixture never paused");
    let keys_before = engine.game().keys.len();

    engine
        .shell_mut()
        .key_press(window, MENU_ACTIVATE_KEY)
        .expect("the window is live");
    engine
        .shell_mut()
        .key_release(window, MENU_ACTIVATE_KEY)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");

    assert!(!engine.is_paused(), "RESUME did not un-pause the loop");
    assert_eq!(
        engine.game().keys.len(),
        keys_before,
        "the loop's own button reached the game: {:?}",
        engine.game().keys,
    );
}

/// **The loop's menu map has the `ui` context pushed exactly while a menu
/// has input**: from the first pump after a panel is drawn to the first
/// pump after it is gone, for a panel the game shows and for the pause
/// panel the loop shows.
#[test]
fn the_ui_context_is_pushed_while_a_menu_has_input_and_popped_after() {
    let context = crate::input::ui::CONTEXT;
    let mut engine = with_a_menu();
    assert!(
        engine.menu_actions.is_context_active(context),
        "the start menu is up and the context is not pushed"
    );

    tap_and_frame(&mut engine, MENU_ACTIVATE_KEY);
    assert_eq!(engine.menu_kind(), FakeMenu::None, "PLAY did not close it");
    engine.frame().expect("the fake never fails");
    assert!(
        !engine.menu_actions.is_context_active(context),
        "the context outlived the menu"
    );

    pause_key(&mut engine);
    assert_eq!(engine.menu_kind(), FakeMenu::Paused);
    engine.frame().expect("the fake never fails");
    assert!(
        engine.menu_actions.is_context_active(context),
        "the pause panel has no context"
    );
    pause_key(&mut engine);
    engine.frame().expect("the fake never fails");
    assert!(!engine.menu_actions.is_context_active(context));
}

/// **A key held into a menu is withheld from it, and still comes up for
/// the game.**
///
/// Down is held while playing, the pause panel opens over it, and the key
/// goes on repeating for longer than the repeat delay: the selection must
/// not move, from the platform's repeats or the map's. Its release is the
/// game's, which heard the press. A fresh Down afterwards is the menu's.
#[test]
fn a_key_held_into_a_menu_is_withheld_from_it() {
    let mut engine = playing();
    let window = engine.window();
    engine
        .shell_mut()
        .key_press(window, MENU_DOWN_KEY)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    assert_eq!(engine.game().keys.last(), Some(&(MENU_DOWN_KEY, true)));

    pause_key(&mut engine);
    assert_eq!(engine.menu_kind(), FakeMenu::Paused);
    // Twice the repeat delay at the fixture's frame rate, and never fewer
    // than a second's worth of frames.
    let frames = (2.0 * crate::input::REPEAT_DELAY / engine.frame_clock.render_dt_secs()) as u32;
    // Read every frame: the panel's rows wrap, so a selection that walked
    // a whole number of laps would read as unmoved at the end.
    for frame in 0..frames.max(60) {
        engine
            .shell_mut()
            .key_repeat(window, MENU_DOWN_KEY)
            .expect("the window is live");
        engine.frame().expect("the fake never fails");
        assert_eq!(
            selected_row(&engine),
            0,
            "a key held since before the panel walked its selection by frame {frame}"
        );
    }

    let before = engine.game().keys.len();
    engine
        .shell_mut()
        .key_release(window, MENU_DOWN_KEY)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.game().keys[before..],
        [(MENU_DOWN_KEY, false)],
        "the game was never told the held key came up"
    );

    tap_and_frame(&mut engine, MENU_DOWN_KEY);
    assert_eq!(
        selected_row(&engine),
        1,
        "a fresh press did not reach the menu"
    );
    assert_eq!(
        engine.game().keys.len(),
        before + 1,
        "the fresh press reached the game as well"
    );
}

/// **An Enter held into a menu does not commit a row when it comes up, and
/// the Escape that closes the panel reaches nothing but the loop.**
///
/// Before the context, the release of an Enter pressed in play was the
/// commit key's release over RESUME, and un-paused a game the player had
/// only just paused.
#[test]
fn a_held_commit_key_does_not_commit_and_the_closing_escape_reaches_no_game() {
    let mut engine = playing();
    let window = engine.window();
    engine
        .shell_mut()
        .key_press(window, MENU_ACTIVATE_KEY)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    pause_key(&mut engine);
    engine.frame().expect("the fake never fails");
    engine
        .shell_mut()
        .key_release(window, MENU_ACTIVATE_KEY)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    assert!(
        engine.is_paused(),
        "the release of an Enter held into the panel fired RESUME"
    );
    assert_eq!(
        engine.game().keys.last(),
        Some(&(MENU_ACTIVATE_KEY, false)),
        "the game heard the press and not the release"
    );

    pause_key(&mut engine);
    engine.frame().expect("the fake never fails");
    assert!(!engine.is_paused(), "Escape did not close the panel");
    assert!(
        !engine
            .menu_actions
            .is_context_active(crate::input::ui::CONTEXT),
        "the panel is gone and its context is not"
    );
    assert!(
        !engine.game().keys.iter().any(|(key, _)| *key == PAUSE_KEY),
        "Escape reached the game: {:?}",
        engine.game().keys
    );
}
