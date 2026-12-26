//! Shadow filter tables and lookup bias.

use super::super::*;
use super::{shader_float, shader_table};

/// **Both shadow lookups move the receiver along its own facet normal, and
/// only the constant term moves it towards the light.**
///
/// The normal-offset bias is a claim about a *direction*, and a direction is
/// the one thing a re-blessed golden cannot hold anyone to: a lookup offset
/// towards the light instead draws a perfectly plausible frame with a lit
/// strip along the foot of every wall, and somebody would bless it. The two
/// counts and the frames they were read off are
/// `crcbl_render::shadow::DEPTH_BIAS_TEXELS` and its `NORMAL_OFFSET_TEXELS`;
/// `shadow_normal_offset` in `shaders/mesh.slang` is why they travel in
/// different directions.
///
/// The two expressions are matched whole rather than by their parts, which
/// is what makes each of them a claim about *one* of the two functions:
/// nothing else in the file spells `frame.shadow_params.w` beside
/// `to_light`, and nothing else spells `PUNCTUAL_NORMAL_OFFSET_TEXELS` at
/// all.
///
/// The last assertion is what stops the tangent form coming back beside the
/// sine: `shadow_slope` and the ceiling it needed are gone, and a `tan` that
/// runs to infinity as a surface turns edge-on is a bias with no bound
/// again — which is the artefact `SHADOW_SLOPE_BIAS_CLAMP` existed for.
#[test]
fn both_shadow_lookups_offset_along_the_facet_normal() {
    let source = include_str!("../../../shaders/mesh.slang");
    let squeezed = source.split_whitespace().collect::<Vec<_>>().join(" ");
    for (function, offset, constant) in [
        (
            "cascade_visibility",
            "frame.shadow_params.w",
            "frame.shadow_params.z",
        ),
        (
            "punctual_visibility",
            "PUNCTUAL_NORMAL_OFFSET_TEXELS",
            "PUNCTUAL_DEPTH_BIAS_TEXELS",
        ),
    ] {
        let expected = format!(
            "float3 biased = world_position + geometric_normal * (texel_world * {offset} \
             * shadow_normal_offset(geometric_normal, to_light)) + to_light * (texel_world \
             * {constant});"
        );
        assert!(
            squeezed.contains(&expected),
            "{function} no longer offsets its receiver along the facet normal by {offset} \
             and towards the light by {constant}, so the bias is not the one the two counts \
             were measured for:\n{expected}"
        );
    }
    assert!(
        !source.contains("shadow_slope") && !source.contains("SLOPE_BIAS_CLAMP"),
        "mesh.slang has grown a slope-scaled depth bias again, and with it the unbounded \
         tangent the clamp existed to cover"
    );
}

/// **Every bias is denominated in the texels of the map it is about**, which
/// since the shadows plan (`docs/rendering.md`) sizes lights by priority is not
/// one number.
///
/// A light whose coverage earned it a halving of a root cell has half the
/// texels across its map and twice the world footprint per texel. Biasing it
/// by the *cell's* side is therefore exactly a factor of two too little per
/// level demoted — acne on that one light's receivers, on a frame where
/// every other light is right, which is as plausible a picture as this file
/// can draw and one a golden blessed from a scene of whole-cell lights
/// cannot see at all.
///
/// Each expression is matched whole, and between them they are every
/// division by a texel count in the file: the sun's bias, the sun's penumbra
/// estimate and the punctual pair's — with `tile_texels`' own body asserted
/// beside them, because a reciprocal spelled the wrong way round biases
/// every map by the square of the atlas's own texel and still compiles.
///
/// Where each divide sits relative to the guard in front of it is
/// [`no_shadow_lookup_divides_by_a_rectangle_before_it_checks_one`]'s, so
/// nothing here matches a line and its neighbour as one block: that is how
/// a text assertion ends up forbidding the very statement that had to be
/// inserted between them.
#[test]
fn every_shadow_bias_is_denominated_in_its_own_maps_texels() {
    let source = include_str!("../../../shaders/mesh.slang");
    let squeezed = source.split_whitespace().collect::<Vec<_>>().join(" ");
    for (site, expected) in [
        (
            "tile_texels",
            "float tile_texels(float4 rect) { return rect.x / frame.shadow_params.x; }",
        ),
        (
            "cascade_visibility",
            "float texel_world = 2.0 * frame.cascade_far[cascade] / tile_texels(rect);",
        ),
        (
            "sun_penumbra_texels",
            "float texel_world = 2.0 * radius / tile_texels(rect);",
        ),
        (
            "punctual_visibility",
            "float texel_world = map_world / tile_texels(rect);",
        ),
    ] {
        let wanted = expected.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            squeezed.contains(&wanted),
            "{site} no longer reads the side of the map it is sampling, so a light the \
             allocator demoted is biased by a footprint it does not have:\n{wanted}"
        );
    }
}

/// **No shadow lookup divides by a rectangle before it has checked that the
/// rectangle names a map.**
///
/// A slot no map was rendered into carries `TileRect::EMPTY`, whose `to_uv`
/// is four zeros, and on a frame with no cascade and no shadowed light
/// *every* row is that — `crates/crcbl/tests/forward_e2e/depth_probe.rs`
/// draws exactly such a frame. `tile_texels` divides by `rect.x` and
/// `atlas_step` by `rect.xy`, so the order of the guard and the divide is
/// the difference between answering "lit" and producing a `NaN`.
///
/// **And a `NaN` is not merely a wrong number here.** Every comparison
/// against one is false, so `cascade_visibility`'s own
/// `any(abs(ndc.xy) > 1.0) || ndc.z <= 0.0` — the return that exists for
/// fragments outside the map — is false too, and the fragment walks past it
/// to sample the atlas at `NaN` coordinates. On llvmpipe (LLVM 20.1.2) that
/// is zero visibility and a black frame; on llvmpipe (LLVM 22.1.8) and on
/// radv it is not, which is why this went red on CI and green on every tier
/// this workspace can run locally.
///
/// So the guard is asserted **by position** rather than by presence: a
/// guard that exists below the divide it is for is a guard that never runs.
/// That is a claim about the source, checkable on any machine, and it is
/// what a driver-dependent frame cannot be.
#[test]
fn no_shadow_lookup_divides_by_a_rectangle_before_it_checks_one() {
    let source = include_str!("../../../shaders/mesh.slang");
    for (signature, divide) in [
        (
            "float cascade_visibility(uint cascade, float3 world_position",
            "tile_texels(rect)",
        ),
        (
            "float punctual_visibility(uint tile, float3 world_position",
            "tile_texels(rect)",
        ),
        (
            "float tile_pcf(uint tile, float2 tile_uv, float reference",
            "atlas_step(rect)",
        ),
        (
            "float tile_box_pcf(uint tile, float2 tile_uv, float reference)",
            "atlas_step(rect)",
        ),
    ] {
        let body = one_body(source, signature);
        let guard = body.find("atlas_rect_is_empty(rect)").unwrap_or_else(|| {
            panic!("`{signature}` no longer asks whether its rectangle names a map at all")
        });
        let divides = body
            .find(divide)
            .unwrap_or_else(|| panic!("`{signature}` no longer divides by `{divide}`"));
        assert!(
            guard < divides,
            "`{signature}` divides by its rectangle at byte {divides} and only asks \
             whether the rectangle names a map at {guard}. A slot with no map carries \
             zeros, so the divide is a NaN — and a NaN is false against every comparison \
             below it, including the one that would have returned lit"
        );
    }
}

/// **Every filter [`SHADOW_FILTERS`] lists is a constant `mesh.slang`
/// spells, at the value this crate numbers it**, and both shaders that
/// declare the block declare the row that carries the selection.
///
/// `crcbl_render::shadow`'s `the_variable_names_are_the_filters_labels` is
/// the same claim on the console's side: three copies of one set of names —
/// the console's literals, the `Filter` enum's labels and the shader's
/// constants — and only a pair of tests holds them together. A name that
/// drifted here would be a mode the host selects and the fragment reads as
/// the arm it fell through to, which is a picture rather than an error.
///
/// The *values* matter as much as the names, and that is the half a
/// presence check would miss: the mode is an index into [`SHADOW_FILTERS`],
/// so a shader that numbered `box` 1 and `disc` 2 would answer every
/// selection with the other filter and every golden at the default would
/// still pass — the default is index 0 either way.
#[test]
fn the_shader_names_a_constant_for_every_filter_this_module_lists() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    for (mode, label) in SHADOW_FILTERS.into_iter().enumerate() {
        let spelling = format!(
            "static const uint SHADOW_FILTER_{} = {mode}u;",
            label.to_uppercase()
        );
        assert!(
            mesh.contains(&spelling),
            "mesh.slang does not declare `{spelling}`, so `{label}` is a mode the host \
             writes and the shader answers with whichever arm the value falls through to"
        );
    }
    // And the row they are selected through, in both files: `mesh.slang`
    // reads it and `mesh_cluster.slang` declares it because the two blocks
    // are one buffer — see that file's `FrameUniforms`.
    for (name, source) in [("mesh.slang", mesh), ("mesh_cluster.slang", cluster)] {
        assert!(
            source.contains("uint4 shadow_filter;"),
            "{name} does not declare `shadow_filter`, so the two stages disagree about \
             the size of the block they share"
        );
    }
    assert!(
        mesh.contains("uint shadow_filter_mode(float2 pixel)"),
        "mesh.slang declares the selector's row and no longer reads it, so \
         `r_shadow_filter` writes into a lane nothing looks at"
    );
    // And both shadow lookups ask it. A selector only the sun honoured
    // would draw a seam that moves across a cascade and not across a cone,
    // which is a picture nobody would question.
    for signature in [
        "float cascade_visibility(uint cascade, float3 world_position",
        "float punctual_visibility(uint tile, float3 world_position",
    ] {
        assert!(
            one_body(mesh, signature).contains("shadow_filter_mode(pixel)"),
            "`{signature}` does not select a filter, so `r_shadow_filter` reaches only \
             some of the maps in the atlas"
        );
    }
}

/// The text of the function `signature` opens, braces counted.
///
/// Enough for this file: nothing here has a brace inside a string literal,
/// and a copy that grew one would fail the assertions above rather than
/// pass them silently.
fn one_body(source: &str, signature: &str) -> String {
    let at = source
        .find(signature)
        .unwrap_or_else(|| panic!("no `{signature}` in mesh.slang"));
    let tail = &source[at..];
    let open = tail.find('{').expect("a function has a body");
    let mut depth = 0i32;
    for (offset, character) in tail[open..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return tail[open..=open + offset].to_owned();
                }
            }
            _ => {}
        }
    }
    panic!("`{signature}`'s body never closes")
}

/// **The cascade fade grows towards the cascade behind it, over a band at
/// the outer edge of the one in front.**
///
/// Two ways of writing this draw a plausible frame and neither is the fade:
/// a `lerp` with its ends swapped mixes *away* from the outer cascade as a
/// fragment leaves the inner one, so the seam moves to the inner edge of the
/// band rather than going away; and a band measured from the *near* end of
/// the cascade blends across the whole of it, which trades one ring for a
/// frame lit by the coarser map throughout. A golden holds neither to
/// account — both are smooth, and a re-bless takes whichever it is given.
///
/// What it does hold to account is the seam itself, and that is measured
/// rather than asserted: the shadows plan's eighth decision has the luma steps
/// either side of lantern's cascade boundary, with and without the band, and
/// the sweep that picked `CASCADE_FADE_FRACTION`'s tenth.
#[test]
fn the_cascade_fade_grows_towards_the_outer_cascade() {
    let source = include_str!("../../../shaders/mesh.slang");
    assert_eq!(
        shader_float(source, "CASCADE_FADE_FRACTION"),
        CASCADE_FADE_FRACTION,
        "mesh.slang and this crate disagree about how wide the band is, so a test placing a \
         fragment inside it places one outside"
    );
    let squeezed = source.split_whitespace().collect::<Vec<_>>().join(" ");
    for expected in [
        // The band sits at the outer edge: `blend` is zero until the
        // fragment is within `band` of this cascade's reach, and one at it.
        "float band = reach * CASCADE_FADE_FRACTION;",
        "blend = saturate((eye_distance - (reach - band)) / band);",
        // And what it grows towards is the next cascade out, which is the
        // half a swapped `lerp` would keep silent: the loop's first lookup
        // is this cascade's and its second the next one's.
        "float taken = cascade_visibility(cascade + step, world_position, to_light, \
         geometric_normal, pixel); if (step == 0u) { visibility = taken; } else { next = taken; }",
        "return lookups == 1u ? visibility : lerp(visibility, next, blend);",
    ] {
        let wanted = expected.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            squeezed.contains(&wanted),
            "sun_visibility no longer fades towards the outer cascade over a band at the \
             inner one's own outer edge, so the seam the eighth decision measured is back \
             or has moved:\n{wanted}"
        );
    }
}

/// **The blocker search reads the map in the sense reversed-Z gives it, and
/// sizes the filter from what it found.**
///
/// Three slips here each draw a picture and none of them draws the penumbra it
/// is there for. Comparing `depth < reference` collects the depths *behind* the
/// receiver, which is every texel of an unoccluded surface, so every fragment
/// gets the widest filter the clamp allows and the whole frame goes soft.
/// Dropping the depth range turns a clip-space difference into metres by
/// accident, scaling every penumbra by the cascade's own depth — tens of metres
/// of it — so the clamp saturates and the same thing happens. And a clamp with
/// its ends the other way round pins every penumbra to one number, which is a
/// fixed filter wearing sixteen extra taps.
///
/// A golden holds none of them to account: each is a smooth frame that a
/// re-bless accepts. What is measured rather than asserted is the artefact
/// the blocker search exists to remove, and the shadows plan's tenth decision
/// carries the sweep — the edge wobble on `apps/lantern`'s far shadow boundary
/// against `SHADOW_SUN_TAN_RADIUS`.
#[test]
fn the_blocker_search_sizes_the_filter_from_what_is_nearer_the_light() {
    let source = include_str!("../../../shaders/mesh.slang");
    let squeezed = source.split_whitespace().collect::<Vec<_>>().join(" ");
    for expected in [
        // Reversed-Z: nearer the light is a *larger* depth, so a blocker is
        // one that compares greater.
        "if (depth > reference) { sum += depth; found += 1.0; }",
        // The depth range, which is `cascade_matrix`'s box inverted.
        "float separation = (sum / found - reference) * (2.0 * radius + \
         SHADOW_CASTER_REACH);",
        // A similar triangle over that height, in texels of this cascade,
        // and clamped to the span the search can speak for.
        "float texel_world = 2.0 * radius / tile_texels(rect);",
        "return clamp(separation * SHADOW_SUN_TAN_RADIUS / texel_world, \
         SHADOW_FILTER_TEXELS, SHADOW_SEARCH_TEXELS);",
        // And the sun is the only light that gets it: a punctual map is a
        // perspective projection whose depths are not a distance. `atlas` is
        // `light_tile(tile)`, resolved once at the top of
        // `punctual_visibility` because the bias there reads that slot's
        // rectangle too.
        "return tile_pcf(atlas, tile_uv, ndc.z, pixel, SHADOW_FILTER_TEXELS);",
    ] {
        let wanted = expected.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            squeezed.contains(&wanted),
            "sun_penumbra_texels no longer sizes the filter the way the tenth decision \
             measured:\n{wanted}"
        );
    }
}

/// **The shadow filter disc is the Vogel spiral its doc comment says it
/// is.**
///
/// Four dozen coordinates transcribed by hand into a shader are four dozen
/// chances to fat-finger a digit, and nothing downstream would say so: a
/// wrong tap still samples the map, still returns a fraction, and moves a
/// penumbra by an amount no golden distinguishes from the filter working.
/// So each table is re-derived from the formula its doc quotes — radius
/// `sqrt((i + 0.5) / n)` at angle `i π (3 - sqrt 5)` — rather than pinned to
/// a copy of itself.
///
/// The tolerance is what six printed decimals can carry.
#[test]
fn the_shadow_disc_is_the_vogel_spiral_it_claims_to_be() {
    let golden_angle = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
    let disc = shader_table("SHADOW_DISC");
    let count = disc.len();
    assert!(
        include_str!("../../../shaders/mesh.slang")
            .contains(&format!("static const uint SHADOW_TAPS = {count};")),
        "SHADOW_DISC has {count} taps and SHADOW_TAPS declares another number, so the loop \
         that walks it reads past the table or stops short of it"
    );
    for (index, &(x, y)) in disc.iter().enumerate() {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a tap index is at most a few dozen"
        )]
        let position = index as f64;
        let radius = ((position + 0.5) / count as f64).sqrt();
        let angle = position * golden_angle;
        let (wanted_x, wanted_y) = (radius * angle.cos(), radius * angle.sin());
        assert!(
            (x - wanted_x).abs() < 1e-6 && (y - wanted_y).abs() < 1e-6,
            "SHADOW_DISC[{index}] is ({x}, {y}) where the spiral it claims to be puts \
             ({wanted_x}, {wanted_y})"
        );
    }
}

/// The blocker loop consumes offsets at the search radius, so storing a
/// unit disc and multiplying every tap by that fixed radius repeats work
/// for every shaded fragment. The reach is a power of two: scaling the old
/// six-decimal `f32` literals is exact, and the pre-scaled table must keep
/// those exact bits rather than merely land near the same coordinates.
#[test]
fn the_blocker_offsets_precompute_their_fixed_reach() {
    let source = include_str!("../../../shaders/mesh.slang");
    let offsets = shader_table("SHADOW_SEARCH_OFFSET");
    let count = offsets.len();
    // Checked here, as for `SHADOW_DISC`, rather than trusted to the
    // declaration's bound.
    assert!(
        source.contains(&format!("static const uint SHADOW_SEARCH_TAPS = {count};")),
        "SHADOW_SEARCH_OFFSET has {count} taps and SHADOW_SEARCH_TAPS declares another number"
    );
    let golden_angle = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
    let reach = shader_float(source, "SHADOW_SEARCH_TEXELS");
    for (index, &(x, y)) in offsets.iter().enumerate() {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a tap index is at most a few dozen"
        )]
        let position = index as f64;
        let radius = ((position + 0.5) / count as f64).sqrt();
        let angle = position * golden_angle;
        for (actual, unit) in [x, y]
            .into_iter()
            .zip([radius * angle.cos(), radius * angle.sin()])
        {
            let old_literal = (unit * 1_000_000.0).round() as f32 / 1_000_000.0;
            let expected = old_literal * reach;
            assert_eq!(
                (actual as f32).to_bits(),
                expected.to_bits(),
                "SHADOW_SEARCH_OFFSET[{index}] changed the old tap coordinate"
            );
        }
    }
    let search = one_body(
        source,
        "float sun_penumbra_texels(uint cascade, float2 tile_uv",
    );
    assert!(
        !search.contains("SHADOW_SEARCH_OFFSET[index] * SHADOW_SEARCH_TEXELS"),
        "the blocker loop still scales every constant search offset at runtime"
    );
}

/// **The rotation table is the sixteen sixteenths of a turn, in order.**
///
/// `tile_pcf` indexes it with a lattice that assumes exactly that: the
/// coefficients are chosen for the *circular* distance between neighbouring
/// indices, which is a claim about angles and is only true of a table whose
/// entry `k` is the turn `2π k / 16`. A shuffled table would leave the index
/// arithmetic reading as designed and the discs it picks arbitrarily close
/// together.
#[test]
fn the_shadow_rotations_are_sixteenths_of_a_turn() {
    let rotations = shader_table("SHADOW_ROTATIONS");
    assert_eq!(rotations.len(), 16, "SHADOW_ROTATIONS is not sixteen turns");
    for (index, &(cosine, sine)) in rotations.iter().enumerate() {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a rotation index is at most fifteen"
        )]
        let angle = std::f64::consts::TAU * index as f64 / 16.0;
        assert!(
            (cosine - angle.cos()).abs() < 1e-6 && (sine - angle.sin()).abs() < 1e-6,
            "SHADOW_ROTATIONS[{index}] is ({cosine}, {sine}) and turn {index} of sixteen is \
             ({}, {})",
            angle.cos(),
            angle.sin()
        );
    }
}

/// **The dither matrix reaches every rotation and no two neighbours share
/// one.**
///
/// Both halves fail quietly. A matrix that repeats an entry leaves one disc
/// unreachable and another taken twice as often, which is a bias in the
/// filter nothing would report; two adjacent cells holding the same rotation
/// is a pair of fragments sampling identical texels, which draws a smooth
/// frame with the banding the rotation exists to break still in it. Neither
/// is a thing a golden distinguishes from the filter working.
///
/// The minimum separation is only asserted to be non-zero rather than to the
/// matrix's actual spread: the wrap between the fourth row and the first is
/// one step in one column, which is a property of tiling sixteen values over
/// a torus and not a defect to assert away.
#[test]
fn the_shadow_dither_covers_every_rotation() {
    let source = include_str!("../../../shaders/mesh.slang");
    assert!(
        source.contains("SHADOW_ROTATIONS[SHADOW_DITHER[cell.y * 4u + cell.x]]"),
        "tile_pcf no longer picks its rotation through the matrix this test is about"
    );
    let matrix = source
        .split_once("static const uint SHADOW_DITHER[16] = {")
        .expect("mesh.slang has no dither matrix")
        .1;
    let cells = matrix[..matrix.find("};").expect("an unterminated matrix")]
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            entry
                .trim_end_matches('u')
                .parse::<u32>()
                .expect("a dither entry that is not a number")
        })
        .collect::<Vec<_>>();
    let mut sorted = cells.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        (0..16).collect::<Vec<_>>(),
        "SHADOW_DITHER is not a permutation of the sixteen rotations, so some disc is \
         unreachable and another is taken twice as often: {cells:?}"
    );
    let circular = |a: u32, b: u32| {
        let step = a.abs_diff(b) % 16;
        step.min(16 - step)
    };
    let at = |x: usize, y: usize| cells[(y % 4) * 4 + (x % 4)];
    let closest = (0..4)
        .flat_map(|y| {
            (0..4).map(move |x| {
                circular(at(x, y), at(x + 1, y)).min(circular(at(x, y), at(x, y + 1)))
            })
        })
        .min()
        .expect("a matrix of sixteen cells");
    assert!(
        closest >= 1,
        "two adjacent cells of SHADOW_DITHER take the same rotation, which is no dither \
         at all"
    );
}

/// **The filter's probe is a ring about a centre, and every index in it is
/// a tap the disc has.**
///
/// `tile_pcf` returns a flat `0.0` or `1.0` the moment
/// `SHADOW_PROBE_INDEX`'s taps agree, so what that list is *shaped* like is
/// the whole of the early-out's accuracy — and every way it can be wrong is
/// quiet. Four taps bunched on one side of the disc is a probe that reads a
/// direction rather than a neighbourhood, and it calls a fragment lit with a
/// caster sitting in the half it never looked at. A list with no near-centre
/// tap misses any caster small enough to fall inside the ring. An index past
/// `SHADOW_TAPS` reads off the end of `SHADOW_DISC`. None of the three
/// changes a frame in a way a golden attributes to the probe rather than to
/// the filter.
///
/// So the list is re-derived against the disc it indexes: in range, without
/// repeats, one tap inside a quarter of the disc's reach, and the rest out
/// past four fifths of it with no angular gap wider than a third of a turn.
/// The bounds are the loose ones the shape needs, not a pin on the four
/// indices shipped — a different four that were still a ring would pass, and
/// that is the property being asserted.
#[test]
fn the_shadow_probe_is_a_ring_about_a_centre() {
    const SOURCE: &str = include_str!("../../../shaders/mesh.slang");

    assert!(
        SOURCE.contains("SHADOW_DISC[SHADOW_PROBE_INDEX[spot]]"),
        "tile_pcf no longer takes its probe through the index list this test is about"
    );
    assert!(
        SOURCE.contains("if (probe >= float(SHADOW_PROBE_TAPS))"),
        "tile_pcf no longer returns early on a unanimously lit neighbourhood, so the \
         probe is five taps nothing reads"
    );

    let probe = shadow_probe_index(SOURCE);

    let count = probe.len();
    assert!(
        SOURCE.contains(&format!("static const uint SHADOW_PROBE_TAPS = {count};")),
        "SHADOW_PROBE_INDEX holds {count} indices and SHADOW_PROBE_TAPS declares another \
         number, so the probe loop reads past the list or stops short of it"
    );

    let disc = shader_table("SHADOW_DISC");
    let mut seen = probe.clone();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(
        seen.len(),
        count,
        "SHADOW_PROBE_INDEX repeats a tap, so the probe is narrower than its count: \
         {probe:?}"
    );
    for &index in &probe {
        assert!(
            index < disc.len(),
            "SHADOW_PROBE_INDEX names tap {index} and SHADOW_DISC has {}, so the probe \
             reads off the end of the table",
            disc.len()
        );
    }

    let radius = |index: usize| {
        let (x, y) = disc[index];
        x.hypot(y)
    };
    let (centre, ring): (Vec<usize>, Vec<usize>) =
        probe.iter().partition(|&&index| radius(index) < 0.25);
    assert_eq!(
        centre.len(),
        1,
        "the probe has {} taps inside a quarter of the disc where it wants exactly one: \
         a caster smaller than the ring falls on that tap and on nothing else",
        centre.len()
    );
    assert!(
        ring.len() >= 4,
        "the probe's ring is {} taps, and fewer than four cannot surround a fragment",
        ring.len()
    );

    let mut angles = ring
        .iter()
        .map(|&index| {
            assert!(
                radius(index) > 0.8,
                "SHADOW_PROBE_INDEX's tap {index} sits at radius {} and is neither the \
                 centre tap nor out on the rim",
                radius(index)
            );
            let (x, y) = disc[index];
            y.atan2(x).rem_euclid(std::f64::consts::TAU)
        })
        .collect::<Vec<_>>();
    angles.sort_by(f64::total_cmp);
    let widest = (0..angles.len())
        .map(|at| (angles[(at + 1) % angles.len()] - angles[at]).rem_euclid(std::f64::consts::TAU))
        .fold(0.0_f64, f64::max);
    assert!(
        widest < std::f64::consts::TAU / 3.0,
        "the probe's ring leaves a gap of {} radians, which is a third of the disc it \
         never looks at",
        widest
    );
}

/// `mesh.slang`'s `SHADOW_PROBE_INDEX`, parsed out of the source.
fn shadow_probe_index(source: &str) -> Vec<usize> {
    let declaration = source
        .split_once("static const uint SHADOW_PROBE_INDEX[SHADOW_PROBE_TAPS] = {")
        .expect("mesh.slang has no probe index list")
        .1;
    declaration[..declaration.find("};").expect("an unterminated list")]
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            entry
                .trim_end_matches('u')
                .parse::<usize>()
                .expect("a probe index that is not a number")
        })
        .collect()
}

/// **A mixed edge samples the complete disc without sampling its probe a
/// second time.**
///
/// The probe comparisons are already the complete disc's comparisons at
/// `SHADOW_PROBE_INDEX`. Retaining them makes the mixed path strictly less
/// work while preserving the original accumulation order. If this quietly
/// returns to a loop over the complete disc, rendered output stays correct
/// and only the performance regression exposes the duplicate work.
#[test]
fn the_mixed_shadow_filter_reuses_its_probe_taps() {
    const SOURCE: &str = include_str!("../../../shaders/mesh.slang");
    let filter = SOURCE
        .split_once("float tile_pcf(")
        .expect("mesh.slang declares tile_pcf")
        .1;
    let filter = &filter[..filter.find("\n}").expect("tile_pcf closes")];
    assert!(
        filter.contains("float probe_taps[SHADOW_PROBE_TAPS];"),
        "tile_pcf must retain the probe comparisons for a mixed edge",
    );
    let mixed = &filter[filter
        .find("float visibility = probe_taps[0];")
        .expect("the full filter must begin with the retained centre comparison")..];

    // **Every disc tap is added exactly once, in index order**, which is what
    // makes the mixed path the complete filter with the probe's comparisons
    // reused rather than taken again. The path is spelled out around the
    // probe instead of looped, so this walks its statements in source order
    // and evaluates their bounds against the declared tables: a dropped or
    // repeated line, or a `SHADOW_PROBE_INDEX` the spelling no longer fits,
    // adds some tap twice or not at all. No GPU test sees that — one tap of
    // the disc moves a mixed edge by less than any image tolerance.
    let probe = shadow_probe_index(SOURCE);
    let taps: usize = SOURCE
        .split_once("static const uint SHADOW_TAPS = ")
        .and_then(|(_, rest)| rest.split_once(';'))
        .map(|(count, _)| count.trim().parse().expect("SHADOW_TAPS is a number"))
        .expect("mesh.slang declares SHADOW_TAPS");
    let bound = |expression: &str| -> usize {
        let expression = expression.trim();
        let (base, step) = match expression.strip_suffix(" + 1u") {
            Some(base) => (base, 1),
            None => (expression, 0),
        };
        let base = if base == "SHADOW_TAPS" {
            taps
        } else if let Some(slot) = base
            .strip_prefix("SHADOW_PROBE_INDEX[")
            .and_then(|slot| slot.strip_suffix(']'))
        {
            probe[slot.parse::<usize>().expect("a constant probe slot")]
        } else {
            base.trim_end_matches('u')
                .parse()
                .unwrap_or_else(|_| panic!("`{base}` is not a bound this walk can read"))
        };
        base + step
    };

    const RETAINED: &str = "probe_taps[";
    const RANGE: &str = "for (uint index = ";
    const SINGLE: &str = "SHADOW_DISC[SHADOW_PROBE_INDEX[";
    let mut added = Vec::new();
    let mut rest = mixed;
    while let Some((at, marker)) = [RETAINED, RANGE, SINGLE]
        .into_iter()
        .filter_map(|marker| rest.find(marker).map(|at| (at, marker)))
        .min()
    {
        rest = &rest[at + marker.len()..];
        match marker {
            RETAINED => {
                let (slot, after) = rest.split_once(']').expect("a closed probe subscript");
                added.push(probe[slot.parse::<usize>().expect("a constant probe slot")]);
                rest = after;
            }
            RANGE => {
                let (start, after) = rest.split_once("; index < ").expect("a loop bound");
                let (end, after) = after.split_once("; ++index)").expect("a loop step");
                added.extend(bound(start)..bound(end));
                rest = after;
            }
            _ => {
                let (expression, after) = rest
                    .split_once("] * radius")
                    .expect("a single tap scaled by the radius");
                added.push(bound(&format!("SHADOW_PROBE_INDEX[{expression}")));
                rest = after;
            }
        }
    }
    assert_eq!(
        added,
        (0..taps).collect::<Vec<_>>(),
        "the mixed-edge path does not add each of the disc's taps once, in order",
    );
}
