use super::*;
use crate::probe_visibility::ProbeVisibility;
use std::f32::consts::PI;

/// Samples of a sphere, as `(direction, solid_angle)` pairs.
///
/// A uniform grid in `cos θ` and `φ`, which is a partition of *equal* solid
/// angles — the projection integrand is a polynomial of degree two at most,
/// so a grid this simple resolves it to well inside the tolerances below.
fn sphere(rings: usize, sectors: usize) -> Vec<([f32; 3], f32)> {
    let mut samples = Vec::with_capacity(rings * sectors);
    let solid_angle = 4.0 * PI / (rings * sectors) as f32;
    for ring in 0..rings {
        // Cell centres, so no sample lands on a pole where `sin θ` is zero
        // and the ring degenerates.
        let cos_theta = 1.0 - 2.0 * (ring as f32 + 0.5) / rings as f32;
        let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
        for sector in 0..sectors {
            let phi = 2.0 * PI * (sector as f32 + 0.5) / sectors as f32;
            samples.push((
                [sin_theta * phi.cos(), sin_theta * phi.sin(), cos_theta],
                solid_angle,
            ));
        }
    }
    samples
}

/// The body of the Slang function `signature` declares in `source`, braces
/// included — what the two verbatim-copy tests below compare.
///
/// # Panics
///
/// If `source` does not declare `signature`, or the body never closes.
fn slang_body(name: &str, source: &str, signature: &str) -> String {
    let at = source
        .find(signature)
        .unwrap_or_else(|| panic!("{name} does not declare `{signature}`"));
    let open = source[at..]
        .find('{')
        .unwrap_or_else(|| panic!("{name}'s `{signature}` has no body"))
        + at;
    let mut depth = 0usize;
    for (offset, byte) in source[open..].bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return source[open..open + offset + 1].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("{name}'s `{signature}` never closes its body")
}

/// Unit vectors that are not axis-aligned, so a coefficient permuted
/// between lanes is a different answer rather than the same one.
fn directions() -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    for sample in sphere(7, 11) {
        out.push(sample.0);
    }
    out
}

/// **Ramamoorthi & Hanrahan's `Â₀ = π`, as the statement a frame can be
/// wrong about**: an environment of constant radiance `L` reaches every
/// surface as an irradiance of `πL`, whichever way it faces.
///
/// The expected value is written here from the paper rather than taken from
/// [`TRANSFER_L0`], so what this checks is the *projection* — the product
/// of the transfer coefficient and two basis normalisations, which is the
/// arithmetic that would go wrong silently.
///
/// **The tolerance is quadrature error and `f32` summation, not slack in
/// the claim.** The largest miss over these directions is under `1e-4` on a
/// channel whose exact answer is `2π`, where a transfer coefficient wrong by
/// one per cent misses by two orders of magnitude more — shown by
/// perturbing it and watching this go red.
#[test]
fn a_constant_environment_integrates_to_pi_times_its_radiance() {
    let radiance = [0.25f32, 0.5, 2.0];
    let mut probe = GpuProbe::ZERO;
    for (direction, solid_angle) in sphere(64, 128) {
        probe.accumulate(direction, radiance, solid_angle);
    }

    for normal in directions() {
        let irradiance = probe.irradiance(normal);
        for channel in 0..3 {
            let expected = PI * radiance[channel];
            assert!(
                (irradiance[channel] - expected).abs() < 1e-3,
                "channel {channel} facing {normal:?} received {} and a constant \
                 environment integrates to {expected}",
                irradiance[channel]
            );
        }
    }
}

/// **The L1 band's transfer coefficient is `2π/3`**, checked on the one
/// environment L1 represents with no truncation error at all.
///
/// A radiance field `L(ω) = b + c(ω·u)` is exactly a constant band and a
/// linear band, so the paper's two coefficients give the irradiance
/// exactly: `E(n) = πb + (2π/3)c(u·n)`. Both numbers are written out here
/// rather than read from this module, for the reason the constant-band test
/// gives — and this is the one that pins `Â₁`, because a probe filled from
/// a constant environment has no linear band to be wrong about.
///
/// `b` is large enough to keep the field non-negative everywhere, so this
/// is a radiance field rather than an algebraic identity. The tolerance is
/// the constant-band test's, for the same reason and with the same margin:
/// the observed miss is under `2e-4` where `Â₁` wrong by one per cent misses
/// by `1.3e-2`.
#[test]
fn the_linear_band_transfers_through_two_pi_over_three() {
    let source = [0.6f32, 0.8, 0.0];
    let (constant, linear) = (2.0f32, 1.5f32);
    let mut probe = GpuProbe::ZERO;
    for (direction, solid_angle) in sphere(64, 128) {
        let along = direction[0] * source[0] + direction[1] * source[1] + direction[2] * source[2];
        let radiance = constant + linear * along;
        assert!(radiance >= 0.0, "the field must be a radiance");
        probe.accumulate(direction, [radiance; 3], solid_angle);
    }

    for normal in directions() {
        let along = normal[0] * source[0] + normal[1] * source[1] + normal[2] * source[2];
        let expected = PI * constant + (2.0 * PI / 3.0) * linear * along;
        let irradiance = probe.irradiance(normal);
        assert!(
            (irradiance[0] - expected).abs() < 1e-3,
            "facing {normal:?} received {} and the paper's coefficients give {expected}",
            irradiance[0]
        );
        assert_eq!(
            irradiance[0], irradiance[1],
            "three equal channels must integrate alike"
        );
    }
}

/// Stored probe coefficients are irradiance, so a specular lookup must undo
/// the constant-band transfer instead of directly evaluating its `w` lane.
#[test]
fn a_constant_irradiance_probe_decodes_to_its_radiance() {
    let radiance = [0.25f32, 0.5, 2.0];
    let probe = GpuProbe {
        sh_r: [0.0, 0.0, 0.0, TRANSFER_L0 * radiance[0]],
        sh_g: [0.0, 0.0, 0.0, TRANSFER_L0 * radiance[1]],
        sh_b: [0.0, 0.0, 0.0, TRANSFER_L0 * radiance[2]],
    };

    for direction in directions() {
        let decoded = probe.radiance(direction);
        for channel in 0..3 {
            assert!(
                (decoded[channel] - radiance[channel]).abs() < 1e-6,
                "channel {channel} facing {direction:?} decoded {} instead of {}",
                decoded[channel],
                radiance[channel]
            );
        }
    }
}

/// A specular lookup also has to undo the linear band's different transfer;
/// direct evaluation scales the constant and linear terms by `π` and `2π/3`.
#[test]
fn a_linear_irradiance_probe_decodes_to_its_radiance() {
    let source = [0.6f32, 0.8, 0.0];
    let (constant, linear) = (2.0f32, 1.5f32);
    let band = [
        TRANSFER_L1 * linear * source[0],
        TRANSFER_L1 * linear * source[1],
        TRANSFER_L1 * linear * source[2],
        TRANSFER_L0 * constant,
    ];
    let probe = GpuProbe {
        sh_r: band,
        sh_g: band,
        sh_b: band,
    };

    for direction in [source, [-source[0], -source[1], -source[2]]] {
        let expected = constant
            + linear
                * (direction[0] * source[0] + direction[1] * source[1] + direction[2] * source[2]);
        let decoded = probe.radiance(direction);
        for channel in decoded {
            assert!(
                (channel - expected).abs() < 1e-6,
                "facing {direction:?} decoded {channel} instead of {expected}"
            );
        }
    }
}

/// **A probe is brightest facing its light and darkest facing away**, which
/// is the directionality the whole row exists for — and the far side is
/// where the truncation rings negative and the clamp is what stops it.
#[test]
fn a_single_source_peaks_towards_it_and_is_clamped_away_from_it() {
    let source = [0.0f32, 0.0, 1.0];
    let mut probe = GpuProbe::ZERO;
    probe.accumulate(source, [1.0; 3], 0.5);

    let towards = probe.irradiance(source)[0];
    let across = probe.irradiance([1.0, 0.0, 0.0])[0];
    let away = probe.irradiance([0.0, 0.0, -1.0])[0];
    assert!(
        towards > across && across > away,
        "a probe lit from one direction must fall off away from it: \
         {towards} / {across} / {away}"
    );
    assert_eq!(
        away, 0.0,
        "L1 rings negative behind a source, and the clamp is what stops a \
         surface subtracting light"
    );
    // The ringing is real rather than hypothetical, so the clamp is doing
    // something: the unclamped series *is* negative there.
    let unclamped = probe.sh_b[3] - probe.sh_b[2];
    assert!(unclamped < 0.0, "got {unclamped}");
}

/// **The degenerate volume adds exactly zero**, at every position and every
/// normal — the property every existing golden staying byte-identical rests
/// on.
///
/// Exact equality rather than a tolerance, because that is the claim: `x +
/// 0.0 == x` on every target, and anything else moves a frame.
#[test]
fn a_zero_volume_adds_exactly_zero() {
    let volume = ProbeVolume::default();
    assert_eq!(volume.total(), 0);
    for position in [[0.0; 3], [1.0, -2.0, 3.5], [-1e4, 1e4, 0.0]] {
        for normal in directions() {
            assert_eq!(
                irradiance_at(&volume, &[], &ProbeVisibility::NONE, position, normal),
                [0.0; 3],
                "at {position:?} facing {normal:?}"
            );
        }
    }
    // And a table that *has* rows, since the renderer creates one of at
    // least a row whatever the scene: the volume is what makes it zero, not
    // the table being empty.
    let bright = GpuProbe {
        sh_r: [1.0, 2.0, 3.0, 4.0],
        sh_g: [5.0, 6.0, 7.0, 8.0],
        sh_b: [9.0, 10.0, 11.0, 12.0],
    };
    assert_ne!(bright.irradiance([0.0, 0.0, 1.0]), [0.0; 3]);
    assert_eq!(
        irradiance_at(
            &volume,
            &[bright],
            &ProbeVisibility::NONE,
            [3.0, 4.0, 5.0],
            [0.0, 0.0, 1.0],
        ),
        bright.irradiance([0.0, 0.0, 1.0]),
        "a one-row table is addressed even by the degenerate volume, so what \
         makes a probe-less scene add nothing is the row being zero"
    );
}

/// **The far corner of a cell weighs exactly zero at the boundary where the
/// cell index changes**, which is the whole of the design's determinism
/// argument for the grid.
///
/// Two rasterisers can land either side of an integer grid coordinate. The
/// one in cell `i` at fraction ≈1 and the one in cell `i+1` at fraction ≈0
/// have to compute the same value, and they do because the blend at zero
/// returns its first argument bit for bit.
#[test]
fn a_cell_boundary_is_continuous() {
    let volume = ProbeVolume {
        origin: [0.0; 3],
        inv_spacing: [1.0; 3],
        counts: [3, 1, 1],
        levels: 1,
        steps: ProbeSteps::default(),
    };
    let probes: Vec<GpuProbe> = (0..3)
        .map(|n| {
            let base = n as f32;
            GpuProbe {
                sh_r: [base, base + 0.125, base + 0.25, base + 0.375],
                sh_g: [base + 0.5, base + 0.625, base + 0.75, base + 0.875],
                sh_b: [base + 1.0, base + 1.125, base + 1.25, base + 1.375],
            }
        })
        .collect();
    let normal = [0.0, 0.0, 1.0];

    // Exactly on the boundary, the value is probe 1's own — the far corner
    // of the cell below carries weight zero and the near corner of the cell
    // above carries all of it.
    assert_eq!(
        irradiance_at(
            &volume,
            &probes,
            &ProbeVisibility::NONE,
            [1.0, 0.0, 0.0],
            normal
        ),
        probes[1].irradiance(normal)
    );
    // And the two sides converge on it rather than jumping.
    let below = irradiance_at(
        &volume,
        &probes,
        &ProbeVisibility::NONE,
        [1.0 - 1e-6, 0.0, 0.0],
        normal,
    );
    let above = irradiance_at(
        &volume,
        &probes,
        &ProbeVisibility::NONE,
        [1.0 + 1e-6, 0.0, 0.0],
        normal,
    );
    for channel in 0..3 {
        assert!(
            (below[channel] - above[channel]).abs() < 1e-4,
            "channel {channel}: {below:?} against {above:?}"
        );
    }
    // The grid really is interpolating, or the two assertions above would
    // hold for a lookup that ignored the position entirely.
    assert_ne!(
        irradiance_at(
            &volume,
            &probes,
            &ProbeVisibility::NONE,
            [0.5, 0.0, 0.0],
            normal
        ),
        probes[0].irradiance(normal)
    );
    assert_ne!(
        irradiance_at(
            &volume,
            &probes,
            &ProbeVisibility::NONE,
            [0.5, 0.0, 0.0],
            normal
        ),
        probes[1].irradiance(normal)
    );
}

/// A probe's index is `x`-fastest, and every axis of the grid is
/// addressable — a volume that read `z` where it meant `x` would light a
/// room from the wrong wall and still be a picture.
#[test]
fn a_probes_index_is_x_fastest() {
    let volume = ProbeVolume {
        origin: [0.0; 3],
        inv_spacing: [1.0; 3],
        counts: [2, 3, 4],
        levels: 1,
        steps: ProbeSteps::default(),
    };
    assert_eq!(volume.total(), 24);
    let probes: Vec<GpuProbe> = (0..24)
        .map(|n| GpuProbe {
            sh_r: [0.0, 0.0, 0.0, n as f32],
            ..GpuProbe::ZERO
        })
        .collect();
    // The constant band alone, so the irradiance a normal reads back is the
    // row's own number.
    let at = |x: f32, y: f32, z: f32| {
        irradiance_at(
            &volume,
            &probes,
            &ProbeVisibility::NONE,
            [x, y, z],
            [1.0, 0.0, 0.0],
        )[0]
    };
    assert_eq!(at(0.0, 0.0, 0.0), 0.0);
    assert_eq!(at(1.0, 0.0, 0.0), 1.0, "x steps by one row");
    assert_eq!(at(0.0, 1.0, 0.0), 2.0, "y steps by the x count");
    assert_eq!(
        at(0.0, 0.0, 1.0),
        6.0,
        "z steps by the x count times the y count"
    );
    assert_eq!(at(1.0, 2.0, 3.0), 23.0, "the far corner is the last row");
    // Outside the grid clamps to its surface rather than wrapping.
    assert_eq!(at(-5.0, -5.0, -5.0), 0.0);
    assert_eq!(at(50.0, 50.0, 50.0), 23.0);
}

/// A row survives the round trip through the bytes a buffer holds, and the
/// three channels land in three different places.
#[test]
fn a_probe_row_round_trips_through_its_bytes() {
    let probe = GpuProbe {
        sh_r: [1.0, 2.0, 3.0, 4.0],
        sh_g: [5.0, 6.0, 7.0, 8.0],
        sh_b: [9.0, 10.0, 11.0, 12.0],
    };
    let bytes = probe.to_bytes();
    assert_eq!(bytes.len(), PROBE_STRIDE);
    assert_eq!(GpuProbe::from_bytes(&bytes), probe);
    // Each channel at its own offset, so a writer that put one band twice
    // is a different byte string rather than the same one.
    assert_eq!(&bytes[0..4], &1.0f32.to_le_bytes());
    assert_eq!(&bytes[12..16], &4.0f32.to_le_bytes());
    assert_eq!(&bytes[16..20], &5.0f32.to_le_bytes());
    assert_eq!(&bytes[32..36], &9.0f32.to_le_bytes());
    assert_eq!(&bytes[44..48], &12.0f32.to_le_bytes());
    assert_eq!(GpuProbe::ZERO.to_bytes(), [0u8; PROBE_STRIDE]);
    assert_eq!(GpuProbe::default(), GpuProbe::ZERO);
}

/// The clipmap header's rows, at the offsets the shader's block puts them —
/// including the count lane the shader clamps its fetches against and the
/// per-level rows it reads instead of deriving.
///
/// **Scrolled, and by a different number of steps per level**, so a header
/// that wrote one level's offset into another's row, or wrote the signed
/// step where the reduced one belongs, is a different byte string rather
/// than the same one.
#[test]
fn the_clipmap_header_is_the_counts_the_level_row_and_a_trio_per_level() {
    let mut steps = ProbeSteps::default();
    steps[0] = [1, -1, 4];
    steps[1] = [0, 2, -5];
    let volume = ProbeVolume {
        origin: [1.0, 2.0, 3.0],
        inv_spacing: [0.25, 0.5, 0.75],
        counts: [3, 3, 3],
        levels: 2,
        steps,
    };
    let bytes = volume.to_bytes();
    assert_eq!(bytes.len(), PROBE_VOLUME_BYTES);
    let float_at = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().expect("4"));
    let word_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4"));
    assert_eq!([word_at(0), word_at(4), word_at(8)], volume.counts);
    assert_eq!(
        word_at(12),
        54,
        "the counts' fourth lane carries the rows the whole clipmap holds"
    );
    assert_eq!(
        [word_at(16), word_at(20)],
        [2, 27],
        "the level row carries the live level count and one level's rows"
    );
    assert_eq!(
        [word_at(24), word_at(28)],
        [0, 0],
        "the level row's last two lanes are padding"
    );

    // Every level's own pair, against the accessors that decide them — so a
    // header written in the wrong order, or with a level's rows swapped, is
    // a different value rather than the same one.
    let origins = 32;
    let inv_spacings = origins + 16 * PROBE_LEVELS;
    for level in 0..PROBE_LEVELS as u32 {
        let live = level < volume.level_count();
        let origin = if live {
            volume.level_origin(level)
        } else {
            [0.0; 3]
        };
        let inv_spacing = if live {
            volume.level_inv_spacing(level)
        } else {
            [0.0; 3]
        };
        let row = origins + 16 * level as usize;
        assert_eq!(
            [float_at(row), float_at(row + 4), float_at(row + 8)],
            origin,
            "level {level}'s origin"
        );
        assert_eq!(
            float_at(row + 12),
            0.0,
            "an origin's fourth lane is padding"
        );
        let row = inv_spacings + 16 * level as usize;
        assert_eq!(
            [float_at(row), float_at(row + 4), float_at(row + 8)],
            inv_spacing,
            "level {level}'s reciprocal spacing"
        );
        assert_eq!(
            float_at(row + 12),
            0.0,
            "a spacing's fourth lane is padding"
        );
    }

    // The scroll offsets, reduced into `0..count` — a level that stepped
    // backwards writes the row it wrapped onto rather than a negative one,
    // which is the whole reason the reduction is on this side.
    let offsets = inv_spacings + 16 * PROBE_LEVELS;
    assert_eq!(
        [word_at(offsets), word_at(offsets + 4), word_at(offsets + 8)],
        [1, 2, 1],
        "level 0 stepped [1, -1, 4] over counts of three"
    );
    assert_eq!(
        [
            word_at(offsets + 16),
            word_at(offsets + 20),
            word_at(offsets + 24)
        ],
        [0, 2, 1],
        "level 1 stepped [0, 2, -5] over counts of three"
    );
    for level in 0..PROBE_LEVELS as u32 {
        let row = offsets + 16 * level as usize;
        let live = level < volume.level_count();
        assert_eq!(
            [word_at(row), word_at(row + 4), word_at(row + 8)],
            if live {
                volume.level_offset(level)
            } else {
                [0; 3]
            },
            "level {level}'s scroll offset"
        );
        assert_eq!(word_at(row + 12), 0, "an offset's fourth lane is padding");
    }

    // **Level 0 is the fields it was given, bit for bit**, once the scroll
    // is taken back out — which is what makes an unscrolled one-level volume
    // the uniform grid this type used to be.
    let still = ProbeVolume {
        steps: ProbeSteps::default(),
        ..volume
    };
    let unscrolled = still.to_bytes();
    let float_of = |at: usize| f32::from_le_bytes(unscrolled[at..at + 4].try_into().expect("4"));
    assert_eq!(
        [
            float_of(origins),
            float_of(origins + 4),
            float_of(origins + 8)
        ],
        volume.origin
    );
    assert_eq!(
        [
            float_at(inv_spacings),
            float_at(inv_spacings + 4),
            float_at(inv_spacings + 8)
        ],
        volume.inv_spacing,
        "a scroll moves a level's origin and never its spacing"
    );

    assert_eq!(
        ProbeVolume::default().to_bytes(),
        [0u8; PROBE_VOLUME_BYTES],
        "the degenerate volume is a block of zeroes, which is what an \
         unwritten uniform block already holds"
    );
}

/// A constant environment of radiance `level`, projected the only correct
/// way — so a row is distinguishable from every other and no coefficient is
/// written by hand.
fn constant_probe(radiance: [f32; 3]) -> GpuProbe {
    let solid_angle = 4.0 * PI / 6.0;
    let mut probe = GpuProbe::ZERO;
    for direction in [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ] {
        probe.accumulate(direction, radiance, solid_angle);
    }
    probe
}

/// A clipmap on the `x` axis alone: `counts` probes a level, spacing one at
/// level 0, and every level's rows one constant colour so the only thing
/// that can vary across a sweep is which level was read.
fn clipmap(counts: u32, levels: u32, radiances: &[[f32; 3]]) -> (ProbeVolume, Vec<GpuProbe>) {
    let volume = ProbeVolume {
        origin: [0.0, 0.0, 0.0],
        // `y` and `z` have no reciprocal, which is a grid one probe deep on
        // both — the shape every fixture in this tree already uses, and the
        // one the level pick has to treat as contained everywhere.
        inv_spacing: [1.0, 0.0, 0.0],
        counts: [counts, 1, 1],
        levels,
        steps: ProbeSteps::default(),
    };
    let mut rows = Vec::with_capacity(volume.total() as usize);
    for level in 0..volume.level_count() {
        for _ in 0..volume.per_level() {
            rows.push(constant_probe(radiances[level as usize]));
        }
    }
    assert_eq!(rows.len(), volume.total() as usize);
    (volume, rows)
}

/// **A coarser level is twice as wide, concentric, and level 0 is exactly
/// the fields the volume was given.**
///
/// The three claims the whole clipmap rests on. The last is the one that
/// cannot be approximate: a level-0 origin that had been through a centre
/// and back would move a one-level volume by a rounding level, and every
/// golden in the tree is a one-level volume.
#[test]
fn a_coarser_level_is_twice_as_wide_about_the_same_centre() {
    let volume = ProbeVolume {
        origin: [1.5, -2.25, 4.0],
        inv_spacing: [0.5, 0.25, 2.0],
        counts: [5, 3, 9],
        levels: 4,
        steps: ProbeSteps::default(),
    };
    assert_eq!(volume.level_origin(0), volume.origin);
    assert_eq!(volume.level_inv_spacing(0), volume.inv_spacing);
    assert_eq!(volume.level_row(0), 0);

    let centre = |level: u32| {
        let origin = volume.level_origin(level);
        let spacing = volume.level_spacing(level);
        let mut at = [0.0f32; 3];
        for axis in 0..3 {
            at[axis] = origin[axis] + 0.5 * (volume.counts[axis] - 1) as f32 * spacing[axis];
        }
        at
    };
    let middle = centre(0);
    for level in 1..volume.level_count() {
        assert_eq!(
            centre(level),
            middle,
            "level {level} is not centred where level 0 is"
        );
        for axis in 0..3 {
            assert_eq!(
                volume.level_spacing(level)[axis],
                volume.level_spacing(level - 1)[axis] * 2.0,
                "level {level} does not step twice as far as level {} on axis {axis}",
                level - 1
            );
        }
        assert_eq!(volume.level_row(level), level * volume.per_level());
    }
    assert_eq!(volume.total(), volume.per_level() * 4);
}

/// **The finest level that contains a point is the one it reads**, and the
/// coarsest takes the whole share however far out the point is.
///
/// The reach is the only input to the pick, so this is the pick's whole
/// contract: a level whose extent the point is inside, and a share of one
/// everywhere but the outer band.
#[test]
fn the_finest_level_that_contains_a_point_is_the_one_it_reads() {
    let volume = ProbeVolume {
        counts: [5, 1, 1],
        inv_spacing: [1.0, 0.0, 0.0],
        levels: 3,
        ..ProbeVolume::default()
    };
    // Well inside level 0, in its band, on its boundary, inside level 1,
    // and past the whole clipmap.
    for (reach, level, share) in [
        (0.0f32, 0u32, 1.0f32),
        (0.5, 0, 1.0),
        (0.75, 0, 1.0),
        (0.875, 0, 0.5),
        (1.0, 1, 1.0),
        (1.5, 1, 1.0),
        (1.75, 1, 0.5),
        (2.0, 2, 1.0),
        (17.0, 2, 1.0),
    ] {
        assert_eq!(
            volume.level_of(reach),
            (level, share),
            "a reach of {reach} must read level {level} at a share of {share}"
        );
    }
    // A volume of one level has nothing to blend towards and clamps, which
    // is the uniform grid this type used to be.
    let one = ProbeVolume {
        levels: 1,
        ..volume
    };
    for reach in [0.0f32, 0.9, 1.0, 40.0] {
        assert_eq!(one.level_of(reach), (0, 1.0));
    }
}

/// **The reach is one at a level's boundary and zero at its centre**, which
/// is what makes the pick above about the world rather than about a number.
///
/// An axis with no extent contributes nothing: the `y` and `z` of the
/// fixture below have no reciprocal spacing, and a point far off them is
/// still inside the level — which is the shape every probe fixture in this
/// tree has, and the one a naive division by a zero extent would answer
/// `inf` for.
#[test]
fn the_reach_is_one_on_a_levels_boundary() {
    let (volume, _) = clipmap(5, 2, &[[1.0; 3], [1.0; 3]]);
    // Level 0 spans `x` in 0..4 and its centre is 2.
    assert_eq!(volume.level_reach([2.0, 0.0, 0.0]), 0.0);
    assert_eq!(volume.level_reach([4.0, 0.0, 0.0]), 1.0);
    assert_eq!(volume.level_reach([0.0, 0.0, 0.0]), 1.0);
    assert_eq!(volume.level_reach([3.0, 0.0, 0.0]), 0.5);
    assert_eq!(volume.level_reach([6.0, 0.0, 0.0]), 2.0);
    assert_eq!(
        volume.level_reach([2.0, 900.0, -900.0]),
        0.0,
        "an axis with no extent has no boundary to be outside of"
    );
}

/// **A fragment walking across a level boundary does not step** — the whole
/// of what the band buys, as a measurement rather than an assertion.
///
/// The fixture is two levels of one constant colour each, so the trilinear
/// gather within a level is flat and the *only* thing that can move the
/// result across the sweep is the level blend. The observable is the largest
/// difference between two neighbouring samples of a line that crosses level
/// 0's boundary, against the whole distance the line travels.
///
/// It fails in both directions, which is what makes it a check rather than a
/// floor: a band of zero puts the whole distance into one step, and a blend
/// that did nothing leaves the ends equal and misses the travel below.
#[test]
fn a_level_boundary_does_not_step() {
    let (volume, rows) = clipmap(5, 2, &[[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
    let visibility = ProbeVisibility::NONE;
    // Level 0's boundary is at `x = 4` and its band opens at `x = 3.5`; the
    // sweep starts inside the flat part and ends outside the level.
    const FROM: f32 = 3.0;
    const TO: f32 = 4.5;
    const SAMPLES: usize = 301;
    let at = |sample: usize| {
        let x = FROM + (TO - FROM) * sample as f32 / (SAMPLES - 1) as f32;
        irradiance_at(&volume, &rows, &visibility, [x, 0.0, 0.0], [0.0, 1.0, 0.0])
    };
    let distance = |a: [f32; 3], b: [f32; 3]| {
        (0..3).fold(0.0f32, |worst, channel| {
            worst.max((a[channel] - b[channel]).abs())
        })
    };

    let mut step = 0.0f32;
    let mut previous = at(0);
    for sample in 1..SAMPLES {
        let value = at(sample);
        step = step.max(distance(previous, value));
        previous = value;
    }
    let travel = distance(at(0), at(SAMPLES - 1));
    eprintln!("crcbl probes: level sweep travels {travel:.4} in steps of at most {step:.4}");

    assert!(
        travel > 1.0,
        "the sweep must actually change level: it travelled {travel:.4}, which is a \
         blend that read one level the whole way"
    );
    // What an even ramp across the band takes per sample, read out of the
    // volume's own geometry rather than written down again: the band is
    // `LEVEL_BAND` of level 0's half-extent, and a ramp spreads the whole
    // travel evenly over it.
    let band = LEVEL_BAND * 0.5 * (volume.counts[0] - 1) as f32 * volume.level_spacing(0)[0];
    let ramp = travel * (TO - FROM) / ((SAMPLES - 1) as f32 * band);
    // Three times the ramp, which the run that landed this clears by a
    // factor of three and which a level *change* — the whole travel in one
    // step — misses by a factor of thirty.
    let ceiling = 3.0 * ramp;
    assert!(
        step <= ceiling,
        "one step of the sweep moved {step:.4} of a {travel:.4} travel, past the \
         {ceiling:.4} that is three times the {ramp:.4} an even ramp across the band \
         would take — the level changed rather than blended"
    );
}

/// **A one-level volume evaluates exactly one gather**, bit for bit the same
/// value the uniform grid gave.
///
/// The claim every golden in this tree rests on across the clipmap's
/// arrival, and it is an equality rather than a tolerance because the level
/// blend is the only thing between the two: with one level the share is one,
/// the coarse read is never taken, and the arithmetic is untouched.
#[test]
fn a_one_level_volume_is_the_level_it_has() {
    let (volume, rows) = clipmap(5, 1, &[[0.7, 0.3, 0.1]]);
    let visibility = ProbeVisibility::NONE;
    for x in [-3.0f32, 0.0, 1.25, 2.5, 4.0, 9.0] {
        let world = [x, 0.5, -0.5];
        let normal = [0.0, 1.0, 0.0];
        assert_eq!(
            irradiance_at(&volume, &rows, &visibility, world, normal),
            level_irradiance_at(&volume, &rows, &visibility, 0, world, normal),
            "at x = {x} a one-level volume read something other than its own level"
        );
    }
}

/// A count that would overflow the product saturates rather than wrapping
/// to something small — a wrapped total is a bound a fetch would pass.
#[test]
fn an_absurd_grid_saturates_its_total() {
    let volume = ProbeVolume {
        counts: [1 << 16, 1 << 16, 2],
        ..ProbeVolume::default()
    };
    assert_eq!(volume.total(), u32::MAX);
}

/// The block `mesh.slang` declares, member for member and in this order.
///
/// The offsets [`ProbeVolume::to_bytes`] writes are only right if the
/// shader's block puts the rows in the same order — swapping the origin
/// array and the spacing array produces a frame lit from somewhere else,
/// which is a picture.
///
/// **Every file that declares the block is checked**, not just the one that
/// reads it: `mesh_cluster.slang` and `mesh.slang` are one buffer, and
/// `ssr.slang` carries the same rows in its own.
#[test]
fn the_grid_header_matches_the_block_the_shaders_declare() {
    let declarations = [
        "uint4 probe_counts;",
        "uint4 probe_levels;",
        "float4 probe_level_origin[PROBE_LEVELS];",
        "float4 probe_level_inv_spacing[PROBE_LEVELS];",
        "uint4 probe_level_offset[PROBE_LEVELS];",
    ];
    for (name, source) in [
        ("mesh.slang", include_str!("../../shaders/mesh.slang")),
        (
            "mesh_cluster.slang",
            include_str!("../../shaders/mesh_cluster.slang"),
        ),
        ("ssr.slang", include_str!("../../shaders/ssr.slang")),
    ] {
        let mut previous = 0;
        for declaration in declarations {
            let at = source
                .find(declaration)
                .unwrap_or_else(|| panic!("{name} does not declare `{declaration}`"));
            assert!(
                at > previous,
                "{name} declares `{declaration}` in a different order than \
                 `to_bytes` writes it"
            );
            previous = at;
        }
        assert!(
            source.contains(&format!("static const uint PROBE_LEVELS = {PROBE_LEVELS};")),
            "{name} sizes the per-level arrays with a different level count \
             than this module writes rows for, so the block's later members \
             are at offsets the two sides disagree about"
        );
    }
    // And the row itself, whose three channels are what `PROBE_STRIDE`
    // measures.
    let source = include_str!("../../shaders/mesh.slang");
    for declaration in ["float4 sh_r;", "float4 sh_g;", "float4 sh_b;"] {
        assert!(
            source.contains(declaration),
            "mesh.slang does not declare `{declaration}`"
        );
    }
}

/// An empty volume is the common no-probe frame, so it must leave before
/// each fragment path starts the eight-corner gather. The total in the
/// fourth count lane is host-authored by [`ProbeVolume::to_bytes`]; testing
/// the guard at the function boundary also prevents a later refactor from
/// moving expensive level selection back in front of it.
#[test]
fn empty_probe_volumes_leave_before_the_shader_gathers() {
    for (name, source, signature, sentinel) in [
        (
            "mesh.slang",
            include_str!("../../shaders/mesh.slang"),
            "float3 probe_irradiance(float3 world_position, float3 normal)",
            "frame.probe_counts.w",
        ),
        (
            "ssr.slang",
            include_str!("../../shaders/ssr.slang"),
            "float3 probe_environment(float3 world_position, float3 normal, float3 direction)",
            "camera.probe_counts.w",
        ),
        (
            "water.slang",
            include_str!("../../shaders/water.slang"),
            "float3 probe_environment(float3 world_position, float3 normal, float3 direction)",
            "camera.probe_counts.w",
        ),
    ] {
        let body = slang_body(name, source, signature);
        let guard = format!("{{\n    if ({sentinel} == 0u)\n        return float3(0.0, 0.0, 0.0);");
        assert!(
            body.starts_with(&guard),
            "{name}'s `{signature}` does work before rejecting an empty probe volume"
        );
    }
}

/// **The shaders must name the same band this module does.**
///
/// Nothing else can catch a drift: both files compile with any value, and a
/// mismatch shows up only as a fragment whose diffuse and specular probe
/// reads fade between levels over different distances — a picture, and a
/// plausible one. Reading the source is the check, and the source is
/// hash-pinned by the manifest, so it is the same file the committed
/// artifact was built from.
#[test]
fn the_level_blend_constants_match_the_ones_the_shaders_declare() {
    let declaration = format!("static const float PROBE_LEVEL_BAND = {LEVEL_BAND};");
    for (name, source) in [
        ("mesh.slang", include_str!("../../shaders/mesh.slang")),
        ("ssr.slang", include_str!("../../shaders/ssr.slang")),
    ] {
        assert!(
            source.contains(&declaration),
            "{name} does not declare `{declaration}`; the clipmap's blend \
             band has drifted from the module that owns it"
        );
    }
}

/// **The two shaders pick a level with the same arithmetic, character for
/// character** — and it is the arithmetic
/// [`ProbeVolume::level_reach`] and [`ProbeVolume::level_of`] mirror.
///
/// `mesh.slang` evaluates its gather against a normal and `ssr.slang`
/// against a reflected direction, so the two evaluators are genuinely
/// different code; the *selection* in front of them is one rule, and a copy
/// of it that drifted would fade the diffuse and the specular reads between
/// different levels at the same point. This is `crate::ssr`'s
/// screen-space-helper guard applied to the clipmap, and it holds the bodies
/// rather than the declarations so each file's doc comment can say what that
/// file uses them for.
///
/// The weighting *within* a level is shared outright rather than merely
/// selected the same way — see `crate::probe_visibility`'s
/// `the_shaders_weigh_a_probe_the_way_this_module_does`.
#[test]
fn the_shaders_pick_a_level_the_way_this_module_does() {
    let mesh = include_str!("../../shaders/mesh.slang");
    let ssr = include_str!("../../shaders/ssr.slang");
    // The water surface's reflection picks a level with `ssr.slang`'s copy.
    let water = include_str!("../../shaders/water.slang");
    for signature in [
        "float probe_level_reach(float3 world_position, float3 origin, float3 inv_spacing, \
         float3 last)",
        "float2 probe_level_of(float reach, uint levels)",
    ] {
        let bodies: Vec<(&str, String)> = [
            ("mesh.slang", mesh),
            ("ssr.slang", ssr),
            ("water.slang", water),
        ]
        .into_iter()
        .map(|(name, source)| (name, slang_body(name, source, signature)))
        .collect();
        for body in &bodies[1..] {
            assert_eq!(
                bodies[0].1, body.1,
                "`{signature}` differs between {} and {}; the clipmap's level \
                 pick is copied verbatim and one copy has drifted",
                bodies[0].0, body.0
            );
        }
    }
}

/// **Both shaders wrap a scrolled cell with the body [`wrap`] mirrors**, to
/// the character.
///
/// The wrap is the whole of the toroidal addressing: drop it and every
/// fragment of a scrolled level reads the row of the probe that *used* to
/// stand there, which is a picture rather than an error. Nothing about the
/// compile catches that, and neither does a golden of an unscrolled scene,
/// so what pins it is this text and the device sweep
/// `crates/crcbl/tests/render_e2e.rs`'s
/// `a_scrolled_volume_reads_the_rows_the_mirror_does` runs beside it.
///
/// # How it was shown to fail
///
/// By deleting the compare from `mesh.slang`'s body — `return at;` — and
/// running this, which reported
///
/// > mesh.slang's `uint probe_wrap(uint cell, uint offset, uint count)` is
/// > not the body `crcbl_shaders::probe::wrap` mirrors; the clipmap's
/// > toroidal addressing has drifted
///
/// with the two bodies printed beside it; and by weakening it to
/// `at > count`, the off-by-one that leaves one cell of every axis reading
/// its neighbour's row, which this reported against the mirrored body in the
/// same words.
#[test]
fn the_shaders_wrap_a_scrolled_cell_the_way_this_module_does() {
    let signature = "uint probe_wrap(uint cell, uint offset, uint count)";
    // The body [`wrap`] is the mirror of, written here rather than read out
    // of either file: a drift the two shaders shared would otherwise agree
    // with itself.
    let mirrored = "{\n    uint at = cell + offset;\n    return at >= count ? at - count : at;\n}";
    for (name, source) in [
        ("mesh.slang", include_str!("../../shaders/mesh.slang")),
        ("ssr.slang", include_str!("../../shaders/ssr.slang")),
        ("water.slang", include_str!("../../shaders/water.slang")),
    ] {
        assert_eq!(
            slang_body(name, source, signature),
            mirrored,
            "{name}'s `{signature}` is not the body `crcbl_shaders::probe::wrap` \
             mirrors; the clipmap's toroidal addressing has drifted"
        );
    }
}

/// **A row is the cell plus the level's scroll offset, modulo the counts**
/// — swept over every cell of a small level and over offsets that reach
/// well past the counts in both directions.
///
/// [`ProbeVolume::row`] spends one compare where a remainder would do, and
/// this is what says the two are the same function: the expected value here
/// is `rem_euclid` of the *unreduced* step, so a reduction that dropped a
/// sign or a wrap that fired one cell early is a different row.
#[test]
fn a_scrolled_cell_lands_at_its_index_modulo_the_counts() {
    let counts = [3u32, 4, 5];
    for step in [-13i32, -7, -5, -4, -1, 0, 1, 3, 4, 5, 9, 20] {
        let mut steps = ProbeSteps::default();
        // A different step per axis off one sweep value, so a `row` that
        // used the `x` offset on every axis is a different answer.
        steps[0] = [step, step + 2, step - 3];
        let volume = ProbeVolume {
            origin: [0.0; 3],
            inv_spacing: [1.0; 3],
            counts,
            levels: 1,
            steps,
        };
        for z in 0..counts[2] {
            for y in 0..counts[1] {
                for x in 0..counts[0] {
                    let cell = [x, y, z];
                    let mut wrapped = [0u32; 3];
                    for axis in 0..3 {
                        let index = i64::from(cell[axis]) + i64::from(steps[0][axis]);
                        wrapped[axis] = index.rem_euclid(i64::from(counts[axis])) as u32;
                    }
                    let expected = (wrapped[2] * counts[1] + wrapped[1]) * counts[0] + wrapped[0];
                    assert_eq!(
                        volume.row(0, cell),
                        expected,
                        "cell {cell:?} of a level stepped {:?} landed in the wrong row",
                        steps[0]
                    );
                }
            }
        }
    }
}

/// **A step of `k` probes along one axis exposes exactly `k` slabs, and
/// every other probe is still addressable at the row it already had.**
///
/// The invalidation rule, both halves, because either alone passes for the
/// wrong reason: a rule that named every row would satisfy the first half
/// and re-capture the level, and a rule that named none would satisfy the
/// second and light the room with maps about somewhere else.
///
/// The retained half is checked against the volume *before* the step: the
/// probe now at cell `c` is the probe that was at cell `c + k`, and the
/// claim is that it stands in the same place and in the same row. That is
/// what makes the recapture a slab rather than a level.
///
/// # How it was shown to fail
///
/// By widening [`ProbeVolume::exposed`]'s retained test to `was >= -1` — one
/// slab too few, the departing slab counted as one that stayed — and running
/// this, which reported
///
/// > a step of -2 along axis 0 exposed 20 row(s), and the 2 slab(s) it moves
/// > are 40 probe(s) of this level
///
/// and, with the widening in the other direction (`was > 0`), the same
/// assertion the other way round — 60 row(s) against 40. The retained half
/// was shown by taking the world position check to the unscrolled volume,
/// which reported the probe that stayed standing a spacing from where it had
/// been.
#[test]
fn a_step_exposes_its_own_slabs_and_leaves_the_rest_where_they_were() {
    let counts = [3u32, 4, 5];
    let before = ProbeVolume {
        origin: [10.0, 20.0, 30.0],
        inv_spacing: [1.0 / 2.0, 1.0 / 4.0, 1.0 / 8.0],
        counts,
        levels: 1,
        steps: ProbeSteps::default(),
    };
    let slab = [
        counts[1] * counts[2],
        counts[0] * counts[2],
        counts[0] * counts[1],
    ];
    for axis in 0..3usize {
        for step in [-9i32, -2, -1, 1, 2, 9] {
            let mut steps = ProbeSteps::default();
            steps[0][axis] = step;
            let rows = before.exposed(&steps);
            let slabs = step.unsigned_abs().min(counts[axis]);
            assert_eq!(
                rows.len() as u32,
                slabs * slab[axis],
                "a step of {step} along axis {axis} exposed {} row(s), and the {slabs} \
                 slab(s) it moves are {} probe(s) of this level",
                rows.len(),
                slabs * slab[axis]
            );
            // No row twice, so the count above is a count of probes.
            let mut seen = rows.clone();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), rows.len(), "a row was exposed twice");

            let after = ProbeVolume { steps, ..before };
            let exposed: std::collections::BTreeSet<u32> = rows.into_iter().collect();
            for z in 0..counts[2] {
                for y in 0..counts[1] {
                    for x in 0..counts[0] {
                        let cell = [x, y, z];
                        let row = after.row(0, cell);
                        if exposed.contains(&row) {
                            continue;
                        }
                        // The cell this probe stood in before the step.
                        let mut was = cell;
                        was[axis] = u32::try_from(i64::from(cell[axis]) + i64::from(step))
                            .expect("a retained cell is inside the old level");
                        assert!(
                            was[axis] < counts[axis],
                            "cell {cell:?} was kept and its old cell {was:?} is outside \
                             the level it was in"
                        );
                        assert_eq!(
                            before.row(0, was),
                            row,
                            "the probe now at {cell:?} was at {was:?} and its row moved"
                        );
                        assert_eq!(
                            before.position(0, was),
                            after.position(0, cell),
                            "the probe now at {cell:?} was at {was:?} and it moved in world \
                             space, so its captured map is about somewhere else"
                        );
                    }
                }
            }
        }
    }
}

/// **A step on more than one axis exposes the union of its axes' slabs**,
/// which is fewer rows than the sum of them.
///
/// The corner probes are in two slabs at once, and a rule that added the
/// axes rather than taking their union would name them twice — which the
/// device would then capture twice, and which the `dedup` above would hide
/// if this case were never asked.
#[test]
fn a_step_on_two_axes_exposes_their_union() {
    let counts = [4u32, 4, 4];
    let volume = ProbeVolume {
        origin: [0.0; 3],
        inv_spacing: [1.0; 3],
        counts,
        levels: 1,
        steps: ProbeSteps::default(),
    };
    let mut steps = ProbeSteps::default();
    steps[0] = [1, 2, 0];
    let rows = volume.exposed(&steps);
    // The complement is the box of probes inside the old level on both
    // moved axes: 3 × 2 × 4.
    let kept = (counts[0] - 1) * (counts[1] - 2) * counts[2];
    assert_eq!(
        rows.len() as u32,
        counts[0] * counts[1] * counts[2] - kept,
        "a step of [1, 2, 0] over a 4×4×4 level keeps a 3×2×4 box"
    );
    let summed = counts[1] * counts[2] + 2 * counts[0] * counts[2];
    assert!(
        (rows.len() as u32) < summed,
        "a step of [1, 2, 0] exposed {} row(s), which is the {summed} its two axes' \
         slabs come to when the corners they share are counted twice",
        rows.len()
    );
}

/// **A whole level's worth of steps exposes the whole level**, and so does
/// any step past it — the same arithmetic rather than a special case.
#[test]
fn a_step_past_the_level_exposes_all_of_it() {
    let counts = [3u32, 3, 3];
    let volume = ProbeVolume {
        origin: [0.0; 3],
        inv_spacing: [1.0; 3],
        counts,
        levels: 2,
        steps: ProbeSteps::default(),
    };
    for step in [3i32, 4, 100, -3, -50] {
        let mut steps = ProbeSteps::default();
        steps[0][0] = step;
        assert_eq!(
            volume.exposed(&steps).len() as u32,
            volume.per_level(),
            "a step of {step} over three probes left something addressable"
        );
    }
}

/// **The follow re-centres every level on the point, by whole steps of that
/// level's own spacing** — and a level twice as coarse takes half as many.
///
/// The claim that makes the scroll toroidal at all: the centre lands within
/// half a spacing of the point, which is the nearest a whole step can get,
/// and a coarser level is coarser rather than merely further.
#[test]
fn a_follow_centres_each_level_within_half_a_step_of_the_point() {
    let mut volume = ProbeVolume {
        origin: [0.0; 3],
        inv_spacing: [1.0 / 2.0, 1.0, 1.0 / 4.0],
        counts: [5, 5, 5],
        levels: 3,
        steps: ProbeSteps::default(),
    };
    let authored = volume.centre();
    for point in [
        [0.0f32, 0.0, 0.0],
        [1.0, -3.0, 17.0],
        [-40.0, 8.5, -0.75],
        [123.0, -64.0, 250.0],
    ] {
        volume.follow(point);
        for level in 0..volume.level_count() {
            let spacing = volume.level_spacing(level);
            // The level's own centre, which is its origin plus half its
            // extent — the same point `centre` names before any scroll.
            let mut at = [0.0f32; 3];
            let origin = volume.level_origin(level);
            for axis in 0..3 {
                at[axis] = origin[axis]
                    + 0.5 * (volume.counts[axis].saturating_sub(1) as f32) * spacing[axis];
            }
            for axis in 0..3 {
                assert!(
                    (at[axis] - point[axis]).abs() <= 0.5 * spacing[axis] + 1e-4,
                    "level {level} centred at {at:?} for a point of {point:?}, which is \
                     further than half its spacing of {spacing:?}"
                );
                // And the move is a whole number of steps off the authored
                // centre, which is what leaves the rows that stayed alone.
                let moved = (at[axis] - authored[axis]) / spacing[axis];
                assert!(
                    (moved - moved.round()).abs() < 1e-3,
                    "level {level} moved {moved} steps along axis {axis}, which is not whole"
                );
            }
        }
    }
}

/// **A volume that has not moved exposes nothing**, which is the ordinary
/// frame — and the reason a follow every frame costs a comparison rather
/// than a capture.
#[test]
fn a_follow_that_does_not_move_exposes_nothing() {
    let mut volume = ProbeVolume {
        origin: [0.0; 3],
        inv_spacing: [1.0; 3],
        counts: [4, 4, 4],
        levels: 2,
        steps: ProbeSteps::default(),
    };
    let point = [1.7f32, -0.2, 0.9];
    assert!(
        !volume.follow(point).is_empty(),
        "the first follow moves it"
    );
    let settled = volume.steps;
    assert!(
        volume.follow(point).is_empty(),
        "following the same point twice re-captured the level"
    );
    assert_eq!(volume.steps, settled);
    // And a point a fifth of a spacing further along does not move it
    // either, which is what stops a walking camera scrolling every frame:
    // the level's centre sits 0.2 of a spacing from the point and this
    // takes it to 0.4, still the same nearest whole step.
    assert!(
        volume
            .follow([point[0] + 0.2, point[1], point[2]])
            .is_empty(),
        "a fifth of a spacing re-captured the level"
    );
}

/// **An unscrolled volume is the volume it was**, row for row and place for
/// place — the claim every golden blessed before the scroll existed rests
/// on.
#[test]
fn an_unscrolled_volume_addresses_what_it_always_did() {
    let volume = ProbeVolume {
        origin: [1.5, -2.25, 4.0],
        inv_spacing: [0.5, 0.25, 2.0],
        counts: [5, 3, 9],
        levels: 4,
        steps: ProbeSteps::default(),
    };
    for level in 0..volume.level_count() {
        assert_eq!(volume.level_offset(level), [0; 3]);
        for z in 0..volume.counts[2] {
            for y in 0..volume.counts[1] {
                for x in 0..volume.counts[0] {
                    assert_eq!(
                        volume.row(level, [x, y, z]),
                        volume.level_row(level) + (z * volume.counts[1] + y) * volume.counts[0] + x,
                        "level {level} cell ({x}, {y}, {z})"
                    );
                }
            }
        }
    }
    assert_eq!(volume.level_origin(0), volume.origin);
}
