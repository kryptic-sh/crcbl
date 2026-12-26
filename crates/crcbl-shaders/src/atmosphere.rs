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
//! The sky's record in `docs/rendering.md` gives the technique and the shape it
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
//! `sin`, a `cos` or an `acos`. The shading rule (`docs/rendering.md`) forbids
//! a transcendental that reaches a colour, and a sky is nothing but colour — so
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
//! already ignores. `docs/rendering.md`'s "Aerial perspective" carries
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

mod aerial;
mod bake;
mod march;
mod sky_view;

pub use aerial::{
    AERIAL_MAX_DISTANCE, AERIAL_VIEW_BUFFER_BYTES, AERIAL_VIEW_HEIGHT, AERIAL_VIEW_ROW_BYTES,
    AERIAL_VIEW_SLICES, AERIAL_VIEW_WIDTH, AerialView,
};
pub use bake::{
    MULTISCATTER_DIRECTIONS, MULTISCATTER_STEPS, TRANSMITTANCE_STEPS, bake_bytes,
    bake_multiscatter, bake_transmittance, transmittance_at,
};
pub use march::{
    SAMPLE_SEGMENT, distance_to_end, distance_to_sphere, extinction, meets_the_ground, mie_density,
    mie_phase, ozone_density, rayleigh_density, rayleigh_phase,
};
pub use sky_view::{
    IRRADIANCE_AZIMUTHS, IRRADIANCE_BANDS, MAX_RADIANCE, SKY_VIEW_BUFFER_BYTES,
    SKY_VIEW_BUILD_ROWS, SKY_VIEW_HEIGHT, SKY_VIEW_ROW_BYTES, SKY_VIEW_STEPS, SKY_VIEW_WIDTH,
    SUN_ANGULAR_RADIUS_DEGREES, SUN_ANGULAR_RADIUS_VERSINE, SUN_LIMB_EXPONENTS, SUN_LIMB_FIT,
    SUN_LIMB_FIT_DEGREE, SUN_LIMB_MEAN, SUN_SOLID_ANGLE, SkyView, SkyViewBuild, sky_view_cosine_of,
    sky_view_u_of, sky_view_up_of, sky_view_v_of, sun_limb,
};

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
// else. The runtime child modules `sky_view`, `aerial` and `march` share the
// rule; `the_runtime_path_calls_no_transcendental` reads those files whole and
// this one above the closing marker, and fails on any other call.
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// RUNTIME PATH ENDS
//
// The cook lives in `bake.rs`, which may use whatever arithmetic it likes:
// its output is a committed artifact compared as bytes, not a colour computed
// four times. `crate::dfg`'s header carries the general form of that argument.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
