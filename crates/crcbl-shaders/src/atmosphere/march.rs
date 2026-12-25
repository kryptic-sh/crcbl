//! The ray-march runtime path: the medium's density and phase functions, the
//! planet distances, and the single integrator the sky and aerial LUTs share.

use super::{
    GROUND_RADIUS_KM, MIE_EXTINCTION_PER_KM, MIE_PHASE_G, MIE_SCALE_HEIGHT_KM,
    MIE_SCATTERING_PER_KM, OZONE_ABSORPTION_PER_KM, OZONE_HALF_WIDTH_KM, OZONE_PEAK_HEIGHT_KM,
    RAYLEIGH_SCALE_HEIGHT_KM, RAYLEIGH_SCATTERING_PER_KM, TOP_RADIUS_KM, sample_multiscatter,
    sample_transmittance,
};
use crate::fog::{exp_neg, one_minus_exp_over};

/// The Rayleigh density profile at `height_km` above the ground, relative to
/// its sea-level value.
///
/// `exp(−h/H)` through [`crate::fog::exp_neg`] rather than through a `libm`, so
/// the value is the same on every machine that builds a sky-view LUT.
#[must_use]
pub fn rayleigh_density(height_km: f32) -> f32 {
    exp_neg(height_km / RAYLEIGH_SCALE_HEIGHT_KM)
}

/// The Mie density profile at `height_km`, relative to its sea-level value.
#[must_use]
pub fn mie_density(height_km: f32) -> f32 {
    exp_neg(height_km / MIE_SCALE_HEIGHT_KM)
}

/// The ozone density profile at `height_km`, relative to its peak.
///
/// Bruneton's tent: 1 at [`OZONE_PEAK_HEIGHT_KM`], linearly down to zero
/// [`OZONE_HALF_WIDTH_KM`] either side, and clamped to zero beyond. It has no
/// exponential in it at all, so it is the same function in both precisions.
#[must_use]
pub fn ozone_density(height_km: f32) -> f32 {
    (1.0 - (height_km - OZONE_PEAK_HEIGHT_KM).abs() / OZONE_HALF_WIDTH_KM).clamp(0.0, 1.0)
}

/// Total extinction at `height_km`, per kilometre, per channel.
#[must_use]
pub fn extinction(height_km: f32) -> [f32; 3] {
    let rayleigh = rayleigh_density(height_km);
    let mie = mie_density(height_km);
    let ozone = ozone_density(height_km);
    let mut out = [0.0f32; 3];
    for (channel, slot) in out.iter_mut().enumerate() {
        *slot = RAYLEIGH_SCATTERING_PER_KM[channel] * rayleigh
            + MIE_EXTINCTION_PER_KM * mie
            + OZONE_ABSORPTION_PER_KM[channel] * ozone;
    }
    out
}

/// The Rayleigh phase function at a scattering cosine of `cos_theta`.
///
/// `3(1 + cos²θ) / 16π`, which is the exact dipole result rather than a fit,
/// and is multiplies and adds.
#[must_use]
pub fn rayleigh_phase(cos_theta: f32) -> f32 {
    3.0 / (16.0 * core::f32::consts::PI) * (1.0 + cos_theta * cos_theta)
}

/// The Henyey-Greenstein phase function at a scattering cosine of `cos_theta`,
/// with asymmetry [`MIE_PHASE_G`].
///
/// `(1 − g²) / (4π (1 + g² − 2g cosθ)^{3/2})`. The three-halves power is
/// `d · sqrt(d)`, so this needs no `pow`: the one place an atmosphere would
/// normally reach for one is the one place it does not have to.
///
/// `cos_theta` is the cosine between the view direction and the direction
/// **towards** the sun, which is the cosine of the deflection a photon
/// travelling from the sun into the eye underwent — so a forward-scattering
/// `g` peaks when the eye looks at the sun.
#[must_use]
pub fn mie_phase(cos_theta: f32) -> f32 {
    let g = MIE_PHASE_G;
    let numerator = 1.0 - g * g;
    let denominator = (1.0 + g * g - 2.0 * g * cos_theta).max(1.0e-6);
    numerator / (4.0 * core::f32::consts::PI * denominator * denominator.sqrt())
}

/// The distance from a point `radius_km` from the planet's centre, along a
/// direction whose cosine with the local up is `cos_zenith`, to where it leaves
/// a sphere of `sphere_radius_km`.
///
/// The far root of the quadratic, and negative discriminants clamp to zero
/// rather than producing a `NaN`. A caller inside the sphere always gets a
/// non-negative answer.
#[must_use]
pub fn distance_to_sphere(radius_km: f32, cos_zenith: f32, sphere_radius_km: f32) -> f32 {
    let discriminant = radius_km * radius_km * (cos_zenith * cos_zenith - 1.0)
        + sphere_radius_km * sphere_radius_km;
    (-radius_km * cos_zenith + discriminant.max(0.0).sqrt()).max(0.0)
}

/// Whether a ray leaving `radius_km` at `cos_zenith` meets the planet before it
/// leaves the atmosphere.
///
/// The near root has to exist *and* be in front of the ray, which is what the
/// two conditions are: a downward direction, and a discriminant that reaches
/// the ground.
#[must_use]
pub fn meets_the_ground(radius_km: f32, cos_zenith: f32) -> bool {
    let discriminant = radius_km * radius_km * (cos_zenith * cos_zenith - 1.0)
        + GROUND_RADIUS_KM * GROUND_RADIUS_KM;
    cos_zenith < 0.0 && discriminant >= 0.0
}

/// The distance from `radius_km` at `cos_zenith` to where the view ray ends —
/// the ground if it meets it, the top of the atmosphere otherwise.
#[must_use]
pub fn distance_to_end(radius_km: f32, cos_zenith: f32) -> f32 {
    let top = distance_to_sphere(radius_km, cos_zenith, TOP_RADIUS_KM);
    if !meets_the_ground(radius_km, cos_zenith) {
        return top;
    }
    let discriminant = radius_km * radius_km * (cos_zenith * cos_zenith - 1.0)
        + GROUND_RADIUS_KM * GROUND_RADIUS_KM;
    let near = -radius_km * cos_zenith - discriminant.max(0.0).sqrt();
    // `>=`, not `>`: a viewpoint exactly on the surface looking down has a near
    // root of exactly zero, and reading that as "no hit" marches the ray
    // through the planet and hands the lower hemisphere a full atmosphere's
    // glow. `the_ground_is_black_from_the_surface` is what holds that shut.
    if near >= 0.0 { near.min(top) } else { top }
}

/// Where in a slice its one sample is taken, as a share of the slice.
///
/// **The midpoint, and not Hillaire's 0.3.** His listing offsets the sample
/// towards the front of the slice. Swept here at four segment values against a
/// 768-step reference, along the ray this march converges slowest on — straight
/// up from the ground under an overhead sun — the offset costs accuracy rather
/// than buying it, and costs more of it the coarser the march: the midpoint
/// rule is second order over a slice whose transmittance is already integrated
/// in closed form, and an offset one is not. At the shipped step count the 0.3
/// sample read several per cent above the reference where the midpoint reads
/// under one per cent below it, which is the figure
/// `the_march_has_converged_at_the_shipped_step_count` prints and asserts.
pub const SAMPLE_SEGMENT: f32 = 0.5;

/// One view ray's scattered radiance, for a sun of unit illuminance.
///
/// `radius_km` is where the ray starts, `direction` is where it points in the
/// LUT's frame — the sun's azimuth along `+x`, up along `+y` — and `sun_side`
/// and `sun_up` are that same sun's horizontal and vertical components.
/// `sun_cosine` is the scattering cosine between the two, which the caller has
/// already formed, and `steps` is how finely the ray is cut — [`SKY_VIEW_STEPS`](crate::atmosphere::SKY_VIEW_STEPS)
/// everywhere but in the test that measures what a finer march would move.
pub(super) fn march(
    radius_km: f32,
    direction: [f32; 3],
    sun_side: f32,
    sun_up: f32,
    sun_cosine: f32,
    steps: usize,
) -> [f32; 3] {
    let end = distance_to_end(radius_km, direction[1]);
    let ray = ViewRay::new(radius_km, direction, sun_side, sun_up, sun_cosine);

    let mut transmittance = [1.0f32; 3];
    let mut radiance = [0.0f32; 3];
    for slice in 0..steps {
        // **Slices grow quadratically along the ray**, which is Hillaire's own
        // distribution and not a refinement of it. The medium's density falls
        // off over `RAYLEIGH_SCALE_HEIGHT_KM` while a ray to the zenith is a
        // hundred kilometres long, so a uniform march spends most of its
        // samples where there is nothing to sample: at this step count it
        // reported a third less light overhead than the converged value, which
        // is what `the_march_has_converged_at_the_shipped_step_count`
        // measures now that the slices are placed this way.
        let near = slice as f32 / steps as f32;
        let far = (slice + 1) as f32 / steps as f32;
        let from = near * near * end;
        let step = far * far * end - from;
        ray.integrate(from, step, &mut transmittance, &mut radiance);
    }
    radiance
}

/// One view ray's march, from the eye out to `max_km`, stopping at `slices`
/// evenly spaced checkpoints: `visit` is handed the in-scattered radiance — for
/// a sun of unit illuminance — and the per-channel transmittance accumulated
/// from the eye to each one, nearest first.
///
/// **The same integrator as [`march`], cut differently**, which is the whole
/// of what makes [`AerialView`](crate::atmosphere::AerialView) the sky's own air rather than a second model of
/// it: [`march`] cuts a ray to the top of the atmosphere quadratically and
/// keeps only the end, and this cuts a ray of a scene's length linearly and
/// keeps every checkpoint. Linearly for [`AERIAL_VIEW_SLICES`](crate::atmosphere::AERIAL_VIEW_SLICES)' reason.
///
/// **The ray does not stop at the ground.** A scene's floor is its own
/// geometry, not the idealised sphere's, and a surface a few kilometres off
/// along a direction that dips below the horizon is still in front of the eye
/// with air between them — so a sample under the sphere is taken at the
/// ground's own density, which is what [`ViewRay::integrate`]'s clamp of the
/// sample radius already does.
pub(super) fn march_checkpoints(
    ray: ViewRay,
    max_km: f32,
    slices: usize,
    mut visit: impl FnMut(&[f32; 3], &[f32; 3]),
) {
    let step = max_km / slices as f32;
    let mut transmittance = [1.0f32; 3];
    let mut radiance = [0.0f32; 3];
    for slice in 0..slices {
        ray.integrate(slice as f32 * step, step, &mut transmittance, &mut radiance);
        visit(&radiance, &transmittance);
    }
}

/// One view ray through the atmosphere, with everything about it that does not
/// change along it resolved once: where it starts, where it points, the sun in
/// its frame, and the two phase functions at its scattering cosine.
///
/// [`march`]'s arguments, held so a march can be cut into slices by more than
/// one caller — [`march`] and [`march_checkpoints`] — with one integrator
/// between them.
#[derive(Clone, Copy, Debug)]
pub(super) struct ViewRay {
    /// Where the ray starts, in kilometres from the planet's centre.
    radius_km: f32,
    /// Where it points, in the LUT's frame: the sun's azimuth along `+x`, up
    /// along `+y`.
    direction: [f32; 3],
    /// The sun's horizontal component in that frame.
    sun_side: f32,
    /// The sun's vertical component in that frame.
    sun_up: f32,
    /// [`rayleigh_phase`] at the ray's scattering cosine.
    rayleigh: f32,
    /// [`mie_phase`] at the ray's scattering cosine.
    mie: f32,
}

impl ViewRay {
    /// The ray from `radius_km` along `direction`, under the sun at
    /// `sun_side` and `sun_up`, whose scattering cosine against the ray the
    /// caller has already formed as `sun_cosine`.
    pub(super) fn new(
        radius_km: f32,
        direction: [f32; 3],
        sun_side: f32,
        sun_up: f32,
        sun_cosine: f32,
    ) -> Self {
        Self {
            radius_km,
            direction,
            sun_side,
            sun_up,
            rayleigh: rayleigh_phase(sun_cosine),
            mie: mie_phase(sun_cosine),
        }
    }

    /// Integrates the slice of the ray from `from` to `from + step` kilometres
    /// into `radiance`, and multiplies its transmittance into `transmittance`.
    ///
    /// One sample, at [`SAMPLE_SEGMENT`] of the slice, of the medium and the
    /// sun's light there, with the slice's own attenuation taken in closed
    /// form.
    fn integrate(
        &self,
        from: f32,
        step: f32,
        transmittance: &mut [f32; 3],
        radiance: &mut [f32; 3],
    ) {
        let radius_km = self.radius_km;
        let up = self.direction[1];
        let distance = from + step * SAMPLE_SEGMENT;
        // The sample's distance from the planet's centre, by the cosine rule.
        let sample_radius =
            (radius_km * radius_km + distance * distance + 2.0 * radius_km * distance * up)
                .max(GROUND_RADIUS_KM * GROUND_RADIUS_KM)
                .sqrt();
        let height = sample_radius - GROUND_RADIUS_KM;

        let rayleigh_density = rayleigh_density(height);
        let mie_density = mie_density(height);
        let ozone_density = ozone_density(height);
        let mie_scattering = MIE_SCATTERING_PER_KM * mie_density;

        // The sun's zenith cosine where this sample sits: the local up is the
        // sample's own position, and the sun has no `z` in this frame.
        let sun_zenith = (distance * self.direction[0] * self.sun_side
            + (radius_km + distance * up) * self.sun_up)
            / sample_radius;
        let sun_transmittance = if meets_the_ground(sample_radius, sun_zenith) {
            [0.0f32; 3]
        } else {
            sample_transmittance(sample_radius, sun_zenith)
        };
        let multiscatter = sample_multiscatter(sample_radius, sun_zenith);

        for channel in 0..3 {
            let rayleigh_scattering = RAYLEIGH_SCATTERING_PER_KM[channel] * rayleigh_density;
            let extinction = rayleigh_scattering
                + MIE_EXTINCTION_PER_KM * mie_density
                + OZONE_ABSORPTION_PER_KM[channel] * ozone_density;
            let scattered = (rayleigh_scattering * self.rayleigh + mie_scattering * self.mie)
                * sun_transmittance[channel]
                + (rayleigh_scattering + mie_scattering) * multiscatter[channel];
            // The slice's integral in closed form: `∫₀^step e^{-σt} dt` is
            // `step · (1 − e^{-σ step}) / (σ step)`, which is what
            // `one_minus_exp_over` is and what keeps a thin or empty slice
            // from dividing by nothing.
            let optical_depth = extinction * step;
            radiance[channel] +=
                transmittance[channel] * scattered * step * one_minus_exp_over(optical_depth);
            transmittance[channel] *= exp_neg(optical_depth);
        }
    }
}
