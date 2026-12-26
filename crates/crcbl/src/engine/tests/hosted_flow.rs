//! A hosted game through the loop: drawing, dispatch and pointer state.

use super::*;

/// **Every frame draws once, and draws after the ticks it reports.**
///
/// The sum is the part worth pinning. A `draw` called *before* `run_ticks`
/// would still be called once a frame and would still see plausible
/// numbers — it would just be one frame's worth of ticks behind, which is
/// how an animation stepped on `FrameInfo::ticks` ends up a frame stale
/// forever.
#[test]
fn a_hosted_frame_ticks_the_game_then_draws_it() {
    let mut engine = hosted(None);
    for _ in 0..4 {
        assert_eq!(
            engine.frame().expect("the fake never fails"),
            Flow::Continue
        );
    }

    assert_eq!(engine.gpu().frames, 4, "one present per frame");
    assert_eq!(engine.game().draws.len(), 4, "one draw per frame");
    assert!(engine.game().ticks > 0, "the simulation never ran");
    assert_eq!(
        engine.game().draws.iter().map(|d| d.ticks).sum::<u64>(),
        engine.game().ticks,
        "a frame reported ticks it had not run yet",
    );
}

/// **Pause stops the simulation and nothing else.**
///
/// Frames keep presenting — an unfocused or paused window still has to
/// redraw — and the menu the loop switches to is the game's `Paused` one.
#[test]
fn a_paused_loop_keeps_presenting_and_stops_ticking() {
    let mut engine = hosted(None);
    let window = engine.window();
    engine.frame().expect("the fake never fails");
    let ticks_before = engine.game().ticks;
    let frames_before = engine.gpu().frames;

    engine
        .shell_mut()
        .key_press(window, PAUSE_KEY)
        .expect("the window is live");
    engine
        .shell_mut()
        .key_release(window, PAUSE_KEY)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    engine.frame().expect("the fake never fails");

    assert!(engine.is_paused(), "Escape did not stop the simulation");
    assert_eq!(
        engine.game().ticks,
        ticks_before,
        "a paused frame ran the simulation",
    );
    assert_eq!(
        engine.gpu().frames,
        frames_before + 2,
        "a paused frame stopped presenting",
    );
    assert_eq!(engine.menu_kind(), FakeMenu::Paused);
}

/// **The wheel, the second drag button and the pointer's movement all reach
/// the hosted game.**
///
/// The three facts a tool application needs and the loop used to drop, which
/// is why `apps/viewer` wrote a frame of its own. This is the *dispatch*
/// half — `the_wheel_and_the_non_primary_buttons_survive_the_fold` is the
/// fold's — and it is what goes red if either hook stops being called from
/// `frame_body`.
#[test]
fn a_tool_applications_wheel_button_and_motion_all_reach_the_game() {
    use crcbl_core::input::{PointerButton, ScrollDelta};
    let mut engine = hosted(None);
    let window = engine.window();
    engine.frame().expect("the fake never fails");

    engine
        .shell_mut()
        .button(
            window,
            PointerButton::Middle,
            crcbl_shell::ButtonState::Pressed,
            Some(crcbl_shell::PhysicalPoint { x: 20.0, y: 30.0 }),
        )
        .expect("the window is live");
    engine
        .shell_mut()
        .move_pointer(
            window,
            crcbl_shell::PhysicalPoint { x: 60.0, y: 30.0 },
            (40.0, 0.0),
        )
        .expect("the window is live");
    engine
        .shell_mut()
        .scroll(window, ScrollDelta::Lines { x: 0.0, y: 2.0 }, None)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");

    assert_eq!(
        engine.game().buttons,
        vec![(PointerButton::Middle, true)],
        "the wheel click reached nothing",
    );
    assert_eq!(
        engine.game().scrolls,
        vec![ScrollDelta::Lines { x: 0.0, y: 2.0 }],
        "the scroll reached nothing",
    );
    let moved = engine
        .game()
        .pointers
        .last()
        .expect("the pointer moved, so an update went out");
    assert_eq!(
        moved.motion,
        Some(glam::Vec2::new(40.0, 0.0)),
        "the movement reached the game as {:?}",
        moved.motion,
    );

    // **The button held across a focus loss is released**, which is the edge
    // no platform sends and the loop owes — the same debt it discharges for
    // a held key.
    engine
        .shell_mut()
        .set_focus(window, false)
        .expect("the window is live");
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.game().buttons,
        vec![
            (PointerButton::Middle, true),
            (PointerButton::Middle, false)
        ],
        "a pan drag survived the alt-tab",
    );
}

/// **Every dropped file reaches the hosted game, once each and in order —
/// and only on a window that asked for drops.**
///
/// The dispatch half of [`HostedGame::dropped_file`], and the reason it is
/// asserted as a *list*: a multi-file drop is one
/// [`ShellEvent::DroppedFile`] per file, so a loop that kept only the batch's
/// last path would pass any assertion about "a drop arrived" while losing
/// every file but one.
///
/// The second half is the control. `accept_drops` is off by default, and a
/// game that received a drop on a window that never advertised one would be
/// reading an event no window system would have sent.
#[test]
fn every_dropped_file_reaches_the_game_in_order_and_only_where_drops_were_asked_for() {
    let mut engine = hosted_on(
        &crcbl_shell::WindowDesc {
            accept_drops: true,
            ..crcbl_shell::WindowDesc::default()
        },
        None,
    );
    let window = engine.window();
    engine.frame().expect("the fake never fails");

    for name in ["first.glb", "second.glb"] {
        engine
            .shell_mut()
            .drop_file(window, name, None)
            .expect("the window asked for drops");
    }
    engine.frame().expect("the fake never fails");
    assert_eq!(
        engine.game().dropped,
        vec![PathBuf::from("first.glb"), PathBuf::from("second.glb")],
        "a two-file drop has to arrive as two calls in the order it landed",
    );

    // The control: a window that never asked. The shell refuses to raise
    // the event at all, which is the layer the opt-in is enforced at, and
    // the game is asserted empty afterwards so that a loop which invented a
    // drop from somewhere else would still be caught.
    let mut engine = hosted(None);
    let window = engine.window();
    engine.frame().expect("the fake never fails");
    assert!(
        engine
            .shell_mut()
            .drop_file(window, "third.glb", None)
            .is_err(),
        "a window created without accept_drops must refuse a drop",
    );
    engine.frame().expect("the fake never fails");
    assert!(
        engine.game().dropped.is_empty(),
        "a window that never asked for drops was handed one anyway",
    );
}

/// The pointer mode the shell actually has this loop's window in.
///
/// Read off the *shell*, never off the loop's own record of what it asked
/// for: the whole point of the reconcile is that the two can disagree.
fn shell_pointer_mode(engine: &mut Loop<crcbl_shell::HeadlessShell, FakeGame>) -> PointerMode {
    let window = engine.window();
    engine
        .shell_mut()
        .window_state(window)
        .expect("the loop's window is live")
        .pointer_mode
}

/// **The loop grabs the pointer when the game asks, and lets go when it
/// stops asking.**
///
/// The mechanism, not the shape: the observable is the mode on the *window*,
/// which is not the loop's to invent and entirely the shell's to
/// record. A [`HostedGame::pointer_mode`] that was declared and never
/// polled leaves this at [`PointerMode::Free`] forever.
///
/// The middle section is the other half of the contract — **only on a
/// change** — and it is asserted by moving the shell out from under the
/// loop: something else sets the window free while the game is still
/// answering `Locked`, and a loop that re-issued the request every frame
/// would put it straight back. It stays free, which is the only way to see
/// a call that did *not* happen.
#[test]
fn the_loop_locks_the_pointer_when_the_game_asks_and_only_when_the_answer_changes() {
    let mut engine = hosted(None);
    engine.frame().expect("the fake never fails");
    assert_eq!(
        shell_pointer_mode(&mut engine),
        PointerMode::Free,
        "a game that never overrides the hook must not have its pointer taken",
    );

    engine.game_mut().wanted_pointer = PointerMode::Locked;
    engine.frame().expect("the fake never fails");
    assert_eq!(
        shell_pointer_mode(&mut engine),
        PointerMode::Locked,
        "the game asked for a lock and the loop never passed it on",
    );

    let window = engine.window();
    engine
        .shell_mut()
        .set_pointer_mode(window, PointerMode::Free)
        .expect("the window is live");
    for _ in 0..3 {
        engine.frame().expect("the fake never fails");
    }
    assert_eq!(
        shell_pointer_mode(&mut engine),
        PointerMode::Free,
        "an unchanged answer re-issued the request, so the poll is not idle",
    );

    // And a change of mind reaches the shell again, which is what says the
    // silence above was the reconcile and not a hook that stopped working.
    engine.game_mut().wanted_pointer = PointerMode::Confined;
    engine.frame().expect("the fake never fails");
    assert_eq!(shell_pointer_mode(&mut engine), PointerMode::Confined);

    engine.game_mut().wanted_pointer = PointerMode::Free;
    engine.frame().expect("the fake never fails");
    assert_eq!(
        shell_pointer_mode(&mut engine),
        PointerMode::Free,
        "the game stopped asking and the pointer was not given back",
    );
}

/// The cursor the shell actually has on this loop's window.
///
/// Read off the *shell* for the reason [`shell_pointer_mode`] is: a loop
/// that recorded the request without issuing it would answer its own field
/// correctly and leave the window untouched.
fn shell_cursor(engine: &mut Loop<crcbl_shell::HeadlessShell, FakeGame>) -> Option<CursorIcon> {
    let window = engine.window();
    engine
        .shell_mut()
        .cursor(window)
        .expect("the loop's window is live")
}

/// **The loop hides the cursor when the game asks, and only when the answer
/// changes.**
///
/// The same three-part shape as the pointer-mode test above, because it is
/// the same contract on the other axis. The middle section — setting the
/// shell's cursor out from under the loop and watching it stay put — is the
/// only way to observe a call that did *not* happen, and it is what says
/// the hook is polled-and-diffed rather than re-issued every frame.
///
/// The last section is the part that is specific to this axis: a game that
/// takes the pointer lock does not thereby give up its cursor request, so
/// the two settings must not be one setting wearing two names.
#[test]
fn the_loop_hides_the_cursor_when_the_game_asks_and_only_when_the_answer_changes() {
    let mut engine = hosted(None);
    engine.frame().expect("the fake never fails");
    assert_eq!(
        shell_cursor(&mut engine),
        Some(CursorIcon::Default),
        "a game that never overrides the hook must keep the cursor it was given",
    );

    engine.game_mut().wanted_cursor = WantedCursor(None);
    engine.frame().expect("the fake never fails");
    assert_eq!(
        shell_cursor(&mut engine),
        None,
        "the game asked for a hidden cursor and the loop never passed it on",
    );

    let window = engine.window();
    engine
        .shell_mut()
        .set_cursor(window, Some(CursorIcon::Text))
        .expect("the window is live");
    for _ in 0..3 {
        engine.frame().expect("the fake never fails");
    }
    assert_eq!(
        shell_cursor(&mut engine),
        Some(CursorIcon::Text),
        "an unchanged answer re-issued the request, so the poll is not idle",
    );

    // A change of mind reaches the shell again, which is what says the
    // silence above was the reconcile and not a hook that stopped working.
    engine.game_mut().wanted_cursor = WantedCursor(Some(CursorIcon::Crosshair));
    engine.frame().expect("the fake never fails");
    assert_eq!(shell_cursor(&mut engine), Some(CursorIcon::Crosshair));

    // Two axes: taking the pointer changes where it may go and not what is
    // drawn on it. A `Locked` platform hides the cursor itself, which is
    // exactly why the loop must not fold the lock into this request — the
    // request is what the cursor comes back to when the lock ends.
    //
    // What this catches is a reconcile that *derives* the cursor from the
    // mode. It cannot catch a pointer reconcile that clears the cursor as a
    // side effect, because this one runs after it on the same frame and
    // would put it straight back; that ordering is deliberate and the
    // assertion above about idleness is what would notice the extra call.
    engine.game_mut().wanted_pointer = PointerMode::Locked;
    engine.frame().expect("the fake never fails");
    assert_eq!(shell_pointer_mode(&mut engine), PointerMode::Locked);
    assert_eq!(
        shell_cursor(&mut engine),
        Some(CursorIcon::Crosshair),
        "the lock took the game's cursor request with it",
    );

    engine.game_mut().wanted_cursor = WantedCursor::default();
    engine.frame().expect("the fake never fails");
    assert_eq!(
        shell_cursor(&mut engine),
        Some(CursorIcon::Default),
        "the game stopped asking and the cursor was not given back",
    );
}

/// **A shell that cannot do mouselook is never asked for the lock.**
///
/// [`ShellCaps::has_mouselook`](crcbl_shell::ShellCaps::has_mouselook), not
/// [`PointerMode::required_cap`]: this shell reports `POINTER_LOCK` and no
/// `RAW_POINTER_MOTION`, which is the combination that would *accept* the
/// request — `HeadlessShell::set_pointer_mode` checks `required_cap` and
/// nothing else — and then deliver a hidden cursor and no motion to turn
/// with. So a loop that checked only the mode's own capability would leave
/// this window `Locked` and this assertion is what says it does not.
#[test]
fn a_shell_without_relative_motion_is_not_asked_to_lock_the_pointer() {
    use crcbl_shell::ShellCaps;

    let caps = ShellCaps::DESKTOP - ShellCaps::RAW_POINTER_MOTION;
    assert!(
        caps.contains(PointerMode::Locked.required_cap()) && !caps.has_mouselook(),
        "the point of this shell is that the two disagree",
    );
    let mut shell = crcbl_shell::HeadlessShell::new().with_caps(caps);
    let window = shell
        .create_window(&crcbl_shell::WindowDesc::default())
        .expect("headless always creates a window");
    let mut engine = Loop::new(
        Booted {
            shell: Box::new(shell),
            window,
            gpu: FakeGpu::at((640, 480)),
            clock_source: Clock::new(true),
            events: 0,
        },
        FakeGame {
            wanted_pointer: PointerMode::Locked,
            ..FakeGame::default()
        },
        hosted_config(None),
    );

    for _ in 0..3 {
        engine.frame().expect("the fake never fails");
    }
    assert_eq!(
        shell_pointer_mode(&mut engine),
        PointerMode::Free,
        "the loop locked a pointer it can get no motion from",
    );
}

/// **A focus loss the game reports is the window's focus loss.**
///
/// The seam an overlay the loop cannot see comes through. The held key
/// comes up through the game's own key path and the loop pauses; a second
/// report while paused leaves it paused, because this is a loss rather than
/// a toggle and resuming stays the player's.
#[test]
fn a_focus_loss_the_game_reports_releases_held_keys_and_pauses() {
    a_focus_loss_releases_held_keys_and_pauses(hosted(None), |engine| {
        engine.game_mut().pending_focus_loss = true;
    });
    let mut engine = hosted(None);
    engine.game_mut().pending_focus_loss = true;
    step(&mut engine);
    assert!(
        !engine.game().pending_focus_loss,
        "the report was not taken"
    );
}

/// **The game's HUD is below the overlay cut and everything the loop draws
/// after it is above** — which is what puts a pause menu over a HUD instead
/// of under it.
///
/// [`FakeGame::draw`] pushes exactly one rectangle, so the half below the
/// cut is countable; the menu's own title and its item's label are text and
/// must land in the half above, together with the debug overlay. Asserted as
/// a partition — the two halves add back up to the whole list — so a marker
/// that recorded zero fails the first count and one taken after
/// [`Loop::draw_menu`] fails it the other way, with the menu's commands
/// counted as HUD.
#[test]
fn the_games_hud_is_below_the_cut_and_the_loops_own_drawing_is_above_it() {
    let mut engine = hosted(None);
    // The panel as well, so the half above the cut is more than the menu's
    // own labels and a marker that landed between the two would still fail.
    engine.debug.toggle();
    tap(&mut engine, PAUSE_KEY);
    step(&mut engine);
    assert!(engine.paused, "the frame under test is a paused one");
    let list = &engine.gpu.draw_list;
    assert!(
        list.overlay_commands()
            .iter()
            .any(|command| matches!(command, crcbl_ui::draw_list::DrawCommand::Image { .. })),
        "and one with a menu's art on it, above the cut"
    );
    assert_eq!(
        list.base_commands().len(),
        1,
        "the game drew one rectangle and nothing else belongs under the \
         menu's scrim: {:?}",
        list.base_commands(),
    );
    assert_eq!(
        list.base_commands().len() + list.overlay_commands().len(),
        list.len(),
        "the two halves must be the whole list",
    );

    let above: Vec<&str> = list
        .overlay_commands()
        .iter()
        .filter_map(|command| match command {
            crcbl_ui::draw_list::DrawCommand::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    for label in ["PAUSED", "RESUME"] {
        assert!(
            above.contains(&label),
            "the menu's own text must draw over its art: {above:?}",
        );
    }
    assert!(
        above.contains(&"frame"),
        "and so must the debug panel: {above:?}",
    );
}

/// **A game's UI scale stops at the overlay cut**: the HUD it drew is
/// scaled, and the menu and debug panel the loop draws over it are exactly
/// what they are under a game that set no scale.
#[test]
fn a_games_ui_scale_does_not_reach_the_loops_own_drawing() {
    let paused_frame = |ui_scale| {
        let mut engine = hosted_game(FakeGame {
            ui_scale,
            ..FakeGame::default()
        });
        engine.debug.toggle();
        tap(&mut engine, PAUSE_KEY);
        step(&mut engine);
        assert!(engine.paused, "the frame under test is a paused one");
        let list = &engine.gpu.draw_list;
        let hud = match list.base_commands() {
            [crcbl_ui::draw_list::DrawCommand::Rect { max, .. }] => *max,
            other => panic!("the game drew one rectangle, not {other:?}"),
        };
        // The debug panel's own rows move with the frame's timings, so the
        // menu's commands and the overlay's clips are what is compared.
        let menu: Vec<String> = list
            .overlay_commands()
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    crcbl_ui::draw_list::DrawCommand::Image { .. }
                        | crcbl_ui::draw_list::DrawCommand::Text { .. }
                )
            })
            .map(|command| format!("{command:?}"))
            .filter(|command| command.contains("PAUSED") || command.contains("Image"))
            .collect();
        (hud, menu, list.scale())
    };
    let (plain_hud, plain_menu, _) = paused_frame(None);
    let (scaled_hud, scaled_menu, scale_after) = paused_frame(Some(2.0));
    assert_eq!(scaled_hud, plain_hud * 2.0, "the game's HUD was not scaled");
    assert!(!plain_menu.is_empty(), "no menu to compare");
    assert_eq!(scaled_menu, plain_menu, "the game's scale reached the menu");
    assert_eq!(scale_after, 1.0);
}
