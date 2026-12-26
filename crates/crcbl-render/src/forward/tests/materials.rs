//! Material-mode pipelines, depth prepass, cutouts, double-sided, and wireframe.

use super::*;

/// **The depth-only passes run the depth-only entry point, and the colour
/// pass does not.**
///
/// The split-stream vertex layout (`docs/rendering.md`) splits the vertex pool
/// so a pass that wants a clip position and no more can fetch stream 0 alone,
/// and [`MeshModules::depth_pipeline`] naming `mesh.slang`'s `depthVertexMain`
/// is the whole of how that split is spent. **Nothing else in the tree sees
/// it.** `crcbl_shaders::mesh`'s
/// `the_depth_entry_point_fetches_the_position_stream_alone` reads the
/// compiled artifact and would pass with the entry point built and unused;
/// no golden moves, because the two stages compute the same clip position on
/// purpose; the render graph records a legal frame either way; and the
/// measured price says nothing — pointing this pipeline back at `vertexMain`
/// cost the depth prepass about a tenth more on lavapipe and nothing to
/// three figures on an RX 7900 XTX, measured 2026-08-31. So the wiring is
/// asserted here, against the reference backend, which records the entry
/// point a pipeline names precisely so this question has an answer.
///
/// **Both halves, so the check is shown to discriminate.** A lookup that
/// answered `depthVertexMain` for every pipeline would satisfy the first
/// assertion alone, and the colour pipeline is the one that must *not* have
/// moved. The labels are the descriptors' own and are what the two are told
/// apart by, so a renamed pipeline fails at the `expect` rather than
/// silently matching nothing.
#[test]
fn the_depth_pipeline_names_the_depth_only_vertex_stage_and_the_colour_one_does_not() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    // A masked row, so the build compiles the cutout shape the third
    // assertion reads — a scene that masks nothing gets none.
    let mut scene = scene::demo();
    scene.materials[DEMO_UNTINTED].flags = mesh::GpuMaterial::ALPHA_MODE_MASK;
    let renderer =
        ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, &scene).expect("built");
    // A mesh stage has no vertex entry point to name, and this whole rung is
    // about the raster arm — see [`MeshModules::depth_pipeline`]. The null
    // preset reports no `Features::MESH_SHADER`, so this is what it built;
    // asserted rather than assumed, because a preset that grew the feature
    // would leave every assertion below looking for pipelines that do not
    // exist.
    assert_ne!(
        renderer.geometry_path(),
        crcbl_hal::GeometryPath::MeshShader,
        "this device built a mesh-shader path, whose geometry stage names no vertex \
         entry point at all"
    );

    let pipelines = recorder.graphics_pipeline_vertex_entries();
    let entry_of = |label: &str| -> String {
        let found: Vec<&str> = pipelines
            .iter()
            .filter(|(name, _)| name.as_deref() == Some(label))
            .map(|(_, entry)| entry.as_str())
            .collect();
        assert_eq!(
            found.len(),
            1,
            "the renderer built {} pipeline(s) labelled `{label}`, out of {pipelines:?}",
            found.len()
        );
        found[0].to_owned()
    };

    assert_eq!(
        entry_of("shadow cascade"),
        "depthVertexMain",
        "the shadow atlas and the depth prepass share this pipeline, and it is the one \
         that reads the position stream alone"
    );
    assert_eq!(
        entry_of("forward mesh"),
        "vertexMain",
        "the colour pass needs every attribute the depth pass skips, so it is the entry \
         point that reads a whole vertex"
    );
    assert_eq!(
        entry_of("shadow cascade masked"),
        "vertexMain",
        "the cutout twin has to read a whole vertex: the UV it samples the mask from lives \
         in the attribute region `depthVertexMain` exists not to read"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A masked material moves that mesh's depth draws onto the cutout
/// pipeline, and moves nothing else.**
///
/// The mechanism is which pipeline handle the recorded stream binds and
/// which buckets' indirect calls follow each bind — the wireframe test's
/// observable, for the same reason: a field saying a mode was read would
/// prove the flag was read, not that the frame changed.
///
/// Four claims, and each rules out a different way of passing wrongly:
///
/// * a scene with nothing masked binds the vertex-only pipeline and
///   **never** the cutout one, which is the "an opaque frame costs what it
///   always did" claim at the level a null device can see it;
/// * a scene with one masked row binds **both** in the depth prepass and
///   both in the shadow atlas — a per-frame choice binds one or the other,
///   never the pair;
/// * the calls following each bind are exactly that mode's buckets, in
///   bucket order, read off the argument offsets the draws name. A split
///   that bound both pipelines and drew every bucket under each would
///   satisfy the claim above and double the frame's draws;
/// * and folding the two handles together — then collapsing the runs of
///   equal binds the fold creates — leaves the two frames' bind streams
///   **equal**, so the colour pass, the tile clears and the reflective
///   shadow map are all where they were. A change that had also moved the
///   colour pass would satisfy the first three and fail this.
///
/// The two scenes differ in one flags word and nothing else.
#[test]
fn a_masked_material_moves_its_own_meshs_depth_draws_onto_the_cutout_pipeline() {
    use crcbl_hal::null::Command;

    // The occlusion blur count is a process-global console variable and a
    // frame binds one pipeline per blur, so a concurrent test moving it
    // would put a bind in one of these frames and not the other — the
    // wireframe test's hazard exactly.
    let _blurs = ssao_blur_switch();

    let masked_scene = {
        let mut scene = crate::scene::demo();
        scene.materials[DEMO_UNTINTED].flags = crcbl_shaders::mesh::GpuMaterial::ALPHA_MODE_MASK;
        scene
    };

    /// What one scene's frame reveals: the bucket count and each bucket's
    /// mode, how often each depth pipeline was bound, the (pipeline, bucket)
    /// pairs the depth prepass and the shadow atlas recorded, and the whole
    /// bind stream with the two depth handles folded into one.
    struct Recorded {
        modes: Vec<u32>,
        cutouts: usize,
        plains: usize,
        prepass: Vec<(bool, u32)>,
        atlas: Vec<(bool, u32)>,
        folded: Vec<String>,
    }

    // One frame each, from two renderers rather than two frames from one:
    // a bucket table is fixed at build, and two builds keep the frames'
    // shadow-atlas state identical — both are a first frame.
    let bound = |scene: &crate::scene::SceneDesc<'_>| -> Recorded {
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let mut renderer =
            ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, scene)
                .expect("the null backend accepts the demo description");
        place_cube(&mut renderer, Mat4::IDENTITY);
        let imported = swapchain_image(device);
        let mut pool = crate::TransientPool::new();
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("alpha mask lap"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
        encoder.finish().expect("recording succeeded");
        let plain = renderer.shadow.shadow_pipeline.single;
        // `None` for the opaque scene, which builds no cutout shape at all
        // and so can bind none — the comparisons below read it as such.
        let cutout = renderer.depth_masked_pipeline.map(|masked| masked.single);
        assert_ne!(
            Some(plain),
            cutout,
            "the two depth pipelines have to be two objects, or nothing below discriminates"
        );
        // Which bucket a draw is, recovered from the argument offset it
        // names — the offsets are the renderer's own accessor, so a call
        // pointing at the wrong bucket has no entry here at all.
        let bucket_of = |args_offset: u64| -> u32 {
            (0..u32::try_from(renderer.bucket_constants.len()).expect("a few buckets"))
                .find(|bucket| renderer.primary.draws.args_offset(*bucket) == args_offset)
                .unwrap_or_else(|| {
                    panic!("a draw read its arguments at {args_offset}, which is no bucket's")
                })
        };
        // Per depth pass: the pipeline in force at each indirect call and
        // the bucket that call drew, in the order they were recorded.
        let pass_calls = |label: &str| -> Vec<(bool, u32)> {
            let mut current = None;
            let mut out = Vec::new();
            for command in commands_in_pass(&recorder, label) {
                match command {
                    Command::BindGraphicsPipeline(handle) => current = Some(handle),
                    Command::DrawIndexedIndirectCount(draw) => {
                        let handle = current.expect("a draw follows a pipeline bind");
                        assert!(
                            handle == plain || Some(handle) == cutout,
                            "a depth pass drew under a pipeline that is neither depth one"
                        );
                        out.push((Some(handle) == cutout, bucket_of(draw.args_offset)));
                    }
                    _ => {}
                }
            }
            out
        };
        let prepass = pass_calls("depth-prepass");
        let atlas = pass_calls("shadow");
        let binds: Vec<GraphicsPipelineHandle> = recorder
            .commands()
            .iter()
            .filter_map(|command| match command {
                Command::BindGraphicsPipeline(handle) => Some(*handle),
                _ => None,
            })
            .collect();
        let cutouts = binds
            .iter()
            .filter(|handle| Some(**handle) == cutout)
            .count();
        let plains = binds.iter().filter(|handle| **handle == plain).count();
        let labels = graphics_pipeline_labels(&recorder);
        let mut folded: Vec<String> = Vec::with_capacity(binds.len());
        for handle in binds {
            let handle = if Some(handle) == cutout {
                plain
            } else {
                handle
            };
            let handle = labels[handle.index() as usize].clone();
            // The fold turns the masked frame's `plain, cutout` pair into
            // `plain, plain`; collapsing a run of equal binds is what makes
            // the two streams comparable without hiding a bind of anything
            // else, since no pass in either frame binds two *different*
            // pipelines that the fold could bring together.
            if folded.last() != Some(&handle) {
                folded.push(handle);
            }
        }
        let modes = renderer.bucket_modes.clone();
        renderer.destroy(device);
        recorder.assert_valid();
        Recorded {
            modes,
            cutouts,
            plains,
            prepass,
            atlas,
            folded,
        }
    };

    let opaque = bound(&crate::scene::demo());
    let masked = bound(&masked_scene);

    assert_eq!(
        opaque.cutouts, 0,
        "a scene with nothing masked must never bind the cutout pipeline"
    );
    assert!(
        opaque.plains > 0,
        "a scene with nothing masked must bind the vertex-only pipeline, or the assertion \
         above is about a frame with no depth pass in it"
    );
    assert!(
        opaque.modes.iter().all(|mode| *mode == 0),
        "and every one of its buckets is opaque: {:?}",
        opaque.modes
    );
    assert_eq!(
        opaque.prepass.iter().filter(|(cutout, _)| *cutout).count(),
        0,
        "so no opaque draw is recorded under the cutout pipeline"
    );

    assert!(
        masked.cutouts > 0 && masked.plains > 0,
        "a masked scene must bind **both** depth pipelines — {} cutout and {} plain — or \
         the choice is still per frame",
        masked.cutouts,
        masked.plains
    );
    // What each depth pass should have recorded: every opaque bucket under
    // the plain pipeline in bucket order, then every masked one under the
    // cutout, which is the partition order `depth_partitions` lays down.
    let want: Vec<(bool, u32)> = [false, true]
        .into_iter()
        .flat_map(|cutout| {
            masked
                .modes
                .iter()
                .enumerate()
                .filter(move |(_, mode)| {
                    (**mode == crcbl_shaders::mesh::GpuMaterial::ALPHA_MODE_MASK) == cutout
                })
                .map(move |(bucket, _)| (cutout, u32::try_from(bucket).expect("a few buckets")))
        })
        .collect();
    assert!(
        want.iter().any(|(cutout, _)| *cutout) && want.iter().any(|(cutout, _)| !*cutout),
        "the masked demo has to hold buckets of both modes, or this compares one partition \
         against itself: {:?}",
        masked.modes
    );
    assert_eq!(
        masked.prepass, want,
        "the depth prepass must record each bucket once, under the pipeline its own mode \
         asked for"
    );
    // The atlas draws every bucket once per occupied view, and the
    // partition is **outside** the view loop — one pipeline bind covers
    // every view of that mode — so its stream is each partition's bucket
    // list repeated once per view.
    let views = masked.atlas.len() / want.len();
    assert!(
        views > 0 && masked.atlas.len() % want.len() == 0,
        "the shadow atlas recorded {} calls over {} buckets, which is not a whole number \
         of views",
        masked.atlas.len(),
        want.len()
    );
    let mut atlas_want: Vec<(bool, u32)> = Vec::with_capacity(masked.atlas.len());
    for cutout in [false, true] {
        let partition: Vec<(bool, u32)> = want
            .iter()
            .copied()
            .filter(|(mode, _)| *mode == cutout)
            .collect();
        for _ in 0..views {
            atlas_want.extend_from_slice(&partition);
        }
    }
    assert_eq!(
        masked.atlas, atlas_want,
        "and every shadow view draws both partitions, each under its own pipeline"
    );

    assert_eq!(
        masked.folded, opaque.folded,
        "the frame gained or lost a pipeline bind beyond the cutout twin beside a plain one"
    );
}

/// **A double-sided material moves every pass's draws for its own buckets
/// onto the `CullMode::None` twins, and moves nothing else.**
///
/// [`a_masked_material_moves_its_own_meshs_depth_draws_onto_the_cutout_pipeline`]'s
/// claim for glTF's other mode, and it is wider by construction: an alpha
/// mask is cut inside a fragment stage, so only the two depth-only passes
/// route around it, while a cull mode is a pipeline state and **every** pass
/// that draws the surface has to route around it — the colour pass, both
/// depth passes and the two reflective shadow maps.
///
/// So this walks the whole recorded stream rather than two named passes:
/// every render pass that recorded an indirect draw is read back as the
/// (side, bucket) pairs it recorded, and each of the four claims below is
/// about all of them at once.
///
/// * a scene with nothing double-sided binds **no** cull-none twin
///   anywhere, which is the "an all-single-sided frame costs what it always
///   did" claim at the level a null device can see it;
/// * a scene with one double-sided row binds a twin in every pass that
///   draws — a frame that had only routed the colour pass would satisfy
///   nothing below, and one that had only routed the depth passes would
///   draw a surface the prepass wrote no depth for;
/// * the calls following each bind are exactly that side's buckets, in
///   bucket order. A split that bound both pipelines and drew every bucket
///   under each would satisfy the claim above and double the frame's draws;
/// * and folding each twin onto the pipeline it is a twin of — then
///   collapsing the runs of equal binds the fold creates — leaves the two
///   frames' bind streams **equal**, so nothing else in the frame moved.
///
/// The two scenes differ in one flags word and nothing else.
///
/// [`a_masked_material_moves_its_own_meshs_depth_draws_onto_the_cutout_pipeline`]: fn@a_masked_material_moves_its_own_meshs_depth_draws_onto_the_cutout_pipeline
#[test]
fn a_double_sided_material_moves_every_passs_draws_onto_the_cull_none_twins() {
    use crcbl_hal::null::Command;

    // The occlusion blur count is a process-global console variable and a
    // frame binds one pipeline per blur — the masked test's hazard exactly.
    let _blurs = ssao_blur_switch();

    // **A scene whose probes ask to be updated**, because the reflective
    // shadow maps are recorded by a volume rather than by an effect bit —
    // and they are two of the five passes this claim is about. The demo's
    // empty grid records neither, which would leave the widest half of the
    // routing unchecked.
    let scene_with_probes = || {
        let mut scene = crate::scene::demo();
        scene.capacities.probes = 1;
        scene.probes = crate::scene::ProbeGrid {
            volume: crcbl_shaders::probe::ProbeVolume {
                origin: [0.0; 3],
                inv_spacing: [1.0; 3],
                counts: [1, 1, 1],
                levels: 1,
                steps: crcbl_shaders::probe::ProbeSteps::default(),
            },
            probes: vec![crcbl_shaders::probe::GpuProbe::ZERO],
            update: ProbeUpdate::EveryFrame,
        };
        scene
    };
    let single_scene = scene_with_probes();
    let double_scene = {
        let mut scene = scene_with_probes();
        scene.materials[DEMO_UNTINTED].flags = crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED;
        scene
    };

    /// What one scene's frame reveals: each bucket's mode, how often a
    /// cull-none twin was bound at all, every drawing pass's (side, bucket)
    /// pairs in record order, and the whole bind stream with each twin
    /// folded onto the pipeline it twins.
    struct Recorded {
        modes: Vec<u32>,
        twins_bound: usize,
        passes: Vec<(String, Vec<(bool, u32)>)>,
        folded: Vec<String>,
    }

    // One frame each, from two renderers rather than two frames from one, on
    // the masked test's terms: a bucket table is fixed at build, and two
    // builds keep both frames a first frame.
    let bound = |scene: &crate::scene::SceneDesc<'_>| -> Recorded {
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let mut renderer =
            ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, scene)
                .expect("the null backend accepts the demo description");
        assert!(
            !renderer.emit.is_mesh(),
            "this preset built a mesh-shader path, whose draws carry no argument offset to \
             recover a bucket from"
        );
        place_cube(&mut renderer, Mat4::IDENTITY);
        // **One shadowed spot**, so the punctual reflective shadow map has a
        // face to draw into: the pass is recorded on every frame but its
        // view loop is empty without one, and an empty loop records no draw
        // for the claim below to be about.
        renderer.set_lights(&[crate::Light::Spot(crate::SpotLight {
            position: Vec3::new(0.0, 2.0, 0.0),
            radius: 8.0,
            color: Vec3::splat(4.0),
            direction: Vec3::NEG_Y,
            inner_angle: 0.3,
            outer_angle: 0.6,
            fill: false,
        })]);
        let imported = swapchain_image(device);
        let mut pool = crate::TransientPool::new();
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("double sided lap"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
        encoder.finish().expect("recording succeeded");

        // Every twin and the pipeline it twins, so a bind can be reported as
        // a side and folded back. Asserted distinct, or nothing here
        // discriminates.
        // The scene masks nothing, so it built no cutout shape to twin.
        assert_eq!(renderer.depth_masked_pipeline, None);
        let sided: Vec<SidedPipelines> = [
            Some(renderer.mesh_pipeline),
            Some(renderer.shadow.shadow_pipeline),
            renderer.shadow.rsm_pipeline,
        ]
        .into_iter()
        .flatten()
        .collect();
        for pair in &sided {
            assert_ne!(
                Some(pair.single),
                pair.double,
                "a pipeline and its cull-none twin have to be two objects"
            );
        }
        let twin_of = |handle: GraphicsPipelineHandle| -> Option<GraphicsPipelineHandle> {
            sided
                .iter()
                .find(|pair| pair.double == Some(handle))
                .map(|pair| pair.single)
        };
        let bucket_of = |args_offset: u64| -> u32 {
            (0..u32::try_from(renderer.bucket_constants.len()).expect("a few buckets"))
                .find(|bucket| renderer.primary.draws.args_offset(*bucket) == args_offset)
                .unwrap_or_else(|| {
                    panic!("a draw read its arguments at {args_offset}, which is no bucket's")
                })
        };

        let mut passes: Vec<(String, Vec<(bool, u32)>)> = Vec::new();
        let labels = graphics_pipeline_labels(&recorder);
        let mut folded: Vec<String> = Vec::new();
        let mut twins_bound = 0usize;
        let mut current: Option<GraphicsPipelineHandle> = None;
        let mut label: Option<String> = None;
        let mut calls: Vec<(bool, u32)> = Vec::new();
        let commands = recorder.commands();
        for command in &commands {
            match command {
                Command::BeginRenderPass { label: name, .. } => {
                    label = name.clone();
                    calls = Vec::new();
                }
                Command::EndRenderPass => {
                    if !calls.is_empty() {
                        passes.push((
                            label.clone().expect("every pass here is labelled"),
                            std::mem::take(&mut calls),
                        ));
                    }
                }
                Command::BindGraphicsPipeline(handle) => {
                    current = Some(*handle);
                    if twin_of(*handle).is_some() {
                        twins_bound += 1;
                    }
                    // The fold turns a `single, double` pair into
                    // `single, single`; collapsing a run of equal binds is
                    // what makes the two streams comparable without hiding
                    // a bind of anything else.
                    let folded_handle = twin_of(*handle).unwrap_or(*handle);
                    let folded_label = &labels[folded_handle.index() as usize];
                    if folded.last() != Some(folded_label) {
                        folded.push(folded_label.clone());
                    }
                }
                Command::DrawIndexedIndirectCount(draw) => {
                    let handle = current.expect("a draw follows a pipeline bind");
                    calls.push((twin_of(handle).is_some(), bucket_of(draw.args_offset)));
                }
                Command::DrawIndexedIndirect(draw) => {
                    let handle = current.expect("a draw follows a pipeline bind");
                    calls.push((twin_of(handle).is_some(), bucket_of(draw.offset)));
                }
                _ => {}
            }
        }
        let modes = renderer.bucket_modes.clone();
        renderer.destroy(device);
        pool.destroy(device);
        device.destroy_image_view(imported.view);
        device.destroy_image(imported.image);
        recorder.assert_valid();
        Recorded {
            modes,
            twins_bound,
            passes,
            folded,
        }
    };

    let single = bound(&single_scene);
    let double = bound(&double_scene);

    assert_eq!(
        single.twins_bound, 0,
        "a scene with nothing double-sided must never bind a cull-none twin"
    );
    // Named rather than counted, because the claim is that **every** pass
    // that draws the surface routes: a frame that had quietly stopped
    // recording one of them would satisfy a count and leave that pass's
    // routing unchecked for ever.
    let drawing: Vec<&str> = single
        .passes
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    for pass in ["shadow", "depth-prepass", "forward", "rsm", "rsm-punctual"] {
        assert!(
            drawing.contains(&pass),
            "`{pass}` drew nothing in this frame, so its routing is unchecked: {drawing:?}"
        );
    }
    assert!(
        double.twins_bound > 0,
        "a double-sided scene must bind the cull-none twins"
    );
    assert_eq!(
        double
            .passes
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        single
            .passes
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        "the two frames must draw in the same passes, or they are not comparable"
    );

    // What each drawing pass should have recorded: every single-sided bucket
    // under the plain pipeline in bucket order, then every double-sided one
    // under the twin — the partition order `sided_partitions` lays down —
    // repeated once per view for a pass that draws several.
    let want: Vec<(bool, u32)> = [false, true]
        .into_iter()
        .flat_map(|twin| {
            double
                .modes
                .iter()
                .enumerate()
                .filter(move |(_, mode)| {
                    (**mode & crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED != 0) == twin
                })
                .map(move |(bucket, _)| (twin, u32::try_from(bucket).expect("a few buckets")))
        })
        .collect();
    assert!(
        want.iter().any(|(twin, _)| *twin) && want.iter().any(|(twin, _)| !*twin),
        "the double-sided demo has to hold buckets of both sides, or this compares one \
         partition against itself: {:?}",
        double.modes
    );
    for (name, calls) in &double.passes {
        let views = calls.len() / want.len();
        assert!(
            views > 0 && calls.len() % want.len() == 0,
            "`{name}` recorded {} call(s) over {} bucket(s), which is not a whole number of \
             views",
            calls.len(),
            want.len()
        );
        // The partition is **outside** any view loop — one pipeline bind
        // covers every view of that side — so the stream is each partition's
        // bucket list repeated once per view.
        let mut expected: Vec<(bool, u32)> = Vec::with_capacity(calls.len());
        for twin in [false, true] {
            let partition: Vec<(bool, u32)> = want
                .iter()
                .copied()
                .filter(|(side, _)| *side == twin)
                .collect();
            for _ in 0..views {
                expected.extend_from_slice(&partition);
            }
        }
        assert_eq!(
            *calls, expected,
            "`{name}` must record each bucket once per view, under the pipeline its own \
             side asked for"
        );
    }

    assert_eq!(
        double.folded, single.folded,
        "the frame gained or lost a pipeline bind beyond a cull-none twin beside the \
         pipeline it twins"
    );
}

/// **The wireframe view swaps the colour pass's pipeline and nothing else.**
///
/// The mechanism, at the level a null device can observe it: which pipeline
/// handle each pass of the recorded stream binds. A field on the renderer
/// would say only that a flag moved — this says the *frame* moved, and says
/// which part of it did.
///
/// Four claims, and each rules out a different way of passing wrongly:
///
/// * the filled pipeline is bound on a frame nobody asked, and the wireframe
///   one does not exist;
/// * switching on **removes** the filled pipeline from the stream — a second
///   pipeline that was built and never bound would still leave it there;
/// * every other pipeline the frame binds is unchanged, so the depth prepass
///   and the shadow cascades are still filling triangles;
/// * and switching off puts the stream back exactly, so the view is a toggle
///   rather than a one-way door.
#[test]
fn the_wireframe_view_swaps_the_colour_passs_pipeline_and_no_other() {
    use crcbl_hal::null::Command;

    // The pipelines a frame binds include one per occlusion blur, and the
    // blur count is a process-global console variable — so a concurrent
    // test holding `r_ssao_blur_passes` at two adds a bind to one of the
    // frames below and not to the others. It reddened this assertion on
    // 2026-08-31 under a workspace `cargo test`.
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open_with(Features::GPU_DRIVEN | Features::POLYGON_MODE_LINE);
    let device = device.as_ref();
    assert!(
        ForwardRenderer::supports_wireframe(device),
        "this test needs the line fill mode, and asked the device for it",
    );
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    place_demo(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, Mat4::IDENTITY);
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    // The pipelines one frame binds, in record order. Cumulative recorder,
    // so each call takes the tail its own frame added.
    let mut seen = 0usize;
    // A different sun each lap, so the shadow atlas is redrawn in every one
    // of them: the comparison below is "which pipelines did this frame
    // bind", and a lap that cached its atlas would bind the depth-only
    // pipeline one fewer time for a reason that has nothing to do with the
    // wireframe. See [`moving_sun`].
    let mut lap = 0u32;
    let mut pipelines_in_a_frame = |renderer: &mut ForwardRenderer, pool: &mut _| {
        lap += 1;
        renderer
            .begin_frame(device, &Camera::default(), &moving_sun(lap), (64, 48))
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, pool, target, (64, 48));
        let compiled = graph.compile(pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("wireframe lap"),
            queue,
        });
        compiled
            .execute(device, pool, encoder.as_mut(), None)
            .expect("the graph executed");
        encoder.finish().expect("recording succeeded");
        let commands = recorder.commands();
        let bound: Vec<GraphicsPipelineHandle> = commands[seen..]
            .iter()
            .filter_map(|command| match command {
                Command::BindGraphicsPipeline(handle) => Some(*handle),
                _ => None,
            })
            .collect();
        seen = commands.len();
        bound
    };

    let filled = renderer.mesh_pipeline.single;
    let off = pipelines_in_a_frame(&mut renderer, &mut pool);
    assert!(
        off.contains(&filled),
        "a frame nobody asked has to bind the filled pipeline: {off:?}",
    );
    assert!(!renderer.wireframe());
    assert!(
        renderer.wireframe_pipeline.is_none(),
        "the wireframe pipeline must not be built until it is asked for",
    );

    renderer
        .set_wireframe(device, true)
        .expect("a device with the line fill mode builds it");
    assert!(renderer.wireframe());
    let lines = renderer
        .wireframe_pipeline
        .expect("switching on is what builds it")
        .single;
    let on = pipelines_in_a_frame(&mut renderer, &mut pool);
    assert!(
        !on.contains(&filled),
        "the colour pass still bound the filled pipeline: {on:?}",
    );
    assert_eq!(
        on.iter().filter(|handle| **handle == lines).count(),
        1,
        "the wireframe pipeline has to be bound exactly once — by the colour pass: {on:?}",
    );
    let substituted: Vec<GraphicsPipelineHandle> = on
        .iter()
        .map(|handle| if *handle == lines { filled } else { *handle })
        .collect();
    assert_eq!(
        substituted, off,
        "the frame gained or lost a pipeline bind beyond the colour pass's: {on:?} against \
         {off:?}",
    );

    renderer
        .set_wireframe(device, false)
        .expect("switching off builds nothing");
    assert!(!renderer.wireframe());
    assert_eq!(
        pipelines_in_a_frame(&mut renderer, &mut pool),
        off,
        "switching the view off has to put the filled pipeline back, not just stop reporting \
         it",
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The colour pass tests against the prepass's depth instead of clearing
/// and rewriting it, so each pixel is shaded once** — and a wireframe frame
/// does the opposite, because lines do not reproduce a filled prepass.
///
/// Both halves have to hold together or the frame is wrong in one of two
/// ways, so both are asserted here. The attachment alone read-only while the
/// pipeline still wrote would be a pipeline writing to a read-only
/// attachment; the pipeline alone on `GreaterOrEqual` against an attachment
/// this pass had just *cleared* would reject every fragment and draw a black
/// frame. Neither shows up as an error — the first is a validation message
/// on one backend and undefined behaviour on the rest, the second is a
/// picture — which is why the observable is read off the compiled graph and
/// off the pipeline state rather than off a screenshot.
#[test]
fn the_colour_pass_shades_once_per_pixel_against_the_prepasss_depth() {
    let (recorder, device, queue) = open_with(Features::GPU_DRIVEN | Features::POLYGON_MODE_LINE);
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    place_demo(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, Mat4::IDENTITY);
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    // Each pass's depth attachment, off the graph's own dump: the label it
    // was declared under, and the `load`/`store`/`write` triple the backend
    // is handed. A pass with no depth attachment contributes nothing, which
    // is what makes the lookup below a search rather than an index.
    let depth_of = |renderer: &mut ForwardRenderer, pool: &mut _, label: &str| {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, pool, target, (64, 48));
        let dump = graph.compile(pool).expect("a legal frame").dump();
        let mut pass = String::new();
        let mut found = None;
        for line in dump.lines() {
            if let Some(rest) = line.split(" pass \"").nth(1) {
                pass = rest.trim_end_matches('"').to_string();
                if let Some((name, _)) = pass.split_once('"') {
                    pass = name.to_string();
                }
            }
            if pass == label
                && let Some(at) = line.find("depth load=")
            {
                // Without the slot note the dump appends: which physical
                // image the transient landed on is aliasing's business, not
                // this assertion's.
                let role = &line[at..];
                let role = role.split_once(" [").map_or(role, |(head, _)| head);
                found = Some(role.trim().to_string());
            }
        }
        found.unwrap_or_else(|| panic!("no depth attachment on `{label}`:\n{dump}"))
    };

    assert_eq!(
        depth_of(&mut renderer, &mut pool, "depth-prepass"),
        "depth load=Clear store=Store write=yes",
        "the prepass is what puts the depth there, so it clears, writes and keeps it",
    );
    assert_eq!(
        depth_of(&mut renderer, &mut pool, "forward"),
        "depth load=Load store=Store write=no",
        "and the colour pass reads it: a clear here would throw away the prepass and \
         pay for the overdraw again, and a write would be a second pass writing the \
         same values",
    );
    assert_eq!(
        MeshModules::color_depth_stencil(PolygonMode::Fill),
        Some(DepthStencilState {
            format: Format::D32Float,
            depth_write: false,
            depth_compare: CompareOp::GreaterOrEqual,
            stencil: None,
            bias: DepthBias::default(),
        }),
        "and the pipeline agrees with the attachment: equality against the prepass, \
         reachable only through the `OrEqual` under reversed-Z",
    );

    renderer
        .set_wireframe(device, true)
        .expect("this device was asked for the line fill mode");
    assert_eq!(
        depth_of(&mut renderer, &mut pool, "forward"),
        "depth load=Clear store=Store write=yes",
        "a wireframe frame keeps the old shape: `PolygonMode::Line` interpolates depth \
         along the edge rather than across the face, so testing it against a filled \
         prepass rejects most of the wireframe — and *loading* that depth under the \
         writing default's `Greater` would reject all of it",
    );
    assert_eq!(
        MeshModules::color_depth_stencil(PolygonMode::Line),
        MeshModules::depth_stencil(),
        "which is the writing default, the same state the depth-only twin uses",
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A device with no line fill mode is refused, not quietly filled.**
///
/// The failure this rules out is the silent one: a caller who binds a key to
/// this, presses it, and gets the solid frame back with nothing anywhere
/// saying why — which on a model whose silhouette hides its interior is
/// indistinguishable from a wireframe that worked. WebGPU is the real device
/// this happens on; `open`'s null device stands in for it, because
/// [`DeviceDesc::for_adapter`] asks for
/// [`Features::GPU_DRIVEN`] and nothing else.
#[test]
fn a_device_without_the_line_fill_mode_refuses_the_wireframe_rather_than_filling_it() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    assert!(
        !ForwardRenderer::supports_wireframe(device),
        "this device was not asked for the line fill mode, so it must not report it",
    );
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    let refused = renderer
        .set_wireframe(device, true)
        .expect_err("a device without the feature has to say so");
    assert!(
        matches!(
            refused,
            HalError::UnsupportedFeatures { missing } if missing == Features::POLYGON_MODE_LINE
        ),
        "the refusal has to name the feature to go and look up, and is {refused:?}",
    );
    assert!(
        !renderer.wireframe(),
        "a refused request must leave the view off rather than half on",
    );
    assert!(
        renderer.wireframe_pipeline.is_none(),
        "nothing may be left behind by a refusal",
    );
    // And switching *off* is still fine on such a device: it builds nothing.
    renderer
        .set_wireframe(device, false)
        .expect("switching off asks the device for nothing");

    renderer.destroy(device);
    recorder.assert_valid();
}
