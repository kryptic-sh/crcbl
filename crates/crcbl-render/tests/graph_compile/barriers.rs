//! Pass ordering, barriers, dynamic state, timers and subresource ranges.

use super::{EXTENT, Harness, scene_color, scene_depth};
use crcbl_hal::null::Command;
use crcbl_hal::{
    Format, ImageAspect, ImageSubresourceRange, ImageUsage, QuerySetHandle, QueueKind,
    ResourceState,
};
use crcbl_render::graph::{GraphBarriers, ImportedBuffer};
use crcbl_render::transient::{TransientBufferDesc, TransientImageDesc, TransientPool};

/// The frame `apps/sandbox` actually draws, compiled and recorded.
///
/// This is the P1 exit criterion "graph dump readable and correct for the
/// sandbox frame", turned into an assertion about the *stream* rather than about
/// the text.
#[test]
fn the_sandbox_frame_compiles_to_the_passes_and_barriers_it_should() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);

    let mut graph = harness.graph();
    let color = graph.create_image("scene-color", scene_color());
    let depth = graph.create_image("scene-depth", scene_depth());
    let swap = graph.import_image("swapchain", target);

    graph
        .add_render_pass("forward")
        .clear_color(color, [0.0; 4])
        .clear_depth(depth)
        .execute(|ctx| {
            ctx.encoder().draw(0..36, 0..1);
        });
    graph
        .add_render_pass("tonemap")
        .color(
            swap,
            crcbl_hal::LoadOp::DontCare,
            crcbl_hal::StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        )
        .read_image(color)
        .execute(|ctx| {
            ctx.encoder().draw(0..3, 0..1);
        });

    let compiled = graph.compile(&pool).expect("a legal frame");
    assert_eq!(compiled.passes().len(), 2);
    assert_eq!(compiled.passes()[0].label(), "forward");
    assert_eq!(compiled.passes()[1].label(), "tonemap");

    // Pass 0: two fresh transients, both from `Undefined`.
    let first = compiled.passes()[0].barriers();
    assert_eq!(first.images.len(), 2, "{first:?}");
    assert_eq!(first.images[0].from, ResourceState::Undefined);
    assert_eq!(first.images[0].to, ResourceState::ColorAttachment);
    assert_eq!(first.images[1].from, ResourceState::Undefined);
    assert_eq!(
        first.images[1].to,
        ResourceState::DepthStencilWrite,
        "a written depth attachment is a write state, not a read"
    );
    assert!(first.buffers.is_empty());

    // Pass 1: the swapchain image becomes a colour attachment, and the scene
    // target moves from being rendered into to being sampled. **That second
    // transition is the whole point of the graph** — it is the one a hand-written
    // frame forgets, and it is a layout change with a real hazard behind it.
    let second = compiled.passes()[1].barriers();
    assert_eq!(second.images.len(), 2, "{second:?}");
    assert_eq!(second.images[0].from, ResourceState::Undefined);
    assert_eq!(second.images[0].to, ResourceState::ColorAttachment);
    assert_eq!(second.images[1].from, ResourceState::ColorAttachment);
    assert_eq!(second.images[1].to, ResourceState::ShaderRead);

    // And the frame ends by returning the imported image to its owner's state,
    // which is the barrier `apps/sandbox` used to write by hand.
    let last = compiled.final_barriers();
    assert_eq!(last.images.len(), 1, "{last:?}");
    assert_eq!(last.images[0].from, ResourceState::ColorAttachment);
    assert_eq!(last.images[0].to, ResourceState::Present);

    // The two scene targets have different formats, so they cannot alias — and
    // the graph must not pretend otherwise.
    assert!(!compiled.images_alias(color, depth));
    assert_eq!(compiled.physical_image_count(), 2);

    let expected: Vec<GraphBarriers> = compiled
        .barrier_batches()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("execution succeeded");
    });

    // The recorded stream is exactly the compiled plan: three barrier calls, no
    // more and no fewer, each carrying what compilation said it would.
    let recorded = harness.recorded_barriers();
    assert_eq!(
        recorded.len(),
        expected.len(),
        "the backend saw {} barrier call(s) but compilation predicted {}",
        recorded.len(),
        expected.len()
    );
    for (index, (command, plan)) in recorded.iter().zip(&expected).enumerate() {
        let Command::Barrier {
            images,
            buffers,
            global,
        } = command
        else {
            unreachable!("filtered to barriers");
        };
        assert!(!global, "batch {index} used the sledgehammer");
        assert_eq!(images.len(), plan.images.len(), "batch {index}");
        assert_eq!(buffers.len(), plan.buffers.len(), "batch {index}");
        for (recorded, planned) in images.iter().zip(&plan.images) {
            assert_eq!(recorded.from, planned.from, "batch {index}");
            assert_eq!(recorded.to, planned.to, "batch {index}");
        }
    }

    assert_eq!(
        harness.recorder.pass_labels(),
        vec!["forward".to_string(), "tonemap".to_string()],
        "passes execute in declaration order"
    );
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// The graph's own dump, checked against the frame it describes.
///
/// Stage 2 §2.4's debug principle is that "the graph
/// must be able to explain itself", and its exit criteria require the dump to be
/// "readable and correct". Correct is the checkable half: every barrier in the
/// compiled plan appears in the text, with its states.
#[test]
fn the_dump_describes_every_pass_and_every_barrier() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);

    let mut graph = harness.graph();
    let color = graph.create_image("scene-color", scene_color());
    let depth = graph.create_image("scene-depth", scene_depth());
    let swap = graph.import_image("swapchain", target);
    graph
        .add_render_pass("forward")
        .clear_color(color, [0.0; 4])
        .clear_depth(depth)
        .execute(|_| {});
    graph
        .add_render_pass("tonemap")
        .color(
            swap,
            crcbl_hal::LoadOp::DontCare,
            crcbl_hal::StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        )
        .read_image(color)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    let dump = compiled.dump();
    eprintln!("{dump}");

    for expected in [
        "render graph: 2 pass(es)",
        "[0] render pass \"forward\"",
        "[1] render pass \"tonemap\"",
        "256x192",
        "scene-color",
        "scene-depth",
        "swapchain",
        "Undefined",
        "ColorAttachment",
        "DepthStencilWrite",
        "ShaderRead",
        "Present",
        "[final] barriers",
        "transient #0",
        "imported",
        "color[0]",
        "depth load=Clear",
    ] {
        assert!(
            dump.contains(expected),
            "the dump does not mention {expected:?}:\n{dump}"
        );
    }

    // Every barrier compilation computed must appear as a line, or the dump is
    // describing a different frame from the one that will run.
    let barrier_lines = dump.lines().filter(|line| line.contains(" -> ")).count();
    let planned: usize = compiled
        .barrier_batches()
        .iter()
        .map(|batch| batch.len())
        .sum();
    assert_eq!(
        barrier_lines, planned,
        "the dump shows {barrier_lines} transitions but the plan has {planned}:\n{dump}"
    );
}

/// Two consecutive passes that read the same resource in the same state need
/// **no** barrier between them — the seam's `needs_barrier` says so and the
/// graph must not emit one anyway.
#[test]
fn read_after_read_emits_nothing() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);

    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());
    let swap = graph.import_image("swapchain", target);

    graph
        .add_render_pass("write")
        .clear_color(color, [0.0; 4])
        .execute(|_| {});
    graph
        .add_render_pass("read-once")
        .color(
            swap,
            crcbl_hal::LoadOp::Clear,
            crcbl_hal::StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        )
        .read_image(color)
        .execute(|_| {});
    graph
        .add_render_pass("read-again")
        .color(
            swap,
            crcbl_hal::LoadOp::Load,
            crcbl_hal::StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        )
        .read_image(color)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    let third = compiled.passes()[2].barriers();
    assert!(
        !third.images.iter().any(|barrier| barrier.image == color),
        "a second read of an already-readable resource needs no barrier: {third:?}"
    );
    // The swapchain image *does* still get one: two passes writing the same
    // colour attachment is a write-after-write hazard, however unchanged its
    // layout. That is `ResourceState::needs_barrier`'s rule, not the graph
    // inventing work, and conflating the two cases is how a read-after-read
    // optimisation quietly deletes a real dependency.
    assert_eq!(
        third
            .images
            .iter()
            .filter(|barrier| barrier.image == swap)
            .count(),
        1,
        "{third:?}"
    );

    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    assert_eq!(
        harness.recorded_barriers().len(),
        4,
        "one per pass plus the final present transition — never an empty call"
    );
    pool.destroy(harness.device.as_ref());
}

/// A read-only depth attachment is `DepthStencilRead`, not `…Write` — the
/// difference between a prepass consumer and a pass that clobbers it.
#[test]
fn a_read_only_depth_attachment_uses_the_read_state() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let color = graph.create_image("color", scene_color());
    let depth = graph.create_image("depth", scene_depth());

    graph
        .add_render_pass("prepass")
        .clear_color(color, [0.0; 4])
        .depth(
            depth,
            crcbl_hal::LoadOp::Clear,
            crcbl_hal::StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        )
        .execute(|_| {});
    graph
        .add_render_pass("shade")
        .color(
            color,
            crcbl_hal::LoadOp::Load,
            crcbl_hal::StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        )
        .depth_read(depth)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    let second = compiled.passes()[1].barriers();
    let depth_barrier = second
        .images
        .iter()
        .find(|barrier| barrier.to == ResourceState::DepthStencilRead)
        .expect("the depth attachment must transition to the read state");
    assert_eq!(depth_barrier.from, ResourceState::DepthStencilWrite);
}

/// Two read-only depth passes in a row need no barrier between them.
///
/// "Read-only" describes the depth *test* and the store as well: no backend
/// writes an attachment in that state — `crcbl-vk` ends the pass with
/// `VK_ATTACHMENT_STORE_OP_NONE` — so the second pass reads what the first
/// read and `ResourceState::needs_barrier` sees read→read in one layout. The
/// transition out of the prepass is a different question and is still emitted.
#[test]
fn back_to_back_read_only_depth_passes_need_no_barrier() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let color = graph.create_image("color", scene_color());
    let depth = graph.create_image("depth", scene_depth());

    graph
        .add_render_pass("prepass")
        .clear_color(color, [0.0; 4])
        .depth(
            depth,
            crcbl_hal::LoadOp::Clear,
            crcbl_hal::StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        )
        .execute(|_| {});
    for pass in ["grid", "overlay"] {
        graph
            .add_render_pass(pass)
            .color(
                color,
                crcbl_hal::LoadOp::Load,
                crcbl_hal::StoreOp::Store,
                crcbl_hal::ClearValue::default(),
            )
            .depth_read(depth)
            .execute(|_| {});
    }

    let compiled = graph.compile(&pool).expect("a legal frame");
    let first_read = compiled.passes()[1].barriers();
    let depth_barrier = first_read
        .images
        .iter()
        .find(|barrier| barrier.to == ResourceState::DepthStencilRead)
        .expect("the prepass wrote depth, so the first reader is ordered against it");
    assert_eq!(depth_barrier.from, ResourceState::DepthStencilWrite);

    let second_read = compiled.passes()[2].barriers();
    assert!(
        second_read
            .images
            .iter()
            .all(|barrier| barrier.to != ResourceState::DepthStencilRead),
        "read→read in one layout: the second depth-test-only pass needs no barrier"
    );
}

/// Buffers are tracked exactly as images are, including the imported final
/// state — which is what a P7 indirect-argument buffer will depend on.
#[test]
fn buffers_transition_and_return_to_their_final_state() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);
    let uniform = harness
        .device
        .create_buffer(&crcbl_hal::BufferDesc {
            label: Some("camera"),
            size: 256,
            usage: crcbl_hal::BufferUsage::UNIFORM,
            memory: crcbl_hal::MemoryLocation::HostUpload,
        })
        .expect("a buffer");

    let mut graph = harness.graph();
    let swap = graph.import_image("swapchain", target);
    let camera = graph.import_buffer(
        "camera",
        ImportedBuffer {
            buffer: uniform,
            initial: ResourceState::HostRead,
            final_state: ResourceState::HostRead,
        },
    );
    let scratch = graph.create_buffer("cull-args", TransientBufferDesc::storage(4096));

    graph
        .add_compute_pass("cull")
        .use_buffer(scratch, ResourceState::ShaderWrite)
        .read_buffer(camera)
        .execute(|ctx| {
            ctx.encoder().dispatch(1, 1, 1);
        });
    graph
        .add_render_pass("draw")
        .clear_color(swap, [0.0; 4])
        .use_buffer(scratch, ResourceState::IndirectArgument)
        .read_buffer(camera)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");

    // The single most important barrier in a GPU-driven frame, per the seam's
    // own docs: the culling output reaching `IndirectArgument` before the draws
    // that read it.
    let draw = compiled.passes()[1].barriers();
    let args = draw
        .buffers
        .iter()
        .find(|barrier| barrier.to == ResourceState::IndirectArgument)
        .expect("the compute output must be made readable as indirect arguments");
    assert_eq!(args.from, ResourceState::ShaderWrite);

    // The camera buffer was read in both passes in the same state, so exactly
    // one transition happened — into `ShaderRead` at the first pass.
    let cull = compiled.passes()[0].barriers();
    assert_eq!(
        cull.buffers
            .iter()
            .filter(|barrier| barrier.to == ResourceState::ShaderRead)
            .count(),
        1
    );
    assert!(
        !draw
            .buffers
            .iter()
            .any(|barrier| barrier.to == ResourceState::ShaderRead),
        "a second read in the same state needs no barrier: {draw:?}"
    );

    // And it goes home: the CPU maps it again next frame.
    let last = compiled.final_barriers();
    assert!(
        last.buffers
            .iter()
            .any(|barrier| barrier.to == ResourceState::HostRead),
        "an imported buffer must be returned to its owner's state: {last:?}"
    );

    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    // A compute pass and a render pass, correctly nested and correctly scoped —
    // the null backend records a validation error if either is wrong.
    harness.recorder.assert_valid();
    assert_eq!(
        harness.recorder.pass_labels(),
        vec!["cull".to_string(), "draw".to_string()]
    );
    pool.destroy(harness.device.as_ref());
    harness.device.destroy_buffer(uniform);
}

/// The barrier model represents queue-family acquire/release from the start,
/// which stage 2's corrections require so a dedicated
/// transfer queue is additive later rather than a rewrite.
///
/// Nothing in the MVP uses a second queue. This test does, to prove the model
/// can express it.
#[test]
fn a_resource_crossing_queues_gets_an_ownership_transfer() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let transfer = harness
        .device
        .queue(QueueKind::Transfer)
        .expect("the tier A null adapter models a transfer queue");
    assert_ne!(transfer, harness.queue);

    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());

    graph
        .add_render_pass("draw")
        .clear_color(color, [0.0; 4])
        .execute(|_| {});
    graph
        .add_compute_pass("readback")
        .on_queue(transfer)
        .use_image(color, ResourceState::TransferSrc)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    let second = compiled.passes()[1].barriers();
    let barrier = second.images[0];
    assert_eq!(barrier.from, ResourceState::ColorAttachment);
    assert_eq!(barrier.to, ResourceState::TransferSrc);
    let ownership = barrier
        .queue_transfer
        .expect("crossing queue families is an ownership transfer, not a plain transition");
    assert_eq!(ownership.from, harness.queue);
    assert_eq!(ownership.to, transfer);

    // A transfer is **two** barriers with identical fields — a release on the
    // source queue and an acquire on the destination, per `QueueTransfer`'s own
    // docs. Emitting only the acquire leaves the source queue never releasing,
    // which is the half that makes the destination's read legal at all. The
    // release belongs after the last pass on the source queue.
    let release = compiled.passes()[0].release_barriers();
    assert_eq!(
        release.images.len(),
        1,
        "the source queue must release what the destination acquires: {release:?}"
    );
    assert_eq!(
        release.images[0], barrier,
        "both halves carry the same fields"
    );
    assert!(compiled.passes()[1].release_barriers().is_empty());

    assert!(compiled.dump().contains("queue "), "{}", compiled.dump());
    assert!(
        compiled.dump().contains("release"),
        "the dump must show both halves: {}",
        compiled.dump()
    );
}

/// The pass body really does run inside the pass scope, with a viewport and
/// scissor already set to the render area — so a body is a bind and a draw
/// rather than four lines of boilerplate every pass repeats.
#[test]
fn the_graph_opens_the_pass_and_sets_the_dynamic_state() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());
    graph
        .add_render_pass("forward")
        .clear_color(color, [0.0; 4])
        .execute(|ctx| {
            assert_eq!(ctx.render_area().width, EXTENT.0);
            assert_eq!(ctx.render_area().height, EXTENT.1);
            ctx.encoder().draw(0..3, 0..1);
        });

    let compiled = graph.compile(&pool).expect("a legal frame");
    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });

    assert_eq!(
        harness.recorder.command_names(),
        vec![
            "Barrier",
            "BeginRenderPass",
            "SetViewport",
            "SetScissor",
            "Draw",
            "EndRenderPass",
        ]
    );
    let viewport = harness
        .recorder
        .commands()
        .into_iter()
        .find_map(|command| match command {
            Command::SetViewport(viewport) => Some(viewport),
            _ => None,
        })
        .expect("the graph sets one");
    assert_eq!(viewport.width, EXTENT.0 as f32);
    assert_eq!(viewport.height, EXTENT.1 as f32);
    // Reversed-Z lives in the projection matrix, never in the viewport range.
    assert_eq!(viewport.depth_min, 0.0);
    assert_eq!(viewport.depth_max, 1.0);
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// Per-pass GPU timers name their two queries **in the pass descriptor**, which
/// is the only place the seam takes a timestamp.
///
/// The observable is the pair each pass carries, not merely that something was
/// recorded: a graph that handed every pass the same pair would record the same
/// command names and report one pass's duration for all of them. So the pairs
/// are read back off the recorded stream and asserted to be consecutive and
/// disjoint, in pass order.
#[test]
fn timers_name_their_two_queries_in_each_passs_descriptor() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let mut timers = crcbl_render::PassTimers::new(harness.device.as_ref(), 2, 8)
        .expect("the tier A null adapter has timestamp queries");

    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());
    graph
        .add_render_pass("forward")
        .clear_color(color, [0.0; 4])
        .execute(|_| {});
    graph
        .add_compute_pass("post")
        .use_image(color, ResourceState::ShaderReadWrite)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    harness.record(|encoder| {
        compiled
            .execute(
                harness.device.as_ref(),
                &mut pool,
                encoder,
                Some(&mut timers),
            )
            .expect("executed");
    });

    let names = harness.recorder.command_names();
    assert_eq!(
        names,
        vec![
            "ResetQuerySet",
            "Barrier",
            "BeginRenderPass",
            "SetViewport",
            "SetScissor",
            "EndRenderPass",
            "Barrier",
            "BeginComputePass",
            "EndComputePass",
        ],
        "the reset is the only query command left: a timestamp is a field on the \
         pass descriptor, not a call around it"
    );
    let pairs: Vec<(u32, u32)> = harness
        .recorder
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::BeginRenderPass {
                timestamp_writes, ..
            }
            | Command::BeginComputePass {
                timestamp_writes, ..
            } => Some(timestamp_writes),
            _ => None,
        })
        .map(|writes| {
            let writes = writes.expect("every pass of this frame is timed");
            (writes.beginning_of_pass, writes.end_of_pass)
        })
        .collect();
    assert_eq!(
        pairs,
        vec![(0, 1), (2, 3)],
        "each pass gets its own consecutive pair, in the order the graph runs them"
    );
    // Which the null backend agrees with, or it would have recorded a violation.
    harness.recorder.assert_valid();

    timers.destroy(harness.device.as_ref());
    pool.destroy(harness.device.as_ref());
}

/// Counting timers also name a statistics query in each pass's descriptor —
/// the pass's own index, in a set of their own — and reset that set a frame
/// ahead, in the frame before the one that counts into it.
///
/// Read off the second frame's recorded stream, so a graph that gave every
/// pass the same query, counted into the timestamp set, or reset the set it is
/// counting into in the same frame (which loses counts on AMD's Vulkan driver;
/// see `crcbl_frame::timing`) is red here.
#[test]
fn counting_timers_name_one_statistics_query_per_pass() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let mut timers = crcbl_render::PassTimers::counting(harness.device.as_ref(), 2, 8)
        .expect("the tier A null adapter has timestamp queries");

    for _ in 0..2 {
        harness.recorder.clear();
        let mut graph = harness.graph();
        let color = graph.create_image("scene", scene_color());
        graph
            .add_render_pass("forward")
            .clear_color(color, [0.0; 4])
            .execute(|_| {});
        graph
            .add_compute_pass("post")
            .use_image(color, ResourceState::ShaderReadWrite)
            .execute(|_| {});
        let compiled = graph.compile(&pool).expect("a legal frame");
        harness.record(|encoder| {
            compiled
                .execute(
                    harness.device.as_ref(),
                    &mut pool,
                    encoder,
                    Some(&mut timers),
                )
                .expect("executed");
        });
    }

    let commands = harness.recorder.commands();
    let resets: Vec<QuerySetHandle> = commands
        .iter()
        .filter_map(|command| match command {
            Command::ResetQuerySet { set, .. } => Some(*set),
            _ => None,
        })
        .collect();
    let writes: Vec<_> = commands
        .into_iter()
        .filter_map(|command| match command {
            Command::BeginRenderPass {
                timestamp_writes,
                statistics_writes,
                ..
            }
            | Command::BeginComputePass {
                timestamp_writes,
                statistics_writes,
                ..
            } => Some((
                timestamp_writes.expect("every pass is timed"),
                statistics_writes.expect("every timed pass is counted"),
            )),
            _ => None,
        })
        .collect();
    let queries: Vec<u32> = writes.iter().map(|(_, counted)| counted.query).collect();
    assert_eq!(queries, [0, 1], "each pass is counted into its own query");
    let (timed, counted) = (writes[0].0.set, writes[0].1.set);
    for (timestamps, statistics) in &writes {
        assert_eq!(
            (timestamps.set, statistics.set),
            (timed, counted),
            "one set of each per frame"
        );
    }
    assert_ne!(timed, counted, "the counts have a set of their own");
    assert_eq!(
        resets.len(),
        2,
        "a frame resets its timestamps and the next frame's statistics: {resets:?}"
    );
    assert_eq!(
        resets[0], timed,
        "the timestamps are reset where they are written"
    );
    assert!(
        resets[1] != counted && resets[1] != timed,
        "the statistics reset is the next slot's, a frame ahead: {resets:?}"
    );
    harness.recorder.assert_valid();

    timers.destroy(harness.device.as_ref());
    pool.destroy(harness.device.as_ref());
}

/// Declaration order is execution order, with no sorting and no surprises —
/// which is the whole of stage 2's "no reordering".
#[test]
fn passes_run_in_the_order_they_were_declared() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());

    // Deliberately declared so a topological sort would have latitude: pass
    // "second" depends on nothing "first" produces.
    let names = ["zulu", "alpha", "mike"];
    for (index, name) in names.iter().enumerate() {
        let load = if index == 0 {
            crcbl_hal::LoadOp::Clear
        } else {
            crcbl_hal::LoadOp::Load
        };
        graph
            .add_render_pass(*name)
            .color(
                color,
                load,
                crcbl_hal::StoreOp::Store,
                crcbl_hal::ClearValue::default(),
            )
            .execute(|_| {});
    }

    let compiled = graph.compile(&pool).expect("a legal frame");
    let order: Vec<&str> = compiled.passes().iter().map(|pass| pass.label()).collect();
    assert_eq!(order, names);

    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    assert_eq!(
        harness.recorder.pass_labels(),
        names.iter().map(ToString::to_string).collect::<Vec<_>>()
    );
    // Successive writes to the same attachment are still hazards, so each of
    // the later two gets its own barrier.
    assert_eq!(harness.recorded_barriers().len(), 3);
    pool.destroy(harness.device.as_ref());
}

// --- sub-resource range reaches barriers ------------------------------------

/// `read_subresource` and `use_subresource` propagate their declared range
/// into the barrier, so a pass that only touches mip 2 emits a barrier
/// scoped to just mip 2 — not the whole image.
#[test]
fn subresource_range_reaches_the_barrier() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();

    let mut graph = harness.graph();
    let image = graph.create_image(
        "mip-chain",
        TransientImageDesc {
            format: Format::Rgba16Float,
            usage: ImageUsage::STORAGE | ImageUsage::COLOR_ATTACHMENT | ImageUsage::SAMPLED,
            extent: EXTENT,
            samples: 1,
            // Two levels, because the passes below address both. The pool used
            // to create every transient with one level regardless, so this
            // graph barriered a level the image did not have.
            mip_levels: 2,
        },
    );

    // Pass 1: write mip 0 as `ShaderReadWrite` (storage-image write).
    graph
        .add_compute_pass("write-mip0")
        .use_subresource(
            image,
            ResourceState::ShaderReadWrite,
            ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 0,
                mip_count: 1,
                base_layer: 0,
                layer_count: u32::MAX,
            },
        )
        .execute(|_| {});

    // Pass 2: write mip 1.
    graph
        .add_compute_pass("write-mip1")
        .use_subresource(
            image,
            ResourceState::ShaderReadWrite,
            ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 1,
                mip_count: 1,
                base_layer: 0,
                layer_count: u32::MAX,
            },
        )
        .execute(|_| {});

    // Pass 3: read whole image (default range = whole-image, `None`).
    graph
        .add_compute_pass("read-all")
        .read_image(image)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");

    // Pass 1: one barrier, from `Undefined` on the declared range.
    let b0 = compiled.passes()[0].barriers();
    assert_eq!(b0.images.len(), 1);
    assert_eq!(b0.images[0].from, ResourceState::Undefined);
    assert_eq!(b0.images[0].to, ResourceState::ShaderReadWrite);
    let r0 = b0.images[0]
        .range
        .expect("pass 1 declares a subresource range");
    assert_eq!(r0.base_mip, 0);
    assert_eq!(r0.mip_count, 1);

    // Pass 2: mip 1 has never been touched, so its barrier leaves `Undefined`.
    // State is tracked per subresource: naming mip 0's `ShaderReadWrite` here —
    // which is what a whole-image tracker did — would be a barrier whose source
    // scope this subresource was never in, and a driver may treat one of those
    // as covering nothing.
    let b1 = compiled.passes()[1].barriers();
    assert_eq!(b1.images.len(), 1);
    assert_eq!(b1.images[0].from, ResourceState::Undefined);
    assert_eq!(b1.images[0].to, ResourceState::ShaderReadWrite);
    let r1 = b1.images[0]
        .range
        .expect("pass 2 declares a subresource range");
    assert_eq!(r1.base_mip, 1);
    assert_eq!(r1.mip_count, 1);

    // Pass 3: both levels are now in the same state, so the whole-image read
    // collapses to one barrier and `read_image` leaves range as `None` —
    // resolved to whole-image at execute time.
    let b2 = compiled.passes()[2].barriers();
    assert_eq!(b2.images.len(), 1);
    assert_eq!(b2.images[0].from, ResourceState::ShaderReadWrite);
    assert_eq!(b2.images[0].to, ResourceState::ShaderRead);
    assert!(
        b2.images[0].range.is_none(),
        "read_image uses whole-image range (None)"
    );

    pool.destroy(harness.device.as_ref());
}

/// The other half of per-subresource tracking: when the levels of one image are
/// in *different* states, a whole-image access cannot be one barrier, because a
/// barrier carries one `from`. It has to be one per state.
#[test]
fn a_whole_image_access_over_mixed_states_emits_a_barrier_per_state() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();

    let mut graph = harness.graph();
    let image = graph.create_image(
        "mip-chain",
        TransientImageDesc {
            format: Format::Rgba16Float,
            usage: ImageUsage::STORAGE | ImageUsage::COLOR_ATTACHMENT | ImageUsage::SAMPLED,
            extent: EXTENT,
            samples: 1,
            mip_levels: 3,
        },
    );

    // Only mip 0 is written; mips 1 and 2 stay `Undefined`.
    graph
        .add_compute_pass("write-mip0")
        .use_subresource(
            image,
            ResourceState::ShaderReadWrite,
            ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 0,
                mip_count: 1,
                base_layer: 0,
                layer_count: u32::MAX,
            },
        )
        .execute(|_| {});
    graph
        .add_compute_pass("read-all")
        .read_image(image)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    let barriers = compiled.passes()[1].barriers();
    assert_eq!(
        barriers.images.len(),
        2,
        "one barrier per source state: {barriers:?}"
    );
    let written = barriers
        .images
        .iter()
        .find(|barrier| barrier.from == ResourceState::ShaderReadWrite)
        .expect("mip 0 was written");
    assert_eq!(written.range.expect("scoped").base_mip, 0);
    assert_eq!(written.range.expect("scoped").mip_count, 1);
    let untouched = barriers
        .images
        .iter()
        .find(|barrier| barrier.from == ResourceState::Undefined)
        .expect("mips 1 and 2 were never written");
    assert_eq!(untouched.range.expect("scoped").base_mip, 1);
    assert_eq!(untouched.range.expect("scoped").mip_count, 2);

    pool.destroy(harness.device.as_ref());
}
