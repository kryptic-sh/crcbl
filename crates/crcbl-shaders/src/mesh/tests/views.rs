//! Debug view thresholds, tints, and ramps.

use super::super::*;
use super::shader_float;

/// **The occlusion view's threshold lies above the heatmap's**, so one lane
/// can carry five states.
///
/// The lane holds off, normals, tint, heatmap and occlusion, and the
/// sentinels ascend — so a `4.0` clears every threshold and only the *order*
/// of the tests keeps it out of the four lower branches. That order is
/// asserted here rather than left to a reader, exactly as
/// [`the_heatmap_view_threshold_lies_above_the_lod_view`] asserts the pair
/// below it.
///
/// The occlusion view is `mesh.slang`'s alone: it reads a screen-space
/// channel by `SV_Position`, which the geometry stages neither produce nor
/// need, so `mesh_cluster.slang` declares no `OCCLUSION_VIEW`. The absence
/// is asserted, because one appearing there later would be a second place
/// the interleaving has to hold.
///
/// [`the_heatmap_view_threshold_lies_above_the_lod_view`]: fn@the_heatmap_view_threshold_lies_above_the_lod_view
#[test]
fn the_occlusion_view_threshold_lies_above_the_heatmap() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let occlusion = shader_float(mesh, "OCCLUSION_VIEW");
    assert!(
        FrameUniforms::HEATMAP_VIEW_ON < occlusion && occlusion < FrameUniforms::OCCLUSION_VIEW_ON,
        "mesh.slang switches at {occlusion}, which does not separate the heatmap's {} from \
         the occlusion view's {}",
        FrameUniforms::HEATMAP_VIEW_ON,
        FrameUniforms::OCCLUSION_VIEW_ON,
    );

    let occlusion_at = mesh
        .find("if (frame.ambient.w >= OCCLUSION_VIEW)")
        .expect("mesh.slang's fragment stage tests the occlusion view");
    let lod_at = mesh
        .find("if (frame.ambient.w >= LOD_VIEW)")
        .expect("mesh.slang's fragment stage tests the LOD view");
    assert!(
        occlusion_at < lod_at,
        "the occlusion test must come first, or a frame asking for it is caught by the LOD \
         threshold and draws an unshaded vertex colour instead"
    );

    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    assert!(
        !cluster.contains("OCCLUSION_VIEW"),
        "mesh_cluster.slang has grown an OCCLUSION_VIEW; the interleaving now has to hold in \
         two files and this test only checks one"
    );
}

/// The three coefficients of `multi_bounce_occlusion`'s cubic, as
/// `(slope, offset)` pairs on the albedo, read out of `shaders/mesh.slang`.
///
/// `shader_table`'s argument on a different shape. The fit is six numbers
/// transcribed from a paper into a shader, a second hand-written copy here
/// would be six more chances to fat-finger a digit, and nothing downstream
/// tells a wrong coefficient from the tint simply working — a bad one still
/// returns a plausible fraction and still shades. So the two tests below
/// assert what the *shape* of the fit has to be and take the numbers
/// themselves out of the source.
fn multi_bounce_coefficients() -> [(f64, f64); 3] {
    const SOURCE: &str = include_str!("../../../shaders/mesh.slang");

    let body = SOURCE
        .split_once("float3 multi_bounce_occlusion(")
        .expect("mesh.slang declares multi_bounce_occlusion")
        .1;
    let body = &body[..body.find("\n}").expect("an unterminated function body")];
    ["a", "b", "c"].map(|name| {
        let prefix = format!("float3 {name} = ");
        let line = body
            .lines()
            .find_map(|line| line.trim().strip_prefix(&prefix))
            .unwrap_or_else(|| panic!("the cubic declares `{name}`"));
        let (slope, offset) = line
            .strip_suffix(';')
            .expect("a declaration ends in a semicolon")
            .split_once("* albedo")
            .unwrap_or_else(|| panic!("`{name}` is not affine in the albedo"));
        (
            slope
                .trim()
                .parse()
                .unwrap_or_else(|_| panic!("`{name}`'s slope is not a number")),
            offset
                .replace(' ', "")
                .parse()
                .unwrap_or_else(|_| panic!("`{name}`'s offset is not a number")),
        )
    })
}

/// `multi_bounce_occlusion`'s cubic on one channel, *before* its `max`.
///
/// The `max` is left off deliberately. With it applied, "never darker than
/// the visibility it was handed" is true of any polynomial whatsoever and
/// the assertion asks nothing at all — so what the tests below measure is
/// where the raw fit sits relative to that visibility, and the presence of
/// the `max` in the shader is asserted against the source instead.
fn multi_bounce_cubic(visibility: f64, albedo: f64) -> f64 {
    let [a, b, c] = multi_bounce_coefficients().map(|(slope, offset)| slope * albedo + offset);
    ((visibility * a + b) * visibility + c) * visibility
}

/// `multi_bounce_occlusion` whole, clamps and all — the shader's own
/// arithmetic, so a test can ask what a fragment actually gets.
///
/// [`multi_bounce_cubic`] is the half without them, which is where the
/// checks with teeth live: both clamps are constant at full visibility, so
/// an assertion phrased against this function alone would hold for any
/// polynomial whatsoever.
fn multi_bounce_tint(visibility: f64, albedo: f64) -> f64 {
    multi_bounce_cubic(visibility, albedo)
        .max(visibility)
        .min(1.0)
}

/// **A fragment nothing occludes comes back all but untinted**, which is
/// what the renderer's occlusion off-switch rests on.
///
/// `crcbl_render::forward` binds a 1×1 white image when it adds no occlusion
/// pass, and `occlusion_at` clamps its fetch to that image's one texel — so
/// with the effect off *every* fragment in the frame reaches
/// `multi_bounce_occlusion` at full visibility, and whatever the fit does
/// there it does to a frame that asked for no occlusion at all.
///
/// **The published fit does not sum to exactly one, which is why the shader
/// clamps at both ends.** The cubic at full visibility is its three
/// coefficients added; that sum falls a little short of one for a black
/// albedo, where the `max` returns the one, and overshoots it above an
/// albedo of 0.8, where the `min` does.
///
/// So this test has two halves, and only the second can fail on its own.
/// The clamped value is the contract and is exactly one by construction —
/// asserting it alone would pass against any clamp over any polynomial. The
/// bound on the *raw* fit is what keeps the six coefficients under a check:
/// `UNTINTED` is a measurement of the published numbers rather than a
/// tolerance picked to accommodate them, tight enough that moving any of the
/// six trips it, and it is what separates a clamp correcting a residual from
/// a clamp hiding a mistyped digit.
#[test]
fn the_multi_bounce_tint_leaves_an_unoccluded_fragment_alone() {
    /// How far from one the *raw* fit may land when nothing occludes the
    /// fragment — the residual the shader's `min` and `max` correct.
    ///
    /// Swept rather than guessed: across the albedo range the published fit
    /// sits between zero and `4e-4` away from one, low at the dark end and
    /// high at the bright one. This is that measurement with room for the
    /// last place, so a coefficient mistyped in its fourth decimal moves the
    /// sum by `1.1e-3` and trips it.
    const UNTINTED: f64 = 5e-4;

    const SOURCE: &str = include_str!("../../../shaders/mesh.slang");
    let squeezed = SOURCE.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        squeezed.contains("return min(1.0, max(visibility, tinted));"),
        "multi_bounce_occlusion no longer clamps its cubic to one, so a bright albedo \
         rescales the ambient term of a frame that asked for no occlusion at all"
    );

    for step in 0..=100 {
        let albedo = f64::from(step) / 100.0;

        // The clamped value is the contract: with the effect off every
        // fragment arrives at full visibility, and the ambient it had before
        // this function existed is the ambient it must still have.
        let tint = multi_bounce_tint(1.0, albedo);
        assert_eq!(
            tint, 1.0,
            "at full visibility a {albedo} albedo has to come back as exactly one"
        );

        // Which on its own any clamp satisfies. This is the half that can
        // still fail: the published fit has to land close enough to one that
        // the clamp is correcting a least-squares residual rather than
        // covering a coefficient somebody mistyped.
        let raw = multi_bounce_cubic(1.0, albedo);
        assert!(
            (raw - 1.0).abs() < UNTINTED,
            "at full visibility the raw fit gives a {albedo} albedo {raw}, too far from one \
             for the clamp above to be a correction rather than a cover-up"
        );
    }
}

/// **The tint can only ever add ambient light, never take it away** — and
/// the `max` in the shader is the whole of why.
///
/// The cubic on its own does take it away: for a black albedo it runs below
/// the visibility it was handed across nearly the whole range. That is the
/// fit being honest rather than wrong — a surface absorbing everything sends
/// no bounce light back, so there is nothing for it to add — but a
/// screen-space pass that started *removing* light it never measured would
/// be a new artefact rather than a correction. The `max` hands the scalar
/// term back instead, and `DIP` is what says that `max` is load-bearing
/// rather than decoration: it is how far under the cubic has to go for the
/// clamp to have work to do.
///
/// `LIFT` is the other end, and it is the claim the fit exists to make: a
/// bright albedo carries the visibility well clear of the scalar term,
/// because more of every bounce survives off a bright surface. A fit that
/// had collapsed to the identity would still satisfy every bound above and
/// would be doing nothing.
///
/// `BLACK` closes the loop the other way: with the `max` applied, an albedo
/// of zero reproduces the scalar occlusion the pass measured. Not bit for
/// bit — the cubic grazes a hair *above* the visibility near the top of the
/// range, which the `max` does not clamp — so the bound is what that graze
/// measures.
#[test]
fn the_multi_bounce_tint_only_ever_adds_light() {
    /// How far below the visibility the raw cubic must go somewhere in the
    /// range, for the shader's `max` to be doing anything.
    const DIP: f64 = 0.01;
    /// How far above it the raw cubic must go somewhere, for the fit to be
    /// tinting rather than passing its argument through.
    const LIFT: f64 = 0.1;
    /// How far the tint may sit from the scalar term for a black albedo.
    const BLACK: f64 = 2e-6;

    const SOURCE: &str = include_str!("../../../shaders/mesh.slang");
    let squeezed = SOURCE.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        squeezed.contains(
            "float3 tinted = ((visibility * a + b) * visibility + c) * visibility; \
             return min(1.0, max(visibility, tinted));"
        ),
        "multi_bounce_occlusion no longer clamps its cubic against the visibility it was \
         handed, so the fit's dimming half now reaches the ambient term and every bound \
         below is measuring a shape the shader does not have"
    );
    assert!(
        squeezed.contains("multi_bounce_occlusion(occluded, diffuse_albedo)"),
        "nothing in mesh.slang's shading calls multi_bounce_occlusion on the occlusion it \
         fetched, so this is a test of a function no frame runs"
    );

    let mut deepest_dip: f64 = 0.0;
    let mut brightest_lift: f64 = 0.0;
    for albedo_step in 0..=20 {
        let albedo = f64::from(albedo_step) / 20.0;
        for step in 0..=1000 {
            let visibility = f64::from(step) / 1000.0;
            let cubic = multi_bounce_cubic(visibility, albedo);
            deepest_dip = deepest_dip.max(visibility - cubic);
            brightest_lift = brightest_lift.max(cubic - visibility);
        }
    }
    assert!(
        deepest_dip > DIP,
        "the cubic never falls more than {deepest_dip} below the visibility it was handed, \
         so the `max` guarding it has nothing to guard and the fit is not the one the doc \
         comment describes"
    );
    assert!(
        brightest_lift > LIFT,
        "the cubic never rises more than {brightest_lift} above the visibility it was \
         handed, so the tint adds no bounce light and the pass would be cheaper without it"
    );

    for step in 0..=1000 {
        let visibility = f64::from(step) / 1000.0;
        let tint = multi_bounce_tint(visibility, 0.0);
        assert!(
            (tint - visibility).abs() < BLACK,
            "a black albedo turns a visibility of {visibility} into {tint}, where a surface \
             that reflects nothing has to hand back the occlusion the pass measured"
        );
    }
}

/// **The motion view's threshold lies above the occlusion view's**, so one
/// lane can carry six states.
///
/// [`the_occlusion_view_threshold_lies_above_the_heatmap`]'s claim one
/// sentinel further out, and for its reason exactly: the sentinels ascend,
/// so the outermost clears every threshold below it and only the *order* of
/// the tests keeps it out of the five lower branches.
///
/// The motion view is `mesh.slang`'s alone, like the occlusion view: it
/// reads two interpolants the geometry stages produce but never look at, so
/// `mesh_cluster.slang` declares no `MOTION_VIEW`. The absence is asserted,
/// because one appearing there later would be a second place the
/// interleaving has to hold.
///
/// [`the_occlusion_view_threshold_lies_above_the_heatmap`]: fn@the_occlusion_view_threshold_lies_above_the_heatmap
#[test]
fn the_motion_view_threshold_lies_above_the_occlusion_view() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let motion = shader_float(mesh, "MOTION_VIEW");
    assert!(
        FrameUniforms::OCCLUSION_VIEW_ON < motion && motion < FrameUniforms::MOTION_VIEW_ON,
        "mesh.slang switches at {motion}, which does not separate the occlusion view's {} \
         from the motion view's {}",
        FrameUniforms::OCCLUSION_VIEW_ON,
        FrameUniforms::MOTION_VIEW_ON,
    );

    let motion_at = mesh
        .find("if (frame.ambient.w >= MOTION_VIEW)")
        .expect("mesh.slang's fragment stage tests the motion view");
    let occlusion_at = mesh
        .find("if (frame.ambient.w >= OCCLUSION_VIEW)")
        .expect("mesh.slang's fragment stage tests the occlusion view");
    assert!(
        motion_at < occlusion_at,
        "the motion test must come first, or a frame asking for it is caught by the \
         occlusion threshold and draws the ambient-occlusion channel instead"
    );

    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    assert!(
        !cluster.contains("MOTION_VIEW"),
        "mesh_cluster.slang has grown a MOTION_VIEW; the interleaving now has to hold in two \
         files and this test only checks one"
    );
}

/// The bent-normal view's threshold lies above the motion view's, and its
/// branch is tested before every other one.
///
/// `the_motion_view_threshold_lies_above_the_occlusion_view`'s check, one
/// sentinel further out, and the failure is the same shape: a frame asking
/// for the bent-normal view carries a `w` that clears every threshold below
/// it, so a branch tested out of order draws whichever view caught it first
/// — a picture, and one nobody asked for.
///
/// The bent-normal view is `mesh.slang`'s alone, like the occlusion and
/// motion views: it reads the occlusion channel and nothing the geometry
/// stages produce, so `mesh_cluster.slang` declares no `BENT_NORMAL_VIEW`.
/// The absence is asserted, because one appearing there later would be a
/// second place the interleaving has to hold.
#[test]
fn the_bent_normal_view_threshold_lies_above_the_motion_view() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let bent = shader_float(mesh, "BENT_NORMAL_VIEW");
    assert!(
        FrameUniforms::MOTION_VIEW_ON < bent && bent < FrameUniforms::BENT_NORMAL_VIEW_ON,
        "mesh.slang switches at {bent}, which does not separate the motion view's {} from \
         the bent-normal view's {}",
        FrameUniforms::MOTION_VIEW_ON,
        FrameUniforms::BENT_NORMAL_VIEW_ON,
    );

    let bent_at = mesh
        .find("if (frame.ambient.w >= BENT_NORMAL_VIEW)")
        .expect("mesh.slang's fragment stage tests the bent-normal view");
    let motion_at = mesh
        .find("if (frame.ambient.w >= MOTION_VIEW)")
        .expect("mesh.slang's fragment stage tests the motion view");
    assert!(
        bent_at < motion_at,
        "the bent-normal test must come first, or a frame asking for it is caught by the \
         motion threshold and draws the motion vectors instead"
    );

    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    assert!(
        !cluster.contains("BENT_NORMAL_VIEW"),
        "mesh_cluster.slang has grown a BENT_NORMAL_VIEW; the interleaving now has to hold \
         in two files and this test only checks one"
    );
}

/// **The cascade view's threshold lies below every replacing view's**, so
/// the one view that keeps the shaded picture is reached without any of the
/// five that discard it having to test for it.
///
/// The other five thresholds ascend and the outermost branch returns first
/// — `the_bent_normal_view_threshold_lies_above_the_motion_view` is the top
/// of that ladder. This one cannot join it: its sentinel has to arrive at
/// the *end* of `fragmentMain`, where the radiance is finished, so a value
/// above the ladder would be caught by whichever replacing branch is tested
/// first and would draw a picture the view is not about. Below
/// [`FrameUniforms::NORMALS_VIEW_OFF`] instead, every `>=` above it is
/// false by the comparison it already makes.
///
/// Both halves are asserted, and the second is the one a presence check
/// would miss: that the sentinel really clears **none** of the seven
/// thresholds the two files declare. A `CASCADE_VIEW_ON` that drifted above
/// one of them would draw that view instead, silently, and no golden could
/// see it — the golden is blessed with the view off.
#[test]
fn the_cascade_view_threshold_lies_below_every_replacing_view() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    let cascade = shader_float(mesh, "CASCADE_VIEW");
    assert!(
        FrameUniforms::CASCADE_VIEW_ON < cascade && cascade < FrameUniforms::NORMALS_VIEW_OFF,
        "mesh.slang switches at {cascade}, which does not separate the cascade view's {} \
         from the shaded frame's {}",
        FrameUniforms::CASCADE_VIEW_ON,
        FrameUniforms::NORMALS_VIEW_OFF,
    );

    // The sentinel clears no other view's threshold, in either file. The
    // thresholds `mesh.slang` tests, and the two overlays
    // `mesh_cluster.slang` picks between — that file declares no threshold
    // of its own for the normals view, which is
    // `the_lod_view_threshold_lies_above_the_normals_view`'s subject.
    let cleared = |mesh: &str, cluster: &str| -> Vec<String> {
        [
            (
                "mesh.slang",
                mesh,
                [
                    "NORMALS_VIEW",
                    "LOD_VIEW",
                    "OCCLUSION_VIEW",
                    "MOTION_VIEW",
                    "BENT_NORMAL_VIEW",
                ]
                .as_slice(),
            ),
            (
                "mesh_cluster.slang",
                cluster,
                ["LOD_VIEW", "HEATMAP_VIEW"].as_slice(),
            ),
        ]
        .into_iter()
        .flat_map(|(name, source, views)| {
            views.iter().filter_map(move |view| {
                let threshold = shader_float(source, view);
                (threshold <= FrameUniforms::CASCADE_VIEW_ON)
                    .then(|| format!("{name}'s {view} at {threshold}"))
            })
        })
        .collect()
    };
    assert!(
        cleared(mesh, cluster).is_empty(),
        "the cascade view's {} clears {:?} — so a frame asking for the cascade tint is \
         caught by that branch and draws a picture nobody asked for",
        FrameUniforms::CASCADE_VIEW_ON,
        cleared(mesh, cluster),
    );
    // And the scan can see one, which the assertion above cannot show on a
    // tree where it holds: a threshold moved *below* the sentinel is the
    // drift it exists for, and it is invisible to the separation check
    // above — that one is about this crate's two constants and says nothing
    // about where the shader's own thresholds sit.
    // `the_decode_comparison_notices_a_changed_line` is the same shape.
    let drifted = mesh.replace(
        "static const float NORMALS_VIEW = 0.5;",
        "static const float NORMALS_VIEW = -1.5;",
    );
    assert_ne!(
        drifted, mesh,
        "the drifted copy is the source itself, so the scan below checked nothing"
    );
    assert_eq!(
        cleared(&drifted, cluster),
        ["mesh.slang's NORMALS_VIEW at -1.5"],
        "a threshold moved under the cascade sentinel is invisible to the scan"
    );

    assert!(
        mesh.contains("if (frame.ambient.w <= CASCADE_VIEW)"),
        "mesh.slang no longer compares the ambient's `w` down against the threshold, so this \
         crate is writing the switch into a lane nothing reads"
    );
    assert!(
        !cluster.contains("CASCADE_VIEW"),
        "mesh_cluster.slang has grown a CASCADE_VIEW; the cascade is a fragment-stage \
         selection and the interleaving now has to hold in two files, and this test only \
         checks one"
    );
}

/// **The tints the shader multiplies by are the ones this crate declares**,
/// there is one per cascade, and no two of them are the same colour.
///
/// Written on both sides for [`MOTION_VIEW_SCALE`]'s reason — the shader
/// applies them and `crates/crcbl/tests/forward_e2e/shadow.rs` reads the
/// picture against them — so a drift would leave that suite naming the wrong
/// cascade for a pixel while every assertion in it still passed.
///
/// **The distinctness is the anti-vacuity half.** A table whose entries were
/// equal would tint the whole frame one colour: the overlay would draw, the
/// e2e's "the two tints differ" would be the only thing that failed, and a
/// reader looking at the picture would see no cascade boundary at all — which
/// is the entire point of the view.
#[test]
fn the_cascade_tints_are_the_ones_the_host_declares() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let table = mesh
        .split_once("static const float3 CASCADE_TINTS[SHADOW_CASCADES] = {")
        .expect("mesh.slang declares the tint table")
        .1
        .split_once("};")
        .expect("the table closes")
        .0;
    let tints: Vec<[f32; 3]> = table
        .match_indices("float3(")
        .map(|(at, opener)| {
            let body = table[at + opener.len()..]
                .split_once(')')
                .expect("a float3 closes")
                .0;
            let mut channels = body.split(',').map(|value| {
                value
                    .trim()
                    .parse::<f32>()
                    .unwrap_or_else(|_| panic!("`{value}` is not a float"))
            });
            [
                channels.next().expect("a red channel"),
                channels.next().expect("a green channel"),
                channels.next().expect("a blue channel"),
            ]
        })
        .collect();
    assert_eq!(
        tints.len(),
        SHADOW_CASCADES,
        "mesh.slang's tint table has {} entries for {SHADOW_CASCADES} cascades, so a \
         cascade is read out of a slot nobody wrote",
        tints.len()
    );
    assert_eq!(
        tints.as_slice(),
        CASCADE_TINTS.as_slice(),
        "mesh.slang and this crate disagree about the cascade tints, so a test naming a \
         cascade by its colour names the wrong one"
    );
    for (index, tint) in CASCADE_TINTS.into_iter().enumerate() {
        assert!(
            !CASCADE_TINTS[..index].contains(&tint),
            "cascade {index} wears a tint another cascade already has, so the boundary the \
             view exists to show is invisible"
        );
    }
    assert!(
        mesh.contains("static const float3 CASCADE_TINT_NONE = float3(1.0, 1.0, 1.0);"),
        "mesh.slang no longer leaves an uncovered fragment neutral, so a pixel past the last \
         cascade is tinted as though it were mapped"
    );
    assert_eq!(CASCADE_TINT_NONE, [1.0, 1.0, 1.0]);

    // And the tint is the selection the *shading* made rather than a second
    // one: `sun_visibility` reports the cascade and the fade it used, and
    // `fragmentMain` colours from those two values and multiplies the
    // finished radiance by the result.
    for line in [
        "float2 pixel, out uint selected,",
        "sun_cascade_tint = cascade_tint(sun_cascade, sun_fade);",
        "output.lit = float4(lit * sun_cascade_tint, 1.0);",
    ] {
        assert!(
            mesh.contains(line),
            "mesh.slang no longer spells `{line}`, so the overlay is derived beside the \
             lighting rather than read off it and the two can disagree"
        );
    }
}

/// The scale the motion view encodes with is the one this crate declares.
///
/// Written on both sides because the shader applies it and a test reading
/// the picture has to undo it, and a constant written twice is one that can
/// drift — the same argument every threshold check here is made on. The
/// failure it prevents is silent: a scale that disagreed would leave a
/// picture that still looks like a motion field and decode to the wrong
/// magnitudes.
#[test]
fn the_motion_view_scale_is_the_one_the_host_declares() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    assert_eq!(
        shader_float(mesh, "MOTION_VIEW_SCALE"),
        MOTION_VIEW_SCALE,
        "mesh.slang and this crate disagree about the motion view's scale"
    );
    assert!(
        mesh.contains("motion * MOTION_VIEW_SCALE + 0.5"),
        "mesh.slang no longer encodes with the constant it declares, so this crate's copy is \
         a number nothing applies"
    );
}

/// **The heatmap's threshold lies above the LOD view's**, so one lane can
/// carry four states.
///
/// The lane now holds off, normals, tint and heatmap, and the sentinels
/// ascend — so a `3.0` clears all three thresholds and only the *order* of
/// the tests keeps it out of the two lower branches. The order in
/// `mesh_cluster.slang` is asserted here rather than left to a reader,
/// exactly as `the_lod_view_threshold_lies_above_the_normals_view` asserts
/// the pair below it.
///
/// The occlusion view sits one sentinel further out again and is tested
/// ahead of both — see `the_occlusion_view_threshold_lies_above_the_heatmap`.
///
/// `mesh.slang` deliberately has **no** `HEATMAP_VIEW`: its fragment stage
/// treats every overlay the same way — pass the colour through unshaded —
/// so it needs one threshold for the set, and that is what its `LOD_VIEW`
/// doc says. The absence is asserted, because a `HEATMAP_VIEW` appearing
/// there later would be a second place the interleaving has to hold.
#[test]
fn the_heatmap_view_threshold_lies_above_the_lod_view() {
    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    let heatmap = shader_float(cluster, "HEATMAP_VIEW");
    let tint = shader_float(cluster, "LOD_VIEW");
    assert!(
        FrameUniforms::LOD_VIEW_ON < heatmap && heatmap < FrameUniforms::HEATMAP_VIEW_ON,
        "mesh_cluster.slang switches at {heatmap}, which does not separate the LOD view's \
         {} from the heatmap's {}",
        FrameUniforms::LOD_VIEW_ON,
        FrameUniforms::HEATMAP_VIEW_ON,
    );
    assert!(
        tint < heatmap,
        "the tint's threshold ({tint}) must lie below the heatmap's ({heatmap}), or the \
         heatmap's sentinel never reaches a branch of its own"
    );

    let heat_at = cluster
        .find("if (frame.ambient.w >= HEATMAP_VIEW)")
        .expect("mesh_cluster.slang's mesh stage tests the heatmap");
    let tint_at = cluster
        .find("else if (frame.ambient.w >= LOD_VIEW)")
        .expect("mesh_cluster.slang's mesh stage tests the tint after it");
    assert!(
        heat_at < tint_at,
        "the heatmap must be tested first, or its sentinel is caught by the tint's threshold \
         and the overlay is a mosaic of levels wearing the heatmap's name"
    );
    assert!(
        !include_str!("../../../shaders/mesh.slang").contains("static const float HEATMAP_VIEW"),
        "mesh.slang has grown a heatmap threshold of its own; the interleaving above now has \
         a second place to hold and this test only checks one of them"
    );
}

/// **The heatmap ramp climbs in luminance**, stop by stop, including across
/// the two deliberate hue breaks.
///
/// That climb is the whole legibility argument for the ramp: the overlay
/// answers "how close to the budget is this", so it has to be readable as an
/// ordering, and a rainbow — the usual choice — has none. A reader who
/// cannot separate teal from amber still reads amber as hotter, and so does
/// a greyscale screenshot.
///
/// The stops are read out of the shader rather than restated, and the
/// weights are Rec. 709's, which is the luma the sRGB primaries are defined
/// against. **The two hue breaks are where this can fail quietly**: the ramp
/// jumps teal → amber at the hold budget and yellow → white at the expand
/// budget, so a stop chosen for its hue alone can easily land *below* the
/// one before it and leave two bands the eye orders backwards.
#[test]
fn the_heatmap_ramp_climbs_in_luminance() {
    let cluster = include_str!("../../../shaders/mesh_cluster.slang");
    let stop = |name: &str| -> [f32; 3] {
        let literal = cluster
            .split_once(&format!("static const float3 {name} = float3("))
            .unwrap_or_else(|| panic!("mesh_cluster.slang declares `{name}`"))
            .1
            .split_once(')')
            .expect("a float3 literal closes its parenthesis")
            .0;
        let channels: Vec<f32> = literal
            .split(',')
            .map(|channel| {
                channel
                    .trim()
                    .parse()
                    .unwrap_or_else(|_| panic!("`{channel}` of {name} is not a float"))
            })
            .collect();
        channels
            .try_into()
            .unwrap_or_else(|_| panic!("{name} is not three channels"))
    };
    // Rec. 709, the luma weights of the primaries sRGB is defined against.
    let luma = |rgb: [f32; 3]| 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    let names = [
        "HEAT_UNDER_LOW",
        "HEAT_UNDER_HIGH",
        "HEAT_BAND_LOW",
        "HEAT_BAND_HIGH",
        "HEAT_OVER",
    ];
    let mut previous = f32::NEG_INFINITY;
    for name in names {
        let rgb = stop(name);
        for channel in rgb {
            assert!(
                (0.0..=1.0).contains(&channel),
                "{name} has a channel outside [0, 1]: {rgb:?}"
            );
        }
        let here = luma(rgb);
        assert!(
            here > previous,
            "{name} is at luminance {here}, which does not climb past the stop before it \
             ({previous}) — the ramp is no longer readable as an ordering"
        );
        previous = here;
    }
    assert_eq!(
        stop("HEAT_OVER"),
        [1.0, 1.0, 1.0],
        "the over-budget stop is white, which is what makes the expand budget the brightest \
         thing in the frame"
    );
}

/// **The LOD view's threshold lies above the normals view's**, and both
/// shaders that declare it agree.
///
/// One float lane carries three states, so the thresholds have to be
/// ordered as well as separated: a `2.0` clears the normals threshold on its
/// way past, and only the order of the two tests keeps it out of the normals
/// branch. That order is asserted here rather than left to a reader.
#[test]
fn the_lod_view_threshold_lies_above_the_normals_view() {
    for (name, source) in [
        ("mesh.slang", include_str!("../../../shaders/mesh.slang")),
        (
            "mesh_cluster.slang",
            include_str!("../../../shaders/mesh_cluster.slang"),
        ),
    ] {
        let literal = source
            .split_once("static const float LOD_VIEW = ")
            .unwrap_or_else(|| panic!("{name} declares the LOD view's threshold"))
            .1
            .split_once(';')
            .expect("a declaration ends in a semicolon")
            .0;
        let threshold: f32 = literal
            .parse()
            .unwrap_or_else(|_| panic!("`{literal}` is not a float"));
        assert!(
            FrameUniforms::NORMALS_VIEW_ON < threshold && threshold < FrameUniforms::LOD_VIEW_ON,
            "{name} switches at {threshold}, which does not separate the \
         normals view's {} from the LOD view's {}",
            FrameUniforms::NORMALS_VIEW_ON,
            FrameUniforms::LOD_VIEW_ON,
        );
    }

    let mesh = include_str!("../../../shaders/mesh.slang");
    let lod = mesh
        .find("if (frame.ambient.w >= LOD_VIEW)")
        .expect("mesh.slang's fragment stage tests the LOD view");
    let normals = mesh
        .find("if (frame.ambient.w >= NORMALS_VIEW)")
        .expect("mesh.slang's fragment stage tests the normals view");
    assert!(
        lod < normals,
        "the LOD test must come first, or a frame asking for it is caught by \
     the normals threshold instead"
    );
}

/// **The shader's normals-view threshold really separates the two values the
/// host writes**, and it is `ambient`'s `w` that it compares.
///
/// A threshold outside the pair has no symptom on one side and is therefore
/// the drift worth a test: at or below
/// [`FrameUniforms::NORMALS_VIEW_OFF`] every frame the engine draws is the
/// debug view, and above [`FrameUniforms::NORMALS_VIEW_ON`] the key does
/// nothing and the renderer's own block test still passes, because that one
/// is about the bytes and this one is about what the shader does with them.
#[test]
fn the_normals_view_threshold_lies_between_the_two_values_the_host_writes() {
    let mesh = include_str!("../../../shaders/mesh.slang");
    let literal = mesh
        .split_once("static const float NORMALS_VIEW = ")
        .expect("mesh.slang declares the normals view's threshold")
        .1
        .split_once(';')
        .expect("a declaration ends in a semicolon")
        .0;
    let threshold: f32 = literal
        .parse()
        .unwrap_or_else(|_| panic!("`{literal}` is not a float"));
    assert!(
        FrameUniforms::NORMALS_VIEW_OFF < threshold && threshold < FrameUniforms::NORMALS_VIEW_ON,
        "the shader switches at {threshold}, which does not separate \
         {} from {}",
        FrameUniforms::NORMALS_VIEW_OFF,
        FrameUniforms::NORMALS_VIEW_ON,
    );

    assert!(
        mesh.contains("if (frame.ambient.w >= NORMALS_VIEW)"),
        "mesh.slang no longer compares the ambient's `w` against the threshold, so this crate \
         is writing the switch into a lane nothing reads"
    );
}
