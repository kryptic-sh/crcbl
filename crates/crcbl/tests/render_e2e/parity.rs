//! Cross-geometry-path parity, device feature requests, device probe,
//! range-vs-bucket draw parity, and GPU culling counters.

use crcbl::hal::{Features, GeometryPath};
use crcbl::screenshot::{DeviceProbe, OffscreenSetup, Scene};
use crcbl_golden::Image;

use super::frames::{
    MIN_COLORS_CUBE, MIN_COLORS_DUNES, MIN_COLORS_SPRITE, MIN_COLORS_UI,
    every_sprite_slot_is_painted_and_the_gaps_are_not,
    the_cube_scene_drew_its_geometry_and_every_material_column,
    the_dunes_patch_fills_the_lower_frame_and_leaves_the_sky_alone,
    the_ui_panel_is_painted_and_the_bar_blends_over_two_backgrounds,
};
use super::{
    ClaimFrame, EXTENT, Offscreen, SUITE, channel_order, channels_differing, compare_scene_frames,
    draw_scene_on_every_geometry_path,
};

/// The cube on both geometry paths this machine can reach — see
/// [`draw_scene_on_every_geometry_path`].
///
/// **This is the scene the comparison is about.** [`Scene::Cube`] is the only one
/// of the three drawn by `crcbl-render`'s `ForwardRenderer`, and that renderer is
/// the only thing above the seam that branches on
/// [`GeometryPath`](crcbl::hal::GeometryPath): a mesh device records
/// `draw_mesh_tasks` against a mesh pipeline with no vertex stage and no index
/// buffer, where the others record an indirect call reading the same pool through
/// a vertex stage. Three instances, a material table and a base-colour page, none
/// of which `crcbl-vk`'s own `mesh.png` scene has.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_cube_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path(
        Scene::Cube,
        "cube",
        MIN_COLORS_CUBE,
        the_cube_scene_drew_its_geometry_and_every_material_column,
    );
}

/// The dunes patch on both geometry paths — see
/// [`draw_scene_on_every_geometry_path`].
///
/// **This is the two granularities of the LOD plan (`docs/rendering.md`)
/// compared in pixels.** The mesh arm descends the cluster DAG per cluster in
/// its amplification stage and the lesser arm takes a uniform cut per instance
/// in the cull pass; both are asserted here to produce the *same frame*, byte
/// for byte.
///
/// That is a real claim rather than a tautology, and it is one this scene's
/// camera and budget make available: at a one-pixel budget from two units off
/// the patch's near edge every group is expanded, so the per-cluster cut is the
/// whole of level 0 and the uniform cut's level is 0 — the same triangles by two
/// entirely different routes, one through an index pool and a vertex stage and
/// one through cluster records and a mesh stage.
///
/// **It is also why this is a pixel comparison and not the comparison.** Move
/// the camera back or raise the budget and the two paths diverge *by design*:
/// the per-cluster cut mixes levels across the surface where the uniform one
/// cannot, and the frames stop being equal. What stays true at every camera is
/// that the uniform cut's level is the finest level the per-cluster cut draws,
/// and that is asserted in numbers by `crcbl-shaders`'
/// `the_uniform_level_is_the_finest_level_the_per_cluster_cut_draws` and on real
/// devices by `crcbl-vk`'s
/// `the_two_geometry_paths_agree_about_how_fine_the_dunes_patch_is`.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_dunes_scene_draws_the_same_frame_on_every_geometry_path() {
    draw_scene_on_every_geometry_path(
        Scene::Dunes,
        "dunes",
        MIN_COLORS_DUNES,
        the_dunes_patch_fills_the_lower_frame_and_leaves_the_sky_alone,
    );
}

/// The sprite scene under two optional device feature requests.
///
/// `crcbl-render`'s sprite pass reads no
/// [`GeometryPath`](crcbl::hal::GeometryPath), so the two arms here differ only in
/// whether mesh shading was requested from the device. The test reports
/// whether that request changed the granted features: enabling an extension changes a Vulkan
/// device's pipeline cache, its enabled feature struct and, on some drivers, its
/// shader compiler — and nothing else in this tree would notice if that moved a
/// pass that never asked for it.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_sprite_scene_draws_the_same_frame_under_device_feature_requests() {
    draw_scene_under_device_feature_requests(
        Scene::Sprite,
        "sprite",
        MIN_COLORS_SPRITE,
        every_sprite_slot_is_painted_and_the_gaps_are_not,
    );
}

/// The UI scene under two optional device feature requests; like sprites,
/// this renderer has no forward geometry tail.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_ui_scene_draws_the_same_frame_under_device_feature_requests() {
    draw_scene_under_device_feature_requests(
        Scene::Ui,
        "ui",
        MIN_COLORS_UI,
        the_ui_panel_is_painted_and_the_bar_blends_over_two_backgrounds,
    );
}

/// **The device probe is the device a setup draws on.** Every per-path test
/// chooses its tails from [`OffscreenSetup::probe`] rather than from a scene it
/// built and threw away, and asserts each arm's features against it. If the
/// probe opened another adapter or asked for other features, those arms would
/// compare against the wrong answer, or skip a tail the device has without
/// saying so. So the probe is held here to what a setup opened on the same
/// backend reports.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_device_probe_reports_what_an_opened_setup_does() {
    crcbl_core::log::init_logging();
    let probe = OffscreenSetup::probe().unwrap_or_else(|why| panic!("a GPU backend opens: {why}"));
    let setup = OffscreenSetup::open(EXTENT.0, EXTENT.1, Scene::Cube)
        .unwrap_or_else(|why| panic!("a GPU backend opens for the cube scene: {why}"));
    let setup = Offscreen::guard(SUITE, setup);
    let opened = DeviceProbe {
        backend: setup.backend(),
        adapter: setup.adapter().clone(),
        caps: setup.caps(),
    };
    setup.finish();
    assert_eq!(
        probe, opened,
        "the probe and an opened setup disagree about the device"
    );
    eprintln!(
        "crcbl render e2e: the probe on {} adapter {:?} reports what the cube setup does: {:?}",
        probe.backend, probe.adapter.name, probe.caps.features
    );
}

/// **A range of buckets per call draws the frame a call per bucket draws,
/// byte for byte**, on every tail — both indirect ones and the mesh one, with
/// and without its amplification stage — and every scene that draws forward
/// geometry.
///
/// The two arms are one scene on one exact tail, on devices asked for the same
/// features but for [`Features::DRAW_INDEX`] — which is what moves
/// `ForwardRenderer`'s prepass, colour pass and every shadow view from a bind
/// and a call per bucket onto one bind and one multi-draw per range, each draw
/// finding its bucket's words through SPIR-V's `DrawIndex`: the run and mesh
/// in the vertex stages, the run, clusters and argument structure in the task
/// and mesh stages. Same adapter, same driver, same shaders: no pixel may
/// differ. A draw of a range that read its first bucket's words for every
/// bucket moves every mesh but the first of each range onto another's
/// geometry, which the scenes with more than one mesh show at once.
///
/// The mesh tail is drawn twice because it reads the index in two places: the
/// amplification stage hands it on in the payload, and `meshMain` — the stage
/// a device without `TASK_SHADER` draws through — reads its own. That second
/// arm skips [`Scene::Dunes`], whose hierarchy no un-amplified stage can draw.
///
/// **Behind a task stage these scenes' runs are all shorter than the shortest
/// range the mesh tail draws in one call**, so that arm compares the split
/// path — a call per bucket recorded out of a ranged list — against the plain
/// one. `mesh_e2e`'s `a_ranged_mesh_field_draws_as_a_call_per_bucket_does`
/// draws a run long enough to become one call through the task stage.
///
/// A backend that does not declare the feature — every one but Vulkan — has
/// nothing to compare, and says so rather than passing quietly.
///
/// **One test per tail**, each calling this, because the four together drew
/// over a hundred and twenty frames and outlasted nextest's per-test limit on
/// lavapipe; apart, each fits and they run side by side.
fn a_call_per_range_draws_every_scene_as_a_call_per_bucket_does(
    path: GeometryPath,
    dropped: Features,
) {
    crcbl_core::log::init_logging();
    let probe = OffscreenSetup::probe().unwrap_or_else(|why| panic!("a GPU backend opens: {why}"));
    let features = probe.caps.features;
    let backend = probe.backend;
    if !features.contains(Features::DRAW_INDEX | Features::MULTI_DRAW_INDIRECT) {
        eprintln!(
            "crcbl render e2e: {backend} declares no draw index, so every tail records a call \
             per bucket and there is no ranged frame to compare"
        );
        return;
    }
    // The arm is a tail and the features its devices are *not* asked for, on
    // top of the draw index the call-per-bucket half drops.
    let drawable = match path {
        GeometryPath::IndirectCount => features.contains(Features::DRAW_INDIRECT_COUNT),
        GeometryPath::IndirectPerBatch => true,
        GeometryPath::MeshShader => {
            features.contains(Features::MESH_SHADER)
                && (dropped.contains(Features::TASK_SHADER)
                    || features.contains(Features::TASK_SHADER))
        }
    };
    if !drawable {
        eprintln!(
            "crcbl render e2e: {backend} cannot draw {path:?} dropping {dropped:?}, so there is \
             no frame to compare"
        );
        return;
    }
    let mut compared = 0;
    for scene in [
        Scene::Cube,
        Scene::Lights,
        Scene::Spot,
        Scene::SpotShadow,
        Scene::PointShadow,
        Scene::AreaLight,
        Scene::FillLight,
        Scene::AlphaMask,
        Scene::DoubleSided,
        Scene::SpecularAa,
        Scene::Ao,
        Scene::Ssr,
        Scene::Bloom,
        Scene::Aa,
        Scene::Probes,
        Scene::Dunes,
    ] {
        if matches!(scene, Scene::Dunes) && dropped.contains(Features::TASK_SHADER) {
            continue;
        }
        let frames = [false, true].map(|ranged| {
            let asked = OffscreenSetup::OPTIONAL_FEATURES.difference(dropped);
            let asked = if ranged {
                asked
            } else {
                asked.difference(Features::DRAW_INDEX)
            };
            let setup = OffscreenSetup::open_on_path_with(EXTENT.0, EXTENT.1, scene, path, asked)
                .unwrap_or_else(|why| panic!("{scene:?} opens on {path:?}: {why}"));
            let mut setup = Offscreen::guard(SUITE, setup);
            assert_eq!(setup.geometry_path(), Some(path));
            assert_eq!(
                setup.caps().features.contains(Features::DRAW_INDEX),
                ranged,
                "{scene:?} on {path:?}: the device was not granted what the arm asked for"
            );
            assert!(
                !setup.caps().features.intersects(dropped),
                "{scene:?} on {path:?}: the device was granted {dropped:?}, which the arm \
                 dropped"
            );
            let format = setup.format();
            let ((width, height), pixels) = setup
                .draw_and_readback()
                .unwrap_or_else(|why| panic!("{scene:?} renders on {path:?}: {why}"));
            setup.finish();
            Image::from_readback(width, height, &pixels, channel_order(format))
                .expect("the readback is exactly one image")
        });
        let (differing, worst, named) = channels_differing(&frames[0], &frames[1]);
        assert_eq!(
            differing, 0,
            "{scene:?} on {path:?}, dropping {dropped:?}: a call per range differs from a \
             call per bucket in {differing} channels (worst {worst}), first at {named:?}"
        );
        compared += 1;
    }
    eprintln!(
        "crcbl render e2e: {compared} scene frames drawn a call per range on {path:?}, dropping \
         {dropped:?}, match their call-per-bucket frames on {backend}"
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_call_per_range_on_the_count_tail_draws_as_a_call_per_bucket_does() {
    a_call_per_range_draws_every_scene_as_a_call_per_bucket_does(
        GeometryPath::IndirectCount,
        Features::empty(),
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_call_per_range_on_the_batch_tail_draws_as_a_call_per_bucket_does() {
    a_call_per_range_draws_every_scene_as_a_call_per_bucket_does(
        GeometryPath::IndirectPerBatch,
        Features::empty(),
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_call_per_range_on_the_mesh_tail_draws_as_a_call_per_bucket_does() {
    a_call_per_range_draws_every_scene_as_a_call_per_bucket_does(
        GeometryPath::MeshShader,
        Features::empty(),
    );
}

#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn a_call_per_range_on_an_unamplified_mesh_tail_draws_as_a_call_per_bucket_does() {
    a_call_per_range_draws_every_scene_as_a_call_per_bucket_does(
        GeometryPath::MeshShader,
        Features::TASK_SHADER,
    );
}

/// Sprite/UI do not consume the forward geometry selector. This preserves their
/// image check under feature requests and reports whether the device negotiated
/// any difference, including native backends that keep both requests identical.
fn draw_scene_under_device_feature_requests(
    scene: Scene,
    name: &str,
    min_colors: usize,
    inspect: fn(&Image),
) {
    crcbl_core::log::init_logging();
    assert!(matches!(scene, Scene::Sprite | Scene::Ui));
    let mesh_stage = Features::MESH_SHADER.union(Features::TASK_SHADER);
    let mut frames = Vec::new();
    let mut adapter = None;
    for optional in [
        OffscreenSetup::OPTIONAL_FEATURES.union(mesh_stage),
        OffscreenSetup::OPTIONAL_FEATURES.difference(mesh_stage),
    ] {
        let setup = OffscreenSetup::open_with(EXTENT.0, EXTENT.1, scene, optional)
            .unwrap_or_else(|why| panic!("a GPU backend opens for the {name} scene: {why}"));
        let mut setup = Offscreen::guard(SUITE, setup);
        assert_eq!(
            setup.geometry_path(),
            None,
            "{name} does not select a forward geometry tail"
        );
        let identity = (setup.backend(), setup.adapter().name.clone());
        assert_eq!(
            adapter.get_or_insert(identity.clone()),
            &identity,
            "the feature requests opened different adapters"
        );
        let features = setup.caps().features;
        let format = setup.format();
        let ((width, height), pixels) = setup
            .draw_and_readback()
            .unwrap_or_else(|why| panic!("the {name} frame renders: {why}"));
        setup.finish();
        assert_eq!((width, height), EXTENT);
        frames.push((
            features,
            Image::from_readback(width, height, &pixels, channel_order(format))
                .expect("the readback is exactly one image"),
        ));
    }
    eprintln!(
        "crcbl render e2e: {name} device feature requests negotiated {} — no forward geometry-path comparison",
        if frames[0].0 == frames[1].0 {
            "identical features (no device variation)"
        } else {
            "different features"
        }
    );
    compare_scene_frames(
        scene,
        name,
        min_colors,
        inspect,
        ClaimFrame::TheOneTheGoldenIs,
        "mesh features requested",
        &frames[0].1,
        "mesh features omitted",
        &frames[1].1,
        None,
    );
}

/// **The culling counters reach the CPU on whichever backend drew the frame**,
/// several frames after the frame they are about.
///
/// This is the profiling plan's (`docs/tooling.md`) culling statistics, read
/// back from the GPU and checked on the backend `CRCBL_GPU` names — and the
/// point of running it here rather than only in `crcbl-vk`'s suite is **wgpu**,
/// whose readback is asynchronous by nature: `map_async` resolves on a later
/// turn of the event loop and only inside a poll, so a ring that works against
/// Vulkan's always-mapped allocation says nothing about a browser's.
/// `crcbl_render::cull_stats`' poll shape is what has to hold on both, and the
/// frame loop below never waits for it.
///
/// # What this asserts, and what it deliberately leaves to `crcbl-vk`
///
/// [`Scene::Cube`] has nothing outside the camera's frustum, so the survivor
/// count here **equals** the submitted count and this cannot tell a cull from a
/// counter wired to the pool's size. That claim needs a scene with something
/// parked off screen, and it is made against a real driver by `crcbl-vk`'s
/// `the_culling_counters_come_back_off_the_gpu_and_are_the_culls_own_answer`.
///
/// What it does assert is everything that is backend-shaped:
///
/// * nothing is reported before a readback has been polled at all, so a number
///   here is not one the CPU made up before any readback landed — and one does
///   arrive, within a bounded number of frames rather than never;
/// * the number that arrives is the instance survivor **word** — reading the
///   cluster word or the light-overflow word beside it, or a buffer no copy ever
///   reached, would all give zero, and zero is not this scene;
/// * it is stamped with the frame it came from, and that frame is older than the
///   frame just drawn.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-render-e2e.sh"]
fn the_culling_counters_come_back_off_the_gpu_on_this_backend() {
    crcbl_core::log::init_logging();

    let setup = OffscreenSetup::open(EXTENT.0, EXTENT.1, Scene::Cube)
        .unwrap_or_else(|why| panic!("a GPU backend opens for the cube scene: {why}"));
    let mut setup = Offscreen::guard(SUITE, setup);
    eprintln!(
        "crcbl render e2e: culling counters on {backend}, {path:?}",
        backend = setup.backend(),
        path = setup
            .geometry_path()
            .unwrap_or_else(|| setup.caps().geometry_path()),
    );

    // A frame records the copy and the next frame requests the readback for it,
    // so the third frame is the first that can poll anything: a report before
    // that is one nothing asked the GPU for.
    let floor = 2;

    for frame in 1..=floor {
        setup.draw_and_readback().expect("the frame renders");
        let counters = setup.counters();
        assert_eq!(
            counters.drawn, None,
            "frame {frame} is before the first poll, so the row must still say `indirect`",
        );
        assert_eq!(counters.cull_frame, None);
    }

    // And then it has to arrive. **Bounded, and that is the assertion**: how
    // many polls a readback needs is the backend's business — wgpu's `map_async`
    // resolves on a later poll and a browser's answers a frame after the
    // question — so a ring that throws an unanswered poll away reports nothing
    // for ever, and a test that waited without a bound would hang rather than
    // say so.
    let bound = 32;
    let mut rendered = floor;
    while setup.counters().cull_frame.is_none() {
        assert!(
            rendered < floor + bound,
            "no culling report arrived in {bound} frames; the readback is being polled and \
             released rather than answered",
        );
        setup.draw_and_readback().expect("the frame renders");
        rendered += 1;
    }
    let counters = setup.counters();
    eprintln!("crcbl render e2e: counters after {rendered} frames — {counters:?}");
    let drawn = counters
        .drawn
        .expect("the ring has come round, so there is a survivor count");
    assert_eq!(
        drawn, counters.instances,
        "every instance in this scene is in front of the camera, so the cull kept them all \
         — and a zero here is a copy that never landed: {counters:?}",
    );
    assert!(
        drawn > 1,
        "one would be the tonemap's own triangle and nothing else: {counters:?}",
    );
    let cull_frame = counters.cull_frame.expect("a readback answered");
    assert!(
        cull_frame >= 1 && cull_frame < rendered,
        "the report names frame {cull_frame} on a run that has drawn {rendered}: {counters:?}",
    );

    setup.finish();
}
