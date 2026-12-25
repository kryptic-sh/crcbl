//! The aerial-perspective LUT, its direction and slice axes, and the trilinear
//! read a fragment composes a scene surface with.

use super::sky_view::{azimuth_cosine, sky_view_u_of, sky_view_v_of};

/// Texels across [`AerialView`] — the azimuth away from the sun, through the
/// sky-view LUT's own [`sky_view_cosine_of`](crate::atmosphere::sky_view_cosine_of).
///
/// Hillaire's froxel volume is 32 on each of its axes and so is this one.
/// `the_aerial_view_has_converged_at_the_shipped_size` prints how far the
/// shipped grid's read misses a direct march; the field is far smoother than
/// the sky's — it is the sky's own first kilometres, with no horizon feature
/// and no aureole sharper than the phase function makes it — so it is coarser
/// than [`SKY_VIEW_WIDTH`](crate::atmosphere::SKY_VIEW_WIDTH) and [`SKY_VIEW_HEIGHT`](crate::atmosphere::SKY_VIEW_HEIGHT) on both direction axes.
pub const AERIAL_VIEW_WIDTH: usize = 32;

/// Texels down [`AerialView`] — the direction's `y`, through
/// [`sky_view_up_of`](crate::atmosphere::sky_view_up_of). See [`AERIAL_VIEW_WIDTH`].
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
/// [`Atmosphere::km_per_unit`](crate::atmosphere::Atmosphere::km_per_unit) — see [`Atmosphere::aerial_max_km`](crate::atmosphere::Atmosphere::aerial_max_km).
pub const AERIAL_MAX_DISTANCE: f32 = crate::light::CLUSTER_FAR;

/// Bytes one checkpoint of [`AerialView::rows`] occupies: a `float4`.
pub const AERIAL_VIEW_ROW_BYTES: usize = 16;

/// The length of [`AerialView::rows`], and the size of the buffer
/// `crcbl_render::sky_pass` binds for it.
pub const AERIAL_VIEW_BUFFER_BYTES: usize =
    AERIAL_VIEW_WIDTH * AERIAL_VIEW_HEIGHT * AERIAL_VIEW_SLICES * AERIAL_VIEW_ROW_BYTES;

/// Checkpoints in one row of [`AerialView`]: every column's every slice.
pub(super) const AERIAL_ROW_ENTRIES: usize = AERIAL_VIEW_WIDTH * AERIAL_VIEW_SLICES;

/// Where along one of [`AerialView`]'s direction axes of `texels` texels the
/// texel at `index` sits: **on the ends**, so the first texel is `0` and the
/// last is `1`.
///
/// **Not [`axis_value`](crate::atmosphere::axis_value)'s centres**, and the sweep is why. The sky-view LUT's
/// two maps put `0` and `1` at the poles and at the sun's own azimuth and its
/// opposite, and a centred texel stands half a texel in from each — so a read
/// of the zenith or of the anti-solar horizon clamps to a texel that is a
/// different ray. At this LUT's size the top row is ~20° off the zenith, and
/// the air's in-scatter is the phase function's shape, so the read there was a
/// quarter off a direct march where the sky-view LUT's finer grid makes the
/// same clamp a few per cent. On the ends, every direction there is lies
/// between two texels and the read blends rather than clamps.
pub(super) fn aerial_axis_value(index: usize, texels: usize) -> f32 {
    index as f32 / (texels - 1) as f32
}

/// [`axis_taps`](crate::atmosphere::axis_taps) for [`aerial_axis_value`]'s texels: the two texels and the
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
/// Built beside the [`SkyView`](crate::atmosphere::SkyView) it belongs to — see [`SkyView::aerial`](crate::atmosphere::SkyView::aerial) —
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
    /// produces them in: [`SkyViewBuild`](crate::atmosphere::SkyViewBuild) appends whole rows, and a whole row
    /// is every column's every checkpoint.
    pub(super) entries: Vec<[f32; 4]>,
    /// The sun this was built for, for [`Self::along`]'s azimuth.
    pub(super) sun_direction: [f32; 3],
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
    /// The two direction axes are [`SkyView::sample`](crate::atmosphere::SkyView::sample)'s maps, with the texels
    /// on the ends of each axis — `aerial_axis_value` says why. The distance
    /// axis puts checkpoint `k` at `k + 1` slices out and the eye at zero, so a
    /// read inside the first slice blends from the identity and a read at
    /// [`AERIAL_MAX_DISTANCE`] or past it is the last checkpoint exactly. **Spelled out rather than asked of a sampler** for
    /// [`SkyView::rows`](crate::atmosphere::SkyView::rows)' reason: a hardware filter's weights are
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
    /// sun, the way [`SkyView::radiance`](crate::atmosphere::SkyView::radiance) reads its LUT.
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
    /// A storage buffer rather than a 3D image for [`SkyView::rows`](crate::atmosphere::SkyView::rows)' reasons,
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
