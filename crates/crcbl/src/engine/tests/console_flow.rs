//! The debug console through the loop.

use super::*;

/// Presses `key` and leaves it down.
fn hold(engine: &mut Hosted, key: crcbl_core::input::KeyCode) {
    let window = engine.window;
    engine
        .shell_mut()
        .key_press(window, key)
        .expect("the window is live");
}

/// Lets go of `key`.
fn release(engine: &mut Hosted, key: crcbl_core::input::KeyCode) {
    let window = engine.window;
    engine
        .shell_mut()
        .key_release(window, key)
        .expect("the window is live");
}

/// **A phone can open the console, type a command and run it, with no key
/// pressed anywhere.**
///
/// The whole of debug-console slice 10's touch half
/// (`docs/tooling.md`), end to end: a finger lands, the engine's own
/// button appears and opens the panel, the on-screen keyboard appears with
/// it, and taps on it spell a line that **Send** then runs. Every step is a
/// contact or a pointer press — nothing here presses a key, which is the
/// point.
#[test]
fn a_finger_opens_the_console_types_a_line_and_sends_it() {
    let logs = crcbl_core::log::capture();
    let mut engine = hosted(None);
    serve(&mut engine);
    let extent = engine.gpu().extent();

    // The finger that opens it is also the one that puts the button on
    // screen: `ConsoleButton::touch` latches on every contact, its own
    // included, so the very first tap counts.
    glass(&mut engine, ConsoleButton::centre(extent));
    assert!(
        engine.console().is_open(),
        "a tap on the engine's console button did not open the panel",
    );
    assert!(
        engine.console().panel().keyboard_shown(),
        "the console opened for a finger with no keyboard to type at",
    );

    for character in ['e', 'c', 'h', 'o'] {
        let at = key_at(&engine, crcbl_ui::console::KeyCap::Type(character));
        glass(&mut engine, at);
    }
    // **One more frame for the last tap.** A tap is read off the tree the
    // frame's build produced, so the character it makes is an `Edit` the
    // *next* build applies — the same one frame a typed key waits, and the
    // reason `ConsolePanel` queues its edits rather than dropping them.
    step(&mut engine);
    assert_eq!(
        engine.console().panel().line(),
        "echo",
        "the keys a finger pressed did not spell the line",
    );

    // The space bar and a second word, because a value with a space in it is
    // what decision 7's `debug_view ambient occlusion` rests on and a
    // keyboard that could not type one would break it.
    for character in [' ', 'h', 'i'] {
        let at = key_at(&engine, crcbl_ui::console::KeyCap::Type(character));
        glass(&mut engine, at);
    }
    step(&mut engine);
    assert_eq!(engine.console().panel().line(), "echo hi");

    // **Sent from the keyboard's own return key**, not from **Send**: a
    // thumb is already down there, and this is the path a phone takes.
    let enter = key_at(&engine, crcbl_ui::console::KeyCap::Enter);
    glass(&mut engine, enter);
    let printed = console_lines(&logs);
    assert!(
        printed.iter().any(|line| line == "hi"),
        "the line a finger sent never ran: {printed:?}",
    );
    assert!(
        engine.console().panel().line().is_empty(),
        "and the field kept the line it sent",
    );
}

/// **Nothing the console draws for a finger takes a press from a run that
/// has never seen one.**
///
/// The guard on the whole feature, and the one that is easiest to write so
/// it can never fail. Both of the console's on-screen controls appear only
/// once a contact has arrived, so on a desktop — and in every golden frame,
/// which touches no glass — a click where they would be is the game's, and
/// the console stays shut.
#[test]
fn an_untouched_run_keeps_every_click_the_console_would_have_taken() {
    let mut engine = hosted(None);
    serve(&mut engine);
    let extent = engine.gpu().extent();

    // The console button's corner.
    click(&mut engine, ConsoleButton::centre(extent));
    assert!(
        !engine.console().is_open(),
        "a mouse click opened a button that is not on screen",
    );
    assert_eq!(presses(&engine), 1, "and the game never got the click");

    // And the strip the keyboard would occupy, with the console open: the
    // keyboard is not shown on a run with no contact, so this is the game's
    // too.
    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(engine.console().is_open());
    assert!(
        !engine.console().panel().keyboard_shown(),
        "a run nobody touched drew an on-screen keyboard",
    );
    let low = glam::Vec2::new(extent.0 as f32 * 0.5, extent.1 as f32 * 0.95);
    click(&mut engine, low);
    assert_eq!(
        presses(&engine),
        2,
        "the console claimed a press where a hidden keyboard would be",
    );
    assert!(engine.console().panel().line().is_empty());
}

/// **A tap on the on-screen keyboard is the console's and never the
/// game's**, and the same place is the game's once the console is shut.
///
/// The pair is the check. Without the second half this passes for a console
/// that swallowed every press for the rest of the run, which is the same
/// defect the other way round: a demo a finger can no longer play.
#[test]
fn a_key_tapped_on_the_keyboard_is_never_also_a_press_in_the_game() {
    let mut engine = hosted(None);
    serve(&mut engine);
    let extent = engine.gpu().extent();
    glass(&mut engine, ConsoleButton::centre(extent));
    assert!(engine.console().is_open());

    let at = key_at(&engine, crcbl_ui::console::KeyCap::Type('q'));
    let before = presses(&engine);
    glass(&mut engine, at);
    assert_eq!(
        presses(&engine),
        before,
        "a tap on the keyboard reached the game as a press: {:?}",
        engine.game.pointers,
    );
    // One more frame for the tap, for `a_finger_opens_the_console…`'s
    // reason: a tap is read off the build, so the edit it makes is the
    // next build's.
    step(&mut engine);
    assert_eq!(engine.console().panel().line(), "q");

    // Shut it, and the same point is the game's again.
    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(!engine.console().is_open());
    glass(&mut engine, at);
    assert_eq!(
        presses(&engine),
        before + 1,
        "a closed console kept claiming the strip its keyboard was in",
    );
}

/// **The console key opens the panel, and the game never sees the key.**
///
/// Both halves, because either alone is a different bug: a key that toggled
/// nothing is a console that cannot be opened, and a key the game also gets
/// is a game that jumps every time the console does.
#[test]
fn the_console_key_opens_the_panel_and_the_game_never_sees_it() {
    let mut engine = with_console_open();
    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(!engine.console().is_open(), "and the same key closes it");
    assert!(
        !engine.game.keys.iter().any(|(key, _)| *key == CONSOLE_KEY),
        "the game was told about the console's own key: {:?}",
        engine.game.keys,
    );
}

/// **A `Ctrl`-held console key is not the console's**, so the page keeps its
/// devtools shortcut and the game keeps the key.
#[test]
fn a_devtools_modifier_leaves_the_console_key_alone() {
    let mut engine = hosted(None);
    engine
        .shell_mut()
        .set_modifiers(crcbl_core::input::Modifiers::CTRL);
    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(
        !engine.console().is_open(),
        "Ctrl-backquote opened the console instead of leaving it to the page"
    );
    assert!(
        engine.game.keys.contains(&(CONSOLE_KEY, true)),
        "an unclaimed key is the game's: {:?}",
        engine.game.keys,
    );
}

/// **A key held when the console opens is released to the game.**
///
/// The repair [`MenuPump::observe`] documents for a menu, owed here for the
/// same reason: a game told a key is down and never told it came up walks
/// south for the rest of the run.
#[test]
fn a_key_held_when_the_console_opens_is_released_to_the_game() {
    let mut engine = hosted(None);
    let window = engine.window;
    engine
        .shell_mut()
        .key_press(window, SERVE_KEY)
        .expect("the window is live");
    step(&mut engine);
    assert_eq!(
        engine.held_keys(),
        [SERVE_KEY],
        "the game is holding the key the console is about to take"
    );

    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(engine.console().is_open());
    assert_eq!(
        engine.game.keys.last().copied(),
        Some((SERVE_KEY, false)),
        "the console opened over a held key and the game was not told it came up: {:?}",
        engine.game.keys,
    );
    assert!(
        engine.held_keys().is_empty(),
        "and the loop is not still holding it either"
    );
}

/// **The open console claims the keyboard**, letters included: a game that
/// saw what is being typed would be played by the console.
#[test]
fn the_open_console_claims_every_key_the_game_would_have_had() {
    let mut engine = with_console_open();
    let before = engine.game.keys.len();
    tap(&mut engine, crcbl_core::input::KeyCode::KeyW);
    typed(&mut engine, "w");
    step(&mut engine);
    assert_eq!(
        engine.game.keys.len(),
        before,
        "a key reached the game through an open console: {:?}",
        engine.game.keys,
    );
    assert_eq!(
        engine.console().panel().line(),
        "w",
        "and the character reached the field"
    );
}

/// **A key let go of while the console is up is heard to come up.**
///
/// The check the removed fold leaves behind. The loop used to call
/// `menu::release_menu_keys` when the console opened, because the console
/// swallowed every key before the loop's own map saw it and a key held into
/// the panel was never heard to be released — so the map went on reporting
/// it held, and [`crate::input::Repeat::UI`]'s schedule would have walked
/// the panel underneath with nothing pressed once the console shut. The
/// console is in the context stack now and `MenuPump` feeds the map every
/// key whether or not the panel is up, so the map hears the release itself.
///
/// Asserted on the map's own axis rather than on a repeat: a repeat needs
/// [`REPEAT_DELAY`](crate::input::REPEAT_DELAY) of wall time to elapse
/// between frames, and a headless loop runs a frame in microseconds. What
/// the axis says is the thing the repeat would be reading.
#[test]
fn a_key_let_go_of_under_the_console_is_heard_to_come_up() {
    let mut engine = hosted(None);
    serve(&mut engine);
    tap(&mut engine, PAUSE_KEY);
    step(&mut engine);

    hold(&mut engine, MENU_DOWN_KEY);
    step(&mut engine);
    assert_eq!(
        engine.menus.current().map(|menu| menu.selected()),
        Some(1),
        "the held key did not move the panel, so nothing below is about it",
    );
    assert_eq!(
        engine.menu_actions.cardinal(crate::input::ui::MOVE),
        Some(crate::input::Cardinal::Down),
        "the map is not holding the key the console is about to cover",
    );

    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    release(&mut engine, MENU_DOWN_KEY);
    step(&mut engine);
    assert_eq!(
        engine.menu_actions.cardinal(crate::input::ui::MOVE),
        None,
        "the map never heard the key come up under the open console, so it \
         would walk the panel on the repeat schedule once the panel shut",
    );

    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    step(&mut engine);
    assert_eq!(
        engine.menus.current().map(|menu| menu.selected()),
        Some(1),
        "the panel walked on with nothing pressed",
    );
}

/// **The two reserved contexts follow the console on and off the stack.**
///
/// Rung 7d2's wiring, read off the loop's own map: `ui` goes on while the
/// panel has input and `text` over it while its field is taking typing, and
/// both come off again. Asserted on
/// [`ActionMap::is_context_active`](crate::input::ActionMap::is_context_active)
/// rather than on a key's effect because this is the mechanism the effects
/// below are downstream of — and a stack that leaked a push would refuse the
/// next pop rather than fail quietly.
#[test]
fn the_reserved_contexts_follow_the_console_open_and_shut() {
    use crate::input::{text, ui};

    let mut engine = hosted(None);
    // Past the fixture's own start panel, which has input of its own and
    // would hold the `ui` context up through all of this.
    serve(&mut engine);
    assert!(
        engine.menus.current().is_none(),
        "the fixture is still showing a menu, so nothing below is the console's"
    );
    assert!(
        !engine.menu_actions.is_context_active(ui::CONTEXT),
        "a run with no panel up has the ui context off the stack"
    );
    assert!(!engine.menu_actions.is_context_active(text::CONTEXT));

    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(engine.console().is_open());
    step(&mut engine);
    assert!(
        engine.menu_actions.is_context_active(ui::CONTEXT),
        "the open console did not put the ui context on the stack"
    );
    assert!(
        engine.menu_actions.is_context_active(text::CONTEXT),
        "the open console's field did not take the text context"
    );

    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(!engine.console().is_open());
    assert!(
        !engine.menu_actions.is_context_active(text::CONTEXT),
        "the text context outlived the panel that pushed it"
    );
    // `ui` comes off at the *start* of the next frame, where `MenuPump`
    // decides whether the loop's UI has input at all: the frame that shut
    // the panel had it up when it began.
    step(&mut engine);
    assert!(
        !engine.menu_actions.is_context_active(ui::CONTEXT),
        "the ui context outlived the panel that pushed it"
    );
}

/// **A line typed at the console walks neither the panel under it nor the
/// game**, and the two halves are two different mechanisms.
///
/// * The reserved `text` context owns the keys that edit, so
///   [`MENU_LEFT_KEY`] and [`MENU_RIGHT_KEY`] — which the loop's own map
///   binds as [`ui::MOVE`](crate::input::ui::MOVE) and a menu takes over a
///   value row — produce no direction at all while the field has them.
/// * [`MenuPump`] does not navigate at all while the panel is up, which is
///   what protects the panel from [`MENU_UP_KEY`] and [`MENU_DOWN_KEY`]:
///   the console's history arrows are deliberately **not** in the `text`
///   context, so those two still reach `ui_move` and must move nothing.
/// * And the game sees none of it, which is the pump's blanket claim —
///   Space is this fixture's serve key and a console that let it through
///   would serve the ball while somebody typed a command.
///
/// Each half has its control: the same keys with the console shut steer the
/// panel and reach the game. Without them every assertion here would hold
/// for a panel that had stopped listening to the keyboard altogether.
#[test]
fn typing_at_the_console_walks_neither_the_panel_under_it_nor_the_game() {
    use crcbl_core::input::KeyCode;

    let mut engine = hosted(None);
    serve(&mut engine);
    tap(&mut engine, PAUSE_KEY);
    step(&mut engine);
    let rows = engine
        .menus
        .current()
        .expect("Escape put the loop's own panel up")
        .items()
        .len();
    assert!(rows > 1, "a one-row panel cannot show a move");
    assert_eq!(engine.menus.current().map(|menu| menu.selected()), Some(0));

    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    step(&mut engine);
    engine.game.keys.clear();
    engine.game.served = false;

    // **The sideways pair, read off the map while they are held.** A tap
    // would prove nothing: the map's edges are cleared per key inside the
    // pump, so by the time a check can look they are gone either way. Held
    // is a state, and the state says who owns the key — `text_type` while
    // the field has it, and `ui_move`'s axis reading nothing.
    for key in [MENU_LEFT_KEY, MENU_RIGHT_KEY] {
        hold(&mut engine, key);
        step(&mut engine);
        assert!(
            engine.menu_actions.button_held(crate::input::text::TYPE),
            "{key} is not the text context's while the console's field has it",
        );
        assert_eq!(
            engine.menu_actions.cardinal(crate::input::ui::MOVE),
            None,
            "{key} steered the ui while the console's field had it",
        );
        release(&mut engine, key);
        step(&mut engine);
    }
    // The history pair: still `ui_move`, because a single-line field has no
    // use for up and down and the `text` context leaves them alone. They
    // move nothing all the same, because the pump does not navigate under
    // an open panel — and the first assertion is what stops the second
    // being a claim about the `text` context instead.
    for key in [MENU_DOWN_KEY, MENU_UP_KEY] {
        hold(&mut engine, key);
        step(&mut engine);
        assert!(
            engine
                .menu_actions
                .cardinal(crate::input::ui::MOVE)
                .is_some(),
            "{key} is not ui_move at all, so the panel below proves nothing",
        );
        // Checked per key rather than at the end, because down and then up
        // is a round trip: a panel that took both would be back on row
        // zero and a check that only looked afterwards would pass.
        assert_eq!(
            engine.menus.current().map(|menu| menu.selected()),
            Some(0),
            "{key} walked the panel under the console",
        );
        release(&mut engine, key);
        step(&mut engine);
    }
    // And the letters, which only the game could have had.
    for (key, character) in [
        (KeyCode::KeyW, "w"),
        (KeyCode::KeyA, "a"),
        (KeyCode::Space, " "),
    ] {
        typed(&mut engine, character);
        tap(&mut engine, key);
        step(&mut engine);
    }
    step(&mut engine);
    assert_eq!(
        engine.console().panel().line(),
        "wa ",
        "the typing did not reach the field"
    );
    assert_eq!(
        engine.menus.current().map(|menu| menu.selected()),
        Some(0),
        "typing at the console walked the panel underneath it"
    );
    assert!(
        engine.game.keys.is_empty(),
        "a key typed at the console reached the game: {:?}",
        engine.game.keys,
    );
    assert!(
        !engine.game.served,
        "Space served the ball from the console"
    );

    // **The controls**, with the console shut: the panel steers and the
    // game hears its own key again.
    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    step(&mut engine);
    tap(&mut engine, MENU_DOWN_KEY);
    step(&mut engine);
    assert_eq!(
        engine.menus.current().map(|menu| menu.selected()),
        Some(1),
        "the down key is not ui_move once the console is shut, so the check \
         above proves nothing",
    );
    engine.game.keys.clear();
    tap(&mut engine, KeyCode::KeyW);
    step(&mut engine);
    assert!(
        engine.game.keys.contains(&(KeyCode::KeyW, true)),
        "a letter does not reach the game once the console is shut either, so \
         the claim above proves nothing: {:?}",
        engine.game.keys,
    );
}

/// **Committed text reaches the game, in order — and not while the console
/// is open**, whose field is what is being typed into.
///
/// The console half is the control: a loop that handed every commit to the
/// game would pass the first assertion and type each character twice. The
/// console key's own backtick is asserted absent as well, on the way in.
#[test]
fn committed_text_reaches_the_game_unless_the_console_has_it() {
    let mut engine = hosted(None);
    typed(&mut engine, "12");
    typed(&mut engine, "7.0.0.1:");
    step(&mut engine);
    assert_eq!(engine.game().texts, vec!["12", "7.0.0.1:"]);

    let window = engine.window;
    engine
        .shell_mut()
        .key_press(window, CONSOLE_KEY)
        .expect("the window is live");
    engine
        .shell_mut()
        .commit_text(window, "`")
        .expect("the window is live");
    engine
        .shell_mut()
        .key_release(window, CONSOLE_KEY)
        .expect("the window is live");
    step(&mut engine);
    assert!(engine.console().is_open());
    typed(&mut engine, "help");
    step(&mut engine);
    assert_eq!(
        engine.game().texts,
        vec!["12", "7.0.0.1:"],
        "the console's text, or the key that opened it, reached the game"
    );
}

/// **The character the toggling key commits is never typed into the field.**
///
/// Every backend commits a `` ` `` for that press, and the two directions
/// are protected by different things — which is why both are here. Opening
/// is safe because the console claims nothing until the frame *after* it
/// opened, the same rule a menu follows. **Closing is not**: the panel is up
/// while the key is pressed, so the commit that follows it would land in the
/// field, and the swallow in the pump is the only thing that stops the
/// half-typed line growing a backtick every time the console is dismissed.
#[test]
fn the_key_that_toggles_the_console_is_never_typed_into_it() {
    let mut engine = hosted(None);
    let window = engine.window;
    // Opening.
    engine
        .shell_mut()
        .key_press(window, CONSOLE_KEY)
        .expect("the window is live");
    engine
        .shell_mut()
        .commit_text(window, "`")
        .expect("the window is live");
    engine
        .shell_mut()
        .key_release(window, CONSOLE_KEY)
        .expect("the window is live");
    step(&mut engine);
    assert!(engine.console().is_open());
    assert_eq!(
        engine.console().panel().line(),
        "",
        "the backtick that opened the console was typed into it"
    );

    // Closing, over a line that is being typed.
    typed(&mut engine, "ech");
    step(&mut engine);
    assert_eq!(engine.console().panel().line(), "ech");
    engine
        .shell_mut()
        .key_press(window, CONSOLE_KEY)
        .expect("the window is live");
    engine
        .shell_mut()
        .commit_text(window, "`")
        .expect("the window is live");
    engine
        .shell_mut()
        .key_release(window, CONSOLE_KEY)
        .expect("the window is live");
    step(&mut engine);
    assert!(!engine.console().is_open(), "the key closed the panel");
    assert_eq!(
        engine.console().panel().line(),
        "ech",
        "the backtick that closed the console was typed into the line first"
    );
}

/// **A bare variable prints its value, on stderr and in the panel.**
///
/// Debug-console decision 4's whole claim: the console's own output goes
/// through the log, so the terminal and the panel show one line and not two
/// that can disagree. Asserted on both — the capture is the sink's side and
/// the panel's `LogView` is the ring's.
#[test]
fn a_variable_typed_into_the_console_prints_its_value_to_the_log_and_the_panel() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    run_line(&mut engine, "antialiasing");

    let printed = console_lines(&logs);
    assert!(
        printed.iter().any(|line| line == "] antialiasing"),
        "the console did not echo the line it ran: {printed:?}"
    );
    assert!(
        printed
            .iter()
            .any(|line| line.starts_with("antialiasing = ")),
        "the variable's value did not reach the log: {printed:?}"
    );
    assert!(
        engine
            .console()
            .panel()
            .log()
            .lines()
            .any(|line| line.text.starts_with("antialiasing = ")),
        "the value is on stderr and not in the panel, so the two disagree"
    );
}

/// **A set reaches the bundle on the frame it was typed.**
///
/// The drain debug-console slice 2 left owed (`docs/tooling.md`): a
/// `Binding` records into a `settings::Deferred` because it cannot hold a
/// borrow of the renderer, and this is the loop handing that over. Both
/// spellings decision 7 promises are exercised, because the `=` is optional
/// and a parser that dropped it would still pass a test that only typed one
/// of them.
#[test]
fn setting_a_variable_through_the_console_reaches_the_bundle() {
    // The drain moves the process-global video convars, which other tests
    // assert on.
    let _process_video = crate::settings::process_video_test_guard();
    // Counted rather than read off `last()`: `Loop::new` already handed the
    // bundle its start-up section, so a drain that called nothing would
    // still leave a last entry behind.
    let mut engine = with_console_open();
    let before = engine.gpu.applied_video.len();
    run_line(&mut engine, "antialiasing cmaa2");
    assert_eq!(
        engine.gpu.applied_video.len(),
        before + 1,
        "the console's write did not reach `GameGpu::apply_video`"
    );
    assert_eq!(
        engine.gpu.applied_video[before].antialiasing,
        Some(crcbl_render::Antialiasing::Cmaa2),
    );

    run_line(&mut engine, "antialiasing = fxaa");
    assert_eq!(
        engine.gpu.applied_video.len(),
        before + 2,
        "the `=` spelling's write did not reach `GameGpu::apply_video`"
    );
    assert_eq!(
        engine.gpu.applied_video[before + 1].antialiasing,
        Some(crcbl_render::Antialiasing::Fxaa),
    );
}

/// **`debug_view ambient occlusion` reaches the bundle**, in both the
/// spellings decision 7 promises and with the space in the value intact.
///
/// Debug-console slice 6's exit criterion (`docs/tooling.md`), at the
/// seam it is made of: the command and the variable underneath it write one
/// cell, and [`Loop::apply_debug_view`] is what carries it to
/// [`GameGpu::set_debug_view`]. The value is two words, which is the case a
/// parser that split on whitespace would lose — and `ambient occlusion` is
/// exactly the view the user asked to be able to reach everywhere.
#[test]
fn a_debug_view_typed_into_the_console_reaches_the_bundle() {
    let _view = crate::debug_view::for_test();
    let mut engine = with_console_open();
    assert_eq!(
        engine.gpu.applied_views,
        [crcbl_render::DebugView::Shaded],
        "a run opens on the shaded frame, and the loop says so once"
    );

    run_line(&mut engine, "debug_view ambient occlusion");
    assert_eq!(
        engine.gpu.applied_views.last().copied(),
        Some(crcbl_render::DebugView::AmbientOcclusion),
        "the console's view did not reach `GameGpu::set_debug_view`"
    );

    // The variable underneath, which is what a sample's own row writes.
    run_line(&mut engine, "r_debug_view lod tint");
    assert_eq!(
        engine.gpu.applied_views.last().copied(),
        Some(crcbl_render::DebugView::LodTint),
        "the command and the variable are meant to be one cell"
    );

    // And back, so the line that undoes it is exercised too.
    run_line(&mut engine, "debug_view shaded");
    assert_eq!(
        engine.gpu.applied_views.last().copied(),
        Some(crcbl_render::DebugView::Shaded),
    );
}

/// **The view reaches the bundle on the frame it moved and on no other.**
///
/// The edge [`Loop::apply_debug_view`] documents. Written every frame
/// instead, this would leave the same view in force and be indistinguishable
/// from the working version by any assertion about *state* — which is why
/// the fake keeps the whole list.
#[test]
fn the_debug_view_reaches_the_bundle_once_and_not_once_a_frame() {
    let _view = crate::debug_view::for_test();
    let mut engine = with_console_open();
    run_line(&mut engine, "debug_view motion");
    let after_the_line = engine.gpu.applied_views.len();
    for _ in 0..4 {
        step(&mut engine);
    }
    assert_eq!(
        engine.gpu.applied_views.len(),
        after_the_line,
        "four frames that changed nothing wrote the view again: {:?}",
        engine.gpu.applied_views,
    );
}

/// **A bundle with no renderer says the view drew no frame**, rather than
/// letting the line look as though it worked.
///
/// The other half of `a_bundle_with_no_renderer_reports_unsupported_for_both_video_seams`:
/// that one proves the default body refuses, and this one proves the loop
/// tells the person who typed the line. A `Shaded` ask is deliberately
/// silent — see [`Loop::apply_debug_view`] — so the check reads the count of
/// lines rather than trusting one to be there.
#[test]
fn a_bundle_with_no_renderer_says_the_debug_view_drew_no_frame() {
    let _view = crate::debug_view::for_test();
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    engine.gpu.refuse_views = true;

    run_line(&mut engine, "debug_view normals");
    let printed = console_lines(&logs);
    assert!(
        printed
            .iter()
            .any(|line| line.contains("no renderer") && line.contains("normals")),
        "the console did not say the view reached no frame: {printed:?}"
    );

    run_line(&mut engine, "debug_view shaded");
    let after = console_lines(&logs);
    assert_eq!(
        after
            .iter()
            .filter(|line| line.contains("no renderer"))
            .count(),
        1,
        "going back to the shaded frame is not worth a line: {after:?}"
    );
}

/// **A frame-limit write reaches the loop's own clock**, which is the other
/// half of the drain and the one seam that is not the bundle's.
#[test]
fn a_frame_limit_set_in_the_console_reaches_the_clock() {
    let mut engine = with_console_open();
    run_line(&mut engine, "frame_limit 37");
    assert_eq!(
        engine.clock_source.limit().rate(),
        37,
        "the clock is still pacing at whatever the run started with"
    );
}

/// A loop whose game hands `stack` over, with the console already open.
fn sharing(stack: &crate::settings::SharedSettings) -> Hosted {
    let mut engine = hosted_game(FakeGame {
        settings: Some(stack.clone()),
        ..FakeGame::default()
    });
    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(
        engine.console().is_open(),
        "the console key opens the panel"
    );
    engine
}

/// **A key typed at the console lands in the stack the game handed over.**
///
/// One of the two directions [`HostedGame::settings`] exists for. The
/// observable is the *game's* stack — the one a settings screen would be
/// laying its rows out from — read after the line ran, so a loop that kept
/// a copy of its own fails here whatever its own copy says.
#[test]
fn a_key_typed_at_the_console_lands_in_the_stack_the_game_handed_over() {
    use crcbl_audio::mixer::Bus;

    let stack = a_stack();
    let mut engine = sharing(&stack);
    assert_eq!(
        crate::settings::audio_gains(&stack.stack())[Bus::Music.index()].1,
        1.0,
        "an absent key is unity, which is where this starts"
    );

    run_line(&mut engine, "music_volume 0.25");
    assert!(
        (crate::settings::audio_gains(&stack.stack())[Bus::Music.index()].1 - 0.25).abs() < 1e-6,
        "the console wrote a copy of its own: the game's stack still says {}",
        crate::settings::audio_gains(&stack.stack())[Bus::Music.index()].1,
    );
}

/// **And a key the game wrote is what the console prints.**
///
/// The other direction, and the one a settings screen's `SAVE` row depends
/// on: the screen writes the key, and `music_volume` typed afterwards has
/// to answer with what the screen set rather than with the file as it stood
/// when the loop was built.
#[test]
fn the_console_prints_the_key_the_game_wrote_and_not_a_copy_of_its_own() {
    use crcbl_audio::mixer::Bus;

    let logs = crcbl_core::log::capture();
    let stack = a_stack();
    let mut engine = sharing(&stack);

    // The write a settings screen's fader makes, straight onto the stack it
    // shares — no console involved.
    crate::settings::set_audio_gain(&mut stack.stack_mut(), Bus::Music, 0.25)
        .expect("the stack has a writable user layer");

    run_line(&mut engine, "music_volume");
    let printed = console_lines(&logs);
    assert!(
        printed
            .iter()
            .any(|line| line.starts_with("music_volume = ") && line.contains("0.25")),
        "the console printed a gain the game never set: {printed:?}"
    );
}

/// Holds `modifiers` down for `body`, and puts the keyboard back.
fn holding(
    engine: &mut Hosted,
    modifiers: crcbl_core::input::Modifiers,
    body: impl FnOnce(&mut Hosted),
) {
    engine.shell_mut().set_modifiers(modifiers);
    body(engine);
    engine
        .shell_mut()
        .set_modifiers(crcbl_core::input::Modifiers::empty());
}

/// **Ctrl+V puts what is on the clipboard into the field.**
///
/// Debug-console slice 8's first follow-up (`docs/tooling.md`), end
/// to end through the loop — and down **one** path since rung 7d2: the key
/// is an `Edit::Paste` like it is in any other field, the field asks
/// through `Ui::take_clipboard_requests`, the loop's `TextPump` issues the
/// read once the pump has let go of the shell, and the answer — which
/// arrives in a *later* batch, because every backend's read is asynchronous
/// — is matched back by request id and lands in the line being typed. The
/// field's contents are the observable; the request having been made is
/// not, since a request nothing answered types nothing.
#[test]
fn the_paste_key_puts_the_clipboard_into_the_console_field() {
    let mut engine = with_console_open();
    let window = engine.window;
    typed(&mut engine, "echo ");
    engine
        .shell_mut()
        .clipboard_offer(window, &[crcbl_shell::ClipboardOffer::text("pasted")])
        .expect("the headless clipboard takes an offer");

    holding(&mut engine, crcbl_core::input::Modifiers::CTRL, |engine| {
        tap(engine, crcbl_core::input::KeyCode::KeyV)
    });
    // Three frames: the first takes the key and makes the edit, the second
    // is the frame the field asks and the read is issued, the third is the
    // batch the answer arrives in.
    step(&mut engine);
    step(&mut engine);
    step(&mut engine);
    assert_eq!(
        engine.console().panel().line(),
        "echo pasted",
        "the clipboard did not reach the line being typed"
    );

    // And the pasted line runs, which is what a paste is for.
    tap(&mut engine, crcbl_core::input::KeyCode::Enter);
    step(&mut engine);
    assert_eq!(engine.console().panel().line(), "");
}

/// **A bare `V` is a letter, not a paste.**
///
/// The control for the check above: without the modifier the key is a
/// character like any other, and a console that pasted on every `v` could
/// not be typed at.
#[test]
fn the_paste_key_without_its_modifier_types_a_letter() {
    let mut engine = with_console_open();
    let window = engine.window;
    engine
        .shell_mut()
        .clipboard_offer(window, &[crcbl_shell::ClipboardOffer::text("pasted")])
        .expect("the headless clipboard takes an offer");

    tap(&mut engine, crcbl_core::input::KeyCode::KeyV);
    typed(&mut engine, "v");
    step(&mut engine);
    step(&mut engine);
    assert_eq!(
        engine.console().panel().line(),
        "v",
        "a bare V pasted instead of typing"
    );
}

/// **A backend with no clipboard says so**, rather than swallowing the
/// paste.
///
/// The web backend is that backend today — a browser's read is a
/// permission-gated promise `crcbl-shell` has no route to — and a paste that
/// did nothing there would look exactly like an empty clipboard. Driven here
/// by taking the capability off the headless shell, which is what
/// [`HeadlessShell::set_caps`](crcbl_shell::HeadlessShell::set_caps) is for.
///
/// Since rung 7d2 the refusal is the **field's**, not the console's: the
/// pump warns with the error in it and answers the input
/// `ClipboardReply::Refused`, which sets `:refused` and draws
/// `default.css`'s red border. One refusal path for every field there is.
#[test]
fn a_backend_with_no_clipboard_says_so_rather_than_pasting_nothing() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    engine
        .shell_mut()
        .set_caps(crcbl_shell::ShellCaps::DESKTOP.difference(crcbl_shell::ShellCaps::CLIPBOARD));

    holding(&mut engine, crcbl_core::input::Modifiers::CTRL, |engine| {
        tap(engine, crcbl_core::input::KeyCode::KeyV)
    });
    step(&mut engine);
    step(&mut engine);
    step(&mut engine);
    let warned: Vec<String> = logs
        .records()
        .into_iter()
        .map(|record| record.message)
        .collect();
    assert!(
        warned
            .iter()
            .any(|line| line.starts_with("text input: the clipboard refused the paste")),
        "a refused clipboard read said nothing at all: {warned:?}"
    );
    assert_eq!(
        engine.console().panel().line(),
        "",
        "and nothing was typed into the field"
    );
}

/// **A rebound action fires on the new key and not on the old one.**
///
/// Slice 8's second follow-up, at the seam that makes it real: `bind` is a
/// line typed at the console, `HostedGame::actions` is how the loop reaches
/// the map, and the observable is the *action* — read off the game's own
/// map after the console has been shut and the keys have gone back to the
/// game.
#[test]
fn a_rebound_action_fires_on_the_new_key_and_not_on_the_old_one() {
    const NEW_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::KeyJ;
    let mut engine = with_console_open();
    run_line(&mut engine, &format!("bind {SERVE_ACTION} {NEW_KEY}"));

    // Shut, so the game sees the keyboard again.
    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    assert!(!engine.console().is_open());

    let window = engine.window;
    engine
        .shell_mut()
        .key_press(window, SERVE_KEY)
        .expect("the window is live");
    step(&mut engine);
    assert!(
        !engine.game.actions.0.button_held(SERVE_ACTION),
        "the action still fires on the key it was rebound away from"
    );
    engine
        .shell_mut()
        .key_release(window, SERVE_KEY)
        .expect("the window is live");
    engine
        .shell_mut()
        .key_press(window, NEW_KEY)
        .expect("the window is live");
    step(&mut engine);
    assert!(
        engine.game.actions.0.button_held(SERVE_ACTION),
        "the action does not fire on the key the console bound it to"
    );
}

/// **`unbind` leaves the action with nothing driving it**, and the console
/// says so in the same shape `bind` prints.
#[test]
fn unbind_leaves_an_action_with_nothing_driving_it() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    run_line(&mut engine, &format!("unbind {SERVE_ACTION}"));
    assert!(
        console_lines(&logs)
            .iter()
            .any(|line| line == &format!("{SERVE_ACTION} = nothing")),
        "the console did not report the empty binding: {:?}",
        console_lines(&logs)
    );

    tap(&mut engine, CONSOLE_KEY);
    step(&mut engine);
    let window = engine.window;
    engine
        .shell_mut()
        .key_press(window, SERVE_KEY)
        .expect("the window is live");
    step(&mut engine);
    assert!(
        !engine.game.actions.0.button_held(SERVE_ACTION),
        "an unbound action still fires on its old key"
    );
}

/// **`bind` alone lists the game's actions and what drives each**, and a
/// name nothing declares is refused rather than silently created.
#[test]
fn bind_lists_the_actions_and_refuses_a_name_no_action_has() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    run_line(&mut engine, "bind");
    assert!(
        console_lines(&logs)
            .iter()
            .any(|line| line == &format!("{SERVE_ACTION} = {SERVE_KEY}")),
        "the listing did not name the action and its key: {:?}",
        console_lines(&logs)
    );

    run_line(&mut engine, "bind no_such_action Space");
    assert!(
        console_lines(&logs)
            .iter()
            .any(|line| line.contains("no such action: no_such_action")),
        "an undeclared action was not refused: {:?}",
        console_lines(&logs)
    );

    // And the key name is refused with the spelling it wanted, so a typo is
    // not a binding to a key nobody pressed.
    run_line(&mut engine, &format!("bind {SERVE_ACTION} Banana"));
    assert!(
        console_lines(&logs)
            .iter()
            .any(|line| line.contains("`Banana` is not a key")),
        "a name that is not a key was taken as one: {:?}",
        console_lines(&logs)
    );
    assert_eq!(
        engine.game.actions.0.bindings(SERVE_ACTION),
        Some([crate::input::Binding::Key(SERVE_KEY)].as_slice()),
        "a refused line moved the binding anyway"
    );
}

/// **A gain typed at the console reaches the running mixer**, and is read
/// back off it.
///
/// Debug-console slice 5's one open seam (`docs/tooling.md`). The
/// observable is deliberately not the settings key —
/// `crcbl::settings::apply` wrote that before this existed and a check on
/// it passed while the mix never moved — but
/// [`Mixer::bus_gain`](crcbl_audio::mixer::Mixer::bus_gain) on the game's
/// own mixer, which is what a voice is multiplied by.
///
/// The value it opens at is asserted first: every mixer starts at unity, so
/// a check that only looked at the end would pass on a console line that did
/// nothing if the fixture happened to be at the value it names.
#[test]
fn a_gain_typed_at_the_console_reaches_the_running_mixer() {
    use crcbl_audio::mixer::Bus;

    let mut engine = with_console_open();
    assert!(
        (engine.game.mixer.0.bus_gain(Bus::Music) - 1.0).abs() < f32::EPSILON,
        "the fixture's mixer does not open at unity, so the line below proves nothing",
    );

    run_line(&mut engine, "music_volume 0.25");

    assert!(
        (engine.game.mixer.0.bus_gain(Bus::Music) - 0.25).abs() < f32::EPSILON,
        "the console's gain never reached the mixer: it is at {}",
        engine.game.mixer.0.bus_gain(Bus::Music),
    );
    assert!(
        (engine.game.mixer.0.bus_gain(Bus::Master) - 1.0).abs() < f32::EPSILON,
        "one key moved a bus it does not name",
    );
}

/// **A game that hands the loop no mixer says so**, naming the seam rather
/// than reporting a gain that reached no mix.
///
/// The default [`HostedGame::set_bus_gain`] refuses, which is every
/// `apps/*` that owns no mixer — eleven of the sixteen.
#[test]
fn a_game_that_hands_over_no_mixer_says_so() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    engine.game.hides_mixer = true;
    run_line(&mut engine, "music_volume 0.25");
    let printed = console_lines(&logs);
    assert!(
        printed
            .iter()
            .any(|line| line.contains("music_volume") && line.contains("HostedGame::set_bus_gain")),
        "a game with no mixer left the gain unanswered: {printed:?}"
    );
}

/// **A game that hands the loop no action map says so**, naming the seam
/// rather than reporting a binding it never made.
///
/// The default [`HostedGame::actions`] answers `None`, and that is every
/// `apps/*` in this workspace until each overrides it — so this is the arm
/// a player actually meets today.
#[test]
fn a_game_that_hands_over_no_action_map_says_so() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    engine.game.hides_actions = true;
    run_line(&mut engine, "bind");
    let printed = console_lines(&logs);
    assert!(
        printed
            .iter()
            .any(|line| line.contains("no action map") && line.contains("HostedGame::actions")),
        "a game with no map left the line unanswered: {printed:?}"
    );
}

/// **A typed simulation set reaches the game's seam, in the order typed,**
/// and is not written anywhere on the way: the console checks it, and the
/// loop hands it over on the frame it was typed.
#[test]
fn a_typed_simulation_set_reaches_the_game_in_order() {
    let mut engine = with_console_open();
    run_line(&mut engine, "fake_rate 2; fake_rate 0.5");
    assert_eq!(engine.game.sim_sets, ["fake_rate 2", "fake_rate 0.5"]);
    run_line(&mut engine, "fake_rate 9");
    assert_eq!(
        engine.game.sim_sets.len(),
        2,
        "a value the kind refuses is never handed over"
    );
}

/// **A set the game refuses is printed**, so the line is not left
/// unanswered.
#[test]
fn a_simulation_set_the_game_refuses_is_printed() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    engine.game.refuses_sim_sets = true;
    run_line(&mut engine, "fake_rate 2");
    let printed = console_lines(&logs);
    assert!(
        printed
            .iter()
            .any(|line| line == "the fake game takes no sets"),
        "the refusal went nowhere: {printed:?}"
    );
    assert!(engine.game.sim_sets.is_empty());
}

/// **A typed `save` reaches the game's one save path, slot and all**, in
/// the order typed, and the console prints the file each landed in.
#[test]
fn a_typed_save_reaches_the_games_save_path_with_its_slot() {
    use crate::save::{SaveRequest, SaveTrigger, Slot};
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    run_line(&mut engine, "save; save slot2");
    assert_eq!(
        engine.game.saves,
        [
            SaveRequest::new(SaveTrigger::Console),
            SaveRequest::new(SaveTrigger::Console)
                .in_slot(Slot::new("slot2").expect("a bare name")),
        ]
    );
    let printed = console_lines(&logs);
    for file in ["fake.crb", "fake-slot2.crb"] {
        assert!(
            printed
                .iter()
                .any(|line| line.starts_with(&format!("saved {file} at tick "))),
            "no line for {file}: {printed:?}"
        );
    }
}

/// **A save the game's path refuses is printed**, its reason and all, so
/// the line is not left unanswered and nothing claims a save.
#[test]
fn a_save_the_game_could_not_take_is_printed() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    engine.game.save_failure = Some(crate::save::SaveFailure::Failed(
        "the fake disk is full".to_owned(),
    ));
    run_line(&mut engine, "save");
    let printed = console_lines(&logs);
    assert!(
        printed
            .iter()
            .any(|line| line == "not saved: the fake disk is full"),
        "the failure went nowhere: {printed:?}"
    );
    assert!(
        !printed.iter().any(|line| line.starts_with("saved ")),
        "{printed:?}"
    );
}

/// **A slot that is a path is refused at the console** and never reaches
/// the game.
#[test]
fn a_slot_that_is_a_path_never_reaches_the_game() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    run_line(&mut engine, "save ../elsewhere");
    assert!(engine.game.saves.is_empty(), "{:?}", engine.game.saves);
    let printed = console_lines(&logs);
    assert!(
        printed.iter().any(|line| line.contains("not a slot name")),
        "{printed:?}"
    );
}

/// **`help` prints every key the catalogue names.**
///
/// Counted against [`crate::settings::catalogue`] itself rather than against
/// a number written here, so the test cannot pass on a half-empty registry
/// and cannot go stale when a key is added.
#[test]
fn help_prints_every_settings_key_the_engine_defines() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    run_line(&mut engine, "help");

    let printed = console_lines(&logs);
    let catalogue = crate::settings::catalogue();
    assert!(
        !catalogue.is_empty(),
        "a catalogue with no keys proves nothing"
    );
    for key in &catalogue {
        assert!(
            printed
                .iter()
                .any(|line| line.starts_with(&format!("{} = ", key.name))),
            "`help` did not print `{}`: {printed:?}",
            key.name,
        );
    }
}

/// **`find` answers with the entries whose name or help holds the text**,
/// which is how a variable is found without knowing its prefix.
#[test]
fn find_answers_with_the_entries_that_hold_the_text() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    run_line(&mut engine, "find antialias");

    let printed = console_lines(&logs);
    assert!(
        printed
            .iter()
            .any(|line| line.starts_with("antialiasing = ")),
        "`find` did not answer with the key it names: {printed:?}"
    );
}

/// **`Tab` fills in the prefix every candidate shares**, and stops there
/// rather than choosing between them.
#[test]
fn tab_fills_in_the_prefix_every_candidate_shares() {
    let mut engine = with_console_open();
    typed(&mut engine, "an");
    tap(&mut engine, crcbl_core::input::KeyCode::Tab);
    step(&mut engine);
    assert_eq!(
        engine.console().panel().line(),
        "an",
        "`anisotropic_filtering` and `antialiasing` share only `an`, so a longer \
         fill would have chosen between them"
    );
    assert!(
        engine.console().panel().candidates().len() >= 2,
        "and both are offered: {:?}",
        engine.console().panel().candidates(),
    );

    typed(&mut engine, "ti");
    tap(&mut engine, crcbl_core::input::KeyCode::Tab);
    step(&mut engine);
    assert_eq!(
        engine.console().panel().line(),
        "antialiasing",
        "one candidate completes to the whole name"
    );
}

/// **A completion row clicked fills that candidate in**, with no `Tab` —
/// the way a finger completes, having no `Tab` to press — and leaves the
/// list up, as stepping to it with `Tab` would.
#[test]
fn a_clicked_completion_row_fills_in_that_candidate() {
    let mut engine = with_console_open();
    typed(&mut engine, "an");
    tap(&mut engine, crcbl_core::input::KeyCode::Tab);
    step(&mut engine);
    let offered = engine.console().panel().candidates().to_vec();
    // The first row, so the `Tab` after the pick has a row after it to
    // step to that a cycle starting over would not reach first.
    let index = 0;
    assert!(offered.len() >= 2, "nothing to pick between: {offered:?}");
    // The `Tab` was applied after its frame's build, so the rows are laid
    // out from the next one.
    step(&mut engine);
    let (min, max) = engine
        .console()
        .layout()
        .expect("the console has been through a frame")
        .completion()[index];

    click(&mut engine, (min + max) * 0.5);
    // A frame past the pick, which is where a fill read as an edit would
    // drop the list.
    step(&mut engine);

    assert_eq!(engine.console().panel().line(), offered[index]);
    assert_eq!(
        engine.console().panel().candidates(),
        offered.as_slice(),
        "the pick dropped the list it was picked from"
    );

    tap(&mut engine, crcbl_core::input::KeyCode::Tab);
    step(&mut engine);
    assert_eq!(
        engine.console().panel().line(),
        offered[(index + 1) % offered.len()],
        "`Tab` after a pick steps on from the picked row"
    );
}

/// **The up arrow puts the last submitted line back**, with the field
/// cleared by the submit that preceded it.
#[test]
fn the_up_arrow_recalls_the_line_that_was_submitted() {
    let mut engine = with_console_open();
    run_line(&mut engine, "echo hello");
    assert_eq!(
        engine.console().panel().line(),
        "",
        "a submit clears the field"
    );
    tap(&mut engine, crcbl_core::input::KeyCode::ArrowUp);
    step(&mut engine);
    assert_eq!(engine.console().panel().line(), "echo hello");
    tap(&mut engine, crcbl_core::input::KeyCode::ArrowDown);
    step(&mut engine);
    assert_eq!(
        engine.console().panel().line(),
        "",
        "and walking back down gives the half-typed line back"
    );
}

/// **Escape closes the console before it pauses the game** — debug-console
/// decision 5. One press does one thing, to the thing on top of the frame.
#[test]
fn escape_closes_the_console_before_it_pauses_the_game() {
    let mut engine = with_console_open();
    tap(&mut engine, PAUSE_KEY);
    step(&mut engine);
    assert!(
        !engine.console().is_open(),
        "escape did not close the panel"
    );
    assert!(
        !engine.paused,
        "escape closed the console and paused the game as well"
    );

    tap(&mut engine, PAUSE_KEY);
    step(&mut engine);
    assert!(engine.paused, "and the next escape is the game's again");
}

/// **`pause` and `quit` reach the loop**, which is what
/// [`crate::debug_console::EngineLink`] exists for: a command cannot hold a
/// borrow of the loop, so it records the ask and the frame takes it.
#[test]
fn the_console_can_pause_the_simulation_and_stop_the_run() {
    let mut engine = with_console_open();
    run_line(&mut engine, "pause");
    assert!(engine.paused, "`pause` did not reach the loop");
    run_line(&mut engine, "pause");
    assert!(!engine.paused, "and it toggles rather than latching");

    typed(&mut engine, "quit");
    tap(&mut engine, crcbl_core::input::KeyCode::Enter);
    assert_eq!(
        engine.frame_body().expect("the fake never fails"),
        Flow::Stop(ExitReason::Quit),
        "`quit` did not stop the run"
    );
}

/// **The wheel scrolls the console and not the game while it is open.**
#[test]
fn the_wheel_scrolls_the_console_while_it_is_open() {
    let mut engine = with_console_open();
    // Straight into the ring rather than through `log::info!`: under one
    // process per test nothing has installed a logger here, so the facade's
    // maximum is `Off` and a macro call reaches no sink. The ring is what
    // the panel reads, and the push is the same one every sink makes.
    for line in 0..40 {
        crcbl_core::log::console::push(
            crcbl_core::log::Level::Info,
            "crcbl::engine::tests::wheel",
            Duration::ZERO,
            format_args!("a line to scroll past: {line}"),
        );
    }
    step(&mut engine);
    assert!(
        engine.console().panel().log().len() > 1,
        "nothing reached the panel, so a scroll would prove nothing"
    );

    let window = engine.window;
    engine
        .shell_mut()
        .scroll(
            window,
            crcbl_core::input::ScrollDelta::Lines { x: 0.0, y: 1.0 },
            None,
        )
        .expect("the window is live");
    step(&mut engine);
    assert!(
        engine.console().panel().log().scroll() > 0,
        "the wheel did not scroll the log"
    );
    assert!(
        engine.game.scrolls.is_empty(),
        "and the game got the wheel as well: {:?}",
        engine.game.scrolls,
    );
}

/// **The console is drawn last, so nothing covers it** — debug-console
/// decision 6.
///
/// Asserted as *nothing after it leaves its rectangle*, rather than as a
/// count: the overlay's own row count moves with what the frame recorded, so
/// a length comparison would be asserting on the overlay instead. Something
/// has to be drawn under it as well, or a console drawn first into an empty
/// list would pass.
#[test]
fn the_console_is_drawn_over_everything_else_in_the_frame() {
    let mut engine = with_console_open();
    engine.debug.toggle();
    step(&mut engine);

    let layout = engine
        .console()
        .layout()
        .expect("the console has been through a frame");
    let (panel_min, panel_max) = layout.panel();
    let scrim = layout.style().panel_color;
    let commands = engine.gpu.draw_list.commands();
    let at = commands
        .iter()
        .position(|command| {
            matches!(
                command,
                crcbl_ui::draw_list::DrawCommand::Rect { min, color, .. }
                    if *min == panel_min && *color == scrim
            )
        })
        .expect("the console's own scrim is in the frame");
    assert!(
        at > 0,
        "the console drew first, so nothing was underneath it"
    );
    // **And after the debug overlay by name**, which the rectangle check
    // below cannot say: the overlay is anchored in the top-right corner
    // and the panel is the whole top of the frame, so an overlay drawn
    // *over* the console is still inside its rectangle and every
    // assertion below would hold. The overlay's own background is what
    // names it.
    let overlay = engine.debug.panel.style.bg;
    let overlay_at = commands
        .iter()
        .position(|command| {
            matches!(
                command,
                crcbl_ui::draw_list::DrawCommand::Rect { color, .. } if *color == overlay
            )
        })
        .expect("the debug overlay drew no background, so its order proves nothing");
    assert!(
        overlay_at < at,
        "the debug overlay was drawn at {overlay_at}, after the console's scrim at {at}",
    );

    let inside = |point: glam::Vec2| {
        point.x >= panel_min.x
            && point.x <= panel_max.x
            && point.y >= panel_min.y
            && point.y <= panel_max.y
    };
    // **Or clipped to somewhere inside it.** The panel is an element tree
    // since UI rung 7d2 and its log box has `overflow: hidden`, so the
    // rows that scrolled off the top are *clipped* rather than culled: the
    // command carries a position above the panel and the pass draws none of
    // it. A clip wholly inside the panel is therefore as good as a position
    // inside it, and the assertion keeps its teeth — a command with no clip
    // is still held to its own rectangle.
    let clips: Vec<_> = engine.gpu.draw_list.clips().to_vec();
    for (command, clip) in commands[at..].iter().zip(&clips[at..]) {
        if inside(clip.min) && inside(clip.max) {
            continue;
        }
        let ok = match command {
            crcbl_ui::draw_list::DrawCommand::Rect { min, max, .. }
            | crcbl_ui::draw_list::DrawCommand::RectOutline { min, max, .. } => {
                inside(*min) && inside(*max)
            }
            crcbl_ui::draw_list::DrawCommand::Line { from, to, .. } => inside(*from) && inside(*to),
            crcbl_ui::draw_list::DrawCommand::Polyline { points, .. } => {
                points.iter().copied().all(inside)
            }
            crcbl_ui::draw_list::DrawCommand::Text { pos, .. } => inside(*pos),
            crcbl_ui::draw_list::DrawCommand::Glyphs { origin, .. } => inside(*origin),
            crcbl_ui::draw_list::DrawCommand::Image { min, max, .. }
            | crcbl_ui::draw_list::DrawCommand::Texture { min, max, .. }
            | crcbl_ui::draw_list::DrawCommand::RoundedRect { min, max, .. } => {
                inside(*min) && inside(*max)
            }
        };
        assert!(
            ok,
            "something outside the console's panel was drawn after it: {command:?}"
        );
    }
}

/// **A game's own table is gathered beside the engine's**, so a command a
/// game declared is reachable by name with no other wiring.
///
/// The engine's two tables are held to their crates by two guards; nothing
/// else holds `Loop::new` to the third one. A gather that dropped
/// `HostedGame::console_table` would pass every other test in this section,
/// because the engine's own commands and every settings key still arrive.
#[test]
fn a_games_own_console_table_is_reachable_by_name() {
    let logs = crcbl_core::log::capture();
    let mut engine = with_console_open();
    assert!(
        engine.console().registry().lookup("fake_serve").is_some(),
        "the game's command is not in the gathered registry"
    );
    run_line(&mut engine, "fake_serve");
    let printed = console_lines(&logs);
    assert!(
        printed.iter().any(|line| line == "the fake game served"),
        "the game's command did not run, or its output went nowhere: {printed:?}"
    );
}
