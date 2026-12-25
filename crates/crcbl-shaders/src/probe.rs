//! The irradiance probe row and the grid header `mesh.slang` reads, in the
//! layouts that shader declares.
//!
//! Same argument as [`crate::mesh`]: `struct GpuProbe` and the probe members of
//! `struct FrameUniforms` fix a byte layout, every producer of those bytes has
//! to agree with it exactly, and keeping the layout in the crate that owns the
//! source means there is one place to change rather than one per consumer.
//!
//! # What a row holds, and why evaluating it is three dot products
//!
//! Topic 50's irradiance-probe design (`docs/rendering.md`): a grid of
//! **L1 spherical-harmonic** probes, trilinearly interpolated, added to the flat
//! ambient term. Four coefficients per channel, packed so that the irradiance a
//! normal receives is `dot(sh, float4(N, 1))` — no `pow` and no trigonometry,
//! which is the rule `ggx_lobe` is already held to and the one that file's
//! determinism argument rests on.
//!
//! # The coefficients are irradiance, not radiance
//!
//! Ramamoorthi & Hanrahan 2001, *An Efficient Representation for Irradiance
//! Environment Maps*, is where the arithmetic comes from. Irradiance is the
//! incident radiance convolved with a clamped cosine,
//!
//! ```text
//! E(n) = ∫ L(ω) max(n·ω, 0) dω
//! ```
//!
//! and that convolution is a *per-band scale* in the spherical-harmonic basis:
//! `E_lm = Â_l L_lm`, with `Â_l = 2π ∫₀¹ P_l(t) t dt`. This module's
//! `TRANSFER_L0` and `TRANSFER_L1` are the first two, and the whole reason to
//! fold them into the stored value is that the shader then evaluates a dot
//! product rather than a convolution.
//!
//! So [`GpuProbe::accumulate`](crate::probe::GpuProbe::accumulate) is where an
//! author turns an environment into a
//! probe, and it is the only correct way to fill one: the band scales, the
//! basis normalisations and their product are exactly the transcription a
//! caller would get subtly wrong, and nothing else in this tree knows what the
//! right answer was. [`irradiance_at`](crate::probe::irradiance_at) is the Rust
//! mirror of what `mesh.slang` evaluates.
//!
//! # The grid is a clipmap, and this module owns where its levels stand
//!
//! The irradiance probes' layered density:
//! [`ProbeVolume`](crate::probe::ProbeVolume) is a small number of concentric
//! levels of one grid, each twice the last. Two rules follow from that and both
//! are written here once:
//!
//! * **Where a level stands and how far apart its probes are** —
//!   [`ProbeVolume::level_origin`](crate::probe::ProbeVolume::level_origin) and
//!   [`ProbeVolume::level_inv_spacing`](crate::probe::ProbeVolume::level_inv_spacing).
//!   The shaders do not derive these: the rows go into the frame block and a
//!   fragment reads them, which is what `crcbl_render::probe_capture` already
//!   does with the octahedral direction table.
//! * **Which level a fragment reads and how much of it** —
//!   [`ProbeVolume::level_reach`](crate::probe::ProbeVolume::level_reach) and
//!   [`ProbeVolume::level_of`](crate::probe::ProbeVolume::level_of). This one a
//!   fragment must evaluate for itself, so `mesh.slang` and `ssr.slang` carry
//!   `probe_level_reach` and `probe_level_of` — the same body in both, held
//!   character for character by
//!   `the_shaders_pick_a_level_the_way_this_module_does`, and held to these on
//!   the device by `crcbl/tests/render_e2e.rs`'s
//!   `a_fragment_crossing_a_clipmap_level_fades_into_it`.
//!
//! # A zero volume adds exactly zero
//!
//! [`ProbeVolume::default`](crate::probe::ProbeVolume::default) is the grid a
//! scene with no probes uploads: no
//! probes on any axis, so every fetch resolves to row 0, and a row of zeroes
//! dots to zero whatever the normal. `x + 0 == x` exactly on every target, so a
//! frame drawn with no probes is bit-identical to one drawn before this module
//! existed — which is what lets the data path land with no golden re-blessed.

mod volume;

pub use volume::{
    LEVEL_BAND, PROBE_LEVELS, PROBE_VOLUME_BYTES, ProbeSteps, ProbeVolume, irradiance_at,
    level_irradiance_at,
};

/// Bytes per [`GpuProbe`], and the stride of the probe-table storage buffer.
///
/// Three `float4`s, no padding: one per colour channel. `std430` rounds a
/// struct's size up to its alignment, which is the `float4`'s 16, and this is
/// already a multiple of it — so unlike
/// [`MATERIAL_STRIDE`](crate::mesh::MATERIAL_STRIDE) there is no tail the row
/// does not use.
pub const PROBE_STRIDE: usize = 48;

const _: () = assert!(
    PROBE_STRIDE == 3 * 4 * size_of::<f32>(),
    "a probe row is one float4 per colour channel and nothing else"
);

const _: () = assert!(
    PROBE_STRIDE.is_multiple_of(16),
    "a std430 struct containing a float4 is 16-byte aligned, so its stride must \
     be a multiple of 16 or every row after the first lands short"
);

/// The irradiance transfer coefficient of the constant band — Ramamoorthi &
/// Hanrahan 2001's `Â₀`, which is `π`.
///
/// `Â_l = 2π ∫₀¹ P_l(t) t dt`, the clamped cosine's zonal-harmonic expansion,
/// and `P₀(t) = 1` gives `2π · ½`. The checkable consequence is that a constant
/// environment of radiance `L` reaches a surface as an irradiance of `πL` from
/// every direction — this module's
/// `a_constant_environment_integrates_to_pi_times_its_radiance` is that
/// statement as a test.
///
/// [`GpuProbe::radiance`] divides the stored constant coefficient by this value
/// before evaluating a specular probe lookup.
pub const TRANSFER_L0: f32 = std::f32::consts::PI;

/// The same for the linear band — `Â₁`, which is `2π/3`.
///
/// `P₁(t) = t` gives `2π ∫₀¹ t² dt`. Its checkable consequence is that a
/// radiance field `L(ω) = b + c(ω·u)` — which L1 represents *exactly*, so no
/// truncation error stands between the two — reaches a surface as
/// `E(n) = πb + (2π/3)c(u·n)`.
///
/// [`GpuProbe::radiance`] divides the stored linear coefficients by this value
/// before evaluating a specular probe lookup.
pub const TRANSFER_L1: f32 = 2.0 * std::f32::consts::PI / 3.0;

/// What one sample of the environment adds to a probe's constant band.
///
/// `Â₀ · Y₀₀²`, and `Y₀₀ = ½√(1/π)` is constant over the sphere: projecting
/// onto the band and evaluating the band both carry a factor of `Y₀₀`, so what
/// survives into a stored *irradiance* coefficient is their product.
///
/// **Public because a shader has to declare it.**
/// The irradiance probes' updater does the projection on the
/// device, so `shaders/probe_gather.slang` carries a copy of this number and
/// [`crate::probe_gather`]'s
/// `the_gather_projects_a_sample_the_way_this_module_does` is what holds the two
/// together. Nothing else in the tree knows what the right answer was.
pub const PROJECT_L0: f32 = TRANSFER_L0 / (4.0 * std::f32::consts::PI);

/// The same for the linear band: `Â₁ · (Y₁₁/x)²`, with
/// `Y₁₁ = ½√(3/π) · x` and its two siblings carrying the same normalisation on
/// `y` and `z`.
///
/// Public on [`PROJECT_L0`]'s terms exactly, and pinned to the shader by the
/// same test.
pub const PROJECT_L1: f32 = 3.0 * TRANSFER_L1 / (4.0 * std::f32::consts::PI);

/// One probe's irradiance, matching `struct GpuProbe` in `shaders/mesh.slang`.
///
/// Each channel is `(L1x, L1y, L1z, L0)` — the linear band first and the
/// constant band in `w` — so that evaluating the channel is
/// `dot(sh, float4(N, 1))` with no shuffle on either side.
///
/// `PartialEq` but not `Eq`, for [`GpuMaterial`](crate::mesh::GpuMaterial)'s
/// reason: every field is a float.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuProbe {
    /// The red channel's four coefficients.
    pub sh_r: [f32; 4],
    /// The green channel's.
    pub sh_g: [f32; 4],
    /// The blue channel's.
    pub sh_b: [f32; 4],
}

impl GpuProbe {
    /// The probe that adds nothing: every coefficient zero.
    ///
    /// Named rather than left to [`Default`] at the call sites that mean *this*
    /// specific thing — a row nobody has written, and the value the whole
    /// additive-zero property rests on.
    pub const ZERO: Self = Self {
        sh_r: [0.0; 4],
        sh_g: [0.0; 4],
        sh_b: [0.0; 4],
    };

    /// Adds one sample of the surrounding environment to this probe.
    ///
    /// `direction` is a **unit** vector pointing from the probe *towards* where
    /// the light comes from, `radiance` is the linear RGB radiance arriving
    /// along it, and `solid_angle` is how much of the sphere the sample stands
    /// for. Summing over a partition of the sphere is the projection: the whole
    /// environment integrated against the basis, with the clamped-cosine
    /// transfer already folded in.
    ///
    /// This is the only correct way to fill a row. The two weights are this
    /// module's `PROJECT_L0` and `PROJECT_L1`, and their derivation from the two
    /// transfer coefficients is the arithmetic a caller doing it by hand would
    /// get plausibly wrong — see the [module docs](self).
    pub fn accumulate(&mut self, direction: [f32; 3], radiance: [f32; 3], solid_angle: f32) {
        let constant = solid_angle * PROJECT_L0;
        let linear = solid_angle * PROJECT_L1;
        for (band, value) in [
            (&mut self.sh_r, radiance[0]),
            (&mut self.sh_g, radiance[1]),
            (&mut self.sh_b, radiance[2]),
        ] {
            for axis in 0..3 {
                band[axis] += linear * value * direction[axis];
            }
            band[3] += constant * value;
        }
    }

    /// The irradiance this probe gives a surface facing `normal`, in linear
    /// RGB.
    ///
    /// The three dot products the packing exists for, clamped at zero. **The
    /// clamp is not defensive**: L1 is a truncation, and a truncated series
    /// rings — an environment concentrated in one direction evaluates negative
    /// on the far side, which is a surface that would subtract light. The
    /// literature's alternative is [an ambient
    /// cube](https://web.archive.org/web/20200417075719/https://steamcdn-a.akamaihd.net/apps/valve/2004/GDC2004_Half-Life2_Shading.pdf),
    /// which never rings and costs six coefficients per channel to L1's four;
    /// `docs/rendering.md` (_Declined for the probe volume_) records it
    /// as the drop-in if one `max` ever stops being enough.
    #[must_use]
    pub fn irradiance(&self, normal: [f32; 3]) -> [f32; 3] {
        let channel = |sh: &[f32; 4]| {
            (sh[0] * normal[0] + sh[1] * normal[1] + sh[2] * normal[2] + sh[3]).max(0.0)
        };
        [
            channel(&self.sh_r),
            channel(&self.sh_g),
            channel(&self.sh_b),
        ]
    }

    /// The approximate L1 radiance this irradiance probe represents in
    /// `direction`, in linear RGB.
    ///
    /// [`Self::accumulate`] stores irradiance coefficients after the clamped
    /// cosine transfer. Specular reflection needs incident radiance instead, so
    /// undo that transfer per band before evaluating the same L1 basis: `xyz` is
    /// divided by [`TRANSFER_L1`] and `w` by [`TRANSFER_L0`]. Like
    /// [`Self::irradiance`], this clamps L1 ringing rather than allowing a
    /// reflection to subtract light.
    #[must_use]
    pub fn radiance(&self, direction: [f32; 3]) -> [f32; 3] {
        let channel = |sh: &[f32; 4]| {
            (sh[0] / TRANSFER_L1 * direction[0]
                + sh[1] / TRANSFER_L1 * direction[1]
                + sh[2] / TRANSFER_L1 * direction[2]
                + sh[3] / TRANSFER_L0)
                .max(0.0)
        };
        [
            channel(&self.sh_r),
            channel(&self.sh_g),
            channel(&self.sh_b),
        ]
    }

    /// The bytes one probe-table element holds, in `std430` order.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; PROBE_STRIDE] {
        let mut bytes = [0u8; PROBE_STRIDE];
        let mut at = 0usize;
        for value in self.sh_r.iter().chain(&self.sh_g).chain(&self.sh_b) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            at += 4;
        }
        debug_assert_eq!(at, PROBE_STRIDE);
        bytes
    }

    /// The inverse of [`GpuProbe::to_bytes`].
    ///
    /// So a test can decode what the table actually holds rather than trusting
    /// a host-side copy of it, which is why
    /// [`GpuMaterial::from_bytes`](crate::mesh::GpuMaterial::from_bytes) exists
    /// too.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; PROBE_STRIDE]) -> Self {
        let float_at = |offset: usize| {
            f32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .unwrap_or_else(|_| unreachable!("four bytes of a fixed-size array")),
            )
        };
        let band = |base: usize| {
            [
                float_at(base),
                float_at(base + 4),
                float_at(base + 8),
                float_at(base + 12),
            ]
        };
        Self {
            sh_r: band(0),
            sh_g: band(16),
            sh_b: band(32),
        }
    }

    /// This probe blended towards `other` by `t`, coefficient by coefficient.
    ///
    /// Spelled as HLSL's `lerp` is defined — `a + t(b - a)` — so that the Rust
    /// mirror and the shader agree at the one place the design's determinism
    /// argument needs them to: `t == 0.0` returns `self` **exactly**, which is
    /// what makes the far corner of a grid cell weigh nothing at the boundary
    /// where the cell index changes.
    fn lerp(self, other: Self, t: f32) -> Self {
        let band = |a: [f32; 4], b: [f32; 4]| {
            let mut out = [0.0f32; 4];
            for (index, slot) in out.iter_mut().enumerate() {
                *slot = a[index] + t * (b[index] - a[index]);
            }
            out
        };
        Self {
            sh_r: band(self.sh_r, other.sh_r),
            sh_g: band(self.sh_g, other.sh_g),
            sh_b: band(self.sh_b, other.sh_b),
        }
    }
}

#[cfg(test)]
mod tests;
