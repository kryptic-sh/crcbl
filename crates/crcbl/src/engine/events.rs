//! One pump batch of shell events, its contacts, and the keys the loop reserves.

use super::*;

// ---------------------------------------------------------------------------
// Event sink
// ---------------------------------------------------------------------------

/// What one [`Shell::pump`] batch asked the loop to do.
///
/// Recorded rather than acted on inline because the sink borrows this mutably
/// while `shell` is borrowed mutably too — which is exactly why replies
/// (`reply_close_request`, `resize`) happen after the pump returns.
/// # What it folds, and what it leaves
///
/// Everything the *loop* acts on rather than the game: the window's own
/// business, the whole of the pointer, focus loss, and the three keys below that
/// are the engine's. Whatever is left — the game's keys — the caller matches on
/// itself, which is why [`observe`](Self::observe) reports whether it took the
/// event.
///
/// "The whole of the pointer" is meant literally, and it did not used to be:
/// every button but the primary one and every scroll fell through to the caller,
/// so a hosted game could not be given them at all. They are folded here now —
/// [`buttons`](Self::buttons), [`scrolls`](Self::scrolls) and
/// [`motion`](Self::motion) — which is what lets a tool application take the
/// engine's frame instead of writing one.
///
/// The pointer half was byte-for-byte identical in all four samples before it
/// moved here, and it is not trivial code: it carries the last position across
/// frames because motion and buttons arrive as separate events and a click
/// carries a position only on some backends.
///
/// # Not `Copy`, because of the three lists
///
/// The pointer's position collapses to one value and its primary button to two
/// flags — a batch with five moves in it has moved the pointer once. Contacts,
/// non-primary buttons and scrolls do not: two fingers are two independent
/// gestures, and a batch that lands one finger and lifts another has two facts
/// in it that no fixed set of fields can hold. So the batch keeps lists, and the
/// type is `Clone` rather than `Copy`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pending {
    /// Events observed, of every kind.
    pub count: u64,
    /// The most recent size the window reported.
    pub resized: Option<PhysicalSize>,
    /// The window system asked the window to close.
    pub close_requested: bool,
    /// The window went away without asking.
    pub destroyed: bool,
    /// The window lost focus during this batch.
    ///
    /// Not a key event and never will be: the releases for whatever was held
    /// are exactly what no platform sends, which is the obligation
    /// [`ShellEvent::Focus`] documents and a loop discharges by releasing every
    /// key it forwarded.
    pub focus_lost: bool,
    /// Whether the window has focus as of the last [`ShellEvent::Focus`] in
    /// this batch, or `None` for a batch with none.
    pub focus: Option<bool>,
    /// Where the pointer is, in framebuffer pixels, or `None` if it is outside
    /// the window.
    ///
    /// Starts at whatever [`Pending::carrying`] was given, because a batch with
    /// no motion event in it has not moved the pointer.
    pub pointer: Option<glam::Vec2>,
    /// How far the pointer travelled during this batch, in framebuffer pixels,
    /// Y down — or `None` on a batch it did not move.
    ///
    /// **Not the difference of [`pointer`](Self::pointer) across the frame**,
    /// and the distinction is the whole reason the field exists.
    /// [`ShellEvent::PointerMotion`] carries an unaccelerated `raw_delta`
    /// wherever the backend has one, and its own documentation says a camera
    /// must use it: an absolute position is clamped at the edge of the display
    /// and has pointer acceleration already applied, so a look or an orbit
    /// driven by differencing positions stops working exactly when the cursor
    /// runs out of screen. Under [`PointerMode::Locked`] there is no absolute
    /// position at all and this is the only signal there is.
    ///
    /// Where the backend reports no `raw_delta` — the browser's, which does not
    /// set
    /// [`RAW_POINTER_MOTION`](crcbl_shell::ShellCaps::RAW_POINTER_MOTION) —
    /// successive positions are differenced instead, because a drag that
    /// silently did nothing there would be worse than an accelerated one.
    ///
    /// **Summed over the batch, not per event**, which is the one place this
    /// differs from [`scrolls`](Self::scrolls): two motions in a frame are one
    /// movement of the hand, and pixels in one space add.
    pub motion: Option<glam::Vec2>,
    /// The primary pointer button went down during this batch.
    pub pointer_pressed: bool,
    /// …and came up.
    ///
    /// Both can be true for one batch — a click that begins and ends inside a
    /// single pump — which is why they are two flags and not one state.
    pub pointer_released: bool,
    /// Every contact this batch carried, in the order the shell reported them.
    ///
    /// **Not collapsed per contact**, which is the difference between this and
    /// the pointer fields above: a finger that lands and lifts inside one pump
    /// is a tap, and a batch that kept only each contact's latest state would
    /// report a finger that was never down. On a phone that is every tap, since
    /// the press and the release of a real one arrive in the same frame.
    ///
    /// Positions are framebuffer pixels, like [`pointer`](Self::pointer). The
    /// game is handed them normalised — see [`TouchUpdate`].
    ///
    /// Empty on every backend but the web and Win32 ones today: contacts arrive
    /// only where [`ShellCaps::TOUCH`](crcbl_shell::ShellCaps::TOUCH) is set.
    pub touches: Vec<TouchContact>,
    /// Every **non-primary** pointer button edge this batch carried, in the
    /// order the shell reported them, `true` for a press.
    ///
    /// The primary button is not here: it is
    /// [`pointer_pressed`](Self::pointer_pressed) and
    /// [`pointer_released`](Self::pointer_released), because it is the one a
    /// menu arbitrates and a menu needs the button as a *level* it can re-read
    /// against this frame's layout. Nothing arbitrates the others, so they are
    /// delivered whole — which also means a middle click faster than a frame
    /// keeps both of its edges instead of collapsing into one flag.
    pub buttons: Vec<(crcbl_core::input::PointerButton, bool)>,
    /// Every scroll this batch carried, in the order the shell reported them.
    ///
    /// **Never merged**, and not because merging would be hard.
    /// [`ScrollDelta`](crcbl_core::input::ScrollDelta) deliberately keeps
    /// detents and pixels apart and says the conversion between them is the
    /// application's policy — one wheel notch is a browser's 53 pixels here and
    /// something else elsewhere — so an engine that summed a batch would have
    /// to pick that number on every application's behalf. Appended for the same
    /// reason [`touches`](Self::touches) is: the loop has nothing to say about
    /// what is in here.
    pub scrolls: Vec<crcbl_core::input::ScrollDelta>,
    /// Every file dropped on the window during this batch, in the order the
    /// shell reported them.
    ///
    /// **Appended, never collapsed**, for [`touches`](Self::touches)' reason: a
    /// multi-file drop is one [`ShellEvent::DroppedFile`] per file, and a batch
    /// that kept only the last would throw away the rest of what was dropped.
    ///
    /// Empty unless the window was created with
    /// [`accept_drops`](crcbl_shell::WindowDesc::accept_drops), and empty on
    /// X11 even then: that backend emits no drop event at all, because XDND is
    /// unimplemented there — see `crates/crcbl-shell/src/x11/mod.rs`.
    pub dropped: Vec<PathBuf>,
    /// [`DEBUG_OVERLAY_KEY`] was pressed, and it was a real press.
    pub toggle_debug_overlay: bool,
    /// [`PAUSE_KEY`] was pressed.
    pub toggle_pause: bool,
    /// [`PAUSE_KEY`] is the game's for this batch rather than the loop's: set
    /// before the pump while the game is capturing input
    /// ([`HostedGame::captures_input`]), so [`observe`](Self::observe) hands
    /// Escape on as a key instead of folding it into
    /// [`toggle_pause`](Self::toggle_pause).
    pub pause_key_is_games: bool,
    /// [`FULLSCREEN_KEY`] was pressed.
    pub toggle_fullscreen: bool,
    /// [`CONSOLE_KEY`] was pressed without `Ctrl` or `Meta` held.
    ///
    /// **The modifier check is here rather than at the console**, because it is
    /// what decides whether the key is the loop's at all: a `Ctrl`-backquote is
    /// not claimed, so it goes on to the game and to the page like any other
    /// key.
    pub toggle_console: bool,
}

/// One contact event, as a batch saw it.
///
/// The shell's [`ShellEvent::Touch`] with the
/// window and the device dropped and the position in framebuffer pixels — the
/// same reduction [`Pending::pointer`] is. [`TouchUpdate`] is the same fact once
/// the loop has normalised it for the game; the two are separate types so that a
/// position cannot cross between the spaces without being converted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchContact {
    /// Which finger. Unique among the contacts that are down together, and
    /// reused after one ends — see
    /// [`ContactId`](crcbl_core::input::ContactId).
    pub contact: crcbl_core::input::ContactId,
    /// What it just did.
    pub phase: crcbl_core::input::TouchPhase,
    /// Where it is, in framebuffer pixels.
    pub at: glam::Vec2,
}

/// Whether [`Pending::observe`] took an event, or left it for the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handled {
    /// The loop's own. The game must not see it.
    ///
    /// A reserved key recorded into a tick's input would change what a seeded,
    /// scripted run replays.
    Loop,
    /// Not the loop's. The caller decides what it means.
    Game,
}

impl Pending {
    /// An empty batch that remembers where the pointer was left.
    ///
    /// A frame whose pump delivers no pointer event must not forget the cursor:
    /// starting from [`Default`] would put every menu's hover state at "no
    /// pointer" on any frame the mouse did not move.
    ///
    /// Nothing is carried for touch: a contact that did not move this batch has
    /// no event in it, and a finger's position between events is the game's to
    /// remember — it knows which of its own controls that finger grabbed, and
    /// the loop does not.
    #[must_use]
    pub fn carrying(pointer: Option<glam::Vec2>) -> Self {
        Self {
            pointer,
            ..Self::default()
        }
    }

    /// Folds one event in, and says whether the loop claimed it.
    pub fn observe(&mut self, event: &ShellEvent) -> Handled {
        self.count += 1;
        log::debug!("shell event: {event:?}");

        let position = |point: Option<crcbl_shell::PhysicalPoint>| {
            point.map(|point| glam::Vec2::new(point.x as f32, point.y as f32))
        };

        match event {
            ShellEvent::Resized { size, .. } | ShellEvent::ScaleFactorChanged { size, .. } => {
                self.resized = Some(*size);
            }
            ShellEvent::CloseRequested { .. } => self.close_requested = true,
            ShellEvent::WindowDestroyed { .. } => self.destroyed = true,
            ShellEvent::Focus { focused, .. } => {
                self.focus = Some(*focused);
                if !focused {
                    self.focus_lost = true;
                }
            }
            ShellEvent::PointerMotion { abs, raw_delta, .. } => {
                let here = position(*abs);
                // The unaccelerated delta wherever the backend has one, and the
                // difference of successive positions where it does not — see
                // [`Pending::motion`]. `previous` is read before `pointer` is
                // moved, and a batch that starts with no position (the pointer
                // was outside the window, or this is the first event of the run)
                // has nothing to difference against and reports no movement,
                // which is what stops walking out of one edge and back in at
                // another from arriving as one enormous drag.
                let previous = self.pointer;
                if here.is_some() {
                    self.pointer = here;
                }
                let moved = match *raw_delta {
                    Some((dx, dy)) => Some(glam::Vec2::new(dx as f32, dy as f32)),
                    None => here.zip(previous).map(|(here, before)| here - before),
                };
                if let Some(moved) = moved {
                    *self.motion.get_or_insert(glam::Vec2::ZERO) += moved;
                }
            }
            // A pointer that left the window is not hovering anything, and must
            // not leave the last button it crossed lit up.
            ShellEvent::PointerFocus {
                entered,
                position: at,
                ..
            } => {
                self.pointer = if *entered { position(*at) } else { None };
            }
            ShellEvent::Button {
                button,
                state,
                position: at,
                ..
            } => {
                if let Some(point) = position(*at) {
                    self.pointer = Some(point);
                }
                let pressed = matches!(state, crcbl_shell::ButtonState::Pressed);
                // The primary button collapses to the two flags a menu reads as
                // a level; every other one is appended. See
                // [`buttons`](Self::buttons).
                if *button == crcbl_core::input::PointerButton::Left {
                    if pressed {
                        self.pointer_pressed = true;
                    } else {
                        self.pointer_released = true;
                    }
                } else {
                    self.buttons.push((*button, pressed));
                }
            }
            ShellEvent::Wheel { delta, .. } => self.scrolls.push(*delta),
            // Appended, never merged: see `touches`. A contact's own id is what
            // tells two fingers apart, so nothing here has to guess which
            // finger a position belongs to — which is the whole point of the
            // seam carrying the id.
            ShellEvent::Touch {
                contact,
                phase,
                position,
                ..
            } => self.touches.push(TouchContact {
                contact: *contact,
                phase: *phase,
                at: glam::Vec2::new(position.x as f32, position.y as f32),
            }),
            // Appended for `touches`' reason again: a multi-file drop is one
            // event per file, and every one of them is a file the user meant.
            // The path is cloned because the sink owns the event only for the
            // length of this call.
            ShellEvent::DroppedFile { path, .. } => self.dropped.push(path.clone()),
            ShellEvent::Key {
                key_code: Some(code),
                state,
                repeat,
                modifiers,
                ..
            } => {
                // `!repeat` because holding F11 down would otherwise toggle the
                // display mode at the keyboard's repeat rate.
                let edge = matches!(state, crcbl_shell::ButtonState::Pressed) && !repeat;
                match *code {
                    DEBUG_OVERLAY_KEY => self.toggle_debug_overlay |= edge,
                    PAUSE_KEY if !self.pause_key_is_games => self.toggle_pause |= edge,
                    FULLSCREEN_KEY => self.toggle_fullscreen |= edge,
                    // Left for the page when a devtools modifier is held — see
                    // [`CONSOLE_KEY`]. Claimed either way once it is the
                    // console's key, press and release alike, so a game never
                    // sees the key that opened the panel over it.
                    CONSOLE_KEY
                        if !modifiers.intersects(
                            crcbl_core::input::Modifiers::CTRL
                                | crcbl_core::input::Modifiers::SUPER,
                        ) =>
                    {
                        self.toggle_console |= edge;
                    }
                    _ => return Handled::Game,
                }
            }
            _ => return Handled::Game,
        }
        Handled::Loop
    }
}

/// The key `event` freshly pressed — not a release, and not an OS auto-repeat
/// of a key already down — which is what a resolution trace records.
pub(super) fn fresh_press(event: &ShellEvent) -> Option<crcbl_core::input::KeyCode> {
    match event {
        ShellEvent::Key {
            key_code: Some(code),
            state: crcbl_shell::ButtonState::Pressed,
            repeat: false,
            ..
        } => Some(*code),
        _ => None,
    }
}

/// What the loop keeps a reserved key for, as the game's resolution trace
/// names the claim — see [`crate::input::ActionMap::trace_claimed`].
pub(super) const fn reserved_key_use(code: crcbl_core::input::KeyCode) -> Option<&'static str> {
    match code {
        DEBUG_OVERLAY_KEY => Some("the loop: debug overlay"),
        PAUSE_KEY => Some("the loop: pause"),
        FULLSCREEN_KEY => Some("the loop: fullscreen"),
        CONSOLE_KEY => Some("the loop: console"),
        _ => None,
    }
}

/// Whether `game` is capturing input this frame: its own answer, unless the
/// debug console is open, which is drawn over the game and keeps the keyboard
/// — see [`HostedGame::captures_input`].
pub(super) fn game_captures<G: HostedGame>(game: &G, console_open: bool) -> bool {
    !console_open && game.captures_input()
}

/// Shows and hides the engine's debug overlay.
///
/// One of three keys the loop keeps for itself, and they are the engine's
/// rather than each game's because the thing F3 opens is the engine's. All five
/// samples had spelled out the same three constants.
pub const DEBUG_OVERLAY_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::F3;

/// Stops and resumes the simulation.
pub const PAUSE_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::Escape;

/// [`PAUSE_KEY`] on a pad: stops and resumes the simulation, and closes an
/// open console first, exactly as the key does.
///
/// **Unlike the key, it also reaches the game** — see
/// [`HostedGame::gamepad_event`].
pub const PAUSE_BUTTON: crate::input::PadButton = crate::input::PadButton::Start;

/// Toggles fullscreen.
pub const FULLSCREEN_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::F11;

/// Shows and hides the debug console.
///
/// The fourth reserved key, and Source's: the `` ` ``/`~` key, which is
/// [`KeyCode::Backquote`](crcbl_core::input::KeyCode::Backquote) on every
/// backend the engine has. It is the engine's rather than each game's for
/// [`DEBUG_OVERLAY_KEY`]'s reason — the thing it opens is the engine's — and
/// debug-console decision 5 in `docs/tooling.md` is where that is argued.
///
/// **Only the bare key toggles.** With `Ctrl` or `Meta` held it is a browser's
/// devtools shortcut on two platforms, so [`Pending::observe`] leaves those
/// alone and the press reaches the page. `Shift` still toggles: `~` and
/// `` ` `` are one key and a player holding shift meant the console.
pub const CONSOLE_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::Backquote;

/// Whether `event` is a press of [`CONSOLE_KEY`] the loop will claim.
///
/// The same condition [`Pending::observe`] folds, spelled once and read twice:
/// the pump needs it a second time to swallow the character the press commits,
/// and a copy that disagreed would type a backtick into the field on whichever
/// side forgot the modifier.
///
/// **Repeats count here and not there.** A held key toggles once, so
/// [`Pending::toggle_console`] ignores a repeat — but every repeat commits a
/// character, and every one of those has to be swallowed.
pub(super) fn toggles_console(event: &ShellEvent) -> bool {
    matches!(
        event,
        ShellEvent::Key {
            key_code: Some(CONSOLE_KEY),
            state: crcbl_shell::ButtonState::Pressed,
            modifiers,
            ..
        } if !modifiers.intersects(
            crcbl_core::input::Modifiers::CTRL | crcbl_core::input::Modifiers::SUPER,
        )
    )
}

/// Moves the selection up, while a menu is showing.
///
/// The menu keys, like the three reserved ones above, are the engine's because
/// the widget they drive is: [`crcbl_ui::menu::MenuSet`] owns the selection,
/// and a sample that bound a different key would be describing the engine's
/// list box. All five samples had spelled out the same three.
///
/// They are consumed **only while a menu is showing**, so a frame with no menu
/// on it forwards them to the game like any other key.
pub const MENU_UP_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::ArrowUp;

/// Moves the selection down. See [`MENU_UP_KEY`].
pub const MENU_DOWN_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::ArrowDown;

/// Commits the selection. See [`MENU_UP_KEY`].
pub const MENU_ACTIVATE_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::Enter;

/// Moves the highlighted slider left, or steps the highlighted cycler back,
/// while a menu is showing.
///
/// **The keyboard's half of a value row**, and the pair below is what a menu
/// needed to be operable without a pointer at all:
/// [`crcbl_ui::menu::Menu::activate`] reports nothing for a slider by design,
/// so before these two a player could select a volume and then had no key that
/// would change it. A cycler steps forward on the commit key, so the pair is
/// what lets one step **back** — [`crcbl_ui::menu::Menu::nudge_cycler`].
///
/// Consumed **only while the highlighted row is a slider or a cycler**, which
/// is narrower than the three above and has to be: `apps/asteroids` turns the
/// ship with these two, and every menu in this workspace but one is a list of
/// buttons, so a panel that took the arrows outright would swallow a game's
/// turn key every time it paused.
pub const MENU_LEFT_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::ArrowLeft;

/// Moves the highlighted slider right, or steps the highlighted cycler
/// forward. See [`MENU_LEFT_KEY`].
pub const MENU_RIGHT_KEY: crcbl_core::input::KeyCode = crcbl_core::input::KeyCode::ArrowRight;
