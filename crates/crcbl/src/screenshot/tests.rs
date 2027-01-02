//! Tests for the screenshot module.

use super::*;
use crate::hal::ResourceState;

/// **The bloom fixture's RON is the effect set its golden was blessed
/// from.**
///
/// `Scene::Bloom` no longer names a `RenderEffects` literal — it parses
/// `BLOOM_STACK_RON` and compiles it — so the thing that could now go wrong
/// silently is a stack that parses and asks for a different frame. A missing
/// `bloom` field is a fixture with no halo in it; a missing `antialiasing`
/// one is the same picture through a different resolve. Both draw, and both
/// would need the golden re-blessed.
#[test]
fn bloom_stack_is_the_default_stack_plus_the_lens() {
    assert_eq!(
        bloom_stack().compile(),
        RenderEffects::DEFAULT_STACK.union(RenderEffects::BLOOM),
    );
}

/// `--size 4000000000x4000000000` used to reach an unchecked
/// `width * height * 4`, and `--size 100000x100000` a 40 GB allocation.
/// Both are now refused, and refused *before* a GPU is opened, which is
/// what makes this testable without one.
#[test]
fn an_absurd_frame_is_refused_before_a_backend_is_opened() {
    for (width, height) in [
        (u32::MAX, u32::MAX),
        (4_000_000_000, 4_000_000_000),
        (100_000, 100_000),
        (MAX_DIMENSION + 1, 1),
        (1, MAX_DIMENSION + 1),
    ] {
        let error = OffscreenSetup::open(width, height, Scene::default())
            .err()
            .unwrap_or_else(|| panic!("{width}x{height} is not a frame"));
        assert!(
            matches!(error, OffscreenError::TooLarge { .. }),
            "{width}x{height}: {error}"
        );
    }
}

/// A zero edge would make a swapchain nothing can present, and the error
/// says so rather than being a validation-layer message later.
#[test]
fn a_zero_sized_frame_is_refused() {
    for (width, height) in [(0, 16), (16, 0), (0, 0)] {
        assert!(
            matches!(
                OffscreenSetup::open(width, height, Scene::default()),
                Err(OffscreenError::Unusable(_))
            ),
            "{width}x{height} should be unusable"
        );
    }
}

/// The sprite scene is only diagnostic if it **batches**, and batching is
/// the submission order: `A A B A` is three batches, `A A B B` is two and
/// `A A A A` is one. One batch is exactly the case that hid the
/// `SV_InstanceID` divergence, because with a single draw the SPIR-V and
/// WGSL lowerings of the instance index are the same number.
#[test]
fn the_sprite_scene_submits_three_batches_and_returns_to_the_first_sheet() {
    let batches: Vec<usize> = SPRITE_ORDER.iter().fold(Vec::new(), |mut runs, sheet| {
        if runs.last() != Some(sheet) {
            runs.push(*sheet);
        }
        runs
    });
    assert_eq!(
        batches,
        vec![0, 1, 0],
        "the scene must interleave its sheets, not group them"
    );
    // The last batch is what the bug got wrong: its instances start at 3,
    // and a backend reading the wrong index draws instance 0 instead.
    assert!(
        SPRITE_ORDER.len() > batches.len(),
        "at least one batch must carry more than one instance"
    );
}

/// Every rectangle has to be inside the frame at every size the harness
/// renders, or the scene silently loses the batch the size cropped — and a
/// missing batch is the very thing it is there to catch.
#[test]
fn every_sprite_rectangle_is_on_screen_at_the_harness_sizes() {
    for (width, height) in [(256u32, 192u32), (97, 61), (1920, 1080), (192, 192)] {
        let half_width = SPRITE_HALF_HEIGHT * (width as f32 / height as f32);
        for rect in SPRITE_RECTS {
            let (left, right) = (rect[0], rect[0] + rect[2]);
            let (bottom, top) = (rect[1], rect[1] + rect[3]);
            assert!(
                left > -half_width && right < half_width,
                "{width}x{height}: {rect:?} runs off the side of a ±{half_width} view"
            );
            assert!(
                bottom > -SPRITE_HALF_HEIGHT && top < SPRITE_HALF_HEIGHT,
                "{width}x{height}: {rect:?} runs off the top or bottom"
            );
        }
    }
}

/// The alignment `SPECULAR_STRIP_PITCH` argues for is what keeps
/// `specular_aa`'s golden the same picture on a rasteriser carrying the
/// four sub-pixel bits Vulkan guarantees as on one carrying eight. The
/// builder asserts it vertex by vertex through the scene's camera; this
/// pins the constant the vertices are spaced by and the count they come
/// in, so the arithmetic is stated in a test that names it rather than
/// only inside a loop.
#[test]
fn the_specular_plate_is_cut_into_strips_two_pixels_wide() {
    let pixels = SPECULAR_STRIP_PITCH * SPECULAR_ALIGNED_PIXELS_PER_UNIT;
    assert!(
        (pixels - 2.0).abs() <= SPECULAR_ALIGNMENT_SLACK,
        "a strip is {pixels} pixels across, not the two the alignment needs"
    );
    assert_eq!(
        SPECULAR_STRIPS % SPECULAR_STRIPS_PER_CLUSTER,
        0,
        "a strip count that is not whole clusters leaves a remainder cluster with bounds \
         arithmetic of its own"
    );
    // Which is the builder's own assertion, over every vertex it writes,
    // projected through `specular_camera` and `specular_plate`.
    let _ = specular_plate_mesh();
}

/// The UI scene has to exercise rectangles, outlines and text — a frame of
/// rectangles never samples the glyph atlas, so a broken atlas binding
/// would draw an identical picture on both backends. Strokes are asserted
/// absent rather than ignored, so adding one to the scene has to come back
/// here and say what the comparison should expect of it.
#[test]
fn the_ui_scene_draws_text_a_rect_and_an_outline_inside_the_frame() {
    use crate::ui::draw_list::DrawCommand;

    for extent in [(256u32, 192u32), (97, 61), (1920, 1080)] {
        let list = ui_draw_list(extent);
        let (mut rects, mut outlines, mut texts, mut strokes, mut shapes) = (0, 0, 0, 0, 0);
        for command in list.commands() {
            match command {
                DrawCommand::Rect { min, max, .. } => {
                    rects += 1;
                    assert!(min.x >= 0.0 && min.y >= 0.0, "{extent:?}: {command:?}");
                    assert!(
                        max.x <= extent.0 as f32 && max.y <= extent.1 as f32,
                        "{extent:?}: {command:?}"
                    );
                }
                DrawCommand::RectOutline { .. } => outlines += 1,
                // The scene draws no strokes; counted so that adding one
                // later has to come back here and say what it expects.
                DrawCommand::Line { .. } | DrawCommand::Polyline { .. } => strokes += 1,
                // Nor pictures, rounded rectangles or parsed-font glyph runs
                // — the primitives and text scenes are where those are
                // drawn.
                DrawCommand::Image { .. }
                | DrawCommand::Texture { .. }
                | DrawCommand::RoundedRect { .. }
                | DrawCommand::Glyphs { .. } => shapes += 1,
                // The glyphs' extent is the atlas's business, so only the
                // anchor is checked here.
                DrawCommand::Text { pos, .. } => {
                    texts += 1;
                    assert!(
                        pos.x >= 0.0 && pos.y >= 0.0 && pos.y < extent.1 as f32,
                        "{extent:?}: {command:?}"
                    );
                }
            }
        }
        assert!(
            rects >= 2 && outlines == 1 && texts >= 1 && strokes == 0 && shapes == 0,
            "{extent:?}: {rects} rect(s), {outlines} outline(s), {texts} text(s), \
             {strokes} stroke(s), {shapes} image(s), rounded rect(s) or glyph run(s)"
        );
    }
}

/// One more frame than the ring is deep, so the last one is drawn into an
/// image an earlier one already used.
const LAPS: usize = RING_IMAGES as usize + 1;

/// Every barrier [`OffscreenSetup::draw_and_readback`] records on the
/// acquired swapchain image tells the truth, and every image goes back into
/// the ring in [`ResourceState::Present`].
///
/// # Why this is a state machine and not two `assert_eq!`s
///
/// A barrier is a *claim* about the state its image is already in, and both
/// halves of a wrong claim are silent here: the frame still renders, the
/// pixels still compare equal, and nothing above the seam ever reads the
/// state back. This module shipped with `from: ColorAttachment` on the
/// pre-copy barrier — the state the *last pass* leaves the target in, not
/// the state the graph hands it back in, which is
/// [`ForwardRenderer::present_target`]'s `final_state: Present` — and with
/// no barrier back at all, and the golden suite passed on every backend. It
/// took Vulkan's validation layer to say so, and only on the first of the
/// two.
///
/// So the observable has to be the command stream itself, which is what
/// `crcbl_hal::null`'s recorder is: replaying it with a tracker is the same
/// check a driver's validation layer performs, in the plain suite that runs
/// with no GPU at all.
///
/// # Why three frames
///
/// The ring is [`RING_IMAGES`] deep, so the third acquire is the first that
/// hands back an image a previous frame already used. A residual state is
/// invisible until then: it is legal for the graph to declare `Undefined`
/// coming in — every backend accepts that as "discard the contents" — but
/// D3D12 spells both `Undefined` and `Present` `D3D12_RESOURCE_STATE_COMMON`
/// and validates the *declared* before-state, so an image left in
/// `TransferSrc` makes the next trip's declaration false. `Present` at the
/// hand-back is what makes it true, and lap three is where the two differ.
#[test]
fn every_readback_barrier_declares_the_state_the_image_is_actually_in() {
    use crate::hal::null::{
        Command,
        Event,
        NullInstance,
        Recorder,
    };

    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let mut setup = OffscreenSetup::open_on(
        Box::new(instance),
        16,
        16,
        Scene::Cube,
        OffscreenSetup::OPTIONAL_FEATURES,
    )
    .expect("the null backend opens an offscreen setup");
    for _ in 0..LAPS {
        setup
            .draw_and_readback()
            .expect("the null backend records a frame and reads it back");
    }
    setup.finish().expect("the null device reaches idle");

    // The state each swapchain image was last left in, by handle. Two
    // entries at most, so a list rather than a map.
    let mut tracked: Vec<(crate::hal::ImageHandle, ResourceState)> = Vec::new();
    // The image each lap acquired, in order — asserted below to repeat.
    let mut per_lap: Vec<crate::hal::ImageHandle> = Vec::new();
    // The lap's own barriers, held until its copy names the image they are
    // about: the pre-copy barrier is recorded before the copy that
    // identifies it.
    let mut pending: Vec<crate::hal::ImageBarrier> = Vec::new();
    let mut current: Option<crate::hal::ImageHandle> = None;

    for event in recorder.events() {
        match event {
            Event::Acquired { .. } => {
                assert!(
                    current.is_none(),
                    "a lap acquired again before presenting the image it held"
                );
                pending.clear();
            }
            Event::Command {
                command: Command::Barrier { images, .. },
                ..
            } => pending.extend(images),
            Event::Command {
                command: Command::CopyImageToBuffer(copy),
                ..
            } => {
                assert!(
                    current.is_none(),
                    "this frame copies one image back per lap; a second copy \
                     means the image a barrier is about can no longer be \
                     identified by it"
                );
                current = Some(copy.image);
                per_lap.push(copy.image);
            }
            Event::Presented { .. } => {
                let image = current
                    .take()
                    .expect("a lap presents the image it copied back");
                for barrier in pending.drain(..).filter(|it| it.image == image) {
                    let slot = tracked.iter_mut().find(|(handle, _)| *handle == image);
                    let was = slot.as_ref().map_or(ResourceState::Undefined, |(_, s)| *s);
                    // `Undefined` is the one declaration that is true from
                    // anywhere: it discards the contents rather than
                    // claiming to know them.
                    assert!(
                        barrier.from == ResourceState::Undefined || barrier.from == was,
                        "a barrier declared {:?} -> {:?} on a swapchain image that is \
                         in {was:?}",
                        barrier.from,
                        barrier.to,
                    );
                    match slot {
                        Some((_, state)) => *state = barrier.to,
                        None => tracked.push((image, barrier.to)),
                    }
                }
                let (_, state) = tracked
                    .iter()
                    .find(|(handle, _)| *handle == image)
                    .expect("the lap barriered the image it copied");
                assert_eq!(
                    *state,
                    ResourceState::Present,
                    "present takes the image back into the ring, and the next trip \
                     round declares Undefined — which D3D12 spells COMMON and \
                     validates, so anything but Present here is a state the next \
                     lap's declaration contradicts"
                );
            }
            _ => {}
        }
    }

    assert_eq!(
        per_lap.len(),
        LAPS,
        "every lap must have copied its image back, or the barriers of the \
         ones that did not were never checked"
    );
    assert_eq!(
        per_lap[0],
        per_lap[LAPS - 1],
        "the ring is {RING_IMAGES} deep, so lap {LAPS} must re-use lap 1's image; \
         a ring that handed out a fresh image every time would never re-read a \
         residual state"
    );
    assert_ne!(
        per_lap[0], per_lap[1],
        "consecutive laps must take different ring images"
    );
}

#[test]
fn builtin_geometry_selection_survives_pending_open_and_preserves_preference() {
    use crate::hal::GeometryPath;
    use crate::hal::null::{
        NullInstance,
        Recorder,
    };

    let _process_video = crate::settings::process_video_test_guard();
    // Include the two builtin arms that delegate to public scene fixtures.
    for scene in [
        Scene::Cube,
        Scene::Aa,
        Scene::Ssr,
        Scene::Dunes,
        Scene::PointShadow,
    ] {
        for requested in [
            None,
            Some(GeometryPath::IndirectCount),
            Some(GeometryPath::IndirectPerBatch),
        ] {
            let recorder = Recorder::new();
            let instance = NullInstance::gpu_driven()
                .with_geometry_preference(GeometryPath::IndirectPerBatch)
                .with_recorder(recorder.clone());
            let optional_features = OffscreenSetup::OPTIONAL_FEATURES;
            let mut pending = PendingOffscreen {
                width: 16,
                height: 16,
                optional_features,
                build: Some(builtin_scene_build(scene, requested).unwrap()),
                phase: OpenPhase::Device(
                    OffscreenSetup::start_device(Box::new(instance), optional_features).unwrap(),
                ),
            };
            let setup = loop {
                if let Some(setup) = pending.poll().unwrap() {
                    break setup;
                }
            };
            assert_eq!(setup.caps().geometry_path(), GeometryPath::IndirectCount);
            assert_eq!(
                setup.preferred_geometry_path(),
                GeometryPath::IndirectPerBatch
            );
            assert_eq!(
                setup.geometry_path(),
                Some(requested.unwrap_or(GeometryPath::IndirectPerBatch)),
                "{scene:?}"
            );
            setup.finish().unwrap();
            assert_eq!(
                recorder.total_live_objects(),
                0,
                "{scene:?}: completed open leaked resources"
            );
            recorder.assert_valid();
        }
    }
}

/// `OffscreenSetup::probe` answers what an opened setup would, and gives
/// back everything it made. A latency on the device request drives its
/// wait loop through more than one poll.
#[test]
fn a_probe_reports_what_an_opened_setup_does_and_leaves_nothing_alive() {
    use crate::hal::null::{
        NullInstance,
        Recorder,
    };

    /// Polls the null device request answers `Pending` before it is ready.
    const DEVICE_LATENCY: u32 = 3;

    let probed = Recorder::new();
    probed.set_device_latency(DEVICE_LATENCY);
    let probe = OffscreenSetup::probe_on(Box::new(
        NullInstance::gpu_driven().with_recorder(probed.clone()),
    ))
    .expect("the null backend answers a probe");
    assert_eq!(probed.total_live_objects(), 0, "the probe leaked resources");
    probed.assert_valid();

    let opened = Recorder::new();
    let setup = OffscreenSetup::open_on(
        Box::new(NullInstance::gpu_driven().with_recorder(opened.clone())),
        16,
        16,
        Scene::Cube,
        OffscreenSetup::OPTIONAL_FEATURES,
    )
    .expect("the null backend opens an offscreen setup");
    let expected = DeviceProbe {
        backend: setup.backend(),
        adapter: setup.adapter().clone(),
        caps: setup.caps(),
    };
    setup.finish().expect("the null device reaches idle");
    assert_eq!(probe, expected);
}

/// **An adapter the driver will not open is stepped past**: listing
/// adapters opens none, so the first ranked one may refuse, and the setup
/// opens on the next rather than failing.
#[test]
fn a_probe_steps_past_an_adapter_that_will_not_open() {
    use crate::hal::AdapterId;
    use crate::hal::null::{
        NullInstance,
        Recorder,
    };

    let recorder = Recorder::new();
    recorder.refuse_device_on(AdapterId(0));
    let probe = OffscreenSetup::probe_on(Box::new(
        NullInstance::gpu_driven()
            .with_adapters(2)
            .with_recorder(recorder.clone()),
    ))
    .expect("the second adapter opens");
    assert_eq!(probe.adapter.id, AdapterId(1));
    assert_eq!(
        recorder.total_live_objects(),
        0,
        "the probe leaked resources"
    );
}

/// A device that reports out of band while it is probed fails the probe,
/// as it fails [`OffscreenSetup::finish`] — and is still given back.
#[test]
fn a_probe_fails_on_what_the_device_reported() {
    use crate::hal::null::{
        NullInstance,
        Recorder,
    };

    let recorder = Recorder::new();
    recorder.report_device_error("raised while probed");
    let result = OffscreenSetup::probe_on(Box::new(
        NullInstance::gpu_driven().with_recorder(recorder.clone()),
    ));
    assert!(
        matches!(&result, Err(OffscreenError::DeviceReported(message)) if message == "raised while probed"),
        "{result:?}"
    );
    assert_eq!(
        recorder.total_live_objects(),
        0,
        "the probe leaked resources"
    );
}

#[test]
fn builtin_geometry_selection_rejects_unsupported_tail_and_cleans_pending_open() {
    use crate::hal::GeometryPath;
    use crate::hal::null::{
        NullInstance,
        Recorder,
    };

    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let optional_features = OffscreenSetup::OPTIONAL_FEATURES;
    let pending = PendingOffscreen {
        width: 16,
        height: 16,
        optional_features,
        build: Some(builtin_scene_build(Scene::Cube, Some(GeometryPath::MeshShader)).unwrap()),
        phase: OpenPhase::Device(
            OffscreenSetup::start_device(Box::new(instance), optional_features).unwrap(),
        ),
    };
    assert!(
        matches!(OffscreenSetup::block_open(pending), Err(OffscreenError::Hal(crate::hal::HalError::UnsupportedFeatures { missing })) if missing == Features::MESH_SHADER)
    );
    assert_eq!(
        recorder.total_live_objects(),
        0,
        "rejected tail leaked offscreen resources"
    );
    recorder.assert_valid();
}

#[test]
fn builtin_geometry_selection_rejects_sprite_and_ui_before_backend_open() {
    for scene in [
        Scene::Sprite,
        Scene::Ui,
        Scene::UiPrimitives,
        Scene::UiTree,
        Scene::UiStyle,
        Scene::UiText,
        Scene::UiFocus,
        Scene::UiWidgets,
        Scene::UiTextInput,
        Scene::UiLayout,
        Scene::UiInspector,
    ] {
        assert!(
            matches!(
                OffscreenSetup::request_on_path(
                    16,
                    16,
                    scene,
                    crate::hal::GeometryPath::IndirectPerBatch
                ),
                Err(OffscreenError::Unusable(
                    "sprite and UI scenes do not use a forward geometry path"
                ))
            ),
            "{scene:?} accepted a geometry path it never uses"
        );
    }
}

/// The frame the requested [`Scene`] promises, and nothing left behind.
///
/// Every scene reaches the same [`OffscreenSetup::draw_and_readback`], and
/// what tells them apart is only which passes get hung off the swapchain
/// import — so the passes the device actually executed are the observable
/// that says the right one ran. A `Sprite` frame that quietly drew a cube,
/// or a `Ui` frame whose composite pass dropped out because
/// [`UiRenderer::add_passes`](crate::render::UiRenderer::add_passes) found
/// nothing to draw, both hand back the same pixel count and the same `Ok`.
///
/// This test replaced one that opened the null backend, hand-rolled a
/// swapchain and a graph beside this module rather than through it, and
/// asserted nothing at all — its own doc comment conceded it proved the
/// module compiles. [`crate::backend`] already covers opening the null
/// backend by name, and [`crate::render`] covers the forward pass list, so
/// what is left for this module to own is the composition above: which
/// passes each scene contributes, the shape of the bytes handed back, and
/// [`OffscreenSetup::finish`] giving back everything the setup took.
#[test]
fn every_scene_records_the_passes_it_names_and_gives_back_every_object_at_finish() {
    use crate::hal::null::{
        Event,
        NullInstance,
        Recorder,
    };

    // **The expected list names passes a console variable decides**, so this
    // holds the lock the tests that move those variables hold. Measured
    // rather than argued: without it, a run of this crate's suite where a
    // settings test has `r_ssao_blur_passes` at one while this frame is
    // recorded loses the `ssao-blur-2` row and fails here, which is a race
    // between two honest tests rather than anything wrong with either.
    let _process_video = crate::settings::process_video_test_guard();

    // `(kind, label)` as `Command::opens_pass` reports them.
    //
    // **The cube scene's compute triple appears once per cull, and there is
    // one cull per shadow cascade beside the camera's.** Built rather than
    // written out, so the list tracks
    // `crcbl_render::shadow::CASCADES` instead of being a literal that
    // silently stops matching when the count changes — which is the one
    // thing this assertion exists to notice, since a cascade whose cull
    // never ran draws an empty tile and an entirely lit frame.
    //
    // The light clustering dispatch joins the camera's triple and no cascade's,
    // because a cascade shades nothing: one froxel grid per camera is the whole
    // of what the light list costs a frame.
    //
    // **A shadowed light adds one more triple and nothing else**, which is
    // the one thing shadowed spots change about a frame's shape: a light that
    // was given an atlas tile gets a cull of its own, exactly as a cascade
    // does, and a light that was not given one costs nothing at all.
    // `forward_passes(0)` and `forward_passes(1)` differing by one triple is
    // what says the free tiles really are free.
    let forward_passes = |shadowed_lights: usize| {
        let mut passes: Vec<(&str, &str)> = Vec::new();
        for cull in 0..=(crcbl_render::shadow::CASCADES + shadowed_lights) {
            passes.extend([
                ("compute", "clear-counters"),
                ("compute", "cull"),
                ("compute", "draw-args"),
                ("compute", "draw-starts"),
                ("compute", "draw-scatter"),
            ]);
            if cull == 0 {
                passes.push(("compute", "light-cluster"));
            }
        }
        // Ambient occlusion added the middle four, in this order and no other:
        // the prepass has to write the depth `ssao` reads, `ssao-blur` has to
        // have raw occlusion to blur, `ssao-upsample` has to have a blurred
        // half-resolution channel to widen, and `forward` has to have the
        // full-resolution channel before it can scale its ambient by it. A
        // frame that runs them in any other order still draws — each pass reads
        // whatever the last frame left in the pooled transient — so the
        // sequence is asserted here rather than trusted to the graph.
        //
        // **`ssr` and `ssr-blur` are after `forward` and before `tonemap`,
        // and every half matters.** The march reads the depth prepass for a
        // colour out of the scene target, so it cannot run before the pass
        // that wrote that target; the blur cannot run before the march it
        // filters; and the blur *is* the composite, so a tonemap scheduled
        // first would resolve the frame without the reflections in it. None
        // of those mistakes is visible as anything but a picture.
        passes.extend([
            ("render", "shadow"),
            ("render", "depth-prepass"),
            ("render", "ssao"),
            ("render", "ssao-blur"),
            // **A second blur is a pass, so it is a row here.**
            // `r_ssao_blur_passes` defaults to two since 2026-09-03 and a
            // pass runs per count, which is also what makes a run at the
            // higher count checkable rather than asserted: this row appears
            // only when a second blur really ran. If that default moves
            // back, this test is what goes red — which is the job of a
            // fixture expectation.
            ("render", "ssao-blur-2"),
            ("render", "ssao-upsample"),
            ("render", "forward"),
            // **The pyramid the march climbs, and it is part of the march
            // rather than of the prepass**: `crcbl_render::hiz` records a
            // reduction per level only on the frames that reflect, so this
            // row disappears with `ssr` below rather than with
            // `depth-prepass` above. One level, because these fixtures
            // render at a size that halves once before hitting the floor
            // `crcbl_render::hiz` keeps — the same arithmetic that gives the
            // bloom chain below its single downsample.
            ("render", "hiz-1"),
            ("render", "ssr"),
            ("render", "ssr-blur"),
            ("render", "tonemap"),
            // **After the tonemap, and that is where the resolve belongs**:
            // it reads the display-space image the tonemap wrote and writes
            // the target. A resolve scheduled before it would filter the
            // scene's high-dynamic-range values, where the thresholds it
            // tests were fitted to a displayable image.
            //
            // Three rows rather than one, because
            // `RenderEffects::DEFAULT_STACK` carries CMAA2: the edge detect
            // and the shape classification are compute, and only the apply
            // draws. `crcbl_render`'s
            // `each_effect_toggle_removes_exactly_the_passes_it_owns` is
            // where the swap between the two tiers is pinned.
            ("compute", "cmaa2-edges"),
            ("compute", "cmaa2-shapes"),
            ("render", "cmaa2-apply"),
        ]);
        passes
    };
    let cube_passes = forward_passes(0);
    // **`Scene::Occluders` is the cube list with the occlusion cull's
    // second phase spliced in behind the prepass**, and where it goes is
    // the claim: the farthest pyramid is reduced from the early depth the
    // prepass wrote, the late cull reads that pyramid, the late scatter
    // reads the late cull's tags and the finish reads the scatter's counts,
    // and the late prepass draws what the finish counted — all before the
    // occlusion chain reads the depth. Four levels, because a 16×16 frame
    // halves four times before a level would reach one texel.
    let mut occluders_passes = forward_passes(0);
    let after_prepass = occluders_passes
        .iter()
        .position(|(_, label)| *label == "depth-prepass")
        .expect("every forward frame has a depth prepass")
        + 1;
    occluders_passes.splice(
        after_prepass..after_prepass,
        [
            ("render", "occlusion-hiz-1"),
            ("render", "occlusion-hiz-2"),
            ("render", "occlusion-hiz-3"),
            ("render", "occlusion-hiz-4"),
            ("compute", "occlusion-late"),
            ("compute", "draw-late-scatter"),
            ("compute", "draw-late-finish"),
            ("render", "depth-prepass-late"),
        ],
    );
    // The probe fixture disables reflections: its Rust mirror predicts only
    // diffuse irradiance, and a rough probe fallback would be an unmodelled
    // specular term in every measured floor pixel.
    let mut probe_passes = forward_passes(0);
    probe_passes.retain(|(_, label)| !matches!(*label, "hiz-1" | "ssr" | "ssr-blur"));
    // The spot scene's one light is a spot, it is the only candidate, and
    // there are tiles left after the cascades — so it holds one.
    let spot_shadow_passes = forward_passes(1);
    // **Two triples, not three**, and that is the point-light budget visible
    // in a frame's shape: `Scene::Lights` has three point lights, each of
    // which is `shadow::POINT_FACES` tiles, and the light region holds two
    // such runs — so the two most influential are shadowed and the third
    // lights without occluding.
    let lights_passes = forward_passes(2);
    // **The one fixture whose camera stack asks for the lens**, and the only
    // row here whose length is a function of the frame's size:
    // `crcbl_render::bloom` derives the chain from the extent, and a 16×16
    // target has room for exactly one level — so one downsample and the
    // composite that ends it.
    //
    // Spliced in front of the tonemap rather than written out from scratch,
    // because *where* it goes is the claim: the chain reads the image the
    // tonemap would have read and hands it a different one, so a chain
    // scheduled after the tonemap would resolve the frame without the halo in
    // it and still draw a picture.
    let mut bloom_passes = forward_passes(0);
    let before_tonemap = bloom_passes
        .iter()
        .position(|(_, label)| *label == "tonemap")
        .expect("every forward frame ends in a tonemap");
    bloom_passes.splice(
        before_tonemap..before_tonemap,
        [("render", "bloom-down-1"), ("render", "bloom-composite")],
    );
    // **`Scene::AtmosphereMirror` is the shortest forward frame here**, and
    // written out rather than derived because what it differs from the cube
    // list by is most of that list: its request is the reflection pair
    // alone, so there is no occlusion chain and no resolve, and with the
    // shadow bit clear the cascades cost no culls — one triple for the
    // camera and nothing else. `crcbl_render::shadow` still opens its atlas
    // pass to clear the tiles it will not draw into, which is why `shadow`
    // is still a row and why deriving this list from `forward_passes` would
    // have hidden that.
    let mirror_passes: &[(&str, &str)] = &[
        ("compute", "clear-counters"),
        ("compute", "cull"),
        ("compute", "draw-args"),
        ("compute", "draw-starts"),
        ("compute", "draw-scatter"),
        ("compute", "light-cluster"),
        ("render", "shadow"),
        ("render", "depth-prepass"),
        ("render", "forward"),
        ("render", "sky"),
        ("render", "hiz-1"),
        ("render", "ssr"),
        ("render", "ssr-blur"),
        ("render", "tonemap"),
    ];
    // **The same frame under an atmosphere composites its air**: the
    // composite runs on every atmosphere frame, fog effect or not, and it
    // sits after the sky and before the march — which is where
    // `crcbl_render::forward` puts it, so the mirror reflects a floor the
    // air is already in front of. Nothing of the local column runs: the
    // fog effect is not in this scene's request.
    let atmosphere_mirror_passes: Vec<(&str, &str)> = {
        let mut passes = mirror_passes.to_vec();
        let after_sky = passes
            .iter()
            .position(|(_, label)| *label == "sky")
            .expect("the mirror frame draws a background")
            + 1;
        passes.insert(after_sky, ("render", "volumetric-composite"));
        passes
    };
    // **`Scene::StillPool` is the cube scene's list with the water pair
    // spliced in after the reflection composite**, and where it goes is the
    // claim: the surface draws into the image the bloom chain and the
    // tonemap read, after the shared march has run, so a pair scheduled
    // anywhere else would either reflect in the march or miss the lens.
    let mut still_pool_passes = forward_passes(0);
    let after_reflection = still_pool_passes
        .iter()
        .position(|(_, label)| *label == "ssr-blur")
        .expect("every default forward frame composites its reflection")
        + 1;
    still_pool_passes.splice(
        after_reflection..after_reflection,
        [("render", "water-copy"), ("render", "water")],
    );
    // The background pass too: the pool has a sky, where the cube scene
    // does not, and `sky` is recorded straight after `forward`.
    let after_forward = still_pool_passes
        .iter()
        .position(|(_, label)| *label == "forward")
        .expect("every forward frame has a forward pass")
        + 1;
    still_pool_passes.insert(after_forward, ("render", "sky"));
    // **`Scene::Meadow` is the cube scene's list with the three grass
    // passes spliced in after the forward pass and before the background**,
    // and where they go is the claim: the cards are opaque scene content, so
    // the depth they write has to be in the buffer before the sky decides
    // which pixels it covers and before the pyramid the reflection march
    // climbs is built. The two dispatches are a pair rather than one because
    // the appends are an atomic add on the very word the clear zeroes —
    // `crcbl_render`'s `grass` module argues both.
    let mut meadow_passes = forward_passes(0);
    let after_forward = meadow_passes
        .iter()
        .position(|(_, label)| *label == "forward")
        .expect("every forward frame has a forward pass")
        + 1;
    meadow_passes.splice(
        after_forward..after_forward,
        [
            ("compute", "grass-clear"),
            ("compute", "grass-generate"),
            ("render", "grass"),
            // The background pass too: the meadow has a sky, where the cube
            // scene does not, and `sky` is recorded straight after the grass.
            ("render", "sky"),
        ],
    );
    let expected: [(Scene, &[(&str, &str)]); 28] = [
        (Scene::Cube, &cube_passes),
        // The cube scene's list again, and that is the whole of what
        // `Scene::Aa` costs a frame now: the resolve is in
        // `RenderEffects::DEFAULT_STACK`, so every forward row here carries
        // it and this fixture's own request adds nothing. What makes the
        // scene a fixture is its content — see that variant.
        (Scene::Aa, &cube_passes),
        // Not the cube scene's passes: `Scene::Lights` is the cube scene
        // with a longer light list, the clustering dispatch is one per
        // camera however many lights it assigns — and two of those lights
        // are shadowed, which costs the cull triples `lights_passes`
        // carries.
        (Scene::Lights, &lights_passes),
        // The same passes: `Scene::Dunes` is the same renderer with
        // different content, and a scene that quietly stopped running the
        // cull pair would still draw a plausible frame.
        (Scene::Dunes, &cube_passes),
        // **One triple more**, and it is the whole of what a shadowed light
        // costs a frame: `crcbl_render::shadow::Selection` gave this scene's
        // spot a tile, so the shadow pass runs a cull against the light's own
        // frustum before drawing into it. A scene whose light was refused a
        // tile records the cube scene's list unchanged — which is the shadows
        // plan's (`docs/rendering.md`) third decision, that such a light still
        // lights but does not occlude, visible in the frame's shape rather than
        // only in its pixels.
        (Scene::SpotShadow, &spot_shadow_passes),
        // **One triple, not six.** A point light's six faces are six
        // viewports and six matrices over *one* cull — the shadows plan's
        // fourth decision — so a shadowed point light costs a frame exactly
        // what a shadowed spot does. A frame that culled per face would record
        // five more triples here.
        (Scene::PointShadow, &spot_shadow_passes),
        // The cube scene's passes again: `Scene::Ao` is a different room
        // under a different sun, and neither of those is a pass. Its sun is
        // directional and its light list is empty, so it holds no atlas tile
        // — which is what makes this row `cube_passes` and not
        // `spot_shadow_passes`.
        (Scene::Ao, &cube_passes),
        // And again for `Scene::Ssr`, which is the cube scene's list for the
        // same two reasons: a directional sun and an empty light list, so no
        // atlas tile and no cull of its own. The `ssr` pass itself is in
        // every row here — it is not a scene's to opt into.
        (Scene::Ssr, &cube_passes),
        // The one row whose frame draws a **background**, and the one row
        // that asks for the reflection pair alone — see the variant, whose
        // bands are predicted absolutely and so cannot carry an occlusion
        // term or a resolve. `sky` sits after `forward` and before the
        // march, which is where `crcbl_render::forward` puts it: a sky
        // composited after the reflection would be a background the mirror
        // never saw.
        (Scene::AtmosphereMirror, &atmosphere_mirror_passes),
        // The row above less its composite, and that is a claim rather
        // than a coincidence: `Scene::GradientMirror` is that row with a
        // gradient in place of the atmosphere, and a sky is data the same
        // passes read rather than a pass of its own — only an atmosphere
        // has air to put in front of the floor. The `sky` row is still
        // here because a frame with either kind of sky draws a background.
        (Scene::GradientMirror, mirror_passes),
        // The only row that is not one of the two lists above: every other
        // fixture draws `RenderEffects::DEFAULT_STACK`, which leaves the
        // lens effect out — see that constant, and see `Scene::Bloom` for
        // why this one asks for it.
        (Scene::Bloom, &bloom_passes),
        // Unlike the other forward scenes, `Scene::Probes` explicitly
        // refuses the reflection pair: its absolute Rust-mirror assertion
        // measures diffuse irradiance alone, and rough probe specular would
        // otherwise be an unmodelled addition to every floor pixel.
        (Scene::Probes, &probe_passes),
        (Scene::StillPool, &still_pool_passes),
        (Scene::Meadow, &meadow_passes),
        // The same list: the shells and the fins are draws inside the
        // `grass` pass, not passes of their own.
        (Scene::MeadowShells, &meadow_passes),
        // And again: both levels of mesh blades are draws inside `grass`.
        (Scene::MeadowBlades, &meadow_passes),
        (Scene::Occluders, &occluders_passes),
        (
            Scene::Sprite,
            &[("render", "scene background"), ("render", "sprites")],
        ),
        (
            Scene::Ui,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        // The pictures are registered after the renderer's start-up upload,
        // so the first frame also copies them in before it draws — as a
        // copy, which opens no pass scope and so is not in this list;
        // `crcbl_render::ui_pass`'s own tests hold the copy.
        (
            Scene::UiPrimitives,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        (
            Scene::UiTree,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        (
            Scene::UiStyle,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        // The glyphs are rasterised by the frame that draws them, so it
        // copies them in first — a copy, and not in this list, as the
        // pictures above.
        (
            Scene::UiText,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        (
            Scene::UiFocus,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        (
            Scene::UiWidgets,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        (
            Scene::UiTextInput,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        (
            Scene::UiLayout,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
        (
            Scene::UiInspector,
            &[("render", "scene background"), ("render", "ui-composite")],
        ),
    ];

    for (scene, passes) in expected {
        let recorder = Recorder::new();
        let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
        let before = recorder.total_live_objects();

        // Without the parsed font the text scene has nothing to draw, and
        // is refused when it opens — by name, and leaking nothing.
        #[cfg(not(feature = "parsed-font"))]
        if scene == Scene::UiText {
            let refused = OffscreenSetup::open_on(
                Box::new(instance),
                16,
                16,
                scene,
                OffscreenSetup::OPTIONAL_FEATURES,
            );
            assert!(
                matches!(refused, Err(OffscreenError::Unusable(why)) if why.contains("parsed-font")),
                "{scene:?}"
            );
            assert_eq!(recorder.total_live_objects(), before, "{scene:?}");
            continue;
        }

        let mut setup = OffscreenSetup::open_on(
            Box::new(instance),
            16,
            16,
            scene,
            OffscreenSetup::OPTIONAL_FEATURES,
        )
        .expect("the null backend opens an offscreen setup");
        recorder.clear(); // the setup's uploads are not this frame's passes

        let (extent, pixels) = setup
            .draw_and_readback()
            .expect("the null backend records a frame and reads it back");
        assert_eq!(extent, (16, 16), "{scene:?}");
        assert_eq!(
            pixels.len(),
            16 * 16 * 4,
            "{scene:?}: the caller gets tightly packed RGBA, padding dropped"
        );

        let recorded: Vec<(String, String)> = recorder
            .events()
            .into_iter()
            .filter_map(|event| match event {
                Event::Command { command, .. } => command.opens_pass().map(|(kind, label)| {
                    (
                        kind.to_string(),
                        label
                            .expect("every pass this module adds is labelled")
                            .to_string(),
                    )
                }),
                _ => None,
            })
            .collect();
        let expected: Vec<(String, String)> = passes
            .iter()
            .map(|(kind, label)| ((*kind).to_string(), (*label).to_string()))
            .collect();
        assert_eq!(recorded, expected, "{scene:?}");
        // And the bound every sample sizes its timers with really does
        // cover them. Asserted here rather than beside the list above
        // because these are the passes the *device* was handed, which is
        // the same stream `PassTimers` brackets — a bound short of it times
        // a prefix of the frame and drops the rest, which is what the
        // samples' hand-picked `8` had been doing.
        assert!(
            recorded.len() <= crcbl_render::MAX_TIMED_PASSES as usize,
            "{scene:?}: {} passes recorded, past the bound of {}",
            recorded.len(),
            crcbl_render::MAX_TIMED_PASSES
        );

        setup.finish().expect("the null device reaches idle");
        assert_eq!(
            recorder.total_live_objects(),
            before,
            "{scene:?}: finish must give back every object the setup and the frame took"
        );
        recorder.assert_valid();
    }
}

/// An open that ends early, by an error or by being dropped, leaves neither
/// its surface nor its ring behind.
#[test]
fn a_failed_or_abandoned_open_leaves_nothing_alive() {
    use crate::hal::AdapterId;
    use crate::hal::null::{
        NullInstance,
        ObjectKind,
        Recorder,
    };

    let _process_video = crate::settings::process_video_test_guard();
    type Inject = fn(&Recorder);
    let cases: [(&str, Inject); 4] = [
        ("a refused surface", |recorder| {
            recorder.refuse_surface_on(AdapterId(0));
        }),
        ("a rejected device request", |recorder| {
            recorder.fail_next_device_request();
        }),
        ("a failed ring", |recorder| recorder.fail_create_after(0)),
        ("an open dropped while pending", |recorder| {
            recorder.set_device_latency(1);
        }),
    ];
    let mut left = Vec::new();
    for (what, inject) in cases {
        let recorder = Recorder::new();
        inject(&recorder);
        let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
        let optional_features = OffscreenSetup::OPTIONAL_FEATURES;
        let opening = OffscreenSetup::start_device(Box::new(instance), optional_features);
        if let Ok(opening) = opening {
            let mut pending = PendingOffscreen {
                width: 16,
                height: 16,
                optional_features,
                build: Some(builtin_scene_build(Scene::Cube, None).unwrap()),
                phase: OpenPhase::Device(opening),
            };
            assert!(
                !matches!(pending.poll(), Ok(Some(_))),
                "{what}: the injected case must not open"
            );
        }
        assert!(
            recorder
                .events()
                .iter()
                .any(|event| matches!(event, crate::hal::null::Event::Created { kind, .. } if *kind == ObjectKind::Surface)),
            "{what}: a surface was made"
        );
        if recorder.total_live_objects() != 0 {
            left.push((what, recorder.total_live_objects()));
        }
    }
    assert_eq!(left, [], "live objects after each case that left any");
}
