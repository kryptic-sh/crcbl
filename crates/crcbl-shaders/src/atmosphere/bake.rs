//! The cook-time integrators for the committed transmittance and
//! multiple-scattering tables, `tables/atmosphere.bin`.

use super::{
    GROUND_ALBEDO, GROUND_RADIUS_KM, MIE_EXTINCTION_PER_KM, MIE_SCALE_HEIGHT_KM,
    MIE_SCATTERING_PER_KM, MULTISCATTER_SIZE, OZONE_ABSORPTION_PER_KM, OZONE_HALF_WIDTH_KM,
    OZONE_PEAK_HEIGHT_KM, RAYLEIGH_SCALE_HEIGHT_KM, RAYLEIGH_SCATTERING_PER_KM, TABLE_BYTES,
    TOP_RADIUS_KM, TRANSMITTANCE_HEIGHT, TRANSMITTANCE_WIDTH, axis_taps, axis_value,
    transmittance_params, transmittance_uv,
};

/// Steps [`transmittance_at`] marches.
///
/// **Bruneton's order of magnitude rather than Hillaire's.** Hillaire's
/// real-time listing takes 40 because it rebuilds this table on the device;
/// Bruneton's offline reference takes 500. This is a cook whose output is
/// committed, so the only thing a fine march costs is seconds on one machine
/// once — and every consumer of this table, the sky-view march and the
/// multiple-scattering cook alike, inherits whatever error it has.
/// `the_transmittance_integrator_has_converged` measures what eight times this
/// count would move.
pub const TRANSMITTANCE_STEPS: usize = 200;

/// Directions per texel the multiple-scattering cook integrates over.
///
/// Hillaire's 64, as an 8×8 stratification of the unit sphere.
pub const MULTISCATTER_DIRECTIONS: usize = 64;

/// Steps each of those directions is marched for.
///
/// Hillaire's listing takes 20 for this pass, half the transmittance LUT's,
/// because it is integrating an already-smooth quantity over 64 directions.
pub const MULTISCATTER_STEPS: usize = 20;

/// The density profiles in `f64`, for the cook.
///
/// The runtime pair is `f32` and goes through
/// [`crate::fog::exp_neg`] because it reaches a colour. These do not: the cook
/// sums thousands of terms into one accumulator and rounds once, so it wants
/// the wider type and the platform's own `exp`.
/// `the_two_precisions_agree_about_the_densities` holds them together.
pub(super) fn densities(height_km: f64) -> (f64, f64, f64) {
    let rayleigh = (-height_km / f64::from(RAYLEIGH_SCALE_HEIGHT_KM)).exp();
    let mie = (-height_km / f64::from(MIE_SCALE_HEIGHT_KM)).exp();
    let ozone = (1.0
        - (height_km - f64::from(OZONE_PEAK_HEIGHT_KM)).abs() / f64::from(OZONE_HALF_WIDTH_KM))
    .clamp(0.0, 1.0);
    (rayleigh, mie, ozone)
}

/// Extinction and the two scattering coefficients at `height_km`, in `f64`.
pub(super) fn medium(height_km: f64) -> ([f64; 3], [f64; 3], f64) {
    let (rayleigh, mie, ozone) = densities(height_km);
    let mut extinction = [0.0f64; 3];
    let mut rayleigh_scattering = [0.0f64; 3];
    for channel in 0..3 {
        rayleigh_scattering[channel] = f64::from(RAYLEIGH_SCATTERING_PER_KM[channel]) * rayleigh;
        extinction[channel] = rayleigh_scattering[channel]
            + f64::from(MIE_EXTINCTION_PER_KM) * mie
            + f64::from(OZONE_ABSORPTION_PER_KM[channel]) * ozone;
    }
    (
        extinction,
        rayleigh_scattering,
        f64::from(MIE_SCATTERING_PER_KM) * mie,
    )
}

/// The distance from `radius_km` at `cos_zenith` to the top of the atmosphere,
/// in `f64`.
pub(super) fn distance_to_top(radius_km: f64, cos_zenith: f64) -> f64 {
    let top = f64::from(TOP_RADIUS_KM);
    let discriminant = radius_km * radius_km * (cos_zenith * cos_zenith - 1.0) + top * top;
    (-radius_km * cos_zenith + discriminant.max(0.0).sqrt()).max(0.0)
}

/// Whether a ray leaving `radius_km` at `cos_zenith` meets the planet, in
/// `f64`.
pub(super) fn hits_the_ground(radius_km: f64, cos_zenith: f64) -> bool {
    let ground = f64::from(GROUND_RADIUS_KM);
    let discriminant = radius_km * radius_km * (cos_zenith * cos_zenith - 1.0) + ground * ground;
    cos_zenith < 0.0 && discriminant >= 0.0
}

/// The transmittance from `radius_km` along `cos_zenith` out to space, marched
/// rather than read from the table.
///
/// **This is the definition the committed table is an interpolation of**, and
/// it is public because that is what makes the table checkable: a test compares
/// this against the closed form a vertical ray has, and `cook-atmosphere
/// --check` compares the table against this.
///
/// A ray that meets the planet transmits nothing, which is the convention
/// Bruneton's mapping assumes — the table is only parameterised over rays that
/// leave.
#[must_use]
pub fn transmittance_at(radius_km: f64, cos_zenith: f64) -> [f64; 3] {
    if hits_the_ground(radius_km, cos_zenith) {
        return [0.0; 3];
    }
    let end = distance_to_top(radius_km, cos_zenith);
    let step = end / TRANSMITTANCE_STEPS as f64;
    let ground = f64::from(GROUND_RADIUS_KM);
    let mut depth = [0.0f64; 3];
    for slice in 0..TRANSMITTANCE_STEPS {
        let distance = (slice as f64 + 0.5) * step;
        let sample_radius =
            (radius_km * radius_km + distance * distance + 2.0 * radius_km * distance * cos_zenith)
                .max(ground * ground)
                .sqrt();
        let (extinction, _, _) = medium(sample_radius - ground);
        for channel in 0..3 {
            depth[channel] += extinction[channel] * step;
        }
    }
    [(-depth[0]).exp(), (-depth[1]).exp(), (-depth[2]).exp()]
}

/// The transmittance LUT, row-major with altitude slow.
#[must_use]
pub fn bake_transmittance() -> Vec<[f32; 3]> {
    let mut table = Vec::with_capacity(TRANSMITTANCE_WIDTH * TRANSMITTANCE_HEIGHT);
    for altitude in 0..TRANSMITTANCE_HEIGHT {
        let v = axis_value(altitude, TRANSMITTANCE_HEIGHT);
        for zenith in 0..TRANSMITTANCE_WIDTH {
            let u = axis_value(zenith, TRANSMITTANCE_WIDTH);
            let (radius, cosine) = transmittance_params(u, v);
            let value = transmittance_at(f64::from(radius), f64::from(cosine));
            table.push([value[0] as f32, value[1] as f32, value[2] as f32]);
        }
    }
    table
}

/// The multiple-scattering LUT, row-major with altitude slow, integrated
/// against `transmittance`.
///
/// Hillaire's §4: at each `(altitude, sun)` pair, march
/// [`MULTISCATTER_DIRECTIONS`] directions with an **isotropic** phase function
/// and accumulate two quantities — the second-order scattered radiance `L₂` and
/// the fraction `f_ms` of light a point scatters back to itself. The infinite
/// series of further orders is then `L₂ / (1 − f_ms)`, which is the paper's
/// closed form for an infinitely scattering medium and the whole reason one
/// small table stands in for every order past the first.
///
/// `transmittance` is the freshly baked table rather than the committed one, so
/// the two halves of `tables/atmosphere.bin` are always each other's.
#[must_use]
pub fn bake_multiscatter(transmittance: &[[f32; 3]]) -> Vec<[f32; 3]> {
    assert_eq!(
        transmittance.len(),
        TRANSMITTANCE_WIDTH * TRANSMITTANCE_HEIGHT,
        "the multiple-scattering cook was handed a transmittance table of the wrong size"
    );
    let ground = f64::from(GROUND_RADIUS_KM);
    let top = f64::from(TOP_RADIUS_KM);
    let isotropic = 1.0 / (4.0 * std::f64::consts::PI);
    // The sphere's solid angle divided among the directions, then multiplied by
    // the isotropic phase again — Hillaire applies that second factor after the
    // reduction, and the two cancel into a plain mean over directions. Writing
    // it as the mean rather than as `4π/n · 1/4π` is what keeps a reader from
    // wondering which of the two `1/4π`s went missing.
    let per_direction = 1.0 / MULTISCATTER_DIRECTIONS as f64;
    let stratum = (MULTISCATTER_DIRECTIONS as f64).sqrt() as usize;

    let mut table = Vec::with_capacity(MULTISCATTER_SIZE * MULTISCATTER_SIZE);
    for altitude in 0..MULTISCATTER_SIZE {
        let radius = ground + f64::from(axis_value(altitude, MULTISCATTER_SIZE)) * (top - ground);
        for sun in 0..MULTISCATTER_SIZE {
            let sun_zenith = f64::from(axis_value(sun, MULTISCATTER_SIZE)) * 2.0 - 1.0;
            let sun_side = (1.0 - sun_zenith * sun_zenith).max(0.0).sqrt();

            let mut second_order = [0.0f64; 3];
            let mut transfer = [0.0f64; 3];
            for i in 0..stratum {
                for j in 0..stratum {
                    // A uniform stratification of the sphere: azimuth linear,
                    // polar cosine linear.
                    let azimuth = std::f64::consts::TAU * (i as f64 + 0.5) / stratum as f64;
                    let cos_polar = 1.0 - 2.0 * (j as f64 + 0.5) / stratum as f64;
                    let sin_polar = (1.0 - cos_polar * cos_polar).max(0.0).sqrt();
                    let direction = [
                        sin_polar * azimuth.cos(),
                        cos_polar,
                        sin_polar * azimuth.sin(),
                    ];
                    let (order, share) = multiscatter_ray(
                        transmittance,
                        radius,
                        direction,
                        sun_side,
                        sun_zenith,
                        isotropic,
                    );
                    for channel in 0..3 {
                        second_order[channel] += order[channel] * per_direction;
                        transfer[channel] += share[channel] * per_direction;
                    }
                }
            }

            let mut entry = [0.0f32; 3];
            for channel in 0..3 {
                // The geometric series of every further order. `f_ms` is a
                // fraction of an already-scattered quantity and stays well
                // under one for this medium; the clamp is what stops a
                // hypothetical medium that did not from dividing by zero.
                let remaining = (1.0 - transfer[channel]).max(1.0e-4);
                entry[channel] = (second_order[channel] / remaining) as f32;
            }
            table.push(entry);
        }
    }
    table
}

/// One direction of [`bake_multiscatter`]'s sphere: the second-order radiance
/// it brings back and the share of the point's own scattering it returns.
fn multiscatter_ray(
    transmittance: &[[f32; 3]],
    radius_km: f64,
    direction: [f64; 3],
    sun_side: f64,
    sun_up: f64,
    isotropic: f64,
) -> ([f64; 3], [f64; 3]) {
    let ground = f64::from(GROUND_RADIUS_KM);
    let up = direction[1];
    let end = if hits_the_ground(radius_km, up) {
        let discriminant = radius_km * radius_km * (up * up - 1.0) + ground * ground;
        (-radius_km * up - discriminant.max(0.0).sqrt()).max(0.0)
    } else {
        distance_to_top(radius_km, up)
    };
    let step = end / MULTISCATTER_STEPS as f64;

    let mut path = [1.0f64; 3];
    let mut order = [0.0f64; 3];
    let mut share = [0.0f64; 3];
    for slice in 0..MULTISCATTER_STEPS {
        let distance = (slice as f64 + 0.5) * step;
        let sample_radius =
            (radius_km * radius_km + distance * distance + 2.0 * radius_km * distance * up)
                .max(ground * ground)
                .sqrt();
        let (extinction, rayleigh, mie) = medium(sample_radius - ground);
        let sun_zenith = (distance * direction[0] * sun_side
            + (radius_km + distance * up) * sun_up)
            / sample_radius;
        let sun_transmittance = if hits_the_ground(sample_radius, sun_zenith) {
            [0.0f64; 3]
        } else {
            sampled_transmittance(transmittance, sample_radius, sun_zenith)
        };

        for channel in 0..3 {
            let scattering = rayleigh[channel] + mie;
            let depth = extinction[channel] * step;
            let slice_transmittance = (-depth).exp();
            // The same closed-form slice integral the runtime march uses,
            // written directly because this side may divide by an exponential.
            let integral = if extinction[channel] > 0.0 {
                (1.0 - slice_transmittance) / extinction[channel]
            } else {
                step
            };
            order[channel] +=
                path[channel] * scattering * isotropic * sun_transmittance[channel] * integral;
            share[channel] += path[channel] * scattering * integral;
            path[channel] *= slice_transmittance;
        }
    }

    if hits_the_ground(radius_km, up) {
        // The planet's own Lambertian bounce, which is what the higher orders
        // pick up off the ground. `end` put the ray on the surface, so the
        // local up there is the ray's own end point normalised.
        let sun_at_ground = (end * direction[0] * sun_side + (radius_km + end * up) * sun_up)
            / f64::from(GROUND_RADIUS_KM);
        if sun_at_ground > 0.0 {
            let ground_transmittance =
                sampled_transmittance(transmittance, f64::from(GROUND_RADIUS_KM), sun_at_ground);
            let albedo = f64::from(GROUND_ALBEDO) / std::f64::consts::PI;
            for channel in 0..3 {
                order[channel] +=
                    path[channel] * ground_transmittance[channel] * sun_at_ground * albedo;
            }
        }
    }
    (order, share)
}

/// A freshly baked transmittance table read bilinearly, in `f64`.
///
/// [`sample_transmittance`](crate::atmosphere::sample_transmittance)'s arithmetic against a `&[[f32; 3]]` rather than
/// against the committed bytes, because the cook has to read the table it is
/// producing rather than the one on disk.
fn sampled_transmittance(table: &[[f32; 3]], radius_km: f64, cos_zenith: f64) -> [f64; 3] {
    let [u, v] = transmittance_uv(radius_km as f32, cos_zenith as f32);
    let (x0, x1, fx) = axis_taps(u, TRANSMITTANCE_WIDTH);
    let (y0, y1, fy) = axis_taps(v, TRANSMITTANCE_HEIGHT);
    let at =
        |x: usize, y: usize, channel: usize| f64::from(table[y * TRANSMITTANCE_WIDTH + x][channel]);
    let (fx, fy) = (f64::from(fx), f64::from(fy));
    let mut out = [0.0f64; 3];
    for (channel, slot) in out.iter_mut().enumerate() {
        let top = at(x0, y0, channel) * (1.0 - fx) + at(x1, y0, channel) * fx;
        let bottom = at(x0, y1, channel) * (1.0 - fx) + at(x1, y1, channel) * fx;
        *slot = top * (1.0 - fy) + bottom * fy;
    }
    out
}

/// Both tables as the bytes `tables/atmosphere.bin` holds: the transmittance
/// LUT, then the multiple-scattering LUT that was integrated against it.
#[must_use]
pub fn bake_bytes() -> Vec<u8> {
    let transmittance = bake_transmittance();
    let multiscatter = bake_multiscatter(&transmittance);
    let mut bytes = Vec::with_capacity(TABLE_BYTES);
    for entry in transmittance.iter().chain(&multiscatter) {
        for channel in entry {
            bytes.extend_from_slice(&channel.to_le_bytes());
        }
    }
    bytes
}
