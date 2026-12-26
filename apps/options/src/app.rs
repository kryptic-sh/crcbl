//! options' start-up, and the [`HostedGame`] methods the engine's loop calls.
//!
//! # There is no loop in this file
//!
//! ```text
//! Loop::frame()                     ← the engine's
//!   pump, input, menu, pause, resize
//!   run_ticks  ─────────────────────→ Screen::tick   (nothing: see below)
//!   draw_list.clear()
//!     ─────────────────────────────→ Screen::draw    (nothing: see below)
//!     menu, debug overlay             ← the engine's
//!   gpu.frame()
//! ```
//!
//! Two of those arrows do nothing here, and that is the sample rather than an
//! omission: the screen is a [`crcbl::ui::menu::Menu`], the engine's own menu
//! pass draws it, and there is no simulation behind it to step.
//! [`Screen::menu_kind`](HostedGame::menu_kind) is where this sample's whole
//! frame happens, because that is the callback handed the menu set.
//!
//! # What it edits, and what it does not
//!
//! The six `[engine.audio]` bus gains, which are the cheapest settings to make
//! real: they need no renderer change and no restart to write, and three of them
//! carry sound — see [`crate::audio`] — so a fader is audible while it moves.
//! And the `[engine.video]` keys that have a reader: `frame_limit`, which the
//! loop applies whenever the row changes, and `anisotropic_filtering`,
//! `render_scale` and the effect switches of `crcbl::settings::VIDEO_KEYS`,
//! which a `ForwardRenderer` takes and this sample has none to hand them to.
//! Above all of those sits the quality row, which writes a whole column of the
//! capabilities plan's tier table (`docs/backends.md`) into the rows below it —
//! see `Screen::set_quality`. Display mode and present mode have rows too, and
//! they are the two that do not write their keys: a step hands the key to the
//! loop, which applies it live and holds it on the engine's confirm prompt,
//! and the key reaches the file only when the player keeps it — see
//! [`crcbl::settings::confirm`]. Resolution is not here: nothing reads the key
//! yet (`docs/backlog/rendering-quality-preset-rows.md`).
//!
//! **Only the frame ceiling applies as it moves.** Menu reconciliation queues
//! its pending value during `draw_menu`, after that frame's pending-limit drain;
//! the loop applies it before the next frame advances. Anisotropy, the scale and
//! the switches reach a renderer only where a scene is drawn. The mark `Screen`
//! writes on those rows is what stops any of them being a silent lie.
//!
//! **Nothing in this process listens to these gains.** A settings file belongs
//! to the application that wrote it — natively, `~/.config/<label>/` — so the
//! music volume set here is this sample's own, and the round trip it proves is
//! its own restart: set a fader, quit, start again, and the fader is where it
//! was left. That is the claim the sample exists to make, and it is the one no
//! other application in the workspace makes, because no other one *writes* a
//! setting.

use crcbl::audio::mixer::Bus;
use crcbl::console::Value;
use crcbl::core::input::KeyCode;
use crcbl::engine::{
    Booted, Clock, FrameInfo, FrameLimit, HostedGame, RunSummary, SettingsSource,
    wait_for_configure,
};
use crcbl::prelude::*;
use crcbl::render::{Antialiasing, DEFAULT_ANISOTROPY, RenderEffects};
use crcbl::settings::SharedSettings;
use crcbl::settings::presets::QualityPreset;
use crcbl::shell::{DisplayMode, WindowId};
use crcbl::store::profile::ProfileStore;
use crcbl::store::settings::SettingsStack;

use crate::audio::Audio;
use crate::controls::Controls;
use crate::gpu::Gpu;
use crate::menu::{Action, MenuKind, Menus};

pub use crate::args::Options;

/// The name this sample's settings file is kept under, and the label its device
/// wears.
///
/// One constant for both because they are one fact — see
/// [`crcbl::engine::GpuContextDesc::label`].
pub const APP_NAME: &str = "options";

/// How often the screen logs its `[HUD]` line, in ticks.
///
/// A second of simulated time, which is the cadence every other sample's
/// heartbeat uses — the gates that read one are written against that spacing.
pub const HEARTBEAT_TICKS: u64 = 60;

// ---- summary -----------------------------------------------------------------

/// What a finished run reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The half of the report every sample shares.
    pub run: RunSummary,
    /// How many times a fader moved. Zero from a run nobody touched.
    pub edits: u64,
    /// What the last press of `SAVE` did.
    pub saved: SaveState,
}

// ---- errors ------------------------------------------------------------------

/// What can stop options: the loop's own failures, and no others.
///
/// [`core::convert::Infallible`] rather than an error enum with no variants
/// used, because this sample has no simulation that could fail — its work is
/// editing a settings stack, and the one fallible thing it does (writing the
/// file) is reported to the player on the screen rather than by ending the run.
pub type OptionsError = crcbl::engine::LoopError<core::convert::Infallible>;

// ---- the hosted game ---------------------------------------------------------

/// What the last `SAVE` did, which is what its row says.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum SaveState {
    /// Nothing has been written yet, and nothing has been changed either.
    #[default]
    Untouched,
    /// A fader has moved since the last write.
    Unsaved,
    /// Written to the player's own settings file.
    Saved,
    /// This run has nowhere to write — a headless run, which must not touch
    /// whichever home directory it is executing in.
    Nowhere,
    /// The write was refused, with what the storage said.
    ///
    /// Kept and shown rather than logged and dropped: a player who pressed
    /// `SAVE` and was told nothing would go on believing their settings are on
    /// disk, which is the worst version of this bug.
    Failed(String),
}

impl SaveState {
    /// What this state says on the `SAVE` row.
    #[must_use]
    pub fn hint(&self) -> String {
        match self {
            Self::Untouched => String::new(),
            Self::Unsaved => "UNSAVED".to_string(),
            Self::Saved => "SAVED".to_string(),
            Self::Nowhere => "NOWHERE TO SAVE".to_string(),
            Self::Failed(error) => format!("FAILED: {error}"),
        }
    }
}

impl core::fmt::Display for SaveState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Untouched => write!(f, "nothing changed"),
            Self::Unsaved => write!(f, "unsaved edits"),
            Self::Saved => write!(f, "saved"),
            Self::Nowhere => write!(f, "nowhere to save"),
            Self::Failed(error) => write!(f, "save failed: {error}"),
        }
    }
}

/// Where this run's settings came from, and where `SAVE` writes them.
///
/// Not a [`SettingsSource`], which borrows the storage it names and would put a
/// lifetime on every type below this one. The two arms a run can be in are the
/// two [`SettingsSource::for_run`] picks, and this is that rule held as data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    /// The player's own settings file, where this platform keeps it.
    Platform,
    /// Nowhere: a headless run is a test or a golden run, and neither may read
    /// or write whichever home directory it happens to execute in.
    None,
}

impl Store {
    /// The source a run that may be headless should use — the rule
    /// [`SettingsSource::for_run`] states, in this sample's own vocabulary.
    #[must_use]
    pub const fn for_run(headless: bool) -> Self {
        if headless { Self::None } else { Self::Platform }
    }

    /// Whether the run this store belongs to is headless.
    ///
    /// The inverse of [`Store::for_run`], and the reason it is worth a method:
    /// the audio side needs the same flag — a headless run wants
    /// `AudioStream::open_null` — and deriving it here keeps one answer rather
    /// than passing the bool down a second path that could disagree.
    #[must_use]
    pub const fn headless(self) -> bool {
        matches!(self, Self::None)
    }

    /// This store as the engine spells it.
    #[must_use]
    pub const fn source(self) -> SettingsSource<'static> {
        match self {
            Self::Platform => SettingsSource::Platform,
            Self::None => SettingsSource::None,
        }
    }
}

/// options, as the engine's loop hosts it.
#[derive(Debug)]
pub struct Screen {
    /// The player's settings, as opened at start-up and edited since.
    ///
    /// **Shared with the debug console**, through
    /// [`HostedGame::settings`]: a run has one settings file, and a copy each
    /// would be two writers over one path — see
    /// [`SharedSettings`].
    stack: SharedSettings,
    /// Where those settings came from, and where `SAVE` puts them back.
    store: Store,
    /// What each fader was last seen holding, in [`Bus::ALL`]'s order.
    ///
    /// The widget's own number, so a difference from it is the pointer and
    /// nothing else — `apps/viewer` makes the same comparison for the same
    /// reason.
    handles: [f32; Bus::ALL.len()],
    /// The gains those faders name, in the same order.
    gains: [f32; Bus::ALL.len()],
    /// Whether the faders have been put where the player's file says yet.
    ///
    /// **The first frame is not a drag, and without this it looks exactly like
    /// one.** [`HostedGame::menus`] is a `fn()` with no receiver, so the set is
    /// born with every handle at the top of its travel; a screen opened over a
    /// file that says `music_volume = 0.25` therefore finds its music handle at
    /// 1.0 while holding 0.5, which is the same comparison a pointer drag
    /// produces. Read as a drag, frame one would write 100% over the player's
    /// quarter and call it an edit.
    placed: bool,
    edits: u64,
    saved: SaveState,
    /// Ticks run, which is what the heartbeat counts.
    ticks: u64,
    /// The edit count the last heartbeat reported, so a moved fader is logged
    /// when it moves rather than up to a second later.
    logged_edits: u64,
    /// The cues the faders are heard on. See [`crate::audio`].
    audio: Audio,
    /// `[engine.video] frame_limit` as the screen currently holds it.
    cap: FrameLimit,
    /// A cap the screen asked the loop to apply since it last read one.
    pending_limit: Option<FrameLimit>,
    /// The ceiling the **game** asked for — its `--fps`, or the default it was
    /// built with — which the file's ceiling is held against in `Loop::new`.
    ///
    /// Kept so the row can show the rate the run resolves to beside the one
    /// the file names, when the two differ; see [`crate::menu::HELD_MARK`].
    asked: FrameLimit,
    /// `[engine.video] anisotropic_filtering` as the screen currently holds it.
    anisotropy: f32,
    /// The anisotropy this run **started** on: a renderer takes the key when it
    /// opens, and this sample opens none, so the value the run came up with is
    /// the only one it can claim to be under.
    opened_anisotropy: f32,
    /// `[engine.video] render_scale` as the screen currently holds it.
    scale: f32,
    /// What the scale groove was last seen holding — `handles`' rule for the
    /// one groove that is not a fader.
    scale_handle: f32,
    /// The scale this run **started** on, for `opened_anisotropy`'s reason.
    opened_scale: f32,
    /// The effects `[engine.video]` allows, as the screen currently holds them.
    effects: RenderEffects,
    /// The effects this run **started** with, for `opened_anisotropy`'s reason.
    opened_effects: RenderEffects,
    /// `[engine.video] antialiasing` as the screen currently holds it.
    ///
    /// A tier rather than an `Option<Antialiasing>`: the row always sits on a
    /// rung, and the rung an absent key means is the game's own —
    /// `menu::DEFAULT_ANTIALIASING`. What the key holds is the screen's answer
    /// to "which filter", and "the player has not said" is not one of the
    /// answers a row can show.
    antialiasing: Antialiasing,
    /// The tier this run **started** on, for `opened_anisotropy`'s reason.
    opened_antialiasing: Antialiasing,
    /// The quality tier the `QUALITY` row's cycler is sitting on, or [`None`]
    /// for a stack on no tier at all.
    ///
    /// **Where the next press starts from, and nothing else.** What the row
    /// *shows* is [`Screen::quality_hint`], derived from the stack every
    /// frame; this is the rung the widget is parked on, which the label cannot
    /// supply because two columns of the tier table can hold the same values.
    /// [`presets::selected`](crcbl::settings::presets::selected) answers the
    /// cheaper of them, so a screen that re-derived the rung every frame would
    /// snap back off `high` onto `medium` and could never reach `low` again:
    /// every press from there would land on a rung that read back as the one
    /// below it.
    ///
    /// Dropped the moment the covered keys stop holding it — a player who has
    /// moved one of the rows below is on no tier, and the next press starts
    /// from whichever tier the file does hold.
    quality: Option<QualityPreset>,
    /// A display-mode or present-mode step the loop has not taken yet: the
    /// dotted key and the word the row moved to.
    ///
    /// **Handed over, not written.** The two keys can blank the screen, so the
    /// loop applies them through `crcbl::settings::confirm` and writes the
    /// stack — the one this screen shares — only when the player keeps the
    /// change. The rows read the kept value back off that stack.
    pending_change: Option<(String, Value)>,
    /// The rung each display row was left on last frame — display mode, then
    /// present mode.
    ///
    /// **What a step is measured from**, rather than the kept value's rung: a
    /// KEEP writes the stack behind the widget's back, and a widget that
    /// disagreed with the kept value would otherwise read as a press and ask
    /// for the change all over again.
    display_rungs: [usize; 2],
    /// The `CONTROLS` page: the player's key binds and the profile they are
    /// kept in.
    controls: Controls,
    /// Which page the player is on — the settings or `CONTROLS`. The clash
    /// panel is not a page: it is shown over `CONTROLS` while
    /// [`Rebinder::capture`](crcbl::rebind::Rebinder::capture) has a clash
    /// in it.
    page: MenuKind,
}

/// The loop options runs in.
///
/// A type alias, because the loop is the engine's. `S` is the shell type: the
/// native path builds `Loop<dyn Shell>`, and the tests build
/// `Loop<HeadlessShell>` so they can inject the events a compositor would send.
pub type Loop<S = dyn Shell> = crcbl::engine::Loop<S, Screen>;

/// Runs the full loop.
///
/// # Errors
///
/// [`OptionsError`] if the shell or the GPU refused. Teardown runs on every
/// path.
pub fn run(options: &Options) -> Result<Summary, OptionsError> {
    crcbl::engine::drive(start(options)?)
}

/// Opens a shell, a window and a GPU, and reads the player's settings.
///
/// # Errors
///
/// [`OptionsError`] if any of them refused.
pub fn start(options: &Options) -> Result<Loop, OptionsError> {
    let shell = crcbl::engine::open_shell(options.common.headless)?;
    with_shell(shell, options)
}

/// Builds the loop on an already-open shell, blocking on both waits.
///
/// The browser cannot use this — a main thread may not sit in
/// [`wait_for_configure`] — and takes [`PendingLoop`] instead. What the two
/// share is everything after the waiting, which is `assemble`.
///
/// # Errors
///
/// [`OptionsError`] if the window never configured or the GPU would not open.
pub fn with_shell<S: Shell + ?Sized>(
    mut shell: Box<S>,
    options: &Options,
) -> Result<Loop<S>, OptionsError> {
    let clock_source = Clock::new(options.common.headless);
    let window = open_the_window(
        shell.as_mut(),
        &clock_source,
        options.common.display_mode(),
        options.common.size,
    )?;

    let mut events = 0;
    let extent = wait_for_configure(shell.as_mut(), window, &mut |_| events += 1)?;

    let gpu = Gpu::open(shell.as_ref(), window, extent, options.common.gpu())?;
    Ok(assemble(
        Booted {
            shell,
            window,
            gpu,
            clock_source,
            events,
        },
        options,
    ))
}

/// The half of start-up that is the same however the GPU arrived.
///
/// [`Booted`] is what both bring-up paths hand over, so the settings are read
/// and the loop assembled in one place rather than one per path — a second copy
/// is how the browser build would come to run a subtly different sample.
fn assemble<S: Shell + ?Sized>(booted: Booted<S, Gpu>, options: &Options) -> Loop<S> {
    let booted = crcbl::engine::arm_screenshot(booted, &options.common);
    let config = options.common.loop_config();
    Loop::new(
        booted,
        // The game's own limit goes to the screen as well as to the loop, so
        // the row can show what the file's ceiling resolves to against it.
        Screen::opened(Store::for_run(options.common.headless), config.limit),
        config,
    )
}

/// Creates the one window this sample has: its title, its app id, its size.
fn open_the_window<S: Shell + ?Sized>(
    shell: &mut S,
    clock_source: &Clock,
    mode: DisplayMode,
    size: Option<crcbl::shell::PhysicalSize>,
) -> Result<WindowId, OptionsError> {
    Ok(crcbl::engine::open_window(
        shell,
        clock_source,
        &WindowDesc {
            title: "Settings",
            app_id: "sh.kryptic.crcbl.options",
            size: crcbl::engine::requested_window_size(size),
            mode,
            ..WindowDesc::default()
        },
    )?)
}

impl Screen {
    /// Reads `store` and holds what it said, beside `asked`, the frame limit
    /// the game itself is running under — see [`Screen::over`].
    ///
    /// A store with nothing in it — a headless run, a player who has never
    /// pressed `SAVE` — is every bus at unity, which is what an absent
    /// `[engine.audio]` key means.
    #[must_use]
    pub fn opened(store: Store, asked: FrameLimit) -> Self {
        Self::over(store.source().open_editable(APP_NAME), store, asked)
    }

    /// The same screen over a stack the caller already has — what a test uses,
    /// and what a browser build will, since neither reads a config directory.
    ///
    /// `asked` is the game's own frame limit, the one `Loop::new` holds under
    /// the file's ceiling; the row shows the rate that resolves to when it is
    /// not the ceiling itself.
    #[must_use]
    pub fn over(stack: SettingsStack, store: Store, asked: FrameLimit) -> Self {
        let gains = crcbl::settings::audio_gains(&stack).map(|(_, gain)| gain);
        let cap = crcbl::settings::frame_limit(&stack);
        let anisotropy = crcbl::settings::anisotropic_filtering(&stack);
        let scale = crcbl::settings::render_scale(&stack);
        let effects = crcbl::settings::video_effects(&stack);
        let antialiasing =
            crcbl::settings::antialiasing(&stack).unwrap_or(crate::menu::DEFAULT_ANTIALIASING);
        let quality = crcbl::settings::presets::selected(&stack);
        Self {
            stack: SharedSettings::new(stack),
            store,
            handles: gains.map(crate::menu::handle_at),
            // The mixer is opened on the gains this screen opened on, not on a
            // second read of the file: two readers of one file is how a screen
            // and the levels under it come to disagree about what the player
            // set.
            audio: Audio::new(store.headless(), &gains),
            gains,
            placed: false,
            edits: 0,
            saved: SaveState::default(),
            ticks: 0,
            logged_edits: 0,
            cap,
            pending_limit: None,
            asked,
            anisotropy,
            opened_anisotropy: anisotropy,
            scale,
            scale_handle: crate::menu::scale_handle_at(scale),
            opened_scale: scale,
            effects,
            opened_effects: effects,
            antialiasing,
            opened_antialiasing: antialiasing,
            quality,
            pending_change: None,
            // Where `menu::menus` puts both rows when the set is born.
            display_rungs: [0; 2],
            // The profile follows the settings file's rule: the player's own
            // natively and in a browser, nowhere from a headless run.
            controls: crate::controls::open(ProfileStore::for_app(APP_NAME, store.headless())),
            page: MenuKind::Settings,
        }
    }

    /// The same screen with its key binds kept in `profile` instead — what a
    /// test uses, so a restart can be two screens over one temp directory.
    #[must_use]
    pub fn with_profile(mut self, profile: ProfileStore) -> Self {
        self.controls = crate::controls::open(profile);
        self
    }

    /// The `CONTROLS` page's state.
    #[must_use]
    pub const fn controls(&self) -> &Controls {
        &self.controls
    }

    /// `bus`'s gain as this screen currently holds it.
    #[must_use]
    pub fn gain(&self, bus: Bus) -> f32 {
        self.gains[bus.index()]
    }

    /// The frame ceiling as this screen currently holds it.
    #[must_use]
    pub const fn cap(&self) -> FrameLimit {
        self.cap
    }

    /// The page anisotropy as this screen currently holds it.
    #[must_use]
    pub const fn anisotropy(&self) -> f32 {
        self.anisotropy
    }

    /// The render scale as this screen currently holds it.
    #[must_use]
    pub const fn render_scale(&self) -> f32 {
        self.scale
    }

    /// The effects the screen currently allows.
    #[must_use]
    pub const fn effects(&self) -> RenderEffects {
        self.effects
    }

    /// The antialiasing tier as this screen currently holds it.
    #[must_use]
    pub const fn antialiasing(&self) -> Antialiasing {
        self.antialiasing
    }

    /// How many times a setting has been changed.
    #[must_use]
    pub const fn edits(&self) -> u64 {
        self.edits
    }

    /// What the last `SAVE` did.
    #[must_use]
    pub const fn saved(&self) -> &SaveState {
        &self.saved
    }

    /// The settings as they stand, for a test that wants to read the keys back
    /// without going near a config directory.
    ///
    /// # Panics
    ///
    /// If a write to the same stack is still in flight —
    /// [`SharedSettings::stack`]'s own rule.
    #[must_use]
    pub fn stack(&self) -> core::cell::Ref<'_, SettingsStack> {
        self.stack.stack()
    }

    /// The `[HUD]` line, in the shape every other sample logs one.
    ///
    /// Every second of simulated time, plus the tick an edit lands on so a
    /// moved fader is not swallowed by the gap — the same rule `apps/hud` uses
    /// for a wave turning over, and for the same reason: the gate outside the
    /// process reads the change off this line and nothing else.
    ///
    /// It carries the gains rather than the handle positions. A handle is where
    /// a pointer left a widget; a gain is what the file will say, and the two
    /// differ by a square, so logging the wrong one would make a reader's
    /// arithmetic silently disagree with the key.
    fn log_heartbeat(&mut self) {
        let edited = self.edits != self.logged_edits;
        if !edited && !crcbl::engine::heartbeat_due(self.ticks, HEARTBEAT_TICKS) {
            return;
        }
        crcbl::log::info!(
            "[HUD] tick: {}  master: {}  music: {}  sfx: {}  ui: {}  voice: {}  \
             ambience: {}  cap: {}  aniso: {}  scale: {}  aa: {}  \
             effects: {} of {}  edits: {}  file: {}",
            self.ticks,
            crate::menu::percent(self.gains[Bus::Master.index()]),
            crate::menu::percent(self.gains[Bus::Music.index()]),
            crate::menu::percent(self.gains[Bus::Sfx.index()]),
            crate::menu::percent(self.gains[Bus::Ui.index()]),
            crate::menu::percent(self.gains[Bus::Voice.index()]),
            crate::menu::percent(self.gains[Bus::Ambience.index()]),
            crate::menu::frame_cap_label(self.cap),
            crate::menu::anisotropy_label(self.anisotropy),
            crate::menu::percent(self.scale),
            crate::menu::antialiasing_label(self.antialiasing),
            // The switches that are on, not the bits that are set: the two
            // resolve bits are the `aa:` field's and are never in this table,
            // so counting bits would read as more effects than there are rows.
            crcbl::settings::VIDEO_KEYS
                .iter()
                .filter(|(_, effect)| self.effects.contains(*effect))
                .count(),
            crcbl::settings::VIDEO_KEYS.len(),
            self.edits,
            self.saved,
        );
        self.logged_edits = self.edits;
    }

    /// Moves one bus, writing the key and marking the file unsaved.
    ///
    /// The single place a gain changes, so the key and the unsaved marker
    /// cannot come apart — a screen that moved a fader without writing the key
    /// is a setting the player watched themselves set and never got.
    ///
    /// **It does not touch `handles`**, which means "where the widget is" and
    /// not "where this screen would like it to be". Writing a wish into it is
    /// what makes the next frame's comparison read a change this screen made as
    /// a drag the player made.
    fn set(&mut self, bus: Bus, gain: f32) {
        self.gains[bus.index()] = gain;
        self.edited();
        // `apply` writes the key **and** moves the gain stage, through
        // `impl Stage for Audio`. Moving the level is the whole claim the audio
        // half of this sample makes, and it is in the engine's one write-and-
        // apply body rather than here so that a console setting `music_volume`
        // moves the same fader through the same call.
        self.write(
            &format!(
                "{}.{}",
                crcbl::settings::AUDIO_NAMESPACE,
                bus.settings_key()
            ),
            &Value::Float(gain),
        );
    }

    /// Counts an edit and marks the file unsaved.
    ///
    /// Separate from [`Screen::write`] because a row can be **one** edit over
    /// several keys — the effect switches write every entry of `VIDEO_KEYS` —
    /// and a count that followed the keys would report a player who flipped one
    /// switch as having changed the whole table.
    fn edited(&mut self) {
        self.edits += 1;
        self.saved = SaveState::Unsaved;
    }

    /// Writes one catalogue key through [`crcbl::settings::apply`], which writes
    /// the stack and applies whatever this screen can apply.
    ///
    /// **The single place this screen writes a setting**, and the reason
    /// debug-console decision 3 (`docs/tooling.md`) moved the fan-out
    /// into the engine: the per-key spelling, the clamp and the live
    /// application were this file's, and a console would have had to copy all
    /// three.
    ///
    /// A refusal — a value outside the key's domain, or a stack with no user
    /// layer — lands on the row as [`SaveState::Failed`], which is where it
    /// landed before: `SAVE` would otherwise write a file this key is missing
    /// from and say nothing about it.
    fn write(&mut self, key: &str, value: &Value) {
        // The borrow is scoped so it is gone before `saved` is written: a
        // `SharedSettings` is a `RefCell` and this method holds the only handle
        // that could still be open when the row below is set.
        let written = {
            let mut stack = self.stack.stack_mut();
            crcbl::settings::apply(&mut stack, key, value, &mut self.audio)
        };
        if let Err(fault) = written {
            self.saved = SaveState::Failed(fault.to_string());
        }
    }

    /// The dotted key of one `[engine.video]` row.
    fn video_key(name: &str) -> String {
        format!("{}.{name}", crcbl::settings::VIDEO_NAMESPACE)
    }

    /// Writes a whole quality tier and re-reads the rows it moved.
    ///
    /// Through [`crcbl::settings::presets::select`], which is the path the
    /// console's `quality` command and `crcbl settings preset` already take.
    /// A tier is a set of `[engine.video]` values, and there is one table that
    /// spells them; a writer of its own here would be a second copy of it, and
    /// the first hand-edit of the table would leave the screen offering
    /// something no other caller does.
    ///
    /// **The re-read is the point of the row.** Every other setter moves one
    /// value this screen already holds; this one writes the whole preset behind
    /// the screen's back. It re-reads the render scale, antialiasing rung and fog
    /// switch into the rows this app draws; the shadow filter has no row here
    /// and remains persisted for the next scene-bearing app. The visible rows
    /// are drawn from [`Screen`]'s own
    /// `scale`, `antialiasing` and `effects` rather than from the stack.
    /// Leaving them stale would not merely show the wrong number: the next
    /// switch a player flipped would go through [`Screen::set_effects`], which
    /// writes *every* effect key from the set it holds, and would put the fog
    /// switch back to what it was before the tier landed.
    fn set_quality(&mut self, preset: QualityPreset) {
        // Scoped for `Screen::write`'s reason — a `SharedSettings` is a
        // `RefCell`, and the read below cannot open while this write is live.
        let written = {
            let mut stack = self.stack.stack_mut();
            crcbl::settings::presets::select(&mut stack, preset, &mut self.audio)
        };
        if let Err(fault) = written {
            self.saved = SaveState::Failed(fault.to_string());
        }
        self.edited();
        let (scale, antialiasing, effects) = {
            let stack = self.stack.stack();
            (
                crcbl::settings::render_scale(&stack),
                crcbl::settings::antialiasing(&stack).unwrap_or(crate::menu::DEFAULT_ANTIALIASING),
                crcbl::settings::video_effects(&stack),
            )
        };
        self.scale = scale;
        self.antialiasing = antialiasing;
        self.effects = effects;
        self.quality = Some(preset);
    }

    /// What the tier row says: every tier whose values the covered keys hold,
    /// or `custom`.
    ///
    /// Derived from the stack on every frame rather than remembered, which is
    /// [`crcbl::settings::presets`]' own rule — so a player who moves one of
    /// the rows below this one sees it turn to `custom` on the next frame
    /// instead of being told they are still on a tier they have left. It can
    /// name two tiers at once, for the reason
    /// [`label`](crcbl::settings::presets::label) gives: two columns of the
    /// table can hold the same values, and naming only the first would read as
    /// a write that went somewhere else.
    ///
    /// **No [`NEXT_START_MARK`](crate::menu::NEXT_START_MARK).** Every key a
    /// tier writes has a row of its own below with its own mark, and this row
    /// is a summary of those rows rather than a setting the run could be
    /// under.
    fn quality_hint(&self) -> String {
        crcbl::settings::presets::label(&self.stack.stack())
    }

    /// Moves the frame ceiling, writes its key and queues it for the running
    /// loop when it changed.
    ///
    /// [`Screen::set`]'s rule for the other half of the screen: one place a
    /// value changes, so the key and the unsaved marker cannot come apart.
    fn set_cap(&mut self, cap: FrameLimit) {
        let changed = self.cap != cap;
        self.cap = cap;
        if changed {
            self.pending_limit = Some(self.asked.clamped_to(cap));
        }
        self.edited();
        self.write(
            &Self::video_key(crcbl::settings::FRAME_LIMIT_KEY),
            &Value::Int(i64::from(cap.rate())),
        );
    }

    /// What the row says: the selected ceiling and the rate the game's own
    /// limit holds it to, where that is lower.
    ///
    /// The held-to rate is computed against the selected ceiling, so the row
    /// reports the game's own `asked` ceiling clamping it.
    fn cap_hint(&self) -> String {
        let mut hint = crate::menu::frame_cap_label(self.cap);
        let resolved = self.asked.clamped_to(self.cap);
        if resolved != self.cap {
            hint = format!(
                "{hint}, {} {}",
                crate::menu::HELD_MARK,
                crate::menu::frame_cap_label(resolved)
            );
        }
        hint
    }

    /// Moves the page anisotropy, writing the key and marking the file unsaved,
    /// on [`Screen::set_cap`]'s terms — and applied to nothing, since this
    /// sample draws no page. `apps/viewer` is where the key reaches
    /// `ForwardRenderer::set_anisotropy`.
    fn set_anisotropy(&mut self, anisotropy: f32) {
        self.anisotropy = anisotropy;
        self.edited();
        self.write(
            &Self::video_key(crcbl::settings::ANISOTROPIC_FILTERING_KEY),
            &Value::Float(anisotropy),
        );
    }

    /// What the row says: the anisotropy, and whether this run came up on it.
    ///
    /// Compared by bits rather than by `==`, so a `NaN` the file could never
    /// hold does not read as a change on every frame.
    fn anisotropy_hint(&self) -> String {
        let label = crate::menu::anisotropy_label(self.anisotropy);
        if self.anisotropy.to_bits() == self.opened_anisotropy.to_bits() {
            label
        } else {
            format!("{label} {}", crate::menu::NEXT_START_MARK)
        }
    }

    /// Moves the render scale, writing the key and marking the file unsaved,
    /// on [`Screen::set_cap`]'s terms — and applied to nothing, since this
    /// sample draws no scene. `apps/viewer` is where the key reaches
    /// `ForwardRenderer::set_render_scale`.
    ///
    /// Like [`Screen::set`] it does not touch `scale_handle`: the groove is
    /// the authority on where its handle is.
    fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.edited();
        self.write(
            &Self::video_key(crcbl::settings::RENDER_SCALE_KEY),
            &Value::Float(scale),
        );
    }

    /// What the groove says: the scale, and whether this run came up on it,
    /// compared by bits for [`Screen::anisotropy_hint`]'s reason.
    fn scale_hint(&self) -> String {
        let label = crate::menu::percent(self.scale);
        if self.scale.to_bits() == self.opened_scale.to_bits() {
            label
        } else {
            format!("{label} {}", crate::menu::NEXT_START_MARK)
        }
    }

    /// Moves the effect set, writing every effect key and marking the file
    /// unsaved, on [`Screen::set_cap`]'s terms — and applied to nothing, since
    /// this sample draws no scene.
    ///
    /// Every key rather than the one that flipped, because that is what
    /// `set_video_effects` writes and the file it leaves says what the player
    /// chose for each switch rather than only where they differed.
    fn set_effects(&mut self, effects: RenderEffects) {
        self.effects = effects;
        self.edited();
        for (key, effect) in crcbl::settings::VIDEO_KEYS {
            self.write(
                &Self::video_key(key),
                &Value::Bool(effects.contains(effect)),
            );
        }
    }

    /// Moves the antialiasing tier, writing the key and marking the file
    /// unsaved, on [`Screen::set_cap`]'s terms — and applied to nothing, since
    /// this sample draws no scene. `GpuContext::effect_request` is where the key
    /// reaches a renderer, one start later.
    fn set_antialiasing(&mut self, tier: Antialiasing) {
        self.antialiasing = tier;
        self.edited();
        self.write(
            &Self::video_key(crcbl::settings::ANTIALIASING_KEY),
            &Value::Enum(tier.name()),
        );
    }

    /// What the AA row says: the tier, and whether this run came up on it.
    fn antialiasing_hint(&self) -> String {
        let label = crate::menu::antialiasing_label(self.antialiasing);
        if self.antialiasing == self.opened_antialiasing {
            label.to_string()
        } else {
            format!("{label} {}", crate::menu::NEXT_START_MARK)
        }
    }

    /// What a switch says: on or off, and whether this run came up that way.
    fn effect_hint(&self, effect: RenderEffects) -> String {
        let on = self.effects.contains(effect);
        let label = crate::menu::switch_label(on);
        if on == self.opened_effects.contains(effect) {
            label.to_string()
        } else {
            format!("{label} {}", crate::menu::NEXT_START_MARK)
        }
    }

    /// A mouse button for the `CONTROLS` page: fed to its map, then shown to
    /// the flow, which captures it while listening — the order
    /// [`HostedGame::key_event`] keeps for a key.
    fn press(&mut self, button: crcbl::core::input::PointerButton, pressed: bool) {
        self.controls.actions_mut().mouse_button(button, pressed);
        self.controls.button(button, pressed);
    }

    /// The `CONTROLS` page's half of the frame: the profile written if the
    /// binds moved, every row and both panels' captions refreshed, and the
    /// menu this frame shows.
    ///
    /// The write comes first so the caption under the title reports the
    /// write this frame's change caused, not the one before it.
    fn reconcile_controls(&mut self, menus: &mut Menus) -> MenuKind {
        self.controls.persist();
        if let Some(menu) = menus.get_mut(MenuKind::Controls) {
            self.controls.refresh_page(crate::controls::IDS, menu);
        }
        if let Some(menu) = menus.get_mut(MenuKind::Conflict) {
            self.controls.refresh_conflict(menu);
        }
        match self.controls.capture() {
            crate::controls::Capture::Conflict { .. } => MenuKind::Conflict,
            crate::controls::Capture::Idle | crate::controls::Capture::Listening { .. } => {
                self.page
            }
        }
    }

    /// Writes the edited settings back to wherever they were read from.
    fn save(&mut self) {
        let source = self.store.source();
        self.save_to(source);
    }

    /// Writes them to `source` instead.
    ///
    /// The seam [`SettingsSource::Source`] exists for — "a browser store, a
    /// dedicated server's configuration directory, a test's own storage" — and
    /// the only way to watch this screen write a file without it being whichever
    /// home directory the run happens to execute in. [`Store`] deliberately has
    /// no arm for it: a borrowed source would put a lifetime on the hosted game
    /// and therefore on the loop.
    pub fn save_to(&mut self, source: SettingsSource<'_>) {
        self.saved = match source.save(APP_NAME, &self.stack.stack()) {
            Ok(true) => SaveState::Saved,
            Ok(false) => SaveState::Nowhere,
            Err(error) => SaveState::Failed(error.to_string()),
        };
    }

    /// Puts every setting back to what a file that says nothing means — every
    /// bus at unity, no frame ceiling, the engine's own anisotropy, the whole
    /// extent, every effect allowed and the game's own antialiasing tier —
    /// which is what a player asking for the defaults is asking for.
    ///
    /// **The tier is written rather than removed**, which is the one place this
    /// falls short of an absent key: the key has no word for "unpicked", so a
    /// reset names the rung an absent key would have meant. A later change to
    /// `RenderEffects::DEFAULT_STACK` would leave that file holding the old
    /// rung, which is the same bargain `set_video_effects` makes when it writes
    /// `true` for an effect the player kept.
    fn reset(&mut self) {
        for bus in Bus::ALL {
            self.set(bus, 1.0);
        }
        self.set_cap(FrameLimit::unlimited());
        self.set_anisotropy(DEFAULT_ANISOTROPY);
        self.set_scale(1.0);
        self.set_effects(RenderEffects::all());
        self.set_antialiasing(crate::menu::DEFAULT_ANTIALIASING);
    }
}

/// options' half of the frame, and nothing else.
impl HostedGame for Screen {
    /// Nothing this sample does can end a run. See [`OptionsError`].
    type Error = core::convert::Infallible;
    type Gpu = Gpu;
    type MenuKind = MenuKind;
    type MenuAction = Action;
    type Summary = Summary;

    const NAME: &'static str = APP_NAME;

    /// The screen with every fader at unity.
    ///
    /// **Not where the player's file arrives.** This is a `fn()` with no
    /// receiver — the engine builds the set before it has a game — so the
    /// handles start at the top of their travel and
    /// [`menu_kind`](Self::menu_kind) walks them down to the gains this screen
    /// opened with. That runs in `draw_menu`, before the menu is laid out and
    /// handed to either pass, so no frame is ever drawn with a fader in the
    /// wrong place.
    fn menus() -> Menus {
        crate::menu::menus(&Bus::ALL.map(|bus| (bus, 1.0)))
    }

    /// Nothing to simulate: a metronome, a counter and one line to log.
    ///
    /// `docs/samples.md` exempts this sample from rules 2 and 10
    /// by name — no game state, no `World`, no `GameModule`, because the
    /// settings are the content — so what the tick does is keep the two clocks
    /// a settings screen still needs.
    ///
    /// The **count** is the heartbeat, and the heartbeat is what tells a paused
    /// loop from a running one from outside the process: the windowed harness
    /// and the browser gate both read it, and neither can ask this sample
    /// anything else, since a settings screen at rest looks exactly like a
    /// settings screen whose loop has stopped.
    ///
    /// The **metronome** is the effects bus's content. It runs on the fixed
    /// tick rather than on the frame, so the repeating effect keeps its period
    /// whatever the display is doing — and a paused loop, which runs no ticks,
    /// stops it, which is what a player pressing `ESC` is asking for.
    fn tick(&mut self, _gpu: &mut Gpu, tick_dt: f64) {
        self.ticks += 1;
        // The tick is the map's clock for an edge, as it is a game's.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a tick is a fraction of a second, well inside f32"
        )]
        self.controls.actions_mut().begin_tick(tick_dt as f32);
        self.audio.advance(tick_dt);
        self.log_heartbeat();
    }

    /// The keys the loop and the menu leave, for the `CONTROLS` page's map —
    /// and, while that page listens, every key, Escape and the menu's own
    /// included. See [`crate::controls`].
    fn key_event(&mut self, key: KeyCode, pressed: bool) {
        self.controls.actions_mut().key_event(key, pressed);
        self.controls.key(key, pressed);
    }

    /// Every button but the primary one, for the `CONTROLS` page.
    fn button_event(&mut self, button: crcbl::core::input::PointerButton, pressed: bool) {
        self.press(button, pressed);
    }

    /// The primary button, which the loop reports as part of the pointer: a
    /// press over no panel, or any press while the `CONTROLS` page listens.
    fn pointer_event(&mut self, pointer: crcbl::engine::PointerUpdate) {
        let primary = crcbl::core::input::PointerButton::Left;
        if pointer.pressed {
            self.press(primary, true);
        }
        if pointer.released {
            self.press(primary, false);
        }
    }

    /// The pads, for the `CONTROLS` page.
    fn gamepad_event(&mut self, event: &crcbl::input::GamepadEvent) {
        self.controls.actions_mut().gamepad_event(event);
        self.controls.pad(event);
    }

    /// While the `CONTROLS` page listens for the input to bind.
    fn captures_input(&self) -> bool {
        self.controls.listening()
    }

    /// The `CONTROLS` page's map, so the console's `bind` rebinds the actions
    /// this screen lists — and the profile follows, by
    /// [`Rebinder::persist`](crcbl::rebind::Rebinder::persist)'s rule.
    fn actions(&mut self) -> Option<&mut crcbl::input::ActionMap> {
        Some(self.controls.actions_mut())
    }

    /// The settings the console edits: this screen's own, so the two are one
    /// file.
    ///
    /// The seam [`HostedGame::settings`] exists for, and the only override of
    /// it in the workspace — this is the one sample with a settings screen.
    fn settings(&self) -> Option<SharedSettings> {
        Some(self.stack.clone())
    }

    /// The gain stage the console's `[engine.audio]` keys move — **and the
    /// fader that shows it**.
    ///
    /// The mixer through [`Stage`](crcbl::settings::Stage), which is the seam
    /// this screen's own rows already write gains through — so a bus moved from
    /// the console and a bus moved by dragging a fader take one path into the
    /// mixer rather than two.
    ///
    /// The **key** is already written by the time this is called: the console's
    /// binding wrote it into the stack this screen shares, and
    /// [`Loop::drain_console`](crcbl::engine::Loop) hands the gain here
    /// afterwards. So what is left is the screen's own copy of it, and putting
    /// it back is what makes [`Screen::menu_kind`](HostedGame::menu_kind)'s
    /// other direction walk the groove down to where the console put the gain.
    ///
    /// It counts as an edit, on `Screen::set`'s terms: a setting on this
    /// screen changed and the file on disk no longer says what the stack does,
    /// which is what the `SAVE` row is for.
    fn set_bus_gain(&mut self, bus: Bus, gain: f32) -> Result<(), crcbl::settings::Unsupported> {
        self.gains[bus.index()] = gain;
        self.edited();
        crcbl::settings::Stage::set_bus_gain(&mut self.audio, bus, gain)
    }

    fn menu_action(id: crcbl::ui::WidgetId) -> Option<Action> {
        match id {
            crate::menu::SAVE_ID => Some(Action::Save),
            crate::menu::RESET_ID => Some(Action::Reset),
            crate::controls::CONTROLS_ID => Some(Action::Controls),
            crate::controls::BACK_ID => Some(Action::Back),
            crate::controls::RESET_CONTROLS_ID => Some(Action::ResetControls),
            crate::controls::SWAP_ID => Some(Action::Swap),
            crate::controls::CANCEL_ID => Some(Action::Cancel),
            id if let Some(index) = crate::controls::action_of(id) => Some(Action::Rebind(index)),
            // A groove, a cycler or a switch. None of them fires — a value row
            // reports nothing from either device — so the `None` here is
            // unreachable through the loop; it is there because the ids exist
            // and a catch-all that swallowed a real button would be silent.
            _ => None,
        }
    }

    fn apply(&mut self, action: Action) {
        // One click for the press, before the action: `RESET` moves six gains
        // through `set`, and a click per gain would be six clicks for one
        // keypress.
        self.audio.click();
        match action {
            Action::Save => self.save(),
            Action::Reset => self.reset(),
            Action::Controls => self.page = MenuKind::Controls,
            Action::Back => {
                self.controls.cancel();
                self.page = MenuKind::Settings;
            }
            Action::Rebind(index) => self.controls.listen(index),
            Action::ResetControls => self.controls.reset(),
            Action::Swap => self.controls.swap(),
            Action::Cancel => self.controls.cancel(),
        }
    }

    /// **The whole of this sample's frame: every value row reconciled both
    /// ways.**
    ///
    /// A drag moves a handle and the gain has to follow; a `RESET` moves the
    /// gain and the handle has to follow. Both directions run here, in that
    /// order, and which one wins is decided by a comparison that cannot be
    /// fooled — `handles` is the number the widget itself last held, so a
    /// difference is the pointer and nothing else. The cyclers are the same
    /// shape with a rung for a handle: the widget's choice is compared with
    /// the rung the screen's value sits on, a difference is a key or a click,
    /// and the widget is put back on the value's rung afterwards — which is
    /// where [`crate::menu::stepped`]'s off-ladder rule needs it to be.
    fn menu_kind(&mut self, menus: &mut Menus, _paused: bool) -> MenuKind {
        if let Some(menu) = menus.get_mut(MenuKind::Settings) {
            // **The tier row's step, read before everything under it.**
            // Choosing a tier writes the render scale, the antialiasing rung
            // and the fog switch, and `set_quality` re-reads all three into
            // this screen; the blocks below draw their rows from exactly those
            // fields. Reading the step first is what puts a chosen tier on the
            // rows it moved in the frame it was chosen rather than a frame
            // later.
            //
            // Only the step is read here. Where the widget is put back and what
            // the row says are the last thing this pass does, because both are
            // derived from the covered keys and a row further down may move one
            // of them — see the tail of this method.
            //
            // `placed` guards the first frame as it does the faders: the set is
            // born on the bottom rung and the file may say otherwise, which is
            // a placement rather than a step.
            let parked = crate::menu::quality_rung(self.quality);
            if let Some(chosen) = menu.cycler(crate::menu::QUALITY_ID)
                && self.placed
                && chosen != parked
            {
                self.set_quality(crate::menu::quality_stepped(chosen));
                // **Every row below has just had its value written behind its
                // widget's back**, so for the rest of this pass a widget that
                // disagrees with its value is a placement and not a step —
                // which is the first frame's situation exactly, and `placed` is
                // the flag that already says so. Without this the antialiasing
                // cycler and the fog switch would each read the tier's write as
                // a press of their own and undo it in the frame it landed. It
                // goes back on at the end of the pass, below.
                self.placed = false;
            }

            for bus in Bus::ALL {
                let id = crate::menu::fader_id(bus);
                match menu.slider(id) {
                    Some(position) if self.placed && position != self.handles[bus.index()] => {
                        self.set(bus, crate::menu::gain_at(position));
                        // The handle the widget holds, not the one `set`
                        // derived: a drag is the authority on where the handle
                        // is, and writing the derived one back would fight the
                        // pointer for the rest of the drag.
                        self.handles[bus.index()] = position;
                        self.audio.fader_moved(bus, position);
                    }
                    _ => {
                        // The other direction: the gain moved — `RESET`, or the
                        // first frame's walk down from unity — and the fader
                        // has to follow it.
                        menu.set_slider(id, crate::menu::handle_at(self.gains[bus.index()]));
                        // Read back rather than assumed: the widget clamps, and
                        // a handle this screen believes is somewhere the widget
                        // is not reads as a drag on the very next frame.
                        if let Some(position) = menu.slider(id) {
                            self.handles[bus.index()] = position;
                            // Silent, and it carries the click's mark with the
                            // handle — a `RESET` is not a drag, and leaving the
                            // mark behind would click on the next drag's very
                            // first frame.
                            self.audio.fader_placed(bus, position);
                        }
                    }
                }
                // Every frame and unconditionally, so the number beside the
                // groove is the gain that would be written if `SAVE` were
                // pressed now.
                menu.set_item_hint(
                    id,
                    crate::menu::fader_hint(self.gains[bus.index()], Audio::sounds(bus)),
                );
            }
            // The scale groove, reconciled both ways on the faders' rule — and
            // silently, since the detent click is a bus's and this is no bus.
            let id = crate::menu::RENDER_SCALE_ID;
            match menu.slider(id) {
                Some(position) if self.placed && position != self.scale_handle => {
                    self.set_scale(crate::menu::scale_at(position));
                    self.scale_handle = position;
                }
                _ => {
                    menu.set_slider(id, crate::menu::scale_handle_at(self.scale));
                    if let Some(position) = menu.slider(id) {
                        self.scale_handle = position;
                    }
                }
            }
            menu.set_item_hint(id, self.scale_hint());

            // The cap's cycler. `placed` guards the first frame here as it
            // does the faders: the set is born on no ceiling and the file may
            // say otherwise, which is a placement rather than a step.
            let id = crate::menu::FRAME_CAP_ID;
            let rung = crate::menu::frame_cap_rung(self.cap);
            if let Some(chosen) = menu.cycler(id)
                && self.placed
                && chosen != rung
            {
                let forward = chosen == (rung + 1) % crate::menu::FRAME_CAPS.len();
                self.set_cap(crate::menu::frame_cap_stepped(self.cap, forward, chosen));
            }
            menu.set_cycler(id, crate::menu::frame_cap_rung(self.cap));
            menu.set_item_hint(id, self.cap_hint());

            // The anisotropy's, on the same terms.
            let id = crate::menu::ANISOTROPY_ID;
            let rung = crate::menu::anisotropy_rung(self.anisotropy);
            if let Some(chosen) = menu.cycler(id)
                && self.placed
                && chosen != rung
            {
                let forward = chosen == (rung + 1) % crate::menu::ANISOTROPIES.len();
                self.set_anisotropy(crate::menu::anisotropy_stepped(
                    self.anisotropy,
                    forward,
                    chosen,
                ));
            }
            menu.set_cycler(id, crate::menu::anisotropy_rung(self.anisotropy));
            menu.set_item_hint(id, self.anisotropy_hint());

            // The antialiasing ladder's, on the same terms — and simpler than
            // the two above, because every value the key reads is a rung: there
            // is no `stepped` to consult about where a value between rungs
            // lands, so the rung the widget chose *is* the answer.
            let id = crate::menu::ANTIALIASING_ID;
            let rung = crate::menu::antialiasing_rung(self.antialiasing);
            if let Some(chosen) = menu.cycler(id)
                && self.placed
                && chosen != rung
            {
                self.set_antialiasing(crate::menu::antialiasing_stepped(chosen));
            }
            menu.set_cycler(id, crate::menu::antialiasing_rung(self.antialiasing));
            menu.set_item_hint(id, self.antialiasing_hint());

            // The switches: two rungs each, so any move is a flip. Every key
            // is written once for however many flipped this frame.
            let mut effects = self.effects;
            for (index, (_, effect)) in crcbl::settings::VIDEO_KEYS.iter().enumerate() {
                let id = crate::menu::effect_id(index);
                if let Some(chosen) = menu.cycler(id)
                    && self.placed
                    && chosen != crate::menu::switch_rung(effects.contains(*effect))
                {
                    effects.toggle(*effect);
                }
            }
            if effects != self.effects {
                self.set_effects(effects);
            }
            for (index, (_, effect)) in crcbl::settings::VIDEO_KEYS.iter().enumerate() {
                let id = crate::menu::effect_id(index);
                menu.set_cycler(id, crate::menu::switch_rung(self.effects.contains(*effect)));
                menu.set_item_hint(id, self.effect_hint(*effect));
            }
            // **The tier row, placed and captioned last.** Both halves are
            // derived from the covered keys, and a row below this one may have
            // moved one of them earlier in this very pass — so reading them at
            // the top, where the step is read, would leave the row a frame
            // behind the switch a player just flipped.
            //
            // The parked rung is only re-derived once the covered keys have
            // stopped holding it; see [`Screen::quality`] for why it is
            // remembered rather than computed from the stack every frame.
            let held = crcbl::settings::presets::current_values(&self.stack.stack());
            if !self.quality.is_some_and(|tier| tier.values() == held) {
                self.quality = crcbl::settings::presets::selected(&self.stack.stack());
            }
            menu.set_cycler(
                crate::menu::QUALITY_ID,
                crate::menu::quality_rung(self.quality),
            );
            menu.set_item_hint(crate::menu::QUALITY_ID, self.quality_hint());

            // **The two display rows, which ask rather than write.** Each sits
            // on the word the stack holds — the value the player kept, or what
            // an absent key means — and a step is handed to the loop as an ask;
            // the cycler goes back on the kept word at once, and moves to the
            // new one only if the player keeps it on the engine's prompt. Not
            // an edit: there is nothing for `SAVE` to write, since a kept
            // change is written by the loop.
            let (kept_mode, kept_pacing) = {
                let stack = self.stack.stack();
                (
                    crcbl::settings::display_mode(&stack).unwrap_or_default(),
                    crcbl::settings::present_mode(&stack).unwrap_or_default(),
                )
            };
            for (slot, (id, key, words, kept)) in [
                (
                    crate::menu::DISPLAY_MODE_ID,
                    crcbl::settings::DISPLAY_MODE_KEY,
                    crcbl::settings::DISPLAY_MODE_NAMES.as_slice(),
                    crate::menu::display_mode_rung(kept_mode),
                ),
                (
                    crate::menu::PRESENT_MODE_ID,
                    crcbl::settings::PRESENT_MODE_KEY,
                    crcbl::settings::PRESENT_MODE_NAMES.as_slice(),
                    crate::menu::present_mode_rung(kept_pacing),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(chosen) = menu.cycler(id)
                    && chosen != self.display_rungs[slot]
                {
                    self.pending_change = Some((Self::video_key(key), Value::Enum(words[chosen])));
                }
                menu.set_cycler(id, kept);
                menu.set_item_hint(id, words[kept]);
                self.display_rungs[slot] = kept;
            }

            menu.set_item_hint(crate::menu::SAVE_ID, self.saved.hint());
            self.placed = true;
        }
        self.reconcile_controls(menus)
    }

    fn take_pending_frame_limit(&mut self) -> Option<FrameLimit> {
        self.pending_limit.take()
    }

    fn take_pending_change(&mut self) -> Option<(String, Value)> {
        self.pending_change.take()
    }

    /// The screen is a menu, so there is nothing for this sample to put in the
    /// draw list. The engine's own overlay is what fills it.
    fn draw(
        &mut self,
        _gpu: &mut Gpu,
        _draw_list: &mut crcbl::ui::draw_list::DrawList,
        _frame: FrameInfo,
    ) {
    }

    /// The audio section, which is this sample's only live system, and the
    /// settings file as it stands.
    ///
    /// The engine's own sections carry the frame times and the GPU; what only
    /// this sample can report is whether its cues are reaching a mixer, which
    /// is the thing a fader is claiming to control — and what the file holds,
    /// every key of it, which is the thing `SAVE` is claiming to write. See
    /// [`crate::view`].
    fn debug_sections(&self, panel: &mut crcbl::ui::DebugPanel) {
        panel.add(&self.audio);
        panel.add(&crate::view::FileView(&self.stack.stack()));
    }

    fn summary(&self, run: RunSummary) -> Summary {
        Summary {
            run,
            edits: self.edits,
            saved: self.saved.clone(),
        }
    }

    fn log_summary(summary: &Summary) {
        crcbl::log::info!(
            "options: {} frames, {} edit(s), {} ({:?})",
            summary.run.frames,
            summary.edits,
            summary.saved,
            summary.run.exit,
        );
    }
}

// ---- polled start-up ---------------------------------------------------------

crcbl::impl_pending_loop!(
    running: Loop,
    gpu: Gpu,
    options: Options,
    error: OptionsError,
    window: |shell, clock, options| open_the_window(
        shell,
        clock,
        options.common.display_mode(),
        options.common.size,
    ),
    context: |_options| (),
    assemble: |booted, options| Ok(assemble(booted, options)),
);

// ---- tests -------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crcbl::store::StorageSource as _;
    use crcbl::store::settings::SETTINGS_FILE;

    /// A settings file holding `toml`, with nothing behind it but memory.
    fn settings_file(toml: &str) -> crcbl::store::MemoryStorage {
        let storage = crcbl::store::MemoryStorage::new();
        storage
            .write(std::path::Path::new(SETTINGS_FILE), toml.as_bytes())
            .expect("memory storage accepts every write");
        storage
    }

    /// A screen over `toml`, with the menu set the loop would have built.
    fn screen(toml: &str) -> (Screen, Menus) {
        let storage = settings_file(toml);
        (
            Screen::over(
                SettingsStack::from_storage(&storage),
                Store::None,
                FrameLimit::unlimited(),
            ),
            Screen::menus(),
        )
    }

    /// One turn of the only callback this sample does anything in.
    fn reconcile(screen: &mut Screen, menus: &mut Menus) {
        assert_eq!(
            screen.menu_kind(menus, false),
            MenuKind::Settings,
            "the screen is shown on every frame, paused or not",
        );
    }

    fn handle(menus: &mut Menus, bus: Bus) -> f32 {
        menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .slider(crate::menu::fader_id(bus))
            .expect("every bus has a fader")
    }

    /// The choice a cycler row holds.
    fn rung(menus: &mut Menus, id: crcbl::ui::WidgetId) -> usize {
        menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .cycler(id)
            .expect("the row is a cycler")
    }

    /// One arrow press on a cycler row, as the loop's menu pass delivers it:
    /// the row highlighted, then nudged. The screen reads it on the next
    /// [`reconcile`].
    fn step(menus: &mut Menus, id: crcbl::ui::WidgetId, forward: bool) -> bool {
        let menu = menus.get_mut(MenuKind::Settings).expect("the one menu");
        assert!(menu.select_id(id), "no row {id}");
        menu.nudge_cycler(forward)
    }

    /// `ENTER` on a cycler row: forward, and round the end.
    fn press(menus: &mut Menus, id: crcbl::ui::WidgetId) {
        let menu = menus.get_mut(MenuKind::Settings).expect("the one menu");
        assert!(menu.select_id(id), "no row {id}");
        assert_eq!(menu.activate(), None, "a cycler fired an id");
    }

    /// The settings variable named `name`, as the console reaches it.
    fn binding(name: &str) -> &'static crcbl::console::Binding {
        crcbl::settings::console_bindings()
            .iter()
            .copied()
            .find(|binding| binding.name() == name)
            .unwrap_or_else(|| panic!("the engine declares no `{name}` variable"))
    }

    /// The gain a settings variable read back as.
    fn gain_of(value: Value) -> f32 {
        match value {
            Value::Float(gain) => gain,
            other => panic!("an `[engine.audio]` key is a float, not {other:?}"),
        }
    }

    fn hint(menus: &mut Menus, id: crcbl::ui::WidgetId) -> String {
        menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .items()
            .iter()
            .find(|item| item.id == id)
            .expect("the row")
            .hint
            .clone()
    }

    /// **The player's file reaches the faders before a frame is drawn.**
    ///
    /// `HostedGame::menus` is a `fn()` and cannot see a settings stack, so the
    /// set is born at unity; this is the walk down to what the file said, and
    /// it happens in `draw_menu` before the menu is laid out.
    #[test]
    fn a_screen_opens_with_every_fader_where_the_file_left_it() {
        let (mut screen, mut menus) = screen("[engine.audio]\nmusic_volume = 0.25\n");
        assert_eq!(screen.gain(Bus::Music), 0.25);
        assert_eq!(screen.gain(Bus::Sfx), 1.0, "an absent key is unity");

        assert_eq!(
            handle(&mut menus, Bus::Music),
            1.0,
            "the set is born at unity"
        );
        reconcile(&mut screen, &mut menus);
        assert!(
            (handle(&mut menus, Bus::Music) - 0.5).abs() < 1e-5,
            "a quarter of the amplitude is half the travel",
        );
        assert_eq!(hint(&mut menus, crate::menu::fader_id(Bus::Music)), "25%");
        assert_eq!(screen.edits(), 0, "placing a handle is not an edit");
    }

    /// A drag writes the key, and the key is the one a start-up reads.
    #[test]
    fn moving_a_fader_writes_the_key_that_start_up_reads_back() {
        let (mut screen, mut menus) = screen("");
        reconcile(&mut screen, &mut menus);

        menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .set_slider(crate::menu::fader_id(Bus::Music), 0.5);
        reconcile(&mut screen, &mut menus);

        assert!((screen.gain(Bus::Music) - 0.25).abs() < 1e-6);
        assert_eq!(screen.edits(), 1);
        assert_eq!(screen.saved(), &SaveState::Unsaved);
        let read_back = crcbl::settings::audio_gains(&screen.stack());
        assert!(
            (read_back[Bus::Music.index()].1 - 0.25).abs() < 1e-6,
            "the screen moved a fader without writing the key it is for",
        );
        assert_eq!(
            read_back[Bus::Sfx.index()].1,
            1.0,
            "one fader moved one bus",
        );
    }

    /// **The round trip this sample exists for**, with a store standing in for
    /// the player's config directory: set it, write it, open it again, and the
    /// fader is where it was left.
    #[test]
    fn a_saved_gain_is_still_there_when_the_screen_opens_again() {
        let storage = crcbl::store::MemoryStorage::new();
        let mut screen = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        let mut menus = Screen::menus();
        reconcile(&mut screen, &mut menus);

        menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .set_slider(crate::menu::fader_id(Bus::Ambience), 0.5);
        reconcile(&mut screen, &mut menus);
        screen.save_to(SettingsSource::Source(&storage));
        assert_eq!(screen.saved(), &SaveState::Saved);

        let reopened = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        assert!(
            (reopened.gain(Bus::Ambience) - 0.25).abs() < 1e-6,
            "the restart read back {} rather than the quarter that was saved",
            reopened.gain(Bus::Ambience),
        );
        assert_eq!(reopened.gain(Bus::Music), 1.0, "nothing else moved");
    }

    /// **The other half of the round trip: the key reaches a gain stage.**
    ///
    /// Every other test here reads the number back off the stack, which a
    /// screen that showed a level it never applied would pass exactly as well.
    /// This one reads it off the mixer the voices are multiplied by.
    #[test]
    fn moving_a_fader_moves_the_gain_stage_and_not_only_the_key() {
        let (mut screen, mut menus) = screen("");
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            screen.audio.bus_gain(Bus::Music),
            1.0,
            "an empty file is unity"
        );

        menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .set_slider(crate::menu::fader_id(Bus::Music), 0.5);
        reconcile(&mut screen, &mut menus);

        assert!(
            (screen.audio.bus_gain(Bus::Music) - 0.25).abs() < 1e-6,
            "the mixer is at {} while the screen shows {}",
            screen.audio.bus_gain(Bus::Music),
            screen.gain(Bus::Music),
        );
        assert_eq!(
            screen.audio.bus_gain(Bus::Sfx),
            1.0,
            "one fader moved one stage",
        );
    }

    /// A screen opened over a file has the mixer on that file's gains before
    /// anything is reconciled — the faders walk down to the file, the levels do
    /// not have to.
    #[test]
    fn a_screen_opens_with_the_mixer_already_on_the_file_s_gains() {
        let (screen, _) = screen("[engine.audio]\nmusic_volume = 0.25\n");
        assert!((screen.audio.bus_gain(Bus::Music) - 0.25).abs() < 1e-6);
    }

    /// **A fader that moves nothing audible says so.**
    ///
    /// Options' exit criteria want a control with no
    /// implementation labelled as such, and two of the six buses have no cue —
    /// see [`crate::audio`]. Without the mark they are indistinguishable from
    /// audio that is broken.
    #[test]
    fn a_bus_with_nothing_on_it_says_so_beside_its_gain() {
        let (mut screen, mut menus) = screen("");
        reconcile(&mut screen, &mut menus);

        for bus in Bus::ALL {
            let hint = hint(&mut menus, crate::menu::fader_id(bus));
            assert_eq!(
                hint.contains(crate::menu::SILENT_MARK),
                !Audio::sounds(bus),
                "{bus:?}'s row reads {hint:?}",
            );
        }
    }

    /// A headless run must not write into whichever home directory it is
    /// executing in — and a player who pressed `SAVE` has to be told which
    /// happened. The row says so rather than the log.
    #[test]
    fn a_run_with_nowhere_to_save_says_so_on_the_button() {
        let (mut screen, mut menus) = screen("");
        assert_eq!(Store::for_run(true), Store::None);
        assert_eq!(Store::for_run(false), Store::Platform);

        screen.apply(Action::Save);
        assert_eq!(screen.saved(), &SaveState::Nowhere);
        reconcile(&mut screen, &mut menus);
        assert_eq!(hint(&mut menus, crate::menu::SAVE_ID), "NOWHERE TO SAVE");
    }

    /// `RESET` is every bus back to unity — which is what an absent key means,
    /// so it is the defaults rather than a set of zeroes.
    #[test]
    fn reset_puts_every_bus_back_to_unity_and_the_faders_follow() {
        let (mut screen, mut menus) =
            screen("[engine.audio]\nmusic_volume = 0.25\nvoice_volume = 0.0\n");
        reconcile(&mut screen, &mut menus);

        screen.apply(Action::Reset);
        reconcile(&mut screen, &mut menus);

        for bus in Bus::ALL {
            assert_eq!(screen.gain(bus), 1.0, "{bus:?} did not go back to unity");
            assert_eq!(
                handle(&mut menus, bus),
                1.0,
                "{bus:?}'s fader did not follow"
            );
        }
        assert_eq!(screen.saved(), &SaveState::Unsaved);
    }

    /// The buttons are the only ids that fire, and a fader never does.
    #[test]
    fn only_the_buttons_name_an_action() {
        assert_eq!(
            Screen::menu_action(crate::menu::SAVE_ID),
            Some(Action::Save)
        );
        assert_eq!(
            Screen::menu_action(crate::menu::RESET_ID),
            Some(Action::Reset)
        );
        assert_eq!(Screen::menu_action(crate::menu::QUALITY_ID), None);
        assert_eq!(Screen::menu_action(crate::menu::FRAME_CAP_ID), None);
        assert_eq!(Screen::menu_action(crate::menu::ANISOTROPY_ID), None);
        assert_eq!(Screen::menu_action(crate::menu::ANTIALIASING_ID), None);
        for (index, (key, _)) in crcbl::settings::VIDEO_KEYS.iter().enumerate() {
            assert_eq!(
                Screen::menu_action(crate::menu::effect_id(index)),
                None,
                "{key}'s switch",
            );
        }
        for bus in Bus::ALL {
            assert_eq!(Screen::menu_action(crate::menu::fader_id(bus)), None);
        }
        assert_eq!(Screen::menu_action(crate::menu::RENDER_SCALE_ID), None);
    }

    /// **A display row asks the loop and writes nothing**: the step comes out
    /// of `take_pending_change` once, the stack does not hold the key, the
    /// row stays on the kept word, and it is not an edit for `SAVE`.
    #[test]
    fn a_display_row_asks_the_loop_to_confirm_rather_than_writing() {
        let (mut screen, mut menus) = screen("");
        reconcile(&mut screen, &mut menus);
        let key = format!(
            "{}.{}",
            crcbl::settings::VIDEO_NAMESPACE,
            crcbl::settings::DISPLAY_MODE_KEY
        );

        assert!(step(&mut menus, crate::menu::DISPLAY_MODE_ID, true));
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            HostedGame::take_pending_change(&mut screen),
            Some((key.clone(), Value::Enum("borderless"))),
            "the step was not handed to the loop",
        );
        assert_eq!(
            HostedGame::take_pending_change(&mut screen),
            None,
            "one step was handed over twice",
        );
        assert!(
            !screen.stack().contains(&key),
            "the row wrote a key the player has not kept",
        );
        assert_eq!(screen.edits(), 0, "an ask is not an edit for SAVE");
        assert_eq!(
            rung(&mut menus, crate::menu::DISPLAY_MODE_ID),
            0,
            "the row moved off the kept word before the player kept anything",
        );
        assert_eq!(hint(&mut menus, crate::menu::DISPLAY_MODE_ID), "windowed");
    }

    /// **The rows show what the player kept**: once the loop has written a
    /// kept change into the stack this screen shares, both rows sit on it —
    /// and a present-mode step asks for the word under the rung.
    #[test]
    fn the_display_rows_show_the_kept_value() {
        let (mut screen, mut menus) = screen("");
        reconcile(&mut screen, &mut menus);
        // What the loop's KEEP does to the shared stack.
        for (key, word) in [
            (crcbl::settings::DISPLAY_MODE_KEY, "borderless"),
            (crcbl::settings::PRESENT_MODE_KEY, "vsync"),
        ] {
            let mut stack = screen.stack.stack_mut();
            crcbl::settings::apply(
                &mut stack,
                &format!("{}.{key}", crcbl::settings::VIDEO_NAMESPACE),
                &Value::Enum(word),
                &mut crcbl::settings::Deferred::new(),
            )
            .expect("a word in the key's domain");
        }
        reconcile(&mut screen, &mut menus);
        assert_eq!(hint(&mut menus, crate::menu::DISPLAY_MODE_ID), "borderless");
        assert_eq!(rung(&mut menus, crate::menu::DISPLAY_MODE_ID), 1);
        assert_eq!(hint(&mut menus, crate::menu::PRESENT_MODE_ID), "vsync");
        assert_eq!(
            HostedGame::take_pending_change(&mut screen),
            None,
            "placing a row on a kept value asked for a change",
        );

        assert!(step(&mut menus, crate::menu::PRESENT_MODE_ID, true));
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            HostedGame::take_pending_change(&mut screen),
            Some((
                format!(
                    "{}.{}",
                    crcbl::settings::VIDEO_NAMESPACE,
                    crcbl::settings::PRESENT_MODE_KEY
                ),
                Value::Enum("adaptive"),
            )),
        );
    }

    /// **A switch round trips through the file, and flips only its own key.**
    ///
    /// An absent section allows everything; one press turns one effect off,
    /// writes every key so the file says what was chosen, and a screen opened
    /// over the same storage comes up with that effect off and the rest on.
    #[test]
    fn a_saved_switch_is_still_off_when_the_screen_opens_again() {
        let storage = crcbl::store::MemoryStorage::new();
        let mut screen = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        let mut menus = Screen::menus();
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            screen.effects(),
            RenderEffects::all(),
            "an absent section allows everything"
        );

        let shadows = crcbl::settings::VIDEO_KEYS
            .iter()
            .position(|(_, effect)| *effect == RenderEffects::SHADOWS)
            .expect("shadows has a key");
        // Back, from `on` to `off`: the arrow a player reaches for on a switch
        // that reads `< on`.
        assert!(step(&mut menus, crate::menu::effect_id(shadows), false));
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            screen.effects(),
            RenderEffects::all().difference(RenderEffects::SHADOWS),
            "one press flipped more than its own switch",
        );
        assert_eq!(screen.edits(), 1);
        assert_eq!(screen.saved(), &SaveState::Unsaved);

        screen.save_to(SettingsSource::Source(&storage));
        assert_eq!(screen.saved(), &SaveState::Saved);

        let reopened = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        assert_eq!(
            reopened.effects(),
            RenderEffects::all().difference(RenderEffects::SHADOWS),
            "the restart came up with a different set from the one saved",
        );
    }

    /// **A switch says when this run did not come up its way, and stops saying
    /// it when flipped back** — and a file that turned an effect off opens
    /// with that row reading `off` and nothing beside it.
    #[test]
    fn a_switch_this_run_is_not_under_says_so_and_stops_saying_it() {
        let (mut screen, mut menus) = screen("[engine.video]\nbloom = false\n");
        reconcile(&mut screen, &mut menus);
        let bloom = crcbl::settings::VIDEO_KEYS
            .iter()
            .position(|(_, effect)| *effect == RenderEffects::BLOOM)
            .expect("bloom has a key");
        let id = crate::menu::effect_id(bloom);
        assert_eq!(
            hint(&mut menus, id),
            crate::menu::switch_label(false),
            "a run opened with the effect off has nothing to add",
        );
        assert!(
            !hint(&mut menus, crate::menu::effect_id(0)).contains(crate::menu::NEXT_START_MARK),
            "an untouched switch wears the mark",
        );

        assert_eq!(rung(&mut menus, id), crate::menu::switch_rung(false));
        assert!(
            !step(&mut menus, id, false),
            "a switch already off stepped further off"
        );
        // `ENTER` goes round: off to on.
        press(&mut menus, id);
        reconcile(&mut screen, &mut menus);
        let marked = hint(&mut menus, id);
        assert!(
            marked.starts_with(crate::menu::switch_label(true))
                && marked.contains(crate::menu::NEXT_START_MARK),
            "the row reads {marked:?} for an effect this run did not come up with",
        );
        assert_eq!(rung(&mut menus, id), crate::menu::switch_rung(true));

        press(&mut menus, id);
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            hint(&mut menus, id),
            crate::menu::switch_label(false),
            "the mark stayed on a switch back where the run came up",
        );
    }

    /// `RESET` allows every effect again, and writes the keys to say so.
    #[test]
    fn reset_allows_every_effect_again() {
        let (mut screen, mut menus) = screen("[engine.video]\nbloom = false\nshadows = false\n");
        assert_eq!(
            screen.effects(),
            RenderEffects::all().difference(RenderEffects::BLOOM | RenderEffects::SHADOWS),
        );
        reconcile(&mut screen, &mut menus);

        screen.apply(Action::Reset);
        assert_eq!(screen.effects(), RenderEffects::all());
        assert_eq!(
            crcbl::settings::video_effects(&screen.stack()),
            RenderEffects::all(),
            "the screen reset a set it never wrote",
        );
    }

    /// **The frame cap round trips through the file, like a gain does.**
    ///
    /// Stepped on the screen, written to the key, and read back by a screen
    /// that opens over the same storage — the same claim
    /// `a_saved_gain_is_still_there_when_the_screen_opens_again` makes for
    /// `[engine.audio]`, for the first `[engine.video]` key to reach a screen.
    #[test]
    fn a_saved_frame_cap_is_still_there_when_the_screen_opens_again() {
        let storage = crcbl::store::MemoryStorage::new();
        let mut screen = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        assert_eq!(
            screen.cap(),
            FrameLimit::unlimited(),
            "an absent key is no cap"
        );
        let mut menus = Screen::menus();
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.edits(), 0, "placing the row is not an edit");

        // Off the top rung, `ENTER` goes round to the bottom.
        press(&mut menus, crate::menu::FRAME_CAP_ID);
        reconcile(&mut screen, &mut menus);
        let stepped = screen.cap();
        assert_eq!(
            stepped,
            crate::menu::FRAME_CAPS[0],
            "the first step off unlimited is the lowest rung",
        );
        assert_eq!(screen.edits(), 1);
        assert_eq!(screen.saved(), &SaveState::Unsaved);
        assert_eq!(
            HostedGame::take_pending_frame_limit(&mut screen),
            Some(stepped),
            "the persisted cap was not handed to the running loop",
        );
        assert_eq!(
            HostedGame::take_pending_frame_limit(&mut screen),
            None,
            "the persisted cap edit was handed over twice",
        );

        screen.save_to(SettingsSource::Source(&storage));
        assert_eq!(screen.saved(), &SaveState::Saved);

        let reopened = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        assert_eq!(
            reopened.cap(),
            stepped,
            "the restart came up on {:?} rather than the {stepped:?} that was saved",
            reopened.cap(),
        );
    }

    /// **Every cap edit reaches the loop once, held to the game's limit, and a
    /// live cap needs no restart mark.**
    ///
    /// `HostedGame::take_pending_frame_limit` is a drain: after each menu edit it
    /// hands the loop the game's requested limit held to the selected cap, then
    /// returns `None` until another edit. The selected cap remains in the screen
    /// and file, so the row can show both values. Taking the ladder all the way
    /// round proves lower selected caps pass through unchanged while `72` and
    /// unlimited remain held to `60`.
    #[test]
    fn cap_edits_hand_off_live_once_and_the_ladder_wraps() {
        let asked = FrameLimit::fps(60);
        let storage = settings_file("");
        let mut screen = Screen::over(SettingsStack::from_storage(&storage), Store::None, asked);
        let mut menus = Screen::menus();
        reconcile(&mut screen, &mut menus);
        let hint = |menus: &mut Menus| hint(menus, crate::menu::FRAME_CAP_ID);
        assert_eq!(
            hint(&mut menus),
            format!(
                "{}, {} {}",
                crate::menu::frame_cap_label(FrameLimit::unlimited()),
                crate::menu::HELD_MARK,
                crate::menu::frame_cap_label(asked),
            ),
            "the row did not show the game's requested limit holding unlimited",
        );

        for _ in 0..crate::menu::FRAME_CAPS.len() {
            press(&mut menus, crate::menu::FRAME_CAP_ID);
            reconcile(&mut screen, &mut menus);
            let selected = screen.cap();
            assert_eq!(
                HostedGame::take_pending_frame_limit(&mut screen),
                Some(asked.clamped_to(selected)),
                "the selected {selected:?} was not held to the game's requested {asked:?} limit",
            );
            assert_eq!(
                HostedGame::take_pending_frame_limit(&mut screen),
                None,
                "the same edit was handed over twice",
            );
            assert!(
                !hint(&mut menus).contains(crate::menu::NEXT_START_MARK),
                "a live cap still says it waits for the next start",
            );
        }

        assert_eq!(
            screen.cap(),
            FrameLimit::unlimited(),
            "the ladder did not wrap",
        );
    }

    /// **The row shows the rate the game's own limit holds the ceiling to,
    /// and only where they differ.**
    ///
    /// A file saying 240 in a binary launched at 60 runs at 60, and a file
    /// saying nothing runs at 60 too — both rows say so. A file saying 30 is
    /// the ceiling that wins, and the row has nothing to add. Stepping the
    /// ceiling recomputes the held-to rate against the new ceiling.
    #[test]
    fn the_row_shows_the_rate_the_games_own_limit_holds_the_ceiling_to() {
        let asked = FrameLimit::fps(60);
        let hint_of = |toml: &str| {
            let storage = settings_file(toml);
            let mut screen =
                Screen::over(SettingsStack::from_storage(&storage), Store::None, asked);
            let mut menus = Screen::menus();
            reconcile(&mut screen, &mut menus);
            (screen, menus)
        };
        let held = |cap: FrameLimit| {
            format!(
                "{}, {} {}",
                crate::menu::frame_cap_label(cap),
                crate::menu::HELD_MARK,
                crate::menu::frame_cap_label(asked),
            )
        };

        let (_, mut menus) = hint_of("[engine.video]\nframe_limit = 240\n");
        assert_eq!(
            hint(&mut menus, crate::menu::FRAME_CAP_ID),
            held(FrameLimit::fps(240)),
        );

        let (_, mut menus) = hint_of("");
        assert_eq!(
            hint(&mut menus, crate::menu::FRAME_CAP_ID),
            held(FrameLimit::unlimited()),
            "no ceiling still runs at the game's own limit",
        );

        let (mut screen, mut menus) = hint_of("[engine.video]\nframe_limit = 30\n");
        assert_eq!(
            hint(&mut menus, crate::menu::FRAME_CAP_ID),
            crate::menu::frame_cap_label(FrameLimit::fps(30)),
            "a ceiling under the game's limit is the rate, and says nothing more",
        );

        // Two steps up from 30 is 72, above the game's 60: held.
        for _ in 0..2 {
            assert!(step(&mut menus, crate::menu::FRAME_CAP_ID, true));
            reconcile(&mut screen, &mut menus);
        }
        assert_eq!(screen.cap(), FrameLimit::fps(72));
        assert_eq!(
            hint(&mut menus, crate::menu::FRAME_CAP_ID),
            held(FrameLimit::fps(72)),
        );
    }

    /// `RESET` is the defaults of the whole screen, not only of the faders.
    #[test]
    fn reset_takes_the_frame_cap_back_to_no_ceiling_too() {
        let (mut screen, mut menus) = screen("[engine.video]\nframe_limit = 60\n");
        assert_eq!(screen.cap(), FrameLimit::fps(60));
        reconcile(&mut screen, &mut menus);

        screen.apply(Action::Reset);
        assert_eq!(screen.cap(), FrameLimit::unlimited());
        assert_eq!(
            HostedGame::take_pending_frame_limit(&mut screen),
            Some(FrameLimit::unlimited()),
            "reset did not hand its cap to the running loop",
        );
        assert_eq!(
            HostedGame::take_pending_frame_limit(&mut screen),
            None,
            "reset handed the same cap over twice",
        );
        assert_eq!(
            crcbl::settings::frame_limit(&screen.stack()),
            FrameLimit::unlimited(),
            "the screen reset a number it never wrote",
        );
    }

    /// **The anisotropy round trips through the file, like the cap does.**
    ///
    /// Stepped on the screen, written to the key, and read back by a screen
    /// that opens over the same storage. An absent key is the engine's default,
    /// and the first step off it is the rung above — not the bottom of the
    /// ladder, which is where a step from the *cap's* absent value lands, since
    /// no ceiling is that ladder's top and eight is this one's middle.
    #[test]
    fn a_saved_anisotropy_is_still_there_when_the_screen_opens_again() {
        let storage = crcbl::store::MemoryStorage::new();
        let mut screen = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        assert_eq!(
            screen.anisotropy(),
            DEFAULT_ANISOTROPY,
            "an absent key is the engine's default"
        );
        let mut menus = Screen::menus();
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.edits(), 0, "placing the row is not an edit");

        assert!(step(&mut menus, crate::menu::ANISOTROPY_ID, true));
        reconcile(&mut screen, &mut menus);
        let stepped = screen.anisotropy();
        assert_eq!(
            stepped,
            crate::menu::ANISOTROPIES[crate::menu::anisotropy_rung(DEFAULT_ANISOTROPY) + 1],
            "the first step off the default is the rung above it",
        );
        assert_ne!(stepped, DEFAULT_ANISOTROPY);
        assert_eq!(screen.edits(), 1);
        assert_eq!(screen.saved(), &SaveState::Unsaved);

        screen.save_to(SettingsSource::Source(&storage));
        assert_eq!(screen.saved(), &SaveState::Saved);

        let reopened = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        assert_eq!(
            reopened.anisotropy(),
            stepped,
            "the restart came up on {} rather than the {stepped} that was saved",
            reopened.anisotropy(),
        );
    }

    /// **The row says when the anisotropy is not the one this run came up on,
    /// and a file value between rungs steps to the rung on either side.**
    ///
    /// The same mark the cap wears, for a related reason: nothing in this
    /// process samples a page, so a value chosen here reaches a sampler only
    /// where the next renderer opens over the key. A hand-written `6` sits on
    /// `4`'s rung and reads `6x`; one step up is `8`, and — from `6` again —
    /// one step back is `4`, not the `2` the widget landed on, which is what
    /// putting the widget back on the value's rung after every step is for.
    #[test]
    fn an_anisotropy_this_run_is_not_on_says_so_and_a_value_between_rungs_steps_either_way() {
        let (mut screen, mut menus) = screen("[engine.video]\nanisotropic_filtering = 6\n");
        assert_eq!(
            screen.anisotropy(),
            6.0,
            "the reader accepts what is in range"
        );
        reconcile(&mut screen, &mut menus);
        let hint = |menus: &mut Menus| hint(menus, crate::menu::ANISOTROPY_ID);
        assert_eq!(
            hint(&mut menus),
            crate::menu::anisotropy_label(6.0),
            "a run opened on its own value has nothing to add",
        );
        assert_eq!(
            rung(&mut menus, crate::menu::ANISOTROPY_ID),
            crate::menu::anisotropy_rung(6.0),
            "the widget was not placed on the file's rung",
        );

        assert!(step(&mut menus, crate::menu::ANISOTROPY_ID, true));
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.anisotropy(), 8.0, "six steps up to eight");
        let marked = hint(&mut menus);
        assert!(
            marked.contains(crate::menu::NEXT_START_MARK),
            "the row reads {marked:?} for an anisotropy this run is not on",
        );
        assert!(
            marked.contains(&crate::menu::anisotropy_label(8.0)),
            "the row reads {marked:?} rather than the value that was chosen",
        );

        // Round the whole ladder from eight lands on eight again — but the run
        // came up on six, which is not a rung, so the mark stays until the
        // screen is reset back to the file's own value.
        for _ in 0..crate::menu::ANISOTROPIES.len() {
            press(&mut menus, crate::menu::ANISOTROPY_ID);
            reconcile(&mut screen, &mut menus);
        }
        assert_eq!(screen.anisotropy(), 8.0, "the ladder did not wrap");
        assert!(hint(&mut menus).contains(crate::menu::NEXT_START_MARK));

        // And the other way from six: back is four.
        let (mut screen, mut menus) = self::screen("[engine.video]\nanisotropic_filtering = 6\n");
        reconcile(&mut screen, &mut menus);
        assert!(step(&mut menus, crate::menu::ANISOTROPY_ID, false));
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.anisotropy(), 4.0, "six steps back to four");
        assert_eq!(
            rung(&mut menus, crate::menu::ANISOTROPY_ID),
            crate::menu::anisotropy_rung(4.0),
            "the widget was left where it landed rather than on the value's rung",
        );
        assert_eq!(screen.edits(), 1);
    }

    /// **A hand-written rate steps to the rung on either side of it**, and the
    /// arrows stop at the ladder's ends where `ENTER` goes round.
    #[test]
    fn a_rate_between_rungs_steps_either_way_and_the_arrows_stop_at_the_ends() {
        let id = crate::menu::FRAME_CAP_ID;
        let (mut screen, mut menus) = screen("[engine.video]\nframe_limit = 90\n");
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            hint(&mut menus, id),
            crate::menu::frame_cap_label(FrameLimit::fps(90)),
            "the row reads the file's rate, not a rung",
        );
        assert!(step(&mut menus, id, true));
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.cap(), FrameLimit::fps(120), "90 steps up to 120");

        let (mut screen, mut menus) = self::screen("[engine.video]\nframe_limit = 90\n");
        reconcile(&mut screen, &mut menus);
        assert!(step(&mut menus, id, false));
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.cap(), FrameLimit::fps(72), "90 steps back to 72");
        assert_eq!(
            crcbl::settings::frame_limit(&screen.stack()),
            FrameLimit::fps(72),
            "the step did not reach the key",
        );

        // No ceiling is the top rung: Right stays, ENTER goes round.
        let (mut screen, mut menus) = self::screen("");
        reconcile(&mut screen, &mut menus);
        assert!(
            !step(&mut menus, id, true),
            "the top rung stepped further up"
        );
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.cap(), FrameLimit::unlimited());
        assert_eq!(screen.edits(), 0, "a refused step was written as an edit");
        press(&mut menus, id);
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.cap(), crate::menu::FRAME_CAPS[0]);
        assert!(
            !step(&mut menus, id, false),
            "the bottom rung stepped further down"
        );
    }

    /// Round the ladder from a value that is a rung brings the mark back off,
    /// which is what tells a mark from a flag that is only ever set.
    #[test]
    fn stepping_round_the_anisotropy_ladder_brings_the_mark_off_again() {
        let (mut screen, mut menus) = screen("");
        reconcile(&mut screen, &mut menus);
        press(&mut menus, crate::menu::ANISOTROPY_ID);
        reconcile(&mut screen, &mut menus);
        assert!(
            hint(&mut menus, crate::menu::ANISOTROPY_ID).contains(crate::menu::NEXT_START_MARK)
        );

        for _ in 1..crate::menu::ANISOTROPIES.len() {
            press(&mut menus, crate::menu::ANISOTROPY_ID);
            reconcile(&mut screen, &mut menus);
        }
        assert_eq!(screen.anisotropy(), DEFAULT_ANISOTROPY);
        assert_eq!(
            hint(&mut menus, crate::menu::ANISOTROPY_ID),
            crate::menu::anisotropy_label(DEFAULT_ANISOTROPY),
            "the mark stayed on a value the run came up on",
        );
    }

    /// **The scale groove is placed from the file before it is read as a drag,
    /// a drag writes the key, and the row says the run is not under it.**
    ///
    /// The faders' first-frame rule, for the one groove that is not a fader: a
    /// screen opened over `render_scale = 0.5` finds the handle at the right
    /// end and has to walk it down without calling that an edit. Then a drag
    /// to the left end is the smallest frame the renderer draws, written to
    /// the key and marked, since nothing in this process draws at it.
    #[test]
    fn the_scale_groove_is_placed_from_the_file_and_a_drag_writes_the_key() {
        let (mut screen, mut menus) = screen("[engine.video]\nrender_scale = 0.5\n");
        assert_eq!(screen.render_scale(), 0.5);
        reconcile(&mut screen, &mut menus);
        let groove = |menus: &mut Menus| {
            menus
                .get_mut(MenuKind::Settings)
                .expect("the one menu")
                .slider(crate::menu::RENDER_SCALE_ID)
                .expect("the scale groove")
        };
        let expected = crate::menu::scale_handle_at(0.5);
        assert!(
            (groove(&mut menus) - expected).abs() < 1e-6,
            "the handle was not walked down to the file's half",
        );
        assert_eq!(screen.edits(), 0, "placing the handle is not an edit");
        assert_eq!(
            hint(&mut menus, crate::menu::RENDER_SCALE_ID),
            crate::menu::percent(0.5),
            "a run opened on its own scale has nothing to add",
        );

        menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .set_slider(crate::menu::RENDER_SCALE_ID, 0.0);
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            screen.render_scale(),
            crcbl::render::MIN_RENDER_SCALE,
            "the left end of the groove is the renderer's floor",
        );
        assert_eq!(
            crcbl::settings::render_scale(&screen.stack()),
            crcbl::render::MIN_RENDER_SCALE,
            "the drag did not reach the key",
        );
        assert_eq!(screen.edits(), 1);
        assert_eq!(screen.saved(), &SaveState::Unsaved);
        let marked = hint(&mut menus, crate::menu::RENDER_SCALE_ID);
        assert!(
            marked.contains(crate::menu::NEXT_START_MARK)
                && marked.contains(&crate::menu::percent(crcbl::render::MIN_RENDER_SCALE)),
            "the row reads {marked:?}",
        );

        // Held still, the next frame reads no drag.
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.edits(), 1, "a handle at rest was read as a drag");
    }

    /// `RESET` takes the scale back to the whole extent, and the groove
    /// follows the number rather than the other way round.
    #[test]
    fn reset_takes_the_scale_back_to_the_whole_extent_and_the_groove_follows() {
        let (mut screen, mut menus) = screen("[engine.video]\nrender_scale = 0.5\n");
        reconcile(&mut screen, &mut menus);

        screen.apply(Action::Reset);
        assert_eq!(screen.render_scale(), 1.0);
        assert_eq!(
            crcbl::settings::render_scale(&screen.stack()),
            1.0,
            "the screen reset a number it never wrote",
        );
        reconcile(&mut screen, &mut menus);
        let position = menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .slider(crate::menu::RENDER_SCALE_ID)
            .expect("the scale groove");
        assert_eq!(position, 1.0, "the groove did not follow the reset");
        let edits = screen.edits();
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            edits,
            screen.edits(),
            "following a reset was read as a drag"
        );
    }

    /// **The panel shows the file as it stands, keys no row owns included.**
    ///
    /// A hand-edited `[engine.window]` has no row on this screen and would
    /// otherwise be invisible to a player wondering what their file says; and
    /// the view is live — a fader moved after the panel was read shows the new
    /// gain, since the section is gathered again every frame it is visible.
    #[test]
    fn the_panel_shows_every_key_in_the_file_as_it_stands() {
        let (mut screen, mut menus) =
            screen("[engine.audio]\nmusic_volume = 0.25\n\n[engine.window]\nwidth = 640\n");
        reconcile(&mut screen, &mut menus);
        let file_rows = |screen: &Screen| {
            let mut panel = crcbl::ui::DebugPanel::new();
            panel.set_visible(true);
            panel.begin_frame();
            screen.debug_sections(&mut panel);
            let section = panel
                .sections()
                .iter()
                .find(|section| section.title() == crate::view::TITLE)
                .expect("the file has a section");
            section
                .rows()
                .iter()
                .map(|row| (row.label.clone(), row.value.clone()))
                .collect::<Vec<_>>()
        };
        let rows = file_rows(&screen);
        assert!(
            rows.contains(&("[engine.window]".to_string(), String::new()))
                && rows.contains(&("width".to_string(), "640".to_string())),
            "a key no row owns is missing from {rows:?}",
        );
        assert!(
            rows.contains(&("music_volume".to_string(), "0.25".to_string())),
            "the file's gain is missing from {rows:?}",
        );

        screen.set(Bus::Music, 0.5);
        let rows = file_rows(&screen);
        assert!(
            rows.contains(&("music_volume".to_string(), "0.5".to_string())),
            "the view is not live: {rows:?}",
        );

        let (screen, _) = self::screen("");
        assert_eq!(
            file_rows(&screen),
            [(
                crate::view::EMPTY_ROW.0.to_string(),
                crate::view::EMPTY_ROW.1.to_string()
            )],
            "an empty file says so",
        );
    }

    /// **The antialiasing tier round trips through the file, and the row is
    /// born on the game's rung rather than on the bottom of the ladder.**
    ///
    /// The cap's and the anisotropy's claim for the key that replaced the two
    /// effect switches. An absent key is the tier
    /// `RenderEffects::DEFAULT_STACK` carries, because that is the slot the
    /// view's own stack keeps; a step writes the rung the widget chose; and a
    /// screen opened over the same storage comes up on it.
    #[test]
    fn a_saved_antialiasing_tier_is_still_there_when_the_screen_opens_again() {
        let storage = crcbl::store::MemoryStorage::new();
        let mut screen = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        assert_eq!(
            screen.antialiasing(),
            crate::menu::DEFAULT_ANTIALIASING,
            "an absent key is the tier the game's own stack carries",
        );
        let mut menus = Screen::menus();
        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.edits(), 0, "placing the row is not an edit");
        assert_eq!(
            rung(&mut menus, crate::menu::ANTIALIASING_ID),
            crate::menu::antialiasing_rung(crate::menu::DEFAULT_ANTIALIASING),
        );

        // Downward, because the game's tier is now the **top** rung and an
        // arrow key clamps at the end of the ladder where `ENTER` wraps — a
        // nudge upward from here is the placement again rather than a step.
        assert!(step(&mut menus, crate::menu::ANTIALIASING_ID, false));
        reconcile(&mut screen, &mut menus);
        let stepped = screen.antialiasing();
        assert_eq!(
            stepped,
            Antialiasing::Fxaa,
            "the first step down from the game's tier is the rung below it",
        );
        assert_eq!(screen.edits(), 1);
        assert_eq!(screen.saved(), &SaveState::Unsaved);
        assert_eq!(
            crcbl::settings::antialiasing(&screen.stack()),
            Some(stepped),
            "the step did not reach the key",
        );

        screen.save_to(SettingsSource::Source(&storage));
        assert_eq!(screen.saved(), &SaveState::Saved);

        let reopened = Screen::over(
            SettingsStack::from_storage(&storage),
            Store::None,
            FrameLimit::unlimited(),
        );
        assert_eq!(
            reopened.antialiasing(),
            stepped,
            "the restart came up on {:?} rather than the {stepped:?} that was saved",
            reopened.antialiasing(),
        );
    }

    /// **The file's tier reaches the row before a frame is drawn, the row says
    /// when this run is not under it, and it stops saying so.**
    ///
    /// The set is born on the game's rung, so a screen opened over
    /// `antialiasing = "none"` finds the widget one rung above its value —
    /// which is the first-frame placement, not a step, and calling it a step
    /// would write over the player's choice on frame one. Then the ladder is
    /// walked all the way round, which is what tells a mark from a flag that is
    /// only ever set.
    #[test]
    fn the_antialiasing_row_is_placed_from_the_file_and_marks_a_tier_this_run_is_not_on() {
        let (mut screen, mut menus) = screen("[engine.video]\nantialiasing = \"none\"\n");
        assert_eq!(screen.antialiasing(), Antialiasing::None);
        assert_eq!(
            rung(&mut menus, crate::menu::ANTIALIASING_ID),
            crate::menu::antialiasing_rung(crate::menu::DEFAULT_ANTIALIASING),
            "the set is born on the game's rung",
        );

        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.edits(), 0, "placing the row was read as a step");
        assert_eq!(
            rung(&mut menus, crate::menu::ANTIALIASING_ID),
            crate::menu::antialiasing_rung(Antialiasing::None),
            "the widget was not walked to the file's rung",
        );
        assert_eq!(
            hint(&mut menus, crate::menu::ANTIALIASING_ID),
            crate::menu::antialiasing_label(Antialiasing::None),
            "a run opened on its own tier has nothing to add",
        );

        // Round the whole ladder with `ENTER`, which wraps: the mark comes on
        // at the first press and off again at the last.
        press(&mut menus, crate::menu::ANTIALIASING_ID);
        reconcile(&mut screen, &mut menus);
        let marked = hint(&mut menus, crate::menu::ANTIALIASING_ID);
        assert!(
            marked.starts_with(crate::menu::antialiasing_label(screen.antialiasing()))
                && marked.contains(crate::menu::NEXT_START_MARK),
            "the row reads {marked:?} for a tier this run is not under",
        );

        for _ in 1..Antialiasing::ALL.len() {
            press(&mut menus, crate::menu::ANTIALIASING_ID);
            reconcile(&mut screen, &mut menus);
        }
        assert_eq!(
            screen.antialiasing(),
            Antialiasing::None,
            "the ladder did not wrap"
        );
        assert_eq!(
            hint(&mut menus, crate::menu::ANTIALIASING_ID),
            crate::menu::antialiasing_label(Antialiasing::None),
            "the mark stayed on a tier the run came up on",
        );
    }

    /// `RESET` puts the tier back on the game's own rung — what an absent key
    /// means — and writes the key to say so.
    ///
    /// **The file names a rung the game's own is not**, or the reset would land
    /// on the value that was already there and this could not fail:
    /// `DEFAULT_ANTIALIASING` reads `RenderEffects::DEFAULT_STACK`, whose tier
    /// is CMAA2.
    #[test]
    fn reset_takes_the_antialiasing_tier_back_to_the_games_own_rung() {
        let (mut screen, mut menus) = screen("[engine.video]\nantialiasing = \"fxaa\"\n");
        assert_eq!(screen.antialiasing(), Antialiasing::Fxaa);
        assert_ne!(
            Antialiasing::Fxaa,
            crate::menu::DEFAULT_ANTIALIASING,
            "the fixture has to open off the game's own rung for the reset below to move it",
        );
        reconcile(&mut screen, &mut menus);

        screen.apply(Action::Reset);
        assert_eq!(screen.antialiasing(), crate::menu::DEFAULT_ANTIALIASING);
        assert_eq!(
            crcbl::settings::antialiasing(&screen.stack()),
            Some(crate::menu::DEFAULT_ANTIALIASING),
            "the screen reset a tier it never wrote",
        );
    }

    /// The `[engine.video]` row of [`VIDEO_KEYS`](crcbl::settings::VIDEO_KEYS)
    /// a quality tier writes, so a test can read the switch it moved without
    /// writing its position down.
    fn fog_switch() -> usize {
        crcbl::settings::VIDEO_KEYS
            .iter()
            .position(|(_, effect)| *effect == RenderEffects::VOLUMETRIC_FOG)
            .expect("the fog switch has a key")
    }

    /// **The file's tier reaches the row before a frame is drawn, and the walk
    /// down to it is a placement rather than a step.**
    ///
    /// The set is born on the bottom rung — `HostedGame::menus` is a `fn()` and
    /// cannot see a settings stack — so a screen opened over a file holding
    /// `medium` finds the widget a rung below the tier it is on. Reading that
    /// as a press would rewrite the player's whole `[engine.video]` section on
    /// frame one, and onto the cheapest tier at that.
    #[test]
    fn the_tier_row_is_placed_from_the_file_without_writing_a_thing() {
        let held = QualityPreset::Medium;
        let (mut screen, mut menus) = screen(
            "[engine.video]\nrender_scale = 1.0\nantialiasing = \"cmaa2\"\nshadow_filter = \"disc\"\nvolumetric_fog = true\nssao_slices = 4\nssao_blur_passes = 2\nssao_bent_normals = true\nssr_resolution = 0.75\nanisotropic_filtering = 4.0\n",
        );
        assert_eq!(
            crcbl::settings::presets::selected(&screen.stack()),
            Some(held),
            "the fixture has to open on a tier that is not the bottom rung",
        );
        assert_eq!(
            rung(&mut menus, crate::menu::QUALITY_ID),
            crate::menu::quality_rung(None),
            "the set is born on the bottom rung",
        );

        reconcile(&mut screen, &mut menus);
        assert_eq!(screen.edits(), 0, "placing the row was read as a step");
        assert_eq!(
            rung(&mut menus, crate::menu::QUALITY_ID),
            crate::menu::quality_rung(Some(held)),
            "the widget was not walked to the file's rung",
        );
        let said = hint(&mut menus, crate::menu::QUALITY_ID);
        assert!(
            said.split(", ").any(|named| named == held.name()),
            "the row reads {said:?} for a file on {held:?}",
        );
    }

    /// **`ENTER` on the tier row walks every column of the table and comes back
    /// round**, writing each one into the keys as it goes.
    ///
    /// A file on no tier parks the row on the bottom rung, and the first press
    /// steps to the one above it — the same place a press from an off-ladder
    /// anisotropy lands. What matters is that all three columns are reachable;
    /// each now has distinct values, so re-deriving the rung after every press
    /// must leave the walk on the column it selected.
    ///
    /// **A scale off every column is what makes the fixture custom**, rather
    /// than an empty file: the engine's own defaults are `high`'s values — see
    /// `crcbl::settings::presets`'
    /// `a_run_that_selects_nothing_writes_nothing_and_asks_for_nothing` — so a
    /// file saying nothing opens the row on `high`.
    #[test]
    fn entering_the_tier_row_walks_every_column_of_the_table_and_comes_back() {
        let (mut screen, mut menus) = screen("[engine.video]\nrender_scale = 0.6\n");
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            hint(&mut menus, crate::menu::QUALITY_ID),
            crcbl::settings::presets::CUSTOM,
            "the fixture has to open on no tier for the walk below to be a walk",
        );
        assert_eq!(screen.edits(), 0, "placing the row was read as a step");

        let walk: Vec<QualityPreset> = QualityPreset::ALL
            .into_iter()
            .cycle()
            .skip(1)
            .take(QualityPreset::ALL.len() + 1)
            .collect();
        for (presses, tier) in walk.into_iter().enumerate() {
            press(&mut menus, crate::menu::QUALITY_ID);
            reconcile(&mut screen, &mut menus);
            assert_eq!(
                crcbl::settings::presets::current_values(&screen.stack()),
                tier.values(),
                "press {} left the keys off {tier:?}",
                presses + 1,
            );
            let said = hint(&mut menus, crate::menu::QUALITY_ID);
            assert!(
                said.split(", ").any(|named| named == tier.name()),
                "the row reads {said:?} for {tier:?}",
            );
            assert_eq!(
                screen.edits() as usize,
                presses + 1,
                "a tier is one edit, however many keys it wrote",
            );
        }
    }

    /// **The rows a tier writes show its values on the frame it was chosen**,
    /// not a frame later and not the values they held before.
    ///
    /// This is the whole point of the row: a tier writes its covered keys behind
    /// the screen's back. The render scale, antialiasing rung and fog switch have
    /// rows drawn from `Screen`'s own fields rather than from the stack; the
    /// shadow filter is persisted without a row in this scene-free app. A
    /// visible row left stale would not merely read wrong — the next switch a
    /// player flipped goes through `Screen::set_effects`, which writes every
    /// effect key from the set it holds, and would put the fog switch back.
    #[test]
    fn a_chosen_tier_moves_the_rows_below_it_on_the_frame_it_lands() {
        let (mut screen, mut menus) =
            screen("[engine.video]\nrender_scale = 0.6\nvolumetric_fog = true\n");
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            hint(&mut menus, crate::menu::QUALITY_ID),
            crcbl::settings::presets::CUSTOM,
            "the fixture has to open on no tier for the walk below to be a walk",
        );

        // The row is parked on the bottom rung while the file is on no tier, so
        // `ENTER` reaches that rung by walking the table round once.
        let bottom = QualityPreset::ALL[0];
        for _ in 0..QualityPreset::ALL.len() {
            press(&mut menus, crate::menu::QUALITY_ID);
            reconcile(&mut screen, &mut menus);
        }
        assert_eq!(
            crcbl::settings::presets::current_values(&screen.stack()),
            bottom.values(),
            "the walk did not land on {bottom:?}",
        );

        // Every one of these is read on the same frame the tier landed on.
        assert_eq!(
            screen.render_scale(),
            bottom.values().render_scale,
            "the screen is still holding the scale it had before the tier landed",
        );
        assert_eq!(
            screen.antialiasing(),
            bottom.values().antialiasing,
            "the screen is still holding the tier it had before the tier landed",
        );
        assert_eq!(
            screen.effects().contains(RenderEffects::VOLUMETRIC_FOG),
            bottom.values().volumetric_fog,
            "the screen is still holding the effects it had before the tier landed",
        );
        let groove = menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .slider(crate::menu::RENDER_SCALE_ID)
            .expect("the scale groove");
        assert_eq!(
            groove,
            crate::menu::scale_handle_at(bottom.values().render_scale),
            "the scale groove is still where it was before the tier landed",
        );
        assert!(
            hint(&mut menus, crate::menu::RENDER_SCALE_ID)
                .starts_with(&crate::menu::percent(bottom.values().render_scale)),
            "the scale row reads {:?}",
            hint(&mut menus, crate::menu::RENDER_SCALE_ID),
        );
        assert_eq!(
            rung(&mut menus, crate::menu::ANTIALIASING_ID),
            crate::menu::antialiasing_rung(bottom.values().antialiasing),
            "the antialiasing row is still on the rung the file opened with",
        );
        assert_eq!(
            rung(&mut menus, crate::menu::effect_id(fog_switch())),
            crate::menu::switch_rung(bottom.values().volumetric_fog),
            "the fog switch is still showing what it held before the tier landed",
        );

        // And the stale-mirror failure the re-read exists to stop: a switch
        // flipped after the tier writes every effect key from what the screen
        // holds, and would put the fog switch back if that were stale.
        let shadows = crcbl::settings::VIDEO_KEYS
            .iter()
            .position(|(_, effect)| *effect == RenderEffects::SHADOWS)
            .expect("the shadow switch has a key");
        assert!(step(&mut menus, crate::menu::effect_id(shadows), false));
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            screen.effects().contains(RenderEffects::VOLUMETRIC_FOG),
            bottom.values().volumetric_fog,
            "flipping another switch put the tier's fog key back",
        );
    }

    /// **The row reads `custom` for a stack no column of the table holds** —
    /// including one the player hand-edited off a tier they had chosen.
    ///
    /// The label is derived from the keys every frame rather than remembered,
    /// which is `crcbl::settings::presets`' own rule; this is what says the
    /// derivation is actually running here rather than a word written once.
    #[test]
    fn the_tier_row_reads_custom_for_a_stack_no_column_holds() {
        let (mut screen, mut menus) =
            screen("[engine.video]\nrender_scale = 0.6\nantialiasing = \"none\"\n");
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            hint(&mut menus, crate::menu::QUALITY_ID),
            crcbl::settings::presets::CUSTOM,
            "a hand-edited stack was read as a tier",
        );

        press(&mut menus, crate::menu::QUALITY_ID);
        reconcile(&mut screen, &mut menus);
        let chosen = crcbl::settings::presets::selected(&screen.stack())
            .expect("a press writes a whole column");
        // **Every column holding those values, not just the cheapest one.**
        // `medium` and `high` are the same set today, and a row that named
        // only `selected`'s answer would tell a player who chose `high` they
        // are on `medium` — which reads as a write that went somewhere else.
        // Written as "every tier holding these values" so the day a key
        // separates the two columns this asserts the one name rather than
        // going red.
        let named = hint(&mut menus, crate::menu::QUALITY_ID);
        let every: Vec<&str> = QualityPreset::ALL
            .into_iter()
            .filter(|tier| tier.values() == chosen.values())
            .map(QualityPreset::name)
            .collect();
        assert_eq!(
            named.split(", ").collect::<Vec<_>>(),
            every,
            "the row reads {named:?} for the {chosen:?} it just wrote",
        );

        // One row below moved, and the row above says so on the same frame:
        // the label is set at the end of the pass, after the switch wrote.
        let fog = crate::menu::effect_id(fog_switch());
        let on = screen.effects().contains(RenderEffects::VOLUMETRIC_FOG);
        assert!(step(&mut menus, fog, !on));
        reconcile(&mut screen, &mut menus);
        assert_eq!(
            hint(&mut menus, crate::menu::QUALITY_ID),
            crcbl::settings::presets::CUSTOM,
            "the row still claims {chosen:?} after a key it covers was moved",
        );
    }

    /// `RESET` takes the anisotropy back to the engine's default, which is what
    /// an absent key means — not to the bottom of the ladder.
    #[test]
    fn reset_takes_the_anisotropy_back_to_the_engines_default() {
        let (mut screen, mut menus) = screen("[engine.video]\nanisotropic_filtering = 16\n");
        assert_eq!(screen.anisotropy(), 16.0);
        reconcile(&mut screen, &mut menus);

        screen.apply(Action::Reset);
        assert_eq!(screen.anisotropy(), DEFAULT_ANISOTROPY);
        assert_eq!(
            crcbl::settings::anisotropic_filtering(&screen.stack()),
            DEFAULT_ANISOTROPY,
            "the screen reset a number it never wrote",
        );
    }

    /// **The console and the screen edit one settings file.**
    ///
    /// The seam `HostedGame::settings` exists for, built exactly as `Loop::new`
    /// builds it, and read back through the console's own `Binding` rather than
    /// off the handle — a stack that is merely *passed* to a host proves
    /// nothing; what matters is that the variable the console reads answers with
    /// the key the screen wrote, and the other way round.
    #[test]
    fn the_console_and_the_screen_edit_one_settings_file() {
        let (mut screen, mut menus) = screen("");
        let mut host = crcbl::settings::ConsoleHost::over(
            HostedGame::settings(&screen).expect("options hands its stack over"),
        );
        let music = binding(Bus::Music.settings_key());

        // The screen's direction: a drag writes the key, and the console's
        // variable is what reads it back.
        reconcile(&mut screen, &mut menus);
        menus
            .get_mut(MenuKind::Settings)
            .expect("the one menu")
            .set_slider(crate::menu::fader_id(Bus::Music), 0.5);
        reconcile(&mut screen, &mut menus);
        assert!(
            (gain_of(music.get(&host)) - screen.gain(Bus::Music)).abs() < 1e-6,
            "the console prints {} where the screen holds {}",
            gain_of(music.get(&host)),
            screen.gain(Bus::Music),
        );

        // And the console's: a write through the binding is what the screen's
        // own reader answers with.
        music
            .set(&mut host, &Value::Float(0.75))
            .expect("`music_volume` is a writable float");
        assert!(
            (crcbl::settings::audio_gains(&screen.stack())[Bus::Music.index()].1 - 0.75).abs()
                < 1e-6,
            "the screen reads a gain the console never wrote",
        );
    }

    /// **A gain typed at the console moves the fader that shows it.**
    ///
    /// The second half of the drift, and the one sharing a stack does not fix
    /// on its own: a handle's position comes from `Screen::gains`, so the loop's
    /// drain has to put the console's gain there — `Screen::set_bus_gain` — or
    /// the groove goes on showing where the screen last left it.
    #[test]
    fn a_gain_typed_at_the_console_moves_the_fader() {
        let (mut screen, mut menus) = screen("");
        reconcile(&mut screen, &mut menus);
        assert_eq!(handle(&mut menus, Bus::Music), 1.0, "a run opens at unity");

        // What `Loop::drain_console` hands the game for `music_volume 0.25`.
        HostedGame::set_bus_gain(&mut screen, Bus::Music, 0.25)
            .expect("options plays through a mixer of its own");
        reconcile(&mut screen, &mut menus);

        assert!(
            (handle(&mut menus, Bus::Music) - 0.5).abs() < 1e-5,
            "a quarter of the amplitude is half the travel, and the fader is at {}",
            handle(&mut menus, Bus::Music),
        );
        assert_eq!(
            hint(&mut menus, crate::menu::fader_id(Bus::Music)),
            "25%",
            "the number beside the groove is the gain that would be saved",
        );
        assert_eq!(
            screen.saved(),
            &SaveState::Unsaved,
            "the file no longer says what the stack does, and the row has to say so",
        );
    }

    /// **A headless run's screen can still write a key**, which is what makes
    /// the console it shares a stack with writable too.
    ///
    /// `Store::None` has no file, and a stack with no user layer refuses every
    /// `set` — so a screen opened over one would report `SaveState::Failed` for
    /// a row nobody could have got wrong. `SettingsSource::open_editable` is
    /// the rule both this and `Loop::new` take: writable, over memory, reaching
    /// no disk. Nothing here touches a config directory, which is the other
    /// half of what `Store::None` means.
    #[test]
    fn a_headless_screen_writes_its_keys_to_a_stack_that_accepts_them() {
        let mut screen = Screen::opened(Store::None, FrameLimit::unlimited());
        let mut menus = Screen::menus();
        reconcile(&mut screen, &mut menus);

        press(&mut menus, crate::menu::FRAME_CAP_ID);
        reconcile(&mut screen, &mut menus);

        assert_eq!(
            screen.saved(),
            &SaveState::Unsaved,
            "the write was refused rather than kept",
        );
        assert_eq!(
            crcbl::settings::frame_limit(&screen.stack()),
            screen.cap(),
            "the row moved a ceiling it never wrote",
        );
    }

    // ---- the CONTROLS page ---------------------------------------------------

    use crate::controls::{ACTIONS, Capture};
    use crcbl::input::{Binding, GamepadEvent, GamepadId, GamepadSnapshot, PadButton, PadKind};
    use crcbl::rebind::ProfileWrite;
    use crcbl::store::profile::PROFILE_FILE;
    use crcbl::store::record::Backing;

    /// A directory of this test's own under the system temp directory, empty.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("crcbl-options-{name}"));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("a scratch dir of this test's own");
        }
        std::fs::create_dir_all(&dir).expect("the temp dir is writable");
        dir
    }

    /// A screen whose key binds are kept in `dir`, standing in for the
    /// player's config directory — what a "restart" opens twice.
    fn screen_over_profile(dir: &std::path::Path) -> (Screen, Menus) {
        let (screen, menus) = screen("");
        let profile = ProfileStore::open(Backing::Native(dir.to_path_buf()), PROFILE_FILE);
        (screen.with_profile(profile), menus)
    }

    /// The entry of [`ACTIONS`] called `name`.
    fn entry(name: &str) -> usize {
        ACTIONS
            .iter()
            .position(|action| action.name == name)
            .unwrap_or_else(|| panic!("no action {name}"))
    }

    fn bindings(screen: &Screen, name: &str) -> Vec<Binding> {
        screen
            .controls()
            .actions()
            .bindings(name)
            .expect("a declared action")
            .to_vec()
    }

    /// One key, pressed and let go, as the loop hands it over.
    fn key_tap(screen: &mut Screen, key: KeyCode) {
        screen.key_event(key, true);
        screen.key_event(key, false);
    }

    /// Opens `CONTROLS` and starts listening for `name`, as ENTER on its row
    /// does.
    fn listen_for(screen: &mut Screen, menus: &mut Menus, name: &str) {
        screen.apply(Action::Controls);
        assert_eq!(screen.menu_kind(menus, false), MenuKind::Controls);
        let id = crate::controls::action_id(entry(name));
        let action = Screen::menu_action(id).expect("an action row fires");
        screen.apply(action);
        assert!(screen.captures_input(), "the row did not start listening");
    }

    /// **A rebind made on the page is there after a restart**: listening on
    /// `JUMP`, a press of `J` replaces jump's key and keeps its pad button,
    /// the profile is written, and a second screen over the same directory
    /// opens with it.
    #[test]
    fn a_rebind_on_the_page_survives_a_restart() {
        let dir = scratch("rebind-restart");
        let (mut screen, mut menus) = screen_over_profile(&dir);
        listen_for(&mut screen, &mut menus, "jump");
        reconcile_controls_only(&mut screen, &mut menus);
        let row = menus
            .get_mut(MenuKind::Controls)
            .expect("the page")
            .items()
            .iter()
            .find(|item| item.id == crate::controls::action_id(entry("jump")))
            .expect("jump's row")
            .hint
            .clone();
        assert_eq!(row, crate::controls::LISTENING_HINT);
        key_tap(&mut screen, KeyCode::KeyJ);
        assert!(!screen.captures_input(), "a captured key left it listening");
        assert_eq!(screen.menu_kind(&mut menus, false), MenuKind::Controls);
        let rebound = vec![
            Binding::Key(KeyCode::KeyJ),
            Binding::PadButton(PadButton::South),
        ];
        assert_eq!(bindings(&screen, "jump"), rebound);
        assert_eq!(screen.controls().saved(), &ProfileWrite::Saved);

        let (restarted, _) = screen_over_profile(&dir);
        assert_eq!(bindings(&restarted, "jump"), rebound, "the restart lost it");
        assert_eq!(
            bindings(&restarted, "interact"),
            [
                Binding::Key(KeyCode::KeyE),
                Binding::PadButton(PadButton::West)
            ],
            "an action nobody rebound moved",
        );
        std::fs::remove_dir_all(&dir).expect("a scratch dir of this test's own");
    }

    /// **Escape cancels listening** and changes nothing, and nothing is
    /// written.
    #[test]
    fn escape_cancels_listening_and_changes_nothing() {
        let dir = scratch("escape-cancels");
        let (mut screen, mut menus) = screen_over_profile(&dir);
        listen_for(&mut screen, &mut menus, "jump");
        let before = bindings(&screen, "jump");

        key_tap(&mut screen, crcbl::engine::PAUSE_KEY);
        assert!(!screen.captures_input(), "Escape left the page listening");
        assert_eq!(screen.menu_kind(&mut menus, false), MenuKind::Controls);
        assert_eq!(bindings(&screen, "jump"), before, "Escape was bound");
        assert_eq!(screen.controls().saved(), &ProfileWrite::Untouched);
        assert!(
            !dir.join(PROFILE_FILE).exists(),
            "a cancelled capture wrote the profile"
        );
        std::fs::remove_dir_all(&dir).expect("a scratch dir of this test's own");
    }

    /// **A clash is shown and the player chooses**: `E` is interact's, so a
    /// press of it for jump opens the clash panel naming both, and `CANCEL`
    /// leaves both as they were.
    #[test]
    fn a_clash_is_shown_and_cancel_leaves_both_actions_alone() {
        let (mut screen, mut menus) = screen("");
        listen_for(&mut screen, &mut menus, "jump");
        key_tap(&mut screen, KeyCode::KeyE);
        assert!(matches!(
            screen.controls().capture(),
            Capture::Conflict { .. }
        ));
        assert_eq!(screen.menu_kind(&mut menus, false), MenuKind::Conflict);
        let conflict = menus.get_mut(MenuKind::Conflict).expect("the clash panel");
        let said: Vec<&str> = conflict
            .subtitle
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert!(
            said.iter().any(|line| line.contains("E IS ON INTERACT")),
            "the clash is not named: {said:?}"
        );
        assert!(!screen.captures_input(), "the clash panel takes no input");

        screen.apply(Screen::menu_action(crate::controls::CANCEL_ID).expect("CANCEL fires"));
        assert_eq!(screen.menu_kind(&mut menus, false), MenuKind::Controls);
        assert_eq!(
            bindings(&screen, "jump"),
            [
                Binding::Key(KeyCode::Space),
                Binding::PadButton(PadButton::South)
            ]
        );
        assert_eq!(
            bindings(&screen, "interact"),
            [
                Binding::Key(KeyCode::KeyE),
                Binding::PadButton(PadButton::West)
            ]
        );
    }

    /// **`SWAP` trades the two keys**: jump takes `E`, interact takes jump's
    /// old `Space`, and neither pad button moves.
    #[test]
    fn swap_trades_the_clashing_inputs_on_one_device() {
        let (mut screen, mut menus) = screen("");
        listen_for(&mut screen, &mut menus, "jump");
        key_tap(&mut screen, KeyCode::KeyE);
        assert_eq!(screen.menu_kind(&mut menus, false), MenuKind::Conflict);

        screen.apply(Screen::menu_action(crate::controls::SWAP_ID).expect("SWAP fires"));
        assert_eq!(screen.menu_kind(&mut menus, false), MenuKind::Controls);
        assert_eq!(
            bindings(&screen, "jump"),
            [
                Binding::Key(KeyCode::KeyE),
                Binding::PadButton(PadButton::South)
            ]
        );
        assert_eq!(
            bindings(&screen, "interact"),
            [
                Binding::Key(KeyCode::Space),
                Binding::PadButton(PadButton::West)
            ]
        );
    }

    /// **A pad button is captured on its way down**, and one already held
    /// when listening began is not: the press that chose the row is not the
    /// player's answer.
    #[test]
    fn a_pad_button_is_captured_only_on_its_way_down() {
        let (mut screen, mut menus) = screen("");
        let pad = GamepadId(1);
        let holding = |buttons: &[PadButton]| GamepadEvent::State {
            id: pad,
            snapshot: GamepadSnapshot {
                buttons: buttons.iter().copied().collect(),
                ..GamepadSnapshot::neutral(PadKind::Xbox)
            },
        };
        screen.gamepad_event(&holding(&[PadButton::RightShoulder]));
        listen_for(&mut screen, &mut menus, "interact");
        screen.gamepad_event(&holding(&[PadButton::RightShoulder]));
        assert!(screen.captures_input(), "a held button was read as a press");

        screen.gamepad_event(&holding(&[
            PadButton::RightShoulder,
            PadButton::LeftShoulder,
        ]));
        assert!(!screen.captures_input());
        assert_eq!(
            bindings(&screen, "interact"),
            [
                Binding::Key(KeyCode::KeyE),
                Binding::PadButton(PadButton::LeftShoulder)
            ]
        );
    }

    /// **The console's `bind` reaches the profile too**: the map the loop
    /// hands it is the page's, and the profile follows the map whoever moved
    /// it.
    #[test]
    fn a_console_bind_is_written_through_to_the_profile() {
        let dir = scratch("console-bind");
        let (mut screen, mut menus) = screen_over_profile(&dir);
        HostedGame::actions(&mut screen)
            .expect("the page's map is handed over")
            .rebind("reload", vec![Binding::Key(KeyCode::KeyT)])
            .expect("a declared action");
        reconcile_controls_only(&mut screen, &mut menus);
        assert_eq!(screen.controls().saved(), &ProfileWrite::Saved);
        let (restarted, _) = screen_over_profile(&dir);
        assert_eq!(
            bindings(&restarted, "reload"),
            [Binding::Key(KeyCode::KeyT)]
        );
        std::fs::remove_dir_all(&dir).expect("a scratch dir of this test's own");
    }

    /// One frame of the screen, on whichever page it is on.
    fn reconcile_controls_only(screen: &mut Screen, menus: &mut Menus) {
        let _ = screen.menu_kind(menus, false);
    }

    /// **A headless run writes no profile**: the rebind holds for the run,
    /// and the page says there was nowhere to keep it.
    #[test]
    fn a_headless_rebind_holds_for_the_run_and_writes_nowhere() {
        let (mut screen, mut menus) = screen("");
        listen_for(&mut screen, &mut menus, "sprint");
        key_tap(&mut screen, KeyCode::KeyV);
        reconcile_controls_only(&mut screen, &mut menus);
        assert_eq!(screen.controls().saved(), &ProfileWrite::Nowhere);
        assert_eq!(
            bindings(&screen, "sprint")[0],
            Binding::Key(KeyCode::KeyV),
            "the rebind did not hold for the run"
        );
        let said: Vec<String> = menus
            .get_mut(MenuKind::Controls)
            .expect("the page")
            .subtitle
            .iter()
            .map(|line| line.text.clone())
            .collect();
        assert!(
            said.contains(&ProfileWrite::Nowhere.hint()),
            "the page does not say: {said:?}"
        );
    }

    /// **`RESET CONTROLS` puts every action back**, and the profile follows
    /// with nothing in it.
    #[test]
    fn reset_controls_puts_every_action_back_on_its_defaults() {
        let dir = scratch("reset-controls");
        let (mut screen, mut menus) = screen_over_profile(&dir);
        listen_for(&mut screen, &mut menus, "crouch");
        key_tap(&mut screen, KeyCode::KeyC);
        reconcile_controls_only(&mut screen, &mut menus);
        assert_eq!(bindings(&screen, "crouch")[0], Binding::Key(KeyCode::KeyC));

        screen
            .apply(Screen::menu_action(crate::controls::RESET_CONTROLS_ID).expect("the row fires"));
        reconcile_controls_only(&mut screen, &mut menus);
        assert_eq!(screen.controls().actions().overrides(), []);
        let (restarted, _) = screen_over_profile(&dir);
        assert_eq!(restarted.controls().actions().overrides(), []);
        std::fs::remove_dir_all(&dir).expect("a scratch dir of this test's own");
    }

    /// **The screen reaches a real frame**, not only a `Screen` and a `Menus`
    /// built side by side: a headless loop on the null backend, driven frame
    /// by frame, puts the settings page up on every one of them and the UI
    /// pass into the graph that draws it.
    ///
    /// The pass labels are the half no other test here can see. The page's
    /// words reach the draw list whether or not the UI renderer was handed it
    /// that frame; only the dump says the frame drew them.
    #[test]
    fn a_driven_frame_draws_the_settings_page() {
        use crcbl::engine::ExitReason;
        use crcbl::shell::HeadlessShell;
        use crcbl_sample_test::{
            assert_menu_art_above_the_cut_and_under, headless_common, pass_labels, ui_text,
        };

        let options = Options {
            common: headless_common(crate::args::DEFAULT_TICK_HZ, 8),
        };
        let mut engine =
            with_shell(Box::new(HeadlessShell::new()), &options).expect("headless always starts");
        for frame in 0..4 {
            engine.frame().expect("a frame");
            assert_eq!(
                engine.menu_kind(),
                MenuKind::Settings,
                "frame {frame}: the screen is up on every frame",
            );
        }

        assert!(
            ui_text(engine.gpu().draw_list())
                .iter()
                .any(|t| t == "SETTINGS"),
            "the page's title is not in the frame's draw list",
        );
        assert_menu_art_above_the_cut_and_under(
            engine.gpu().draw_list(),
            engine.gpu().menu_skin(),
            "SETTINGS",
        );
        // No `ui-composite`: `Screen::draw` puts nothing below the overlay
        // cut, so the page is the overlay half alone.
        assert_eq!(
            pass_labels(engine.gpu().last_dump()),
            ["backdrop", "ui-overlay"],
            "the settings frame's passes, in declaration order:\n{}",
            engine.gpu().last_dump(),
        );
        engine.finish(ExitReason::FrameBudget).expect("teardown");
    }

    /// **The beat `web/tools/browser-e2e.mjs` divides by is this sample's
    /// heartbeat**: [`HEARTBEAT_TICKS`] at [`crate::args::DEFAULT_TICK_HZ`], in milliseconds.
    #[test]
    fn the_browser_gates_beat_is_this_samples_heartbeat() {
        crcbl_sample_test::assert_browser_gate_beat(
            "options",
            HEARTBEAT_TICKS,
            crate::args::DEFAULT_TICK_HZ,
        );
    }
}
