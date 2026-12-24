//! Console variables, technique selection and shipped defaults for
//! [`crate::ssao`].

use crcbl_shaders::ssao;

use super::Ssao;

crcbl_console::convar! {
    /// Planes each pixel sweeps for a horizon: 4 ships, 2 drops the eighth turn.
    ///
    /// **Four since 2026-09-03, and only worth having with two blur passes.**
    /// The sixteen `SLICE_DIRECTIONS` entries reduce, modulo a half turn, to
    /// eight orientations that the quarter turn permutes onto themselves; the
    /// eighth turn is the one turn that leaves the set, taking the
    /// neighbourhood to twelve. On its own that is a *regression* — measured on
    /// radv it takes the tangential line from 37 sharp edges to 100, because
    /// four orientations arrive with no wider blur to average the tile phases
    /// against. Paired with [`r_ssao_blur_passes`] at two it reaches none.
    pub static r_ssao_slices: i64 in 2 ..= 4 = 4;
}

crcbl_console::convar! {
    /// Times the occlusion blur runs over the raw channel: 2 ships.
    ///
    /// **Two since 2026-09-03.** The second pass is the cheap half of that
    /// change — one more pass of the same footprint, where the extra slices
    /// double the gather — and on its own it already takes the tangential line
    /// from 37 sharp edges to 8. It widens the footprint over the same tile,
    /// which at this footprint is what averages the phases rather than what
    /// spreads them.
    pub static r_ssao_blur_passes: i64 in 1 ..= 2 = 2;
}

crcbl_console::convar! {
    /// Exponent the measured occlusion is raised to: 1 ships, over it darkens.
    pub static r_ssao_intensity: f32 in 0.25 ..= 4.0 = 1.0;
}

crcbl_console::convar! {
    /// Gather a bent direction beside the scalar and steer the ambient by it.
    pub static r_ssao_bent_normals: bool = true;
}

crcbl_console::convar! {
    /// The disc the horizons are swept over, in world units: 0.5 ships.
    pub static r_ssao_radius: f32 in 0.0625 ..= 4.0 = 0.5;
}

crcbl_console::convar! {
    /// Which gather runs: `gtao` ships, `hemisphere` is the cheap tier.
    pub static r_ssao_technique: &'static str one_of ["gtao", "hemisphere"] = "gtao";
}

crcbl_console::convar! {
    /// Compare the console's occlusion against the shipped one: seam at 0..1.
    pub static r_ssao_split: f32 in 0.0 ..= 1.0 = 0.0;
}

/// [`r_ssao_slices`] as the shader's uniform wants it.
///
/// Clamped on the way through rather than trusted: the variable's own range is
/// the console's guard, and this is the one that holds if the constant the
/// shader declares ever moves below it. `ssao.slang`'s `slice_count` clamps
/// again on its side, which is where a value that never reached this function
/// at all is caught.
pub fn slice_count() -> u8 {
    let asked = r_ssao_slices.get_i64().clamp(
        i64::from(ssao::SLICE_COUNT_DEFAULT),
        i64::from(ssao::SLICE_COUNT_MAX),
    );
    u8::try_from(asked).unwrap_or(ssao::SLICE_COUNT_DEFAULT)
}

/// [`r_ssao_intensity`] as the shader's uniform wants it.
///
/// Clamped on the way through for [`slice_count`]'s reason exactly: the
/// variable's own range is the console's guard and this is the one that holds
/// if `shaders/ssao_upsample.slang`'s bounds ever move inside it.
/// `ao_intensity` clamps again on its side, which is where a value that never
/// reached this function at all is caught — and where a zero is answered with
/// `crcbl_shaders::ssao::INTENSITY_DEFAULT` rather than with the floor, because
/// every visibility raised to zero is one and that frame has no occlusion in it.
pub fn intensity() -> f32 {
    r_ssao_intensity
        .get_f32()
        .clamp(ssao::INTENSITY_MIN, ssao::INTENSITY_MAX)
}

/// [`r_ssao_bent_normals`] as the shader's uniform wants it.
///
/// **On by default**, unlike the two switches above, which default to what
/// ships: the direction is the half of the AO rung worth having, so the frame a person gets without
/// touching anything is the one with it. Turning it off leaves the gather
/// writing the zero sentinel, and every consumer answers that with the shading
/// normal it already had — see `shaders/ssao.slang`'s `bent_normals`.
pub fn bent_normals() -> bool {
    r_ssao_bent_normals.get_bool()
}

/// Whether a gather may write a bent direction on a frame whose near side runs
/// `technique` with the switch at `bent`, where `compared` says the frame
/// splits at [`r_ssao_split`]'s seam.
///
/// Only `ssao.slang` with its switch on measures one: `ssao_hemisphere.slang`
/// writes the sentinel unconditionally, and so does `ssao.slang` with
/// `camera.params.w` at zero. A comparing frame runs [`shipped`]'s side as
/// well, and that side's answer is the shipped technique and switch, whatever
/// the console holds — so the filters may skip the direction only when **both**
/// sides wrote none. See [`Ssao::filters_for`].
pub fn writes_bent(technique: Technique, bent: bool, compared: bool) -> bool {
    let near = technique == Technique::Gtao && bent;
    let far = compared && shipped_technique() == Technique::Gtao && shipped().3;
    near || far
}

/// [`r_ssao_radius`] as the shader's uniform wants it.
///
/// Clamped on the way through for [`slice_count`]'s reason exactly.
/// `sampling_radius` clamps again on its side, which is where a value that
/// never reached this function at all is caught — and where a zero is answered
/// with [`ssao::RADIUS_DEFAULT`] rather than with the floor, because world
/// units have no zero that means anything and an unwritten block is a producer
/// that chose nothing.
pub fn radius() -> f32 {
    r_ssao_radius
        .get_f32()
        .clamp(ssao::RADIUS_MIN, ssao::RADIUS_MAX)
}

/// The gather a frame runs: one of the two shaders that write the raw channel.
///
/// **A technique is a pipeline and not a uniform**, which is what separates
/// this from every other switch in this module: the two are separate modules
/// (see [`crate::ssao`]'s header) and therefore separate pipelines, so
/// [`Ssao::add_passes`] selects rather than [`Ssao::begin_frame`] writing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Technique {
    /// `shaders/ssao.slang`'s horizon integral. What ships.
    Gtao,
    /// `shaders/ssao_hemisphere.slang`'s eight depth comparisons. The cheap
    /// tier, and it writes no bent direction.
    Hemisphere,
}

impl Technique {
    /// The name [`r_ssao_technique`] holds for this one.
    ///
    /// The `convar!` needs literals, so the names are written twice;
    /// `the_variable_names_are_the_techniques_labels` in [`crate::ssao`]'s
    /// tests is what holds this copy to the variable's own set.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Gtao => "gtao",
            Self::Hemisphere => "hemisphere",
        }
    }

    /// The technique `name` names.
    ///
    /// **[`Technique::Gtao`] for a name outside the set**, which the console
    /// cannot deliver — an enum variable refuses a value it does not declare —
    /// so this is what a caller reaching past the console would get, and it is
    /// what ships rather than an arbitrary arm.
    pub(super) fn of(name: &str) -> Self {
        TECHNIQUES
            .into_iter()
            .find(|technique| technique.label() == name)
            .unwrap_or(Self::Gtao)
    }
}

/// The order [`r_ssao_technique`] declares its names in.
///
/// `crate::debug_view`'s `VIEWS` has the same shape for the same reason: the
/// macro takes literals, so this is the list [`Technique::of`] searches and
/// `the_variable_names_are_the_techniques_labels` in [`crate::ssao`]'s tests is what
/// holds the two spellings together.
pub(super) const TECHNIQUES: [Technique; 2] = [Technique::Gtao, Technique::Hemisphere];

/// [`r_ssao_technique`] as the pipeline picker wants it.
pub fn technique() -> Technique {
    Technique::of(r_ssao_technique.get_enum())
}

/// The technique the chain ships, for the other side of the seam.
///
/// [`shipped`]'s rule on its own scalars, applied to the one switch that is not
/// one of them: read off the variable's declared default rather than written
/// down, so the far side follows a default that moves and the comparison is
/// never a configuration against itself.
///
/// **Beside [`shipped`] rather than inside it**, because the two are read at
/// different points: those four scalars are written into a uniform block by
/// [`Ssao::begin_frame`] and this selects a pipeline in [`Ssao::add_passes`].
/// Returning it from that tuple would be a value one caller always discards.
pub(super) fn shipped_technique() -> Technique {
    match r_ssao_technique.default() {
        crcbl_console::Value::Enum(name) => Technique::of(name),
        // Unreachable by construction: `convar!` builds an enum cell and its
        // default together. This is what a `match` needs.
        _ => Technique::Gtao,
    }
}

/// [`r_ssao_split`] as [`crate::split::halves`] wants it, or `None` for a frame
/// comparing nothing.
///
/// **Zero is off and is the default**, so a frame nobody has touched the console
/// on records the chain once — a comparison is something a person asks for, and
/// every golden in this workspace was blessed without one. `halves` refuses a
/// seam at either edge anyway, so this is the readable spelling of a rule that
/// holds whatever reaches it.
pub fn split_at() -> Option<f32> {
    let at = r_ssao_split.get_f32();
    (at > 0.0 && at < 1.0).then_some(at)
}

/// The four scalars the chain ships with, for the other side of the seam.
///
/// **Read off the variables' own declared defaults rather than restated.** A
/// second copy of "what ships" is a copy that goes stale the day a default
/// moves — which is exactly what happened to `r_ssao_slices` and
/// `r_ssao_blur_passes` on 2026-09-03 — and the comparison would then be
/// against a configuration nothing has shipped since.
///
/// A wrong-typed default is unreachable by construction: `convar!` builds the
/// cell and the default together, so each of these matches the getter beside
/// it. The fallbacks are what a `match` needs and nothing reaches them.
pub(super) fn shipped() -> (f32, u8, f32, bool) {
    use crcbl_console::Value;
    let float = |value: &Value| match value {
        Value::Float(at) => *at,
        _ => 0.0,
    };
    let slices = match r_ssao_slices.default() {
        Value::Int(count) => u8::try_from(*count).unwrap_or(ssao::SLICE_COUNT_DEFAULT),
        _ => ssao::SLICE_COUNT_DEFAULT,
    };
    let bent = matches!(r_ssao_bent_normals.default(), Value::Bool(true));
    (
        float(r_ssao_radius.default()).clamp(ssao::RADIUS_MIN, ssao::RADIUS_MAX),
        slices,
        float(r_ssao_intensity.default()).clamp(ssao::INTENSITY_MIN, ssao::INTENSITY_MAX),
        bent,
    )
}

/// The lock [`r_ssao_technique`] is moved under.
///
/// **In this module rather than beside the test that takes it**, because two
/// files move this one variable: [`tests::the_seams_other_side_is_the_technique_that_ships`]
/// and `crate::forward`'s `ssao_technique_switch`. A `cargo test` run shares one
/// process between them, so a variable one left moved is a frame the other did
/// not ask for — `ssao_blur_switch` is where that paragraph is written out in
/// full, off an experiment rather than a guess.
///
/// **Last in the lock order**, after `crate::forward`'s three. It is the only
/// one of them reached from two modules, and a test here takes this one alone,
/// so there is no cycle to have.
///
/// [`tests::the_seams_other_side_is_the_technique_that_ships`]: fn@super::tests::the_seams_other_side_is_the_technique_that_ships
#[cfg(test)]
pub static TECHNIQUE_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// [`r_ssao_blur_passes`] as a pass count, clamped into what
/// [`Ssao::add_passes`] can record.
pub fn blur_passes() -> u32 {
    let asked = r_ssao_blur_passes
        .get_i64()
        .clamp(1, i64::from(Ssao::MAX_BLUR_PASSES));
    u32::try_from(asked).unwrap_or(1)
}
