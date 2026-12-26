//! What the engine hosts: the hosted-game trait, the loop's config and the report it leaves.

use super::*;

/// What one frame tells the game about the frame around it.
///
/// Passed rather than queried because every one of them is the loop's own
/// bookkeeping: a game that read them back would be reading its host's fields.
///
/// # Two clocks, and they are not interchangeable
///
/// [`ticks`](Self::ticks) and [`tick_dt`](Self::tick_dt) are the **simulation**
/// clock, which a paused frame stops: `ticks` is zero and nothing derived from
/// the pair moves. [`render_dt`](Self::render_dt) is the **wall** clock, which
/// a paused frame does not stop. Anything that must keep happening while a
/// panel is up is stepped on the second one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameInfo {
    /// Whether the simulation is stopped — see [`Loop::is_paused`].
    pub paused: bool,
    /// How many ticks **this** frame ran, which is zero while paused and can be
    /// more than one after a long frame. An animation stepped on the simulation
    /// clock advances by this, not by one.
    pub ticks: u64,
    /// How far the render sits between the last tick and the next, in `0..1`.
    pub alpha: f32,
    /// One tick's duration, in seconds.
    ///
    /// `f64` because that is what [`crcbl_core::FrameClock`] reports and
    /// narrowing it here would be the engine deciding a precision on the game's
    /// behalf.
    pub tick_dt: f64,
    /// Wall-clock time this frame covers, straight from
    /// [`crcbl_core::FrameClock::render_dt`].
    ///
    /// [`Duration`] for the same reason [`tick_dt`](Self::tick_dt) is `f64`:
    /// that is the shape the clock keeps it in, and it is the only lossless
    /// one. The clock's two narrowings are named — `render_dt_secs` is `f32`,
    /// `Duration::as_secs_f64` is `f64` — and choosing between them is the
    /// game's call, not the engine's.
    ///
    /// **This advances on every frame, a paused one included.** That is the
    /// whole of what makes it different from the pair above: `run_ticks` throws
    /// a paused frame's ticks away, so a timer stepped on the simulation stops
    /// dead the moment [`PAUSE_KEY`] is pressed. Anything driven by the wall
    /// clock rather than by the simulation — a document the application
    /// re-reads when it changes on disk, an animation on the pause panel itself
    /// — has to be stepped on this.
    ///
    /// The failure it exists to fix: `apps/viewer` polled its re-export watch
    /// from [`HostedGame::tick`], so an artist who re-exported from Blender
    /// with the pause panel up saw nothing happen until they closed it.
    pub render_dt: Duration,
}

/// The shared half of what a run reports.
///
/// Every sample's `Summary` carries this as one `run` field and adds its own
/// two or three beside it, so a field added here reaches every sample without
/// touching one struct per sample. [`HostedGame::summary`] receives this and
/// returns the whole thing, so the game keeps a summary type of its own rather
/// than the engine growing a `score: Option<u32>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunSummary {
    /// Which shell backend the run actually opened.
    pub backend: crcbl_shell::ShellBackend,
    /// Presented frames.
    pub frames: u64,
    /// Simulation ticks.
    pub ticks: u64,
    /// Shell events observed, start-up included.
    pub events: u64,
    /// The swapchain's extent when the run ended.
    pub extent: (u32, u32),
    /// Why the loop stopped.
    pub exit: ExitReason,
    /// Whether the simulation was stopped when the run ended.
    pub paused: bool,
    /// The mode the window system actually had the window in, **not** the one
    /// the run last asked for. A summary that reported the request would say
    /// "borderless" for every compositor that refused.
    pub mode: DisplayMode,
}

/// The game a [`Loop`] hosts.
///
/// The engine owns the frame; this is everything in one that was ever a
/// particular game's. It is deliberately small — a tick, a key, a menu, a draw
/// — because everything a sample's `frame()` did *around* those turned out to
/// be the same in all five.
///
/// # Not [`crcbl_ecs::GameModule`]
///
/// That one is the **simulation** the server hosts: systems on a `World`,
/// stepped on the tick, and the thing a wasm binding will one day have to
/// reproduce bit for bit. This one is the **presentation** the loop hosts:
/// which menu is on screen, what a button does, what goes in the draw list. A
/// game implements both, and they are hosted by different things for different
/// reasons.
///
/// # A hosted game never owns engine resources
///
/// Every method that needs the GPU is handed `&mut Self::Gpu` for the call.
/// There is no field here holding a device, a window or a shell, so "who tears
/// this down" has one answer: the loop, in [`Loop::finish`].
pub trait HostedGame: Sized {
    /// This game's own failures. The loop's are [`LoopError`]'s other variants.
    type Error: core::fmt::Display;
    /// This game's GPU bundle.
    type Gpu: GameGpu;
    /// The key naming which menu a frame shows.
    type MenuKind: Copy + Eq;
    /// The `G` in [`MenuAction`] — what only this game's menus do.
    type MenuAction;
    /// What a finished run reports, built from [`RunSummary`].
    type Summary;

    /// This game's name, for the engine's own log lines.
    const NAME: &'static str;

    /// This game's menus, with nothing shown.
    ///
    /// Their widget ids must start at [`FIRST_GAME_ID`] for anything the loop
    /// does not own; [`MenuAction::id`] is what enforces that.
    fn menus() -> crcbl_ui::menu::MenuSet<Self::MenuKind>;

    /// One fixed-timestep step. Called zero or more times per frame, never
    /// while paused.
    fn tick(&mut self, gpu: &mut Self::Gpu, tick_dt: f64);

    /// A key the menu did not claim.
    fn key_event(&mut self, key: crcbl_core::input::KeyCode, pressed: bool);

    /// The pointer, once the menu has had its turn — see [`PointerUpdate`].
    ///
    /// Called only on a frame where the pointer did something — and once more
    /// on a frame that lost focus while the button was down, which is a release
    /// no platform sends and the loop owes. A game that binds no pointer input
    /// never overrides this, exactly as it never overrides
    /// [`debug_sections`](Self::debug_sections): the empty body is what "this
    /// game is played with the keyboard" looks like, and it is a statement
    /// about the game rather than a check that passes by doing nothing.
    ///
    /// **A menu on screen owns the button.** A press over one fires the widget
    /// under it and is not delivered here, or a tap on `TRY AGAIN` would both
    /// restart the run and flap. The *position* is delivered either way — a
    /// place is not a command, and a paddle that stopped following the finger
    /// while a panel was up would be a paddle the player cannot line up before
    /// serving.
    fn pointer_event(&mut self, pointer: PointerUpdate) {
        let _ = pointer;
    }

    /// A pointer button that is **not** the primary one, once per edge the
    /// shell reported — `true` for a press.
    ///
    /// Shaped like [`key_event`](Self::key_event) rather than like
    /// [`pointer_event`](Self::pointer_event), because for a hosted game that is
    /// what these are: a right-click is a binding, not a place. The position is
    /// the pointer's and arrives through `pointer_event` on the same frame.
    ///
    /// **The primary button is not delivered here.** It is the one a menu
    /// arbitrates — a press over a panel fires the widget under it and never
    /// reaches the game — and that arbitration is expressed as
    /// [`PointerUpdate::pressed`] and [`released`](PointerUpdate::released). The
    /// others no menu claims, so they arrive whether or not a panel is on
    /// screen; an application that wants a panel to be modal to them has to say
    /// so itself.
    ///
    /// **A button held when the window loses focus is released here**, the way
    /// [`key_event`](Self::key_event)'s keys are and for the same reason: no
    /// platform sends that edge, and a drag that survived an alt-tab would
    /// resume from wherever the pointer came back.
    ///
    /// The empty default is the honest answer for the games played with one
    /// button, in the same way [`pointer_event`](Self::pointer_event)'s is:
    /// nothing is verified by this method and nothing reads a value back out of
    /// it, so a game that never overrides it is a game with nothing bound to the
    /// wheel click — a complete statement, not a skipped check.
    fn button_event(&mut self, button: crcbl_core::input::PointerButton, pressed: bool) {
        let _ = (button, pressed);
    }

    /// One scroll, once per event the shell reported.
    ///
    /// **Not summed over the frame**, unlike [`PointerUpdate::motion`].
    /// [`ScrollDelta`](crcbl_core::input::ScrollDelta) keeps detents and pixels
    /// apart on purpose and leaves the conversion between them to the
    /// application, so an engine that added a batch up would be choosing that
    /// policy for every caller. See [`Pending::scrolls`].
    ///
    /// Delivered whether or not a menu is on screen, for the reason
    /// [`button_event`](Self::button_event) is: nothing in the loop's own UI
    /// scrolls, so there is nothing for it to arbitrate against.
    ///
    /// The empty default carries the same argument as
    /// [`button_event`](Self::button_event)'s — most games have no wheel binding
    /// at all, and saying so by not overriding this is a statement about the
    /// game rather than a check that passes by doing nothing.
    fn wheel_event(&mut self, delta: crcbl_core::input::ScrollDelta) {
        let _ = delta;
    }

    /// One finger, once per event the shell reported — see [`TouchUpdate`].
    ///
    /// Called for **every** contact, including the primary one that also arrives
    /// through [`pointer_event`](Self::pointer_event): a game plays with one
    /// finger through the pointer without overriding this, and a game that wants
    /// two fingers overrides it and ignores the pointer.
    /// [`ShellEvent::Touch`] says why the two
    /// streams overlap.
    ///
    /// **A menu on screen does not claim contacts**, which is the one place this
    /// differs from the pointer. A menu is hit-tested against a position the
    /// loop knows about; an on-screen stick is the *game's* widget, laid out by
    /// the game, and the loop cannot tell a contact that landed on one from a
    /// contact that landed on a panel. Handing the game fewer contacts than the
    /// screen has would take the decision away from the only code that can make
    /// it — so the button is claimed on the pointer stream, where the loop
    /// knows what it is claiming, and contacts are delivered whole.
    ///
    /// The empty default is the honest answer for a game played with a
    /// keyboard and one finger, the same way
    /// [`debug_sections`](Self::debug_sections)'s is: nothing is verified by
    /// this method, and a game that never overrides it is a game with no
    /// on-screen controls.
    fn touch_event(&mut self, touch: TouchUpdate) {
        let _ = touch;
    }

    /// A file was dropped on the window, once per file.
    ///
    /// A multi-file drop is several [`ShellEvent::DroppedFile`]s and this is
    /// called once for each, in the order the shell reported them. Only a
    /// window created with
    /// [`WindowDesc::accept_drops`](crcbl_shell::WindowDesc::accept_drops)
    /// receives any, and only on Wayland, Win32 and AppKit: X11 emits no drop
    /// event, because XDND is unimplemented there — see
    /// `crates/crcbl-shell/src/x11/mod.rs`.
    ///
    /// **The path comes from another process**, so it is not guaranteed to
    /// exist or to be readable; checking is the game's job, which is what
    /// [`ShellEvent::DroppedFile`] says of it.
    ///
    /// **No GPU here**, for [`key_event`](Self::key_event)'s reason: this is
    /// the input half of the frame, and the device is reachable only from
    /// [`tick`](Self::tick) and [`draw`](Self::draw). A game that opens the
    /// file records the path and reads it on the next `draw` — which is what
    /// `apps/viewer` does with the document dropped on its window.
    ///
    /// The empty default carries [`touch_event`](Self::touch_event)'s
    /// argument: nothing is verified by this method, and a game that never
    /// overrides it is a game whose window accepts no drops.
    fn dropped_file(&mut self, path: &Path) {
        let _ = path;
    }

    /// Text the keyboard layout or an input method committed, once per
    /// [`ShellEvent::TextCommit`], in the order the shell reported them.
    ///
    /// **The only way a game can take typed text.** [`key_event`](Self::key_event)
    /// carries key codes, and a field rebuilt from them could type neither a
    /// character the layout puts behind a modifier (a `:` on most of them) nor
    /// a language whose letters are not on the keys — which is why the
    /// console's own field reads commits too. The key a character came from
    /// still arrives through `key_event`, so a game that edits text with keys
    /// (Backspace) reads those there.
    ///
    /// **Not while the console is open**: its field is what the player is
    /// typing into, and a commit handed to both would type every character
    /// twice. The character the console key itself commits is never delivered
    /// either — it is swallowed before anything sees it. A menu on screen does
    /// not claim text, since no menu row takes any.
    ///
    /// The empty default carries [`touch_event`](Self::touch_event)'s
    /// argument: nothing is verified by this method, and a game that never
    /// overrides it is a game with no text field.
    fn text_event(&mut self, text: &str) {
        let _ = text;
    }

    /// One pad event, once per event the loop's [`PadSource`] reported, in
    /// its order — see [`crate::input::GamepadEvent`] for what each means.
    ///
    /// Polled once a frame, after the shell's events and before the frame's
    /// ticks, so it arrives in the same phase [`key_event`](Self::key_event)'s
    /// keys do. A headless run has no source and never calls this; see
    /// [`pads`] for which targets have one. **Nothing arrives while the window
    /// is unfocused**: a pad reports regardless of focus, and a player who
    /// switched away is not playing, so those events are polled and dropped,
    /// for the menus as well as the game.
    ///
    /// **A menu's buttons are withheld while a panel has input**, as a menu's
    /// keys are. A button the `ui` context binds (the table in
    /// [`crate::input::ui`]), pressed while the loop's menu or console has input, is
    /// cleared from the snapshot this hook is handed until it is released —
    /// so South accepting `RESUME` does not also reach the game, before or
    /// after the panel closes. A button already down for the game when the
    /// panel opened stays down until it is let go. The sticks, the triggers
    /// and every other button reach the game as they are, and so does
    /// [`PAUSE_BUTTON`], which the `ui` context does not bind.
    ///
    /// **The loop does not feed [`actions`](Self::actions)' map itself**, for
    /// the reason it never feeds it a key: the map is the game's, and edges
    /// are per tick, so only the game knows where
    /// [`begin_tick`](crate::input::ActionMap::begin_tick) falls. A game
    /// feeding these into that map does it here, the way its `key_event`
    /// feeds keys; the loop still releases the map on focus loss.
    ///
    /// The empty default carries [`touch_event`](Self::touch_event)'s
    /// argument: nothing is verified by this method, and a game that never
    /// overrides it is a game with no pad controls — the loop's own menus
    /// still answer the pad.
    fn gamepad_event(&mut self, event: &crate::input::GamepadEvent) {
        let _ = event;
    }

    /// Whether the game is waiting for the player's next input as data — a
    /// rebind screen listening for the key to put on an action.
    ///
    /// **While it answers `true`, the menu and the pause take nothing.** Every
    /// key goes to [`key_event`](Self::key_event), [`PAUSE_KEY`] and the menu's
    /// own keys included; every pad event goes to
    /// [`gamepad_event`](Self::gamepad_event) with no button withheld, and
    /// [`PAUSE_BUTTON`] does not pause; and a primary press reaches
    /// [`pointer_event`](Self::pointer_event) instead of the panel under it. A
    /// player rebinding an action can only choose an input the screen can
    /// hear, and a screen that could not hear Enter, the arrows or the pad's
    /// face buttons would be offering a short list. Escape is what such a
    /// screen reads as "cancel", which is why it is handed over rather than
    /// pausing.
    ///
    /// What stays the loop's: [`DEBUG_OVERLAY_KEY`], [`FULLSCREEN_KEY`] and
    /// [`CONSOLE_KEY`], and every key while the debug console is open, which
    /// is drawn over the game and takes the keyboard first.
    ///
    /// Asked once a frame **before** the pump, so the answer is last frame's,
    /// the same rule the menu's own claim follows: the input the player is
    /// pressing was pressed at the screen that was showing. The `false`
    /// default is every game without a rebind screen.
    fn captures_input(&self) -> bool {
        false
    }

    /// Where the pointer should be allowed to go, as of this frame.
    ///
    /// **Polled, and reconciled by the loop.** This is asked once a frame and
    /// [`Shell::set_pointer_mode`] is called only when the answer *changes*, so
    /// a game returning the same value every frame costs one call here and no
    /// shell traffic at all. That is what makes the hook declarative: a game
    /// that answers [`Locked`](crcbl_shell::PointerMode::Locked) while a run is
    /// live and [`Free`](crcbl_shell::PointerMode::Free) while its menu is up
    /// has described the whole behaviour without tracking a single transition,
    /// and there is no request queue to drain or edge to lose.
    ///
    /// Asked **after** [`menu_kind`](Self::menu_kind) and before the next
    /// pump, so a frame that opened a panel frees the pointer on that same
    /// frame rather than one later, and the mode is in force for the events the
    /// next frame collects.
    ///
    /// # A lock the shell cannot honour is declined, not attempted
    ///
    /// [`Locked`](crcbl_shell::PointerMode::Locked) needs both halves of
    /// [`ShellCaps::has_mouselook`](crcbl_shell::ShellCaps::has_mouselook), not
    /// just [`PointerMode::required_cap`]:
    /// a backend that locks the pointer and reports no relative motion hides
    /// the cursor and then never turns the camera. The loop checks that before
    /// it asks, leaves the pointer free where either half is missing, and logs
    /// the refusal once rather than once a frame.
    ///
    /// **So a game must not assume it got what it asked for.** What it can rely
    /// on instead is the shape of the frame: under a lock there is no absolute
    /// position, so [`PointerUpdate`] arrives with `at: None` and a `motion` —
    /// see [`PointerUpdate::motion`]. A camera bound to *that* turns only while
    /// the pointer is really captured, which is the difference between a look
    /// and a visible cursor being dragged out of the window onto whatever is
    /// behind it.
    ///
    /// The [`Free`](crcbl_shell::PointerMode::Free) default carries the same
    /// argument as [`pointer_event`](Self::pointer_event)'s empty body: nothing
    /// is verified by this method, and a game that never overrides it is a game
    /// the player keeps their cursor in — which is every game played with a
    /// keyboard, a paddle or a finger.
    fn pointer_mode(&self) -> PointerMode {
        PointerMode::Free
    }

    /// The cursor's shape, or `None` to hide it, as of this frame.
    ///
    /// The second of the two axes [`PointerMode`] is the first of: that one is
    /// about *where the pointer may go*, this one about *what is drawn where it
    /// is*. They are deliberately not one setting — see the module docs on
    /// [`PointerMode`] — and a game sets each without reference to the other. A
    /// shooter that draws its own reticle hides the cursor while leaving the
    /// pointer free; a strategy game confines the pointer to the window and
    /// keeps it perfectly visible.
    ///
    /// **Polled and reconciled exactly like [`Self::pointer_mode`]**: asked
    /// once a frame, and [`Shell::set_cursor`] is called only when the answer
    /// changes, so a game that answers the same value every frame costs one
    /// call here and no shell traffic. The two are asked at the same point in
    /// the frame, after [`menu_kind`](Self::menu_kind), so a frame that opened
    /// a panel can give the cursor back on that frame rather than one later.
    ///
    /// # A lock hides the cursor whether this asks for it or not
    ///
    /// [`PointerMode::Locked`] is a platform's "no pointer here" state and
    /// every backend that has one draws nothing while it holds. So a
    /// first-person game does not need to hide the cursor as well — and if it
    /// does anyway, nothing conflicts: this axis is what the cursor goes back
    /// to when the lock ends.
    ///
    /// # Not every backend can draw every shape
    ///
    /// Hiding works everywhere the engine runs. A *shape* may not: a Wayland
    /// window without `cursor-shape-v1` has no way to name one, and
    /// [`Shell::set_cursor`] there records the request and leaves the compositor
    /// drawing its default. Nothing fails and nothing is logged twice; a game
    /// that needs a particular pointer drawn should draw it itself.
    ///
    /// The visible default is the same argument as
    /// [`pointer_mode`](Self::pointer_mode)'s free one: a game that never
    /// overrides this is a game the player keeps their cursor in.
    fn cursor(&self) -> Option<CursorIcon> {
        Some(CursorIcon::Default)
    }

    /// The game action a widget id names, or `None` for an id this game's menus
    /// do not use. Never asked about a reserved id — see [`FIRST_GAME_ID`].
    fn menu_action(id: crcbl_ui::WidgetId) -> Option<Self::MenuAction>;

    /// Does what a fired menu button of this game's asks for.
    ///
    /// Infallible on purpose: the three actions that can fail — resume,
    /// fullscreen, the debug panel — are the loop's, and a game that reported
    /// an error here would be reporting one for a button press.
    fn apply(&mut self, action: Self::MenuAction);

    /// Which menu this frame shows — and a chance to rebuild one first.
    ///
    /// Called after [`Self::draw`], so it may read whatever that refreshed.
    ///
    /// `menus` is the set [`Self::menus`] built. A game whose panel depends on
    /// live state — horde's level-up offer names three upgrades the simulation
    /// picked this level — replaces that entry here, before the kind it returns
    /// is shown. A game whose menus are fixed ignores the argument.
    fn menu_kind(
        &mut self,
        menus: &mut crcbl_ui::menu::MenuSet<Self::MenuKind>,
        paused: bool,
    ) -> Self::MenuKind;

    /// Hands this frame's state to the GPU and appends this game's UI geometry.
    ///
    /// Called with a cleared `draw_list`, before the menu and the debug overlay
    /// are appended to the same list: the scrim dims the game *including its
    /// HUD*, and the overlay is a developer tool that stays legible on top of
    /// everything.
    fn draw(
        &mut self,
        gpu: &mut Self::Gpu,
        draw_list: &mut crcbl_ui::draw_list::DrawList,
        frame: FrameInfo,
    );

    /// Adds this game's own sections to the debug panel.
    ///
    /// Called once a frame between the loop's own section — frame timing, and
    /// the GPU's pass timings where the device has timestamp queries — and the
    /// panel being drawn, so a game's numbers appear below the engine's.
    ///
    /// **The empty default is not the "opt-in hook that reports success by
    /// doing nothing" shape**: nothing is being verified here, and a game that
    /// adds no section renders a panel with no section of its own, which is a
    /// complete answer rather than a silent skip.
    ///
    /// In practice nearly every sample overrides it — `apps/sandbox` is the one
    /// that does not — because a sample's own numbers are the reason it exists:
    /// `apps/horde` reports how much of its field survived the cull, which is
    /// the number its whole design argument rests on. So the default is what a
    /// game with nothing to say gets, not what most of them use.
    fn debug_sections(&self, panel: &mut crcbl_ui::DebugPanel) {
        let _ = panel;
    }

    /// A frame limit this game's settings screen asked for since the loop
    /// last read it, or `None` on a frame that asked for nothing.
    ///
    /// The loop applies it to its own clock — [`Clock::set_limit`] — on the
    /// frame it is returned, which is what lets a game's pause-menu row
    /// change the fps cap mid-run without holding the loop. `Some` at most
    /// once per change: the loop takes the value, so a row that re-applies
    /// its state every frame does not re-apply the limit every frame.
    ///
    /// The empty default is the honest answer for the games with no settings
    /// screen, in the same way [`debug_sections`](Self::debug_sections) is:
    /// nothing is verified by this method, and a game that forgets to
    /// override it has a row that changes its own state and nothing else.
    fn take_pending_frame_limit(&mut self) -> Option<FrameLimit> {
        None
    }

    /// A settings key this game's screen asked the loop to change since it
    /// last looked — a dotted key and the value — or `None` on a frame that
    /// asked for nothing.
    ///
    /// **For the keys the catalogue marks
    /// [`confirm`](crate::settings::CatalogueKey::confirm)**: a game holds no
    /// window and no swapchain, so a display-mode or present-mode row cannot
    /// apply its own key. The loop applies it through
    /// [`settings::confirm::change`](crate::settings::confirm::change), draws
    /// the prompt, and writes the key to the stack and the file only when the
    /// player keeps it — so a row reads the kept value back off the stack it
    /// shares through [`settings`](Self::settings). A key that is not a
    /// confirm key is written at once, as [`crate::settings::apply`] writes
    /// it. A UI-scale request updates the loop's UI on the next frame, keeping
    /// this frame's layout and hit tests at the scale they started with.
    ///
    /// Taken like [`take_pending_frame_limit`](Self::take_pending_frame_limit),
    /// and the empty default is the answer for every game with no such row.
    fn take_pending_change(&mut self) -> Option<(String, crcbl_console::Value)> {
        None
    }

    /// Whether an on-screen control asked the loop to toggle the pause since it
    /// last looked.
    ///
    /// [`PAUSE_KEY`] is the loop's and never reaches the game, which leaves the
    /// pause unreachable on a device with no keyboard: a phone can start a run
    /// and then cannot stop it, and the pause menu — the only place fullscreen
    /// and the debug panel are tappable — cannot be opened at all. This is the
    /// way back, and it is a *request* rather than a state so that the loop
    /// stays the only thing that knows whether the simulation is running.
    ///
    /// Taken like [`take_pending_frame_limit`](Self::take_pending_frame_limit),
    /// and for the same reason: a control that re-reports its state every frame
    /// would toggle the pause every frame. A frame carrying both this and the
    /// key is **one** toggle, not two — the player asked for the pause once.
    ///
    /// The `false` default is the honest answer for a game with no on-screen
    /// controls, and it is not an opt-in hook reporting success by doing
    /// nothing: a game that never overrides it is a game whose pause is the key,
    /// which is every game that came before touch.
    fn take_pending_pause(&mut self) -> bool {
        false
    }

    /// Steam, lent to the loop to pump once a frame, or `None` — the default,
    /// and every game without Steam. See [`steam`] for what the loop does with
    /// it: the pump, the overlay as a focus loss, and every event handed to
    /// [`steam_event`](Self::steam_event).
    ///
    /// Asked once a frame, so a game that brings Steam up after the first frame
    /// is pumped from then on.
    #[cfg(all(
        feature = "steam",
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "windows", target_os = "macos")
    ))]
    fn steam(&mut self) -> Option<&mut dyn SteamSource> {
        None
    }

    /// One Steam event, in the order the pump decoded them, once a frame after
    /// the shell's events — the overlay's included, after the loop has taken
    /// an opened one as a focus loss.
    ///
    /// The empty default carries [`touch_event`](Self::touch_event)'s
    /// argument: nothing is verified by this method, and a game that lends no
    /// Steam never hears it.
    #[cfg(all(
        feature = "steam",
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "windows", target_os = "macos")
    ))]
    fn steam_event(&mut self, event: &crate::steam::SteamEvent) {
        let _ = event;
    }

    /// Whether something only the game can see took the player's input away
    /// since the loop last looked — an overlay the loop has no source for.
    /// (The Steam overlay is the loop's own, through `HostedGame::steam` —
    /// named, not linked, since the hook exists only with the `steam`
    /// feature.)
    ///
    /// The loop treats `true` exactly as it treats the window losing focus:
    /// every held key, button and contact is released through the path a
    /// player's own release would take, and the game pauses. That is
    /// [`lose_focus`], and unlike [`take_pending_pause`](Self::take_pending_pause)
    /// it is not a toggle — a second report while paused changes nothing, and
    /// resuming stays the player's action.
    ///
    /// Taken once a frame, like the pause request. The `false` default is the
    /// honest answer for a game with no such source: its only focus is the
    /// window's, which the loop already watches.
    fn take_pending_focus_loss(&mut self) -> bool {
        false
    }

    /// Everything this game exposes to the debug console.
    ///
    /// The one seam debug-console decision 2 (`docs/tooling.md`) puts on
    /// a host: a game declares its variables and commands beside the code that
    /// owns them, lists them once in a `console_table()` of its own, and hands
    /// that list over here. [`Loop::new`] gathers it beside the engine's own
    /// tables, so a game's variable is in `help` and reachable by name with no
    /// other wiring at all.
    ///
    /// **A static list rather than a method on `self`**, because the gather
    /// happens once and a [`crcbl_console::Table`] is `&'static` data: a
    /// variable *is* its own storage, so there is nothing per-instance for a
    /// table to close over.
    ///
    /// The empty default carries [`debug_sections`](Self::debug_sections)'
    /// argument: nothing is verified by this method, and a game that never
    /// overrides it is a game that declared no console entries — which is every
    /// game in this workspace today, since the settings keys and the engine's
    /// own commands arrive through the engine's tables rather than through this
    /// one.
    fn console_table() -> crcbl_console::Table {
        crcbl_console::Table::EMPTY
    }

    /// The action map the console's `bind` and `unbind` rebind.
    ///
    /// Debug-console slice 8's second follow-up, recorded in
    /// `docs/tooling.md`. An [`ActionMap`](crate::input::ActionMap) is
    /// the *game's* — the engine
    /// declares no actions and holds no map — so rebinding one needs the game
    /// to hand it over, exactly as
    /// [`take_pending_frame_limit`](Self::take_pending_frame_limit) needs it to
    /// hand over a limit.
    ///
    /// **The default answers `None`**, on [`apply_video`](GameGpu::apply_video)'s
    /// terms: a game with no action map has nothing to rebind, and the loop's
    /// drain says so out loud rather than printing a binding it never made. A
    /// game that keeps one overrides this with a single line.
    ///
    /// The loop also reaches it on focus loss, to
    /// [`release_gamepads`](crate::input::ActionMap::release_gamepads): a
    /// game that feeds pads into a map it does not hand over here releases
    /// them itself.
    fn actions(&mut self) -> Option<&mut crate::input::ActionMap> {
        None
    }

    /// Where a typed set of a `Flags::SIM` console variable goes: this game's
    /// simulation.
    ///
    /// Debug-console decision 9 (`docs/tooling.md`): a variable the
    /// simulation reads changes only on a tick boundary, so the console does
    /// not write it. It checks the line against the variable's kind and hands
    /// `set` here, and the game passes it to whichever simulation it runs —
    /// its own offline world, applying it at the start of its next tick, or a
    /// server's: from a listen host's own console through
    /// [`Host::submit_console_set`](crate::server::Host::submit_console_set),
    /// or over the transport through
    /// [`Client::send_console_set`](crate::client::Client::send_console_set).
    /// The game prints the answer when it comes.
    ///
    /// **The default refuses**, on [`actions`](Self::actions)' terms: a game
    /// that declares no simulation variable has nowhere to send one, and the
    /// loop prints the refusal rather than a set nothing applied.
    ///
    /// # Errors
    ///
    /// A [`Fault`](crcbl_console::Fault) the loop prints, when the set could
    /// not be handed on.
    fn submit_sim_set(&mut self, set: crcbl_console::SimSet) -> Result<(), crcbl_console::Fault> {
        Err(crcbl_console::Fault::new(format!(
            "`{}`: this game runs no simulation that takes console variables — \
             `HostedGame::submit_sim_set` is the seam",
            set.name()
        )))
    }

    /// This game's one save path: builds its payload and writes it where
    /// `request` names, through a [`SaveDesk`](crate::save::SaveDesk) — see
    /// [`crate::save`].
    ///
    /// **Every trigger lands here.** The loop calls it for the console's
    /// `save`, printing what it answers; the game calls it itself for its own
    /// key or button, its autosave and its close, where each arises, so a
    /// save asked for on a tick writes that tick's state. A game with a
    /// dedicated server points the server's console at the same writer.
    ///
    /// **The default refuses** with
    /// [`SaveFailure::Unsupported`](crate::save::SaveFailure::Unsupported), on
    /// [`submit_sim_set`](Self::submit_sim_set)'s terms: a game that keeps no
    /// save has nothing to write, and the console says so rather than
    /// reporting a save nothing took.
    ///
    /// # Errors
    ///
    /// A [`SaveFailure`](crate::save::SaveFailure) naming why nothing was
    /// written: this game takes no saves, keeps them nowhere, will not save
    /// now, or the write failed.
    fn save(
        &mut self,
        request: crate::save::SaveRequest,
    ) -> Result<crate::save::Saved, crate::save::SaveFailure> {
        let _ = request;
        Err(crate::save::SaveFailure::Unsupported)
    }

    /// The settings this game edits, for the console to edit the same ones.
    ///
    /// **A run has one settings file, so it has one stack.** A game with a
    /// settings screen reads keys, writes them and saves them; so does the
    /// debug console. Given a copy each, a key set on the screen is not what
    /// the console prints and whichever of the two saves last wins — which is
    /// what this seam exists to stop. A game that hands its stack over here has
    /// the console's `music_volume` and its own fader on one key in one file.
    ///
    /// [`SharedSettings`](crate::settings::SharedSettings) rather than a
    /// borrow, for [`Deferred`](crate::settings::Deferred)'s reason: the
    /// console's host reaches a binding as `&mut dyn Any` and can hold nothing
    /// borrowed. That type's docs are where the rest of the argument is.
    ///
    /// **Asked once, by [`Loop::new`]**, so the stack a game hands over is the
    /// one the console has for the whole run. A game that swaps its stack
    /// afterwards has two again, and nothing here can tell.
    ///
    /// The `None` default carries [`actions`](Self::actions)' argument: a game
    /// with no settings screen edits no keys, so there is nothing of its own
    /// for the console to share and the loop opens the run's own stack. That is
    /// every sample in this workspace but `apps/options`, and none of them
    /// writes a line to say so.
    fn settings(&self) -> Option<crate::settings::SharedSettings> {
        None
    }

    /// Move one `[engine.audio]` bus's gain on the mixer this game plays
    /// through.
    ///
    /// Debug-console slice 5's one open seam (`docs/tooling.md`), and
    /// [`actions`](Self::actions)' shape for
    /// [`Deferred`](crate::settings::Deferred)'s reason: a console write reaches
    /// its host as `&mut dyn Any` and cannot hold a borrow of the mixer, so it
    /// records the gain and `Loop::drain_console` hands it here, where the
    /// game is. A mixer **is** the game's — the engine builds none and
    /// [`SettingsSource::apply_audio_gains`] is a game calling it — so this is
    /// the only way the loop can reach one.
    ///
    /// A gain is linear and in `0..=1`; [`Mixer::set_bus_gain`](crcbl_audio::mixer::Mixer::set_bus_gain)
    /// clamps and is what an override forwards to.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::settings::Unsupported) where this game holds no
    /// mixer, which is what the default answers. It is a refusal rather than a
    /// silent `Ok` on purpose: the loop prints the refusal and names this seam,
    /// so a game that never overrode it says so instead of reporting a gain it
    /// never applied.
    fn set_bus_gain(
        &mut self,
        bus: crcbl_audio::mixer::Bus,
        gain: f32,
    ) -> Result<(), crate::settings::Unsupported> {
        let _ = (bus, gain);
        Err(crate::settings::Unsupported)
    }

    /// The run is ending, for `exit`: this game's last chance to act on its
    /// own state — a save on close is what it is for.
    ///
    /// Called once, by [`Loop::finish`], on every way a run ends — a close, a
    /// budget, a typed `quit`, a failed frame — before
    /// [`summary`](Self::summary) and before the GPU and the window are
    /// released, so the window is still the game's while it runs. A page closing
    /// reaches it through `pagehide`, whose storage drain runs after this
    /// returns, so a write queued here reaches the disk. Which reasons are worth acting on is
    /// the game's call: a run stopped by its frame budget was told when to
    /// stop, and one stopped by a failed frame may not be the run it was.
    ///
    /// It cannot hold the close: the loop has already accepted it. A failure
    /// in here is the game's to log, and teardown goes on regardless.
    ///
    /// The empty default carries [`debug_sections`](Self::debug_sections)'
    /// argument: nothing is verified by this method, and a game that keeps
    /// nothing between runs has nothing to do on the way out.
    fn exiting(&mut self, exit: ExitReason) {
        let _ = exit;
    }

    /// Adds this game's own fields to the run's shared ones.
    fn summary(&self, run: RunSummary) -> Self::Summary;

    /// Logs the one line a finished run is worth.
    ///
    /// Which numbers those are is the only thing that ever differed between the
    /// samples' browser entry points: breakout has a score, horde a time
    /// survived and a kill count, and no shared shape covers both without
    /// inventing a summary type neither wanted.
    fn log_summary(summary: &Self::Summary);
}

/// The parts of a loop that come from the command line rather than the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopConfig {
    /// The fixed timestep, in hertz.
    pub tick_hz: u32,
    /// Stop after this many **presented** frames — see [`FrameBudget`].
    pub frames: Option<u64>,
    /// Whether the debug panel starts visible.
    pub debug_overlay: bool,
    /// Whether to idle between frames. False for a headless run, which has no
    /// compositor to wait on and would otherwise sleep through its budget.
    pub windowed: bool,
    /// The most frames a second the loop will run.
    ///
    /// Applied to [`Booted::clock_source`] by [`Loop::new`], and a no-op on the
    /// manual clock a headless run gets — see [`Clock::set_limit`]. A game that
    /// exposes this as a user setting calls that method on
    /// [`Loop::clock_source_mut`] when the setting changes; this is only the
    /// value the run starts at.
    ///
    /// **Held under the player's `[engine.video] frame_limit` first**, off
    /// [`GameGpu::video`], so this is what the game asks for rather than what
    /// the loop runs at. A player who capped the rate lower keeps their cap and
    /// one who wrote nothing changes nothing; see [`FrameLimit::clamped_to`].
    pub limit: FrameLimit,
    /// Console lines [`Loop::new`] runs before the first frame, after the
    /// player's `autoexec.cfg` — [`Common::exec`](crate::args::Common::exec),
    /// which says why they exist.
    ///
    /// Run whatever this run's [`SettingsSource`] is, headless included: the
    /// autoexec is gated on a settings file because nobody asked for it, and
    /// these were asked for by name. A browser build has no command line and
    /// passes none.
    pub exec: Vec<String>,
}
