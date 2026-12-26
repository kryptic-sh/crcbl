//! The sky-view LUT, its sun disc and limb fit, and the stepped host march
//! that builds it and the aerial-perspective LUT beside it.

use super::aerial::{
    AERIAL_ROW_ENTRIES, AERIAL_VIEW_HEIGHT, AERIAL_VIEW_SLICES, AERIAL_VIEW_WIDTH, AerialView,
    aerial_axis_value,
};
use super::march::{ViewRay, march, march_checkpoints, meets_the_ground};
use super::{Atmosphere, axis_taps, axis_value, sample_transmittance};
use crate::probe::GpuProbe;

/// Texels across the sky-view LUT — the azimuth away from the sun, through
/// [`sky_view_cosine_of`].
///
/// Hillaire's is 192×108 and is built by the GPU every frame; this one is built
/// by the CPU when the sun moves, so it is smaller. It covers **half** the
/// azimuth range his does, because the field is symmetric about the sun's
/// meridian and this parameterisation exploits that — so the angular resolution
/// near the sun is finer than the texel count alone suggests.
/// `SkyView::build`'s doc carries the measured build cost at this size.
pub const SKY_VIEW_WIDTH: usize = 96;

/// Texels down the sky-view LUT — the direction's `y`, through
/// [`sky_view_up_of`]. See [`SKY_VIEW_WIDTH`].
pub const SKY_VIEW_HEIGHT: usize = 64;

/// Steps [`SkyView::build`] marches along each view ray.
///
/// Hillaire's fast path takes 30 and his reference 64. **Swept rather than
/// copied**: `the_march_has_converged_at_the_shipped_step_count` runs five step
/// counts against a far finer march over four rays chosen to bracket this
/// integrand's difficulty — straight up under an overhead sun, ten degrees up
/// under the same, and the horizon towards and away from a sun ten degrees up —
/// prints the whole row and asserts on this one. The spread is almost entirely
/// the zenith ray, where a hundred kilometres of path sits over an
/// eight-kilometre scale height; this is the first count whose worst channel is
/// inside a per cent, and doubling it doubles a build that already costs tens
/// of milliseconds.
pub const SKY_VIEW_STEPS: usize = 32;

/// The direction's `y` a sky-view LUT row at `v` stands for.
///
/// `sign(s)·s²` with `s = 2v − 1`: the horizon sits at `v = ½` and the map is
/// flat there, so texel rows crowd towards the horizon — which is where a sky
/// changes fastest — and spread out towards the poles. Multiplies and an
/// absolute value.
#[must_use]
pub fn sky_view_up_of(v: f32) -> f32 {
    let signed = 2.0 * v.clamp(0.0, 1.0) - 1.0;
    signed * signed.abs()
}

/// [`sky_view_up_of`]'s inverse: the row a direction's `y` is read from.
#[must_use]
pub fn sky_view_v_of(up: f32) -> f32 {
    let clamped = up.clamp(-1.0, 1.0);
    let root = clamped.abs().sqrt();
    0.5 + 0.5 * if clamped >= 0.0 { root } else { -root }
}

/// The cosine of the azimuth away from the sun that a sky-view LUT column at
/// `u` stands for.
///
/// `1 − 2u²`, so column 0 looks straight at the sun's azimuth and the last
/// column straight away from it. Near the sun `u` is proportional to the angle
/// itself — the aureole gets uniform angular resolution — and the spacing
/// coarsens towards the anti-solar side, where the field is smooth.
#[must_use]
pub fn sky_view_cosine_of(u: f32) -> f32 {
    let clamped = u.clamp(0.0, 1.0);
    1.0 - 2.0 * clamped * clamped
}

/// [`sky_view_cosine_of`]'s inverse: the column an azimuth cosine is read from.
#[must_use]
pub fn sky_view_u_of(cosine: f32) -> f32 {
    ((1.0 - cosine.clamp(-1.0, 1.0)) * 0.5).max(0.0).sqrt()
}

/// The sun's angular **radius**, in degrees.
///
/// The IAU's solar semidiameter at one astronomical unit — 959.63 arcseconds,
/// which is 0.26656° — rounded to four decimal places, so the sun is 0.533°
/// across. The Earth's orbit moves that by about ±1.7% over a year and this
/// constant does not model it: one sun, at its mean distance.
///
/// It is a **degree** measure and nothing here consumes it: the runtime wants
/// [`SUN_ANGULAR_RADIUS_VERSINE`], and this constant is what
/// `the_suns_versine_is_the_angle_it_names` derives that from. A degree cannot
/// become a versine without a `cos`, so the conversion is a test rather than an
/// expression.
pub const SUN_ANGULAR_RADIUS_DEGREES: f32 = 0.2665;

/// `1 − cos` of [`SUN_ANGULAR_RADIUS_DEGREES`] — the disc's **versine**.
///
/// **The versine and not the cosine**, and the reason is the only interesting
/// thing about this constant. The cosine is 0.999_989: an `f32` holds it to
/// about a ten-millionth, which is a tenth of the difference from one that
/// every use here actually wants. Subtracting it from one therefore throws away
/// most of the digits before the arithmetic starts — the difference reads
/// 1.0788e-5 where the true value is 1.0817e-5, a quarter of a per cent, and a
/// disc built from it is a shade narrow and a shade bright. Stored this way the
/// subtraction never happens.
///
/// The same argument is why [`SkyView::disc_radiance`] forms a direction's own
/// versine as `½|d − s|²` rather than as `1 − d·s`.
pub const SUN_ANGULAR_RADIUS_VERSINE: f32 = 1.081_728_7e-5;

/// The solid angle the sun's disc subtends, in steradians.
///
/// `2π(1 − cos θ)`, the exact area of a spherical cap, from
/// [`SUN_ANGULAR_RADIUS_VERSINE`]. It is what turns the sun's illuminance into
/// the disc's radiance — see [`SkyView::disc_radiance`].
pub const SUN_SOLID_ANGLE: f32 = 2.0 * core::f32::consts::PI * SUN_ANGULAR_RADIUS_VERSINE;

/// Hillaire 2020's limb-darkening exponents, one per channel.
///
/// The paper's `SunLimbDarkening`: a centre-to-limb factor of
/// `1 − u(1 − μ^a)` with `u = [1, 1, 1]` and these three `a`, where `μ` is the
/// cosine of the angle between the ray and the solar surface's own normal —
/// `μ = √(1 − (θ/θ_sun)²)` across the disc. With `u` one in every channel the
/// factor collapses to `μ^a`, which is why no `u` is spelled here: a constant
/// that is one everywhere is arithmetic nobody can get wrong.
///
/// The exponent is smallest on red, so red keeps the most of its centre's
/// brightness towards the edge and blue the least — the limb of the sun is
/// redder than its middle.
pub const SUN_LIMB_EXPONENTS: [f32; 3] = [0.397, 0.503, 0.652];

/// The mean of `μ^a` over the disc, one per channel.
///
/// Closed form, and exactly so: the disc's element of solid angle is `2π dc`
/// in the ray's cosine `c` against the sun's centre, and this module's own
/// radial coordinate is `r² = (1 − c)/(1 − cos θ_sun)` — linear in `c`. So
/// `dω = Ω·2r dr` with no small-angle approximation in it, and
///
/// ```text
/// ⟨μ^a⟩ = ∫₀¹ 2r (1 − r²)^{a/2} dr = ∫₀¹ 2 μ^{a+1} dμ = 2/(a + 2)
/// ```
///
/// **[`SkyView::disc_radiance`] divides by it**, which is a departure from the
/// paper worth naming: Hillaire multiplies the limb factor into the sun's
/// radiance as authored, so his disc emits a fifth less than the light it
/// stands for. Limb darkening redistributes energy across the disc rather than
/// removing it, and this engine's disc has a `DirectionalLight` beside it that
/// the forward pass shades with — so the shape is the paper's and the total is
/// the light's. `the_disc_integrates_back_to_the_suns_illuminance` is that
/// claim.
pub const SUN_LIMB_MEAN: [f32; 3] = [
    2.0 / (SUN_LIMB_EXPONENTS[0] + 2.0),
    2.0 / (SUN_LIMB_EXPONENTS[1] + 2.0),
    2.0 / (SUN_LIMB_EXPONENTS[2] + 2.0),
];

/// The limb-darkening fit's coefficients: ascending powers of
/// `t = μ^{1/8}`, three channels per row.
///
/// **`μ^a` is a `pow`, and the shading rule (`docs/rendering.md`) lets no
/// transcendental reach a colour**, so the paper's curve is spent at authoring
/// time instead — the way [`crate::dfg`]'s split-sum table and [`crate::ltc`]'s
/// fit are.
///
/// A polynomial in `μ` itself is hopeless here: `μ^{0.397}` has an infinite
/// derivative at the limb, and the best degree-7 polynomial in `μ` still misses
/// it by 3.8e-2. Under `t = μ^{1/8}` — four square roots, each of them
/// IEEE-exact — the target becomes `t^{8a}` with an exponent above three, which
/// a low-degree polynomial fits comfortably. The coefficients are a
/// Lawson-weighted least-squares (near-minimax) fit over a uniform grid in `t`,
/// and `the_limb_fit_tracks_the_papers_curve` is what states and holds the
/// error it reaches.
pub const SUN_LIMB_FIT: [[f32; 3]; SUN_LIMB_FIT_DEGREE + 1] = [
    [-5.773_441e-6, 3.995_287_4e-7, -3.333_029_8e-6],
    [8.344_246e-4, -4.951_302e-5, 3.637_003_8e-4],
    [-2.268_672_2e-2, 1.052_534_4e-3, -6.567_18e-3],
    [7.779_043e-1, -1.045_561_6e-2, 4.684_425_5e-2],
    [3.740_259_7e-1, 9.894_969_5e-1, -1.862_783_7e-1],
    [-1.716_111_3e-1, 2.444_076e-2, 1.040_207_4],
    [4.154_471e-2, -4.485_891e-3, 1.054_369_1e-1],
];

/// The degree of [`SUN_LIMB_FIT`]'s polynomial.
///
/// Six, which is where the fit stops paying: the sweep that produced it read
/// 5.1e-5 at degree five and 4.6e-7 at degree seven, and this degree sits an
/// order of magnitude under `Rgba16Float`'s own precision at the top of the
/// range. `the_limb_fit_tracks_the_papers_curve` prints what it reaches.
pub const SUN_LIMB_FIT_DEGREE: usize = 6;

/// Square roots taken to reach [`SUN_LIMB_FIT`]'s variable from `μ²`.
///
/// `t = μ^{1/8} = (μ²)^{1/16}`, so four of them.
const SUN_LIMB_FIT_ROOTS: usize = 4;

/// The largest finite value an `Rgba16Float` scene target can hold.
///
/// The IEEE-754 binary16 maximum, which is a property of the format rather than
/// a choice: the sun's disc is four orders of magnitude brighter than the sky
/// around it, and a radiance past this reaches the attachment as an infinity
/// that the bloom chain and the exposure pass then spread across the frame.
/// `shaders/sky.slang` clamps to it and [`SkyView::drawn_radiance`] mirrors
/// that.
pub const MAX_RADIANCE: f32 = 65504.0;

/// Hillaire 2020's centre-to-limb factor at `mu_squared = μ²`, one per channel.
///
/// [`SUN_LIMB_FIT`] evaluated by Horner in `t = (μ²)^{1/16}` and floored at
/// zero — the fit crosses a few millionths under zero at the very limb, and a
/// negative radiance is not a thing this can be allowed to hand a colour.
/// `shaders/sky.slang`'s `sun_limb` is the same arithmetic in the same order,
/// held to this one by `the_shader_spells_the_limb_fit_the_host_does`.
#[must_use]
pub fn sun_limb(mu_squared: f32) -> [f32; 3] {
    let mut root = mu_squared.clamp(0.0, 1.0);
    for _ in 0..SUN_LIMB_FIT_ROOTS {
        root = root.sqrt();
    }
    let mut out = [0.0f32; 3];
    for (channel, slot) in out.iter_mut().enumerate() {
        let mut value = SUN_LIMB_FIT[SUN_LIMB_FIT_DEGREE][channel];
        for power in (0..SUN_LIMB_FIT_DEGREE).rev() {
            value = value * root + SUN_LIMB_FIT[power][channel];
        }
        *slot = value.max(0.0);
    }
    out
}

/// The sky-view LUT: the scattered radiance of the whole sky for one sun, in
/// linear RGB.
///
/// Built by [`Self::build`] on the host, uploaded by `crcbl_render::sky_pass`
/// as the `float4` storage buffer [`Self::rows`] lays out, projected to an L1
/// probe by [`Self::irradiance`], and read by `shaders/sky.slang` with one
/// bilinear tap.
#[derive(Clone, Debug, PartialEq)]
pub struct SkyView {
    /// `[row * SKY_VIEW_WIDTH + column]`, row-major with the direction's `y`
    /// slow — the order [`Self::rows`] uploads and [`Self::entry`] indexes.
    pub(super) radiance: Vec<[f32; 3]>,
    /// The sun this was built for, kept so [`Self::radiance`] can turn a world
    /// direction into the LUT's sun-relative coordinates without the caller
    /// having to hold the pair together.
    pub(super) sun_direction: [f32; 3],
    /// The radiance at the centre of the sun's disc, in linear RGB —
    /// [`Self::sun_disc`], and what [`Self::disc_radiance`] scales by the limb.
    ///
    /// Resolved when the march starts rather than when the disc is read: it is
    /// the sun's illuminance over [`SUN_SOLID_ANGLE`] and
    /// [`SUN_LIMB_MEAN`], reddened by the transmittance along the sun's own
    /// direction, and none of those depend on which way a ray points.
    pub(super) sun_disc: [f32; 3],
    /// The aerial-perspective LUT marched beside this one — see
    /// [`Self::aerial`].
    pub(super) aerial: AerialView,
}

impl SkyView {
    /// Marches the atmosphere once per texel and stores what each view ray
    /// sees.
    ///
    /// Hillaire's sky-view pass, on the host and on this module's grid. Each
    /// texel is a direction; the march accumulates single scattering weighted
    /// by the two phase functions and the sun's transmittance, plus the
    /// isotropic multiple-scattering term, integrating each step with the
    /// closed form [`crate::fog::one_minus_exp_over`] carries rather than a
    /// midpoint sample.
    ///
    /// **The arithmetic is restricted to what IEEE-754 pins down** — the module
    /// header says why, and `the_runtime_path_calls_no_transcendental` is what
    /// enforces it. Two builds from the same [`Atmosphere`] produce the same
    /// bytes on every machine, which
    /// `the_lut_is_bit_identical_across_two_builds` asserts.
    ///
    /// **The whole LUT in one call**, which is what a caller that has no frame
    /// to fit it into wants. A caller that does — the renderer — steps a
    /// [`SkyViewBuild`] instead and gets the same bytes out of it.
    ///
    /// The [`AerialView`] is marched in the same call — see [`Self::aerial`].
    #[must_use]
    pub fn build(atmosphere: &Atmosphere) -> Self {
        let mut build = SkyViewBuild::start(atmosphere);
        build.step(SKY_VIEW_HEIGHT);
        build.finish()
    }

    /// The aerial-perspective LUT for the same sun, viewpoint and
    /// [`Atmosphere::km_per_unit`].
    ///
    /// **Inside the sky-view LUT rather than beside it**, because the two are
    /// one march: [`SkyViewBuild`] steps both, so a caller holding a finished
    /// sky holds the air in front of the scene for the same sun and can never
    /// hold one of them a sun behind the other.
    #[must_use]
    pub fn aerial(&self) -> &AerialView {
        &self.aerial
    }

    /// The stored radiance at `(column, row)`.
    ///
    /// # Panics
    ///
    /// If either index is outside the LUT.
    #[must_use]
    pub fn entry(&self, column: usize, row: usize) -> [f32; 3] {
        assert!(
            column < SKY_VIEW_WIDTH && row < SKY_VIEW_HEIGHT,
            "({column}, {row}) is outside a {SKY_VIEW_WIDTH}x{SKY_VIEW_HEIGHT} LUT"
        );
        self.radiance[row * SKY_VIEW_WIDTH + column]
    }

    /// The sun this LUT was built for.
    #[must_use]
    pub fn sun_direction(&self) -> [f32; 3] {
        self.sun_direction
    }

    /// The radiance at the **centre** of the sun's disc, in linear RGB.
    ///
    /// What `crcbl_render::sky_pass` uploads and `shaders/sky.slang` scales by
    /// the limb — see [`Self::disc_radiance`], which is the same value along a
    /// direction.
    #[must_use]
    pub fn sun_disc(&self) -> [f32; 3] {
        self.sun_disc
    }

    /// The sun's own disc seen along `direction`, in linear RGB, and zero
    /// everywhere off it.
    ///
    /// **The disc carries the whole of the sun's illuminance.** A radiance
    /// integrated over the solid angle it fills is an illuminance, so the disc's
    /// is [`Atmosphere::sun_illuminance`] over [`SUN_SOLID_ANGLE`] — and then
    /// over [`SUN_LIMB_MEAN`], so that shaping it by Hillaire's limb darkening
    /// moves energy across the disc instead of removing a fifth of it. That is
    /// the invariant `the_disc_integrates_back_to_the_suns_illuminance` holds:
    /// this function integrated over the cap is the illuminance the sun's own
    /// transmittance leaves, and so the disc and the `DirectionalLight` the
    /// forward pass shades with are one sun rather than two.
    ///
    /// `direction` should be unit length, as [`Self::sun_direction`] is. The
    /// angle between them arrives as a **versine** — `½|d − s|²`, which is
    /// `1 − d·s` formed without the cancellation that expression suffers when
    /// the two are a quarter of a degree apart — and the disc's own radial
    /// coordinate is that versine over [`SUN_ANGULAR_RADIUS_VERSINE`]. There is
    /// no `acos` in it and no angle: two cosines are compared as versines.
    ///
    /// `shaders/sky.slang`'s `sun_disc` is the same arithmetic on the device.
    #[must_use]
    pub fn disc_radiance(&self, direction: [f32; 3]) -> [f32; 3] {
        let apart = [
            direction[0] - self.sun_direction[0],
            direction[1] - self.sun_direction[1],
            direction[2] - self.sun_direction[2],
        ];
        let versine = 0.5 * (apart[0] * apart[0] + apart[1] * apart[1] + apart[2] * apart[2]);
        let radius_squared = versine / SUN_ANGULAR_RADIUS_VERSINE;
        if radius_squared >= 1.0 {
            return [0.0; 3];
        }
        let limb = sun_limb(1.0 - radius_squared);
        let mut out = [0.0f32; 3];
        for (channel, slot) in out.iter_mut().enumerate() {
            *slot = self.sun_disc[channel] * limb[channel];
        }
        out
    }

    /// What `shaders/sky.slang` writes along `direction` on an atmosphere
    /// frame: [`Self::radiance`] plus [`Self::disc_radiance`], clamped to
    /// [`MAX_RADIANCE`].
    ///
    /// The host mirror of that pass's whole fragment stage, so a test that
    /// predicts a drawn pixel calls this and a test that is about the scattered
    /// sky alone — a reflection, an irradiance — calls [`Self::radiance`].
    #[must_use]
    pub fn drawn_radiance(&self, direction: [f32; 3]) -> [f32; 3] {
        let scattered = self.radiance(direction);
        let disc = self.disc_radiance(direction);
        let mut out = [0.0f32; 3];
        for (channel, slot) in out.iter_mut().enumerate() {
            *slot = (scattered[channel] + disc[channel]).min(MAX_RADIANCE);
        }
        out
    }

    /// The LUT read bilinearly at an azimuth cosine and a direction's `y`, the
    /// way the shader's linear filter reads it, clamped at every edge.
    #[must_use]
    pub fn sample(&self, up: f32, azimuth_cosine: f32) -> [f32; 3] {
        let (x0, x1, fx) = axis_taps(sky_view_u_of(azimuth_cosine), SKY_VIEW_WIDTH);
        let (y0, y1, fy) = axis_taps(sky_view_v_of(up), SKY_VIEW_HEIGHT);
        let mut out = [0.0f32; 3];
        for (channel, slot) in out.iter_mut().enumerate() {
            let top = self.entry(x0, y0)[channel] * (1.0 - fx) + self.entry(x1, y0)[channel] * fx;
            let bottom =
                self.entry(x0, y1)[channel] * (1.0 - fx) + self.entry(x1, y1)[channel] * fx;
            *slot = top * (1.0 - fy) + bottom * fy;
        }
        out
    }

    /// The radiance a ray leaving the scene along `direction` sees, in linear
    /// RGB.
    ///
    /// `direction` should be unit length. This is [`crate::sky::SkyGradient::radiance`]'s
    /// place in the atmosphere arm, and the arithmetic `sky.slang`'s
    /// `atmosphere_radiance` spells: the direction's `y` picks the row, and the
    /// cosine between the two horizontal projections — the view's and the
    /// sun's — picks the column. A sun straight overhead leaves that cosine
    /// undefined, and the sky is azimuthally symmetric exactly then, so the
    /// column falls back to the one facing the sun's azimuth.
    #[must_use]
    pub fn radiance(&self, direction: [f32; 3]) -> [f32; 3] {
        self.sample(direction[1], azimuth_cosine(direction, self.sun_direction))
    }

    /// This sky projected onto the L1 irradiance basis, ready to be added to
    /// whatever a probe volume contributes.
    ///
    /// [`crate::sky::SkyGradient::irradiance`]'s place in the atmosphere arm,
    /// and it fills the same [`GpuProbe`] record `mesh.slang` already unpacks —
    /// so a scene that swaps a gradient for an atmosphere changes the numbers
    /// in `frame.sky_sh_*` and nothing about how they are read.
    ///
    /// A gradient's projection is closed form because a gradient is a cubic in
    /// one variable. This field is a marched integral, so this is a
    /// **quadrature** — but a quadrature with no transcendental in it:
    ///
    /// * the vertical axis is [`IRRADIANCE_BANDS`] uniform bands of the
    ///   direction's `y`, whose element of solid angle is exactly `dφ dy`;
    /// * the azimuth is [`IRRADIANCE_AZIMUTHS`] nodes of the tangent
    ///   half-angle, `cos φ = ((1−q)² − q²) / ((1−q)² + q²)` and
    ///   `sin φ = 2q(1−q) / ((1−q)² + q²)`, whose `dφ` is
    ///   `2 dq / ((1−q)² + q²)` — a rational parameterisation of the half
    ///   circle, so the nodes and their weights are divisions and nothing more.
    ///
    /// Each node is emitted twice, mirrored across the sun's meridian, which is
    /// where the LUT's own symmetry is spent: the two samples' components
    /// perpendicular to that plane cancel in the linear band exactly rather
    /// than approximately.
    #[must_use]
    pub fn irradiance(&self) -> GpuProbe {
        // The sun's azimuth as a horizontal unit vector, and the horizontal
        // perpendicular to it. A sun straight overhead leaves the first
        // undefined and the sky azimuthally symmetric, so any axis will do.
        let flat = (self.sun_direction[0] * self.sun_direction[0]
            + self.sun_direction[2] * self.sun_direction[2])
            .sqrt();
        let towards = if flat > 0.0 {
            [self.sun_direction[0] / flat, self.sun_direction[2] / flat]
        } else {
            [1.0, 0.0]
        };
        let across = [towards[1], -towards[0]];

        let band_step = 2.0 / IRRADIANCE_BANDS as f32;
        let node_step = 1.0 / IRRADIANCE_AZIMUTHS as f32;
        let mut probe = GpuProbe::ZERO;
        for band in 0..IRRADIANCE_BANDS {
            let up = -1.0 + (band as f32 + 0.5) * band_step;
            let side = (1.0 - up * up).max(0.0).sqrt();
            for node in 0..IRRADIANCE_AZIMUTHS {
                let q = (node as f32 + 0.5) * node_step;
                let one_minus = 1.0 - q;
                let sum = one_minus * one_minus + q * q;
                let cosine = (one_minus * one_minus - q * q) / sum;
                let sine = 2.0 * q * one_minus / sum;
                // `dφ` for this node, from the same rational parameterisation.
                let azimuth_step = 2.0 * node_step / sum;
                let solid_angle = band_step * azimuth_step;
                let radiance = self.sample(up, cosine);
                let along = side * cosine;
                let off = side * sine;
                for sign in [1.0f32, -1.0] {
                    let direction = [
                        along * towards[0] + sign * off * across[0],
                        up,
                        along * towards[1] + sign * off * across[1],
                    ];
                    probe.accumulate(direction, radiance, solid_angle);
                }
            }
        }
        probe
    }

    /// The LUT as the bytes `shaders/sky.slang` reads it out of: one `float4`
    /// per texel, row-major with the direction's `y` slow — [`Self::entry`]'s
    /// order.
    ///
    /// **A storage buffer rather than a sampled image**, which is what lets a
    /// sun that moved reach the device through a mapped write instead of an
    /// image upload and the device idle an image upload takes. It also settles
    /// the filter the way every other table in this crate settles it: the
    /// shader spells the bilinear blend out over four loads, because a
    /// hardware filter's weights are fixed-function arithmetic four rasterisers
    /// compute independently and these goldens are compared across all four.
    ///
    /// `f32` and not the half floats [`crate::ltc::texels`] writes, for the
    /// same reason those are half: the constraint there was an image format,
    /// and a buffer has none. The fourth lane is one and no shader reads it —
    /// it is the `float4` a `StructuredBuffer` wants rather than a value.
    #[must_use]
    pub fn rows(&self) -> Vec<u8> {
        let mut rows = Vec::with_capacity(SKY_VIEW_BUFFER_BYTES);
        for entry in &self.radiance {
            for channel in entry {
                rows.extend_from_slice(&channel.to_le_bytes());
            }
            rows.extend_from_slice(&1.0f32.to_le_bytes());
        }
        rows
    }

    /// The three bands of the [`crate::sky::SkyGradient`] that stands in for
    /// this sky where a consumer takes a gradient and cannot take the LUT.
    ///
    /// **`ssr.slang` is that consumer**, and this is the least that keeps the
    /// reflection pass and the drawn sky agreeing — `docs/rendering.md` records
    /// the decision and what it leaves. The march's own poles are the two polar
    /// bands, and the horizon band is the LUT's azimuthal mean at `y = 0`, so a
    /// mirror pointed at the zenith, the horizon or straight down reflects what
    /// the background shows there and a rougher lobe blends between the three
    /// the way [`crate::sky_prefilter`] already does.
    ///
    /// What it cannot carry is the aureole: a reflection of the sky *beside*
    /// the sun reads the azimuthal mean rather than the bright band, because a
    /// gradient has no azimuth in it at all.
    #[must_use]
    pub fn gradient_fit(&self) -> crate::sky::SkyGradient {
        // The poles are one direction each — `side` is zero there, so every
        // column of the top and bottom rows marched the same ray.
        let zenith = self.sample(1.0, 1.0);
        let ground = self.sample(-1.0, 1.0);
        let mut horizon = [0.0f32; 3];
        for column in 0..SKY_VIEW_WIDTH {
            let entry = self.sample(0.0, sky_view_cosine_of(axis_value(column, SKY_VIEW_WIDTH)));
            for (channel, slot) in horizon.iter_mut().enumerate() {
                *slot += entry[channel];
            }
        }
        for slot in &mut horizon {
            *slot /= SKY_VIEW_WIDTH as f32;
        }
        crate::sky::SkyGradient {
            zenith,
            horizon,
            ground,
        }
    }
}

/// The cosine between the horizontal projections of `direction` and of
/// `sun_direction`: the column a sky-view or aerial-perspective LUT reads a
/// world direction from.
///
/// A sun straight overhead — or a direction straight up or down — leaves it
/// undefined, and the field is azimuthally symmetric exactly then, so it falls
/// back to the column facing the sun's azimuth. Both shaders' spellings are
/// held to this one: `sky.slang`'s `atmosphere_radiance` by
/// `the_shader_reads_the_lut_the_way_the_host_does`, and
/// `volumetric_composite.slang`'s `aerial_along` by
/// `the_composite_reads_the_aerial_lut_the_way_the_host_does`.
pub(super) fn azimuth_cosine(direction: [f32; 3], sun_direction: [f32; 3]) -> f32 {
    let view_flat = (direction[0] * direction[0] + direction[2] * direction[2]).sqrt();
    let sun_flat =
        (sun_direction[0] * sun_direction[0] + sun_direction[2] * sun_direction[2]).sqrt();
    if view_flat > 0.0 && sun_flat > 0.0 {
        (direction[0] * sun_direction[0] + direction[2] * sun_direction[2]) / (view_flat * sun_flat)
    } else {
        1.0
    }
}

/// The direction a LUT texel stands for, in the LUT's own frame — the sun's
/// azimuth along `+x`, up along `+y` — from the row's `up` and `side` and the
/// column's azimuth `cosine`.
///
/// One function for both LUTs, because both are laid out on the same two maps
/// and a point on those maps names one ray whichever LUT's texel stands
/// there.
pub(super) fn texel_direction(up: f32, side: f32, cosine: f32) -> [f32; 3] {
    let across = side * (1.0 - cosine * cosine).max(0.0).sqrt();
    [side * cosine, up, across]
}

/// Rows [`SkyViewBuild::step`] marches per call.
///
/// **The renderer's frame budget is what picks it**, so it is a fraction of
/// [`SKY_VIEW_HEIGHT`] rather than a round number: one step costs that share of
/// [`SkyView::build`]'s whole march, and `crcbl_render::forward` takes one step
/// per frame while the sun is moving. It divides [`SKY_VIEW_HEIGHT`] — so a
/// build is a whole number of steps and no step is a short one — which the
/// assertion below holds it to, and
/// `the_amortised_step_is_a_fraction_of_the_whole_build` prints what the two
/// actually cost.
pub const SKY_VIEW_BUILD_ROWS: usize = 4;

/// [`SKY_VIEW_BUILD_ROWS`] is a proper divisor of [`SKY_VIEW_HEIGHT`].
///
/// Its doc says a build is a whole number of steps and that one step is a
/// fraction of the whole march. A stripe that divided nothing would make the
/// first claim false; one as tall as the LUT amortises nothing and would make
/// the second false. Neither is a runtime condition, so neither is a test.
const _: () = assert!(
    SKY_VIEW_BUILD_ROWS > 0
        && SKY_VIEW_BUILD_ROWS < SKY_VIEW_HEIGHT
        && SKY_VIEW_HEIGHT.is_multiple_of(SKY_VIEW_BUILD_ROWS),
    "SKY_VIEW_BUILD_ROWS must be a proper divisor of SKY_VIEW_HEIGHT"
);

/// Every [`SkyViewBuild::step`] of [`SKY_VIEW_BUILD_ROWS`] marches the same
/// whole number of [`AerialView`] rows.
///
/// The aerial LUT is marched in proportion to the sky's — a step that reaches
/// sky row `r` reaches aerial row `r · AERIAL_VIEW_HEIGHT / SKY_VIEW_HEIGHT` —
/// so the two finish on the same step whatever the stripe. This is what makes
/// that proportion a whole number at the renderer's stripe, so no frame of a
/// moving sun pays an aerial row more than the frame beside it.
const _: () = assert!(
    (SKY_VIEW_BUILD_ROWS * AERIAL_VIEW_HEIGHT).is_multiple_of(SKY_VIEW_HEIGHT)
        && AERIAL_VIEW_HEIGHT <= SKY_VIEW_HEIGHT,
    "a SKY_VIEW_BUILD_ROWS stripe must march a whole number of AerialView rows"
);

/// A sky-view LUT part way through its march, with its [`AerialView`] marched
/// alongside.
///
/// [`SkyView::build`] is this stepped straight to the end. A caller with a
/// frame to fit the march into steps it [`SKY_VIEW_BUILD_ROWS`] rows at a time
/// instead and keeps showing the LUT it last finished, which is what
/// `crcbl_render::forward` does with a sun that moves.
///
/// **Rows are independent**: the loop body reads the sun, the viewpoint and the
/// committed tables, and nothing another row wrote. That is what makes a march
/// stopped between two rows and resumed produce the same bytes as one that ran
/// straight through — `a_striped_build_is_the_one_shot_build` asserts it at
/// three stripe widths, one of them not a divisor.
///
/// **The aerial rows ride the same steps**, in proportion — see the assertion
/// above this type — so the two LUTs complete on the same call and a moving
/// sun lags no further behind than it did before the aerial LUT existed. What
/// a step costs does grow, by the aerial rows' share;
/// `the_amortised_step_is_a_fraction_of_the_whole_build` prints both.
#[derive(Clone, Debug)]
pub struct SkyViewBuild {
    /// The sun and viewpoint this march was started from.
    ///
    /// Kept so a caller stepping one across frames can tell a build of the sun
    /// it wants now from a build of a sun that has since moved.
    atmosphere: Atmosphere,
    /// The sun's horizontal component in the LUT's own frame, from
    /// [`Self::start`].
    ///
    /// **Derived once for the whole march** rather than per step. It is the
    /// same for every row, so deriving it again where a stripe resumes would be
    /// a second copy of [`Self::start`]'s arithmetic that nothing holds to
    /// agreeing with the first — which is exactly the shape of bug a march that
    /// stops and resumes is exposed to.
    pub(super) sun_side: f32,
    /// The sun's vertical component, on [`Self::sun_side`]'s terms.
    pub(super) sun_up: f32,
    /// The viewpoint's radius from the planet's centre, on [`Self::sun_side`]'s
    /// terms.
    pub(super) view_radius: f32,
    /// The radiance at the centre of the sun's disc, on [`Self::sun_side`]'s
    /// terms — resolved once at [`Self::start`] and carried through to
    /// [`SkyView::sun_disc`].
    sun_disc: [f32; 3],
    /// The rows marched so far, in [`SkyView::radiance`]'s order.
    ///
    /// Its length is [`Self::rows_done`] times [`SKY_VIEW_WIDTH`], which is why
    /// there is no second counter to disagree with it.
    radiance: Vec<[f32; 3]>,
    /// How far [`AerialView`]'s last checkpoint is, in kilometres —
    /// [`Atmosphere::aerial_max_km`], on [`Self::sun_side`]'s terms.
    aerial_max_km: f32,
    /// The aerial rows marched so far, in [`AerialView::entry`]'s order, on
    /// [`Self::radiance`]'s terms: its length is [`Self::aerial_rows_done`]
    /// times a row's checkpoints.
    aerial: Vec<[f32; 4]>,
}

impl SkyViewBuild {
    /// Starts a march of `atmosphere`'s sky with no row marched yet.
    #[must_use]
    pub fn start(atmosphere: &Atmosphere) -> Self {
        let sun_up = atmosphere.sun_direction[1].clamp(-1.0, 1.0);
        // The sun in the LUT's own frame, where the sun's azimuth is the `+x`
        // axis: horizontal component first, then up. The frame is only ever
        // used through the two cosines the march takes, so it needs no basis
        // vectors.
        let sun_side = (1.0 - sun_up * sun_up).max(0.0).sqrt();
        let view_radius = atmosphere.view_radius_km();
        // The air between the viewpoint and the sun, along the sun's own
        // direction. A sun under the horizon has the planet in the way, and
        // reading the table there would draw a disc through the ground; the
        // paper's own listing takes the same branch.
        let transmittance = if meets_the_ground(view_radius, sun_up) {
            [0.0f32; 3]
        } else {
            sample_transmittance(view_radius, sun_up)
        };
        let mut sun_disc = [0.0f32; 3];
        for (channel, slot) in sun_disc.iter_mut().enumerate() {
            *slot = atmosphere.sun_illuminance[channel] * transmittance[channel]
                / (SUN_SOLID_ANGLE * SUN_LIMB_MEAN[channel]);
        }
        Self {
            atmosphere: *atmosphere,
            sun_side,
            sun_up,
            view_radius,
            sun_disc,
            radiance: Vec::with_capacity(SKY_VIEW_WIDTH * SKY_VIEW_HEIGHT),
            aerial_max_km: atmosphere.aerial_max_km(),
            aerial: Vec::with_capacity(AERIAL_ROW_ENTRIES * AERIAL_VIEW_HEIGHT),
        }
    }

    /// The sun and viewpoint this march was started from.
    #[must_use]
    pub const fn atmosphere(&self) -> Atmosphere {
        self.atmosphere
    }

    /// How many rows of the LUT are marched.
    #[must_use]
    pub fn rows_done(&self) -> usize {
        self.radiance.len() / SKY_VIEW_WIDTH
    }

    /// How many rows of the [`AerialView`] are marched.
    #[must_use]
    pub fn aerial_rows_done(&self) -> usize {
        self.aerial.len() / AERIAL_ROW_ENTRIES
    }

    /// Whether every row of both LUTs is marched, so [`Self::finish`] will not
    /// panic.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.rows_done() == SKY_VIEW_HEIGHT && self.aerial_rows_done() == AERIAL_VIEW_HEIGHT
    }

    /// Marches the next `rows` rows — or what is left of the LUT, if that is
    /// fewer — and the [`AerialView`] rows that keep pace with them, and
    /// returns [`Self::is_complete`].
    ///
    /// A `rows` past the end is clamped rather than refused, so a caller may
    /// step a build it does not know the progress of and a last short stripe
    /// needs no arithmetic at the call site.
    pub fn step(&mut self, rows: usize) -> bool {
        let until = self.rows_done().saturating_add(rows).min(SKY_VIEW_HEIGHT);
        self.march_sky_rows(until);
        self.march_aerial_rows(until * AERIAL_VIEW_HEIGHT / SKY_VIEW_HEIGHT);
        self.is_complete()
    }

    /// Marches the sky-view LUT's rows up to, not including, `until`.
    fn march_sky_rows(&mut self, until: usize) {
        for row in self.rows_done()..until {
            let up = sky_view_up_of(axis_value(row, SKY_VIEW_HEIGHT));
            let side = (1.0 - up * up).max(0.0).sqrt();
            for column in 0..SKY_VIEW_WIDTH {
                let cosine = sky_view_cosine_of(axis_value(column, SKY_VIEW_WIDTH));
                let direction = texel_direction(up, side, cosine);
                // The scattering cosine: the view direction against the sun,
                // both in the LUT's frame where the sun has no `z`.
                let sun_cosine = direction[0] * self.sun_side + up * self.sun_up;
                let scattered = march(
                    self.view_radius,
                    direction,
                    self.sun_side,
                    self.sun_up,
                    sun_cosine,
                    SKY_VIEW_STEPS,
                );
                let mut lit = [0.0f32; 3];
                for (channel, slot) in lit.iter_mut().enumerate() {
                    *slot = scattered[channel] * self.atmosphere.sun_illuminance[channel];
                }
                self.radiance.push(lit);
            }
        }
    }

    /// Marches the [`AerialView`]'s rows up to, not including, `until`.
    ///
    /// The sky's texel geometry on the aerial LUT's grid, and one
    /// [`march_checkpoints`] per texel instead of one [`march`]: a checkpoint
    /// every [`AERIAL_VIEW_SLICES`]th of [`Self::aerial_max_km`], each one the
    /// in-scatter and mean transmittance the march has accumulated so far.
    pub(super) fn march_aerial_rows(&mut self, until: usize) {
        for row in self.aerial_rows_done()..until {
            let up = sky_view_up_of(aerial_axis_value(row, AERIAL_VIEW_HEIGHT));
            let side = (1.0 - up * up).max(0.0).sqrt();
            for column in 0..AERIAL_VIEW_WIDTH {
                let cosine = sky_view_cosine_of(aerial_axis_value(column, AERIAL_VIEW_WIDTH));
                let direction = texel_direction(up, side, cosine);
                let sun_cosine = direction[0] * self.sun_side + up * self.sun_up;
                let illuminance = self.atmosphere.sun_illuminance;
                let aerial = &mut self.aerial;
                march_checkpoints(
                    ViewRay::new(
                        self.view_radius,
                        direction,
                        self.sun_side,
                        self.sun_up,
                        sun_cosine,
                    ),
                    self.aerial_max_km,
                    AERIAL_VIEW_SLICES,
                    |radiance, transmittance| {
                        aerial.push([
                            radiance[0] * illuminance[0],
                            radiance[1] * illuminance[1],
                            radiance[2] * illuminance[2],
                            (transmittance[0] + transmittance[1] + transmittance[2]) / 3.0,
                        ]);
                    },
                );
            }
        }
    }

    /// The finished LUT, with its [`AerialView`].
    ///
    /// # Panics
    ///
    /// If any row of either LUT is still unmarched. A LUT short of rows is not
    /// a stale sky but a broken one — [`SkyView::rows`] would encode fewer
    /// bytes than [`SKY_VIEW_BUFFER_BYTES`] and the buffer's tail would keep
    /// whatever was there — so this is loud rather than padded: a caller steps
    /// until [`Self::step`] says the march is done.
    #[must_use]
    pub fn finish(self) -> SkyView {
        assert!(
            self.is_complete(),
            "{} of {SKY_VIEW_HEIGHT} sky rows and {} of {AERIAL_VIEW_HEIGHT} aerial rows are \
             marched, so this LUT is not a sky yet",
            self.rows_done(),
            self.aerial_rows_done()
        );
        SkyView {
            radiance: self.radiance,
            sun_direction: self.atmosphere.sun_direction,
            sun_disc: self.sun_disc,
            aerial: AerialView {
                entries: self.aerial,
                sun_direction: self.atmosphere.sun_direction,
            },
        }
    }
}

/// Bands of the direction's `y` [`SkyView::irradiance`] integrates over.
///
/// Twice the LUT's own row count, so no band straddles more than half a texel.
/// `a_uniform_lut_projects_to_pi_times_its_radiance` bounds what this pair
/// costs on a field with no feature in it, and
/// `the_l1_projection_matches_a_brute_force_integral` bounds it on the real
/// one; the whole projection is `IRRADIANCE_BANDS × IRRADIANCE_AZIMUTHS`
/// bilinear reads, which is thousandths of the march that filled the LUT.
pub const IRRADIANCE_BANDS: usize = 128;

/// Azimuth nodes per band [`SkyView::irradiance`] integrates over, covering
/// half the circle; each is emitted mirrored, so the whole circle is 2× this.
///
/// Two thirds of the LUT's column count is enough because the columns crowd
/// towards the sun and these nodes crowd the same way — the tangent half-angle
/// spends its density where `sky_view_cosine_of` spends its texels.
pub const IRRADIANCE_AZIMUTHS: usize = 64;

/// Bytes one texel of [`SkyView::rows`] occupies: a `float4`.
pub const SKY_VIEW_ROW_BYTES: usize = 16;

/// The length of [`SkyView::rows`], and the size of the buffer
/// `crcbl_render::sky_pass` binds.
pub const SKY_VIEW_BUFFER_BYTES: usize = SKY_VIEW_WIDTH * SKY_VIEW_HEIGHT * SKY_VIEW_ROW_BYTES;
