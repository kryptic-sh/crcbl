//! The settings screen, the pages behind it, and the taper its faders use.
//!
//! ```text
//!   every frame ──▶ Settings ── CONTROLS ──▶ Controls ── a clash ──▶ Conflict
//! ```
//!
//! The `CONTROLS` page and its clash panel are [`crate::controls`]'.
//!
//! # The panel is never dismissed
//!
//! Every other sample's panel appears on `ESC` and goes away again, because
//! behind it there is a game the player came for. Here the panel *is* what the
//! player came for: [`crate::app::Screen`]'s `menu_kind` answers
//! [`MenuKind::Settings`] on every frame, paused or not, and there is no state
//! in which this sample draws nothing. So the title is `SETTINGS` and there is
//! no `RESUME` row — a button that dismissed the screen would leave a window
//! with nothing in it.
//!
//! `FULLSCREEN` and `DEBUG PANEL` are still here, for
//! [`crate::menu`]'s reason in `apps/viewer`: they are bound to `F11` and `F3`,
//! and a panel is the only way to reach either with a pointer.
//!
//! # A fader is not linear in amplitude
//!
//! `[engine.audio]` stores a **linear gain** in `[0, 1]`, and a groove laid out
//! linearly in that number spends its top half in a range a listener can barely
//! separate: half amplitude is about six decibels down, which most people call
//! "slightly quieter", so three quarters of the perceived range is crammed into
//! the bottom of the fader. Every mixing desk answers this with a taper, and the
//! square law [`gain_at`] uses is the cheap one — position squared, so the
//! middle of the groove is a quarter of the amplitude, roughly the "half as
//! loud" a player is reaching for. [`handle_at`] is the same map backwards.

use crcbl::audio::mixer::Bus;
use crcbl::engine::{DEBUG_OVERLAY_ID, FIRST_GAME_ID, FULLSCREEN_ID, FrameLimit, Pacing};
use crcbl::render::{Antialiasing, DEFAULT_ANISOTROPY, MIN_RENDER_SCALE, RenderEffects};
use crcbl::settings::presets::{CUSTOM, QualityPreset};
use crcbl::settings::{DISPLAY_MODE_NAMES, PRESENT_MODE_NAMES, VIDEO_KEYS, display_mode_name};
use crcbl::shell::DisplayMode;
use crcbl::ui::menu::{Menu, MenuItem, MenuSet, Slider};

/// The id of `bus`'s fader, numbered in [`Bus::ALL`]'s order from the first id
/// the engine leaves to a game.
///
/// A slider fires nothing — see [`crate::app::Screen`]'s `menu_action` — so
/// these ids never reach [`crcbl::engine::MenuAction::from_id`]. They are read
/// back off the set instead, which is what [`bus_of`] is for.
#[must_use]
pub const fn fader_id(bus: Bus) -> crcbl::ui::WidgetId {
    FIRST_GAME_ID + bus.index() as crcbl::ui::WidgetId
}

/// The bus a fader id names, or `None` for an id that is not a fader.
#[must_use]
pub fn bus_of(id: crcbl::ui::WidgetId) -> Option<Bus> {
    Bus::ALL.into_iter().find(|bus| fader_id(*bus) == id)
}

/// The id of the button that writes the file.
pub const SAVE_ID: crcbl::ui::WidgetId = FIRST_GAME_ID + Bus::ALL.len() as crcbl::ui::WidgetId;

/// The id of the button that puts every setting back to its default.
pub const RESET_ID: crcbl::ui::WidgetId = SAVE_ID + 1;

/// The id of the row that steps `[engine.video] frame_limit`.
pub const FRAME_CAP_ID: crcbl::ui::WidgetId = RESET_ID + 1;

/// The ceilings the frame-cap row steps through, **in ascending order**.
///
/// A ladder rather than a groove because the value is a rate a display has and
/// not a continuum: a slider over `u32` would let a player ask for 143 fps on a
/// 144 Hz panel, which is a worse setting than either neighbour and one nobody
/// means to pick.
///
/// The row is a cycler over this table: the arrows step it and stop at its
/// ends, `ENTER` and a click step it forward and round. The screen reads the
/// chosen rung back every frame and writes the key — see [`stepped`] for
/// where a step from a value that is not a rung lands.
///
/// [`FrameLimit::unlimited`] sits at the end because that is where it sits in
/// the ordering, not because it is a special case — see [`is_above`].
pub const FRAME_CAPS: [FrameLimit; 7] = [
    FrameLimit::fps(30),
    FrameLimit::fps(60),
    FrameLimit::fps(72),
    FrameLimit::fps(120),
    FrameLimit::fps(144),
    FrameLimit::fps(240),
    FrameLimit::unlimited(),
];

/// Whether `limit` is a higher ceiling than `than`.
///
/// Asked of [`FrameLimit::clamped_to`] rather than of the rates, because the
/// ordering is that method's: holding `limit` under `than` yields `than`
/// exactly when `than` is the lower of the two. Comparing
/// [`FrameLimit::rate`]s directly is the thing that gets it backwards —
/// unlimited is spelled zero and is the *largest* ceiling there is.
#[must_use]
pub fn is_above(limit: FrameLimit, than: FrameLimit) -> bool {
    limit.clamped_to(than) == than && limit != than
}

/// The rung of `ladder` a cycler row shows for `current`: the rung it is, or
/// the highest rung below it for a value that is not on the ladder at all —
/// and the bottom rung for a value under the whole ladder.
///
/// `above(a, b)` says whether `a` is the higher of the two; it is a parameter
/// because [`FRAME_CAPS`] orders by [`is_above`] and [`ANISOTROPIES`] by `>`,
/// and the rule is the same for both. The ladder must be ascending by it.
#[must_use]
pub fn rung_of<T: Copy>(ladder: &[T], current: T, above: impl Fn(T, T) -> bool) -> usize {
    ladder
        .iter()
        .rposition(|rung| !above(*rung, current))
        .unwrap_or(0)
}

/// Where a step of a cycler row lands, given that the widget moved from
/// [`rung_of`]`(current)` to `chosen` and whether that was a step forward.
///
/// For a `current` that is a rung, the rung the widget chose — which is what
/// a step forward, a step back and `ENTER`'s wrap round the end all mean. For
/// a value that is **not** on the ladder — a player who typed
/// `frame_limit = 90` — the rung above it on a step forward and the rung below
/// it on a step back, so one press takes their setting to the nearest rung in
/// the direction they pressed rather than somewhere arbitrary. A value under
/// the whole ladder steps onto its bottom rung either way.
#[must_use]
pub fn stepped<T: Copy + PartialEq>(
    ladder: &[T],
    current: T,
    forward: bool,
    chosen: usize,
    above: impl Fn(T, T) -> bool,
) -> T {
    let bottom = ladder[0];
    if ladder.contains(&current) {
        return ladder.get(chosen).copied().unwrap_or(bottom);
    }
    if forward {
        ladder
            .iter()
            .copied()
            .find(|rung| above(*rung, current))
            .unwrap_or(bottom)
    } else {
        ladder
            .iter()
            .copied()
            .rfind(|rung| above(current, *rung))
            .unwrap_or(bottom)
    }
}

/// [`rung_of`] over [`FRAME_CAPS`].
#[must_use]
pub fn frame_cap_rung(current: FrameLimit) -> usize {
    rung_of(&FRAME_CAPS, current, is_above)
}

/// [`stepped`] over [`FRAME_CAPS`].
#[must_use]
pub fn frame_cap_stepped(current: FrameLimit, forward: bool, chosen: usize) -> FrameLimit {
    stepped(&FRAME_CAPS, current, forward, chosen, is_above)
}

/// How a ceiling is written beside its row.
#[must_use]
pub fn frame_cap_label(limit: FrameLimit) -> String {
    match limit.rate() {
        0 => "unlimited".to_string(),
        fps => format!("{fps} fps"),
    }
}

/// The id of the row that steps `[engine.video] anisotropic_filtering`.
pub const ANISOTROPY_ID: crcbl::ui::WidgetId = FRAME_CAP_ID + 1;

/// The anisotropies the row steps through, **in ascending order**.
///
/// A ladder for [`FRAME_CAPS`]' reason: the value is a count of taps a sampler
/// takes along a footprint, and hardware steps it in powers of two, so a groove
/// over the range would let a player ask for `6` and get `8`'s cost with a
/// number that says otherwise. Its top is
/// [`MAX_ANISOTROPIC_FILTERING`](crcbl::settings::MAX_ANISOTROPIC_FILTERING) —
/// the desktop ceiling the key reads up to — and a device whose own ceiling is lower clamps below the screen's back,
/// which the renderer does and this row cannot see.
///
/// The row is a cycler over this table, like the cap's.
pub const ANISOTROPIES: [f32; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];

/// [`rung_of`] over [`ANISOTROPIES`].
///
/// A `NaN` is above nothing and below nothing, so it sits on the top rung and
/// steps from there; the key's reader never hands one over.
#[must_use]
pub fn anisotropy_rung(current: f32) -> usize {
    rung_of(&ANISOTROPIES, current, |a, b| a > b)
}

/// [`stepped`] over [`ANISOTROPIES`]: a hand-written `6` steps up to `8` and
/// back to `4`.
#[must_use]
pub fn anisotropy_stepped(current: f32, forward: bool, chosen: usize) -> f32 {
    stepped(&ANISOTROPIES, current, forward, chosen, |a, b| a > b)
}

/// How an anisotropy is written beside its row: `off` at one, since one tap is
/// no anisotropy at all, and the count with an `x` above it.
///
/// An ASCII `x` rather than `×`, because the menu's atlas holds the printable
/// ASCII range and draws anything else as `.notdef`.
#[must_use]
pub fn anisotropy_label(anisotropy: f32) -> String {
    if anisotropy <= 1.0 {
        "off".to_string()
    } else {
        format!("{anisotropy}x")
    }
}

/// The id of the row that steps `[engine.video] antialiasing`.
pub const ANTIALIASING_ID: crcbl::ui::WidgetId = ANISOTROPY_ID + 1;

/// The rung an absent `antialiasing` key means: whatever the game's own stack
/// carries in its resolve slot.
///
/// Read off [`RenderEffects::DEFAULT_STACK`] rather than written down, because
/// that constant is the thing an absent key defers to — a row born on a
/// different rung would show the player a tier the run is not drawing, on the
/// very first frame and for a file with nothing wrong with it.
pub const DEFAULT_ANTIALIASING: Antialiasing =
    Antialiasing::from_effects(RenderEffects::DEFAULT_STACK);

/// [`rung_of`] over [`Antialiasing::ALL`].
///
/// **Not [`rung_of`] itself**, and the difference is what the enum bought: the
/// key's reader answers with a rung or with nothing at all, so there is no
/// value between rungs for the highest-rung-not-above rule to place. A tier
/// missing from the ladder would be a rung a player could reach from a file and
/// not from the row, which `the_antialiasing_ladder_is_the_whole_enum` is what
/// catches.
#[must_use]
pub fn antialiasing_rung(current: Antialiasing) -> usize {
    Antialiasing::ALL
        .iter()
        .position(|rung| *rung == current)
        .unwrap_or(0)
}

/// [`stepped`] over [`Antialiasing::ALL`]: the rung the widget chose.
///
/// Not [`stepped`] itself for [`antialiasing_rung`]'s reason — there is no
/// off-ladder value to step *from*, so all that is left of that function is its
/// first branch.
#[must_use]
pub fn antialiasing_stepped(chosen: usize) -> Antialiasing {
    Antialiasing::ALL
        .get(chosen)
        .copied()
        .unwrap_or(Antialiasing::ALL[0])
}

/// How a tier is written beside its row: `off` at the bottom rung, since no
/// resolve at all is what a player reads as off, and the key's own word above
/// it.
///
/// The upper rungs are [`Antialiasing::name`]'s spelling rather than a second
/// one, so the row and the settings-file panel under `F3` cannot disagree about
/// which filter is picked.
#[must_use]
pub const fn antialiasing_label(tier: Antialiasing) -> &'static str {
    match tier {
        Antialiasing::None => "off",
        other => other.name(),
    }
}

/// The id of the groove that sets `[engine.video] render_scale`.
pub const RENDER_SCALE_ID: crcbl::ui::WidgetId = ANTIALIASING_ID + 1;

/// The render scale a handle `position` of the way along the groove names.
///
/// A groove rather than a ladder, because the key is a continuum the renderer
/// clamps to `MIN_RENDER_SCALE..=1.0` and every point of it is a frame a player
/// might mean — unlike a frame rate or an anisotropy, which hardware steps.
/// Linear across that range, so the left end of the groove is the smallest
/// frame the renderer draws and the right end is the whole extent; there is no
/// perceptual taper to apply to a pixel count.
///
/// Through the widget's own clamp for [`gain_at`]'s reason: a `NaN` lands at
/// the left end rather than being handed back by `f32::clamp`.
#[must_use]
pub fn scale_at(position: f32) -> f32 {
    MIN_RENDER_SCALE + Slider::new(position).position() * (1.0 - MIN_RENDER_SCALE)
}

/// Where the handle sits for `scale` — [`scale_at`] the other way round.
#[must_use]
pub fn scale_handle_at(scale: f32) -> f32 {
    Slider::new((scale - MIN_RENDER_SCALE) / (1.0 - MIN_RENDER_SCALE)).position()
}

/// The id of the switch for the `index`th entry of [`VIDEO_KEYS`], numbered
/// past the last video row in that table's order.
///
/// Read back off the set by [`effect_of`], the way a fader's id is by
/// [`bus_of`] — the table is the one place the keys are spelled, so the rows
/// are derived from it rather than listed again here.
#[must_use]
pub const fn effect_id(index: usize) -> crcbl::ui::WidgetId {
    RENDER_SCALE_ID + 1 + index as crcbl::ui::WidgetId
}

/// The effect a switch id names, or `None` for an id that is not a switch.
#[must_use]
pub fn effect_of(id: crcbl::ui::WidgetId) -> Option<RenderEffects> {
    VIDEO_KEYS
        .iter()
        .enumerate()
        .find(|(index, _)| effect_id(*index) == id)
        .map(|(_, (_, effect))| *effect)
}

/// The label a switch wears: its key, as the screen spells rows —
/// `ambient_occlusion` is `AMBIENT OCCLUSION`.
#[must_use]
pub fn effect_label(key: &str) -> String {
    key.replace('_', " ").to_uppercase()
}

/// How a switch's state is written beside it.
#[must_use]
pub const fn switch_label(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The choice a switch's cycler holds for `on`: `off` first, so the row reads
/// `off >` and `< on` — the chevron points the way the switch would go.
#[must_use]
pub const fn switch_rung(on: bool) -> usize {
    on as usize
}

/// How many choices a switch's cycler has: off and on.
pub const SWITCH_RUNGS: usize = 2;

/// The id of the row that writes a whole quality tier.
///
/// Numbered past the last switch, which has nothing to do with where the row
/// sits: [`menus`] decides the order and puts this one at the top, and no
/// reader here turns an id into a position. Numbering it at the end is what
/// keeps every other id where it was.
pub const QUALITY_ID: crcbl::ui::WidgetId = effect_id(VIDEO_KEYS.len());

/// The rung the tier row sits on for the tier
/// [`selected`](crcbl::settings::presets::selected) answered — the bottom rung
/// for a stack that is on none.
///
/// [`CUSTOM`] is not a rung, because there is no set of values to write for it:
/// it is what the label reads when the covered keys are not any one tier's set,
/// which includes a run that has never chosen anything. So a custom stack sits
/// on the bottom rung and steps from there, the way an off-ladder anisotropy
/// does — and the row still *says* `custom`, since its hint is
/// [`label`](crcbl::settings::presets::label) and not the rung's name. The rung
/// is only where the next press starts from.
#[must_use]
pub fn quality_rung(tier: Option<QualityPreset>) -> usize {
    tier.and_then(|tier| QualityPreset::ALL.iter().position(|rung| *rung == tier))
        .unwrap_or(0)
}

/// [`stepped`] over [`QualityPreset::ALL`]: the tier the widget chose.
///
/// Not [`stepped`] itself, for [`antialiasing_stepped`]'s reason — every tier
/// is a rung, so there is no value between rungs for that function's rule to
/// place.
#[must_use]
pub fn quality_stepped(chosen: usize) -> QualityPreset {
    QualityPreset::ALL
        .get(chosen)
        .copied()
        .unwrap_or(QualityPreset::ALL[0])
}

/// The id of the row that steps `[engine.video] display_mode`.
///
/// Numbered past [`QUALITY_ID`] for that row's reason: every id below it stays
/// where it was, whatever [`menus`] does with the order.
pub const DISPLAY_MODE_ID: crcbl::ui::WidgetId = QUALITY_ID + 1;

/// The id of the row that steps `[engine.video] present_mode`.
pub const PRESENT_MODE_ID: crcbl::ui::WidgetId = DISPLAY_MODE_ID + 1;

/// The rung the display-mode row sits on for `mode`: its word's place in
/// [`DISPLAY_MODE_NAMES`].
#[must_use]
pub fn display_mode_rung(mode: DisplayMode) -> usize {
    DISPLAY_MODE_NAMES
        .iter()
        .position(|name| *name == display_mode_name(mode))
        .unwrap_or(0)
}

/// The rung the present-mode row sits on for `pacing`: its place in
/// [`Pacing::ALL`], which is [`PRESENT_MODE_NAMES`]' order.
#[must_use]
pub fn present_mode_rung(pacing: Pacing) -> usize {
    Pacing::ALL
        .iter()
        .position(|rung| *rung == pacing)
        .unwrap_or(0)
}

/// What this sample's own rows do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Write the edited settings back to wherever they were read from.
    Save,
    /// Put every setting back to its default — which is what an absent key
    /// means: every bus at unity, no frame ceiling and the engine's own
    /// anisotropy.
    Reset,
    /// Open the `CONTROLS` page.
    Controls,
    /// Go back from the `CONTROLS` page to the settings.
    Back,
    /// Listen for the input to bind to the given entry of
    /// [`crate::controls::ACTIONS`].
    Rebind(usize),
    /// Put every action back on its default bindings.
    ResetControls,
    /// Take the clashing input from the other action — see
    /// [`crate::controls`].
    Swap,
    /// Leave both clashing actions as they were.
    Cancel,
}

/// Which menu a frame shows. One of them is always on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuKind {
    /// The settings screen.
    #[default]
    Settings,
    /// The `CONTROLS` page.
    Controls,
    /// The clash panel the `CONTROLS` page asks over.
    Conflict,
}

/// This sample's menus, keyed by the state each belongs to.
pub type Menus = MenuSet<MenuKind>;

/// The gain a handle `position` of the way along the groove names.
///
/// See the [module docs](self) for why this is not the identity.
#[must_use]
pub fn gain_at(position: f32) -> f32 {
    // Through the widget's own clamp rather than one of this module's, so the
    // number the screen writes is the one the handle will hold on the frame
    // after — and so a `NaN` lands at nought instead of being handed straight
    // back by `f32::clamp`.
    let position = Slider::new(position).position();
    position * position
}

/// Where the handle sits for `gain` — [`gain_at`] the other way round.
#[must_use]
pub fn handle_at(gain: f32) -> f32 {
    Slider::new(gain).position().sqrt()
}

/// How a gain is written beside its groove.
#[must_use]
pub fn percent(gain: f32) -> String {
    format!("{:.0}%", gain * 100.0)
}

/// The whole hint on a bus's row: its gain, and a mark when the bus carries
/// nothing to hear.
///
/// Options' exit criteria want a control with no
/// implementation to say so. Two of the six buses have no content — see
/// [`crate::audio`] — and their faders write a key that nothing in this process
/// reads back as sound, which without the mark is indistinguishable from broken
/// audio.
#[must_use]
pub fn fader_hint(gain: f32, audible: bool) -> String {
    if audible {
        percent(gain)
    } else {
        format!("{} {SILENT_MARK}", percent(gain))
    }
}

/// What [`fader_hint`] writes after the gain of a bus with nothing on it.
pub const SILENT_MARK: &str = "(silent)";

/// What a row writes after a renderer-bound setting differs from the value this
/// run opened with.
///
/// This applies to anisotropy, render scale and effect settings, which need a
/// renderer to consume them. Frame limits instead reach the loop live and never
/// use this mark.
pub const NEXT_START_MARK: &str = "(next start)";

/// What the frame-cap row writes between the file's ceiling and the rate this
/// run actually runs at, when the two differ.
///
/// The capabilities plan's clamp rule (`docs/backends.md`): `[engine.video]`
/// may only clamp downward, so the game's own limit — its `--fps`, or the
/// default it was built with — is held under the file's ceiling by
/// `FrameLimit::clamped_to` in `Loop::new`. A player who wrote 240 into a
/// sample launched at 60 gets 60, and a row that showed 240 with nothing beside
/// it would be claiming a rate the run never reaches. Requested and resolved
/// are shown apart where they differ (`docs/samples.md`).
pub const HELD_MARK: &str = "held to";

/// The label a bus wears on its row.
#[must_use]
pub const fn label(bus: Bus) -> &'static str {
    match bus {
        Bus::Master => "MASTER",
        Bus::Music => "MUSIC",
        Bus::Sfx => "EFFECTS",
        Bus::Ui => "INTERFACE",
        Bus::Voice => "VOICE",
        Bus::Ambience => "AMBIENCE",
    }
}

/// The screen, with every fader placed from `gains` — one per bus, in
/// [`Bus::ALL`]'s order.
///
/// Built from the gains the run opened with rather than from a default, for
/// `apps/viewer`'s reason: a panel whose handles started in the middle of the
/// groove would be lying about the player's file on its first frame.
#[must_use]
pub fn menus(gains: &[(Bus, f32); Bus::ALL.len()]) -> Menus {
    let mut items = vec![
        // **The top row, because it writes the rows under it.** A tier is a
        // writer and not a key — see [`crcbl::settings::presets`] — so choosing
        // one moves the `RENDER SCALE`, `ANTIALIASING` and `VOLUMETRIC FOG`
        // rows below rather than holding a value of its own, and a row that
        // rewrites its neighbours belongs above them where a player can see
        // what moved.
        //
        // Born on [`CUSTOM`], which is what the covered keys hold before
        // anything has chosen a tier; the first frame reads the file's own
        // answer over it like every other row here.
        MenuItem::cycler(
            QUALITY_ID,
            "QUALITY",
            CUSTOM,
            QualityPreset::ALL.len(),
            quality_rung(None),
        ),
        MenuItem::new(FULLSCREEN_ID, "FULLSCREEN", "F11"),
        // The two keys that can blank the screen, beside the button that
        // toggles the first of them. **Neither writes its key**: a step asks
        // the loop to apply it live and hold it on the engine's confirm
        // prompt, and the key reaches the file only when the player keeps it
        // — see `Screen::menu_kind`. Born on what an absent key means and
        // placed on the file's word by the first frame, like every row here.
        MenuItem::cycler(
            DISPLAY_MODE_ID,
            "DISPLAY MODE",
            display_mode_name(DisplayMode::Windowed),
            DISPLAY_MODE_NAMES.len(),
            display_mode_rung(DisplayMode::Windowed),
        ),
        MenuItem::cycler(
            PRESENT_MODE_ID,
            "PRESENT MODE",
            Pacing::Auto.name(),
            PRESENT_MODE_NAMES.len(),
            present_mode_rung(Pacing::Auto),
        ),
        MenuItem::new(DEBUG_OVERLAY_ID, "DEBUG PANEL", "F3"),
        // Beside `FULLSCREEN`, because both are `[engine.video]` and a player
        // looking for one is looking for the other. Born on no ceiling — what
        // an absent key means — and placed on the file's rung by the first
        // frame, like a fader; its caption is written every frame by
        // `Screen::menu_kind`.
        MenuItem::cycler(
            FRAME_CAP_ID,
            "FRAME CAP",
            frame_cap_label(FrameLimit::unlimited()),
            FRAME_CAPS.len(),
            frame_cap_rung(FrameLimit::unlimited()),
        ),
        // The other `[engine.video]` key, beside the first, and placed and
        // written the same way.
        MenuItem::cycler(
            ANISOTROPY_ID,
            "ANISOTROPY",
            anisotropy_label(DEFAULT_ANISOTROPY),
            ANISOTROPIES.len(),
            anisotropy_rung(DEFAULT_ANISOTROPY),
        ),
        // The AA ladder, beside the other two: it is a video key rather than an
        // effect switch, because one resolve slot cannot be two independent
        // bits. **Born on the game's own rung** — whatever
        // `RenderEffects::DEFAULT_STACK` carries — rather than on the bottom of
        // the ladder, because that is what an absent key means here: the view's
        // stack keeps the slot. The first frame corrects it to the file's rung
        // like the two above.
        MenuItem::cycler(
            ANTIALIASING_ID,
            "ANTIALIASING",
            antialiasing_label(DEFAULT_ANTIALIASING),
            Antialiasing::ALL.len(),
            antialiasing_rung(DEFAULT_ANTIALIASING),
        ),
        // The fourth video key, a groove: the whole extent at the right end,
        // which is what an absent key means. Walked down to the file's value
        // by the first frame, like a fader.
        MenuItem::slider(RENDER_SCALE_ID, "RENDER SCALE", percent(1.0), 1.0),
    ];
    // One switch per effect key, on: what an absent key means, and what the
    // first frame corrects to the file's answer.
    items.extend(VIDEO_KEYS.iter().enumerate().map(|(index, (key, _))| {
        MenuItem::cycler(
            effect_id(index),
            effect_label(key),
            switch_label(true),
            SWITCH_RUNGS,
            switch_rung(true),
        )
    }));
    items.extend(gains.iter().map(|(bus, gain)| {
        MenuItem::slider(
            fader_id(*bus),
            label(*bus),
            percent(*gain),
            handle_at(*gain),
        )
    }));
    items.push(MenuItem::new(SAVE_ID, "SAVE", ""));
    items.push(MenuItem::new(RESET_ID, "RESET", ""));
    // Last, below the buttons that write the settings file: the page it opens
    // writes the profile, not that file, and every row above keeps its place
    // for `web/tools/browser-e2e.mjs`, which walks down to them by count.
    items.push(MenuItem::new(crate::controls::CONTROLS_ID, "CONTROLS", ""));
    let (controls, conflict) = crate::controls::menus();
    MenuSet::new(
        MenuKind::Settings,
        vec![
            (MenuKind::Settings, Menu::new("SETTINGS", items)),
            (MenuKind::Controls, controls),
            (MenuKind::Conflict, conflict),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crcbl::settings::MAX_ANISOTROPIC_FILTERING;

    /// **The ladder is ascending, which everything else here assumes.**
    ///
    /// [`rung_of`] takes the highest rung not above the value, so a table
    /// written out of order would put a value on whatever rung happened to be
    /// last and step from there. The order is also the order a player sees,
    /// and a settings list that jumps about is a different bug with the same
    /// cause.
    #[test]
    fn the_frame_cap_ladder_climbs() {
        for pair in FRAME_CAPS.windows(2) {
            assert!(
                is_above(pair[1], pair[0]),
                "{:?} does not sit above {:?}",
                pair[1],
                pair[0],
            );
        }
        assert_eq!(
            *FRAME_CAPS.last().expect("the ladder has rungs"),
            FrameLimit::unlimited(),
            "no ceiling is the highest ceiling, so it is the last rung",
        );
    }

    /// **Unlimited is the largest ceiling, not the smallest.**
    ///
    /// It is spelled zero, so every comparison that reaches for the rate gets
    /// this backwards — which is the whole reason [`is_above`] asks
    /// [`FrameLimit::clamped_to`] instead.
    #[test]
    fn no_ceiling_sits_above_every_ceiling() {
        for rung in FRAME_CAPS {
            if rung == FrameLimit::unlimited() {
                continue;
            }
            assert!(is_above(FrameLimit::unlimited(), rung), "{rung:?}");
            assert!(!is_above(rung, FrameLimit::unlimited()), "{rung:?}");
            assert!(!is_above(rung, rung), "a rung is not above itself");
        }
    }

    /// **A rung sits on itself, and a step from it lands on the rung the
    /// widget chose** — forward, back, and `ENTER`'s wrap from the top back to
    /// the bottom, which is what makes the cycler and the key agree.
    #[test]
    fn a_rung_sits_on_itself_and_steps_to_the_rung_the_widget_chose() {
        for (index, rung) in FRAME_CAPS.into_iter().enumerate() {
            assert_eq!(frame_cap_rung(rung), index, "{rung:?}");
            let next = (index + 1) % FRAME_CAPS.len();
            assert_eq!(frame_cap_stepped(rung, true, next), FRAME_CAPS[next]);
            if index > 0 {
                assert_eq!(
                    frame_cap_stepped(rung, false, index - 1),
                    FRAME_CAPS[index - 1]
                );
            }
        }
        for (index, rung) in ANISOTROPIES.into_iter().enumerate() {
            assert_eq!(anisotropy_rung(rung), index, "{rung}");
            let next = (index + 1) % ANISOTROPIES.len();
            assert_eq!(anisotropy_stepped(rung, true, next), ANISOTROPIES[next]);
        }
    }

    /// **A value that is not on the ladder sits on the rung below it, steps
    /// up to the rung above and back to the rung below**, rather than to an
    /// arbitrary place.
    ///
    /// A player who typed `frame_limit = 90` into the file by hand is the case:
    /// the screen has to do something with it, and a press that jumped past
    /// the nearest rung would silently take their setting further from what
    /// they asked for than one press should. The widget itself has moved to
    /// the rung below the one it sat on, which is why a step back is not the
    /// rung the widget chose.
    #[test]
    fn a_rate_between_rungs_steps_to_the_rung_on_either_side() {
        for pair in FRAME_CAPS.windows(2) {
            let (below, above) = (pair[0], pair[1]);
            let Some(rate) = above.rate().checked_sub(1) else {
                // Unlimited is spelled zero; the rate just under it is 240's.
                continue;
            };
            let between = FrameLimit::fps(rate);
            let rung = frame_cap_rung(between);
            assert_eq!(FRAME_CAPS[rung], below, "{rate} fps sits on {below:?}");
            assert_eq!(frame_cap_stepped(between, true, rung + 1), above);
            assert_eq!(
                frame_cap_stepped(between, false, rung.saturating_sub(1)),
                below
            );
        }
        // Between the top two, where the rate under "unlimited" is 240's.
        assert_eq!(
            frame_cap_stepped(FrameLimit::fps(500), true, 6),
            FrameLimit::unlimited()
        );
        assert_eq!(
            frame_cap_stepped(FrameLimit::fps(500), false, 4),
            FrameLimit::fps(240)
        );
        // Under the whole ladder: the bottom rung, whichever way.
        assert_eq!(frame_cap_rung(FrameLimit::fps(1)), 0);
        assert_eq!(
            frame_cap_stepped(FrameLimit::fps(1), true, 1),
            FRAME_CAPS[0]
        );
        assert_eq!(
            frame_cap_stepped(FrameLimit::fps(1), false, 0),
            FRAME_CAPS[0]
        );
    }

    /// The row's text names the rate, and says so in words when there is none.
    #[test]
    fn a_ceiling_is_written_as_a_rate_and_no_ceiling_is_written_as_words() {
        assert_eq!(frame_cap_label(FrameLimit::fps(144)), "144 fps");
        assert_eq!(frame_cap_label(FrameLimit::unlimited()), "unlimited");
        assert_eq!(
            frame_cap_label(FrameLimit::fps(0)),
            frame_cap_label(FrameLimit::unlimited()),
            "zero is how the file spells no ceiling",
        );
    }

    /// **The anisotropy ladder is ascending and spans the key's whole range**:
    /// its bottom is the one tap that is no anisotropy, its top is the ceiling
    /// the key reads up to, and the engine's default is a rung — so `RESET`
    /// lands on a value the row could have stepped to.
    #[test]
    fn the_anisotropy_ladder_climbs_from_off_to_the_keys_ceiling() {
        for pair in ANISOTROPIES.windows(2) {
            assert!(
                pair[1] > pair[0],
                "{} does not sit above {}",
                pair[1],
                pair[0]
            );
        }
        assert_eq!(ANISOTROPIES[0], 1.0, "the bottom rung is off");
        assert_eq!(
            *ANISOTROPIES.last().expect("the ladder has rungs"),
            MAX_ANISOTROPIC_FILTERING,
            "the top rung is the most the key reads",
        );
        assert!(
            ANISOTROPIES.contains(&DEFAULT_ANISOTROPY),
            "the engine's default {DEFAULT_ANISOTROPY} is not a rung",
        );
    }

    /// A value between rungs — a hand-written `6` — sits on `4`, steps up to
    /// `8` and back to `4`; a value under the ladder steps onto its bottom;
    /// and a `NaN` sits on the top rung rather than off the ladder.
    #[test]
    fn an_anisotropy_between_rungs_steps_to_the_rung_on_either_side() {
        assert_eq!(anisotropy_rung(6.0), 2);
        assert_eq!(anisotropy_stepped(6.0, true, 3), 8.0);
        assert_eq!(anisotropy_stepped(6.0, false, 1), 4.0);
        assert_eq!(anisotropy_rung(0.5), 0);
        assert_eq!(anisotropy_stepped(0.5, true, 1), ANISOTROPIES[0]);
        assert_eq!(anisotropy_stepped(0.5, false, 0), ANISOTROPIES[0]);
        assert_eq!(anisotropy_rung(f32::NAN), ANISOTROPIES.len() - 1);
    }

    /// **The AA ladder is the whole enum, in the enum's own order, and every
    /// rung names itself back.**
    ///
    /// A tier missing from the ladder is a rung a player can reach by editing
    /// the file and cannot reach from the row — a setting the screen shows and
    /// cannot restore. The labels are checked against
    /// [`Antialiasing::name`] rather than written out, so the row and the
    /// settings-file panel cannot drift; `off` is the one word that is the
    /// screen's rather than the key's, and it is asserted to be exactly that.
    #[test]
    fn the_antialiasing_ladder_is_the_whole_enum() {
        for (index, tier) in Antialiasing::ALL.into_iter().enumerate() {
            assert_eq!(antialiasing_rung(tier), index, "{tier:?}");
            assert_eq!(antialiasing_stepped(index), tier);
            let next = (index + 1) % Antialiasing::ALL.len();
            assert_eq!(
                antialiasing_stepped(next),
                Antialiasing::ALL[next],
                "{tier:?} did not wrap onto the rung the widget chose",
            );
            assert!(
                antialiasing_label(tier)
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic()),
                "the label has to be in the atlas",
            );
        }
        assert_eq!(antialiasing_label(Antialiasing::None), "off");
        assert_eq!(
            antialiasing_label(Antialiasing::Fxaa),
            Antialiasing::Fxaa.name(),
        );
        assert_eq!(
            antialiasing_label(Antialiasing::Cmaa2),
            Antialiasing::Cmaa2.name(),
        );

        // A rung the widget cannot have chosen lands on the bottom rather than
        // off the ladder — the widget clamps, so this is the arm nothing else
        // exercises.
        assert_eq!(
            antialiasing_stepped(Antialiasing::ALL.len()),
            Antialiasing::ALL[0],
        );

        // The rung the row is born on is the one an absent key means.
        assert_eq!(DEFAULT_ANTIALIASING, Antialiasing::Cmaa2);
        assert!(Antialiasing::ALL.contains(&DEFAULT_ANTIALIASING));
    }

    /// A switch is a two-rung cycler with `off` first, so the chevron points
    /// the way the switch would go.
    #[test]
    fn a_switch_is_off_then_on() {
        assert_eq!(switch_rung(false), 0);
        assert_eq!(switch_rung(true), 1);
        assert_eq!(SWITCH_RUNGS, 2);
    }

    /// One tap is written as `off`; a count is written with its `x`, and a
    /// value the file spelled between rungs is written as it stands.
    #[test]
    fn an_anisotropy_is_written_as_a_count_and_one_is_written_as_off() {
        assert_eq!(anisotropy_label(1.0), "off");
        assert_eq!(anisotropy_label(8.0), "8x");
        assert_eq!(anisotropy_label(16.0), "16x");
        assert_eq!(anisotropy_label(6.0), "6x");
        assert!(
            anisotropy_label(DEFAULT_ANISOTROPY)
                .bytes()
                .all(|byte| byte.is_ascii_graphic()),
            "the label has to be in the atlas",
        );
    }

    /// Every bus has a row, no two rows share an id, and nothing on the screen
    /// claims an id the loop owns.
    #[test]
    fn every_bus_has_a_fader_of_its_own_and_no_row_claims_a_reserved_id() {
        let mut menus = menus(&Bus::ALL.map(|bus| (bus, 1.0)));
        menus.show(MenuKind::Settings);
        let menu = menus.current().expect("the screen is always showing");

        for bus in Bus::ALL {
            assert_eq!(
                bus_of(fader_id(bus)),
                Some(bus),
                "{bus:?}'s id must name it back",
            );
            assert!(
                menu.items().iter().any(|item| item.id == fader_id(bus)),
                "{bus:?} has no row",
            );
        }

        let mut ids: Vec<_> = menu.items().iter().map(|item| item.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "two rows share an id");

        for item in menu.items() {
            let reserved = item.id < FIRST_GAME_ID;
            let engine_owned = item.id == FULLSCREEN_ID || item.id == DEBUG_OVERLAY_ID;
            assert_eq!(
                reserved, engine_owned,
                "{} claims {}, which is not its to claim",
                item.label, item.id,
            );
        }
    }

    /// The two conversions are each other's inverse across the groove, which is
    /// what stops a fader drifting every time the screen reconciles it.
    #[test]
    fn the_taper_round_trips_and_puts_the_middle_of_the_groove_a_quarter_up() {
        for step in 0_u8..=20 {
            let position = f32::from(step) / 20.0;
            let back = handle_at(gain_at(position));
            assert!(
                (back - position).abs() < 1e-5,
                "a handle at {position} came back at {back}",
            );
        }
        assert!((gain_at(0.5) - 0.25).abs() < 1e-6);
        assert!((gain_at(1.0) - 1.0).abs() < 1e-6);
        assert!((gain_at(0.0)).abs() < 1e-6);
    }

    /// A `NaN` from a broken settings file lands at an end of the groove rather
    /// than making every later comparison false.
    #[test]
    fn a_handle_that_is_not_a_number_lands_at_an_end_of_the_groove() {
        assert_eq!(gain_at(f32::NAN), 0.0);
        assert_eq!(handle_at(f32::NAN), 0.0);
        assert_eq!(gain_at(2.0), 1.0);
        assert_eq!(handle_at(-1.0), 0.0);
    }

    /// The number beside the groove is the gain, not the handle: a fader at
    /// half its travel is a quarter of the amplitude and has to say so.
    #[test]
    fn the_value_beside_a_groove_is_the_gain() {
        assert_eq!(percent(gain_at(0.5)), "25%");
        assert_eq!(percent(1.0), "100%");
        assert_eq!(percent(0.0), "0%");
    }

    /// **The scale groove spans exactly what the renderer accepts**, its two
    /// conversions are each other's inverse, and it is linear — the middle of
    /// the groove is the middle of the range, not a quarter of it.
    #[test]
    fn the_scale_groove_runs_from_the_smallest_frame_to_the_whole_extent() {
        assert_eq!(scale_at(0.0), MIN_RENDER_SCALE, "the left end is the floor");
        assert_eq!(scale_at(1.0), 1.0, "the right end is the whole extent");
        let middle = f32::midpoint(MIN_RENDER_SCALE, 1.0);
        assert!((scale_at(0.5) - middle).abs() < 1e-6, "{}", scale_at(0.5));
        for step in 0_u8..=20 {
            let position = f32::from(step) / 20.0;
            let back = scale_handle_at(scale_at(position));
            assert!(
                (back - position).abs() < 1e-5,
                "a handle at {position} came back at {back}",
            );
        }
    }

    /// **Every effect key has a switch of its own, and the ids name their
    /// effects back** — so a press on one row cannot flip another's key.
    #[test]
    fn every_effect_key_has_a_switch_that_names_it_back() {
        let mut menus = menus(&Bus::ALL.map(|bus| (bus, 1.0)));
        menus.show(MenuKind::Settings);
        let menu = menus.current().expect("the screen is always showing");
        for (index, (key, effect)) in VIDEO_KEYS.iter().enumerate() {
            let id = effect_id(index);
            assert_eq!(effect_of(id), Some(*effect), "{key}'s id must name it back");
            let row = menu
                .items()
                .iter()
                .find(|item| item.id == id)
                .unwrap_or_else(|| panic!("{key} has no row"));
            assert_eq!(row.label, effect_label(key));
            assert_eq!(
                menu.cycler(id),
                Some(switch_rung(true)),
                "{key}'s switch is not a cycler born on"
            );
        }
        assert_eq!(effect_of(RENDER_SCALE_ID), None);
        assert_eq!(effect_of(effect_id(VIDEO_KEYS.len())), None);
        assert_eq!(effect_label("ambient_occlusion"), "AMBIENT OCCLUSION");
    }

    /// **The tier row is the first row on the screen, and every row a tier
    /// writes is below it.**
    ///
    /// Choosing a tier rewrites the render scale, the antialiasing rung and one
    /// of the effect switches, and a player watching those rows move cannot be
    /// looking at a row underneath them. The position is also what
    /// `web/tools/browser-e2e.mjs`'s `toFader` counts down from, so a row that
    /// drifted would walk that gate onto a groove nobody asked for.
    #[test]
    fn the_tier_row_is_the_first_row_and_the_rows_it_writes_are_below_it() {
        let mut menus = menus(&Bus::ALL.map(|bus| (bus, 1.0)));
        menus.show(MenuKind::Settings);
        let menu = menus.current().expect("the screen is always showing");
        let ids: Vec<_> = menu.items().iter().map(|item| item.id).collect();
        assert_eq!(
            ids.first().copied(),
            Some(QUALITY_ID),
            "the tier row is not the first row on the screen",
        );

        let place = |id| {
            ids.iter()
                .position(|held| *held == id)
                .unwrap_or_else(|| panic!("no row {id}"))
        };
        for below in [RENDER_SCALE_ID, ANTIALIASING_ID] {
            assert!(place(QUALITY_ID) < place(below), "row {below} is above it");
        }
        for (index, (key, _)) in VIDEO_KEYS.iter().enumerate() {
            assert!(
                place(QUALITY_ID) < place(effect_id(index)),
                "{key}'s switch is above the row that writes it",
            );
        }
    }

    /// **Every tier is a rung, in the table's own order, and a stack on no tier
    /// sits on the bottom one.**
    ///
    /// A tier missing from the ladder would be a column a player could reach
    /// from the console and not from the screen. `custom` is the one answer
    /// that is not a rung — there is nothing to write for it — so it parks on
    /// the bottom and the next press starts from there.
    #[test]
    fn every_tier_is_a_rung_and_a_stack_on_no_tier_sits_on_the_bottom() {
        for (index, tier) in QualityPreset::ALL.into_iter().enumerate() {
            assert_eq!(quality_rung(Some(tier)), index, "{tier:?}");
            assert_eq!(quality_stepped(index), tier);
        }
        assert_eq!(quality_rung(None), 0, "custom is not a rung");

        // A rung the widget cannot have chosen lands on the bottom rather than
        // off the ladder — the widget clamps, so this is the arm nothing else
        // exercises.
        assert_eq!(
            quality_stepped(QualityPreset::ALL.len()),
            QualityPreset::ALL[0],
        );
        for word in QualityPreset::ALL
            .map(QualityPreset::name)
            .iter()
            .chain(&[CUSTOM])
        {
            assert!(
                word.bytes().all(|byte| byte.is_ascii_graphic()),
                "the label {word:?} has to be in the atlas",
            );
        }
    }

    /// **The two display rows step every word their keys take, in the keys'
    /// own order**, so a rung and a word cannot disagree about which mode a
    /// press asks for.
    #[test]
    fn the_display_rows_step_every_word_their_keys_take() {
        for (index, name) in DISPLAY_MODE_NAMES.iter().enumerate() {
            let mode = crcbl::settings::display_mode_from_name(name).expect("its own word");
            assert_eq!(display_mode_rung(mode), index, "{name}");
        }
        for (index, pacing) in Pacing::ALL.into_iter().enumerate() {
            assert_eq!(present_mode_rung(pacing), index, "{pacing:?}");
            assert_eq!(PRESENT_MODE_NAMES[index], pacing.name());
        }
        let mut menus = menus(&Bus::ALL.map(|bus| (bus, 1.0)));
        menus.show(MenuKind::Settings);
        let menu = menus.current().expect("the screen is always showing");
        assert_eq!(menu.cycler(DISPLAY_MODE_ID), Some(0));
        assert_eq!(menu.cycler(PRESENT_MODE_ID), Some(0));
    }

    /// A value the groove cannot reach lands at an end of it rather than off
    /// it, and a `NaN` lands at the left end like a fader's does.

    #[test]
    fn a_scale_off_the_groove_lands_at_an_end_of_it() {
        assert_eq!(scale_handle_at(2.0), 1.0);
        assert_eq!(scale_handle_at(0.0), 0.0);
        assert_eq!(scale_handle_at(f32::NAN), 0.0);
        assert_eq!(scale_at(f32::NAN), MIN_RENDER_SCALE);
        assert_eq!(scale_at(2.0), 1.0);
    }
}
