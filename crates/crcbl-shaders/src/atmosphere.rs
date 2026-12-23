//! Hillaire's sky and atmosphere, with every transcendental spent at cook time
//! or built out of [`crate::fog`]'s construction.
//!
//! "A Scalable and Production Ready Sky and Atmosphere Rendering Technique"
//! (Sébastien Hillaire, EGSR 2020) replaces a gradient with the light a real
//! planet's air scatters: Rayleigh scattering off molecules, Mie scattering off
//! aerosols, and ozone absorption in a band around 25 km. The medium's
//! coefficients are Bruneton and Neyret's, restated by Hillaire, and every one
//! of them is a named constant below with the paper it comes from.
//!
//! Topic 43 §8 decided the technique and the shape it
//! takes here, which is not quite the paper's:
//!
//! * **The transmittance and multiple-scattering LUTs are cooked and
//!   committed**, in `tables/atmosphere.bin`, exactly as
//!   [`crate::dfg`]'s split-sum table is. Neither depends on the sun — only on
//!   the planet — so neither has to be rebuilt at run time at all, and a
//!   committed artifact is bytes four backends read rather than four
//!   integrators disagreeing in a last place.
//! * **The sky-view LUT is built on the host**, by [`SkyView::build`], out of
//!   multiplies, adds, divisions, square roots and [`crate::fog::exp_neg`]. It
//!   depends on the sun, so it is rebuilt when the sun moves and uploaded; the
//!   arithmetic is restricted so that the *same* bytes reach every backend.
//! * **The device does one fetch.** `shaders/sky.slang` samples the uploaded
//!   sky-view LUT for the background and `mesh.slang` reads
//!   [`SkyView::irradiance`]'s L1 projection for the ambient term, which is the
//!   record `crate::sky::SkyGradient::irradiance` already fills.
//!
//! # Why the parameterisation is not the paper's
//!
//! Hillaire's sky-view LUT is indexed by a view zenith **angle** and an azimuth
//! **angle** relative to the sun, so both building it and reading it take a
//! `sin`, a `cos` or an `acos`. Topic 44's rule forbids a
//! transcendental that reaches a colour, and a sky is nothing but colour — so
//! this module indexes the same field by two algebraic coordinates instead:
//!
//! * [`sky_view_up_of`] maps the vertical axis to the direction's `y` through
//!   `sign(s)·s²`, which concentrates texels at the horizon the way the
//!   paper's `sqrt` of the angle does, and whose inverse is a `sqrt`.
//! * [`sky_view_cosine_of`] maps the horizontal axis to the **cosine** of the
//!   azimuth away from the sun through `1 − 2u²`, which is uniform in the angle
//!   near the sun — where the aureole is — and whose inverse is a `sqrt`.
//!
//! Both directions of both maps are multiplies, adds and square roots, so the
//! shader reads the LUT with a dot product and a `sqrt` and the host builds it
//! with the same. The field being stored is the paper's; only the grid it is
//! stored on is this one's.
//!
//! # What this module does not do
//!
//! **No sun disc.** The LUT holds the scattered sky alone, as the paper's does;
//! the sun itself is a directional light the forward pass already shades with.
//!
//! **Aerial perspective is a host LUT, not a camera froxel volume.** The
//! paper's third LUT — the air *in front of* a surface — is a 32×32×32 volume
//! over the camera's frustum that a GPU pass rebuilds every frame. Here it is
//! [`AerialView`]: the same `float4(in-scatter, mean transmittance)`, over the
//! sky-view LUT's own two direction maps and a linear distance, marched by the
//! same [`SkyViewBuild`] that marches the sky and uploaded beside it.
//! Aerial perspective is a function of a ray's direction and of how far along
//! it the surface is, and not of where the eye happens to look, so the
//! parameterisation loses nothing at scene scale; what it loses is the
//! viewpoint's altitude moving between rebuilds, which the sky-view LUT
//! already ignores. `docs/notes/rendering.md`'s "Aerial perspective" carries
//! the argument and `crate::volumetric` the froxel column it is composed with.
//!
//! **The ground is black below the horizon.** A view ray that meets the planet
//! stops there and contributes only the air in front of it, so
//! [`SkyView::irradiance`]'s lower hemisphere is the air's own glow and not a
//! bounce. What bounces off the scene's floor is
//! the irradiance probes' volume, and adding an idealised
//! sphere's albedo here as well would count it twice.
//!
//! Regenerate or verify the committed tables with the tool that owns them:
//!
//! ```text
//! cargo run -p crcbl-shaders --example cook-atmosphere            # regenerate
//! cargo run -p crcbl-shaders --example cook-atmosphere -- --check # verify only
//! ```

use crate::fog::{exp_neg, one_minus_exp_over};
use crate::probe::GpuProbe;

/// The planet's radius, in kilometres.
///
/// Bruneton and Neyret's Earth, as Hillaire 2020 restates it: a ground radius
/// of 6360 km and an atmosphere 100 km deep. Every length in this module is in
/// kilometres, which is the unit those coefficients are quoted in.
pub const GROUND_RADIUS_KM: f32 = 6360.0;

/// The top of the atmosphere, in kilometres from the planet's centre.
///
/// See [`GROUND_RADIUS_KM`]. Above this the medium is taken to be empty, which
/// is where a view ray's march stops.
pub const TOP_RADIUS_KM: f32 = 6460.0;

/// Rayleigh scattering at sea level, per kilometre, for the engine's three
/// channels.
///
/// Bruneton's spectral coefficients integrated against the sRGB primaries:
/// `5.802e-6`, `13.558e-6` and `33.1e-6` per metre, restated per kilometre.
/// The blue channel is six times the red, which is the whole reason the sky is
/// blue and the setting sun is red.
///
/// Rayleigh scattering has no absorption: this is the extinction as well.
pub const RAYLEIGH_SCATTERING_PER_KM: [f32; 3] = [0.005_802, 0.013_558, 0.033_1];

/// The height over which Rayleigh density falls by a factor of `e`, in
/// kilometres.
pub const RAYLEIGH_SCALE_HEIGHT_KM: f32 = 8.0;

/// Mie scattering at sea level, per kilometre.
///
/// Bruneton's `3.996e-6` per metre. Grey rather than per channel, which is what
/// makes an aerosol haze white where the molecular sky is blue.
pub const MIE_SCATTERING_PER_KM: f32 = 0.003_996;

/// Mie extinction at sea level, per kilometre — scattering plus absorption.
///
/// Bruneton's `4.44e-6` per metre, so the aerosol's single-scattering albedo is
/// [`MIE_SCATTERING_PER_KM`] over this, a shade under 0.9.
pub const MIE_EXTINCTION_PER_KM: f32 = 0.004_44;

/// The height over which Mie density falls by a factor of `e`, in kilometres.
pub const MIE_SCALE_HEIGHT_KM: f32 = 1.2;

/// The Henyey-Greenstein asymmetry of the aerosol phase function.
///
/// Hillaire's 0.8: strongly forward-scattering, which is the bright halo around
/// a low sun.
pub const MIE_PHASE_G: f32 = 0.8;

/// Ozone absorption at the layer's peak, per kilometre, per channel.
///
/// Bruneton's `0.650e-6`, `1.881e-6` and `0.085e-6` per metre. Ozone scatters
/// nothing; it only absorbs, and it absorbs in the green far more than in the
/// red or the blue, which is what keeps a twilight sky from turning brown.
pub const OZONE_ABSORPTION_PER_KM: [f32; 3] = [0.000_650, 0.001_881, 0.000_085];

/// The height the ozone layer peaks at, in kilometres.
///
/// Bruneton's tent profile, which is 1 at this height and falls linearly to
/// zero [`OZONE_HALF_WIDTH_KM`] either side of it — see [`ozone_density`].
pub const OZONE_PEAK_HEIGHT_KM: f32 = 25.0;

/// How far either side of [`OZONE_PEAK_HEIGHT_KM`] the ozone profile reaches,
/// in kilometres.
pub const OZONE_HALF_WIDTH_KM: f32 = 15.0;

/// The idealised planet's own albedo, used by the multiple-scattering cook and
/// by nothing else.
///
/// Hillaire's sample scene's 0.3. It is what the second and later scattering
/// orders bounce off, and it is deliberately *not* applied to a view ray that
/// meets the ground — the module header says why.
pub const GROUND_ALBEDO: f32 = 0.3;

/// Texels across the transmittance LUT — the `cos` of the view zenith angle,
/// through Bruneton's mapping.
///
/// Hillaire's own 256×64. The table is host-only: it is read while
/// [`SkyView::build`] marches and while the multiple-scattering LUT is cooked,
/// and it is never uploaded, so its size costs a device nothing.
pub const TRANSMITTANCE_WIDTH: usize = 256;

/// Texels down the transmittance LUT — the altitude. See
/// [`TRANSMITTANCE_WIDTH`].
pub const TRANSMITTANCE_HEIGHT: usize = 64;

/// Texels along each axis of the multiple-scattering LUT: the `cos` of the sun
/// zenith angle across, altitude down.
///
/// Hillaire's own 32×32. The function is very smooth in both arguments — it is
/// an already-integrated quantity — so this is generous rather than tight.
pub const MULTISCATTER_SIZE: usize = 32;

/// Bytes one entry of either committed LUT occupies: three little-endian
/// `f32`s, one per channel.
///
/// `f32` rather than the half pair a GPU would sample, for
/// [`crate::dfg::DFG_ENTRY_BYTES`]' reason: neither table is uploaded, so there
/// is nothing to be gained by rounding them, and the artifact is compared as
/// numbers rather than as texels.
pub const ENTRY_BYTES: usize = 12;

/// Where the transmittance LUT ends and the multiple-scattering LUT begins in
/// `tables/atmosphere.bin`.
pub const MULTISCATTER_OFFSET: usize = TRANSMITTANCE_WIDTH * TRANSMITTANCE_HEIGHT * ENTRY_BYTES;

/// The committed artifact's exact length: the transmittance LUT followed by the
/// multiple-scattering LUT.
///
/// **One file for two tables**, where [`crate::dfg`] and
/// [`crate::sky_prefilter`] have one each, because these two are one cook: the
/// multiple-scattering integrator reads the transmittance LUT it was just
/// handed, so a tree where one is regenerated and the other is not is a tree
/// with no meaning. One artifact makes that state unrepresentable.
pub const TABLE_BYTES: usize =
    MULTISCATTER_OFFSET + MULTISCATTER_SIZE * MULTISCATTER_SIZE * ENTRY_BYTES;

/// The committed tables, `tables/atmosphere.bin`.
///
/// In the binary, exactly as the compiled shaders are, so there is no file for
/// a deployment to lose.
const TABLE: &[u8; TABLE_BYTES] = include_bytes!("../tables/atmosphere.bin");

/// The committed bytes, for a tool holding them to their integrator.
#[must_use]
pub const fn bytes() -> &'static [u8; TABLE_BYTES] {
    TABLE
}

/// Where along an axis of `texels` texels the texel at `index` sits — at its
/// centre.
///
/// [`crate::dfg::axis_value`]'s convention, restated for two tables that do not
/// share a size: a texel stands for the middle of the interval it covers, which
/// is what a clamped bilinear read assumes.
#[must_use]
pub fn axis_value(index: usize, texels: usize) -> f32 {
    (index as f32 + 0.5) / texels as f32
}

/// The three `f32`s at `entry` of the committed artifact, counted from
/// `offset`.
fn table_entry(offset: usize, entry: usize) -> [f32; 3] {
    let at = offset + entry * ENTRY_BYTES;
    let mut out = [0.0f32; 3];
    for (channel, slot) in out.iter_mut().enumerate() {
        let base = at + channel * 4;
        *slot = f32::from_le_bytes([
            TABLE[base],
            TABLE[base + 1],
            TABLE[base + 2],
            TABLE[base + 3],
        ]);
    }
    out
}

/// The committed transmittance entry at `(zenith_index, altitude_index)`.
///
/// # Panics
///
/// If either index is outside the table.
#[must_use]
pub fn transmittance_entry(zenith_index: usize, altitude_index: usize) -> [f32; 3] {
    assert!(
        zenith_index < TRANSMITTANCE_WIDTH && altitude_index < TRANSMITTANCE_HEIGHT,
        "({zenith_index}, {altitude_index}) is outside a \
         {TRANSMITTANCE_WIDTH}x{TRANSMITTANCE_HEIGHT} table"
    );
    table_entry(0, altitude_index * TRANSMITTANCE_WIDTH + zenith_index)
}

/// The committed multiple-scattering entry at `(sun_index, altitude_index)`.
///
/// # Panics
///
/// If either index is at or past [`MULTISCATTER_SIZE`].
#[must_use]
pub fn multiscatter_entry(sun_index: usize, altitude_index: usize) -> [f32; 3] {
    assert!(
        sun_index < MULTISCATTER_SIZE && altitude_index < MULTISCATTER_SIZE,
        "({sun_index}, {altitude_index}) is outside a {MULTISCATTER_SIZE}-square table"
    );
    table_entry(
        MULTISCATTER_OFFSET,
        altitude_index * MULTISCATTER_SIZE + sun_index,
    )
}

// ---------------------------------------------------------------------------
// RUNTIME PATH BEGINS
//
// Everything between this marker and the one that closes it is what
// `SkyView::build` reaches, and therefore what reaches a colour. It may use
// multiplies, adds, divisions, square roots, comparisons and
// `crate::fog::exp_neg` — every one of which IEEE-754 pins down — and nothing
// else. `the_runtime_path_calls_no_transcendental` reads this file between the
// two markers and fails on any other one.
// ---------------------------------------------------------------------------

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

/// The `(u, v)` the transmittance LUT holds `(radius_km, cos_zenith)` at.
///
/// **Bruneton's mapping**, which is the one Hillaire's listing uses: `v` is the
/// altitude as a share of the horizontal distance to the atmosphere's edge, and
/// `u` is the distance the ray travels to that edge as a share of the range
/// that distance can take at this altitude. It is square roots and divisions,
/// and it is what puts most of the table's resolution near the horizon, where
/// transmittance changes fastest.
#[must_use]
pub fn transmittance_uv(radius_km: f32, cos_zenith: f32) -> [f32; 2] {
    let horizon = (TOP_RADIUS_KM * TOP_RADIUS_KM - GROUND_RADIUS_KM * GROUND_RADIUS_KM).sqrt();
    let rho = (radius_km * radius_km - GROUND_RADIUS_KM * GROUND_RADIUS_KM)
        .max(0.0)
        .sqrt();
    let distance = distance_to_sphere(radius_km, cos_zenith, TOP_RADIUS_KM);
    let shortest = (TOP_RADIUS_KM - radius_km).max(0.0);
    let longest = rho + horizon;
    let span = (longest - shortest).max(1.0e-6);
    [
        ((distance - shortest) / span).clamp(0.0, 1.0),
        rho / horizon,
    ]
}

/// [`transmittance_uv`]'s inverse: the `(radius_km, cos_zenith)` a texel at
/// `(u, v)` stands for.
///
/// The cook is what calls this, and it is here rather than in the tool because
/// a mapping written in two places is a mapping that drifts —
/// `the_transmittance_mapping_round_trips` holds the pair together.
#[must_use]
pub fn transmittance_params(u: f32, v: f32) -> (f32, f32) {
    let horizon = (TOP_RADIUS_KM * TOP_RADIUS_KM - GROUND_RADIUS_KM * GROUND_RADIUS_KM).sqrt();
    let rho = horizon * v.clamp(0.0, 1.0);
    let radius = (rho * rho + GROUND_RADIUS_KM * GROUND_RADIUS_KM).sqrt();
    let shortest = TOP_RADIUS_KM - radius;
    let longest = rho + horizon;
    let distance = shortest + u.clamp(0.0, 1.0) * (longest - shortest);
    let cosine = if distance <= 0.0 {
        1.0
    } else {
        ((horizon * horizon - rho * rho - distance * distance) / (2.0 * radius * distance))
            .clamp(-1.0, 1.0)
    };
    (radius, cosine)
}

/// One axis of a clamped bilinear read: the two texels and the weight between
/// them, for `value` in `[0, 1]` over `texels` texels sampled at their centres.
///
/// [`crate::dfg::sample`]'s addressing exactly, lifted out because two tables
/// of different sizes want it.
fn axis_taps(value: f32, texels: usize) -> (usize, usize, f32) {
    let scaled = value.clamp(0.0, 1.0) * texels as f32 - 0.5;
    let low = scaled.floor().clamp(0.0, (texels - 1) as f32);
    let high = (low + 1.0).min((texels - 1) as f32);
    (low as usize, high as usize, (scaled - low).clamp(0.0, 1.0))
}

/// The transmittance from `radius_km` along `cos_zenith` out to space, read
/// bilinearly from the committed table.
#[must_use]
pub fn sample_transmittance(radius_km: f32, cos_zenith: f32) -> [f32; 3] {
    let [u, v] = transmittance_uv(radius_km, cos_zenith);
    let (x0, x1, fx) = axis_taps(u, TRANSMITTANCE_WIDTH);
    let (y0, y1, fy) = axis_taps(v, TRANSMITTANCE_HEIGHT);
    let mut out = [0.0f32; 3];
    for (channel, slot) in out.iter_mut().enumerate() {
        let top = transmittance_entry(x0, y0)[channel] * (1.0 - fx)
            + transmittance_entry(x1, y0)[channel] * fx;
        let bottom = transmittance_entry(x0, y1)[channel] * (1.0 - fx)
            + transmittance_entry(x1, y1)[channel] * fx;
        *slot = top * (1.0 - fy) + bottom * fy;
    }
    out
}

/// The `(u, v)` the multiple-scattering LUT holds `(radius_km, cos_sun_zenith)`
/// at.
///
/// Both axes are linear, where the transmittance LUT's are not: the quantity
/// stored here is already an integral over the whole sphere, so it has no
/// horizon feature to spend resolution on.
#[must_use]
pub fn multiscatter_uv(radius_km: f32, cos_sun_zenith: f32) -> [f32; 2] {
    let altitude = (radius_km - GROUND_RADIUS_KM) / (TOP_RADIUS_KM - GROUND_RADIUS_KM);
    [
        (cos_sun_zenith * 0.5 + 0.5).clamp(0.0, 1.0),
        altitude.clamp(0.0, 1.0),
    ]
}

/// The second-and-later scattering orders reaching a point at `radius_km` under
/// a sun at `cos_sun_zenith`, read bilinearly from the committed table.
///
/// Isotropic, which is Hillaire's §4 approximation: past the first bounce the
/// light has forgotten which way it came, so it needs no phase function and no
/// direction — one value per channel per point.
#[must_use]
pub fn sample_multiscatter(radius_km: f32, cos_sun_zenith: f32) -> [f32; 3] {
    let [u, v] = multiscatter_uv(radius_km, cos_sun_zenith);
    let (x0, x1, fx) = axis_taps(u, MULTISCATTER_SIZE);
    let (y0, y1, fy) = axis_taps(v, MULTISCATTER_SIZE);
    let mut out = [0.0f32; 3];
    for (channel, slot) in out.iter_mut().enumerate() {
        let top = multiscatter_entry(x0, y0)[channel] * (1.0 - fx)
            + multiscatter_entry(x1, y0)[channel] * fx;
        let bottom = multiscatter_entry(x0, y1)[channel] * (1.0 - fx)
            + multiscatter_entry(x1, y1)[channel] * fx;
        *slot = top * (1.0 - fy) + bottom * fy;
    }
    out
}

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
/// **`μ^a` is a `pow`, and topic 44 lets no transcendental
/// reach a colour**, so the paper's curve is spent at authoring time instead —
/// the way [`crate::dfg`]'s split-sum table and [`crate::ltc`]'s fit are.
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
/// 5.1e-5 at degree five and 4.6e-7 at degree seven, and this rung sits an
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

/// The sun and the viewpoint a sky-view LUT is built for.
///
/// Everything else about the sky is the planet, and the planet is the committed
/// tables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    /// The unit direction **towards** the sun, in the engine's world axes —
    /// `+Y` up.
    ///
    /// The same convention `crcbl_render::DirectionalLight` states its
    /// direction in, so a scene points one vector at the sun and both the
    /// shading and the sky follow it.
    pub sun_direction: [f32; 3],
    /// The sun's illuminance on a surface facing it, in linear RGB, above the
    /// atmosphere.
    ///
    /// Multiplied into the LUT as it is built rather than at sample time: the
    /// scattering integral is linear in it, the sun's colour changes far less
    /// often than this LUT is rebuilt anyway, and folding it in keeps the
    /// device's read to one fetch with no second uniform to agree about.
    pub sun_illuminance: [f32; 3],
    /// The viewpoint's height above the ground, in kilometres.
    ///
    /// A scene at sea level passes zero. The LUT is built for one height, which
    /// is Hillaire's own approximation: a frame's camera moves far less than
    /// the atmosphere's scale height, so one LUT serves the whole frame.
    pub altitude_km: f32,
    /// How many kilometres one world unit is — the scale [`AerialView`]
    /// marches a scene's distances at.
    ///
    /// **The one conversion between the engine's units and this module's.**
    /// Every coefficient here is per kilometre and the engine's unit is the
    /// metre, so a scene laid out in metres passes [`KM_PER_METRE`] and its
    /// air is exactly as thick as the physics says: over a 25 m plaza the
    /// blue channel's optical depth is under a thousandth. A scene built at
    /// another scale — or a fixture that wants a hundred units of floor to span
    /// tens of kilometres of air — passes its own. Zero is no air in front of anything; a
    /// negative value is taken as zero.
    ///
    /// The sky-view LUT does not read it: a view ray that leaves the scene
    /// travels to the top of the atmosphere whatever a world unit is.
    pub km_per_unit: f32,
}

/// Kilometres in a metre: [`Atmosphere::km_per_unit`] for a scene laid out in
/// the engine's own unit.
pub const KM_PER_METRE: f32 = 0.001;

impl Atmosphere {
    /// A midday sun overhead and a little south, at sea level, normalised so
    /// the sun's illuminance is one in every channel, over a scene in metres.
    ///
    /// The fixture the tests and the render harness build from. A caller who
    /// wants a physical exposure scales [`Self::sun_illuminance`]; the sky's
    /// radiance is linear in it.
    pub const NOON: Self = Self {
        sun_direction: [0.0, 1.0, 0.0],
        sun_illuminance: [1.0, 1.0, 1.0],
        altitude_km: 0.0,
        km_per_unit: KM_PER_METRE,
    };

    /// This atmosphere's viewpoint, in kilometres from the planet's centre.
    #[must_use]
    pub fn view_radius_km(&self) -> f32 {
        (GROUND_RADIUS_KM + self.altitude_km).clamp(GROUND_RADIUS_KM, TOP_RADIUS_KM)
    }

    /// How far from the eye [`AerialView`]'s last checkpoint stands, in
    /// kilometres: [`AERIAL_MAX_DISTANCE`] world units at
    /// [`Self::km_per_unit`], floored at zero.
    ///
    /// `f32::max` rather than a comparison, so a `NaN` scale is no air at all
    /// rather than a LUT of `NaN`s.
    #[must_use]
    pub fn aerial_max_km(&self) -> f32 {
        AERIAL_MAX_DISTANCE * self.km_per_unit.max(0.0)
    }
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
    radiance: Vec<[f32; 3]>,
    /// The sun this was built for, kept so [`Self::radiance`] can turn a world
    /// direction into the LUT's sun-relative coordinates without the caller
    /// having to hold the pair together.
    sun_direction: [f32; 3],
    /// The radiance at the centre of the sun's disc, in linear RGB —
    /// [`Self::sun_disc`], and what [`Self::disc_radiance`] scales by the limb.
    ///
    /// Resolved when the march starts rather than when the disc is read: it is
    /// the sun's illuminance over [`SUN_SOLID_ANGLE`] and
    /// [`SUN_LIMB_MEAN`], reddened by the transmittance along the sun's own
    /// direction, and none of those depend on which way a ray points.
    sun_disc: [f32; 3],
    /// The aerial-perspective LUT marched beside this one — see
    /// [`Self::aerial`].
    aerial: AerialView,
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
    /// reflection pass and the drawn sky agreeing — topic 43
    /// §8 states the decision and `docs/notes/rendering.md` records what it
    /// leaves. The march's own poles are the two polar bands, and the horizon
    /// band is the LUT's azimuthal mean at `y = 0`, so a mirror pointed at the
    /// zenith, the horizon or straight down reflects what the background shows
    /// there and a rougher lobe blends between the three the way
    /// [`crate::sky_prefilter`] already does.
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
fn azimuth_cosine(direction: [f32; 3], sun_direction: [f32; 3]) -> f32 {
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
fn texel_direction(up: f32, side: f32, cosine: f32) -> [f32; 3] {
    let across = side * (1.0 - cosine * cosine).max(0.0).sqrt();
    [side * cosine, up, across]
}

/// Texels across [`AerialView`] — the azimuth away from the sun, through the
/// sky-view LUT's own [`sky_view_cosine_of`].
///
/// Hillaire's froxel volume is 32 on each of its axes and so is this one.
/// `the_aerial_view_has_converged_at_the_shipped_size` prints how far the
/// shipped grid's read misses a direct march; the field is far smoother than
/// the sky's — it is the sky's own first kilometres, with no horizon feature
/// and no aureole sharper than the phase function makes it — so it is coarser
/// than [`SKY_VIEW_WIDTH`] and [`SKY_VIEW_HEIGHT`] on both direction axes.
pub const AERIAL_VIEW_WIDTH: usize = 32;

/// Texels down [`AerialView`] — the direction's `y`, through
/// [`sky_view_up_of`]. See [`AERIAL_VIEW_WIDTH`].
pub const AERIAL_VIEW_HEIGHT: usize = 32;

/// Checkpoints along each of [`AerialView`]'s rays, spaced linearly out to
/// [`AERIAL_MAX_DISTANCE`].
///
/// **Linear, as Hillaire's are**, and not the local froxel column's
/// exponential split: that split exists to spend resolution near the eye,
/// where a lamp's glow changes fastest, and the air's extinction is nearly
/// constant over any distance a scene spans — its scale heights are
/// kilometres. Checkpoint `k` is the air from the eye to
/// `(k + 1) / AERIAL_VIEW_SLICES` of the way out, so the eye itself is the one
/// point that needs no texel: it is
/// the identity, no in-scatter and full transmittance, and a read between the
/// eye and the first checkpoint blends towards it rather than charging a
/// surface at the eye for half a slice of air.
pub const AERIAL_VIEW_SLICES: usize = 32;

/// How far from the eye [`AerialView`] reaches, in **world units**.
///
/// `crate::light::CLUSTER_FAR`, the far end the local froxel column already
/// stops at, so the two volumes end at one number. A surface past it takes the
/// last checkpoint's value and is under-fogged there, which is the column's own
/// behaviour at the same distance. The kilometres this is depends on
/// [`Atmosphere::km_per_unit`] — see [`Atmosphere::aerial_max_km`].
pub const AERIAL_MAX_DISTANCE: f32 = crate::light::CLUSTER_FAR;

/// Bytes one checkpoint of [`AerialView::rows`] occupies: a `float4`.
pub const AERIAL_VIEW_ROW_BYTES: usize = 16;

/// The length of [`AerialView::rows`], and the size of the buffer
/// `crcbl_render::sky_pass` binds for it.
pub const AERIAL_VIEW_BUFFER_BYTES: usize =
    AERIAL_VIEW_WIDTH * AERIAL_VIEW_HEIGHT * AERIAL_VIEW_SLICES * AERIAL_VIEW_ROW_BYTES;

/// Checkpoints in one row of [`AerialView`]: every column's every slice.
const AERIAL_ROW_ENTRIES: usize = AERIAL_VIEW_WIDTH * AERIAL_VIEW_SLICES;

/// Where along one of [`AerialView`]'s direction axes of `texels` texels the
/// texel at `index` sits: **on the ends**, so the first texel is `0` and the
/// last is `1`.
///
/// **Not [`axis_value`]'s centres**, and the sweep is why. The sky-view LUT's
/// two maps put `0` and `1` at the poles and at the sun's own azimuth and its
/// opposite, and a centred texel stands half a texel in from each — so a read
/// of the zenith or of the anti-solar horizon clamps to a texel that is a
/// different ray. At this LUT's size the top row is ~20° off the zenith, and
/// the air's in-scatter is the phase function's shape, so the read there was a
/// quarter off a direct march where the sky-view LUT's finer grid makes the
/// same clamp a few per cent. On the ends, every direction there is lies
/// between two texels and the read blends rather than clamps.
fn aerial_axis_value(index: usize, texels: usize) -> f32 {
    index as f32 / (texels - 1) as f32
}

/// [`axis_taps`] for [`aerial_axis_value`]'s texels: the two texels and the
/// weight between them, for `value` in `[0, 1]`, with texel `i` at
/// `i / (texels − 1)`.
fn aerial_axis_taps(value: f32, texels: usize) -> (usize, usize, f32) {
    let scaled = value.clamp(0.0, 1.0) * (texels - 1) as f32;
    let low = scaled.floor().clamp(0.0, (texels - 1) as f32);
    let high = (low + 1.0).min((texels - 1) as f32);
    (low as usize, high as usize, (scaled - low).clamp(0.0, 1.0))
}

/// The aerial-perspective LUT: the air between the eye and a surface, for one
/// sun, as Hillaire's `float4(in-scatter, mean transmittance)`.
///
/// Built beside the [`SkyView`] it belongs to — see [`SkyView::aerial`] —
/// uploaded by `crcbl_render::sky_pass` as the `float4` storage buffer
/// [`Self::rows`] lays out, and read by `shaders/volumetric_composite.slang`
/// with the trilinear blend [`Self::sample`] spells, so a surface at distance
/// `d` along `direction` composes as `scene * a + rgb`.
///
/// **The transmittance is the mean of the three channels**, which is
/// Hillaire's own compromise and worth saying rather than inheriting: it loses
/// chromatic extinction — the reddening of a far surface under a low sun —
/// where the chromatic in-scatter keeps the blue haze, which is what dominates
/// at scene scale. It is also what lets the composite fold this into the local
/// fog's `scene * a + rgb` with one arithmetic.
#[derive(Clone, Debug, PartialEq)]
pub struct AerialView {
    /// `[(row * AERIAL_VIEW_WIDTH + column) * AERIAL_VIEW_SLICES + slice]`:
    /// the in-scattered radiance in `0..3` and the mean transmittance in `3`.
    ///
    /// Row slowest and slice fastest, which is the order a striped march
    /// produces them in: [`SkyViewBuild`] appends whole rows, and a whole row
    /// is every column's every checkpoint.
    entries: Vec<[f32; 4]>,
    /// The sun this was built for, for [`Self::along`]'s azimuth.
    sun_direction: [f32; 3],
}

impl AerialView {
    /// The checkpoint at `(column, row, slice)`: the air from the eye to
    /// `(slice + 1) / AERIAL_VIEW_SLICES` of [`AERIAL_MAX_DISTANCE`] along
    /// that texel's ray.
    ///
    /// # Panics
    ///
    /// If any index is outside the LUT.
    #[must_use]
    pub fn entry(&self, column: usize, row: usize, slice: usize) -> [f32; 4] {
        assert!(
            column < AERIAL_VIEW_WIDTH && row < AERIAL_VIEW_HEIGHT && slice < AERIAL_VIEW_SLICES,
            "({column}, {row}, {slice}) is outside a \
             {AERIAL_VIEW_WIDTH}x{AERIAL_VIEW_HEIGHT}x{AERIAL_VIEW_SLICES} LUT"
        );
        self.entries[(row * AERIAL_VIEW_WIDTH + column) * AERIAL_VIEW_SLICES + slice]
    }

    /// The two direction axes' clamped bilinear blend at one slice — or the
    /// eye's identity when `slice` is the one before the first.
    fn bilinear(
        &self,
        columns: (usize, usize, f32),
        rows: (usize, usize, f32),
        slice: Option<usize>,
    ) -> [f32; 4] {
        let Some(slice) = slice else {
            return [0.0, 0.0, 0.0, 1.0];
        };
        let (x0, x1, fx) = columns;
        let (y0, y1, fy) = rows;
        let mut out = [0.0f32; 4];
        for (lane, slot) in out.iter_mut().enumerate() {
            let top =
                self.entry(x0, y0, slice)[lane] * (1.0 - fx) + self.entry(x1, y0, slice)[lane] * fx;
            let bottom =
                self.entry(x0, y1, slice)[lane] * (1.0 - fx) + self.entry(x1, y1, slice)[lane] * fx;
            *slot = top * (1.0 - fy) + bottom * fy;
        }
        out
    }

    /// The LUT read trilinearly at a direction's `y`, an azimuth cosine and a
    /// distance in world units, the way `volumetric_composite.slang`'s
    /// `aerial_at` reads it.
    ///
    /// The two direction axes are [`SkyView::sample`]'s maps, with the texels
    /// on the ends of each axis — `aerial_axis_value` says why. The distance
    /// axis puts checkpoint `k` at `k + 1` slices out and the eye at zero, so a
    /// read inside the first slice blends from the identity and a read at
    /// [`AERIAL_MAX_DISTANCE`] or past it is the last checkpoint exactly. **Spelled out rather than asked of a sampler** for
    /// [`SkyView::rows`]' reason: a hardware filter's weights are
    /// fixed-function arithmetic four rasterisers compute independently.
    #[must_use]
    pub fn sample(&self, up: f32, azimuth_cosine: f32, distance: f32) -> [f32; 4] {
        let columns = aerial_axis_taps(sky_view_u_of(azimuth_cosine), AERIAL_VIEW_WIDTH);
        let rows = aerial_axis_taps(sky_view_v_of(up), AERIAL_VIEW_HEIGHT);
        let depth = (distance / AERIAL_MAX_DISTANCE).clamp(0.0, 1.0) * AERIAL_VIEW_SLICES as f32;
        let slice = depth.floor().min((AERIAL_VIEW_SLICES - 1) as f32);
        let fz = (depth - slice).clamp(0.0, 1.0);
        let slice = slice as usize;
        let near = self.bilinear(columns, rows, slice.checked_sub(1));
        let far = self.bilinear(columns, rows, Some(slice));
        let mut out = [0.0f32; 4];
        for (lane, slot) in out.iter_mut().enumerate() {
            *slot = near[lane] * (1.0 - fz) + far[lane] * fz;
        }
        out
    }

    /// The air along a world `direction` out to `distance` world units:
    /// [`Self::sample`] at the direction's own `y` and its azimuth from the
    /// sun, the way [`SkyView::radiance`] reads its LUT.
    ///
    /// `direction` should be unit length.
    #[must_use]
    pub fn along(&self, direction: [f32; 3], distance: f32) -> [f32; 4] {
        self.sample(
            direction[1],
            azimuth_cosine(direction, self.sun_direction),
            distance,
        )
    }

    /// What `volumetric_composite.slang` makes of a surface of radiance
    /// `scene` at `distance` along `direction`: `scene * a + rgb`, in that
    /// order, before the local fog is composed over it.
    #[must_use]
    pub fn composite(&self, scene: [f32; 3], direction: [f32; 3], distance: f32) -> [f32; 3] {
        let air = self.along(direction, distance);
        let mut out = [0.0f32; 3];
        for (channel, slot) in out.iter_mut().enumerate() {
            *slot = scene[channel] * air[3] + air[channel];
        }
        out
    }

    /// The LUT as the bytes `volumetric_composite.slang` reads it out of: one
    /// `float4` per checkpoint, in [`Self::entry`]'s order.
    ///
    /// A storage buffer rather than a 3D image for [`SkyView::rows`]' reasons,
    /// and a third one of its own: the renderer has no 3D image anywhere, and
    /// this would be the first on four backends.
    #[must_use]
    pub fn rows(&self) -> Vec<u8> {
        let mut rows = Vec::with_capacity(AERIAL_VIEW_BUFFER_BYTES);
        for entry in &self.entries {
            for lane in entry {
                rows.extend_from_slice(&lane.to_le_bytes());
            }
        }
        rows
    }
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
    sun_side: f32,
    /// The sun's vertical component, on [`Self::sun_side`]'s terms.
    sun_up: f32,
    /// The viewpoint's radius from the planet's centre, on [`Self::sun_side`]'s
    /// terms.
    view_radius: f32,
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
    fn march_aerial_rows(&mut self, until: usize) {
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

/// One view ray's scattered radiance, for a sun of unit illuminance.
///
/// `radius_km` is where the ray starts, `direction` is where it points in the
/// LUT's frame — the sun's azimuth along `+x`, up along `+y` — and `sun_side`
/// and `sun_up` are that same sun's horizontal and vertical components.
/// `sun_cosine` is the scattering cosine between the two, which the caller has
/// already formed, and `steps` is how finely the ray is cut — [`SKY_VIEW_STEPS`]
/// everywhere but in the test that measures what a finer march would move.
fn march(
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
/// of what makes [`AerialView`] the sky's own air rather than a second model of
/// it: [`march`] cuts a ray to the top of the atmosphere quadratically and
/// keeps only the end, and this cuts a ray of a scene's length linearly and
/// keeps every checkpoint. Linearly for [`AERIAL_VIEW_SLICES`]' reason.
///
/// **The ray does not stop at the ground.** A scene's floor is its own
/// geometry, not the idealised sphere's, and a surface a few kilometres off
/// along a direction that dips below the horizon is still in front of the eye
/// with air between them — so a sample under the sphere is taken at the
/// ground's own density, which is what [`ViewRay::integrate`]'s clamp of the
/// sample radius already does.
fn march_checkpoints(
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
struct ViewRay {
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
    fn new(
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

// ---------------------------------------------------------------------------
// RUNTIME PATH ENDS
//
// Below this marker is the cook, which may use whatever arithmetic it likes:
// its output is a committed artifact compared as bytes, not a colour computed
// four times. `crate::dfg`'s header carries the general form of that argument.
// ---------------------------------------------------------------------------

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
/// The runtime pair above is `f32` and goes through
/// [`crate::fog::exp_neg`] because it reaches a colour. These do not: the cook
/// sums thousands of terms into one accumulator and rounds once, so it wants
/// the wider type and the platform's own `exp`.
/// `the_two_precisions_agree_about_the_densities` holds them together.
fn densities(height_km: f64) -> (f64, f64, f64) {
    let rayleigh = (-height_km / f64::from(RAYLEIGH_SCALE_HEIGHT_KM)).exp();
    let mie = (-height_km / f64::from(MIE_SCALE_HEIGHT_KM)).exp();
    let ozone = (1.0
        - (height_km - f64::from(OZONE_PEAK_HEIGHT_KM)).abs() / f64::from(OZONE_HALF_WIDTH_KM))
    .clamp(0.0, 1.0);
    (rayleigh, mie, ozone)
}

/// Extinction and the two scattering coefficients at `height_km`, in `f64`.
fn medium(height_km: f64) -> ([f64; 3], [f64; 3], f64) {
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
fn distance_to_top(radius_km: f64, cos_zenith: f64) -> f64 {
    let top = f64::from(TOP_RADIUS_KM);
    let discriminant = radius_km * radius_km * (cos_zenith * cos_zenith - 1.0) + top * top;
    (-radius_km * cos_zenith + discriminant.max(0.0).sqrt()).max(0.0)
}

/// Whether a ray leaving `radius_km` at `cos_zenith` meets the planet, in
/// `f64`.
fn hits_the_ground(radius_km: f64, cos_zenith: f64) -> bool {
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
/// [`sample_transmittance`]'s arithmetic against a `&[[f32; 3]]` rather than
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A sun ten degrees above the horizon, which is where an atmosphere stops
    /// looking like a gradient: the direction is exact rather than rounded from
    /// an angle, so no test here depends on a `sin` of its own.
    const LOW_SUN: Atmosphere = Atmosphere {
        sun_direction: [0.984_807_7, 0.173_648_18, 0.0],
        sun_illuminance: [1.0, 1.0, 1.0],
        altitude_km: 0.0,
        km_per_unit: KM_PER_METRE,
    };

    /// The optical depth of a **vertical** ray from the ground, in closed form.
    ///
    /// The one geometry the spherical integral collapses for: the ray is
    /// radial, so height and path length are the same variable and each species
    /// integrates exactly — `σ·H·(1 − e^{−100/H})` for the two exponentials and
    /// `σ·OZONE_HALF_WIDTH_KM` for the tent, whose area is its half-width times
    /// its unit peak. This is the independent oracle
    /// [`transmittance_at`] is checked against; nothing in the module computes
    /// it.
    fn vertical_optical_depth(channel: usize) -> f64 {
        let top = f64::from(TOP_RADIUS_KM - GROUND_RADIUS_KM);
        let column = |scale: f64| scale * (1.0 - (-top / scale).exp());
        f64::from(RAYLEIGH_SCATTERING_PER_KM[channel]) * column(f64::from(RAYLEIGH_SCALE_HEIGHT_KM))
            + f64::from(MIE_EXTINCTION_PER_KM) * column(f64::from(MIE_SCALE_HEIGHT_KM))
            + f64::from(OZONE_ABSORPTION_PER_KM[channel]) * f64::from(OZONE_HALF_WIDTH_KM)
    }

    /// The same for a vertical ray starting `height_km` up: each exponential
    /// column is scaled by its own density there and the tent keeps whatever of
    /// its area is above the start.
    fn vertical_optical_depth_from(channel: usize, height_km: f64) -> f64 {
        let top = f64::from(TOP_RADIUS_KM - GROUND_RADIUS_KM);
        let column = |scale: f64| scale * ((-height_km / scale).exp() - (-top / scale).exp());
        let peak = f64::from(OZONE_PEAK_HEIGHT_KM);
        let half = f64::from(OZONE_HALF_WIDTH_KM);
        // The tent's area above `height_km`: whole below its foot, the two
        // triangles' remainder inside it, nothing above its far foot.
        let tail = |from: f64| {
            if from <= peak - half {
                half
            } else if from <= peak {
                // The whole falling side, plus what is left of the rising one
                // above `from`.
                let rising = peak - from;
                half * 0.5 + rising - rising * rising / (2.0 * half)
            } else if from <= peak + half {
                let falling = peak + half - from;
                falling * falling / (2.0 * half)
            } else {
                0.0
            }
        };
        f64::from(RAYLEIGH_SCATTERING_PER_KM[channel]) * column(f64::from(RAYLEIGH_SCALE_HEIGHT_KM))
            + f64::from(MIE_EXTINCTION_PER_KM) * column(f64::from(MIE_SCALE_HEIGHT_KM))
            + f64::from(OZONE_ABSORPTION_PER_KM[channel]) * tail(height_km)
    }

    /// The share of `reference` that `value` misses it by.
    fn relative(value: f64, reference: f64) -> f64 {
        (value - reference).abs() / reference.abs().max(f64::MIN_POSITIVE)
    }

    /// The integrator against the closed form a vertical ray has, at the ground
    /// and at four heights up the ozone layer.
    ///
    /// **This is the module's only claim about the physics that does not come
    /// out of the module**, so it is the one that would catch a mistyped
    /// coefficient, a scale height swapped between species, or an ozone tent
    /// with the wrong area. The tolerance is the march's own quadrature error
    /// at [`TRANSMITTANCE_STEPS`] and is measured rather than chosen — the test
    /// prints what it actually reaches.
    ///
    /// It has already caught one thing, in the oracle rather than in the
    /// module: an ozone tail that integrated the tent's rising side the wrong
    /// way round read 0.32 % out here, which is what a real coefficient slip
    /// would look like.
    #[test]
    fn the_vertical_transmittance_matches_its_closed_form() {
        let mut worst = 0.0f64;
        for height in [0.0f64, 5.0, 12.0, 25.0, 40.0] {
            let marched = transmittance_at(f64::from(GROUND_RADIUS_KM) + height, 1.0);
            for (channel, value) in marched.into_iter().enumerate() {
                let expected = (-vertical_optical_depth_from(channel, height)).exp();
                let miss = relative(value, expected);
                worst = worst.max(miss);
                assert!(
                    miss <= MAX_VERTICAL_ERROR,
                    "at {height} km the integrator transmits {value} in channel {channel} where \
                     the closed form gives {expected}, a miss of {miss}"
                );
            }
        }
        // The ground row, spelled against the simpler closed form as well, so
        // the height-dependent one above cannot be wrong in the same way.
        for channel in 0..3 {
            let expected = (-vertical_optical_depth(channel)).exp();
            let marched = transmittance_at(f64::from(GROUND_RADIUS_KM), 1.0)[channel];
            assert!(relative(marched, expected) <= MAX_VERTICAL_ERROR);
        }
        eprintln!(
            "crcbl-shaders atmosphere: the vertical march tracks its closed form to {:.4}% at \
             worst over five heights and three channels",
            worst * 100.0
        );
    }

    /// The largest share of the closed form the marched vertical transmittance
    /// may miss it by.
    ///
    /// Twice what `the_vertical_transmittance_matches_its_closed_form` prints,
    /// which is the march's quadrature error at [`TRANSMITTANCE_STEPS`] and
    /// nothing else — the closed form is exact.
    const MAX_VERTICAL_ERROR: f64 = 2.0e-4;

    /// Doubling [`TRANSMITTANCE_STEPS`] moves the table by less than the
    /// tolerance `cook-atmosphere --check` compares within.
    ///
    /// The claim the step count rests on: a finer march would not produce a
    /// different table, so the committed one is the converged one.
    #[test]
    fn the_transmittance_integrator_has_converged() {
        let mut worst = 0.0f64;
        for (radius, cosine) in [
            (f64::from(GROUND_RADIUS_KM), 1.0),
            (f64::from(GROUND_RADIUS_KM), 0.1),
            (f64::from(GROUND_RADIUS_KM), 0.0),
            (f64::from(GROUND_RADIUS_KM) + 20.0, 0.3),
            (f64::from(GROUND_RADIUS_KM) + 60.0, -0.1),
        ] {
            let coarse = transmittance_at(radius, cosine);
            let fine = fine_transmittance_at(radius, cosine, TRANSMITTANCE_STEPS * 8);
            for channel in 0..3 {
                worst = worst.max((coarse[channel] - fine[channel]).abs());
            }
        }
        assert!(
            worst <= 5.0e-4,
            "eight times the steps moves the transmittance by {worst}, so \
             TRANSMITTANCE_STEPS is not where this integrator has converged"
        );
        eprintln!(
            "crcbl-shaders atmosphere: eight times the transmittance steps moves a value by \
             {worst:.2e} at worst"
        );
    }

    /// [`transmittance_at`] at an arbitrary step count, for the convergence
    /// test alone — the shipped function pins the count so the table has one
    /// definition.
    fn fine_transmittance_at(radius_km: f64, cos_zenith: f64, steps: usize) -> [f64; 3] {
        if hits_the_ground(radius_km, cos_zenith) {
            return [0.0; 3];
        }
        let end = distance_to_top(radius_km, cos_zenith);
        let step = end / steps as f64;
        let ground = f64::from(GROUND_RADIUS_KM);
        let mut depth = [0.0f64; 3];
        for slice in 0..steps {
            let distance = (slice as f64 + 0.5) * step;
            let sample_radius = (radius_km * radius_km
                + distance * distance
                + 2.0 * radius_km * distance * cos_zenith)
                .max(ground * ground)
                .sqrt();
            let (extinction, _, _) = medium(sample_radius - ground);
            for channel in 0..3 {
                depth[channel] += extinction[channel] * step;
            }
        }
        [(-depth[0]).exp(), (-depth[1]).exp(), (-depth[2]).exp()]
    }

    /// The committed table is what [`transmittance_at`] produces, spot-checked
    /// on the four corners and the middle.
    ///
    /// The whole table is `cook-atmosphere --check`'s job; this is what fails
    /// in `cargo test` when somebody edits a coefficient and does not re-cook.
    #[test]
    fn the_committed_transmittance_is_what_the_integrator_produces() {
        for (zenith, altitude) in [
            (0usize, 0usize),
            (TRANSMITTANCE_WIDTH - 1, 0),
            (0, TRANSMITTANCE_HEIGHT - 1),
            (TRANSMITTANCE_WIDTH - 1, TRANSMITTANCE_HEIGHT - 1),
            (TRANSMITTANCE_WIDTH / 2, TRANSMITTANCE_HEIGHT / 2),
        ] {
            let (radius, cosine) = transmittance_params(
                axis_value(zenith, TRANSMITTANCE_WIDTH),
                axis_value(altitude, TRANSMITTANCE_HEIGHT),
            );
            let fresh = transmittance_at(f64::from(radius), f64::from(cosine));
            let committed = transmittance_entry(zenith, altitude);
            for channel in 0..3 {
                assert!(
                    (f64::from(committed[channel]) - fresh[channel]).abs() <= 1.0e-6,
                    "tables/atmosphere.bin holds {} at ({zenith}, {altitude}) channel {channel} \
                     where the integrator produces {} — regenerate with `cargo run -p \
                     crcbl-shaders --example cook-atmosphere`",
                    committed[channel],
                    fresh[channel]
                );
            }
        }
    }

    /// [`transmittance_uv`] and [`transmittance_params`] are each other's
    /// inverse.
    ///
    /// The mapping is Bruneton's and it is written twice — once forward for the
    /// read, once back for the cook — so a table baked on one and read on the
    /// other would be smoothly and invisibly wrong.
    #[test]
    fn the_transmittance_mapping_round_trips() {
        let mut worst = 0.0f32;
        for altitude in 0..TRANSMITTANCE_HEIGHT {
            let v = axis_value(altitude, TRANSMITTANCE_HEIGHT);
            for zenith in 0..TRANSMITTANCE_WIDTH {
                let u = axis_value(zenith, TRANSMITTANCE_WIDTH);
                let (radius, cosine) = transmittance_params(u, v);
                let [back_u, back_v] = transmittance_uv(radius, cosine);
                worst = worst.max((back_u - u).abs()).max((back_v - v).abs());
            }
        }
        assert!(
            worst <= 1.0e-4,
            "the transmittance mapping loses {worst} of a texel round-tripping"
        );
    }

    /// The multiple-scattering table is a small, positive fraction of the sun's
    /// own illuminance, and it grows with the sun's elevation.
    ///
    /// The structural claims a mis-normalised cook fails: an earlier draft
    /// summed the sphere without the isotropic phase and produced entries in
    /// the thousands, which is what this floor and ceiling are shaped against.
    #[test]
    fn the_multiscatter_table_is_a_small_share_of_the_sun() {
        let ground = 0;
        let overhead = multiscatter_entry(MULTISCATTER_SIZE - 1, ground);
        let below = multiscatter_entry(0, ground);
        for channel in 0..3 {
            assert!(
                overhead[channel] > 0.0 && overhead[channel] < 1.0,
                "the multiple-scattering term under an overhead sun is {} in channel {channel}, \
                 which is not a share of the sun's illuminance",
                overhead[channel]
            );
            assert!(
                below[channel] < overhead[channel],
                "channel {channel} scatters {} with the sun below the horizon and {} with it \
                 overhead",
                below[channel],
                overhead[channel]
            );
        }
        // Blue over red, for the reason the sky is blue at all.
        assert!(overhead[2] > overhead[0]);
    }

    /// The `f64` cook and the `f32` runtime agree about the medium.
    ///
    /// Two spellings of one profile, which is what
    /// [`crate::sky_prefilter`]'s `blend` is to [`crate::sky::smoothstep`]: the
    /// wider one because the cook sums thousands of terms, the narrower one
    /// because it reaches a colour.
    #[test]
    fn the_two_precisions_agree_about_the_densities() {
        let mut worst = 0.0f64;
        for step in 0..=200u32 {
            let height = f64::from(step) * 0.5;
            let (rayleigh, mie, ozone) = densities(height);
            let narrow = (
                f64::from(rayleigh_density(height as f32)),
                f64::from(mie_density(height as f32)),
                f64::from(ozone_density(height as f32)),
            );
            for (wide, narrow) in [(rayleigh, narrow.0), (mie, narrow.1), (ozone, narrow.2)] {
                worst = worst.max((wide - narrow).abs());
            }
        }
        assert!(
            worst <= 1.0e-6,
            "the two precisions disagree about a density by {worst}"
        );
    }

    /// The sky-view LUT's two coordinate maps are each other's inverse, and
    /// each is monotone.
    #[test]
    fn the_sky_view_maps_round_trip_and_stay_monotone() {
        let mut previous_up = f32::NEG_INFINITY;
        let mut previous_cosine = f32::INFINITY;
        for step in 0..=1000u32 {
            let t = f32::from(u16::try_from(step).expect("a thousand")) / 1000.0;
            let up = sky_view_up_of(t);
            assert!(up >= previous_up, "the row map fell at {t}");
            previous_up = up;
            assert!(
                (sky_view_v_of(up) - t).abs() <= 1.0e-4,
                "the row map at {t}"
            );

            let cosine = sky_view_cosine_of(t);
            assert!(cosine <= previous_cosine, "the column map rose at {t}");
            previous_cosine = cosine;
            assert!(
                (sky_view_u_of(cosine) - t).abs() <= 1.0e-4,
                "the column map at {t}"
            );
        }
        // The two ends are exact, so the poles and the sun's own azimuth are
        // read from the texels that stand for them rather than beside them.
        assert_eq!(sky_view_up_of(0.0), -1.0);
        assert_eq!(sky_view_up_of(0.5), 0.0);
        assert_eq!(sky_view_up_of(1.0), 1.0);
        assert_eq!(sky_view_cosine_of(0.0), 1.0);
        assert_eq!(sky_view_cosine_of(1.0), -1.0);
    }

    /// Two builds from one [`Atmosphere`] produce the same bytes.
    ///
    /// The property the whole restriction on this module's arithmetic exists
    /// for: the LUT is uploaded rather than computed on the device, so a
    /// machine that produced different bytes would put a different sky on that
    /// backend and no golden could hold both.
    #[test]
    fn the_lut_is_bit_identical_across_two_builds() {
        let first = SkyView::build(&LOW_SUN);
        let second = SkyView::build(&LOW_SUN);
        assert_eq!(
            first.rows(),
            second.rows(),
            "two builds of one atmosphere disagree, so something in the march is not a function \
             of its inputs alone"
        );
        // And the two builds are not both empty, which is the way a comparison
        // like this passes for the wrong reason.
        assert!(
            first.rows().iter().any(|byte| *byte != 0),
            "the LUT is all zeroes, so the equality above says nothing"
        );
        // The aerial LUT is uploaded on the same terms, so it owes the same.
        assert_eq!(
            first.aerial().rows(),
            second.aerial().rows(),
            "two builds of one atmosphere disagree about the air in front of the scene"
        );
        assert!(
            first.aerial().rows().iter().any(|byte| *byte != 0),
            "the aerial LUT is all zeroes, so the equality above says nothing"
        );
    }

    /// A build marched in stripes is the build marched in one call.
    ///
    /// **What the amortisation rests on.** `crcbl_render::forward` shows the
    /// LUT it last finished while a [`SkyViewBuild`] catches up with a sun that
    /// moved, and that is only a stale sky rather than a wrong one if stopping
    /// between two rows changes nothing about the rows either side. Three
    /// stripe widths: one row at a time, seven — which divides neither
    /// [`SKY_VIEW_HEIGHT`] nor [`SKY_VIEW_BUILD_ROWS`], so the last stripe is
    /// short and every stripe after the first starts at an odd row — and the
    /// whole LUT in one step.
    #[test]
    fn a_striped_build_is_the_one_shot_build() {
        let one_shot = SkyView::build(&LOW_SUN);
        let whole = one_shot.rows();
        let whole_aerial = one_shot.aerial().rows();
        assert!(
            whole.iter().any(|byte| *byte != 0) && whole_aerial.iter().any(|byte| *byte != 0),
            "a reference LUT is all zeroes, so the equalities below say nothing"
        );
        for stripe in [1usize, 7, SKY_VIEW_HEIGHT] {
            let mut build = SkyViewBuild::start(&LOW_SUN);
            let mut steps = 0usize;
            while !build.step(stripe) {
                steps += 1;
                let rows = (steps * stripe).min(SKY_VIEW_HEIGHT);
                assert_eq!(
                    build.rows_done(),
                    rows,
                    "a {stripe}-row step left the march somewhere other than where it says"
                );
                // The aerial rows keep pace in proportion, which is what lets
                // the two finish on one step.
                assert_eq!(
                    build.aerial_rows_done(),
                    rows * AERIAL_VIEW_HEIGHT / SKY_VIEW_HEIGHT,
                    "a {stripe}-row step left the aerial march out of step with the sky's"
                );
            }
            assert_eq!(
                build.rows_done(),
                SKY_VIEW_HEIGHT,
                "a completed {stripe}-row build has not marched the whole LUT"
            );
            let finished = build.finish();
            assert_eq!(
                finished.rows(),
                whole,
                "a build marched {stripe} rows at a time is not the build marched in one go"
            );
            assert_eq!(
                finished.aerial().rows(),
                whole_aerial,
                "an aerial LUT marched {stripe} sky rows at a time is not the one marched in one go"
            );
        }
    }

    /// Prints what a whole [`SkyView::build`] costs and what one
    /// [`SkyViewBuild::step`] of [`SKY_VIEW_BUILD_ROWS`] costs beside it — both
    /// with the [`AerialView`] in them — and the aerial LUT's own share, its
    /// upload's encode, and how many steps a sun that moved waits for both:
    ///
    /// ```text
    /// cargo test -p crcbl-shaders --release --lib -- --ignored --nocapture \
    ///     --exact atmosphere::tests::the_amortised_step_is_a_fraction_of_the_whole_build
    /// ```
    ///
    /// `#[ignore]` because it is a measurement and not a check: a wall clock on
    /// a shared machine is not something to fail a build on. It is what the
    /// numbers in topic 43 §8 and the `CHANGELOG`
    /// entry come from, so it is here rather than in a scratch file. Medians of
    /// three, and `--release` because a debug march is not the one that ships.
    #[test]
    #[ignore = "measures wall time rather than checking anything"]
    fn the_amortised_step_is_a_fraction_of_the_whole_build() {
        use std::time::Instant;

        let median = |mut runs: Vec<f64>| -> f64 {
            runs.sort_by(f64::total_cmp);
            runs[runs.len() / 2]
        };
        let runs = 3;
        let whole = median(
            (0..runs)
                .map(|_| {
                    let at = Instant::now();
                    let built = SkyView::build(&LOW_SUN);
                    let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                    // Read the LUT back so no optimiser can decide the march
                    // was not worth doing.
                    assert!(built.entry(0, SKY_VIEW_HEIGHT - 1)[0] >= 0.0);
                    elapsed
                })
                .collect(),
        );
        let stripe = median(
            (0..runs)
                .map(|_| {
                    let mut build = SkyViewBuild::start(&LOW_SUN);
                    let at = Instant::now();
                    build.step(SKY_VIEW_BUILD_ROWS);
                    let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                    assert_eq!(build.rows_done(), SKY_VIEW_BUILD_ROWS);
                    elapsed
                })
                .collect(),
        );
        // What a frame under a *static* sun used to pay: both projections were
        // taken from the presented LUT every frame until they were cached
        // beside it.
        let built = SkyView::build(&LOW_SUN);
        let projections = median(
            (0..runs)
                .map(|_| {
                    let at = Instant::now();
                    let gradient = built.gradient_fit();
                    let probe = built.irradiance();
                    let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                    assert!(gradient.horizon[0] >= 0.0 && probe.sh_r[3] >= 0.0);
                    elapsed
                })
                .collect(),
        );
        // The one host cost left in a frame whose sun has not moved: the LUT
        // still has to reach that frame's own ring slot.
        let encode = median(
            (0..runs)
                .map(|_| {
                    let at = Instant::now();
                    let rows = built.rows();
                    let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                    assert_eq!(rows.len(), SKY_VIEW_BUFFER_BYTES);
                    elapsed
                })
                .collect(),
        );
        // The aerial LUT's own share of the whole march, timed alone: the
        // sky's rows and the aerial rows are two loops of one step, so either
        // one can be run without the other on a fresh build.
        let aerial = median(
            (0..runs)
                .map(|_| {
                    let mut build = SkyViewBuild::start(&LOW_SUN);
                    let at = Instant::now();
                    build.march_aerial_rows(AERIAL_VIEW_HEIGHT);
                    let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                    assert_eq!(build.aerial_rows_done(), AERIAL_VIEW_HEIGHT);
                    elapsed
                })
                .collect(),
        );
        // And its per-frame upload encode, on `rows`' terms above.
        let aerial_encode = median(
            (0..runs)
                .map(|_| {
                    let at = Instant::now();
                    let rows = built.aerial().rows();
                    let elapsed = at.elapsed().as_secs_f64() * 1.0e3;
                    assert_eq!(rows.len(), AERIAL_VIEW_BUFFER_BYTES);
                    elapsed
                })
                .collect(),
        );
        // How many frames a sun that moved and then stopped waits for both
        // LUTs: `crcbl_render::forward` takes one step per frame.
        let mut build = SkyViewBuild::start(&LOW_SUN);
        let mut lag = 1;
        while !build.step(SKY_VIEW_BUILD_ROWS) {
            lag += 1;
        }
        println!(
            "SkyView::build {whole:.2} ms (of which the AerialView alone {aerial:.2} ms), one \
             {SKY_VIEW_BUILD_ROWS}-row step {stripe:.3} ms, gradient_fit + irradiance \
             {projections:.3} ms, rows {encode:.3} ms, aerial rows {aerial_encode:.3} ms, a moved \
             sun is fully marched after {lag} steps"
        );
    }

    /// Nothing between the runtime path's two markers calls a transcendental.
    ///
    /// **The guard the module's whole shape rests on.** A `sin`, an `exp` or a
    /// `powf` added to [`SkyView::build`]'s reach would compile, would look
    /// right, and would put a different sky on macOS than on Linux — which no
    /// test comparing one machine against itself can see. So this reads the
    /// source between the markers instead.
    #[test]
    fn the_runtime_path_calls_no_transcendental() {
        let source = include_str!("atmosphere.rs");
        let body = source
            .split_once("// RUNTIME PATH BEGINS")
            .expect("this file marks where the runtime path starts")
            .1
            .split_once("// RUNTIME PATH ENDS")
            .expect("this file marks where the runtime path ends")
            .0;
        // Every `f32`/`f64` method IEEE-754 does not pin down, plus the free
        // functions a caller might reach for instead.
        for banned in [
            ".exp(",
            ".exp2(",
            ".exp_m1(",
            ".ln(",
            ".log(",
            ".log2(",
            ".log10(",
            ".powf(",
            ".powi(",
            ".sin(",
            ".cos(",
            ".tan(",
            ".asin(",
            ".acos(",
            ".atan(",
            ".atan2(",
            ".sinh(",
            ".cosh(",
            ".tanh(",
            ".cbrt(",
            ".hypot(",
            ".to_radians(",
            ".to_degrees(",
        ] {
            assert!(
                !body.contains(banned),
                "the runtime path calls `{banned}`, which no two platforms compute the same way \
                 — build it out of `crate::fog`'s construction instead"
            );
        }
        // And the guard is not vacuous: the region really is the one that
        // marches, and it really does reach the exponential it is allowed.
        assert!(
            body.contains("fn march("),
            "the markers do not enclose the march"
        );
        assert!(
            body.contains("exp_neg(optical_depth)"),
            "the march no longer takes the exponential this module built for it"
        );
    }

    /// A LUT holding one radiance everywhere projects to `π` times it, with no
    /// directional band.
    ///
    /// The check on [`SkyView::irradiance`]'s **quadrature weights** alone,
    /// separated from the sky: a constant environment of radiance `L` reaches a
    /// surface as `πL` whichever way it faces, so this fails if the tangent
    /// half-angle nodes, their `dφ`, or the band's `dy` are wrong — and it
    /// cannot be rescued by the field being smooth.
    #[test]
    fn a_uniform_lut_projects_to_pi_times_its_radiance() {
        let uniform = SkyView {
            radiance: vec![[0.25, 0.5, 1.0]; SKY_VIEW_WIDTH * SKY_VIEW_HEIGHT],
            sun_direction: LOW_SUN.sun_direction,
            // No disc: this is a claim about the quadrature weights, and a sun
            // in the field would be a second thing the projection is reading.
            sun_disc: [0.0; 3],
            // The projection never reads the air in front of the scene.
            aerial: AerialView {
                entries: Vec::new(),
                sun_direction: LOW_SUN.sun_direction,
            },
        };
        let probe = uniform.irradiance();
        let mut worst = 0.0f32;
        for (band, radiance) in [(probe.sh_r, 0.25f32), (probe.sh_g, 0.5), (probe.sh_b, 1.0)] {
            let expected = core::f32::consts::PI * radiance;
            worst = worst.max((band[3] - expected).abs() / expected);
            for linear in &band[..3] {
                worst = worst.max(linear.abs() / expected);
            }
            assert!(
                (band[3] - expected).abs() <= expected * MAX_UNIFORM_ERROR,
                "the constant band is {} where a uniform sky of {radiance} gives {expected}",
                band[3]
            );
            for (axis, linear) in band[..3].iter().enumerate() {
                assert!(
                    linear.abs() <= expected * MAX_UNIFORM_ERROR,
                    "a uniform sky left a linear band of {linear} on axis {axis}"
                );
            }
        }
        eprintln!(
            "crcbl-shaders atmosphere: a uniform LUT projects to within {:.2e} of πL over every \
             coefficient",
            worst
        );
    }

    /// The share of `πL` a uniform LUT's projection may miss it by.
    ///
    /// The quadrature's own error and nothing else — the field is constant, so
    /// there is nothing for it to resolve, and the test prints what it reaches.
    const MAX_UNIFORM_ERROR: f32 = 1.5e-4;

    /// The L1 projection against a brute-force integral of the same LUT.
    ///
    /// The oracle is written a different way on purpose: a uniform grid in the
    /// polar and azimuthal **angles**, with the `sin` and `cos` a test is
    /// allowed and the shipped projection is not, in `f64`, at far more samples
    /// than the shipped one takes. So the two share the LUT and nothing else —
    /// not the nodes, not the weights, not the arithmetic.
    ///
    /// The tolerance is a share of the constant band, and it is the quadrature
    /// gap between the two rather than anything about the sky — the test prints
    /// what it reaches over both fixtures and all twelve coefficients.
    #[test]
    fn the_l1_projection_matches_a_brute_force_integral() {
        let mut worst = 0.0f64;
        for atmosphere in [Atmosphere::NOON, LOW_SUN] {
            let sky = SkyView::build(&atmosphere);
            let projected = sky.irradiance();
            let reference = brute_force_irradiance(&sky, 512, 1024);
            let scale = f64::from(projected.sh_b[3]).abs();
            assert!(scale > 0.0, "the fixture's sky is black");
            for (band, oracle) in [
                (projected.sh_r, reference[0]),
                (projected.sh_g, reference[1]),
                (projected.sh_b, reference[2]),
            ] {
                for coefficient in 0..4 {
                    let miss = (f64::from(band[coefficient]) - oracle[coefficient]).abs() / scale;
                    worst = worst.max(miss);
                    assert!(
                        miss <= MAX_PROJECTION_ERROR,
                        "coefficient {coefficient} projects to {} where the brute-force integral \
                         gives {}",
                        band[coefficient],
                        oracle[coefficient]
                    );
                }
            }
        }
        eprintln!(
            "crcbl-shaders atmosphere: the L1 projection tracks a brute-force integral to \
             {:.3}% of the constant band at worst",
            worst * 100.0
        );
    }

    /// The largest share of the constant band [`SkyView::irradiance`] may miss
    /// a brute-force integral of the same LUT by.
    ///
    /// Four times what `the_l1_projection_matches_a_brute_force_integral`
    /// prints, which is the gap between two quadratures of one field and not an
    /// error in either.
    const MAX_PROJECTION_ERROR: f64 = 3.0e-3;

    /// The same integral as [`SkyView::irradiance`], in angles and in `f64`.
    ///
    /// Returns `[channel][coefficient]` in [`GpuProbe`]'s packing — the linear
    /// band in `0..3` and the constant band in `3` — with the same per-sample
    /// weights [`GpuProbe::accumulate`] applies.
    fn brute_force_irradiance(sky: &SkyView, polar: usize, azimuth: usize) -> [[f64; 4]; 3] {
        let project_l0 = f64::from(crate::probe::TRANSFER_L0) / (4.0 * std::f64::consts::PI);
        let project_l1 = 3.0 * f64::from(crate::probe::TRANSFER_L1) / (4.0 * std::f64::consts::PI);
        let flat = (f64::from(sky.sun_direction[0]) * f64::from(sky.sun_direction[0])
            + f64::from(sky.sun_direction[2]) * f64::from(sky.sun_direction[2]))
        .sqrt();
        let towards = if flat > 0.0 {
            [
                f64::from(sky.sun_direction[0]) / flat,
                f64::from(sky.sun_direction[2]) / flat,
            ]
        } else {
            [1.0, 0.0]
        };
        let across = [towards[1], -towards[0]];

        let mut out = [[0.0f64; 4]; 3];
        let band = 2.0 / polar as f64;
        let turn = std::f64::consts::TAU / azimuth as f64;
        for row in 0..polar {
            let up = -1.0 + (row as f64 + 0.5) * band;
            let side = (1.0 - up * up).max(0.0).sqrt();
            for column in 0..azimuth {
                let angle = (column as f64 + 0.5) * turn;
                let (sine, cosine) = angle.sin_cos();
                let direction = [
                    side * (cosine * towards[0] + sine * across[0]),
                    up,
                    side * (cosine * towards[1] + sine * across[1]),
                ];
                let radiance = sky.sample(up as f32, cosine as f32);
                let solid_angle = band * turn;
                for channel in 0..3 {
                    let value = f64::from(radiance[channel]);
                    for axis in 0..3 {
                        out[channel][axis] += solid_angle * project_l1 * value * direction[axis];
                    }
                    out[channel][3] += solid_angle * project_l0 * value;
                }
            }
        }
        out
    }

    /// Doubling and quadrupling [`SKY_VIEW_STEPS`] does not move the sky by
    /// more than the constant's own doc claims.
    ///
    /// The measurement the shipped step count was chosen from, kept as a test
    /// so the number in that doc cannot quietly stop being true.
    #[test]
    fn the_march_has_converged_at_the_shipped_step_count() {
        let rays: [([f32; 3], f32, f32, f32); 4] = [
            ([0.0, 1.0, 0.0], 0.0, 1.0, 1.0),
            ([0.984_807_7, 0.173_648_18, 0.0], 0.0, 1.0, 0.173_648_18),
            ([1.0, 0.0, 0.0], 0.984_807_7, 0.173_648_18, 0.984_807_7),
            ([-1.0, 0.0, 0.0], 0.984_807_7, 0.173_648_18, -0.984_807_7),
        ];
        let sweep = [16usize, 24, 32, 48, 64];
        let mut row = String::new();
        let mut shipped_worst = 0.0f32;
        for steps in sweep {
            let mut worst = 0.0f32;
            for (direction, sun_side, sun_up, sun_cosine) in rays {
                let coarse = march(
                    GROUND_RADIUS_KM,
                    direction,
                    sun_side,
                    sun_up,
                    sun_cosine,
                    steps,
                );
                let reference = march(
                    GROUND_RADIUS_KM,
                    direction,
                    sun_side,
                    sun_up,
                    sun_cosine,
                    SKY_VIEW_STEPS * 32,
                );
                for channel in 0..3 {
                    worst = worst.max(
                        (coarse[channel] - reference[channel]).abs()
                            / reference[channel].max(1.0e-9),
                    );
                }
            }
            row.push_str(&format!(" {steps}:{:.2}%", worst * 100.0));
            if steps == SKY_VIEW_STEPS {
                shipped_worst = worst;
            }
        }
        assert!(
            sweep.contains(&SKY_VIEW_STEPS),
            "the sweep no longer covers the shipped step count, so it measures nothing about it"
        );
        assert!(
            shipped_worst > 0.0 && shipped_worst <= 0.01,
            "the shipped march misses a far finer one by {shipped_worst}, which is past the \
             per cent SKY_VIEW_STEPS' doc rests on"
        );
        eprintln!(
            "crcbl-shaders atmosphere: the march's worst channel against a far finer one, over \
             four rays —{row}"
        );
    }

    /// A view ray leaving the surface downwards ends where it starts, so the
    /// lower hemisphere is black.
    ///
    /// The module header calls this a decision; this is what makes it one
    /// rather than an accident. It caught the version that read a near root of
    /// exactly zero as "no hit" and marched the ray through the planet, which
    /// lit the ground brighter than the horizon.
    #[test]
    fn the_ground_is_black_from_the_surface() {
        let sky = SkyView::build(&Atmosphere::NOON);
        assert_eq!(sky.radiance([0.0, -1.0, 0.0]), [0.0; 3]);
        assert_eq!(distance_to_end(GROUND_RADIUS_KM, -1.0), 0.0);
        assert_eq!(distance_to_end(GROUND_RADIUS_KM, -0.5), 0.0);
        // And the sky above it is not, which is what stops this passing on a
        // LUT that is black everywhere.
        assert!(sky.radiance([0.0, 1.0, 0.0])[2] > 0.0);
    }

    /// The sky is blue overhead and the low sun's own horizon is red.
    ///
    /// The observable Rayleigh's `λ⁻⁴` exists for, stated as an ordering rather
    /// than as numbers: overhead the blue channel leads, and along the horizon
    /// towards a sun ten degrees up the red channel leads, because the long
    /// slant path has already taken the blue out.
    #[test]
    fn the_sky_is_blue_overhead_and_red_towards_a_low_sun() {
        let noon = SkyView::build(&Atmosphere::NOON);
        let overhead = noon.radiance([0.0, 1.0, 0.0]);
        assert!(
            overhead[2] > overhead[1] && overhead[1] > overhead[0],
            "the midday zenith reads {overhead:?}, which is not blue"
        );

        let dusk = SkyView::build(&LOW_SUN);
        let towards = dusk.radiance([1.0, 0.0, 0.0]);
        assert!(
            towards[0] > towards[1] && towards[1] > towards[2],
            "the horizon under the sun reads {towards:?}, which is not red"
        );
        let away = dusk.radiance([-1.0, 0.0, 0.0]);
        assert!(
            towards[0] > 3.0 * away[0],
            "the sun's own side of the horizon reads {} against {} away from it, which is not a \
             sunset at all",
            towards[0],
            away[0]
        );
    }

    /// Doubling the sun's illuminance doubles every radiance and every
    /// coefficient.
    ///
    /// What makes a scene's exposure a scale rather than a rebuild, and what
    /// [`Atmosphere::sun_illuminance`]'s doc claims when it says the integral
    /// is linear in it.
    #[test]
    fn the_sky_is_linear_in_the_suns_illuminance() {
        let dim = SkyView::build(&LOW_SUN);
        let bright = SkyView::build(&Atmosphere {
            sun_illuminance: [2.0, 2.0, 2.0],
            ..LOW_SUN
        });
        for row in 0..SKY_VIEW_HEIGHT {
            for column in 0..SKY_VIEW_WIDTH {
                let one = dim.entry(column, row);
                let two = bright.entry(column, row);
                for channel in 0..3 {
                    assert_eq!(
                        two[channel],
                        one[channel] * 2.0,
                        "({column}, {row}) channel {channel} is not linear in the sun"
                    );
                }
            }
        }
    }

    /// The uploaded rows are the LUT, exactly, in the order the shader indexes
    /// them.
    ///
    /// Exact rather than within anything: the buffer holds the same `f32`s the
    /// march produced, so a tolerance here would only hide a row written to the
    /// wrong offset.
    #[test]
    fn the_rows_carry_the_lut_they_encode() {
        let sky = SkyView::build(&LOW_SUN);
        let rows = sky.rows();
        assert_eq!(rows.len(), SKY_VIEW_BUFFER_BYTES);
        let lane = |at: usize| f32::from_le_bytes(rows[at..at + 4].try_into().expect("four"));
        for row in 0..SKY_VIEW_HEIGHT {
            for column in 0..SKY_VIEW_WIDTH {
                let entry = sky.entry(column, row);
                let at = (row * SKY_VIEW_WIDTH + column) * SKY_VIEW_ROW_BYTES;
                for (channel, value) in entry.into_iter().enumerate() {
                    assert_eq!(
                        lane(at + channel * 4),
                        value,
                        "({column}, {row}) channel {channel}"
                    );
                }
                assert_eq!(lane(at + 12), 1.0, "the fourth lane is the padding one");
            }
        }
        // And the rows are not all one number, which is how an offset mistake
        // would pass a comparison this exact.
        assert!(
            rows.as_chunks::<4>()
                .0
                .iter()
                .map(lane_of)
                .collect::<std::collections::BTreeSet<u32>>()
                .len()
                > 100,
            "the LUT holds too few distinct values for this comparison to mean anything"
        );
    }

    /// One row lane's bits, for the distinctness count above.
    fn lane_of(bytes: &[u8; 4]) -> u32 {
        u32::from_le_bytes(*bytes)
    }

    /// `sky.slang` and `ssr.slang` read the LUT the way [`SkyView::sample`] and
    /// [`SkyView::radiance`] do.
    ///
    /// Slang has no `#include`, so **each** shader spells the two coordinate
    /// maps and the clamped bilinear again — the background pass because it
    /// draws the sky, the reflection pass because a mirror reflects it. The
    /// **dimensions** are checked numerically — parsed out of each shader and
    /// compared to this module's constants — because a LUT read at the wrong
    /// width is a sky that is smoothly and plausibly wrong rather than an
    /// error; the rest are the lines whose absence would change what the shader
    /// computes.
    #[test]
    fn the_shader_reads_the_lut_the_way_the_host_does() {
        for (file, source) in [
            ("sky.slang", include_str!("../shaders/sky.slang")),
            ("ssr.slang", include_str!("../shaders/ssr.slang")),
            // The water surface's reflection reads the LUT through a copy of
            // `ssr.slang`'s spelling.
            ("water.slang", include_str!("../shaders/water.slang")),
        ] {
            let declared = |name: &str| {
                source
                    .split_once(&format!("static const uint {name} = "))
                    .unwrap_or_else(|| panic!("{file} declares `{name}`"))
                    .1
                    .split_once(';')
                    .expect("the constant ends")
                    .0
                    .trim()
                    .parse::<usize>()
                    .expect("the constant is a literal")
            };
            assert_eq!(declared("SKY_VIEW_WIDTH"), SKY_VIEW_WIDTH);
            assert_eq!(declared("SKY_VIEW_HEIGHT"), SKY_VIEW_HEIGHT);

            let body = source
                .split_once("float3 sky_view_at(float up, float azimuth_cosine)\n{")
                .unwrap_or_else(|| panic!("{file} declares `sky_view_at`"))
                .1
                .split_once("\n}")
                .expect("the function has a body")
                .0;
            for line in [
                // `sky_view_u_of`: the column map's inverse.
                "float u = sqrt(max(0.0, (1.0 - clamp(azimuth_cosine, -1.0, 1.0)) * 0.5));",
                // `sky_view_v_of`: the row map's, sign and all.
                "float v = 0.5 + 0.5 * (clamped >= 0.0 ? root : -root);",
                // `axis_taps`, both axes: centres, floor, and both ends clamped.
                "float across = clamp(u, 0.0, 1.0) * float(SKY_VIEW_WIDTH) - 0.5;",
                "float down = clamp(v, 0.0, 1.0) * float(SKY_VIEW_HEIGHT) - 0.5;",
                // The blend, in the two-ended form `sample` uses — `lerp` is the
                // other one, and the two do not agree in floating point.
                "return top * (1.0 - fy) + bottom * fy;",
            ] {
                assert!(
                    body.contains(line),
                    "{file}'s `sky_view_at` no longer contains `{line}`, so it and \
                     `SkyView::sample` are reading different LUTs"
                );
            }

            let radiance = source
                .split_once("float3 atmosphere_radiance(float3 direction)\n{")
                .unwrap_or_else(|| panic!("{file} declares `atmosphere_radiance`"))
                .1
                .split_once("\n}")
                .expect("the function has a body")
                .0;
            assert!(
                radiance.contains(
                    "(direction.x * sun.x + direction.z * sun.z) / (view_flat * sun_flat)"
                ),
                "{file} no longer takes the azimuth cosine between the two horizontal \
                 projections, so its column and `SkyView::radiance`'s are different columns"
            );
            assert!(
                radiance.contains("return sky_view_at(direction.y, cosine);"),
                "{file} no longer reads the row from the direction's own `y`"
            );
        }
    }

    /// `ssr.slang` mixes the LUT into the three bands the way a host predicting
    /// a reflected pixel has to.
    ///
    /// The bullet this rung closed said a mirror must read the LUT and a rough
    /// lobe must keep the gradient, and the *ramp between them* is the whole of
    /// what a test can hold: `render_e2e`'s `an_atmosphere_mirror_reflects_the_
    /// luts_limb` predicts a floor band by evaluating this same blend on the
    /// host, so a shader that weighted the two differently would move every
    /// prediction at once. The share is `sharpness_of`'s ramp, which is why the
    /// argument is passed in rather than derived here.
    #[test]
    fn the_reflection_pass_blends_the_lut_over_the_bands() {
        let source = include_str!("../shaders/ssr.slang");
        let body = source
            .split_once("float3 sky_environment(float3 direction, float roughness, float share)\n{")
            .expect("ssr.slang declares `sky_environment`")
            .1
            .split_once("\n}\n")
            .expect("the function has a body")
            .0;
        for line in [
            // The bands, at the surface's own roughness.
            "float3 bands = sky_prefiltered(direction, roughness);",
            // A frame with no atmosphere returns them untouched, which is what
            // keeps every golden blessed before this existed byte-identical.
            "if (camera.atmosphere.w <= 0.0)",
            "return bands;",
            // And the two-ended blend, in the form the host mirror is written
            // in — `lerp` is the other one and the two differ in floating point.
            "return bands * (1.0 - share) + atmosphere_radiance(direction) * share;",
        ] {
            assert!(
                body.contains(line),
                "ssr.slang's `sky_environment` no longer contains `{line}`, so a host \
                 predicting a reflected pixel is predicting a different blend"
            );
        }
        assert!(
            source.contains("+ sky_environment(reflection_direction, surface.a, sharpness);"),
            "ssr.slang no longer hands `sky_environment` the march's own sharpness ramp, so \
             the lobe that reads one LUT tap and the lobe that trusts one screen-space ray \
             are no longer the same lobe"
        );
    }

    /// The gradient the reflection pass is handed reads the same three
    /// directions the background does.
    #[test]
    fn the_gradient_fit_takes_the_luts_own_bands() {
        let sky = SkyView::build(&LOW_SUN);
        let fit = sky.gradient_fit();
        assert_eq!(fit.zenith, sky.radiance([0.0, 1.0, 0.0]));
        assert_eq!(fit.ground, sky.radiance([0.0, -1.0, 0.0]));
        // The horizon band is the azimuthal mean, so it sits between the
        // brightest and the dimmest horizon the LUT holds.
        let towards = sky.radiance([1.0, 0.0, 0.0]);
        let away = sky.radiance([-1.0, 0.0, 0.0]);
        for channel in 0..3 {
            assert!(
                fit.horizon[channel] < towards[channel] && fit.horizon[channel] > away[channel],
                "the horizon band {} in channel {channel} is not between {} and {}",
                fit.horizon[channel],
                away[channel],
                towards[channel]
            );
        }
    }

    /// How far [`sun_limb`] may sit from Hillaire's `mu^a`, in absolute terms.
    ///
    /// **Measured rather than chosen.** The fit is a Lawson-weighted
    /// least-squares polynomial in `t = mu^{1/8}`, and the sweep that produced
    /// it read 5.1e-5 at degree five, 5.8e-6 at the degree
    /// [`SUN_LIMB_FIT_DEGREE`] ships and 4.6e-7 at degree seven. The test below
    /// prints what the shipped `f32` evaluation actually reaches; this is a
    /// round figure just above it, and it is fifty times under the `2^-11`
    /// relative step an `Rgba16Float` attachment quantises the result to
    /// anyway.
    const MAX_LIMB_ERROR: f64 = 1.0e-5;

    /// How far the disc's integral may sit from the illuminance it carries, as
    /// a share of it.
    ///
    /// The construction is exact in real arithmetic — see [`SUN_LIMB_MEAN`] —
    /// so what is left is [`MAX_LIMB_ERROR`] spread over the disc and the `f32`
    /// rounding of a value that arrives through a division, four square roots
    /// and a Horner. The test prints what it reaches.
    const MAX_DISC_ENERGY_ERROR: f64 = 1.0e-5;

    /// The constants that describe the disc are the angle they are named for.
    ///
    /// [`SUN_ANGULAR_RADIUS_VERSINE`] and [`SUN_LIMB_MEAN`] are both written as
    /// literals, because reaching either from [`SUN_ANGULAR_RADIUS_DEGREES`]
    /// and [`SUN_LIMB_EXPONENTS`] takes a `cos` and a division the runtime path
    /// is not allowed. This is where that conversion happens, in `f64`, once.
    #[test]
    fn the_suns_versine_is_the_angle_it_names() {
        let radius = f64::from(SUN_ANGULAR_RADIUS_DEGREES).to_radians();
        let versine = 1.0 - radius.cos();
        let miss = relative(f64::from(SUN_ANGULAR_RADIUS_VERSINE), versine);
        eprintln!(
            "crcbl atmosphere: the sun's angular radius is {SUN_ANGULAR_RADIUS_DEGREES}°, whose \
             versine is {versine:.9e} against the stored {SUN_ANGULAR_RADIUS_VERSINE:e} — \
             {miss:.2e} apart; the disc fills {SUN_SOLID_ANGLE:e} sr, so a sun of unit \
             illuminance is {} at its centre on red",
            1.0 / (SUN_SOLID_ANGLE * SUN_LIMB_MEAN[0]),
        );
        assert!(
            miss <= f64::from(f32::EPSILON),
            "the stored versine {SUN_ANGULAR_RADIUS_VERSINE:e} is {miss:.2e} from \
             `1 - cos({SUN_ANGULAR_RADIUS_DEGREES}°)`, which is more than a rounding to `f32`"
        );
        // The mean is the closed form its doc derives, and nothing rounds it
        // out of being one: `2/(a + 2)`.
        for (channel, exponent) in SUN_LIMB_EXPONENTS.into_iter().enumerate() {
            let expected = 2.0 / (f64::from(exponent) + 2.0);
            assert!(
                relative(f64::from(SUN_LIMB_MEAN[channel]), expected) <= f64::from(f32::EPSILON),
                "channel {channel}'s limb mean is {} where `2/(a + 2)` is {expected}",
                SUN_LIMB_MEAN[channel]
            );
        }
    }

    /// [`sun_limb`] is Hillaire 2020's `mu^a` to [`MAX_LIMB_ERROR`].
    ///
    /// **The claim the fit exists to make.** The paper's factor is a `pow` and
    /// this workspace lets none reach a colour, so what ships is a polynomial;
    /// the only thing that makes that legitimate is a bound on the difference,
    /// and this is where it is taken. The sweep walks a grid uniform in the
    /// fit's own variable — a grid uniform in `mu` puts almost no nodes in the
    /// half of `t` below 0.25, which is exactly where a fit of a function with
    /// an infinite derivative at zero goes wrong.
    ///
    /// It also asserts the two ends, which the error bound alone does not
    /// pin: a factor that is not one at the disc's centre is a sun of the wrong
    /// brightness, and one that does not reach zero at the limb is a disc with
    /// a step in its edge.
    #[test]
    fn the_limb_fit_tracks_the_papers_curve() {
        let mut worst = [0.0f64; 3];
        let mut worst_at = [0.0f64; 3];
        let nodes = 200_001;
        for node in 0..nodes {
            let root = node as f64 / (nodes - 1) as f64;
            // `t = mu^{1/8}`, so `mu = t^8` and `mu² = t^16`.
            let mu = root.powi(8);
            let measured = sun_limb((mu * mu) as f32);
            for (channel, exponent) in SUN_LIMB_EXPONENTS.into_iter().enumerate() {
                let expected = mu.powf(f64::from(exponent));
                let miss = (f64::from(measured[channel]) - expected).abs();
                if miss > worst[channel] {
                    worst[channel] = miss;
                    worst_at[channel] = mu;
                }
            }
        }
        eprintln!(
            "crcbl atmosphere: the degree-{SUN_LIMB_FIT_DEGREE} limb fit misses Hillaire's \
             `mu^a` by at most {:.3e}/{:.3e}/{:.3e} (at mu {:.4}/{:.4}/{:.4}) against a budget \
             of {MAX_LIMB_ERROR:e}",
            worst[0], worst[1], worst[2], worst_at[0], worst_at[1], worst_at[2],
        );
        for (channel, miss) in worst.into_iter().enumerate() {
            assert!(
                miss <= MAX_LIMB_ERROR,
                "channel {channel}'s limb fit misses `mu^{}` by {miss:.3e} at mu {:.4}, against \
                 a budget of {MAX_LIMB_ERROR:e}",
                SUN_LIMB_EXPONENTS[channel],
                worst_at[channel],
            );
        }
        let centre = sun_limb(1.0);
        let limb = sun_limb(0.0);
        for channel in 0..3 {
            assert!(
                (f64::from(centre[channel]) - 1.0).abs() <= MAX_LIMB_ERROR,
                "the disc's centre is darkened to {} on channel {channel}, where the paper's \
                 factor is one there",
                centre[channel]
            );
            assert!(
                f64::from(limb[channel]) <= MAX_LIMB_ERROR,
                "the disc's limb reaches {} on channel {channel}, where the paper's factor is \
                 zero there",
                limb[channel]
            );
        }
    }

    /// **The disc carries the whole of the sun's illuminance.**
    ///
    /// [`SkyView::disc_radiance`]'s invariant, and the reason
    /// [`SUN_LIMB_MEAN`] exists: integrating a radiance over the solid angle it
    /// fills gives back an illuminance, and this one has to be the illuminance
    /// the `DirectionalLight` beside it shades with — otherwise a scene has two
    /// suns of different brightnesses in it and nothing says so.
    ///
    /// The quadrature is Simpson's in the fit's own variable `t`, where the
    /// integrand is a polynomial: `dω = Ω·2r dr` exactly — the disc's radial
    /// coordinate is linear in the ray's cosine and `dω = 2π dc` — and
    /// `2r dr = d(r²) = d(1 − t^16) = −16 t^15 dt`. So the whole integral is
    /// `Ω ∫₀¹ 16 t^15 L(t) dt` with `L` a degree-six polynomial in `t`, and
    /// what is left in the residual below is the `f32` arithmetic and the fit,
    /// not the rule.
    ///
    /// **Two atmospheres**, because the transmittance is the one part of the
    /// disc that is not the light: at the top of the atmosphere there is no air
    /// to redden the sun and the integral is the illuminance itself, and at sea
    /// level it is that illuminance times what the air leaves — the same
    /// [`sample_transmittance`] the build reads, so this asserts the
    /// normalisation rather than re-deriving the physics.
    #[test]
    fn the_disc_integrates_back_to_the_suns_illuminance() {
        let mut worst = 0.0f64;
        for atmosphere in [
            LOW_SUN,
            Atmosphere {
                sun_illuminance: [3.0, 2.0, 1.0],
                ..LOW_SUN
            },
            Atmosphere {
                altitude_km: TOP_RADIUS_KM - GROUND_RADIUS_KM,
                ..LOW_SUN
            },
        ] {
            let sky = SkyView::build(&atmosphere);
            let sun = atmosphere.sun_direction;
            // A unit vector perpendicular to the sun, so a ray at a given
            // cosine can be built without a trigonometric function: the sun's
            // own horizontal component turned a quarter turn about `+Y`.
            let flat = (sun[0] * sun[0] + sun[2] * sun[2]).sqrt();
            assert!(flat > 0.0, "this fixture's sun is not straight overhead");
            let across = [sun[2] / flat, 0.0, -sun[0] / flat];

            let intervals = 4096;
            let mut total = [0.0f64; 3];
            for (channel, band) in total.iter_mut().enumerate() {
                let at = |root: f64| {
                    let radius_squared = 1.0 - root.powi(16);
                    let cosine = 1.0 - radius_squared * f64::from(SUN_ANGULAR_RADIUS_VERSINE);
                    let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
                    let direction = [
                        (cosine * f64::from(sun[0]) + sine * f64::from(across[0])) as f32,
                        (cosine * f64::from(sun[1]) + sine * f64::from(across[1])) as f32,
                        (cosine * f64::from(sun[2]) + sine * f64::from(across[2])) as f32,
                    ];
                    16.0 * root.powi(15) * f64::from(sky.disc_radiance(direction)[channel])
                };
                let step = 1.0 / f64::from(intervals);
                let mut sum = at(0.0) + at(1.0);
                for node in 1..intervals {
                    let weight = if node % 2 == 1 { 4.0 } else { 2.0 };
                    sum += weight * at(f64::from(node) * step);
                }
                *band = f64::from(SUN_SOLID_ANGLE) * sum * step / 3.0;
            }

            let transmittance = sample_transmittance(atmosphere.view_radius_km(), sun[1]);
            for channel in 0..3 {
                let expected = f64::from(atmosphere.sun_illuminance[channel])
                    * f64::from(transmittance[channel]);
                let miss = relative(total[channel], expected);
                worst = worst.max(miss);
                assert!(
                    miss <= MAX_DISC_ENERGY_ERROR,
                    "at {} km the disc integrates to {} on channel {channel} where the sun \
                     delivers {expected} — {miss:.3e} apart, against a budget of \
                     {MAX_DISC_ENERGY_ERROR:e}",
                    atmosphere.altitude_km,
                    total[channel],
                );
            }
        }
        eprintln!(
            "crcbl atmosphere: over three suns the disc's integral misses the illuminance it \
             carries by at most {worst:.3e}, against a budget of {MAX_DISC_ENERGY_ERROR:e}"
        );
        assert!(worst > 0.0, "an integral that is exact has not been taken");
    }

    /// The disc is a disc: bright at its centre, darker towards its limb, and
    /// nothing at all outside it.
    ///
    /// The shape claim [`the_disc_integrates_back_to_the_suns_illuminance`]
    /// cannot make — a disc of the right total energy and the wrong profile
    /// passes that one — and it is also what says the versine comparison finds
    /// the edge where the angle says it is rather than a rounding away from it.
    #[test]
    fn the_disc_darkens_towards_its_limb_and_stops_at_it() {
        let sky = SkyView::build(&LOW_SUN);
        let sun = LOW_SUN.sun_direction;
        let flat = (sun[0] * sun[0] + sun[2] * sun[2]).sqrt();
        let across = [sun[2] / flat, 0.0, -sun[0] / flat];
        let at = |radius: f64| {
            let cosine = 1.0 - radius * radius * f64::from(SUN_ANGULAR_RADIUS_VERSINE);
            let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
            sky.disc_radiance([
                (cosine * f64::from(sun[0]) + sine * f64::from(across[0])) as f32,
                (cosine * f64::from(sun[1]) + sine * f64::from(across[1])) as f32,
                (cosine * f64::from(sun[2]) + sine * f64::from(across[2])) as f32,
            ])
        };

        let centre = at(0.0);
        for (channel, reading) in centre.into_iter().enumerate() {
            // [`MAX_LIMB_ERROR`] and not equality: the fit's own value at the
            // centre is one to within that, and the stored radiance is what it
            // multiplies.
            let stored = sky.sun_disc()[channel];
            let miss = relative(f64::from(reading), f64::from(stored));
            assert!(
                miss <= MAX_LIMB_ERROR,
                "the ray straight at the sun reads {reading} on channel {channel} where the \
                 disc's own centre is {stored}"
            );
        }
        let mut previous = centre;
        for step in 1..=20 {
            let sample = at(f64::from(step) / 20.0);
            for channel in 0..3 {
                assert!(
                    sample[channel] < previous[channel],
                    "the disc is no darker at {}/20 of its radius than at {}/20 on channel \
                     {channel}: {} against {}",
                    step,
                    step - 1,
                    sample[channel],
                    previous[channel],
                );
            }
            previous = sample;
        }
        // And it stops. A hair inside the limb is still lit; a hair outside is
        // not, and neither is the far side of the sky.
        assert!(at(0.999)[0] > 0.0, "the disc is dark inside its own limb");
        assert_eq!(at(1.001), [0.0; 3], "the disc reaches past its limb");
        assert_eq!(
            sky.disc_radiance([-sun[0], -sun[1], -sun[2]]),
            [0.0; 3],
            "the anti-solar point holds a sun"
        );
        // Blue is darkened most, which is Hillaire's exponents in the order the
        // paper writes them and the reason the sun's limb is redder than its
        // middle. Read as a share of each channel's own centre, since the three
        // channels do not start at the same radiance.
        let edge = at(0.9);
        let shares: Vec<f32> = (0..3).map(|c| edge[c] / centre[c]).collect();
        assert!(
            shares[0] > shares[1] && shares[1] > shares[2],
            "at nine tenths of its radius the disc keeps {shares:?} of its centre, which is not \
             a limb that reddens"
        );
    }

    /// A sun under the horizon draws no disc, and one at the top of the
    /// atmosphere draws an unreddened one.
    ///
    /// The transmittance branch [`SkyViewBuild::start`] takes. Without it a
    /// viewpoint on the ground reads the table along a ray that goes through
    /// the planet, and the sun sets by sinking into a floor with its disc still
    /// lit behind it.
    #[test]
    fn a_sun_under_the_horizon_draws_no_disc() {
        let under = Atmosphere {
            sun_direction: [0.984_807_7, -0.173_648_18, 0.0],
            ..LOW_SUN
        };
        let sky = SkyView::build(&under);
        assert_eq!(
            sky.sun_disc(),
            [0.0; 3],
            "a sun below the horizon still has a disc"
        );
        assert_eq!(sky.disc_radiance(under.sun_direction), [0.0; 3]);

        // Above the air the disc is the illuminance over the solid angle and
        // the limb mean, with nothing taken out of it.
        let above = Atmosphere {
            altitude_km: TOP_RADIUS_KM - GROUND_RADIUS_KM,
            ..LOW_SUN
        };
        let thin = SkyView::build(&above);
        let ground = SkyView::build(&LOW_SUN);
        for channel in 0..3 {
            assert!(
                thin.sun_disc()[channel] > ground.sun_disc()[channel],
                "channel {channel}'s disc is no brighter above the air ({}) than under it ({})",
                thin.sun_disc()[channel],
                ground.sun_disc()[channel],
            );
        }
        // And the air reddens what is left: a sun ten degrees up loses more
        // blue than red on the way down.
        let share = |channel: usize| ground.sun_disc()[channel] / thin.sun_disc()[channel];
        assert!(
            share(0) > share(2),
            "the air leaves {} of the disc's red and {} of its blue, which is not a reddened sun",
            share(0),
            share(2),
        );
    }

    /// [`SkyView::drawn_radiance`] is the two terms `sky.slang` adds, held
    /// under [`MAX_RADIANCE`].
    ///
    /// The clamp is not decoration: the disc is the illuminance over
    /// [`SUN_SOLID_ANGLE`], which is fourteen thousand times it, so a sun bright
    /// enough to matter in a scene reaches an `Rgba16Float` attachment as an
    /// infinity — and an infinity in the scene target is a bloom chain that
    /// spreads a `NaN` over the frame. Bloom and the exposure pass carry the
    /// range under it.
    #[test]
    fn the_drawn_sky_is_the_two_terms_under_the_targets_maximum() {
        let sky = SkyView::build(&LOW_SUN);
        // Away from the sun there is no disc, so the drawn sky is the LUT.
        let away = [-LOW_SUN.sun_direction[0], 0.5, 0.0];
        assert_eq!(sky.drawn_radiance(away), sky.radiance(away));

        let sun = LOW_SUN.sun_direction;
        let drawn = sky.drawn_radiance(sun);
        for (channel, reading) in drawn.into_iter().enumerate() {
            let scattered = sky.radiance(sun)[channel];
            assert!(
                reading > scattered,
                "the drawn sky at the sun reads {reading} on channel {channel} where the \
                 scattered sky alone reads {scattered}"
            );
        }

        // A sun bright enough to clip does, and the LUT under it does not
        // reach the top on its own — so the clamp is the disc's.
        let fierce = SkyView::build(&Atmosphere {
            sun_illuminance: [1.0e4; 3],
            ..LOW_SUN
        });
        let clipped = fierce.drawn_radiance(sun);
        assert_eq!(
            clipped,
            [MAX_RADIANCE; 3],
            "a sun of {:?} does not reach the target's maximum",
            fierce.sun_disc()
        );
        for channel in 0..3 {
            assert!(
                fierce.radiance(sun)[channel] < MAX_RADIANCE,
                "the scattered sky alone reaches the clamp, so the assertion above is not \
                 about the disc"
            );
        }
    }

    /// `sky.slang` spells the disc the way this module does.
    ///
    /// [`the_shader_reads_the_lut_the_way_the_host_does`]' claim for the second
    /// half of the pass: Slang has no `#include`, so the fit's coefficients and
    /// the arithmetic around them are written twice, and this is what keeps the
    /// two copies one function. The coefficients are **parsed** rather than
    /// compared as text, because the two languages do not spell a float the
    /// same way.
    #[test]
    fn the_shader_spells_the_limb_fit_the_host_does() {
        let source = include_str!("../shaders/sky.slang");
        let table = source
            .split_once("static const float3 SUN_LIMB_FIT[7] = {")
            .expect("sky.slang declares `SUN_LIMB_FIT`")
            .1
            .split_once("};")
            .expect("the table ends")
            .0;
        let rows: Vec<[f32; 3]> = table
            .split("float3(")
            .skip(1)
            .map(|row| {
                let lanes: Vec<f32> = row
                    .split_once(')')
                    .expect("a row closes")
                    .0
                    .split(',')
                    .map(|lane| lane.trim().parse::<f32>().expect("a float literal"))
                    .collect();
                [lanes[0], lanes[1], lanes[2]]
            })
            .collect();
        assert_eq!(
            rows.len(),
            SUN_LIMB_FIT.len(),
            "sky.slang carries {} rows of the limb fit and this module carries {}",
            rows.len(),
            SUN_LIMB_FIT.len()
        );
        for (power, row) in rows.into_iter().enumerate() {
            assert_eq!(
                row, SUN_LIMB_FIT[power],
                "sky.slang's limb fit differs from this module's at t^{power}"
            );
        }

        let body = source
            .split_once("float3 sun_disc(float3 direction)\n{")
            .expect("sky.slang declares `sun_disc`")
            .1
            .split_once("\n}")
            .expect("the function has a body")
            .0;
        for line in [
            // The versine, formed where the two vectors differ.
            "float versine = 0.5 * dot(apart, apart);",
            // The disc's radial coordinate, against the angle the block carries.
            "float radius_squared = versine / camera.sun_disc.w;",
            // Four square roots, which is `mu^{1/8}` out of `mu²`.
            "float root = sqrt(sqrt(sqrt(sqrt(1.0 - radius_squared))));",
            // Horner from the top, which is the order `sun_limb` evaluates in.
            "limb = limb * root + SUN_LIMB_FIT[power];",
        ] {
            assert!(
                body.contains(line),
                "sky.slang's `sun_disc` no longer contains `{line}`, so it and \
                 `SkyView::disc_radiance` are drawing different discs"
            );
        }
        assert!(
            source.contains("atmosphere_radiance(direction) + sun_disc(direction)"),
            "sky.slang's atmosphere arm no longer adds the disc to the scattered sky"
        );
        let ceiling = source
            .split_once("static const float SCENE_TARGET_MAX = ")
            .expect("sky.slang declares `SCENE_TARGET_MAX`")
            .1
            .split_once(';')
            .expect("the constant ends")
            .0
            .trim()
            .parse::<f32>()
            .expect("the constant is a literal");
        assert_eq!(
            ceiling, MAX_RADIANCE,
            "sky.slang clamps at {ceiling} where this module's mirror clamps at {MAX_RADIANCE}"
        );
    }

    /// A world unit a scene might be built at when it wants its air thick, so
    /// [`AERIAL_MAX_DISTANCE`] is hundreds of kilometres and a hundred units of
    /// floor is tens of them — the scale `crcbl::screenshot::AERIAL_KM_PER_UNIT`
    /// draws its aerial fixture at, spelled here again because this crate
    /// cannot name that one.
    const FAR_KM_PER_UNIT: f32 = 0.2;

    /// [`LOW_SUN`] over a scene at [`FAR_KM_PER_UNIT`].
    const FAR_LOW_SUN: Atmosphere = Atmosphere {
        km_per_unit: FAR_KM_PER_UNIT,
        ..LOW_SUN
    };

    /// The air along `direction` — in the LUT's own frame, which is the world's
    /// for a sun with no `z` like [`LOW_SUN`]'s — out to `distance_km`, marched
    /// directly in `steps` linear slices rather than read from an
    /// [`AerialView`], as `float4(in-scatter, mean transmittance)` for the
    /// atmosphere's own illuminance.
    fn direct_air(
        atmosphere: &Atmosphere,
        direction: [f32; 3],
        distance_km: f32,
        steps: usize,
    ) -> [f32; 4] {
        let build = SkyViewBuild::start(atmosphere);
        let sun_cosine = direction[0] * build.sun_side + direction[1] * build.sun_up;
        let ray = ViewRay::new(
            build.view_radius,
            direction,
            build.sun_side,
            build.sun_up,
            sun_cosine,
        );
        let mut last = [0.0f32; 4];
        march_checkpoints(ray, distance_km, steps, |radiance, transmittance| {
            last = [
                radiance[0] * atmosphere.sun_illuminance[0],
                radiance[1] * atmosphere.sun_illuminance[1],
                radiance[2] * atmosphere.sun_illuminance[2],
                (transmittance[0] + transmittance[1] + transmittance[2]) / 3.0,
            ];
        });
        last
    }

    /// Directions [`AerialView`] is checked along, in the LUT's frame: the
    /// horizon towards and away from [`LOW_SUN`], across it, straight up, a
    /// little down, and one off every texel on both axes.
    const AERIAL_RAYS: [[f32; 3]; 6] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0],
        [0.6, -0.1, 0.793_725_4],
        [0.301_511_35, 0.301_511_35, 0.904_534_06],
    ];

    /// A surface at the eye has no air in front of it: no in-scatter and
    /// every photon through, exactly.
    ///
    /// **Exactly, and not to a tolerance**, because the eye is not a texel:
    /// [`AerialView::sample`] blends the first slice from the identity rather
    /// than from a checkpoint, so a read at zero is that identity with nothing
    /// rounded into it. A read that blended from checkpoint zero instead would
    /// charge a surface at the eye a slice's worth of air — which is what this
    /// catches.
    ///
    /// And a scene at a scale of zero kilometres per unit has no air anywhere,
    /// which is what makes [`Atmosphere::km_per_unit`] an off position.
    #[test]
    fn the_air_at_the_eye_is_the_identity() {
        let sky = SkyView::build(&FAR_LOW_SUN);
        let aerial = sky.aerial();
        for direction in AERIAL_RAYS {
            assert_eq!(
                aerial.along(direction, 0.0),
                [0.0, 0.0, 0.0, 1.0],
                "a surface at the eye along {direction:?} is charged for air"
            );
            // And the same direction further out is not the identity, which is
            // what stops the equality above passing on a LUT of nothing.
            let far = aerial.along(direction, 0.5 * AERIAL_MAX_DISTANCE);
            assert!(
                far[3] < 1.0 && far[2] > 0.0,
                "half way out along {direction:?} the air reads {far:?}, which is no air at all"
            );
        }

        let none = SkyView::build(&Atmosphere {
            km_per_unit: 0.0,
            ..LOW_SUN
        });
        for row in 0..AERIAL_VIEW_HEIGHT {
            for column in 0..AERIAL_VIEW_WIDTH {
                for slice in 0..AERIAL_VIEW_SLICES {
                    assert_eq!(
                        none.aerial().entry(column, row, slice),
                        [0.0, 0.0, 0.0, 1.0],
                        "({column}, {row}, {slice}) holds air at zero kilometres per unit"
                    );
                }
            }
        }
    }

    /// Along every texel's ray, the transmittance falls and the in-scatter
    /// grows at every checkpoint.
    ///
    /// **Strictly at the metre's scale**, which is what gives this teeth: the
    /// far end is a kilometre out, so every slice of every ray is in the
    /// densest air there is and every checkpoint is further into it than the
    /// last. A march that restarted its transmittance at each checkpoint — the
    /// shape a slice loop cut from a whole-ray march is exposed to — leaves it
    /// flat, and one that visited its checkpoints out of order breaks the
    /// ordering outright.
    ///
    /// **Only never backwards at [`FAR_KM_PER_UNIT`]**, where the far end is
    /// hundreds of kilometres out and a ray climbing towards the zenith leaves
    /// the atmosphere well before it: past the top there is no air to thicken,
    /// and the checkpoints there are rightly equal to the last `f32`.
    #[test]
    fn the_air_thickens_with_distance() {
        for (atmosphere, strict) in [(LOW_SUN, true), (FAR_LOW_SUN, false)] {
            let sky = SkyView::build(&atmosphere);
            let aerial = sky.aerial();
            let scale = atmosphere.km_per_unit;
            for row in 0..AERIAL_VIEW_HEIGHT {
                for column in 0..AERIAL_VIEW_WIDTH {
                    let mut before = [0.0, 0.0, 0.0, 1.0];
                    for slice in 0..AERIAL_VIEW_SLICES {
                        let entry = aerial.entry(column, row, slice);
                        let thinner = if strict {
                            entry[3] < before[3]
                        } else {
                            entry[3] <= before[3]
                        };
                        assert!(
                            thinner,
                            "at {scale} km per unit ({column}, {row}) transmits {} at checkpoint \
                             {slice} and {} before it",
                            entry[3], before[3]
                        );
                        for channel in 0..3 {
                            let brighter = if strict {
                                entry[channel] > before[channel]
                            } else {
                                entry[channel] >= before[channel]
                            };
                            assert!(
                                brighter,
                                "at {scale} km per unit ({column}, {row}) scatters {} in channel \
                                 {channel} at checkpoint {slice} and {} before it",
                                entry[channel], before[channel]
                            );
                        }
                        before = entry;
                    }
                }
            }
        }
    }

    /// The last checkpoint is the air out to the far end, marched directly.
    ///
    /// Two oracles, one of them independent of this module's integrator:
    ///
    /// * **A level ray at the ground is a closed form.** At [`KM_PER_METRE`]
    ///   the far end is a kilometre out, and the row just under the horizon
    ///   stays under the idealised sphere all the way there, so every sample is
    ///   taken at the ground's own density: the transmittance is `e^{−σ₀ d}`
    ///   per channel with `σ₀` the sea-level extinction. That is what catches
    ///   the scale — a `km_per_unit` applied twice, or not at all, or
    ///   [`AERIAL_MAX_DISTANCE`] read as kilometres.
    /// * **Every other ray is its own march, far finer.** At
    ///   [`FAR_KM_PER_UNIT`] the far end is hundreds of kilometres out and the
    ///   planet curves away under it, which no closed form follows; a direct
    ///   march at [`FINE_AIR_FACTOR`] times the slices is what the LUT's last
    ///   checkpoint has to agree with. The tolerance is what one sample per
    ///   slice costs against that, printed and measured rather than chosen.
    #[test]
    fn the_last_checkpoint_is_a_direct_march_to_the_far_end() {
        let near = SkyView::build(&LOW_SUN);
        let under = AERIAL_VIEW_HEIGHT / 2 - 1;
        assert!(
            sky_view_up_of(axis_value(under, AERIAL_VIEW_HEIGHT)) < 0.0,
            "the row under the horizon is not under it"
        );
        let distance_km = f64::from(LOW_SUN.aerial_max_km());
        let mut closed = 0.0f64;
        for channel in 0..3 {
            let sea_level = f64::from(extinction(0.0)[channel]);
            closed += (-sea_level * distance_km).exp() / 3.0;
        }
        let mut worst_level = 0.0f64;
        for column in 0..AERIAL_VIEW_WIDTH {
            let marched = f64::from(near.aerial().entry(column, under, AERIAL_VIEW_SLICES - 1)[3]);
            let miss = relative(marched, closed);
            worst_level = worst_level.max(miss);
            assert!(
                miss <= MAX_LEVEL_AIR_ERROR,
                "the level ray in column {column} transmits {marched} over {distance_km} km \
                 where the sea-level closed form gives {closed}, a miss of {miss}"
            );
        }

        let far = SkyView::build(&FAR_LOW_SUN);
        let mut worst_scatter = 0.0f32;
        let mut worst_transmittance = 0.0f32;
        for row in [
            0,
            under,
            under + 1,
            AERIAL_VIEW_HEIGHT * 3 / 4,
            AERIAL_VIEW_HEIGHT - 1,
        ] {
            let up = sky_view_up_of(aerial_axis_value(row, AERIAL_VIEW_HEIGHT));
            let side = (1.0 - up * up).max(0.0).sqrt();
            for column in [0, AERIAL_VIEW_WIDTH / 2, AERIAL_VIEW_WIDTH - 1] {
                let cosine = sky_view_cosine_of(aerial_axis_value(column, AERIAL_VIEW_WIDTH));
                let direction = texel_direction(up, side, cosine);
                let stored = far.aerial().entry(column, row, AERIAL_VIEW_SLICES - 1);
                let direct = direct_air(
                    &FAR_LOW_SUN,
                    direction,
                    FAR_LOW_SUN.aerial_max_km(),
                    AERIAL_VIEW_SLICES * FINE_AIR_FACTOR,
                );
                worst_transmittance = worst_transmittance.max(air_miss(stored[3], direct[3], 3));
                for channel in 0..3 {
                    worst_scatter =
                        worst_scatter.max(air_miss(stored[channel], direct[channel], channel));
                }
            }
        }
        assert!(
            worst_scatter <= MAX_FAR_SCATTER_ERROR && worst_transmittance <= MAX_FAR_AIR_ERROR,
            "the last checkpoint misses a march {FINE_AIR_FACTOR} times finer by {worst_scatter} \
             of its in-scatter and {worst_transmittance} of transmittance"
        );
        eprintln!(
            "crcbl-shaders atmosphere: the level ray's last checkpoint tracks its closed form to \
             {worst_level:.2e}; at {FAR_KM_PER_UNIT} km per unit the last checkpoint misses a \
             march {FINE_AIR_FACTOR} times finer by {:.3}% of its in-scatter and \
             {worst_transmittance:.2e} of transmittance at worst",
            worst_scatter * 100.0,
        );
    }

    /// How many times finer than the LUT the direct march it is held to cuts
    /// its ray.
    const FINE_AIR_FACTOR: usize = 64;

    /// The largest share of the sea-level closed form a level ray's last
    /// checkpoint may miss it by — `f32` accumulation over the slices and
    /// [`crate::fog::exp_neg`]'s own error, and nothing else, since the
    /// density along that ray is exactly the ground's.
    const MAX_LEVEL_AIR_ERROR: f64 = 1.0e-5;

    /// The largest share of a far finer march's in-scatter the last checkpoint
    /// may miss it by at [`FAR_KM_PER_UNIT`]. Twice what
    /// `the_last_checkpoint_is_a_direct_march_to_the_far_end` printed.
    const MAX_FAR_SCATTER_ERROR: f32 = 0.11;

    /// The largest transmittance the last checkpoint may miss a far finer
    /// march's by at [`FAR_KM_PER_UNIT`]. Twice what
    /// `the_last_checkpoint_is_a_direct_march_to_the_far_end` printed.
    const MAX_FAR_AIR_ERROR: f32 = 0.012;

    /// The uploaded rows are the aerial LUT, exactly, in the order the
    /// composite indexes them — [`the_rows_carry_the_lut_they_encode`]'s claim
    /// for the second buffer.
    #[test]
    fn the_aerial_rows_carry_the_lut_they_encode() {
        let sky = SkyView::build(&FAR_LOW_SUN);
        let aerial = sky.aerial();
        let rows = aerial.rows();
        assert_eq!(rows.len(), AERIAL_VIEW_BUFFER_BYTES);
        let lane = |at: usize| f32::from_le_bytes(rows[at..at + 4].try_into().expect("four"));
        for row in 0..AERIAL_VIEW_HEIGHT {
            for column in 0..AERIAL_VIEW_WIDTH {
                for slice in 0..AERIAL_VIEW_SLICES {
                    let at = ((row * AERIAL_VIEW_WIDTH + column) * AERIAL_VIEW_SLICES + slice)
                        * AERIAL_VIEW_ROW_BYTES;
                    for (index, value) in aerial.entry(column, row, slice).into_iter().enumerate() {
                        assert_eq!(
                            lane(at + index * 4),
                            value,
                            "({column}, {row}, {slice}) lane {index}"
                        );
                    }
                }
            }
        }
        assert!(
            rows.as_chunks::<4>()
                .0
                .iter()
                .map(lane_of)
                .collect::<std::collections::BTreeSet<u32>>()
                .len()
                > 1000,
            "the aerial LUT holds too few distinct values for this comparison to mean anything"
        );
    }

    /// `volumetric_composite.slang` reads the aerial LUT the way
    /// [`AerialView::sample`] and [`AerialView::along`] do, and composes it
    /// the way [`AerialView::composite`] does.
    ///
    /// [`the_shader_reads_the_lut_the_way_the_host_does`]' claim for the third
    /// LUT: the dimensions and the far end are compared as numbers, because a
    /// LUT read at the wrong size or scale is air that is smoothly and
    /// plausibly wrong; the rest are the lines whose absence would change what
    /// the shader computes. The composite's own order — the air first, the
    /// local fog over it, the sky pixel spared — is held here too.
    #[test]
    fn the_composite_reads_the_aerial_lut_the_way_the_host_does() {
        let source = include_str!("../shaders/volumetric_composite.slang");
        let declared = |name: &str| {
            source
                .split_once(&format!("static const uint {name} = "))
                .unwrap_or_else(|| panic!("the composite declares `{name}`"))
                .1
                .split_once(';')
                .expect("the constant ends")
                .0
                .trim()
                .parse::<usize>()
                .expect("the constant is a literal")
        };
        assert_eq!(declared("AERIAL_VIEW_WIDTH"), AERIAL_VIEW_WIDTH);
        assert_eq!(declared("AERIAL_VIEW_HEIGHT"), AERIAL_VIEW_HEIGHT);
        assert_eq!(declared("AERIAL_VIEW_SLICES"), AERIAL_VIEW_SLICES);
        assert_eq!(
            crate::volumetric::tests::shader_scalar(source, "AERIAL_MAX_DISTANCE"),
            AERIAL_MAX_DISTANCE,
            "the composite's far end is not this module's"
        );

        let body = |signature: &str| {
            source
                .split_once(signature)
                .unwrap_or_else(|| panic!("the composite declares `{signature}`"))
                .1
                .split_once("\n}")
                .expect("the function has a body")
                .0
        };
        let slice = body(
            "float4 aerial_slice(uint x0, uint x1, float fx, uint y0, uint y1, float fy, uint \
             slice)\n{",
        );
        for line in [
            // `entry`'s order: row slowest, slice fastest.
            "aerial[(row0 + x0) * AERIAL_VIEW_SLICES + slice] * (1.0 - fx)",
            "aerial[(row1 + x1) * AERIAL_VIEW_SLICES + slice] * fx;",
            // The two-ended blend `bilinear` uses.
            "return top * (1.0 - fy) + bottom * fy;",
        ] {
            assert!(
                slice.contains(line),
                "the composite's `aerial_slice` no longer contains `{line}`"
            );
        }
        let at = body("float4 aerial_at(float up, float azimuth_cosine, float distance)\n{");
        for line in [
            // The sky-view LUT's two maps, unchanged.
            "float u = sqrt(max(0.0, (1.0 - clamp(azimuth_cosine, -1.0, 1.0)) * 0.5));",
            "float v = 0.5 + 0.5 * (clamped >= 0.0 ? root : -root);",
            "float across = clamp(u, 0.0, 1.0) * float(AERIAL_VIEW_WIDTH - 1);",
            "float down = clamp(v, 0.0, 1.0) * float(AERIAL_VIEW_HEIGHT - 1);",
            // The distance axis: checkpoint `k` at `k + 1` slices, clamped.
            "float depth = clamp(distance / AERIAL_MAX_DISTANCE, 0.0, 1.0) * \
             float(AERIAL_VIEW_SLICES);",
            "float slice = min(floor(depth), float(AERIAL_VIEW_SLICES - 1));",
            "float fz = clamp(depth - slice, 0.0, 1.0);",
            // The eye is the identity, not a texel.
            "float4 closer = float4(0.0, 0.0, 0.0, 1.0);",
            "return closer * (1.0 - fz) + further * fz;",
        ] {
            assert!(
                at.contains(line),
                "the composite's `aerial_at` no longer contains `{line}`, so it and \
                 `AerialView::sample` are reading different air"
            );
        }
        let along = body("float4 aerial_along(float3 direction, float distance)\n{");
        for line in [
            "(direction.x * sun.x + direction.z * sun.z) / (view_flat * sun_flat)",
            "return aerial_at(direction.y, cosine, distance);",
        ] {
            assert!(
                along.contains(line),
                "the composite's `aerial_along` no longer contains `{line}`"
            );
        }
        let main = source
            .split_once("float4 fragmentMain(FullscreenOutput input) : SV_Target\n{")
            .expect("the composite declares its fragment stage")
            .1;
        for line in [
            // `composite`'s order: the air over the surface first...
            "surface = surface * air.a + air.rgb;",
            // ...and the local column over that.
            "float3 lit = surface * (prefix.a * partial_survives) + prefix.rgb",
            // The column's own switch, read as `LOCAL_COLUMN_OFF` is written.
            "if (params.fog_params.w > 0.0 || froxel >= params.froxel_count)",
        ] {
            assert!(
                main.contains(line),
                "the composite's fragment stage no longer contains `{line}`"
            );
        }
        // The air is composed only inside the branch that reads the switch —
        // as `ATMOSPHERE_ON` is written — and that a sky pixel never enters.
        let covered = main
            .split_once("if (params.aerial_params.w > 0.0 && depth > DEPTH_FAR)\n    {")
            .expect("the composite composes the air behind its switch and the clear depth")
            .1
            .split_once("\n    }")
            .expect("the branch closes")
            .0;
        assert!(
            covered.contains("aerial_along(") && main.matches("aerial_along(").count() == 1,
            "the composite reads the air outside the branch that spares the sky"
        );
        const {
            assert!(
                crate::sky::ATMOSPHERE_ON > 0.0 && crate::sky::ATMOSPHERE_OFF <= 0.0,
                "the switch's two values no longer fall either side of the shader's test"
            );
        };
        const {
            assert!(
                crate::volumetric::LOCAL_COLUMN_OFF > 0.0
                    && crate::volumetric::LOCAL_COLUMN_ON <= 0.0,
                "the column switch's two values no longer fall either side of the shader's test"
            );
        };
    }

    /// What a finer [`AerialView`] would move a read by, printed as a sweep
    /// and asserted at the shipped size, at two scales.
    ///
    /// **The distance axis** is swept: at each slice count, a read between two
    /// checkpoints is the linear blend of the two, and it is compared against a
    /// direct march to the read's own distance along [`AERIAL_RAYS`]. **The
    /// direction axes** are measured at the shipped size only — the LUT's size
    /// is a constant — by reading the built LUT between texels and comparing
    /// that against the same direct march, which is the whole trilinear read's
    /// error.
    ///
    /// **Two scales, because the slices are world units and the air is
    /// kilometres.** At [`KM_PER_METRE`] a slice is a few dozen metres and the
    /// read is the air to a fraction of a per cent. At [`FAR_KM_PER_UNIT`] a
    /// slice is kilometres long, and one sample per slice is no longer the
    /// integral: inside the first slice the linear blend from the eye's
    /// identity bends away from an in-scatter that is not linear over that
    /// length, and a ray climbing towards the zenith crosses several of the
    /// aerosol's scale heights inside one slice. Both bounds are twice what
    /// this printed when it was written; the second is a regression guard on
    /// a known coarseness rather than a claim of accuracy, and
    /// `docs/backlog/rendering-atmosphere-gaps.md` carries the gap.
    #[test]
    fn the_aerial_view_has_converged_at_the_shipped_size() {
        let mut printed = String::new();
        for (atmosphere, slice_bound, read_bound) in [
            (LOW_SUN, MAX_AIR_SLICE_ERROR, MAX_AIR_READ_ERROR),
            (FAR_LOW_SUN, MAX_FAR_SLICE_ERROR, MAX_FAR_READ_ERROR),
        ] {
            let (row, shipped) = distance_axis_sweep(&atmosphere);
            let between = read_between_texels(&atmosphere);
            printed.push_str(&format!(
                "\n  at {} km per unit the distance axis misses a direct march by —{row} — and the \
                 shipped LUT read between texels by {:.2}%",
                atmosphere.km_per_unit,
                between * 100.0
            ));
            assert!(
                shipped > 0.0 && shipped <= slice_bound,
                "at {} km per unit the shipped distance axis misses a direct march by \
                 {shipped}, past {slice_bound}",
                atmosphere.km_per_unit
            );
            assert!(
                between <= read_bound,
                "at {} km per unit the shipped LUT read between texels misses a direct march by \
                 {between}, past {read_bound}",
                atmosphere.km_per_unit
            );
        }
        eprintln!("crcbl-shaders atmosphere:{printed}");
    }

    /// Distances between checkpoints the convergence test reads at, as shares
    /// of the far end: one inside the first slice, the rest scattered.
    const AIR_REACH: [f32; 5] = [0.013, 0.1, 0.27, 0.5, 0.77];

    /// The distance axis's miss against a direct march at each of a sweep of
    /// slice counts along [`AERIAL_RAYS`] — the printed row and the shipped
    /// count's own figure.
    fn distance_axis_sweep(atmosphere: &Atmosphere) -> (String, f32) {
        let max_km = atmosphere.aerial_max_km();
        let sweep = [8usize, 16, 32, 64];
        assert!(
            sweep.contains(&AERIAL_VIEW_SLICES),
            "the sweep no longer covers the shipped slice count, so it measures nothing about it"
        );
        let build = SkyViewBuild::start(atmosphere);
        let mut row = String::new();
        let mut shipped = 0.0f32;
        for slices in sweep {
            let mut worst = 0.0f32;
            for direction in AERIAL_RAYS {
                let mut checkpoints = vec![[0.0f32, 0.0, 0.0, 1.0]];
                let sun_cosine = direction[0] * build.sun_side + direction[1] * build.sun_up;
                march_checkpoints(
                    ViewRay::new(
                        build.view_radius,
                        direction,
                        build.sun_side,
                        build.sun_up,
                        sun_cosine,
                    ),
                    max_km,
                    slices,
                    |radiance, transmittance| {
                        checkpoints.push([
                            radiance[0] * atmosphere.sun_illuminance[0],
                            radiance[1] * atmosphere.sun_illuminance[1],
                            radiance[2] * atmosphere.sun_illuminance[2],
                            (transmittance[0] + transmittance[1] + transmittance[2]) / 3.0,
                        ]);
                    },
                );
                for share in AIR_REACH {
                    let depth = share * slices as f32;
                    let low = depth.floor() as usize;
                    let weight = depth - low as f32;
                    let direct = direct_air(
                        atmosphere,
                        direction,
                        share * max_km,
                        slices * FINE_AIR_FACTOR,
                    );
                    for (lane, value) in direct.into_iter().enumerate() {
                        let read = checkpoints[low][lane] * (1.0 - weight)
                            + checkpoints[low + 1][lane] * weight;
                        worst = worst.max(air_miss(read, value, lane));
                    }
                }
            }
            row.push_str(&format!(" {slices}:{:.2}%", worst * 100.0));
            if slices == AERIAL_VIEW_SLICES {
                shipped = worst;
            }
        }
        (row, shipped)
    }

    /// The shipped LUT's whole trilinear read, along [`AERIAL_RAYS`] — none of
    /// which is a texel's own direction — against a direct march.
    fn read_between_texels(atmosphere: &Atmosphere) -> f32 {
        let max_km = atmosphere.aerial_max_km();
        let sky = SkyView::build(atmosphere);
        let mut worst = 0.0f32;
        for direction in AERIAL_RAYS {
            for share in AIR_REACH {
                let read = sky.aerial().along(direction, share * AERIAL_MAX_DISTANCE);
                let direct = direct_air(
                    atmosphere,
                    direction,
                    share * max_km,
                    AERIAL_VIEW_SLICES * FINE_AIR_FACTOR,
                );
                for (lane, value) in direct.into_iter().enumerate() {
                    worst = worst.max(air_miss(read[lane], value, lane));
                }
            }
        }
        worst
    }

    /// How far a read of the air misses a direct march on `lane`: a share of
    /// the in-scatter on the three colour lanes, and an absolute transmittance
    /// on the fourth, which is already a share.
    fn air_miss(read: f32, direct: f32, lane: usize) -> f32 {
        if lane == 3 {
            (read - direct).abs()
        } else {
            (read - direct).abs() / direct.max(1.0e-9)
        }
    }

    /// The largest miss the shipped slice count's linear blend may have
    /// against a direct march at [`KM_PER_METRE`], in [`air_miss`]'s terms.
    const MAX_AIR_SLICE_ERROR: f32 = 0.004;

    /// The largest miss the shipped LUT's whole trilinear read may have against
    /// a direct march along a direction between its texels at [`KM_PER_METRE`],
    /// in [`air_miss`]'s terms.
    const MAX_AIR_READ_ERROR: f32 = 0.004;

    /// [`MAX_AIR_SLICE_ERROR`] at [`FAR_KM_PER_UNIT`].
    const MAX_FAR_SLICE_ERROR: f32 = 0.5;

    /// [`MAX_AIR_READ_ERROR`] at [`FAR_KM_PER_UNIT`].
    const MAX_FAR_READ_ERROR: f32 = 0.5;
}
