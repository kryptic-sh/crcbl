//! The cook-time fit: the GGX lobe, its error objective and the Nelder-Mead
//! search that produces each texel's transform.

use super::{LTC_BYTES, LTC_SIZE};
use crate::dfg::axis_value;

/// Samples along each axis of the stratified square the fit's error integral
/// and its average direction are estimated over.
///
/// The estimator draws this many squared from each of two densities — the lobe
/// and the fitted distribution — and weights them against each other, so a
/// texel costs `2 · LTC_SAMPLES²` lobe evaluations per objective call. A
/// stratified grid rather than a sequence: there is no random number anywhere
/// in the cook, so the table is a function of this crate's source and nothing
/// else.
pub const LTC_SAMPLES: u32 = 32;

/// How many Nelder-Mead steps the fit is allowed per texel.
///
/// Every texel but the first starts from its neighbour's answer, so the
/// simplex opens a short way from the minimum and this is a ceiling rather
/// than a working figure — the fit reaches `FIT_TOLERANCE` long before it in
/// every row. It is here so the cook cannot run unboundedly on a texel where
/// the objective is flat.
pub const LTC_FIT_STEPS: usize = 64;

/// The smallest roughness the fit is run at, matching `mesh.slang`'s
/// `MIN_ROUGHNESS`.
///
/// The shader clamps a material's roughness to this before it reads either
/// table, so the rows below it can never be sampled — and fitting a lobe an
/// order of magnitude sharper than anything that will be asked for is how a
/// Monte Carlo fit spends its samples on noise. Every row below this roughness
/// therefore holds the fit at exactly this roughness, which is the value the
/// shader would have clamped to anyway.
pub const LTC_MIN_ROUGHNESS: f64 = 0.045;

/// A row-major 3×3 in `f64`, which is the only matrix this module's fit needs.
type Mat3 = [[f64; 3]; 3];

/// How small the simplex has to get before the fit stops.
///
/// Hill's own figure. The objective is an `L3` error between two lobes, so this
/// is a bound on the *parameters* rather than on the error: past it the matrix
/// no longer moves by as much as the half float the image stores can hold.
const FIT_TOLERANCE: f64 = 1e-5;

/// How far the first simplex opens from the warm start, in each parameter.
///
/// Hill's `epsilon`. Every texel but the first starts from a neighbour that was
/// already fitted, so the minimum is near and a wide opening would only spend
/// steps walking back.
const FIT_STEP: f64 = 0.05;

/// The smallest a fitted scale may be, so the transform stays invertible.
const MIN_SCALE: f64 = 1e-7;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let length = dot(v, v).max(1e-300).sqrt();
    [v[0] / length, v[1] / length, v[2] / length]
}

fn apply(m: &Mat3, v: [f64; 3]) -> [f64; 3] {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

fn multiply(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut out = [[0.0f64; 3]; 3];
    for (row, slot) in out.iter_mut().enumerate() {
        for (column, value) in slot.iter_mut().enumerate() {
            *value = a[row][0] * b[0][column] + a[row][1] * b[1][column] + a[row][2] * b[2][column];
        }
    }
    out
}

fn determinant(m: &Mat3) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

fn invert(m: &Mat3) -> Mat3 {
    let det = determinant(m);
    let scale = 1.0 / if det.abs() < 1e-300 { 1e-300 } else { det };
    let mut out = [[0.0f64; 3]; 3];
    for (row, slot) in out.iter_mut().enumerate() {
        for (column, value) in slot.iter_mut().enumerate() {
            // The cofactor of (column, row), which is the adjugate's (row,
            // column) — the transpose is what makes this the inverse rather
            // than the cofactor matrix.
            let (r0, r1) = ((column + 1) % 3, (column + 2) % 3);
            let (c0, c1) = ((row + 1) % 3, (row + 2) % 3);
            *value = (m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]) * scale;
        }
    }
    out
}

/// The GGX lobe this engine shades with, evaluated **with its cosine folded
/// in**, and the density the sampler below draws from.
///
/// `D · G / (4 N·V)` is `f · N·L`: the microfacet denominator's `N·L` cancels
/// the cosine, which is what makes this the function a linearly transformed
/// cosine is fitted to. `G` is Smith height-correlated, spelled as
/// `1 / (1 + Λv + Λl)` — the same visibility `ggx_lobe` writes as
/// `0.5 / (λv + λl)`, so the table describes the lobe this engine actually
/// shades with rather than the one a reference implementation ships.
fn ggx_eval(view: [f64; 3], light: [f64; 3], alpha: f64) -> (f64, f64) {
    if view[2] <= 0.0 || light[2] <= 0.0 {
        return (0.0, 0.0);
    }
    let lambda = |cosine: f64| {
        if cosine >= 1.0 {
            return 0.0;
        }
        // `1 / (α tan θ)` with `tan θ = sqrt(1 - c²) / c`, written without the
        // trigonometry the identity removes.
        let tangent = (1.0 - cosine * cosine).max(0.0).sqrt() / cosine;
        let a = 1.0 / (alpha * tangent).max(1e-300);
        0.5 * (-1.0 + (1.0 + 1.0 / (a * a)).sqrt())
    };
    let lambda_v = lambda(view[2]);
    let lambda_l = lambda(light[2]);
    let geometry = 1.0 / (1.0 + lambda_v + lambda_l);

    let half = normalize([view[0] + light[0], view[1] + light[1], view[2] + light[2]]);
    let slope_x = half[0] / half[2];
    let slope_y = half[1] / half[2];
    let mut distribution = 1.0 / (1.0 + (slope_x * slope_x + slope_y * slope_y) / (alpha * alpha));
    distribution *= distribution;
    distribution /= std::f64::consts::PI * alpha * alpha * half[2].powi(4);

    let pdf = (distribution * half[2] / (4.0 * dot(view, half))).abs();
    (distribution * geometry / (4.0 * view[2]), pdf)
}

/// A direction drawn from the lobe's own distribution, by sampling a slope and
/// reflecting the view about the half-vector it names.
fn ggx_sample(view: [f64; 3], alpha: f64, u1: f64, u2: f64) -> [f64; 3] {
    let phi = std::f64::consts::TAU * u1;
    let radius = alpha * (u2 / (1.0 - u2).max(1e-300)).sqrt();
    let half = normalize([radius * phi.cos(), radius * phi.sin(), 1.0]);
    let along = 2.0 * dot(half, view);
    [
        -view[0] + along * half[0],
        -view[1] + along * half[1],
        -view[2] + along * half[2],
    ]
}

/// One fitted lobe: the transform, its inverse, and the two scalars the split
/// Fresnel needs.
#[derive(Clone, Copy, Debug)]
struct Lobe {
    magnitude: f64,
    m11: f64,
    m22: f64,
    m13: f64,
    frame: Mat3,
    transform: Mat3,
    inverse: Mat3,
    det: f64,
}

impl Lobe {
    /// Rebuilds [`Lobe::transform`] and its inverse from the three parameters
    /// and the frame.
    ///
    /// `M = F · S`, where `F`'s columns are the frame's axes and `S` scales the
    /// cosine lobe by `m11` across the view plane, by `m22` across the other
    /// axis, and tilts its wide axis out of the frame's plane by `m13`. That is
    /// the paper's three-parameter isotropic form: a fourth would let the lobe
    /// rotate about the normal, which an isotropic BRDF never asks for.
    ///
    /// **The shear is on the `x` axis rather than on the pole**, which is the
    /// one place this transcription had to choose. Both placements fit the lobe
    /// about equally well — measured, the pointwise disagreement with the lobe
    /// differs by a part in twenty — but tilting the pole leaves an inverse
    /// whose largest entry reaches 102, where tilting the wide axis keeps every
    /// entry under 2. A well-conditioned inverse is what the half floats of
    /// [`texels`](crate::ltc::texels) want, and it is what makes an entry's precision a relative
    /// question rather than an absolute one.
    fn update(&mut self) {
        let scale: Mat3 = [
            [self.m11, 0.0, 0.0],
            [0.0, self.m22, 0.0],
            [self.m13, 0.0, 1.0],
        ];
        self.transform = multiply(&self.frame, &scale);
        self.inverse = invert(&self.transform);
        self.det = determinant(&self.transform).abs();
    }

    /// The fitted distribution at `light`, on the same scale [`ggx_eval`]
    /// returns.
    fn eval(&self, light: [f64; 3]) -> f64 {
        let original = normalize(apply(&self.inverse, light));
        let back = apply(&self.transform, original);
        let length = dot(back, back).max(1e-300).sqrt();
        let jacobian = self.det / (length * length * length);
        let cosine = original[2].max(0.0) / std::f64::consts::PI;
        self.magnitude * cosine / jacobian.max(1e-300)
    }

    /// A direction drawn from the fitted distribution: a cosine-weighted
    /// direction put through the transform.
    fn sample(&self, u1: f64, u2: f64) -> [f64; 3] {
        let cos_theta = u1.sqrt();
        let sin_theta = (1.0 - u1).max(0.0).sqrt();
        let phi = std::f64::consts::TAU * u2;
        normalize(apply(
            &self.transform,
            [sin_theta * phi.cos(), sin_theta * phi.sin(), cos_theta],
        ))
    }
}

/// The lobe's magnitude, its Fresnel term and the direction it points, all from
/// one stratified sweep of its own density.
///
/// The magnitude is `∫ f cos` — the same directional albedo
/// [`crate::dfg::directional_albedo`] holds, which
/// `the_fit_s_magnitude_is_the_dfg_table_s_albedo` is what checks. The average
/// direction is what the fit's frame is built around: a GGX lobe seen at a
/// grazing angle points away from the mirror direction, and a fit that assumed
/// otherwise would spend its three parameters correcting for it.
pub(super) fn average_terms(view: [f64; 3], alpha: f64) -> (f64, f64, [f64; 3]) {
    let mut magnitude = 0.0f64;
    let mut fresnel = 0.0f64;
    let mut direction = [0.0f64; 3];
    let count = LTC_SAMPLES as usize;
    for j in 0..count {
        for i in 0..count {
            let u1 = (i as f64 + 0.5) / count as f64;
            let u2 = (j as f64 + 0.5) / count as f64;
            let light = ggx_sample(view, alpha, u1, u2);
            let (value, pdf) = ggx_eval(view, light, alpha);
            if pdf <= 0.0 {
                continue;
            }
            let weight = value / pdf;
            let half = normalize([view[0] + light[0], view[1] + light[1], view[2] + light[2]]);
            let grazing = (1.0 - dot(view, half)).max(0.0);
            let grazing2 = grazing * grazing;
            magnitude += weight;
            fresnel += weight * grazing2 * grazing2 * grazing;
            for (slot, value) in direction.iter_mut().zip(light) {
                *slot += weight * value;
            }
        }
    }
    let total = (count * count) as f64;
    // The `y` of the average direction is zero for an isotropic lobe with the
    // view in the `xz` plane, and what the sweep leaves there is quadrature
    // noise. Zeroing it rather than normalising it away keeps the frame in the
    // plane the fit assumes it is in.
    direction[1] = 0.0;
    (magnitude / total, fresnel / total, normalize(direction))
}

/// How far the fitted lobe is from the real one, as the paper measures it.
///
/// The cube of the absolute difference, integrated with multiple importance
/// sampling over both densities. The cube rather than the square is the
/// paper's choice and it matters: it weights the lobe's peak, which is what a
/// highlight's shape is, over the tail, which is what its energy is — and the
/// energy is already exact by construction, because the magnitude comes out of
/// [`average_terms`] rather than out of the fit.
fn fit_error(lobe: &Lobe, view: [f64; 3], alpha: f64) -> f64 {
    let mut error = 0.0f64;
    let count = LTC_SAMPLES as usize;
    for j in 0..count {
        for i in 0..count {
            let u1 = (i as f64 + 0.5) / count as f64;
            let u2 = (j as f64 + 0.5) / count as f64;
            for light in [lobe.sample(u1, u2), ggx_sample(view, alpha, u1, u2)] {
                let (value, pdf_brdf) = ggx_eval(view, light, alpha);
                let fitted = lobe.eval(light);
                let pdf_lobe = if lobe.magnitude > 0.0 {
                    fitted / lobe.magnitude
                } else {
                    0.0
                };
                let denominator = pdf_lobe + pdf_brdf;
                if denominator <= 0.0 {
                    continue;
                }
                let difference = (value - fitted).abs();
                error += difference * difference * difference / denominator;
            }
        }
    }
    error / (count * count) as f64
}

/// Nelder-Mead over the fit's three parameters.
///
/// The downhill simplex method (Nelder and Mead, 1965) in its textbook form:
/// reflect the worst vertex through the centroid of the others, expand if that
/// was an improvement on the best, contract if it was not an improvement on the
/// second worst, and shrink the whole simplex towards the best if the
/// contraction failed too. **Derivative-free**, which is the reason it is here:
/// the objective is a Monte Carlo estimate and has no gradient worth taking.
///
/// Deterministic from `start` — the initial simplex is `start` and `start`
/// displaced by [`FIT_STEP`] along each axis, in that order — so the table is a
/// function of this crate's source and of nothing about the machine that cooks
/// it.
fn nelder_mead(start: [f64; 3], mut objective: impl FnMut([f64; 3]) -> f64) -> [f64; 3] {
    let mut simplex = [start; 4];
    for axis in 0..3 {
        simplex[axis + 1][axis] += FIT_STEP;
    }
    let mut values = simplex.map(&mut objective);

    for _ in 0..LTC_FIT_STEPS {
        // Order by value; four vertices, so an insertion sort is the whole of
        // it and it keeps the pairing with `values` obvious.
        for i in 1..4 {
            let mut j = i;
            while j > 0 && values[j - 1] > values[j] {
                values.swap(j - 1, j);
                simplex.swap(j - 1, j);
                j -= 1;
            }
        }

        let spread = (values[3] - values[0]).abs();
        if spread <= FIT_TOLERANCE * (values[0].abs() + values[3].abs() + FIT_TOLERANCE) {
            break;
        }

        let mut centroid = [0.0f64; 3];
        for vertex in &simplex[..3] {
            for (slot, value) in centroid.iter_mut().zip(vertex) {
                *slot += value / 3.0;
            }
        }
        let along = |factor: f64| {
            let mut point = [0.0f64; 3];
            for (index, slot) in point.iter_mut().enumerate() {
                *slot = centroid[index] + factor * (centroid[index] - simplex[3][index]);
            }
            point
        };

        let reflected = along(1.0);
        let reflected_value = objective(reflected);
        if reflected_value < values[0] {
            let expanded = along(2.0);
            let expanded_value = objective(expanded);
            let (point, value) = if expanded_value < reflected_value {
                (expanded, expanded_value)
            } else {
                (reflected, reflected_value)
            };
            simplex[3] = point;
            values[3] = value;
            continue;
        }
        if reflected_value < values[2] {
            simplex[3] = reflected;
            values[3] = reflected_value;
            continue;
        }
        let contracted = along(-0.5);
        let contracted_value = objective(contracted);
        if contracted_value < values[3] {
            simplex[3] = contracted;
            values[3] = contracted_value;
            continue;
        }
        let best = simplex[0];
        for index in 1..4 {
            for (slot, value) in simplex[index].iter_mut().enumerate() {
                *value = best[slot] + 0.5 * (*value - best[slot]);
            }
            values[index] = objective(simplex[index]);
        }
    }

    let mut best = 0;
    for index in 1..4 {
        if values[index] < values[best] {
            best = index;
        }
    }
    simplex[best]
}

/// The identity, which is both the frame at normal incidence and the transform
/// a fit starts from.
const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Writes `params` into `lobe`, collapsing them where the slice is isotropic.
///
/// At normal incidence the lobe is rotationally symmetric about the normal, so
/// its shear is zero and its two scales are one scale. Fitting three parameters
/// to a two-parameter problem would leave the extra one wandering on a flat
/// direction of the objective, which is how a Nelder-Mead run ends somewhere a
/// neighbour's warm start cannot be taken from.
fn apply_params(lobe: &mut Lobe, params: [f64; 3], isotropic: bool) {
    let m11 = params[0].max(MIN_SCALE);
    if isotropic {
        lobe.m11 = m11;
        lobe.m22 = m11;
        lobe.m13 = 0.0;
    } else {
        lobe.m11 = m11;
        lobe.m22 = params[1].max(MIN_SCALE);
        lobe.m13 = params[2];
    }
    lobe.update();
}

/// The fitted inverse transform as the four numbers a texel holds.
///
/// Divided through by its middle entry, which the module header argues is free:
/// the polygon integral normalises every transformed vertex, so a positive
/// scale of the whole matrix cannot change its answer. The middle entry is
/// `1 / m22` and therefore always positive, so the division never flips a sign.
fn pack(inverse: &Mat3) -> [f32; 4] {
    let middle = inverse[1][1];
    let scale = 1.0
        / if middle.abs() < 1e-300 {
            1e-300
        } else {
            middle
        };
    [
        (inverse[0][0] * scale) as f32,
        (inverse[0][2] * scale) as f32,
        (inverse[2][0] * scale) as f32,
        (inverse[2][2] * scale) as f32,
    ]
}

/// The fit, run over the whole table.
///
/// The walk is the paper's and its order is load-bearing: **roughest first**,
/// because a rough lobe is nearly the cosine distribution the fit starts from,
/// and **head-on first within a row**, because that slice is isotropic and has
/// one parameter rather than three. Every texel after the first two starts from
/// its neighbour's answer, so no fit has far to walk and none of them needs a
/// global search.
///
/// Each texel is four steps:
///
/// 1. Sweep the lobe's own density for its magnitude, its Fresnel term and the
///    direction it points (`average_terms`).
/// 2. Build the frame around that direction — the paper's `T1`, `T2`, `L` — so
///    the three fitted parameters describe the lobe's *shape* rather than
///    where it points.
/// 3. Minimise `fit_error` over the three parameters with `nelder_mead`,
///    warm-started from the previous texel.
/// 4. Invert, normalise and pack (`pack`).
///
/// In `f64` throughout, for [`crate::dfg::bake`]'s reason.
#[must_use]
pub fn bake() -> Vec<[f32; 4]> {
    let mut table = vec![[0.0f32; 4]; LTC_SIZE * LTC_SIZE];
    // The head-on fit of the previous, rougher row — the only warm start that
    // crosses from one roughness to the next.
    let mut head_on_start = (1.0f64, 1.0f64);

    for roughness_index in (0..LTC_SIZE).rev() {
        let roughness = f64::from(axis_value(roughness_index)).max(LTC_MIN_ROUGHNESS);
        let alpha = roughness * roughness;
        let mut lobe = Lobe {
            magnitude: 1.0,
            m11: head_on_start.0,
            m22: head_on_start.1,
            m13: 0.0,
            frame: IDENTITY,
            transform: IDENTITY,
            inverse: IDENTITY,
            det: 1.0,
        };

        for n_dot_v_index in (0..LTC_SIZE).rev() {
            let n_dot_v = f64::from(axis_value(n_dot_v_index));
            let view = [(1.0 - n_dot_v * n_dot_v).max(0.0).sqrt(), 0.0, n_dot_v];
            let (magnitude, _fresnel, average) = average_terms(view, alpha);
            lobe.magnitude = magnitude;

            let head_on = n_dot_v_index == LTC_SIZE - 1;
            if head_on {
                lobe.frame = IDENTITY;
                lobe.m11 = head_on_start.0;
                lobe.m22 = head_on_start.1;
                lobe.m13 = 0.0;
            } else {
                // `T1`, `T2`, `L` as the paper's own fitter builds them: the
                // lobe's average direction is the frame's `z`, and the other
                // two follow from it because the view stays in the `xz` plane.
                let axis_z = average;
                let axis_x = [axis_z[2], 0.0, -axis_z[0]];
                lobe.frame = [
                    [axis_x[0], 0.0, axis_z[0]],
                    [0.0, 1.0, axis_z[1]],
                    [axis_x[2], 0.0, axis_z[2]],
                ];
            }
            lobe.update();

            let start = [lobe.m11, lobe.m22, lobe.m13];
            let mut trial = lobe;
            let result = nelder_mead(start, |params| {
                apply_params(&mut trial, params, head_on);
                fit_error(&trial, view, alpha)
            });
            apply_params(&mut lobe, result, head_on);

            table[roughness_index * LTC_SIZE + n_dot_v_index] = pack(&lobe.inverse);
            if head_on {
                head_on_start = (lobe.m11, lobe.m22);
            }
        }
    }
    table
}

/// [`bake`]'s output as the bytes `tables/ltc.bin` holds.
#[must_use]
pub fn bake_bytes() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(LTC_BYTES);
    for entry in bake() {
        for value in entry {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}
