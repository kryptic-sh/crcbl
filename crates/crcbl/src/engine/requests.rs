//! The loop's drains: console writes, binds, saves, profiles and the debug view.

use super::*;

impl<S: Shell + ?Sized, G: HostedGame> Loop<S, G> {
    /// Hands what a console write recorded to the seams that can apply it.
    ///
    /// Debug-console slice 2 (`docs/tooling.md`) left this: a
    /// [`Binding`](crcbl_console::Binding) reaches its host as `&mut dyn Any`
    /// and so cannot hold a borrow of the renderer or the clock, and records
    /// into a [`settings::Deferred`](crate::settings::Deferred) instead. This is
    /// where the bundle and the clock are in hand — the arrangement
    /// [`HostedGame::take_pending_frame_limit`] already had.
    ///
    /// **The audio gains go to the game**, through
    /// [`HostedGame::set_bus_gain`]: a mixer is the game's and the engine builds
    /// none, so that method is the only way the loop can reach one. A game whose
    /// default it still is refuses, and the refusal is printed with the seam's
    /// name in it rather than a gain being reported that reached no mix.
    pub(super) fn drain_console(&mut self) {
        let pending = self.console.host_mut().pending_mut();
        let video = pending.take_video();
        let gains = pending.take_gains();
        let limit = pending.take_frame_limit();
        if let Some(multiplier) = pending.take_ui_scale() {
            // Next frame's: this one's hit tests have already been made at
            // the scale it started with.
            self.ui_multiplier = multiplier;
        }
        if let Some(video) = video {
            use crate::settings::Stage as _;
            // `Unsupported` is not a failure: a bundle with no renderer — the
            // options screen, hud — has nothing to put a section into force on,
            // a refused anisotropy has been logged where it was refused, and
            // the key is written either way.
            if crate::settings::GpuStage(&mut self.gpu)
                .apply_video(&video)
                .is_err()
            {
                log::debug!("console: {VIDEO_NOT_IN_FORCE}");
            }
        }
        for (bus, gain) in crcbl_audio::mixer::Bus::ALL.into_iter().zip(gains) {
            let Some(gain) = gain else {
                continue;
            };
            if self.game.set_bus_gain(bus, gain).is_err() {
                crcbl_core::log::console::print(&format!(
                    "{}: {gain} is in the settings stack and not in the running mix — \
                     this game hands the loop no mixer, and `HostedGame::set_bus_gain` \
                     is the seam",
                    bus.settings_key()
                ));
            }
        }
        if let Some(limit) = limit {
            self.clock_source.set_limit(limit);
        }
    }

    /// Carries what `bind` and `unbind` asked for to the game's action map.
    ///
    /// [`drain_console`](Self::drain_console)'s shape, for
    /// [`EngineLink`](crate::debug_console::EngineLink)'s reason: a command
    /// reaches its host as `&mut dyn Any` and cannot hold a borrow of the game,
    /// so it records the ask and this is where the game is in hand.
    ///
    /// **A game with no map says so once per line and not per ask**, and it
    /// names the seam: the default [`HostedGame::actions`] answers `None`, so
    /// the honest answer is that this game hands no map over rather than that
    /// the action does not exist.
    pub(super) fn drain_binds(&mut self) {
        let asks = self.console.host_mut().engine_mut().take_binds();
        if asks.is_empty() {
            return;
        }
        let Some(actions) = self.game.actions() else {
            crcbl_core::log::console::print(
                "bind: this game hands the loop no action map — `HostedGame::actions` is the seam, \
                 and this game leaves it at the default that answers none",
            );
            return;
        };
        for ask in &asks {
            crate::debug_console::apply_bind(actions, ask);
        }
    }

    /// Hands every typed `Flags::SIM` set to the game's simulation, in the
    /// order typed, printing a set the game could not take.
    ///
    /// [`drain_binds`](Self::drain_binds)' shape and reason: a set reaches the
    /// console's host as a request, and this is where the game is in hand.
    pub(super) fn drain_sim_sets(&mut self) {
        for set in self.console.host_mut().engine_mut().take_sim_sets() {
            if let Err(fault) = self.game.submit_sim_set(set) {
                crcbl_core::log::console::print(&fault.to_string());
            }
        }
    }

    /// Starts the capture `profile_capture` asked for, unless one is already
    /// recording: one at a time, so [`CAPTURE_VAR`](crate::profile::CAPTURE_VAR)'s
    /// run-long capture is never cut short by a console line.
    pub(super) fn drain_profile_capture(&mut self) {
        let Some(ask) = self.console.host_mut().engine_mut().take_profile_capture() else {
            return;
        };
        if self.profile.is_some() {
            crcbl_core::log::console::print(
                "profile: a capture is already recording; this one was not started",
            );
            return;
        }
        self.profile = Some(crate::profile::Requested::from_ask(ask));
    }

    /// Writes the loop's capture, `taken` from it, with the presenting
    /// adapter in its environment and that device's clock pair.
    pub(super) fn write_profile(&mut self, taken: crate::profile::Requested) {
        let (adapter, clock) = match self.gpu.presenting_context() {
            Some(context) => (
                context.adapter(),
                crate::profile::clock_pair(context.device()),
            ),
            None => (None, None),
        };
        taken.write(adapter.as_ref(), clock);
    }

    /// Hands every typed `save` to the game's one save path, in the order
    /// typed, and prints what each came to — the file and tick, or why not.
    ///
    /// [`drain_binds`](Self::drain_binds)' shape and reason. Before the
    /// frame's ticks, so the save is of the state the line was typed over.
    pub(super) fn drain_saves(&mut self) {
        for request in self.console.host_mut().engine_mut().take_saves() {
            let outcome = self.game.save(request);
            crcbl_core::log::console::print(&crate::save::console_line(&outcome));
        }
    }

    /// Puts the debug view every host shares into force where it has moved.
    ///
    /// Debug-console decision 8's whole seam (`docs/tooling.md`):
    /// [`crate::debug_view::r_debug_view`] is the value — set by
    /// `debug_view ambient occlusion`, by `apps/lantern`'s `AO VIEW` row, by
    /// `apps/quarry`'s `LOD`/`HEATMAP` rows and by `apps/viewer`'s `N` — and
    /// this is the one place it reaches a renderer, through
    /// [`GameGpu::set_debug_view`]. No sample writes a view into its own
    /// renderer per frame any more, so there is nothing here to fight with; the
    /// one thing a sample still owes is re-applying it to a renderer it
    /// **rebuilds** mid-run, which the edge below cannot see — `apps/viewer`'s
    /// `Gpu::reload` is the only such path and carries it.
    ///
    /// **An edge, not a state written every frame.** [`Self::debug_view`] is
    /// what was last put into force: the first frame of a run applies whatever
    /// the variable holds, and after that a frame writes only where a press or a
    /// console line moved it. A renderer's five switches are otherwise left
    /// exactly as the sample set them up.
    ///
    /// Beside [`Self::drain_console`] in the frame, and before the tick and the
    /// draw, so a row pressed on this frame is drawn on this frame.
    /// [`Unsupported`](crate::settings::Unsupported) is not a failure — the
    /// options screen and hud hold no renderer — but it is worth a line, because
    /// a person who typed the command is owed an answer about a picture that did
    /// not change.
    pub(super) fn apply_debug_view(&mut self) {
        let wanted = crate::debug_view::current();
        if self.debug_view == Some(wanted) {
            return;
        }
        self.debug_view = Some(wanted);
        // A `Shaded` ask a bundle cannot take is not worth a word: the shaded
        // frame is what it was already drawing, and every run of the eight
        // samples that hold no renderer would open with the line.
        if self.gpu.set_debug_view(wanted).is_err() && wanted != crcbl_render::DebugView::Shaded {
            crcbl_core::log::console::print(&format!(
                "debug_view: this bundle has no renderer, so `{}` draws no frame here",
                wanted.label()
            ));
        }
    }
}
