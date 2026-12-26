//! Shadow-atlas caching, cascades, face budgets, cadences, and guards.

use super::*;

/// One more frame than the uniform ring is deep, so at least one lap both
/// reuses a slot and follows a lap that already sampled the atlas.
const SHADOW_LAPS: usize = FRAMES_IN_FLIGHT + 1;

/// **Every frame's first barrier on the shadow atlas names what the previous
/// frame left it in**, and the same for its placeholder.
///
/// # Why this cannot be read off one frame
///
/// The atlas is neither a transient nor a swapchain image. The pool never
/// hands one out and has no description to size it from, and no acquire
/// semaphore sits between one frame's use of it and the next — so
/// [`ForwardRenderer::add_passes`] *declares* it, and the declaration is what
/// makes the transition true.
///
/// What it declares is [`imported_state`], the pool's record of what the
/// last graph to *execute* left the image in, so [`InitialClaim::Tracked`]
/// can only ever find the two agreeing for this one import — deliberately,
/// because a declaration and an audit reading one value cannot drift apart
/// the way a renderer-held copy of it could. The audit still has teeth
/// elsewhere in this frame: `ssao-placeholder` and `probes` declare a
/// constant, and `the_guard_still_catches_an_engine_import_that_lies` is
/// what shows it fires on those.
///
/// So neither mechanism says anything about the barriers on either side of
/// the declaration — whether the frame that ran actually reached the state
/// the ledger now claims, and whether the next frame's first barrier comes
/// out of it — which is what the stream below is for.
///
/// Declaring [`ResourceState::Undefined`] on a frame after the first is the
/// failure this catches. It expands to `srcStageMask = NONE,
/// srcAccessMask = NONE` (`crcbl_vk::conv::state_masks`), so the transition
/// into the depth-only pass's attachment state orders against nothing — while
/// the previous frame's colour pass is still sampling the very same image.
/// Vulkan reports it as `SYNC-HAZARD-WRITE-AFTER-READ` with
/// `read_barriers: 0`; every other backend resolves it however the driver
/// likes.
///
/// # Why the command stream is the observable
///
/// Nothing above the seam can see a wrong declaration: the frame still
/// renders, the golden still matches, and no state is ever read back. So this
/// replays the recorded stream with a tracker, which is the same check a
/// validation layer performs and needs no GPU at all — the shape
/// `crcbl::screenshot`'s
/// `every_readback_barrier_declares_the_state_the_image_is_actually_in` uses.
/// One difference: `Undefined` is **not** waved through after the first
/// touch. It is true for a swapchain image because the acquire's semaphore
/// makes it true, and there is no such semaphore here.
#[test]
fn the_shadow_atlas_enters_each_frame_in_the_state_the_last_one_left_it() {
    use crcbl_hal::null::Command;

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let atlas = renderer.shadow_atlas();
    let placeholder = renderer.shadow.shadow_placeholder;
    let mut pool = crate::TransientPool::new();
    let imported = swapchain_image(device);
    let mut recorded = Vec::with_capacity(SHADOW_LAPS);

    for lap in 0..SHADOW_LAPS {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                // **A different sun each lap**, so every lap redraws the
                // atlas: this is a test about the barrier a frame that
                // writes the image declares, and a lap that cached would
                // record no pass and no transition at all. See
                // [`moving_sun`].
                &moving_sun(u32::try_from(lap).expect("a handful of laps")),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("shadow lap"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
        recorded.push(encoder.finish().expect("recording succeeded"));
    }

    // The two images the renderer owns across frames. A transient's state is
    // the pool's business and the fake swapchain image's is the acquire's, so
    // neither belongs in here.
    let mut tracked = [
        (atlas, ResourceState::Undefined),
        (placeholder, ResourceState::Undefined),
    ];
    let mut atlas_writes = 0usize;
    let mut named = 0usize;
    for command in recorder.commands() {
        let Command::Barrier { images, .. } = command else {
            continue;
        };
        for barrier in images {
            let Some((_, state)) = tracked
                .iter_mut()
                .find(|(handle, _)| *handle == barrier.image)
            else {
                continue;
            };
            assert_eq!(
                barrier.from, *state,
                "a barrier declared {:?} -> {:?} on an image the frame before it left in \
                 {:?}. `Undefined` carries no source scope, so a transition declaring it \
                 orders against nothing and the previous frame's sampled read is still in \
                 flight underneath it.",
                barrier.from, barrier.to, *state
            );
            if barrier.image == atlas && barrier.to == ResourceState::DepthStencilWrite {
                atlas_writes += 1;
            }
            *state = barrier.to;
            named += 1;
        }
    }

    // Both halves of the loop above are silent on an empty stream, so the
    // shape it walked is asserted rather than assumed: one transition into
    // the depth-only pass's attachment state per lap, the last one included.
    assert_eq!(
        atlas_writes, SHADOW_LAPS,
        "{named} barrier(s) named the atlas or its placeholder across {SHADOW_LAPS} laps, \
         {atlas_writes} of them taking the atlas into DepthStencilWrite — every lap moved \
         the sun, so every lap redraws the atlas, and anything else means the loop above \
         asserted on a stream that does not contain the transition it is about"
    );
    let (_, ended) = tracked[0];
    assert_eq!(
        ended,
        ResourceState::ShaderRead,
        "the import promises to hand the atlas back in the state the next frame declares"
    );

    renderer.destroy(device);
    for commands in recorded {
        device.destroy_command_buffer(commands);
    }
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// Draws one frame and answers whether it drew the shadow atlas, **read two
/// ways that have to agree**.
///
/// [`ForwardRenderer::shadow_atlas_cached`] is the renderer's own claim and
/// the recorded stream is what the device was actually told; either on its
/// own would be satisfied by a renderer that reported one thing and did the
/// other, which is precisely the failure a cache has. `seen` is the cursor
/// into the cumulative recorder, so each call reads its own frame.
fn drew_the_atlas(
    recorder: &Recorder,
    seen: &mut usize,
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
    camera: &Camera,
    sun: &DirectionalLight,
) -> bool {
    let drawn = frame_seen_from(device, renderer, queue, camera, sun);
    let claimed = renderer.shadow_atlas_cached();
    let commands = recorder.commands();
    let opened = commands[*seen..].iter().any(|command| {
        command
            .opens_pass()
            .is_some_and(|(_, label)| label == Some("shadow"))
    });
    *seen = commands.len();
    drawn.release(device);
    assert_eq!(
        opened,
        !claimed,
        "the renderer reports cached = {claimed} and its frame {} a pass labelled `shadow`",
        if opened { "opened" } else { "opened no" }
    );
    opened
}

#[test]
fn shadow_preparation_retains_empty_scratch_after_redraw_and_cached_frames() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let camera = Camera::default();
    let sun = DirectionalLight::default();
    let mut seen = 0;
    assert!(drew_the_atlas(
        &recorder,
        &mut seen,
        device,
        &mut renderer,
        queue,
        &camera,
        &sun
    ));
    let capacity = (
        renderer.shadow.shadow_prepare_views.capacity(),
        renderer.shadow.shadow_prepare_culls.capacity(),
    );
    assert!(capacity.0 >= SHADOW_VIEWS && capacity.1 >= SHADOW_CULLS);
    assert!(renderer.shadow.shadow_prepare_views.is_empty());
    assert!(renderer.shadow.shadow_prepare_culls.is_empty());
    for _ in 0..FRAMES_IN_FLIGHT {
        assert!(!drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ));
        assert!(renderer.shadow.shadow_prepare_views.is_empty());
        assert!(renderer.shadow.shadow_prepare_culls.is_empty());
        assert_eq!(
            (
                renderer.shadow.shadow_prepare_views.capacity(),
                renderer.shadow.shadow_prepare_culls.capacity()
            ),
            capacity
        );
    }
    for (step, view) in [0, 1, shadow_view(0, 0)].into_iter().enumerate() {
        // The spot moves for its own view and the camera for the cascades',
        // which are fitted to it: a moved spot alone is no input of theirs.
        renderer.set_lights(&[shadowable_spot(-2.0 - step as f32)]);
        let camera = Camera {
            eye: camera.eye + Vec3::X * 0.1 * (step + 1) as f32,
            ..camera
        };
        let slot = (renderer.frame + 1) % FRAMES_IN_FLIGHT;
        let short = device
            .create_buffer(&BufferDesc {
                label: Some("refused shadow scratch test upload"),
                size: std::mem::size_of::<f32>() as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            })
            .unwrap();
        let original = std::mem::replace(&mut renderer.shadow.shadow_uniforms[slot][view], short);
        let before = recorder.buffer_bytes(short).unwrap();
        let result = renderer.begin_frame(device, &camera, &sun, TEST_EXTENT);
        renderer.shadow.shadow_uniforms[slot][view] = original;
        assert!(
            matches!(result, Err(HalError::InvalidDescriptor(ref cause)) if cause.contains("exceeds")),
            "observe a refused shadow uniform: {result:?}"
        );
        assert_eq!(recorder.buffer_bytes(short).unwrap(), before);
        assert!(
            !recorder.events().iter().any(
                |event| matches!(event, Event::BufferWritten { buffer, .. } if *buffer == short)
            )
        );
        assert!(renderer.shadow.shadow_prepare_views.is_empty());
        assert!(renderer.shadow.shadow_prepare_culls.is_empty());
        assert_eq!(
            (
                renderer.shadow.shadow_prepare_views.capacity(),
                renderer.shadow.shadow_prepare_culls.capacity()
            ),
            capacity
        );
        let refused_inputs = renderer.shadow.shadow_group_inputs.clone();
        device.destroy_buffer(short);
        recorder.assert_valid();
        assert!(drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ));
        assert_eq!(renderer.shadow.shadow_group_inputs, refused_inputs);
        assert!(renderer.shadow.shadow_prepare_views.is_empty());
        assert!(renderer.shadow.shadow_prepare_culls.is_empty());
        assert_eq!(
            (
                renderer.shadow.shadow_prepare_views.capacity(),
                renderer.shadow.shadow_prepare_culls.capacity()
            ),
            capacity
        );
        assert!(!drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ));
    }
    renderer.destroy(device);
    recorder.assert_valid();
    assert_eq!(recorder.total_live_objects(), 0);
}

/// **A frame over a scene nothing moved in does not draw the shadow atlas
/// again**, and what it saves is the whole of the atlas's work.
///
/// The static-caching rung (`docs/rendering.md`), and the observable it
/// otherwise has none for: the map a cached frame samples is byte for byte the
/// map the frame before it sampled, so no golden image and no readback can tell
/// the two frames apart. The recorded command stream can — and the dispatch
/// count is the half that says the *culls* went with the pass, rather than the
/// frame still paying for the draws it decided not to record.
#[test]
fn a_frame_over_a_still_scene_does_not_draw_the_shadow_atlas_again() {
    use crcbl_hal::null::Command;

    // The blur count is a process-global console variable, and the frame's
    // draw count below includes the full-screen triangle each blur records
    // — so a concurrent test holding `r_ssao_blur_passes` at two would move
    // it under this one. Held rather than merely read, which is the
    // convention that variable's own test set.
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let camera = Camera::default();
    let sun = DirectionalLight::default();

    let mut seen = 0usize;
    let dispatches = |recorder: &Recorder, from: usize| {
        recorder.commands()[from..]
            .iter()
            .filter(|command| matches!(command, Command::Dispatch { .. }))
            .count()
    };

    let at = seen;
    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "the first frame of all has to draw the atlas: nothing has put anything in it"
    );
    let first = dispatches(&recorder, at);
    let drawing_draws = renderer.counters().draws;
    let buckets = renderer.bucket_constants.len() as u64;
    assert!(
        renderer.shadow_lights().base_of(0).is_some(),
        "the spot must hold a run for the count below to include a light slot's cull"
    );
    // The camera's own draw generation and the light clustering dispatch, plus
    // a generation per cascade and one for the spot's slot.
    assert_eq!(
        first,
        DrawGen::DISPATCHES as usize * (2 + shadow::CASCADES) + 1 + RESOLVE_DISPATCHES,
        "the drawing frame did not record the culls this test is about skipping"
    );

    for round in 0..3 {
        let at = seen;
        assert!(
            !drew_the_atlas(
                &recorder,
                &mut seen,
                device,
                &mut renderer,
                queue,
                &camera,
                &sun
            ),
            "round {round} redrew an atlas nothing had changed"
        );
        assert_eq!(
            dispatches(&recorder, at),
            DrawGen::DISPATCHES as usize + 1 + RESOLVE_DISPATCHES,
            "round {round} kept a shadow cull it had no pass to feed"
        );
        assert_eq!(
            drawing_draws - renderer.counters().draws,
            (shadow::CASCADES + 1) as u64 * buckets,
            "round {round}: the frame's own draw count did not lose exactly the atlas's \
             calls — one per bucket per cascade, and one per bucket for the spot's tile"
        );
    }

    renderer.destroy(device);
    recorder.assert_valid();
}

/// A cadence that holds every map one rung down for a frame, with the whole
/// atlas's worth of tiles to spend.
///
/// Pinned through [`ForwardRenderer::set_shadow_cadence`] rather than set on
/// the console: [`shadow::r_shadow_cadence`] is process-global and the
/// shadow pass is in every frame's pass list, so a test that moved it would
/// change the frame every other test in this module draws.
const HOLD_TWO: shadow::Cadence = shadow::Cadence {
    hold: 2,
    faces: shadow::TILES,
};

/// How the shadow pass loaded its depth attachment, over the commands from
/// `from` on, and [`None`] where the frame recorded no such pass.
///
/// **The observable the tile clear otherwise has none for.** A frame that
/// kept a tile and a frame that redrew every one of them sample maps that
/// may be identical, so nothing in the picture separates them; this is the
/// declaration that says which the device was told.
fn shadow_pass_depth_load(recorder: &Recorder, from: usize) -> Option<LoadOp> {
    use crcbl_hal::null::Command;

    recorder.commands()[from..].iter().find_map(|command| {
        let Command::BeginRenderPass {
            label,
            depth_stencil_attachment,
            ..
        } = command
        else {
            return None;
        };
        if label.as_deref() != Some("shadow") {
            return None;
        }
        depth_stencil_attachment
            .as_ref()
            .map(|attachment| attachment.depth_load)
    })
}

/// Direct draws recorded inside the shadow pass, over the commands from
/// `from` on — which is one per tile the pass reset itself, the atlas's
/// geometry being drawn indirectly.
fn tile_clears_in_the_shadow_pass(recorder: &Recorder, from: usize) -> usize {
    use crcbl_hal::null::Command;

    let mut inside = false;
    let mut clears = 0;
    for command in &recorder.commands()[from..] {
        if let Some((_, label)) = command.opens_pass() {
            inside = label == Some("shadow");
            continue;
        }
        if matches!(command, Command::EndRenderPass | Command::EndComputePass) {
            inside = false;
            continue;
        }
        if inside && matches!(command, Command::Draw { .. }) {
            clears += 1;
        }
    }
    clears
}

/// **The far cascade is redrawn every second frame and the near one every
/// frame**, on a scene where the eye moves and so every map is out of date.
///
/// The cadence rung, and the observable it otherwise has none for: a held map
/// draws a shadow one frame behind its caster, which is a plausible picture and
/// one a golden accepts.
///
/// The eye moves by a fraction of a cascade's own reach, so no frame is a
/// reset — that is asserted rather than assumed, because a reset would make
/// every frame redraw everything and this test would pass by having
/// switched the cadence off.
#[test]
fn the_far_cascade_is_held_on_the_frames_between_its_turns() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let sun = DirectionalLight::default();
    renderer.set_shadow_cadence(Some(HOLD_TWO));

    const FRAMES: usize = 8;
    let mut near = 0;
    let mut far = 0;
    for step in 0..FRAMES {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of frames, and the step is what is wanted"
        )]
        let camera = Camera {
            eye: Camera::default().eye + Vec3::X * 0.05 * step as f32,
            ..Camera::default()
        };
        let drawn = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
        assert_eq!(
            renderer.shadow_cadence_reset(),
            step == 0,
            "frame {step}: only the first frame has an atlas to lay out, and a reset \
             after it would redraw everything and leave nothing for the cadence to hold"
        );
        near += usize::from(renderer.shadow_cascade_redrawn(0));
        far += usize::from(renderer.shadow_cascade_redrawn(1));
        drawn.release(device);
    }
    assert_eq!(
        near, FRAMES,
        "the near cascade is fitted to the eye and is on the top rung: every frame"
    );
    assert_eq!(
        far,
        FRAMES / 2,
        "the far cascade is one rung down, so every second frame"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A frame that keeps a tile loads the attachment and resets the tiles it
/// redraws itself**, and a frame that keeps none clears it — which is what
/// shipped.
///
/// The half of the cadence a redraw count cannot see: holding a tile is only
/// worth anything if the tile survives, and the one clear this seam has
/// covers the whole image. A frame that loaded and reset nothing would draw
/// into tiles still holding the last frame's depths, and under reversed-Z a
/// caster that moved away would go on occluding.
#[test]
fn a_frame_that_keeps_a_tile_loads_the_attachment_and_resets_the_rest() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let sun = DirectionalLight::default();

    // The first frame lays the atlas out, so it clears and redraws
    // everything whatever the console says.
    let first = frame_seen_from(device, &mut renderer, queue, &Camera::default(), &sun);
    first.release(device);
    assert_eq!(
        shadow_pass_depth_load(&recorder, 0),
        Some(LoadOp::Clear),
        "the frame that lays the atlas out has nothing to keep"
    );
    assert_eq!(
        tile_clears_in_the_shadow_pass(&recorder, 0),
        0,
        "and so resets no tile of its own"
    );

    renderer.set_shadow_cadence(Some(HOLD_TWO));
    let mut seen = recorder.commands().len();
    let mut loaded = 0;
    for step in 1..4 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of frames, and the step is what is wanted"
        )]
        let camera = Camera {
            eye: Camera::default().eye + Vec3::X * 0.05 * step as f32,
            ..Camera::default()
        };
        let drawn = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
        let load = shadow_pass_depth_load(&recorder, seen).expect("a shadow pass");
        let clears = tile_clears_in_the_shadow_pass(&recorder, seen);
        let faces = renderer.shadow_faces_redrawn() as usize;
        if load == LoadOp::Load {
            loaded += 1;
            assert_eq!(
                clears, faces,
                "frame {step} loaded the attachment and reset {clears} of the {faces} \
                 tiles it redrew"
            );
            assert!(
                faces < shadow::TILES,
                "frame {step} loaded an attachment while redrawing every tile"
            );
        } else {
            assert_eq!(
                clears, 0,
                "frame {step} cleared the attachment and reset {clears} tiles again"
            );
        }
        seen = recorder.commands().len();
        drawn.release(device);
    }
    assert!(
        loaded > 0,
        "no frame kept a tile, so nothing here is about the load path"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// A point light costs the budget every face it draws, not one.
///
/// **The half of the budget its name is about.** `shadow_faces_redrawn` is
/// a sum over the groups a frame redrew of the maps each of them owns, and
/// a point light owns [`shadow::POINT_FACES`] of them. Every other check
/// here is built on the sun and a spot, which own one map each — so a face
/// count that answered `1` for every group would satisfy all of them, and
/// did: collapsing it passed the whole of `crcbl-render` and the mesh e2e
/// suite. This is what binds on the difference.
#[test]
fn a_point_light_costs_the_budget_every_face_it_draws() {
    let _blurs = ssao_blur_switch();
    let (_recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let _cube = place_cube(&mut renderer, Mat4::IDENTITY);
    renderer.set_lights(&[shadowable_point(-1.0)]);
    let sun = DirectionalLight::default();

    // Every group is forced on the first frame — the image has held none of
    // them — so this counts what a full redraw actually costs.
    renderer.set_shadow_cadence(Some(shadow::Cadence::EVERY_FRAME));
    let first = frame_seen_from(device, &mut renderer, queue, &Camera::default(), &sun);
    first.release(device);
    let point_faces = u32::try_from(shadow::POINT_FACES).expect("a handful of faces");
    assert!(
        renderer.shadow_lights().base_of(0).is_some(),
        "the point must hold a run of tiles, or there is no multi-face group to count"
    );
    assert!(
        renderer.shadow_faces_redrawn() >= point_faces,
        "a frame that redrew a point light's whole cube reported {} faces, fewer than the \
         {point_faces} it owns — so the budget is counting groups rather than the maps they \
         draw, and a cube would slip past a budget of one",
        renderer.shadow_faces_redrawn()
    );
}

/// **A frame never redraws more tiles than the budget allows**, and every
/// map still gets its turn.
///
/// The starvation half is what makes this more than an inequality: a
/// schedule that spent the budget on the same maps every frame would satisfy
/// the bound and never draw the rest at all.
#[test]
fn the_face_budget_bounds_a_frame_and_starves_no_map() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let sun = DirectionalLight::default();

    let first = frame_seen_from(device, &mut renderer, queue, &Camera::default(), &sun);
    first.release(device);
    assert!(
        renderer.shadow_lights().base_of(0).is_some(),
        "the spot must hold a run, or the budget has only the cascades to bind on"
    );

    // One tile a frame: the two cascades and the spot's map cannot all fit,
    // so something is held on every frame of the run below.
    const BUDGET: u32 = 1;
    renderer.set_shadow_cadence(Some(shadow::Cadence {
        hold: 1,
        faces: BUDGET as usize,
    }));
    const FRAMES: usize = 12;
    let mut drew = [0usize; 3];
    for step in 1..=FRAMES {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of frames, and the step is what is wanted"
        )]
        let camera = Camera {
            eye: Camera::default().eye + Vec3::X * 0.02 * step as f32,
            ..Camera::default()
        };
        // The spot drifts too: its map is not fitted to the camera, so a
        // moving eye alone leaves it up to date and asking for nothing.
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of frames, and the step is what is wanted"
        )]
        renderer.set_lights(&[shadowable_spot(-1.0 + 0.01 * step as f32)]);
        let drawn = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
        assert!(
            renderer.shadow_faces_redrawn() <= BUDGET,
            "frame {step} redrew {} tiles against a budget of {BUDGET}",
            renderer.shadow_faces_redrawn()
        );
        drew[0] += usize::from(renderer.shadow_cascade_redrawn(0));
        drew[1] += usize::from(renderer.shadow_cascade_redrawn(1));
        drew[2] += usize::from(renderer.shadow_slot_redrawn(0));
        drawn.release(device);
    }
    for (map, count) in drew.iter().enumerate() {
        assert!(
            *count > 0,
            "map {map} was never redrawn in {FRAMES} frames under a budget of \
             {BUDGET}: {drew:?}"
        );
    }

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A light that jumps further than its own radius resets the cadence**,
/// and one that drifts inside it does not.
///
/// The cadence rung's reset on a moving light or a camera cut, made precise: a
/// map whose centre has moved past the map's own reach is not a frame out of
/// date, it is about somewhere else — so it is redrawn on the frame that
/// notices rather than when its turn comes round. Both arms, because a reset
/// that fired on every move would be the cadence switched off.
#[test]
fn a_light_that_jumps_past_its_own_radius_resets_the_cadence() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let sun = DirectionalLight::default();
    let camera = Camera::default();
    // The coarsest hold there is, so a redraw of the spot's map on the
    // frames below is the reset and not its turn.
    renderer.set_shadow_cadence(Some(shadow::Cadence {
        hold: 8,
        faces: shadow::TILES,
    }));

    let mut settle = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    settle.release(device);
    for _ in 0..2 {
        settle = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
        settle.release(device);
    }
    assert!(
        !renderer.shadow_cadence_reset(),
        "the scene has settled, so nothing is about somewhere else"
    );

    // A drift well inside the light's own radius: out of date, not moved.
    renderer.set_lights(&[shadowable_spot(-1.0 + 0.5)]);
    let drifted = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    drifted.release(device);
    assert!(
        !renderer.shadow_cadence_reset(),
        "a light that moved a sixteenth of its radius is a map a frame out of date"
    );

    // And a jump past it. `shadowable_spot`'s radius is what the reach is
    // taken from, so this is a light standing where its own map says
    // nothing.
    renderer.set_lights(&[shadowable_spot(-1.0 + 40.0)]);
    let jumped = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    jumped.release(device);
    assert!(
        renderer.shadow_cadence_reset(),
        "a light that jumped five times its own radius must not hold its map"
    );
    assert!(
        renderer.shadow_slot_redrawn(0),
        "and the reset is only a reset if the map is actually redrawn"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A console knob about *sampling* the atlas does not redraw it.**
///
/// `r_shadow_filter` and `r_shadow_split` decide how the colour pass reads
/// a map, and `r_shadow_bias` and `r_shadow_normal_offset` how far from a
/// receiver it reads — and not one byte of what the depth pass writes into
/// it is any of theirs. Yet the
/// shadow views' blocks are the frame's block spread, and the cache record
/// is those blocks' bytes — so until the views zeroed the row, a person
/// typing `r_shadow_filter box` redrew every map in the atlas for nothing,
/// and in this crate's own test process the filter tests moving that cell
/// redrew the atlas under `each_thing_the_atlas_is_drawn_from_redraws_it`
/// once in every five or six workspace runs on 2026-09-04. Holding the lock
/// here is what makes the move below the only one in flight.
#[test]
fn a_moved_shadow_filter_leaves_a_still_atlas_alone() {
    let switch = shadow_filter_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let camera = Camera::default();
    let sun = DirectionalLight::default();
    let mut seen = 0usize;
    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "the first frame of all draws the atlas"
    );
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "a still second frame has to hold it, or the move below proves nothing"
    );

    switch.filter(shadow::Filter::Box);
    switch.seam(0.5);
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "`r_shadow_filter` and `r_shadow_split` moved and the atlas was drawn again: a \
         sampling knob reached the record of what the maps were drawn from"
    );

    // The bias pair sits in a different row of the same block, and the
    // second row it reaches is `Cascades::params`, which is rebuilt every
    // frame — so this is the arm that says the *whole* row is kept out of
    // the record rather than the one lane the filter is in.
    switch.bias(8.0);
    switch.offset(8.0);
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "`r_shadow_bias` and `r_shadow_normal_offset` moved and the atlas was drawn again: \
         the bias row reached the record of what the maps were drawn from"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **Every input the atlas is drawn from redraws it**, one at a time.
///
/// The half that stops "cached everything, for ever" from passing every
/// assertion above. Each arm moves exactly one thing and asserts the next
/// frame draws again — and then holds still and asserts it stops, so an arm
/// cannot pass by having broken the cache outright.
///
/// The camera is in here because it is not obvious: a shadow map is drawn
/// from a light, not from the eye. But a cascade is fitted to the camera's
/// own frustum, and every shadow cull selects a DAG's detail at the camera's
/// pixels — `SHADOW_LOD_BIAS` — so a moved eye is a different cascade, and a
/// different light map wherever a DAG is in the light's cull.
/// `shadow_reach`'s tests are the other half: what a moved eye or a moved
/// caster must *not* redraw.
///
/// `settles` is how many still frames it takes to go quiet again, and it is
/// two for exactly one arm: `InstancePool`'s carry-forward puts a moved
/// instance's `previous_transform` back at rest on the frame *after* the
/// move, and that is a write, which is a change this record cannot tell
/// from any other. See `InstancePool::take_written`, which says so.
#[test]
fn each_thing_the_atlas_is_drawn_from_redraws_it() {
    let camera = Camera::default();
    let sun = DirectionalLight::default();
    let moved_camera = Camera {
        eye: camera.eye + Vec3::X * 4.0,
        ..camera
    };
    type Change = fn(&mut ForwardRenderer, InstanceHandle);
    let arms: [(&str, Change, &Camera, &DirectionalLight, usize); 4] = [
        (
            "a caster moved",
            |renderer, cube| {
                renderer.set_instance(
                    cube,
                    &InstanceDesc {
                        mesh: DEMO_CUBE,
                        material: DEMO_UNTINTED,
                        transform: Mat4::from_translation(Vec3::X),
                    },
                );
            },
            &camera,
            &sun,
            2,
        ),
        (
            "a caster removed",
            |renderer, cube| renderer.remove_instance(cube),
            &camera,
            &sun,
            1,
        ),
        (
            "the light moved",
            |renderer, _| renderer.set_lights(&[shadowable_spot(1.5)]),
            &camera,
            &sun,
            1,
        ),
        ("the camera moved", |_, _| {}, &moved_camera, &sun, 1),
    ];

    for (what, change, camera, sun, settles) in arms {
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let (mut renderer, cube) = shadow_cache_scene(device, queue);
        let mut seen = 0usize;
        // Two frames, so the atlas is drawn and then held: the arm's own
        // assertion is about a frame that would otherwise have cached.
        for round in 0..2 {
            let drew = drew_the_atlas(
                &recorder,
                &mut seen,
                device,
                &mut renderer,
                queue,
                &Camera::default(),
                &DirectionalLight::default(),
            );
            assert_eq!(
                drew,
                round == 0,
                "{what}: the still frames before the change did not settle"
            );
        }

        change(&mut renderer, cube);
        assert!(
            drew_the_atlas(
                &recorder,
                &mut seen,
                device,
                &mut renderer,
                queue,
                camera,
                sun
            ),
            "{what} and the atlas was not drawn again"
        );
        // And it goes quiet again in exactly `settles` frames, so the arm
        // cannot pass by having broken the cache rather than by having
        // invalidated it — and a change that started redrawing for ever
        // fails here rather than going unnoticed.
        for round in 0..settles {
            assert_eq!(
                drew_the_atlas(
                    &recorder,
                    &mut seen,
                    device,
                    &mut renderer,
                    queue,
                    camera,
                    sun
                ),
                round + 1 < settles,
                "{what}: the still frames after the change did not settle in {settles}"
            );
        }

        renderer.destroy(device);
        recorder.assert_valid();
    }
}

/// **A frame skinning an object with no box always redraws the atlas**,
/// and that is a limit written down rather than a gap.
///
/// A skinned caster's vertices are produced by a compute dispatch into the
/// pool, so there is nothing on the host to compare: the palette a caller
/// hands over is not the geometry, and the geometry is never read back. The
/// honest answer is to redraw, and the dishonest one is a map of a pose the
/// character has left. Without [`SkinnedInstanceDesc::bounds`] nothing says
/// which maps the pose is in, so it is every one — see `shadow_reach`'s
/// skinned tests for an object that has a box.
#[test]
fn a_frame_skinning_an_unboxed_object_never_caches_the_atlas() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    // Pinned, on `shadow_cache_scene`'s terms: a console hold would make a
    // lap cache for a reason that is not the one asked about.
    fixture
        .renderer
        .set_shadow_cadence(Some(shadow::Cadence::EVERY_FRAME));
    fixture.renderer.set_lights(&[shadowable_spot(-1.0)]);
    fixture
        .renderer
        .add_skinned_instance(&SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
            bounds: None,
        })
        .expect("room for one object");
    let imported = swapchain_image_at(device, TEST_EXTENT);
    let mut pool = crate::TransientPool::new();

    // The same palette and the same plan every lap, so nothing a host-side
    // comparison could see has moved.
    for lap in 0..3 {
        fixture.begin(device);
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        fixture.renderer.add_skinned_passes(
            &mut graph,
            &pool,
            target,
            TEST_EXTENT,
            &fixture.skinning,
        );
        let compiled = graph.compile(&pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("skinned lap"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
        device.destroy_command_buffer(encoder.finish().expect("recording succeeded"));
        assert!(
            !fixture.renderer.shadow_atlas_cached(),
            "lap {lap} held a shadow map of a pose no host-side comparison can vouch for"
        );
        assert!(
            fixture.renderer.shadow_lights().base_of(0).is_some(),
            "the spot must hold a slot for its group to be asked about"
        );
        assert_eq!(
            [
                fixture.renderer.shadow_cascade_redrawn(0),
                fixture.renderer.shadow_cascade_redrawn(1),
                fixture.renderer.shadow_slot_redrawn(0),
            ],
            [true; 3],
            "lap {lap}: an object with no box held a group its pose could be in"
        );
    }

    fixture.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **Switching the shadows off clears the atlas once, and then holds the
/// clear**, which is the same cache answering a frame that draws nothing.
///
/// The switched-off frame is not itself a cached frame: the pass has to run
/// to write the reversed-Z clear that makes every comparison come back lit,
/// and the image holds the last drawn maps until it does. What *is* cached
/// is every frame after it, and the record for a switched-off frame is
/// deliberately blind to the camera and the casters, because nothing about
/// them reaches an atlas nothing draws into.
#[test]
fn switching_the_shadows_off_clears_the_atlas_once_and_then_holds_it() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, cube) = shadow_cache_scene(device, queue);
    let camera = Camera::default();
    let sun = DirectionalLight::default();
    let mut seen = 0usize;

    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "the first frame draws the maps"
    );
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(RenderEffects::SHADOWS, Some(false)),
        ..EffectRequest::default()
    });
    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "the frame that switched the shadows off has to run the pass that clears the maps \
         out of the image"
    );
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "a second switched-off frame cleared an atlas that was already clear"
    );
    // And nothing about the scene reaches a frame that draws no map: the
    // caster moves and the atlas is still the clear it was.
    renderer.set_instance(
        cube,
        &InstanceDesc {
            mesh: DEMO_CUBE,
            material: DEMO_UNTINTED,
            transform: Mat4::from_translation(Vec3::X),
        },
    );
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "a caster moved with the shadows off, and the frame cleared the atlas over again"
    );

    renderer.set_effect_request(EffectRequest::default());
    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "switching the shadows back on has to draw the maps the clear replaced"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A frame the graph refuses leaves the shadow atlas where it was.**
///
/// [`RenderGraph::compile`] returns a [`Result`], so a frame can be
/// described in full and then thrown away, and
/// [`CompiledGraph::execute`](crate::CompiledGraph::execute) — the only
/// thing that writes the pool's ledger — never runs. That is the case a
/// renderer-held `ResourceState`, stepped forward while the passes were
/// declared, gets wrong: it would already say [`ResourceState::ShaderRead`]
/// for an image no barrier has touched, and [`InitialClaim::Tracked`] cannot
/// object, because with nothing recorded there is nothing to contradict. The
/// guard would be silent on precisely the drift it exists to find, which is
/// why [`imported_state`] reads the ledger instead of a second copy of it.
///
/// The observable is the first barrier the *next* frame records on the
/// atlas. `Undefined -> DepthStencilWrite` is the transition an image
/// nothing has written needs; `ShaderRead -> DepthStencilWrite` names an old
/// layout the image was never in, which is a layout mismatch on every
/// backend and a discarded image on some.
#[test]
fn a_refused_frame_leaves_the_shadow_atlas_where_it_was() {
    use crcbl_hal::null::Command;

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let atlas = renderer.shadow_atlas();
    let placeholder = renderer.shadow.shadow_placeholder;
    let mut pool = crate::TransientPool::new();
    let imported = swapchain_image(device);

    // The refused frame: every pass a real frame declares, and beside them
    // one transient nothing reads or writes. `compile` answers
    // `UnusedTransient` and the whole description — the shadow atlas's
    // import included — is dropped without a command being recorded.
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("write");
    {
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        graph.create_image("orphan", crate::targets::scene_color((64, 48)));
        let refused = graph
            .compile(&pool)
            .expect_err("a transient no pass declares");
        assert!(
            matches!(refused, crate::GraphError::UnusedTransient { .. }),
            "the frame has to be refused for the reason this test is about — a graph that \
             compiled would go on to execute and the ledger would be written after all: \
             {refused:?}"
        );
    }
    assert_eq!(
        pool.imported_image_use(atlas),
        None,
        "nothing executed, so the ledger has nothing to say about the atlas — this is the \
         emptiness `InitialClaim::Tracked` cannot check against"
    );

    // And the frame after it, which does run.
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
        label: Some("frame after a refusal"),
        queue,
    });
    compiled
        .execute(device, &mut pool, encoder.as_mut(), None)
        .expect("the graph executed");
    let commands = encoder.finish().expect("recording succeeded");

    // The first barrier each of the two images gets. Only the refused frame
    // ran before this one and it recorded nothing, so these are the frame's
    // opening transitions.
    let mut opened: Vec<(crcbl_hal::ImageHandle, ResourceState, ResourceState)> = Vec::new();
    for command in recorder.commands() {
        let Command::Barrier { images, .. } = command else {
            continue;
        };
        for barrier in images {
            if barrier.image != atlas && barrier.image != placeholder {
                continue;
            }
            if opened.iter().any(|(image, _, _)| *image == barrier.image) {
                continue;
            }
            opened.push((barrier.image, barrier.from, barrier.to));
        }
    }
    for (image, from, to) in &opened {
        assert_eq!(
            *from,
            ResourceState::Undefined,
            "a barrier declared {from:?} -> {to:?} on an image the refused frame never gave a \
             layout to. The declaration is what makes the transition true, so one that has \
             moved on without an executed frame behind it names a source scope and an old \
             layout the image was never in — and the ledger is empty, so nothing refuses it \
             either. Image {image:?}"
        );
    }
    // The loop above is silent on an empty list and on a short one, and a
    // wrong declaration shortens it: an image declared in the state it is
    // wanted in needs no transition, so it drops out of the stream
    // altogether rather than appearing with the wrong source.
    assert_eq!(
        opened.len(),
        2,
        "the atlas and its placeholder are both imported every frame and both are wanted in a \
         state they are not in, so both have to be barriered: {opened:?}"
    );
    assert!(
        opened
            .iter()
            .any(|(image, _, to)| *image == atlas && *to == ResourceState::DepthStencilWrite),
        "and the atlas's is the shadow pass taking it as a depth attachment: {opened:?}"
    );

    renderer.destroy(device);
    device.destroy_command_buffer(commands);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The import audit still refuses an engine site whose declaration is
/// wrong**, now that the shadow atlas's is read out of the same ledger it is
/// checked against.
///
/// That pair is deliberately circular and this test is what keeps it from
/// swallowing the guard whole: `shadow-atlas` and `shadow-placeholder` say
/// what [`imported_state`] just read, so [`InitialClaim::Tracked`] can only
/// ever find them agreeing — their safety comes from there being one answer
/// rather than from the check. Every *other* import in the frame declares a
/// constant, and `ssao-placeholder` is the one this drives a ledger entry
/// away from: uploaded into [`ResourceState::ShaderRead`] at build and
/// declared so on every frame, so a graph that leaves it somewhere else is a
/// declaration the next `compile` has to refuse.
#[test]
fn the_guard_still_catches_an_engine_import_that_lies() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let mut pool = crate::TransientPool::new();
    let imported = swapchain_image(device);
    let occlusion = renderer.ambient_occlusion_placeholder.image;

    // A graph of this test's own, which moves the renderer's occlusion
    // placeholder somewhere `add_passes` does not expect. Same image handle,
    // so the entry it leaves in the ledger is the one the next `compile`
    // reads for `ssao-placeholder`.
    let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
        label: Some("move the placeholder"),
        queue,
    });
    {
        let mut graph = crate::RenderGraph::new(queue);
        let moved = graph.import_image(
            "moved-placeholder",
            ImportedImage {
                image: occlusion,
                view: renderer.ambient_occlusion_placeholder.view,
                format: Format::Rgba8Unorm,
                extent: (1, 1),
                initial: ResourceState::ShaderRead,
                claim: InitialClaim::Tracked,
                final_state: ResourceState::TransferSrc,
            },
        );
        graph
            .add_copy_pass("read the placeholder")
            .use_image(moved, ResourceState::TransferSrc)
            .execute(|_| {});
        graph
            .compile(&pool)
            .expect("a legal frame")
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
    }
    let commands = encoder.finish().expect("recording succeeded");
    assert_eq!(
        pool.imported_image_use(occlusion),
        Some(ResourceState::TransferSrc),
        "the ledger has to have moved for the frame below to have anything to disagree with"
    );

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
    let refused = graph
        .compile(&pool)
        .expect_err("`ssao-placeholder` declares a constant the ledger no longer agrees with");
    let crate::GraphError::ImportStateMismatch {
        resource,
        declared,
        left,
    } = &refused
    else {
        panic!("the audit has to name the import it refused, not merely fail: {refused:?}");
    };
    assert_eq!(resource, "ssao-placeholder");
    assert_eq!(*declared, ResourceState::ShaderRead);
    assert_eq!(*left, ResourceState::TransferSrc);

    renderer.destroy(device);
    device.destroy_command_buffer(commands);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}
