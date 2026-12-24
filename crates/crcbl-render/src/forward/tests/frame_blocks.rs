//! Per-frame uniform rings, tonemap blocks, debug views, and target formats.

use super::*;

/// The whole renderer builds and tears down against a backend with no
/// driver, which is what makes it testable on every CI leg.
#[test]
fn the_forward_renderer_builds_and_leaks_nothing() {
    let (recorder, device, queue) = open();
    let before = recorder.total_live_objects();
    let renderer = ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb)
        .expect("the null backend accepts every descriptor");
    assert_eq!(renderer.target_format(), Format::Rgba8UnormSrgb);
    assert!(recorder.total_live_objects() > before);
    renderer.destroy(device.as_ref());
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "every object created must be destroyed"
    );
    recorder.assert_valid();
}

/// The uniform ring really rotates, or a spinning cube is a
/// read-after-write hazard across submissions.
#[test]
fn the_uniform_ring_rotates() {
    let (_, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();

    let mut seen = Vec::new();
    for _ in 0..FRAMES_IN_FLIGHT * 2 {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        seen.push(renderer.primary.uniforms[renderer.frame]);
    }
    assert_ne!(
        seen[0], seen[1],
        "consecutive frames must not share a buffer"
    );
    assert_eq!(seen[0], seen[FRAMES_IN_FLIGHT], "and the ring must wrap");
    renderer.destroy(device.as_ref());
}

/// **The tonemap's block is a ring too, and it carries the exposure the
/// caller set.**
///
/// The bytes are the observable rather than the field, because the field is
/// what a renderer that never wired the block up would also have: the claim
/// is that the number reaches the buffer `tonemap.slang` reads, and only the
/// null recorder's write log can say so.
///
/// The default is checked first — a renderer nobody has called
/// [`ForwardRenderer::set_exposure`] on writes the value the shader's
/// `EXPOSURE` constant held, under
/// [`ForwardRenderer::set_tonemap_curve`]'s own default.
#[test]
fn the_tonemap_block_holds_the_exposure_and_rotates_with_the_frame() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();

    renderer
        .begin_frame(device.as_ref(), &camera, &light, (64, 48))
        .expect("write");
    assert_eq!(
        recorder
            .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
            .expect("begin_frame wrote the block"),
        crcbl_shaders::tonemap::TonemapParams {
            exposure: crcbl_shaders::tonemap::DEFAULT_EXPOSURE,
            curve: crcbl_shaders::tonemap::TonemapCurve::Aces,
            auto_exposure: false,
            coverage_alpha: false,
        }
        .to_bytes(),
        "an untouched renderer must write the exposure the constant used to hold, \
         under the operator this renderer starts on",
    );

    // A value that is neither the default nor a bound, so a block left at
    // either would fail.
    renderer.set_exposure(3.5);
    let mut slots = Vec::new();
    for _ in 0..FRAMES_IN_FLIGHT * 2 {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        slots.push(renderer.primary.tonemap_uniforms[renderer.frame]);
        assert_eq!(
            recorder
                .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
                .expect("begin_frame wrote the block"),
            crcbl_shaders::tonemap::TonemapParams {
                exposure: 3.5,
                curve: crcbl_shaders::tonemap::TonemapCurve::Aces,
                auto_exposure: false,
                coverage_alpha: false,
            }
            .to_bytes(),
            "the frame's own block must carry the exposure in force",
        );
    }
    assert_ne!(
        slots[0], slots[1],
        "consecutive frames must not share a block"
    );
    assert_eq!(slots[0], slots[FRAMES_IN_FLIGHT], "and the ring must wrap");

    renderer.destroy(device.as_ref());
}

/// **The curve reaches the block, and a caller can move it off the
/// default.**
///
/// The selector is a lane of the same ring the exposure rides in, and a lane
/// nothing wrote would read as
/// [`TonemapCurve::Clamp`](crcbl_shaders::tonemap::TonemapCurve::Clamp)
/// whatever a caller asked for — a setter that compiles, a frame that looks
/// right, and a curve that never runs. Since the renderer now *starts* on
/// the fit, that failure would read as a working default, so the check runs
/// in both directions: the untouched block carries the fit, and asking for
/// the clamp changes the bytes on every frame of the ring.
#[test]
fn the_tonemap_block_carries_the_curve_a_caller_selected() {
    use crcbl_shaders::tonemap::TonemapCurve;

    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();

    assert_eq!(
        renderer.tonemap_curve(),
        TonemapCurve::Aces,
        "a renderer nobody configured must run the operator the goldens were blessed under",
    );
    renderer
        .begin_frame(device.as_ref(), &camera, &light, (64, 48))
        .expect("write");
    let by_default = recorder
        .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
        .expect("begin_frame wrote the block");

    renderer.set_tonemap_curve(TonemapCurve::Clamp);
    assert_eq!(renderer.tonemap_curve(), TonemapCurve::Clamp);
    for _ in 0..FRAMES_IN_FLIGHT * 2 {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        let written = recorder
            .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
            .expect("begin_frame wrote the block");
        assert_eq!(
            written,
            crcbl_shaders::tonemap::TonemapParams {
                exposure: crcbl_shaders::tonemap::DEFAULT_EXPOSURE,
                curve: TonemapCurve::Clamp,
                auto_exposure: false,
                coverage_alpha: false,
            }
            .to_bytes(),
            "every frame of the ring must carry the selected curve",
        );
        assert_ne!(
            written, by_default,
            "and it must differ from the block a default renderer writes",
        );
    }

    // **A readout runs the clamp whatever was selected**, and the selection
    // survives it: the caller's curve is still the caller's, the frame's is
    // the identity, and the shaded frame after gets the curve back. Asked of
    // the fit, which is the selection a readout has something to lose under.
    renderer.set_tonemap_curve(TonemapCurve::Aces);
    renderer.set_normals_view(true);
    assert_eq!(renderer.tonemap_curve(), TonemapCurve::Aces);
    assert_eq!(renderer.resolved_tonemap_curve(), TonemapCurve::Clamp);
    renderer
        .begin_frame(device.as_ref(), &camera, &light, (64, 48))
        .expect("write");
    assert_eq!(
        recorder
            .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
            .expect("begin_frame wrote the block"),
        crcbl_shaders::tonemap::TonemapParams {
            exposure: crcbl_shaders::tonemap::DEFAULT_EXPOSURE,
            curve: TonemapCurve::Clamp,
            auto_exposure: false,
            coverage_alpha: false,
        }
        .to_bytes(),
        "a debug view's block must carry the clamp, since its pixels are data",
    );
    renderer.set_normals_view(false);
    assert_eq!(renderer.resolved_tonemap_curve(), TonemapCurve::Aces);

    renderer.destroy(device.as_ref());
}

/// **The exposure is clamped where it is set**, so no caller can reach a
/// frame it cannot get back from.
///
/// Each case is a different way of leaving the range, and the NaN one is the
/// reason [`ForwardRenderer::set_exposure`] does not use `f32::clamp`: that
/// propagates a NaN into the block, which is a frame of NaN pixels with no
/// key to press to escape it.
#[test]
fn the_exposure_setter_clamps_to_a_range_a_caller_can_come_back_from() {
    let (_, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    assert!(
        (renderer.exposure() - crcbl_shaders::tonemap::DEFAULT_EXPOSURE).abs() < f32::EPSILON,
        "the default is {}",
        renderer.exposure(),
    );

    for (asked, expected) in [
        (2.0, 2.0),
        (EXPOSURE_MAX * 4.0, EXPOSURE_MAX),
        (f32::INFINITY, EXPOSURE_MAX),
        (EXPOSURE_MIN / 4.0, EXPOSURE_MIN),
        (0.0, EXPOSURE_MIN),
        (-8.0, EXPOSURE_MIN),
        (f32::NEG_INFINITY, EXPOSURE_MIN),
        (f32::NAN, EXPOSURE_MIN),
    ] {
        renderer.set_exposure(asked);
        assert!(
            (renderer.exposure() - expected).abs() < f32::EPSILON,
            "{asked} was clamped to {}, not {expected}",
            renderer.exposure(),
        );
    }

    renderer.destroy(device.as_ref());
}

/// **The debug views resolve in one order, however they are set.**
///
/// Every one of them rides in one float lane and the shaders test the
/// outermost threshold first, so a renderer with two switches on draws
/// exactly one picture — and which one has to be a rule rather than
/// whichever branch a caller's setter happened to run last. Every
/// combination of the switches is walked, because a precedence written as an
/// `if` chain is right for most of them by accident: a chain in the wrong
/// order agrees with this one on every combination where at most one switch
/// is set.
///
/// **The two innermost views are the exception the walk is worth most for.**
/// [`DebugView::Cascades`] keeps the shaded picture rather than replacing
/// it, so it resolves *last* and its sentinel runs the other way down the
/// lane; [`DebugView::ShadowAtlas`] resolves just above it and carries the
/// *off* sentinel, because it is a pass rather than a branch. Every
/// combination where either is set beside a replacing view is a combination
/// an order written any other way answers differently, and there is no
/// single-switch case that could tell them apart.
///
/// [`ForwardRenderer::debug_view`] is asserted beside the lane, so the value
/// a panel reads back and the value the shader branches on cannot drift —
/// they are the same function.
#[test]
fn the_debug_views_resolve_in_one_order_however_they_are_set() {
    // `w` of the second `float4` of the block — the lane
    // `the_normals_view_moves_the_ambients_last_lane_and_no_other_byte`
    // spells out, and for its reason.
    const AMBIENT_W: usize = 64 + 16 + 12;

    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();

    for bent in [false, true] {
        for motion in [false, true] {
            for occlusion in [false, true] {
                for heatmap in [false, true] {
                    for lod in [false, true] {
                        for normals in [false, true] {
                            for (atlas, cascades) in [false, true]
                                .into_iter()
                                .flat_map(|atlas| [false, true].map(|cascades| (atlas, cascades)))
                            {
                                renderer.set_bent_normal_view(bent);
                                renderer.set_motion_view(motion);
                                renderer.set_occlusion_view(occlusion);
                                renderer.set_heatmap(heatmap);
                                renderer.set_lod_view(lod);
                                renderer.set_normals_view(normals);
                                renderer.set_atlas_view(atlas);
                                renderer.set_cascade_view(cascades);
                                let set = format!(
                                    "bent={bent} motion={motion} occlusion={occlusion} \
                             heatmap={heatmap} lod={lod} normals={normals} \
                             atlas={atlas} cascades={cascades}"
                                );
                                // Each switch reads back what it was set to, whatever
                                // the others are: a caller's toggle is about the
                                // caller's setting, and only `debug_view` is about the
                                // picture.
                                assert_eq!(renderer.bent_normal_view(), bent);
                                assert_eq!(renderer.motion_view(), motion);
                                assert_eq!(renderer.occlusion_view(), occlusion);
                                assert_eq!(renderer.heatmap(), heatmap);
                                assert_eq!(renderer.lod_view(), lod);
                                assert_eq!(renderer.normals_view(), normals);
                                assert_eq!(renderer.atlas_view(), atlas);
                                assert_eq!(renderer.cascade_view(), cascades);

                                let expected = if bent {
                                    DebugView::BentNormal
                                } else if motion {
                                    DebugView::Motion
                                } else if occlusion {
                                    DebugView::AmbientOcclusion
                                } else if heatmap {
                                    DebugView::Heatmap
                                } else if lod {
                                    DebugView::LodTint
                                } else if normals {
                                    DebugView::Normals
                                } else if atlas {
                                    // **Below every replacing view above and
                                    // above the tint below**, which is the
                                    // half of this order no single-switch
                                    // case reaches: with a replacing view
                                    // also set the frame is that view's, and
                                    // with the tint also set the frame is the
                                    // atlas.
                                    DebugView::ShadowAtlas
                                } else if cascades {
                                    // **Last, which is the half of this order a
                                    // chain in any other arrangement would get
                                    // right by accident.** The cascade tint is a
                                    // multiply on the shaded picture, so every
                                    // combination that also names a replacing
                                    // view has to resolve to *that* view — and
                                    // those are exactly the combinations an
                                    // `if cascades` written one line higher
                                    // would answer differently.
                                    DebugView::Cascades
                                } else {
                                    DebugView::Shaded
                                };
                                assert_eq!(renderer.debug_view(), expected, "{set}");

                                renderer
                                    .begin_frame(device.as_ref(), &camera, &light, (64, 48))
                                    .expect("write");
                                let block = recorder
                                    .buffer_bytes(renderer.primary.uniforms[renderer.frame])
                                    .expect("begin_frame wrote the block");
                                let sentinel = match expected {
                                    DebugView::BentNormal => {
                                        mesh::FrameUniforms::BENT_NORMAL_VIEW_ON
                                    }
                                    DebugView::Motion => mesh::FrameUniforms::MOTION_VIEW_ON,
                                    DebugView::AmbientOcclusion => {
                                        mesh::FrameUniforms::OCCLUSION_VIEW_ON
                                    }
                                    DebugView::Heatmap => mesh::FrameUniforms::HEATMAP_VIEW_ON,
                                    DebugView::LodTint => mesh::FrameUniforms::LOD_VIEW_ON,
                                    DebugView::Normals => mesh::FrameUniforms::NORMALS_VIEW_ON,
                                    DebugView::Cascades => mesh::FrameUniforms::CASCADE_VIEW_ON,
                                    // **The atlas view carries the *off*
                                    // sentinel**, which is what makes this
                                    // assertion say something rather than
                                    // restate `debug_view_lane`: the colour
                                    // pass draws the shaded picture and
                                    // `crate::atlas_view`'s pass replaces
                                    // it, so a lane of its own here would be
                                    // a threshold no shader tests.
                                    DebugView::ShadowAtlas | DebugView::Shaded => {
                                        mesh::FrameUniforms::NORMALS_VIEW_OFF
                                    }
                                };
                                assert_eq!(
                                    &block[AMBIENT_W..AMBIENT_W + 4],
                                    &sentinel.to_le_bytes(),
                                    "{set} resolved to {expected:?}, and the lane says otherwise"
                                );
                                // And the resolve comes off for every one of them:
                                // these frames are read back as data, so their colours
                                // have to stay the ones the shader wrote — see
                                // `resolved_effects`. The whole slot rather than one
                                // tier of it, because which tier the default carries
                                // is not what this is about.
                                assert_eq!(
                                    renderer.effects().intersects(Antialiasing::SLOT),
                                    expected == DebugView::Shaded,
                                    "{set}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    renderer.destroy(device.as_ref());
}

/// **The atlas viewer records one pass, and only on the frame it is the view
/// showing.**
///
/// The mechanism no other check in this file can see. Every other debug view
/// is a lane of the frame block, so
/// [`the_debug_views_resolve_in_one_order_however_they_are_set`] observes it
/// by reading four bytes; this one is a *pass*, and "the pass was recorded"
/// is a claim about the command stream and about nothing else. A switch that
/// resolved correctly and recorded nothing would satisfy every other
/// assertion in this module and draw the frame unchanged.
///
/// Three arms, and the third is the one that makes the first two mean
/// something:
///
/// * off — no pass at all, which is what makes the off position
///   bit-identical for every golden in this workspace;
/// * on — the pass, with the full-screen triangle in it;
/// * on **beside a replacing view** — no pass, because
///   [`ForwardRenderer::debug_view`] resolved to that view and the atlas is
///   not what this frame draws. That is the half a `self.atlas_view` read at
///   the recording site would get wrong while passing both arms above.
///
/// [`the_debug_views_resolve_in_one_order_however_they_are_set`]: fn@the_debug_views_resolve_in_one_order_however_they_are_set
/// **The shadow atlas viewer replaces the tonemap and the ground grid, and
/// the draw count follows.**
///
/// The viewer fills every display pixel with a `DontCare` load, so a
/// tonemapped frame or a grid recorded under it is stored and discarded.
/// The pass counts go red if either comes back; the counter goes red if
/// `counters` still charges the frame for the triangles it no longer
/// records.
#[test]
fn the_atlas_viewer_replaces_the_display_passes_and_the_count_follows() {
    let _seam = ssao_split_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    renderer
        .set_ground_grid(device.as_ref(), Some(GridStyle::default()))
        .expect("the null backend builds every pipeline");
    renderer.set_atlas_view(true);
    assert_eq!(renderer.debug_view(), DebugView::ShadowAtlas);

    let viewing = frame(device.as_ref(), &mut renderer, queue);
    let opened = |label: &str| {
        recorder
            .commands()
            .iter()
            .filter(|command| {
                matches!(command.opens_pass(), Some((_, Some(recorded))) if recorded == label)
            })
            .count()
    };
    assert_eq!(opened(crate::atlas_view::LABEL), 1);
    assert_eq!(opened("tonemap"), 0, "the viewer discards the tonemap");
    assert_eq!(opened("grid"), 0, "and the grid drawn over it");
    assert_eq!(
        renderer.counters().draws,
        recorded_draws(&recorder) as u64,
        "the counter charges the frame for exactly the draws it recorded"
    );
    viewing.finish(device.as_ref(), renderer);
}

#[test]
fn the_atlas_viewer_records_its_pass_only_when_it_is_the_view_showing() {
    use crcbl_hal::null::Command;

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let (camera, sun) = (Camera::default(), DirectionalLight::default());

    // How many times the viewer's pass was opened since `from`, which is
    // where the previous arm's commands ended.
    let opened = |from: usize| {
        recorder.commands()[from..]
            .iter()
            .filter(|command| {
                matches!(
                    command.opens_pass(),
                    Some((_, Some(recorded))) if recorded == crate::atlas_view::LABEL
                )
            })
            .count()
    };

    let shaded = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    assert_eq!(
        opened(0),
        0,
        "a frame drawing the shaded picture recorded the atlas viewer's pass"
    );
    let after_shaded = recorder.commands().len();
    shaded.release(device);

    renderer.set_atlas_view(true);
    assert_eq!(renderer.debug_view(), DebugView::ShadowAtlas);
    let viewing = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    assert_eq!(
        opened(after_shaded),
        1,
        "the atlas viewer is on and its pass was not recorded exactly once"
    );
    // And what it recorded is the over-sized triangle and nothing else: a
    // pass that bound a pipeline and drew no vertices would open above and
    // leave the frame the tonemap wrote.
    let drawn: Vec<(u32, u32)> = commands_in_pass(&recorder, crate::atlas_view::LABEL)
        .into_iter()
        .filter_map(|command| match command {
            Command::Draw {
                vertices,
                instances,
            } => Some((
                vertices.end - vertices.start,
                instances.end - instances.start,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(drawn, vec![(crate::atlas_view::FULLSCREEN_VERTICES, 1)]);
    let after_viewing = recorder.commands().len();
    viewing.release(device);

    // The switch left on, and a replacing view asked for over the top of it.
    renderer.set_normals_view(true);
    assert_eq!(
        renderer.debug_view(),
        DebugView::Normals,
        "the atlas view does not lose to a replacing view, so the arm below asks nothing"
    );
    let normals = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    assert_eq!(
        opened(after_viewing),
        0,
        "the frame resolved to the normals view and still recorded the atlas viewer's \
         pass over the top of it"
    );
    normals.release(device);

    renderer.destroy(device);
}

/// **The heatmap moves the ambient's last lane and no other byte**, and
/// switching it off puts the block back.
///
/// The normals view's assertion below, for the outermost of the three: the
/// overlay costs one lane, so every golden image ever blessed is untouched
/// by the feature existing. The `lod_params` row the heatmap reads is
/// written every frame whether it is on or not — it is the numbers the
/// selection used — so this compares two frames of the *same* camera and
/// budget, where that row is equal on both sides and any byte outside the
/// lane is a real difference.
#[test]
fn the_heatmap_moves_the_ambients_last_lane_and_no_other_byte() {
    const AMBIENT_W: usize = 64 + 16 + 12;

    // Held for the whole comparison, and it is not this check's own knob:
    // `r_shadow_filter` and `r_shadow_split` land in the block's
    // `shadow_filter` row on every `begin_frame`, and the filter checks in
    // this module move them under this lock while `cargo test` runs the
    // module's checks as threads of one process. Two frames read either side
    // of such a move differ at that row, which is outside every lane below —
    // one run in twelve, measured 2026-09-04.
    let _filter = shadow_filter_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();
    let block = |renderer: &mut ForwardRenderer| -> Vec<u8> {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        recorder
            .buffer_bytes(renderer.primary.uniforms[renderer.frame])
            .expect("begin_frame wrote the block")
    };

    assert!(
        !renderer.heatmap(),
        "the heatmap has to be off in a renderer nobody has asked",
    );
    let shaded = block(&mut renderer);
    assert_eq!(
        &shaded[AMBIENT_W..AMBIENT_W + 4],
        &mesh::FrameUniforms::NORMALS_VIEW_OFF.to_le_bytes(),
        "an untouched renderer must write the value every golden image was blessed with",
    );

    renderer.set_heatmap(true);
    let heatmap = block(&mut renderer);
    assert_eq!(
        &heatmap[AMBIENT_W..AMBIENT_W + 4],
        &mesh::FrameUniforms::HEATMAP_VIEW_ON.to_le_bytes(),
        "the switch has to reach the lane the mesh stage branches on",
    );
    let outside: Vec<usize> = shaded
        .iter()
        .zip(heatmap.iter())
        .enumerate()
        .filter(|(at, (was, now))| was != now && !(AMBIENT_W..AMBIENT_W + 4).contains(at))
        .map(|(at, _)| at)
        .collect();
    assert!(
        outside.is_empty(),
        "the frame block changed at {outside:?}, which is outside the heatmap's own lane",
    );

    renderer.set_heatmap(false);
    assert_eq!(
        block(&mut renderer),
        shaded,
        "switching the view off has to put the block back, not just stop reporting it",
    );

    renderer.destroy(device.as_ref());
}

/// **The normals view moves one lane of the frame block and nothing else.**
///
/// The mechanism, at the level a null device can observe it: which bytes of
/// the buffer `mesh.slang` reads changed. A field on the renderer would say
/// only that a flag moved; the block is what the shader actually branches on.
///
/// Four claims, and each rules out a different way of passing wrongly:
///
/// * an untouched renderer writes [`FrameUniforms::NORMALS_VIEW_OFF`] — which
///   is what makes every golden image untouched by this feature;
/// * switching on writes [`FrameUniforms::NORMALS_VIEW_ON`] into the lane the
///   shader reads, at the offset `std140` puts it at rather than at one this
///   test picked;
/// * **those four bytes are the only ones that moved**, so the switch did not
///   come at the cost of the ambient colour beside it or of any matrix;
/// * and switching off puts the block back exactly, so the view is a toggle
///   rather than a one-way door.
///
/// [`FrameUniforms::NORMALS_VIEW_OFF`]: crcbl_shaders::mesh::FrameUniforms::NORMALS_VIEW_OFF
/// [`FrameUniforms::NORMALS_VIEW_ON`]: crcbl_shaders::mesh::FrameUniforms::NORMALS_VIEW_ON
#[test]
fn the_normals_view_moves_the_ambients_last_lane_and_no_other_byte() {
    // `w` of the second `float4` of the block: one `float4x4`, one `float4`,
    // then three floats of ambient colour. Spelled as the sum rather than as
    // `92` so that a member arriving before it is a compile-time question
    // about `FrameUniforms`' own layout and not a silent read of a matrix.
    const AMBIENT_W: usize = 64 + 16 + 12;

    // Held for the whole comparison, and it is not this check's own knob:
    // `r_shadow_filter` and `r_shadow_split` land in the block's
    // `shadow_filter` row on every `begin_frame`, and the filter checks in
    // this module move them under this lock while `cargo test` runs the
    // module's checks as threads of one process. Two frames read either side
    // of such a move differ at that row, which is outside every lane below —
    // one run in twelve, measured 2026-09-04.
    let _filter = shadow_filter_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();
    let block = |renderer: &mut ForwardRenderer| -> Vec<u8> {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        recorder
            .buffer_bytes(renderer.primary.uniforms[renderer.frame])
            .expect("begin_frame wrote the block")
    };

    assert!(
        !renderer.normals_view(),
        "the normals view has to be off in a renderer nobody has asked",
    );
    let shaded = block(&mut renderer);
    assert_eq!(
        &shaded[AMBIENT_W..AMBIENT_W + 4],
        &mesh::FrameUniforms::NORMALS_VIEW_OFF.to_le_bytes(),
        "an untouched renderer must write the value every golden image was blessed with",
    );

    renderer.set_normals_view(true);
    assert!(renderer.normals_view());
    let normals = block(&mut renderer);
    assert_eq!(
        &normals[AMBIENT_W..AMBIENT_W + 4],
        &mesh::FrameUniforms::NORMALS_VIEW_ON.to_le_bytes(),
        "the switch has to reach the lane the fragment stage branches on",
    );
    // The bytes that moved, and they all have to be inside the lane — not
    // *all* of the lane, because `0.0f` and `1.0f` share their two low bytes
    // and an equality against the whole range would be a test about IEEE 754
    // rather than about the block.
    let outside: Vec<usize> = shaded
        .iter()
        .zip(normals.iter())
        .enumerate()
        .filter(|(at, (was, now))| was != now && !(AMBIENT_W..AMBIENT_W + 4).contains(at))
        .map(|(at, _)| at)
        .collect();
    assert!(
        outside.is_empty(),
        "the frame block changed at {outside:?}, which is outside the normals view's own lane",
    );

    renderer.set_normals_view(false);
    assert!(!renderer.normals_view());
    assert_eq!(
        block(&mut renderer),
        shaded,
        "switching the view off has to put the block back, not just stop reporting it",
    );

    renderer.destroy(device.as_ref());
}

/// The spin is a rotation: no scale, no shear, so the cube neither grows
/// nor mirrors as it turns, and every mesh golden blessed at a `spin` is a
/// picture of one cube.
///
/// That is also what keeps those goldens insensitive to `mesh.slang`'s
/// `normal_basis`. A matrix with orthonormal rows and a positive
/// determinant is its own cofactor matrix, to within a rounding step, so
/// the vertex stage writes the normals it wrote when it multiplied by the
/// bare 3×3 — see [`crcbl_shaders::mesh::GpuInstance::transform`], which no
/// longer requires a caller to be rigid at all.
#[test]
fn the_spin_matrix_stays_rigid() {
    for seconds in [0.0f32, 0.5, 3.25, 100.0] {
        let model = ForwardRenderer::spin(seconds);
        let basis = glam::Mat3::from_mat4(model);
        let product = basis * basis.transpose();
        for (row, expected) in [
            (product.x_axis, Vec3::X),
            (product.y_axis, Vec3::Y),
            (product.z_axis, Vec3::Z),
        ] {
            assert!(
                (row - expected).length() < 1e-5,
                "the spin at {seconds}s is not orthonormal: {product:?}"
            );
        }
        assert!((model.determinant() - 1.0).abs() < 1e-5, "at {seconds}s");
    }
    // And it actually moves.
    assert_ne!(ForwardRenderer::spin(0.0), ForwardRenderer::spin(1.0));
}

/// The swapchain import says what a swapchain image actually needs, which is
/// the knowledge the hand-written barriers used to carry.
#[test]
fn the_present_target_starts_undefined_and_ends_presentable() {
    let mut pool: crcbl_core::Pool<u8> = crcbl_core::Pool::new();
    let image = pool.insert(0).cast();
    let view = pool.insert(0).cast();
    let imported =
        ForwardRenderer::present_target(image, view, Format::Bgra8UnormSrgb, (1280, 720));
    assert_eq!(imported.initial, ResourceState::Undefined);
    assert_eq!(imported.final_state, ResourceState::Present);
    assert_eq!(imported.extent, (1280, 720));
}

/// The scene target is `Rgba16Float`, and the depth target is the
/// reversed-Z format. Both are locked decisions and both are cheap to pin.
#[test]
fn the_scene_targets_are_hdr_and_reversed_z() {
    let color = crate::targets::scene_color((64, 48));
    assert_eq!(color.format, Format::Rgba16Float);
    assert!(color.format.is_hdr_capable());
    assert!(color.usage.contains(crcbl_hal::ImageUsage::SAMPLED));

    let depth = crate::targets::scene_depth((64, 48));
    assert_eq!(depth.format, Format::D32Float);
    assert_eq!(
        DepthStencilState::default().depth_compare,
        crcbl_hal::CompareOp::Greater
    );
}
