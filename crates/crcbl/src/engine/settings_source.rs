//! The source a run reads its `[engine.video]` settings from: platform, caller, or none.

use super::*;

/// Where a run's `[engine.video]` settings are read from.
///
/// The [`GpuContextDesc::settings`] field, and the thing that makes the
/// capabilities plan's (`docs/backends.md`) player layer real: a context reads
/// the player's quality settings while it is opening, and
/// [`GpuContext::effect_request`] hands them to whatever renderer is built on
/// it. **Nothing here is fallible** — see [`SettingsSource::Platform`].
#[derive(Clone, Copy, Debug, Default)]
pub enum SettingsSource<'a> {
    /// The player's own settings file, where this platform keeps it — the
    /// directory [`GpuContextDesc::label`] names, natively.
    ///
    /// The default, so a game gets its player's video settings without asking
    /// for them. A player who has never opened a settings screen has no file,
    /// and a file that a text editor broke is not readable: both are an empty
    /// settings stack, every key absent, and every effect left standing. See
    /// [`SettingsStack::platform`], which is what this arm calls.
    #[default]
    Platform,
    /// A source the caller supplies — a browser store, a dedicated server's
    /// configuration directory, a test's own storage.
    Source(&'a dyn StorageSource),
    /// No settings at all: every effect this run draws is the camera stack's
    /// and the device's business.
    ///
    /// What a run that must not depend on whoever's home directory it is
    /// executing in asks for — a golden-image comparison, a benchmark, a
    /// determinism harness. [`Platform`](Self::Platform) is the right answer
    /// for anything with a player in front of it.
    None,
}

impl SettingsSource<'_> {
    /// The source a run that may be headless should read.
    ///
    /// [`Self::None`] when it is and [`Self::Platform`] when it is not, because
    /// a headless run is a golden run or a test and neither may take its
    /// settings from whichever home directory it happens to execute in — the
    /// same rule the video layer states at [`Self::None`] itself.
    ///
    /// Here rather than spelled out at each caller because it is one rule with
    /// four of them, and the copy that forgets it is the one nobody notices:
    /// its run passes, on that machine, until the machine changes.
    #[must_use]
    pub const fn for_run(headless: bool) -> Self {
        if headless { Self::None } else { Self::Platform }
    }

    /// The stack this source resolves to, or `None` when there is nothing to
    /// read.
    ///
    /// Every reader below starts here, so where a settings file comes from is
    /// decided in one place rather than once per group of keys.
    ///
    /// **Public because a settings screen needs the stack itself**, not one of
    /// the readers' answers: it edits keys with `crate::settings`' writers and
    /// hands the same stack back to [`save`](Self::save). The readers stay
    /// convenience over this — a start-up wants the section, not the file.
    ///
    /// The stack is the source's file between the process's
    /// [`installed`](crate::settings::launch::installed) launch layers — the
    /// game's defaults and the command line's `--set` — which is what makes
    /// those two reach every reader of a run without being handed to each.
    #[must_use]
    pub fn open(self, app_name: &str) -> Option<SettingsStack> {
        self.open_with(app_name, &crate::settings::launch::installed())
    }

    /// [`open`](Self::open), layered with `launch` rather than the process's.
    ///
    /// **[`Self::None`] reads no file, and still has a stack when `launch` has
    /// a layer.** The arm keeps a run off whichever home directory it executes
    /// in; a game's compiled-in defaults and the flags it was started with are
    /// not that directory, and a `--headless --set` run is exactly the run that
    /// has no other way to change a key. With nothing in `launch` it answers
    /// `None`, as it always has, so a golden run that passes no `--set` reads
    /// what it always read.
    #[must_use]
    pub fn open_with(self, app_name: &str, launch: &LaunchLayers) -> Option<SettingsStack> {
        match self {
            Self::Platform => Some(SettingsStack::platform_with(app_name, launch)),
            Self::Source(storage) => Some(SettingsStack::from_storage_with(storage, launch)),
            Self::None if launch.is_empty() => None,
            Self::None => Some(SettingsStack::layered(launch, StorageSettingsFile::empty())),
        }
    }

    /// The stack this source resolves to, writable even where it read nothing.
    ///
    /// [`open`](Self::open)'s answer for the two arms that have a file, and a
    /// stack over [`crcbl_store::MemoryStorage`] for [`Self::None`] — **not**
    /// a default [`SettingsStack`], and the difference is not cosmetic:
    /// [`SettingsStack::set`](crcbl_store::settings::SettingsStack::set)
    /// refuses a stack with no user layer, so a bare default would make every
    /// settings key read-only on exactly the runs a developer types into a
    /// console and exactly the runs a test drives a settings screen through.
    /// The layer is writable and reaches no disk, which is what [`Self::None`]
    /// asks for; whether there is anywhere to **save** is a separate question,
    /// and [`save`](Self::save) is the one that answers it.
    #[must_use]
    pub fn open_editable(self, app_name: &str) -> SettingsStack {
        self.open_editable_with(app_name, &crate::settings::launch::installed())
    }

    /// [`open_editable`](Self::open_editable), layered with `launch` rather
    /// than the process's — see [`open_with`](Self::open_with).
    #[must_use]
    pub fn open_editable_with(self, app_name: &str, launch: &LaunchLayers) -> SettingsStack {
        self.open_with(app_name, launch)
            .unwrap_or_else(|| SettingsStack::from_storage(&crcbl_store::MemoryStorage::new()))
    }

    /// Write `stack`'s user layer back to wherever [`open`](Self::open) read
    /// it.
    ///
    /// [`Self::None`] writes nothing and says so — the arm exists so that a
    /// golden run does not touch whichever home directory it executes in, and
    /// silently persisting on its behalf would be the same defect as reading.
    /// The bool is which happened, so a caller can tell "saved" from "there was
    /// nowhere to save to" without inspecting the source it passed in.
    ///
    /// # Errors
    ///
    /// The backend's, and — for [`Self::Platform`] — a machine that names no
    /// settings directory, on
    /// [`SettingsStack::save_platform`](crcbl_store::settings::SettingsStack::save_platform)'s
    /// terms: a player who pressed Save has to be told it did not happen.
    pub fn save(
        self,
        app_name: &str,
        stack: &SettingsStack,
    ) -> Result<bool, crcbl_store::StorageError> {
        match self {
            Self::Platform => stack.save_platform(app_name).map(|()| true),
            Self::Source(storage) => stack
                .save(storage, std::path::Path::new(SETTINGS_FILE))
                .map(|()| true),
            Self::None => Ok(false),
        }
    }

    /// The whole `[engine.video]` section, read now.
    ///
    /// [`VideoSettings::unrestricted`] whenever there is nothing to read — no
    /// source, no file, no settings directory — because this layer may only
    /// clamp downward, so "the player has said nothing" and "the player allows
    /// everything at full size" are the same answer. `crate::settings` is where
    /// the keys live.
    ///
    /// One read for the whole section rather than one per key: the file is
    /// opened once, and a caller that wants the effects wants the render scale
    /// in the same breath.
    pub(super) fn video(self, app_name: &str) -> VideoSettings {
        let video = self
            .open(app_name)
            .as_ref()
            .map_or_else(VideoSettings::unrestricted, crate::settings::video);
        crate::settings::apply_process_video(&video);
        video
    }

    /// The pacing a context opens on: `asked`, unless it is [`Pacing::Auto`]
    /// and the player's `[engine.video] present_mode` names one.
    ///
    /// **Only `Auto` is replaced**, for the rule [`Pacing`] already states: a
    /// caller that names a pacing — a `--pacing vsync` on the command line —
    /// meant it, and the player's file refines "follow the display" the way the
    /// display's own answer does. `--pacing auto` and no flag are the same
    /// request, so both take the file's.
    pub(super) fn pacing(self, app_name: &str, asked: Pacing) -> Pacing {
        if asked != Pacing::Auto {
            return asked;
        }
        self.open(app_name)
            .as_ref()
            .and_then(crate::settings::present_mode)
            .unwrap_or(asked)
    }

    /// The bus gains the player has set, read now.
    ///
    /// Unity for every bus whenever there is nothing to read, on the video
    /// reader's terms and for the mirror of its reason: an audio key **is** the
    /// gain, so
    /// "the player has said nothing" and "the player wants it at full" are the
    /// same answer.
    ///
    /// **Public where the video reader is not**, and the asymmetry is the state
    /// of the engine rather than a choice about the API: a
    /// [`GpuContext`] owns the renderer and reads the video layer without being
    /// asked, and nothing here owns a mixer. A game builds its own, so a game is
    /// what has to hand these to it — see
    /// [`Mixer::set_bus_gain`](crcbl_audio::mixer::Mixer::set_bus_gain).
    #[must_use]
    pub fn audio_gains(
        self,
        app_name: &str,
    ) -> [(crcbl_audio::mixer::Bus, f32); crcbl_audio::mixer::Bus::ALL.len()] {
        self.open(app_name).as_ref().map_or_else(
            || crcbl_audio::mixer::Bus::ALL.map(|bus| (bus, 1.0)),
            crate::settings::audio_gains,
        )
    }

    /// Hand [`Self::audio_gains`] to `mixer`, bus by bus.
    ///
    /// The whole of what a game does with them, and it was a loop in four
    /// samples before it was this: `apps/asteroids`, `apps/breakout`,
    /// `apps/flappy` and `apps/horde` each own a mixer and each read the same
    /// six keys into it.
    ///
    /// **Call it before the first cue.** A voice started against the default
    /// gains is computed once and keeps them, so it would be the one sound in
    /// the run the player's settings did not reach.
    pub fn apply_audio_gains(self, app_name: &str, mixer: &crcbl_audio::mixer::Mixer) {
        for (bus, gain) in self.audio_gains(app_name) {
            mixer.set_bus_gain(bus, gain);
        }
    }
}
