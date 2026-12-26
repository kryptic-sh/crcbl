//! The engine's own console commands: the link they record asks on, the binding
//! helpers, and the `concommand!` declarations.

use super::*;

/// What the console's commands ask of the loop, and what the loop last told
/// them.
///
/// The third field of [`ConsoleHost`], and the reason it exists is
/// [`settings::Deferred`](crate::settings::Deferred)'s: a
/// [`Binding`](crcbl_console::Binding) and a
/// [`ConCommand`](crcbl_console::ConCommand) both reach their host as
/// `&mut dyn Any`, and [`Any`] is implemented only for `'static` types — so a
/// command cannot hold a borrow of the loop it wants to pause. It records the
/// ask here and the loop takes it once a frame.
///
/// The two directions are deliberately asymmetric. A request is **taken**, so a
/// command that ran twice pauses once; the frame timing is **overwritten**, so
/// `fps` reads the newest frame rather than a queue of old ones.
#[derive(Debug, Default)]
pub struct EngineLink {
    /// The name the settings file is saved under, or `None` for a run that must
    /// not write one — a golden run, a headless test. See
    /// [`SettingsSource::None`], which is
    /// the same rule stated where the file is read.
    pub(crate) app_name: Option<String>,
    /// `pause` asked the loop to toggle the simulation.
    pub(crate) pause: bool,
    /// `quit` asked the loop to stop.
    pub(crate) quit: bool,
    /// Frames a second, as the loop last measured it.
    pub(crate) fps: f32,
    /// The last frame's wall time, in milliseconds.
    pub(crate) frame_ms: f32,
    /// What `bind` and `unbind` asked of the game's action map, in the order
    /// they were typed.
    ///
    /// A queue rather than one slot, unlike [`Self::pause`]: `bind a KeyA; bind
    /// b KeyB` is one line and both halves of it were meant.
    pub(crate) binds: Vec<BindAsk>,
    /// The `Flags::SIM` sets typed since the loop last looked, in order, for
    /// it to hand to the game's simulation
    /// ([`HostedGame::submit_sim_set`](crate::engine::HostedGame::submit_sim_set)).
    /// A queue for [`Self::binds`]' reason.
    pub(crate) sim_sets: Vec<SimSet>,
    /// The saves `save` asked for since the loop last looked, in order, for
    /// it to hand to the game's one save path
    /// ([`HostedGame::save`](crate::engine::HostedGame::save)). A queue for
    /// [`Self::binds`]' reason: `save; save slot2` is two saves.
    pub(crate) saves: Vec<SaveRequest>,
    /// The capture `profile_capture` asked for since the loop last looked. One
    /// slot: a loop records one capture at a time, so a second line replaces
    /// the first before it starts.
    pub(crate) profile_capture: Option<CaptureAsk>,
}

impl EngineLink {
    /// Nothing asked for, nothing measured, and nowhere to save.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            app_name: None,
            pause: false,
            quit: false,
            fps: 0.0,
            frame_ms: 0.0,
            binds: Vec::new(),
            sim_sets: Vec::new(),
            saves: Vec::new(),
            profile_capture: None,
        }
    }

    /// The name `writeconfig` writes the settings file under, if this run has
    /// one.
    #[must_use]
    pub fn app_name(&self) -> Option<&str> {
        self.app_name.as_deref()
    }

    /// Whether `pause` was run since the loop last looked.
    pub const fn take_pause(&mut self) -> bool {
        std::mem::replace(&mut self.pause, false)
    }

    /// Whether `quit` was run since the loop last looked.
    pub const fn take_quit(&mut self) -> bool {
        std::mem::replace(&mut self.quit, false)
    }

    /// Tells `fps` what the last frame cost.
    pub const fn set_frame_timing(&mut self, rate: f32, frame_ms: f32) {
        self.fps = rate;
        self.frame_ms = frame_ms;
    }

    /// Every `bind`/`unbind` typed since the loop last looked.
    pub fn take_binds(&mut self) -> Vec<BindAsk> {
        std::mem::take(&mut self.binds)
    }

    /// Every simulation set typed since the loop last looked, in order.
    pub fn take_sim_sets(&mut self) -> Vec<SimSet> {
        std::mem::take(&mut self.sim_sets)
    }

    /// Every save typed since the loop last looked, in order.
    pub fn take_saves(&mut self) -> Vec<SaveRequest> {
        std::mem::take(&mut self.saves)
    }

    /// The capture `profile_capture` asked for since the loop last looked.
    pub const fn take_profile_capture(&mut self) -> Option<CaptureAsk> {
        self.profile_capture.take()
    }
}

/// What one `bind` or `unbind` line asked of the game's action map.
///
/// Recorded rather than done, for [`EngineLink`]'s reason: the map is the
/// game's and a command reaches its host as `&mut dyn Any`, so the line is
/// carried to [`Loop::drain_binds`](crate::engine::Loop) and applied where the
/// game is in hand — the same arrangement `pause` and the settings writes take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindAsk {
    /// `bind` — every action and what drives it.
    List,
    /// `bind <action>` — one action and what drives it.
    Show(String),
    /// `bind <action> <key>` — that action, driven by that key and nothing
    /// else.
    Set {
        /// The action being rebound.
        action: String,
        /// The key it fires on from now on.
        key: KeyCode,
    },
    /// `unbind <action>` — that action, driven by nothing at all.
    Clear(String),
}

/// The [`EngineLink`] on the host a command was handed.
///
/// # Panics
///
/// If the host is not a [`ConsoleHost`]. Every registry the engine gathers is
/// run over one — [`Console::new`] is the only constructor — and the same
/// `expect` guards `crate::settings`' bindings for the same reason.
fn link(host: &mut dyn Any) -> &mut EngineLink {
    host.downcast_mut::<ConsoleHost>()
        .expect("the engine's console is only ever run over a `ConsoleHost`")
        .engine_mut()
}

crcbl_console::concommand! {
    /// Stop the simulation, or start it again.
    pub fn pause(cx, _args) {
        link(cx.host_mut()).pause = true;
        cx.print("pause toggled");
        Ok(())
    }
}

crcbl_console::concommand! {
    /// Stop the run and tear it down cleanly.
    pub fn quit(cx, _args) {
        link(cx.host_mut()).quit = true;
        cx.print("quitting");
        Ok(())
    }
}

crcbl_console::concommand! {
    /// Save the game, in its own slot or in the one named: `save`, `save slot2`.
    pub fn save(cx, args) {
        let request = SaveRequest::from_args(SaveTrigger::Console, args).map_err(Fault::new)?;
        link(cx.host_mut()).saves.push(request);
        Ok(())
    }
}

crcbl_console::concommand! {
    /// Capture the next frames' CPU spans and GPU passes to a file: `profile_capture 120 run.crcblprof`.
    pub fn profile_capture(cx, args) {
        let ask = CaptureAsk::from_args(args).map_err(Fault::new)?;
        cx.print(format!(
            "capturing the next {} frames to {}",
            ask.frames,
            ask.path.display()
        ));
        link(cx.host_mut()).profile_capture = Some(ask);
        Ok(())
    }
}

crcbl_console::concommand! {
    /// Print the last frame's rate and wall time.
    pub fn fps(cx, _args) {
        let (rate, ms) = {
            let link = link(cx.host_mut());
            (link.fps, link.frame_ms)
        };
        cx.print(format!("{rate:.1} fps, {ms:.2} ms/frame"));
        Ok(())
    }
}

crcbl_console::concommand! {
    /// Show what drives an action, or drive it with one key instead: `bind jump Space`.
    pub fn bind(cx, args) {
        let ask = match args {
            [] => BindAsk::List,
            [action] => BindAsk::Show((*action).to_owned()),
            [action, key] => BindAsk::Set {
                action: (*action).to_owned(),
                key: key_named(key)?,
            },
            _ => {
                return Err(Fault::new(
                    "bind takes an action and one key, an action alone, or nothing at all",
                ));
            }
        };
        link(cx.host_mut()).binds.push(ask);
        Ok(())
    }
}

crcbl_console::concommand! {
    /// Leave an action with nothing driving it: `unbind jump`.
    pub fn unbind(cx, args) {
        let [action] = args else {
            return Err(Fault::new("unbind takes one action name"));
        };
        link(cx.host_mut())
            .binds
            .push(BindAsk::Clear((*action).to_owned()));
        Ok(())
    }
}

/// The key `name` spells, without regard to case.
///
/// The names are [`KeyCode::as_str`]'s — the W3C `code` spellings, which are
/// what a binding profile is written in — and the case is ignored for the
/// registry's own reason: the console matches a variable's name that way, and a
/// person typing `bind jump space` at a prompt has not made a mistake.
///
/// # Errors
///
/// A [`Fault`] naming three of the spellings, because "not a key" on its own
/// leaves someone guessing at the format rather than at the key.
fn key_named(name: &str) -> Result<KeyCode, Fault> {
    KeyCode::ALL
        .iter()
        .copied()
        .find(|key| key.as_str().eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            Fault::new(format!(
                "`{name}` is not a key — they are the `code` spellings, like `KeyF`, `Space` or `ArrowUp`"
            ))
        })
}

/// Carries out one [`BindAsk`] against the game's map, and prints the answer.
///
/// Here rather than in the loop because the reporting is the console's: what a
/// binding is called in a printed line is this module's business, and the loop's
/// half is only that it has the game in hand.
pub fn apply_bind(actions: &mut ActionMap, ask: &BindAsk) {
    match ask {
        BindAsk::List => {
            let names: Vec<String> = actions.action_names().map(str::to_owned).collect();
            if names.is_empty() {
                crcbl_core::log::console::print("this game declares no actions");
                return;
            }
            for name in &names {
                crcbl_core::log::console::print(&bindings_line(actions, name));
            }
        }
        BindAsk::Show(action) => {
            crcbl_core::log::console::print(&bindings_line(actions, action));
        }
        BindAsk::Set { action, key } => {
            // The whole list, not an addition: `bind` in Source replaces, and
            // an action that kept its old key as well would leave a player who
            // rebound away from a clash still holding the clash.
            match actions.rebind(action, vec![Binding::Key(*key)]) {
                Ok(()) => crcbl_core::log::console::print(&bindings_line(actions, action)),
                Err(error) => crcbl_core::log::console::print(&format!(
                    "{error} — `bind` alone lists the ones this game has"
                )),
            }
        }
        BindAsk::Clear(action) => match actions.rebind(action, Vec::new()) {
            Ok(()) => crcbl_core::log::console::print(&bindings_line(actions, action)),
            Err(error) => crcbl_core::log::console::print(&format!(
                "{error} — `bind` alone lists the ones this game has"
            )),
        },
    }
}

/// One action and everything that drives it, in the shape every `bind` line
/// prints.
fn bindings_line(actions: &ActionMap, action: &str) -> String {
    match actions.bindings(action) {
        None => format!("no action called `{action}` — `bind` alone lists them"),
        Some([]) => format!("{action} = nothing"),
        Some(bindings) => {
            let sources: Vec<String> = bindings.iter().map(binding_name).collect();
            format!("{action} = {}", sources.join(", "))
        }
    }
}

/// What one binding is called in a printed line.
///
/// A match rather than [`Binding`]'s `Debug`, so the line reads as something a
/// person typed: only [`Binding::Key`] can be typed back in, and the rest say
/// what the device is rather than what the variant is called.
pub(super) fn binding_name(binding: &Binding) -> String {
    match binding {
        Binding::Key(key) => key.as_str().to_owned(),
        Binding::MouseButton(button) => format!("mouse {button:?}"),
        Binding::ButtonChord { modifier, button } => format!("{modifier:?}+mouse {button:?}"),
        Binding::MouseMotion => "mouse motion".to_owned(),
        Binding::MouseScroll => "mouse wheel".to_owned(),
        Binding::ScrollChord { held } => format!("{}+mouse wheel", held.as_str()),
        Binding::PointerPosition { axis } => format!("pointer {axis:?}"),
        Binding::KeyAxis { negative, positive } => {
            format!("{}/{}", negative.as_str(), positive.as_str())
        }
        Binding::Chord { modifier, key } => format!("{modifier:?}+{}", key.as_str()),
        Binding::Virtual(id) => format!("on-screen `{id}`"),
        Binding::PadButton(button) => format!("pad {button:?}"),
        Binding::PadChord { modifier, button } => format!("pad {modifier:?}+{button:?}"),
        Binding::PadDpad => "pad d-pad".to_owned(),
        Binding::PadStick { stick, .. } => format!("pad {stick:?} stick"),
        Binding::PadTrigger { trigger, .. } => format!("pad {trigger:?} trigger"),
        Binding::Wasd {
            up,
            down,
            left,
            right,
        } => format!(
            "{}{}{}{}",
            up.as_str(),
            left.as_str(),
            down.as_str(),
            right.as_str()
        ),
    }
}
