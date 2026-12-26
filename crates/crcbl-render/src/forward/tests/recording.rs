//! Frame draw recording, counters, culling passes, barriers, and pass bounds.

use super::*;

/// **The frame records two compute dispatches and exactly one indirect draw
/// per bucket — whatever is in the scene.**
///
/// The property the GPU-driven rendering plan (`docs/rendering.md`) opens with,
/// checked on the recorded command stream: adding the pyramid adds an instance
/// and changes no command. A pass that had kept a draw per object would record
/// one command here and two there, which is what this used to assert and what
/// the indirect path replaced.
///
/// It also pins the arguments each call names: bucket `n` reads the `n`-th
/// argument structure and the `n`-th count, at the stride every API fixed.
/// Two calls pointing at one structure is a frame that draws one object
/// twice.
#[test]
fn the_frame_records_one_indirect_call_per_bucket_whatever_the_scene_holds() {
    use crcbl_hal::null::Command;

    for pyramid in [None, Some(Mat4::from_translation(Vec3::X))] {
        let (recorder, device, queue) = open();
        let mut renderer =
            ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
        // The cube in both scenes, so the difference between them is the
        // pyramid alone. It also keeps both frames non-empty, and an empty
        // one would be a weaker comparison than this claims: `cull`'s
        // dispatch covers no workgroups when the pool is empty, and the pass
        // records nothing rather than a dispatch of zero — see
        // [`DrawGen::add_passes`].
        place_cube(&mut renderer, Mat4::IDENTITY);
        if let Some(at) = pyramid {
            place_demo(&mut renderer, DEMO_PYRAMID, DEMO_UNTINTED, at);
        }
        let frame = frame(device.as_ref(), &mut renderer, queue);

        let stride = crcbl_shaders::draw_gen::DRAW_INDEXED_ARGS_BYTES as u32;
        let expected: Vec<(u32, u64, u64)> = (0..renderer.bucket_constants.len())
            .map(|bucket| {
                (
                    renderer.bucket_constants[bucket],
                    bucket as u64 * u64::from(stride),
                    bucket as u64 * 4,
                )
            })
            .collect();

        // The dynamic offset last bound before each draw, paired with the
        // offsets that draw read its arguments and its count from.
        let mut offset = None;
        let mut seen: Vec<(u32, u64, u64)> = Vec::new();
        let mut dispatches = 0;
        for command in recorder.commands() {
            if matches!(command, Command::Dispatch { .. }) {
                dispatches += 1;
            }
        }
        for command in commands_in_pass(&recorder, "forward") {
            match command {
                Command::BindGroup {
                    slot: 0,
                    dynamic_offsets,
                    ..
                } => offset = dynamic_offsets.first().copied(),
                Command::DrawIndexedIndirectCount(draw) => {
                    assert_eq!(draw.stride, stride, "sizeof(VkDrawIndexedIndirectCommand)");
                    assert_eq!(
                        draw.max_draw_count, 1,
                        "one argument structure per bucket, so one is the ceiling"
                    );
                    seen.push((
                        offset.expect("a draw is preceded by its constant block"),
                        draw.args_offset,
                        draw.count_offset,
                    ));
                }
                Command::DrawIndexed { .. } => {
                    panic!("the forward pass must not record a CPU-counted draw any more")
                }
                _ => {}
            }
        }
        assert_eq!(
            dispatches,
            DrawGen::DISPATCHES as usize * (1 + shadow::CASCADES) + 1 + RESOLVE_DISPATCHES,
            "the clearing pass, the cull pass and the draw-argument pass's three, in \
             front of the draws — once for the camera and once per shadow cascade — plus \
             the one light clustering dispatch, which is the camera's alone \
             because a cascade shades nothing, plus the resolve's own"
        );
        assert_eq!(
            seen, expected,
            "with pyramid = {pyramid:?}, the pass must record one indirect call per \
             bucket, each pointing at its own arguments, its own count and its own \
             block"
        );

        frame.finish(device.as_ref(), renderer);
    }
}

/// **The draw count is what the frame recorded, and the two GPU-side
/// counters are `None` rather than a guess.**
///
/// Both halves matter and both are checked here against something that
/// moves. The draws are compared with the recorded stream, so a count that
/// forgot the shadow pass's share or the tonemap's triangle fails. The
/// instances are read before and after a pyramid is put in the pool, so a
/// counter wired to a constant — or to the pool's *capacity*, which does not
/// move — fails too.
///
/// `drawn` and `triangles` are asserted [`None`] **on the frames this test
/// runs**, which are inside [`CULL_STATS_FLOOR`]: nothing has come
/// back off the GPU yet, and a `drawn` that was `Some` here would be a
/// number invented before any readback landed. That is the assertion that
/// catches the tempting version of this method: an instance count taken from
/// the pool and reported as "drawn" would read as a culling win of exactly
/// zero on every frame, which is the number the whole cull exists to change.
/// What happens once the ring *has* come round is the test below.
#[test]
fn the_forward_counters_are_the_recorded_draws_and_admit_what_they_cannot_know() {
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");

    // Before any frame: nothing recorded, and said as a known zero.
    assert_eq!(renderer.counters(), FrameCounters::default());

    let first = frame(device.as_ref(), &mut renderer, queue);
    let counters = renderer.counters();
    assert_eq!(
        counters.draws,
        recorded_draws(&recorder) as u64,
        "the counter and the frame's recorded draws disagree",
    );
    // Derived from what the frame resolved rather than from a constant, so
    // this is still the every-effect frame's count and would follow a frame
    // that switched one off.
    let fullscreen = fullscreen_passes(
        renderer.effects(),
        TEST_EXTENT,
        false,
        renderer.frame_ssao_blurs,
    ) * FULLSCREEN_DRAWS;
    assert!(
        counters.draws > fullscreen,
        "a frame that recorded only its full-screen passes drew no scene",
    );
    assert_eq!(
        counters.instances,
        renderer.instances.len() as u64 + fullscreen,
    );
    assert_eq!(
        counters.drawn, None,
        "the ring has not come round, so there is no survivor count yet",
    );
    assert_eq!(counters.cull_frame, None, "and no frame to stamp it with");
    assert_eq!(counters.triangles, None);
    first.release(device.as_ref());

    // A second scene: one more instance in the pool, and the counter moves
    // with it. The draws do not — one call per bucket whatever the scene
    // holds is what GPU draw generation is about, and this is where that shows.
    place_demo(&mut renderer, DEMO_PYRAMID, DEMO_UNTINTED, Mat4::IDENTITY);
    recorder.clear();
    let second = frame(device.as_ref(), &mut renderer, queue);
    let richer = renderer.counters();
    assert_eq!(
        richer.instances,
        counters.instances + 1,
        "an instance added to the pool must move the counter",
    );
    assert_eq!(
        richer.draws, counters.draws,
        "the recorded call count is independent of what the scene holds",
    );
    assert_eq!(richer.draws, recorded_draws(&recorder) as u64);

    second.finish(device.as_ref(), renderer);
}

/// **Once the ring has come round, `drawn` is a number and it says which
/// frame it is from.**
///
/// The other half of the test above: `indirect` while the readback is in
/// flight, a count afterwards, and a `cull_frame` naming a frame several
/// behind the one just recorded. The null backend executes no copy, so the
/// *value* here is the full-screen passes' own draws and nothing else — what the cull
/// really kept is asserted against a real GPU, in the umbrella crate's
/// `tests/draw_gen_e2e/`, where a scene is culled on purpose.
///
/// The frame number is the assertion with teeth here: a ring that read the
/// slot it had just written would report the frame it is on, and a
/// `cull_frame` left at `None` would put a latent number on the panel with
/// nothing to say how old it is.
#[test]
fn the_culling_counters_arrive_a_few_frames_late_and_say_which_frame() {
    let (_recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");

    let mut frames = Vec::new();
    for _ in 0..CULL_STATS_FLOOR {
        frames.push(frame(device.as_ref(), &mut renderer, queue));
        assert_eq!(
            renderer.counters().drawn,
            None,
            "no readback has even been polled yet, so there is nothing back",
        );
    }

    frames.push(frame(device.as_ref(), &mut renderer, queue));
    let counters = renderer.counters();
    assert_eq!(
        counters.drawn,
        Some(
            fullscreen_passes(
                renderer.effects(),
                TEST_EXTENT,
                false,
                renderer.frame_ssao_blurs,
            ) * FULLSCREEN_DRAWS,
        ),
        "the survivor count the null backend produced is zero, plus one instance per \
         full-screen pass — which is on both sides of the row",
    );
    assert_eq!(
        counters.cull_frame,
        Some(1),
        "the report is the frame whose copy answered, not the frame just recorded",
    );
    assert_eq!(renderer.cull_stats().expect("a readback answered").frame, 1,);

    for frame in frames {
        frame.release(device.as_ref());
    }
    renderer.destroy(device.as_ref());
}

/// The frames a culling counter cannot possibly have arrived in.
///
/// Two: the copy is recorded on one frame and the readback for it requested
/// on the next, so the earliest frame that can poll anything is the third.
/// A device that answers its first poll — the null backend, and every native
/// one — reports there; a browser answers later, which is why this is a
/// floor rather than a latency. See [`crate::cull_stats`].
const CULL_STATS_FLOOR: usize = 2;

/// **A light that takes a shadow tile moves the draw count**, because the
/// shadow pass records one call per bucket per occupied view.
///
/// The observable a `recorded_draws` comparison alone would miss: a
/// `counters` that counted only the colour pass and the tonemap agrees with
/// nothing here, and one that hard-coded the cascades agrees with the first
/// frame and not the second.
#[test]
fn a_light_that_takes_a_shadow_tile_moves_the_draw_count() {
    let _seam = ssao_split_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");

    let dark = frame(device.as_ref(), &mut renderer, queue);
    let without = renderer.counters().draws;
    assert_eq!(without, recorded_draws(&recorder) as u64);
    dark.release(device.as_ref());

    renderer.set_lights(&[shadowable_spot(0.0)]);
    recorder.clear();
    let lit = frame(device.as_ref(), &mut renderer, queue);
    let with = renderer.counters().draws;
    assert!(
        with > without,
        "a shadow-casting light adds a view and therefore draws: {with} against {without}",
    );
    assert_eq!(
        with,
        recorded_draws(&recorder) as u64,
        "and the counter still matches the stream",
    );
    lit.finish(device.as_ref(), renderer);
}

/// **The cull pass is told the camera the frame is drawn with**, and how
/// many array elements to walk.
///
/// Both halves fail silently: a frustum from a different aspect ratio culls
/// geometry that is on screen, and an instance count short of the pool's
/// high-water mark stops testing the instances above a freed slot. Neither
/// is visible in a picture until something disappears from an edge.
#[test]
fn the_cull_pass_gets_this_frame_s_camera_and_every_occupied_slot() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    // The cube first and the pyramid above it, because the second half of
    // this test frees the lower slot and asks what the walk still covers.
    let cube = place_cube(&mut renderer, Mat4::IDENTITY);
    place_demo(
        &mut renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        Mat4::from_translation(Vec3::X),
    );

    let camera = Camera {
        eye: Vec3::new(1.6, 1.2, 2.2),
        ..Camera::default()
    };
    let extent = (256u32, 192u32);
    renderer
        .begin_frame(
            device.as_ref(),
            &camera,
            &DirectionalLight::default(),
            extent,
        )
        .expect("write");

    let aspect = extent.0 as f32 / extent.1 as f32;
    let expected = crate::cull::Frustum::from_view_projection(camera.view_projection(aspect));
    let written = recorder
        .buffer_bytes(renderer.primary.draws.cull_params(renderer.frame))
        .expect("this frame's cull parameters are live");
    assert_eq!(
        &written[..crcbl_shaders::cull::PARAMS_BYTES],
        &crcbl_shaders::cull::Params {
            planes: expected.planes.map(|plane| plane.to_array()),
            instance_count: 2,
            capacity: scene::Capacities::default().instances,
            hidden_view: ViewId::PRIMARY.hidden_bit(),
            ..crcbl_shaders::cull::Params::default()
        }
        .to_bytes()[..],
        "the cull block must carry this frame's own frustum, the pool's whole \
         occupied range, and the visible list's capacity"
    );

    // And the high-water mark is what is written, not the live count: remove
    // the cube and the pyramid above it still has to be tested.
    renderer.remove_instance(cube);
    renderer
        .begin_frame(
            device.as_ref(),
            &camera,
            &DirectionalLight::default(),
            extent,
        )
        .expect("write");
    let written = recorder
        .buffer_bytes(renderer.primary.draws.cull_params(renderer.frame))
        .expect("live");
    assert_eq!(
        u32::from_le_bytes(written[96..100].try_into().expect("four bytes")),
        2,
        "one live instance, two occupied slots — a walk of one would never \
         reach the pyramid"
    );

    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **Every counter both compute passes add to is zeroed by a pass of its
/// own, before either of them runs.**
///
/// The two shaders only ever increment, so a counter carrying the previous
/// frame's total makes a bucket's argument structure claim more instances
/// than its run holds — which draws whatever the run's stale tail happens to
/// name.
///
/// # This once read the bytes back, and no longer can
///
/// It used to poison every counter with `0xAB` and assert `begin_frame`
/// had written zeroes over them — the poison being the whole test, because
/// the null backend runs no shader and a counter nothing wrote reads as the
/// zero it was created with. The counters are device-local now, so nothing
/// on the host writes them and [`Recorder::buffer_bytes`] holds nothing for
/// them: the zero is a dispatch inside the frame, and a backend that runs no
/// shader cannot observe it at all.
///
/// So the poison moved to where a shader actually runs — `crcbl-vk`'s
/// `draw_gen` end-to-end fills them with a sentinel and reads back the
/// generated arguments — and what is checkable *here* is the schedule: that
/// the frame contains the clearing pass, that it writes exactly those
/// buffers, and that the graph orders the two accumulating passes after it.
/// Each of the counts below goes red if a buffer is dropped from the
/// clearing pass, and the pass list goes red if the pass leaves the frame.
#[test]
fn every_frame_starts_from_zeroed_counters() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    place_cube(&mut renderer, Mat4::IDENTITY);
    let imported = swapchain_image(device.as_ref());
    // Twice round the ring, because a slot cleared only on its first use is
    // exactly the failure this is about.
    for round in 0..FRAMES_IN_FLIGHT * 2 {
        renderer
            .begin_frame(
                device.as_ref(),
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        let pool = crate::TransientPool::new();
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");

        let clear = &compiled.passes()[0];
        assert_eq!(
            clear.label(),
            "clear-counters",
            "round {round}: the zero has to be written before anything adds to it"
        );
        let barriers = &clear.barriers().buffers;
        assert_eq!(
            barriers.len(),
            3,
            "round {round}: the survivor count, the draw arguments, and the buffer \
             holding both the draw counts and the mesh-dispatch arguments, and \
             nothing else: {barriers:?}"
        );
        assert!(
            barriers
                .iter()
                .all(|barrier| barrier.to == ResourceState::ShaderReadWrite),
            "round {round}: every one of them is written by this pass: {barriers:?}"
        );
        // The ones the frame leaves as indirect arguments are the two a
        // driver reads; the survivor count rests in a shader read. That
        // split is what names them without a handle to compare.
        assert_eq!(
            barriers
                .iter()
                .filter(|barrier| barrier.from == ResourceState::IndirectArgument)
                .count(),
            2,
            "round {round}: out of the state a draw read them in: {barriers:?}"
        );

        let after = |label: &str| {
            compiled
                .passes()
                .iter()
                .find(|pass| pass.label() == label)
                .unwrap_or_else(|| panic!("round {round}: no `{label}` pass"))
                .barriers()
                .buffers
                .iter()
                .filter(|barrier| {
                    barrier.from == ResourceState::ShaderReadWrite
                        && barrier.to == ResourceState::ShaderReadWrite
                })
                .count()
        };
        assert_eq!(
            after("cull"),
            1,
            "round {round}: the survivor count reaches the cull pass's atomic behind a \
             barrier on the write that zeroed it"
        );
        assert_eq!(
            after("draw-args"),
            4,
            "round {round}: and so do the draw arguments and the buffer holding the \
             draw counts beside the mesh-dispatch arguments — plus the survivor list, \
             which the cull pass has just written and this pass reads through the same \
             descriptor it scatters the runs into, and `docs/rendering.md`'s \
             hysteresis state, which the clearing pass does *not* zero and which is \
             behind the same kind of barrier for the opposite reason: it is the one \
             buffer here carrying a value out of the previous frame, so what it needs \
             ordering against is that frame rather than this one's clear"
        );
        // **And the prefix sum and the scatter behind barriers of their own**,
        // on every buffer the stage before them wrote. This is what orders
        // them on a device that runs undeclared commands in any order — see
        // `DrawGen::add_passes` — and what three dispatches in one pass
        // silently lacked.
        for label in ["draw-starts", "draw-scatter"] {
            assert_eq!(
                after(label),
                4,
                "round {round}: `{label}` reads what the pass before it wrote, so every \
                 buffer they share is ordered behind a barrier"
            );
        }

        // The compiled graph borrows the renderer's pass bodies, so it has
        // to go before the next frame borrows the renderer again.
        drop(compiled);
    }
    renderer.destroy(device.as_ref());
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A frame with no instances leaves out every generator's cull and
/// scatter passes**, and keeps the clear and the two stages that write each
/// bucket's arguments.
///
/// An empty pass is not a harmless no-op on Metal: the backend opens an
/// encoder for every graph pass and strict validation rejects ending one
/// with no work — see `DrawGen::add_passes`. Each count below goes red if
/// an empty pass comes back, or if a pass a zero-draw frame needs drops out.
#[test]
fn a_frame_with_no_instances_omits_the_empty_draw_generation_passes() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    renderer
        .begin_frame(
            device.as_ref(),
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("write");
    let imported = swapchain_image(device.as_ref());
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    let pool = crate::TransientPool::new();
    renderer.add_passes(&mut graph, &pool, target, (64, 48));
    let compiled = graph.compile(&pool).expect("a legal frame");

    let count = |label: &str| {
        compiled
            .passes()
            .iter()
            .filter(|pass| pass.label() == label)
            .count()
    };
    // The camera's generator and one per shadow cascade.
    let generators = 1 + shadow::CASCADES;
    for label in ["clear-counters", "draw-args", "draw-starts"] {
        assert_eq!(
            count(label),
            generators,
            "`{label}` still has work with nothing to draw: the clear erases the \
             previous frame's counts and the argument stages write zero draws"
        );
    }
    for label in ["cull", "draw-scatter"] {
        assert_eq!(
            count(label),
            0,
            "`{label}` has no workgroups to dispatch with no instances"
        );
    }

    drop(compiled);
    renderer.destroy(device.as_ref());
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The graph transitions the generated arguments into
/// [`ResourceState::IndirectArgument`] before the draws read them**, and the
/// runs into a shader read.
///
/// The seam calls this the single most important barrier in a GPU-driven
/// frame and says its absence produces "sometimes nothing draws" — which is
/// exactly the failure a golden image on one driver would not catch. It is
/// asserted on the compiled graph, which is pure and needs no device.
#[test]
fn the_graph_barriers_the_arguments_into_place_before_the_draws() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    place_cube(&mut renderer, Mat4::IDENTITY);
    renderer
        .begin_frame(
            device.as_ref(),
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("write");

    let imported = swapchain_image(device.as_ref());
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    let pool = crate::TransientPool::new();
    renderer.add_passes(&mut graph, &pool, target, (64, 48));
    let compiled = graph.compile(&pool).expect("a legal frame");

    let passes: Vec<String> = compiled
        .passes()
        .iter()
        .map(|pass| pass.label().to_string())
        .collect();
    // The camera's five compute passes and the light clustering dispatch, then
    // five per shadow cascade, then the depth-only pass they feed and the
    // colour pass that samples it.
    //
    // **The clustering pass is after the camera's clearing dispatch**, and
    // that is the ordering the overflow counter depends on: the clearing
    // pass zeroes the statistics word this one adds to, and both declare
    // the same buffer, so the graph is what puts the barrier between them.
    let mut expected: Vec<String> = Vec::new();
    for cascade in 0..=shadow::CASCADES {
        expected.extend(
            [
                "clear-counters",
                "cull",
                "draw-args",
                "draw-starts",
                "draw-scatter",
            ]
            .into_iter()
            .map(str::to_string),
        );
        if cascade == 0 {
            expected.push("light-cluster".to_string());
        }
    }
    // And the culling-statistics copy **last**, after every pass that adds
    // to the buffer it reads — the cull dispatch, the clustering pass and
    // the amplification stage inside the colour pass.
    expected.extend(
        [
            "shadow",
            "depth-prepass",
            "ssao",
            "ssao-blur",
            // The reconstruction that ends the occlusion chain, between the
            // blur it reads and the pass that binds what it wrote — see
            // [`crate::ssao`]'s header on why the first two run smaller than
            // the frame and this one does not.
            "ssao-upsample",
            "forward",
            // The pyramid the march climbs, between the pass that wrote
            // level 0 and the pass that reads the chain. Two levels at this
            // extent, written out for the reason `crate::bloom`'s chain is
            // in the toggle test below: a table generated from
            // `crate::hiz::levels_for` could not fail.
            "hiz-1",
            "hiz-2",
            "ssr",
            "ssr-blur",
            "tonemap",
            // The resolve `RenderEffects::DEFAULT_STACK` carries, which is
            // CMAA2's three rather than FXAA's one —
            // `each_effect_toggle_removes_exactly_the_passes_it_owns` is
            // where the swap between the two tiers is pinned.
            "cmaa2-edges",
            "cmaa2-shapes",
            "cmaa2-apply",
            "cull-stats-readback",
        ]
        .into_iter()
        .map(str::to_string),
    );
    assert_eq!(
        passes, expected,
        "each cull's five compute passes come first, and in that order"
    );

    // **The depth prepass, not the colour pass**, and that is what says the
    // prepass really is the first thing to draw from the camera's cull: it is
    // where the draw buffers leave the compute pass's writes. The colour pass
    // below then needs none of these, because they are already in the state it
    // wants — which is the assertion after it.
    let prepass = compiled
        .passes()
        .iter()
        .find(|pass| pass.label() == "depth-prepass")
        .expect("the pass list above");
    let into_indirect = prepass
        .barriers()
        .buffers
        .iter()
        .filter(|barrier| barrier.to == ResourceState::IndirectArgument)
        .count();
    assert_eq!(
        into_indirect,
        2,
        "the arguments and the count, out of the compute pass's writes and into \
         the state a draw reads them in: {:?}",
        prepass.barriers().buffers
    );
    assert!(
        prepass.barriers().buffers.iter().any(|barrier| {
            barrier.from == ResourceState::ShaderReadWrite
                && barrier.to == ResourceState::ShaderRead
        }),
        "and the runs, which the vertex stage reads: {:?}",
        prepass.barriers().buffers
    );

    let forward = compiled
        .passes()
        .iter()
        .find(|pass| pass.label() == "forward")
        .expect("the pass list above");
    assert!(
        forward
            .barriers()
            .buffers
            .iter()
            .all(|barrier| barrier.to != ResourceState::IndirectArgument),
        "the prepass draws from the same arguments, so the colour pass finds them \
         already in the state it wants — a barrier here would mean something between \
         the two put them back: {:?}",
        forward.barriers().buffers
    );
    // What the colour pass *does* still have to be given: the froxel grid,
    // which no earlier pass reads.
    assert!(
        forward.barriers().buffers.iter().any(|barrier| {
            barrier.from == ResourceState::ShaderReadWrite
                && barrier.to == ResourceState::ShaderRead
        }),
        "and the froxel grid, which its fragment stage reads: {:?}",
        forward.barriers().buffers
    );

    let draw_args = compiled
        .passes()
        .iter()
        .find(|pass| pass.label() == "draw-args")
        .expect("the pass list above");
    assert!(
        draw_args.barriers().buffers.iter().any(|barrier| {
            barrier.from == ResourceState::ShaderReadWrite
                && barrier.to == ResourceState::ShaderRead
        }),
        "and the visible list is ordered after the cull pass wrote it: {:?}",
        draw_args.barriers().buffers
    );

    // The compiled graph borrows the renderer's pass bodies, so it has to go
    // before the renderer does.
    drop(compiled);
    renderer.destroy(device.as_ref());
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **[`ForwardRenderer::MAX_PASSES`] bounds the frame, and lands on it.**
///
/// It is what a caller sizes [`PassTimers`](crate::PassTimers) with, so both
/// halves matter: a bound under the widest frame times part of it and drops
/// the rest, and a bound well over it buys query sets nothing ever writes.
/// A shadowable spot per light slot fills every one of them, which is the
/// most culls a frame can run and so the widest frame there is — it must land
/// exactly on the constant, and the frame with no shadowed light at all must
/// be short of it by exactly the culls those slots would have added.
///
/// The ground grid is switched on for **both** frames, because the widest
/// frame is the one that has it: it is off by default and not a
/// [`RenderEffects`] bit, so nothing else here would put its pass in. The
/// debug draw layer is on for both frames for the same reason, and it needs
/// a segment appended before each rather than one switch, because
/// [`begin_frame`](ForwardRenderer::begin_frame) clears its buffer.
///
/// **And the frames are drawn at [`WIDEST_EXTENT`] rather than at
/// [`TEST_EXTENT`], with every effect forced on and the render scale off
/// full.** The bloom chain's length is a function of the extent the frame is
/// drawn at — see [`crate::bloom`] — so the widest frame this renderer
/// records is a *large* one, and a bound checked against a 64×48 frame would
/// sit six passes above what that frame runs and this assertion would have
/// to be a `<=`. It is an `==` on purpose: a bound well over the widest
/// frame buys query sets nothing writes, and only an exact comparison
/// notices.
///
/// **The render scale is what makes those two requirements compose.** The
/// upscale is a pass only below full scale, and below full scale the chain
/// runs at the *internal* extent — so a frame with both is one whose
/// internal extent is the longest chain's, and whose target is larger than
/// that. Halving a target of 2048×1024 is what arranges it, and the two
/// assertions below check the arrangement rather than trusting it.
///
/// [`WIDEST_EXTENT`]: fn@the_pass_bound_is_the_widest_frame_the_renderer_records
#[test]
fn the_pass_bound_is_the_widest_frame_the_renderer_records() {
    /// The extent whose bloom chain is the longest [`crate::bloom`] will
    /// build: six halvings of 512 leave sixteen by eight, which is still at
    /// or above that module's floor. The widest frame is drawn at this,
    /// which is why it is the internal one and not the target.
    const WIDEST_INTERNAL: (u32, u32) = (1024, 512);
    /// Half, so the frame records an upscale and draws at
    /// [`WIDEST_INTERNAL`].
    const WIDEST_SCALE: f32 = 0.5;
    /// The caller's extent: twice [`WIDEST_INTERNAL`] in each dimension.
    const WIDEST_EXTENT: (u32, u32) = (WIDEST_INTERNAL.0 * 2, WIDEST_INTERNAL.1 * 2);

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    // **A scene whose probes ask to be updated**, because the widest frame
    // is the one with every pass in it and
    // the irradiance probes' two are recorded by a volume
    // rather than by an effect bit — the ground grid's argument exactly. A
    // renderer built on the demo's empty grid records neither, and the bound
    // would then be checked against a frame that could not reach it.
    let mut scene = scene::demo();
    scene.capacities.probes = 1;
    scene.probes = scene::ProbeGrid {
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
    let mut renderer =
        ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, &scene).expect("built");
    // A maximum-width graph must include actual instances to cull.
    place_cube(&mut renderer, Mat4::IDENTITY);
    renderer
        .set_ground_grid(device, Some(GridStyle::default()))
        .expect("the null backend builds every pipeline");
    // **And the occlusion cull**, whose late prepass, farthest pyramid and
    // three late compute passes are the ground grid's kind of pass: off
    // unless a caller asks, and in the widest frame when one does.
    renderer.set_occlusion_culling(OcclusionCulling {
        occlusion: true,
        small_feature_pixels: None,
    });
    // **A body of water**, on the ground grid's terms: content rather than
    // an effect bit, so the widest frame is one a caller gave water to, and
    // `Water::PASSES` is in the bound for it.
    renderer
        .set_water(&[crcbl_water::WaterBody {
            outline: vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
            level: 0.0,
            medium: crcbl_water::Medium {
                absorption: [0.4, 0.1, 0.05],
                scattering: [0.01, 0.01, 0.01],
            },
        }])
        .expect("a square meshes");
    // **A field of grass**, on the water body's terms exactly: content
    // rather than an effect bit, so the widest frame is one a caller gave a
    // field to and `Grass::PASSES` is in the bound for it.
    renderer
        .set_grass(
            device,
            queue,
            Some(
                &crate::grass::GrassField::new(
                    [1, 1],
                    4.0,
                    [-2.0, -2.0],
                    50.0,
                    crate::grass::Heightfield {
                        texels: [4, 4],
                        metres_per_texel: 1.0,
                        origin: [-2.0, -2.0],
                        heights: vec![0.0; 16],
                    },
                    crate::grass::CoverMap {
                        texels: [4, 4],
                        metres_per_texel: 1.0,
                        origin: [-2.0, -2.0],
                        cover: vec![[255, 0]; 16],
                    },
                    // A shell row and a mesh blade row, so the widest
                    // frame records every look's draw the grass pass has.
                    [
                        crate::grass::BladeLook::Shells,
                        crate::grass::BladeLook::Blades,
                    ]
                    .map(|look| crate::grass::BladeType {
                        root_color: [0.05, 0.1, 0.02],
                        tip_color: [0.3, 0.5, 0.1],
                        height: 0.3,
                        half_width: 0.03,
                        height_spread: 0.3,
                        width_spread: 0.2,
                        look,
                        style: crate::grass::BladeStyle::PLAIN,
                        shape: crate::grass::BladeShape::STRAIGHT,
                        clumping: crate::grass::Clumping::NONE,
                    })
                    .to_vec(),
                )
                .expect("a real field"),
            ),
        )
        .expect("the null backend uploads every map");
    renderer.set_render_scale(WIDEST_SCALE);
    assert_eq!(
        renderer.internal_extent(WIDEST_EXTENT),
        WIDEST_INTERNAL,
        "the scale has to take the target to the extent whose chain is the \
         longest one, or the bound below is checked against a frame that \
         could not reach it"
    );
    // **Both post effects forced on.** Neither is in the default camera
    // stack — see [`RenderEffects::DEFAULT_STACK`], which leaves the lens out
    // for one reason and the resolve out for another — and the widest frame
    // is the one that has every effect in it, the ground grid's argument
    // exactly.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(OUTSIDE_THE_DEFAULT, Some(true)),
        ..EffectRequest::default()
    });
    let imported = swapchain_image_at(device, WIDEST_EXTENT);
    let mut pool = crate::TransientPool::new();

    // The debug draw layer on for both frames below, because it is a pass
    // the bound counts and no effect bit switches on — the ground grid's
    // argument again. A segment before each, since `begin_frame` clears the
    // buffer: the layer is immediate mode.
    let switch = debug_draw_switch();
    switch.set(true);
    // And the occlusion pair's second blur, for exactly that reason: it is a
    // pass [`Ssao::MAX_PASSES`] counts and no effect bit switches on, so a
    // frame at the shipping count comes one short of the bound and this test
    // would be asserting the bound against a frame that could not reach it.
    let blurs = ssao_blur_switch();
    blurs.set(i64::from(Ssao::MAX_BLUR_PASSES));
    // And the comparison seam, which is the occlusion chain's other
    // conditional pass — see `crate::ssao`'s `r_ssao_split`. Held for the
    // same reason the blur count is: the bound counts a frame that compares,
    // so a frame that does not could never reach it.
    let split = ssao_split_switch();
    split.set(0.5);
    renderer
        .debug_draw()
        .line(Vec3::ZERO, Vec3::X, [1.0, 1.0, 1.0, 1.0]);
    let bare =
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, WIDEST_EXTENT).len();
    assert_eq!(
        crate::bloom::mips_for(WIDEST_INTERNAL),
        crate::bloom::MAX_MIPS,
        "the widest frame has to be one whose chain is the longest one there \
         is, or the bound below is checked against a frame that could not \
         reach it"
    );
    assert!(
        bare < ForwardRenderer::MAX_PASSES as usize,
        "a frame with no shadowed light runs {bare} passes, which is already the \
         bound of {} — then the bound does not cover the slots this scene left free",
        ForwardRenderer::MAX_PASSES
    );

    // One spot per slot, spaced so no two of them share an influence — the
    // list has to fill every slot or the bound below is checked against a
    // frame that could not reach it.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a handful of slots, and the value is only a position"
    )]
    let spots: Vec<Light> = (0..shadow::LIGHT_SLOTS)
        .map(|slot| shadowable_spot(1.0 + slot as f32))
        .collect();
    renderer.set_lights(&spots);
    renderer
        .debug_draw()
        .line(Vec3::ZERO, Vec3::X, [1.0, 1.0, 1.0, 1.0]);
    let widest =
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, WIDEST_EXTENT).len();
    assert_eq!(
        renderer
            .shadow
            .shadow_lights
            .slots()
            .iter()
            .flatten()
            .count(),
        shadow::LIGHT_SLOTS,
        "the spots must actually hold every slot, or this is the bare frame again \
         under another name"
    );
    assert_eq!(
        widest,
        ForwardRenderer::MAX_PASSES as usize,
        "the widest frame is what the bound is for"
    );
    assert_eq!(
        widest - bare,
        DrawGen::MAX_PASSES as usize * shadow::LIGHT_SLOTS,
        "a filled slot costs a cull's passes and nothing else"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **Every pass the frame records gets a row in the report, except the ones
/// that open no scope.**
///
/// The observable the bound exists for: the samples' hand-picked capacity
/// timed the first eight passes of a fourteen-pass frame and reported eight
/// rows, which reads exactly like a frame that has eight passes. Sized from
/// [`MAX_TIMED_PASSES`](crate::MAX_TIMED_PASSES), the report names every
/// pass the graph compiled, in order — so a bound one short of the frame
/// makes this list short too.
///
/// A [`PassKind::Copy`](crate::graph::PassKind::Copy) is filtered out of the
/// expectation rather than expected to be missing by accident. The seam
/// takes a timestamp only where a pass opens and closes and a copy opens
/// nothing, so `PassTimers` gives it no query pair and no row — a row
/// reading 0.000 ms would be a measurement nobody made.
#[test]
fn every_pass_of_the_frame_gets_a_timing_row() {
    let _blurs = ssao_blur_switch();
    // And the comparison seam, so the frame this checks carries the
    // occlusion chain's second march: `docs/samples.md` asks the
    // comparison fixtures for a *per-technique* cost, and what makes that
    // true is this test's own claim — every pass that opens a scope gets a
    // row — applied to a frame that compares. See `crate::ssao`'s
    // `r_ssao_split`.
    let split = ssao_split_switch();
    split.set(0.5);
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    // `TIMESTAMP_QUERY` is not part of `GPU_DRIVEN` — browsers may lack it — so
    // a device that wants timers has to ask for it, and `open` above, which
    // uses `DeviceDesc::for_adapter`, does not.
    let opened = instance
        .create_device(&DeviceDesc {
            label: Some("timed frame"),
            adapter: adapter.id,
            required_features: Features::GPU_DRIVEN,
            optional_features: Features::TIMESTAMP_QUERY,
            compatible_surface: None,
        })
        .expect("the null backend always opens");
    let queue = opened.queue(QueueKind::Graphics).expect("always present");
    let device = opened.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    renderer.set_lights(&[shadowable_spot(-1.0), shadowable_spot(1.0)]);
    let mut timers = crate::PassTimers::new(device, FRAMES_IN_FLIGHT, crate::MAX_TIMED_PASSES)
        .expect("the tier A null adapter has timestamp queries");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();
    let mut recorded = Vec::new();
    let mut compiled_labels = Vec::new();

    // The ring is one slot longer than the frames in flight and resolves a
    // slot only when it comes round again, so the first frame's report is
    // that many frames behind it — see the [`timing`](crate::timing) docs.
    for _ in 0..FRAMES_IN_FLIGHT + 2 {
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
        if compiled_labels.is_empty() {
            compiled_labels = compiled
                .passes()
                .iter()
                .filter(|pass| pass.kind() != crate::graph::PassKind::Copy)
                .map(|pass| pass.label().to_string())
                .collect();
        }
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("timed frame"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), Some(&mut timers))
            .expect("the graph executed");
        recorded.push(encoder.finish().expect("recording succeeded"));
    }

    let reported: Vec<&str> = timers
        .latest()
        .passes
        .iter()
        .map(|timing| timing.label.as_str())
        .collect();
    // Anti-vacuity for the seam held above: a frame that did not compare
    // would satisfy the equality below and say nothing about a
    // per-technique cost, because there would be one technique in it.
    for label in ["ssao", "ssao-shipped"] {
        assert!(
            compiled_labels.iter().any(|pass| pass == label),
            "the frame compiled no `{label}` pass, so the seam did not reach it and this \
             test says nothing about a comparison having a cost per side. Its passes: \
             {compiled_labels:?}"
        );
    }
    assert_eq!(
        reported,
        compiled_labels,
        "the report must name every pass the frame compiled that opens a scope, in order \
         — {} of {} timed with a capacity of {}",
        reported.len(),
        compiled_labels.len(),
        timers.capacity()
    );

    timers.destroy(device);
    renderer.destroy(device);
    for commands in recorded {
        device.destroy_command_buffer(commands);
    }
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}
