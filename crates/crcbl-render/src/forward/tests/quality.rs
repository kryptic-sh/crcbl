//! Anisotropy updates, render-scale clamping, internal extents, and upscaling.

use super::*;

/// The page's anisotropy is the default clamped to the device, and
/// one on a device that was not granted the feature — whatever its limit
/// says.
///
/// The last arm is the one worth having: `gate_limits_on_features` narrows
/// a declined feature's limit on `crcbl-vk`, but a backend that did not
/// would report sixteen beside an absent feature, and a clamp that read the
/// limit alone would ask for a sampler the device refuses.
#[test]
fn the_anisotropy_is_the_default_clamped_to_what_the_device_granted() {
    let caps = |features: Features, max_sampler_anisotropy: f32| DeviceCaps {
        features,
        limits: crcbl_hal::Limits {
            max_sampler_anisotropy,
            ..crcbl_hal::Limits::desktop()
        },
    };
    let granted = Features::SAMPLER_ANISOTROPY;
    assert!(
        (ForwardRenderer::anisotropy_for(&caps(granted, 16.0)) - DEFAULT_ANISOTROPY).abs()
            < f32::EPSILON,
        "a device above the default gets the default"
    );
    assert!(
        (ForwardRenderer::anisotropy_for(&caps(granted, 4.0)) - 4.0).abs() < f32::EPSILON,
        "a device below the default gets its own limit"
    );
    assert!(
        (ForwardRenderer::anisotropy_for(&caps(Features::empty(), 16.0)) - 1.0).abs()
            < f32::EPSILON,
        "a device that was not granted the feature gets one, whatever its limit says"
    );
}

/// A new anisotropy is a new sampler, and every slot moves onto it at its
/// own frame — the old one living until the last slot has left it.
///
/// Counted on the null recorder rather than looked at: the sampler count
/// rises by one at the call, holds through every slot's frame but the
/// last, and falls back there, while the live group count never moves at
/// all — every rebuilt group replaced one. A rebuild that leaked, one that
/// destroyed a group a slot in flight still held, and one that never
/// happened each move one of those counts; a second lap of the ring
/// creating any group at all would be a rebuild that did not know it was
/// done.
#[test]
fn a_new_anisotropy_moves_each_slot_at_its_own_frame_and_retires_the_old() {
    let (recorder, device, queue) =
        open_with(Features::GPU_DRIVEN.union(Features::SAMPLER_ANISOTROPY));
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    assert!(
        (renderer.anisotropy() - DEFAULT_ANISOTROPY).abs() < f32::EPSILON,
        "a renderer nobody has called the setter on samples at the default"
    );
    let samplers = recorder.live_objects(ObjectKind::Sampler);
    let groups = recorder.live_objects(ObjectKind::BindGroup);
    let groups_created = || {
        recorder
            .events()
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    Event::Created {
                        kind: ObjectKind::BindGroup,
                        ..
                    }
                )
            })
            .count()
    };

    renderer
        .set_anisotropy(device, DEFAULT_ANISOTROPY)
        .expect("the device allows it");
    assert_eq!(
        recorder.live_objects(ObjectKind::Sampler),
        samplers,
        "the value in force creates nothing"
    );

    renderer
        .set_anisotropy(device, 4.0)
        .expect("the device allows it");
    assert!((renderer.anisotropy() - 4.0).abs() < f32::EPSILON);
    assert_eq!(
        recorder.live_objects(ObjectKind::Sampler),
        samplers + 1,
        "the new sampler stands beside the one every slot still names"
    );
    assert_eq!(
        recorder.live_objects(ObjectKind::BindGroup),
        groups,
        "no group moves until its slot's frame"
    );

    for round in 0..FRAMES_IN_FLIGHT {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let expected = if round + 1 < FRAMES_IN_FLIGHT {
            samplers + 1
        } else {
            samplers
        };
        assert_eq!(
            recorder.live_objects(ObjectKind::Sampler),
            expected,
            "round {round}: the replaced sampler lives until the last slot has left it"
        );
        assert_eq!(
            recorder.live_objects(ObjectKind::BindGroup),
            groups,
            "round {round}: every rebuilt group replaced one"
        );
    }
    let created = groups_created();
    for _ in 0..FRAMES_IN_FLIGHT {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
    }
    assert_eq!(
        groups_created(),
        created,
        "a slot already on the sampler in force rebuilds nothing"
    );

    // The clamp: the device's ceiling above it, off below one, the default
    // for a value that is not a number.
    let ceiling = device.caps().limits.max_sampler_anisotropy;
    renderer
        .set_anisotropy(device, ceiling * 4.0)
        .expect("clamped to what the device allows");
    assert!((renderer.anisotropy() - ceiling).abs() < f32::EPSILON);
    renderer
        .set_anisotropy(device, 0.0)
        .expect("one is the value that turns it off");
    assert!((renderer.anisotropy() - 1.0).abs() < f32::EPSILON);
    renderer
        .set_anisotropy(device, f32::NAN)
        .expect("the default is a sampler the device allows");
    assert!((renderer.anisotropy() - DEFAULT_ANISOTROPY).abs() < f32::EPSILON);

    recorder.assert_valid();
    renderer.destroy(device);
    assert_eq!(
        recorder.live_objects(ObjectKind::Sampler),
        0,
        "the samplers no slot ever adopted went with the renderer"
    );
}

/// A device without the feature samples isotropically whatever is asked:
/// the ceiling is one, so the clamp lands on the value already in force and
/// no sampler is created that `create_sampler` would refuse.
#[test]
fn a_device_without_the_feature_keeps_the_page_isotropic_whatever_is_asked() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    assert!(
        !device
            .caps()
            .features
            .contains(Features::SAMPLER_ANISOTROPY),
        "the default request does not name the feature"
    );
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    assert!((renderer.anisotropy() - 1.0).abs() < f32::EPSILON);
    let samplers = recorder.live_objects(ObjectKind::Sampler);

    renderer
        .set_anisotropy(device, DEFAULT_ANISOTROPY)
        .expect("asks for nothing the device lacks");
    assert!((renderer.anisotropy() - 1.0).abs() < f32::EPSILON);
    assert_eq!(recorder.live_objects(ObjectKind::Sampler), samplers);
    renderer.destroy(device);
}

/// The knob clamps to the range it documents, in both directions and on a
/// value that is neither.
///
/// **The `NaN` arm is the one worth having.** A slider that divided by a
/// zero, or a settings file that carried a nonsense string, reaches this
/// with a value that fails every comparison it is put through — so a naive
/// `clamp` would keep it, `internal_extent` would multiply by it, and the
/// `as u32` below would produce a zero extent and a device error a long way
/// from here.
#[test]
fn the_render_scale_is_clamped_to_the_range_it_documents() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    assert!(
        (renderer.render_scale() - 1.0).abs() < f32::EPSILON,
        "a renderer nobody has called the setter on draws at full scale"
    );

    renderer.set_render_scale(0.5);
    assert!((renderer.render_scale() - 0.5).abs() < f32::EPSILON);

    // Above one is supersampling, which this filter is the wrong one for.
    renderer.set_render_scale(2.0);
    assert!((renderer.render_scale() - 1.0).abs() < f32::EPSILON);

    renderer.set_render_scale(0.01);
    assert!((renderer.render_scale() - MIN_RENDER_SCALE).abs() < f32::EPSILON);

    renderer.set_render_scale(f32::NAN);
    assert!((renderer.render_scale() - 1.0).abs() < f32::EPSILON);
    renderer.set_render_scale(f32::INFINITY);
    assert!((renderer.render_scale() - 1.0).abs() < f32::EPSILON);

    renderer.destroy(device);
    recorder.assert_valid();
}

/// The internal extent is the target rounded, never zero, and is the target
/// itself at full scale.
///
/// **The floor is not decoration.** A transient image of zero extent is a
/// device error rather than a small frame, and a 4×3 target at the minimum
/// scale is exactly the arithmetic that would produce one.
#[test]
fn the_internal_extent_rounds_and_never_reaches_zero() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    assert_eq!(
        renderer.internal_extent((1920, 1080)),
        (1920, 1080),
        "full scale is the absence of the feature, not a resize by one"
    );

    renderer.set_render_scale(0.5);
    assert_eq!(renderer.internal_extent((1920, 1080)), (960, 540));

    // Rounds rather than truncating: 1920 * 0.7 is 1344, and 1080 * 0.7 is
    // 756 — both exact — so a target that does *not* divide evenly is what
    // shows the rounding. 1281 * 0.7 = 896.7.
    renderer.set_render_scale(0.7);
    assert_eq!(renderer.internal_extent((1281, 1080)), (897, 756));

    renderer.set_render_scale(MIN_RENDER_SCALE);
    assert_eq!(renderer.internal_extent((4, 3)), (1, 1));
    assert_eq!(
        renderer.internal_extent((0, 0)),
        (1, 1),
        "a minimised window is the caller's zero extent, and this may not \
         pass it through as one"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **The upscale is a pass below full scale and is not there above it**, and
/// the frame is otherwise the same list.
///
/// This is the observable the knob is: everything else about it — the
/// clamps, the rounding — is arithmetic that could be right while the frame
/// went on being drawn at the caller's extent. What says the feature works
/// is that the pass appears, that it appears **last**, and that switching it
/// off leaves the frame that was there before it existed.
#[test]
fn the_upscale_is_the_last_pass_and_only_below_full_scale() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image_at(device, TEST_EXTENT);
    let pool = crate::TransientPool::new();

    let full = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        !full.contains(&"upscale".to_string()),
        "a frame at full scale has no upscale in it: {full:?}"
    );

    renderer.set_render_scale(0.5);
    let scaled = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert_eq!(
        scaled.iter().filter(|label| *label == "upscale").count(),
        1,
        "a scaled frame records exactly one upscale: {scaled:?}"
    );
    // Last of the passes that draw. The statistics copy is genuinely after
    // it and says so — see the comment on `add_copy_pass`'s placement.
    let upscale = scaled
        .iter()
        .position(|label| label == "upscale")
        .expect("the assertion above");
    let tonemap = scaled
        .iter()
        .position(|label| label == "tonemap")
        .expect("every frame tonemaps");
    assert!(
        upscale > tonemap,
        "the upscale carries what the post chain ended with: {scaled:?}"
    );

    // **The pyramid gets shorter, and that is the evidence the rest of the
    // frame really is smaller.** Everything above this is about the last
    // pass; a knob that added an upscale while going on rendering at the
    // caller's extent would pass every one of those assertions and save
    // nothing. `crate::hiz`'s chain is as long as the extent allows, so the
    // level count is a number read out of the frame that can only be the
    // internal extent's.
    let levels = |passes: &[String]| {
        passes
            .iter()
            .filter(|label| label.starts_with("hiz-"))
            .count()
    };
    let internal = renderer.internal_extent(TEST_EXTENT);
    assert_eq!(levels(&full), crate::hiz::levels_for(TEST_EXTENT) as usize);
    assert_eq!(levels(&scaled), crate::hiz::levels_for(internal) as usize);
    assert!(
        levels(&scaled) < levels(&full),
        "at this extent the halved frame has to lose a level, or this \
         assertion is not looking at anything: {scaled:?}"
    );

    // And nothing else moved: an upscale is a pass added to the frame, not a
    // frame rebuilt around one. The pyramid is the one part that is a
    // function of the extent, so it is compared by the count above and
    // dropped from the list here.
    let without_hiz = |passes: &[String]| -> Vec<String> {
        passes
            .iter()
            .filter(|label| !label.starts_with("hiz-") && *label != "upscale")
            .cloned()
            .collect()
    };
    assert_eq!(
        without_hiz(&scaled),
        without_hiz(&full),
        "the scaled frame is the full-scale frame, one pass longer and one \
         pyramid shorter"
    );

    renderer.set_render_scale(1.0);
    let back = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert_eq!(
        back, full,
        "the knob goes back, which is what a settings slider does"
    );

    renderer.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A skinned-frame overlay receives the display and depth images at the
/// internal extent, before either resolve reconstructs the target.**
///
/// The callback's own pass attaches the display and depth it received. That
/// makes matching dimensions a graph invariant rather than a comparison of
/// numbers the callback could have been handed without ever using the
/// images; changing either id to a target-sized image makes compilation
/// refuse the mismatched attachments.
#[test]
fn an_overlay_uses_the_internal_display_and_depth_before_the_resolves() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    fixture.renderer.set_render_scale(0.5);
    fixture.renderer.set_effect_request(EffectRequest {
        antialiasing: Some(Antialiasing::Fxaa),
        ..EffectRequest::default()
    });
    fixture.begin(device);
    let internal_extent = fixture.renderer.internal_extent(TEST_EXTENT);

    let imported = swapchain_image_at(device, TEST_EXTENT);
    let mut pool = crate::TransientPool::new();
    {
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        let mut received = None;
        fixture.renderer.add_skinned_passes_with_overlay(
            &mut graph,
            &pool,
            target,
            TEST_EXTENT,
            &fixture.skinning,
            |graph, targets| {
                received = Some(targets);
                graph
                    .add_render_pass("overlay-probe")
                    .color(
                        targets.display,
                        LoadOp::Load,
                        StoreOp::Store,
                        crcbl_hal::ClearValue::default(),
                    )
                    .depth_read(targets.depth)
                    .execute(|_| {});
            },
        );
        let received = received.expect("the overlay callback runs while the frame is built");
        assert_eq!(
            received.internal_extent, internal_extent,
            "the overlay receives the extent its display and depth attachments have"
        );

        let compiled = graph.compile(&pool).expect("the shared attachments match");
        let labels: Vec<&str> = compiled.passes().iter().map(|pass| pass.label()).collect();
        let overlay = labels
            .iter()
            .position(|label| *label == "overlay-probe")
            .expect("the callback's pass is part of the frame");
        let fxaa = labels
            .iter()
            .position(|label| *label == "fxaa")
            .expect("the requested resolve is part of the frame");
        let upscale = labels
            .iter()
            .position(|label| *label == "upscale")
            .expect("the half-scale frame reconstructs its target");
        assert!(
            overlay < fxaa && overlay < upscale,
            "the overlay must write display before its resolve and upscale: {labels:?}"
        );
    }

    fixture.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}
