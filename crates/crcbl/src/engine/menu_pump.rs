//! The menu's half of a pump batch: actions, their ids, and the key and pad pump.

use super::*;

/// What firing a menu button asks the loop to do.
///
/// An action rather than a key: a button that "pressed Space" would be a menu
/// re-entering its own input path, and the loop would have to tell a synthesised
/// key from a real one.
///
/// Three of them are the **loop's** and mean the same thing in every game —
/// un-pause, toggle fullscreen, toggle the debug panel, which are the three
/// reserved keys' menu equivalents. `G` is whatever else this game's menus
/// offer, and is where "serve the ball", "flap" or "take the second upgrade"
/// live. Same shape as [`LoopError`], for the same reason: the shared part is
/// genuinely shared and the rest genuinely is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction<G> {
    /// Un-pause. See [`PAUSE_KEY`].
    Resume,
    /// Toggle borderless fullscreen. See [`FULLSCREEN_KEY`].
    Fullscreen,
    /// Toggle the debug panel. See [`DEBUG_OVERLAY_KEY`].
    DebugOverlay,
    /// Something only this game's menus do.
    Game(G),
}

/// The [`WidgetId`](crcbl_ui::WidgetId) carrying [`MenuAction::Resume`].
///
/// The loop's three actions have **fixed** ids, because the loop has to
/// recognise them in a layout it did not build. Written out rather than derived
/// from a discriminant, so that inserting a variant cannot silently re-point
/// every button in every sample.
pub const RESUME_ID: crcbl_ui::WidgetId = 1;

/// The id carrying [`MenuAction::Fullscreen`]. See [`RESUME_ID`].
pub const FULLSCREEN_ID: crcbl_ui::WidgetId = 2;

/// The id carrying [`MenuAction::DebugOverlay`]. See [`RESUME_ID`].
pub const DEBUG_OVERLAY_ID: crcbl_ui::WidgetId = 3;

/// The first id a game may use for an action of its own.
///
/// Everything below it is reserved. A game that numbered its own buttons from
/// one would collide with [`RESUME_ID`], and the symptom would be a button that
/// un-pauses instead of doing what its label says — which is why
/// [`MenuAction::from_id`] refuses a reserved id it was not given by the engine
/// rather than trusting the caller.
pub const FIRST_GAME_ID: crcbl_ui::WidgetId = 16;

impl<G> MenuAction<G> {
    /// The id this action is carried by, given the game's own numbering.
    ///
    /// # Panics
    ///
    /// If `game_id` returns a reserved id — below [`FIRST_GAME_ID`] — because
    /// that is a numbering bug that would otherwise show up as the wrong button
    /// firing.
    pub fn id(&self, game_id: impl FnOnce(&G) -> crcbl_ui::WidgetId) -> crcbl_ui::WidgetId {
        match self {
            Self::Resume => RESUME_ID,
            Self::Fullscreen => FULLSCREEN_ID,
            Self::DebugOverlay => DEBUG_OVERLAY_ID,
            Self::Game(game) => {
                let id = game_id(game);
                assert!(
                    id >= FIRST_GAME_ID,
                    "a game action claimed the reserved id {id}; \
                     game ids start at {FIRST_GAME_ID}",
                );
                id
            }
        }
    }

    /// The action an id names, asking `game` only about ids the loop does not
    /// own.
    ///
    /// `None` for an id from another menu system entirely, which is what makes
    /// it safe to point at a layout the loop did not build.
    pub fn from_id(
        id: crcbl_ui::WidgetId,
        game: impl FnOnce(crcbl_ui::WidgetId) -> Option<G>,
    ) -> Option<Self> {
        match id {
            RESUME_ID => Some(Self::Resume),
            FULLSCREEN_ID => Some(Self::Fullscreen),
            DEBUG_OVERLAY_ID => Some(Self::DebugOverlay),
            _ if id < FIRST_GAME_ID => None,
            _ => game(id).map(Self::Game),
        }
    }
}

/// The menu's half of a pump batch, and the held-key bookkeeping beside it.
///
/// Built for one pump and read after it. What [`Pending`] is to the window, this
/// is to the menu: the sample's closure asks it about each event, and what comes
/// back is the key the *game* should see — `None` for one the menu took.
///
/// # Driven through the `ui` context
///
/// Every key goes into the loop's own [`menu_actions`] map, which has
/// [`crate::input::ui::CONTEXT`] pushed while a menu is showing and popped
/// otherwise, and the menu moves on what [`crate::ui_nav::nav_input`] reads out
/// of it: a step for the selection or a value row, accept for the press, and
/// the accept action's release for the commit. So the context stack decides
/// what the menu hears, which gives it two guarantees the raw keys never
/// had:
///
/// * **A key held into a menu is withheld from it.** Holding Down to walk
///   south as a level-up panel opens does not also walk the panel's
///   selection, and an Enter held from the game does not commit a row when it
///   comes up — the map withholds a held key whose owner the push changed.
/// * **A held step repeats on [`crate::input::Repeat::UI`]'s schedule**, on the
///   frame clock, rather than at whatever rate the platform repeats a key.
///
/// The map is ticked once a frame with the time since the last one, and its
/// edges are also cleared before each key, so every press in a batch is a step
/// of its own: a browser frame that carries two taps of Down moves two rows.
///
/// # Why the widget id and not the game's action
///
/// [`Self::activated`] is a [`crcbl_ui::WidgetId`], because mapping one to a game's own
/// `MenuAction` is the game's business and is the only part of this that ever
/// differed. The engine does not learn what `RESUME` means.
#[derive(Debug)]
pub struct MenuPump<'a, K> {
    menus: &'a mut crcbl_ui::menu::MenuSet<K>,
    /// The confirm prompt, when one is waiting: drawn over the game's menu, so
    /// it takes the navigation the game's menu would have had. See
    /// [`confirm`].
    prompt: Option<&'a mut crcbl_ui::menu::MenuSet<confirm::Shown>>,
    held: &'a mut Vec<crcbl_core::input::KeyCode>,
    actions: &'a mut crate::input::ActionMap,
    showing: bool,
    console: bool,
    /// The widget the commit key released over, if any.
    ///
    /// Set on **release**, not press, so the pressed frame of the skin is on
    /// screen for as long as the key is held.
    pub activated: Option<crcbl_ui::WidgetId>,
    /// Whether [`PAUSE_BUTTON`] went down during this batch.
    pub pause: bool,
    /// Whether [`crate::input::ui::BACK`] went down during this batch while a
    /// menu had input.
    pub back: bool,
}

impl<'a, K: Copy + Eq> MenuPump<'a, K> {
    /// Starts a batch: puts the `ui` context on `actions`' stack if the loop's
    /// own UI is showing and takes it off if not, advances the map by `dt`
    /// seconds — the frame that just ended — and applies any repeat that fell
    /// due.
    ///
    /// `showing` is whether a menu was on screen and `console` whether the
    /// debug console's panel was up, both **before** this pump — last frame's,
    /// deliberately. The pump runs before this frame's state is known, and the
    /// panel the player is pressing keys at is the one that was on screen when
    /// they pressed them. `actions` is the loop's [`menu_actions`] map, kept
    /// between batches.
    ///
    /// # The console is over the menu, and both are over the game
    ///
    /// The `ui` context is pushed while **either** panel has input, so the map
    /// tracks every key through a console that opens over a menu and back — and
    /// so the release of a key held into the console reaches the map, which is
    /// why the loop no longer has to let go of the menu's keys by hand when the
    /// console opens.
    ///
    /// The console is drawn over the menu, so it takes the input: with
    /// `console` set, the pump navigates nothing and every key is
    /// withheld from the game. That is where "the open console claims every key"
    /// lives now, and the keys still reach the map on their way past.
    pub fn new(
        menus: &'a mut crcbl_ui::menu::MenuSet<K>,
        held: &'a mut Vec<crcbl_core::input::KeyCode>,
        actions: &'a mut crate::input::ActionMap,
        showing: bool,
        console: bool,
        dt: f32,
    ) -> Self {
        Self::over_prompt(menus, None, held, actions, showing, console, dt)
    }

    /// [`new`](Self::new), with the loop's confirm prompt over the game's
    /// menu when `prompt` is `Some`.
    ///
    /// The prompt takes every step, accept and commit the game's menu would
    /// have had — it is drawn on top, and a key that walked the panel under it
    /// would move a selection the player cannot see. `showing` is the caller's
    /// to set for either panel.
    pub(super) fn over_prompt(
        menus: &'a mut crcbl_ui::menu::MenuSet<K>,
        prompt: Option<&'a mut crcbl_ui::menu::MenuSet<confirm::Shown>>,
        held: &'a mut Vec<crcbl_core::input::KeyCode>,
        actions: &'a mut crate::input::ActionMap,
        showing: bool,
        console: bool,
        dt: f32,
    ) -> Self {
        let wants = showing || console;
        let pushed = actions.is_context_active(crate::input::ui::CONTEXT);
        let restacked = if wants && !pushed {
            actions.push_context(crate::input::ui::CONTEXT)
        } else if !wants && pushed {
            actions.pop_context(crate::input::ui::CONTEXT)
        } else {
            Ok(())
        };
        restacked.expect("the loop's map declares the ui context and nothing pushes over it");
        actions.begin_tick(dt);
        let mut pump = Self {
            menus,
            prompt,
            held,
            actions,
            showing,
            console,
            activated: None,
            pause: false,
            back: false,
        };
        pump.navigate();
        pump
    }

    /// Offers one pad event, in the order the pad source reported it.
    ///
    /// The pad's half of [`Self::observe`], on the same terms: the map's
    /// edges are cleared first, so every press in a batch is a step of its
    /// own, and the menu moves on what the `ui` actions did. **Nothing is
    /// claimed** — the event goes to the game as well, see
    /// [`HostedGame::gamepad_event`] — because a snapshot is a level for the
    /// whole pad and there is no single key in it to withhold.
    pub fn observe_pad(&mut self, event: &crate::input::GamepadEvent) {
        self.actions.begin_tick(0.0);
        self.actions.gamepad_event(event);
        self.pause |= self.actions.just_pressed(menu::PAUSE_ACTION);
        self.navigate();
    }

    /// Offers one event, and returns the key the game should be told about.
    ///
    /// `None` for anything that was not a key, or that the menu claimed.
    ///
    /// # A release the menu claims still reaches the game when the press did
    ///
    /// The held list is the keys the *game* has been told are down, so a menu
    /// key pressed before the menu opened is on it — and its release is
    /// forwarded even though the menu is claiming that key. Swallowing it
    /// leaves the game holding the key for good: level up with Down held, pick
    /// an upgrade, and the wizard keeps walking south with nothing pressed.
    ///
    /// The other direction has no such repair. A press the menu claimed never
    /// reaches the game, so it does not go on the list either, and its release
    /// is dropped like the press was — the game only ever sees matched pairs.
    pub fn observe(
        &mut self,
        event: &crcbl_shell::ShellEvent,
    ) -> Option<(crcbl_core::input::KeyCode, bool)> {
        let crcbl_shell::ShellEvent::Key {
            key_code: Some(code),
            state,
            repeat,
            ..
        } = event
        else {
            return None;
        };
        let code = *code;
        let pressed = matches!(state, crcbl_shell::ButtonState::Pressed);

        // The sideways keys are claimed only over a slider or a cycler row,
        // where the rest of the `ui` context's keys are claimed whenever a
        // panel is up. The asymmetry is what the games are already bound to:
        // `apps/asteroids` turns with Left and Right, and a menu that took them
        // from every panel would swallow the turn key of a game whose pause
        // menu is a list of buttons — which is every menu in this workspace
        // but one. A value row under the highlight is the case where the
        // player is aiming at the panel. Decided before the key moves anything.
        // The console is drawn over the menu and claims the lot: a game that
        // saw the letters being typed into the field would be played by the
        // console. Everything below still runs, so the map hears the key.
        let value_row = match &self.prompt {
            Some(prompt) => prompt.slider_highlighted() || prompt.cycler_highlighted(),
            None => self.menus.slider_highlighted() || self.menus.cycler_highlighted(),
        };
        let claimed = self.console
            || (self.showing
                && menu::menu_binds(self.actions, code)
                && (!menu::moves_sideways(self.actions, code) || value_row));

        // Fed whether or not the menu claims it, so the map knows every key
        // that is down when the context is next pushed — which is what
        // withholding one needs. A sideways key over a button row reaches the
        // map and the game both, and moves nothing on the panel.
        //
        // A press the shell does not mark as a repeat is a new press even if
        // the map still holds the key — a release it never delivered, or a
        // scripted tap with no release between — so the map is told the key
        // came up first, and a step or an accept fires for it as it always
        // did. The release lands before the edges are cleared, so it commits
        // nothing; and a key the platform really is holding arrives as
        // repeats, which stay withheld.
        if pressed && !repeat {
            self.actions.key_event(code, false);
        }
        self.actions.begin_tick(0.0);
        self.actions.key_event(code, pressed);
        self.navigate();

        if pressed {
            if claimed {
                return None;
            }
            if !self.held.contains(&code) {
                self.held.push(code);
            }
            return Some((code, true));
        }

        let was_held = self.held.contains(&code);
        self.held.retain(|key| *key != code);
        (!claimed || was_held).then_some((code, false))
    }

    /// Moves the menu on what the map's `ui` actions did since its edges were
    /// last cleared.
    ///
    /// **Nothing at all while the console is up.** The panel is drawn over the
    /// menu and owns the input, so a line typed at it must not also walk the
    /// selection of the panel behind it. The map is still fed — see
    /// [`MenuPump::new`] — so the edges this frame drops are edges the map
    /// itself has seen come and go.
    fn navigate(&mut self) {
        if self.console {
            return;
        }
        let nav = crate::ui_nav::nav_input(self.actions);
        let commit = self.actions.just_released(crate::input::ui::ACCEPT);
        let activated = match self.prompt.as_deref_mut() {
            Some(prompt) => steer(prompt, &nav, commit),
            None => steer(self.menus, &nav, commit),
        };
        self.back |= nav.back;
        if commit {
            self.activated = activated;
        }
    }
}

/// One batch's navigation, applied to `menus`: the step, the press and — when
/// `commit` — the activation, whose id is the answer.
///
/// Generic so the game's menu and the loop's confirm prompt take the same
/// moves from the same keys.
fn steer<K: Copy + Eq>(
    menus: &mut crcbl_ui::menu::MenuSet<K>,
    nav: &crcbl_ui::tree::NavInput,
    commit: bool,
) -> Option<crcbl_ui::WidgetId> {
    match nav.direction {
        Some(crcbl_ui::tree::Direction::Up) => menus.select_previous(),
        Some(crcbl_ui::tree::Direction::Down) => menus.select_next(),
        // The return value is "a handle moved", which is a fact about the
        // end of the groove rather than about the key: the key is claimed
        // either way, or a player holding Right at the top of a slider
        // would start driving the game behind the panel. One of the two
        // nudges is always a no-op, since a row is one kind.
        Some(crcbl_ui::tree::Direction::Left) => {
            menus.nudge_slider(false);
            menus.nudge_cycler(false);
        }
        Some(crcbl_ui::tree::Direction::Right) => {
            menus.nudge_slider(true);
            menus.nudge_cycler(true);
        }
        None => {}
    }
    if nav.accept {
        menus.press(true);
    }
    if commit { menus.activate() } else { None }
}
