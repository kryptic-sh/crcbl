//! Transient pool persistence across frames, aliasing and leak checks.

use super::{Harness, scene_color, scene_depth};
use crcbl_hal::null::{Command, ObjectKind};
use crcbl_hal::{Format, ResourceState};
use crcbl_render::graph::{GraphBarriers, ImageId, ImportedImage};
use crcbl_render::transient::{TransientBufferDesc, TransientPool};

/// Builds the sandbox frame — forward into an HDR target plus depth, then
/// tonemap into an imported target — against `pool`, and returns what compiled.
///
/// A helper rather than three copies, because the cross-frame tests below are
/// only interesting if the *second* frame is the same frame as the first.
fn sandbox_frame<'a>(
    harness: &Harness,
    pool: &TransientPool,
    target: ImportedImage,
) -> (crcbl_render::CompiledGraph<'a>, ImageId) {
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
    (graph.compile(pool).expect("a legal frame"), swap)
}

/// **The second frame is barriered against the first, not against nothing.**
///
/// A transient is transient in the graph, not in the pool: the second frame gets
/// the same `VkImage` back, while the first frame's writes to it may still be in
/// flight — the frame loop keeps two submissions going and nothing in between
/// them says "wait". So the first barrier the second frame emits against a
/// pooled resource is the *only* thing that can order the two, and a barrier out
/// of [`ResourceState::Undefined`] cannot: on Vulkan it expands to
/// `srcStageMask = NONE, srcAccessMask = NONE`, which is a write-after-write
/// hazard with `write_barriers: 0` and a picture that depends on the driver.
///
/// This is the regression test for exactly that. It needs no GPU, no ICD and no
/// validation layer — which is the point: the bug it covers was found by a
/// driver on one CI leg, and finding it that way is luck.
#[test]
fn a_second_frame_barriers_against_what_the_first_one_left() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);

    // Frame one, through a pool that has never been used. Nothing has written
    // these images, so `Undefined` is the truth and not an omission.
    let (first, _) = sandbox_frame(&harness, &pool, target);
    let opening = first.passes()[0].barriers();
    assert_eq!(opening.images[0].from, ResourceState::Undefined);
    assert_eq!(opening.images[1].from, ResourceState::Undefined);
    harness.record(|encoder| {
        first
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    assert_eq!(pool.image_count(), 2, "one colour target, one depth target");

    // Frame two, through the same pool. Same declarations, different barriers —
    // because the resources are not in the same place they were.
    let (second, swap) = sandbox_frame(&harness, &pool, target);
    let opening = second.passes()[0].barriers();
    assert_eq!(opening.images.len(), 2, "{opening:?}");

    // The colour target: the previous frame's tonemap sampled it last, so this
    // frame's colour writes have to be ordered after that read.
    assert_eq!(
        (opening.images[0].from, opening.images[0].to),
        (ResourceState::ShaderRead, ResourceState::ColorAttachment),
        "the scene target's first barrier must cover the previous frame's read \
         of it, or this frame overwrites pixels the last one is still sampling"
    );

    // The depth target: the previous frame's forward pass wrote it and nothing
    // read it afterwards, so this is the write-after-write the driver caught.
    assert_eq!(
        (opening.images[1].from, opening.images[1].to),
        (
            ResourceState::DepthStencilWrite,
            ResourceState::DepthStencilWrite
        ),
        "the depth target's first barrier must cover the previous frame's depth \
         writes; `Undefined` here is `srcStageMask = NONE` and covers nothing"
    );

    // Said once more as a property rather than as two cases, so a third
    // transient added to the frame cannot quietly reintroduce the hole. The
    // imported target is exempt and stays exempt: its owner declares
    // `Undefined`, and for an acquired swapchain image that is correct — the
    // acquire semaphore carries the ordering the barrier does not.
    for batch in second.barrier_batches() {
        for barrier in &batch.images {
            assert!(
                barrier.from != ResourceState::Undefined || barrier.image == swap,
                "a pooled resource the graph has already used cannot re-enter a \
                 frame as `Undefined`: {barrier:?}"
            );
        }
    }

    // And the backend really sees it, rather than the plan merely saying so.
    let expected: Vec<GraphBarriers> = second.barrier_batches().into_iter().cloned().collect();
    harness.recorder.clear();
    harness.record(|encoder| {
        second
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    assert_eq!(
        pool.image_count(),
        2,
        "a steady-state frame reuses; if it allocated, the states above would be \
         describing images this frame never touched"
    );
    let recorded = harness.recorded_barriers();
    assert_eq!(recorded.len(), expected.len());
    for (index, (command, plan)) in recorded.iter().zip(&expected).enumerate() {
        let Command::Barrier { images, .. } = command else {
            unreachable!("filtered to barriers");
        };
        for (recorded, planned) in images.iter().zip(&plan.images) {
            assert_eq!(recorded.from, planned.from, "batch {index}");
            assert_eq!(recorded.to, planned.to, "batch {index}");
        }
    }
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// A frame that is compiled and then dropped must not move the pool on.
///
/// The handover happens in `execute`, after the commands exist, precisely so a
/// graph that was compiled speculatively — or that failed before it ran — cannot
/// leave the next frame ordering itself against writes the GPU never performed.
/// That direction of the mistake is the dangerous one: it produces barriers that
/// *look* right and synchronise nothing.
#[test]
fn compiling_a_frame_that_never_runs_leaves_the_pool_where_it_was() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);

    let (executed, _) = sandbox_frame(&harness, &pool, target);
    harness.record(|encoder| {
        executed
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });

    // Compiled, inspected, dropped.
    let (after_a_dropped_frame, _) = sandbox_frame(&harness, &pool, target);
    let dropped_opening = after_a_dropped_frame.passes()[0].barriers().clone();
    drop(after_a_dropped_frame);

    // The next frame that *does* run sees exactly what the dropped one saw.
    let (next, _) = sandbox_frame(&harness, &pool, target);
    assert_eq!(
        next.passes()[0].barriers(),
        &dropped_opening,
        "a compiled-and-dropped frame moved the pool's idea of where its \
         resources are"
    );
    harness.record(|encoder| {
        next.execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    pool.destroy(harness.device.as_ref());
}

/// A resize gives the pool a resource it has never seen, and the graph must say
/// `Undefined` for it rather than inherit the old size's history.
///
/// The description is the pool's key, so a new extent is a new resource with no
/// past — and carrying a state across that boundary would name a layout the new
/// image is not in, which is a validation error rather than a wrong picture.
#[test]
fn a_resize_starts_the_new_targets_from_undefined_again() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);

    let (first, _) = sandbox_frame(&harness, &pool, target);
    harness.record(|encoder| {
        first
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });

    let mut graph = harness.graph();
    let color = graph.create_image(
        "scene-color",
        crcbl_render::targets::scene_color((320, 200)), // A different size.
    );
    graph
        .add_render_pass("forward")
        .clear_color(color, [0.0; 4])
        .execute(|_| {});
    let resized = graph.compile(&pool).expect("a legal frame");
    assert_eq!(
        resized.passes()[0].barriers().images[0].from,
        ResourceState::Undefined,
        "a target the pool has never handed out has no history to carry"
    );

    harness.record(|encoder| {
        resized
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// Transient **buffers** carry across frames on the same rule as images.
///
/// A pooled scratch buffer is the same `VkBuffer` next frame, so a frame that
/// opens by writing it has to be ordered after the previous frame's writes. It
/// has no layout, which is exactly why it is worth its own test: the image case
/// would still look right in a capture from the layout alone, and this one would
/// not look like anything at all until it produced wrong numbers.
#[test]
fn a_transient_buffers_state_carries_across_frames_too() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();

    let frame = |pool: &TransientPool| {
        let mut graph = harness.graph();
        let scratch = graph.create_buffer("cull-args", TransientBufferDesc::storage(4096));
        graph
            .add_compute_pass("cull")
            .use_buffer(scratch, ResourceState::ShaderWrite)
            .execute(|ctx| {
                ctx.encoder().dispatch(1, 1, 1);
            });
        graph.compile(pool).expect("a legal frame")
    };

    let first = frame(&pool);
    assert_eq!(
        first.passes()[0].barriers().buffers[0].from,
        ResourceState::Undefined,
        "nothing has written this buffer yet"
    );
    harness.record(|encoder| {
        first
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });

    let second = frame(&pool);
    assert_eq!(
        (
            second.passes()[0].barriers().buffers[0].from,
            second.passes()[0].barriers().buffers[0].to
        ),
        (ResourceState::ShaderWrite, ResourceState::ShaderWrite),
        "the second frame's writes must be ordered after the first frame's"
    );
    harness.record(|encoder| {
        second
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    assert_eq!(pool.buffer_count(), 1, "one buffer, reused");
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// Two transients whose lifetimes do not overlap share one physical image, and
/// the hand-over between them is a **real** barrier rather than a re-acquire
/// from `Undefined`.
#[test]
fn non_overlapping_transients_alias_onto_one_physical_image() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let target = harness.target(Format::Bgra8UnormSrgb);

    let mut graph = harness.graph();
    let first = graph.create_image("blur-a", scene_color());
    let second = graph.create_image("blur-b", scene_color());
    let swap = graph.import_image("swapchain", target);

    // `blur-a` dies at pass 0; `blur-b` is born at pass 1.
    graph
        .add_render_pass("write-a")
        .clear_color(first, [0.0; 4])
        .execute(|_| {});
    graph
        .add_render_pass("write-b")
        .clear_color(second, [0.0; 4])
        .execute(|_| {});
    graph
        .add_render_pass("present")
        .color(
            swap,
            crcbl_hal::LoadOp::DontCare,
            crcbl_hal::StoreOp::Store,
            crcbl_hal::ClearValue::default(),
        )
        .read_image(second)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    assert!(
        compiled.images_alias(first, second),
        "identical descriptions with disjoint lifetimes must share one image"
    );
    assert_eq!(
        compiled.physical_image_count(),
        1,
        "two transients packed onto one physical image"
    );

    // `blur-b` takes the slot from `blur-a`, and its first barrier names what
    // `blur-a` left it in — **not** `Undefined`.
    //
    // `Undefined` would read as the cheaper answer: the pixels in the slot are
    // `blur-a`'s and `blur-b` does not want them, so discard. But aliasing here
    // means *one `VkImage`*, not two images over one allocation — there is no
    // layout to change and nothing to decompress, so the discard buys nothing —
    // and `Undefined` on this seam is not only "discard", it is
    // `srcStageMask = NONE, srcAccessMask = NONE`. It would throw away the only
    // thing this barrier is for: ordering `blur-b`'s colour writes after
    // `blur-a`'s. Two passes writing one image with no dependency between them
    // is a write-after-write hazard whichever names they were declared under.
    let reuse = compiled.passes()[1].barriers();
    assert_eq!(reuse.images.len(), 1);
    assert_eq!(
        reuse.images[0].from,
        ResourceState::ColorAttachment,
        "the slot's incoming barrier must carry a source scope covering the \
         writes the outgoing resource made to the same image"
    );
    assert_eq!(reuse.images[0].to, ResourceState::ColorAttachment);

    assert!(compiled.dump().contains("aliasing saved 1 physical image"));

    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("executed");
    });
    // One physical image, so the pool created exactly one.
    assert_eq!(pool.image_count(), 1);
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
}

/// Overlapping lifetimes must **not** alias, however identical the descriptions
/// — that is the difference between an optimisation and a bug.
#[test]
fn overlapping_transients_do_not_alias() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let first = graph.create_image("a", scene_color());
    let second = graph.create_image("b", scene_color());

    graph
        .add_render_pass("write-both")
        .clear_color(first, [0.0; 4])
        .clear_color(second, [0.0; 4])
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    assert!(!compiled.images_alias(first, second));
    assert_eq!(compiled.physical_image_count(), 2);
    assert!(!compiled.dump().contains("aliasing saved"));
}

/// A transient that is written, read, and then written again by a *third*
/// resource is the interesting aliasing case: the middle read extends the first
/// resource's lifetime, so the third cannot take its slot until after it.
#[test]
fn a_read_extends_a_transients_lifetime_and_delays_reuse() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let first = graph.create_image("a", scene_color());
    let second = graph.create_image("b", scene_color());

    graph
        .add_render_pass("write-a")
        .clear_color(first, [0.0; 4])
        .execute(|_| {});
    graph
        .add_render_pass("write-b-read-a")
        .clear_color(second, [0.0; 4])
        .read_image(first)
        .execute(|_| {});

    let compiled = graph.compile(&pool).expect("a legal frame");
    assert!(
        !compiled.images_alias(first, second),
        "`b` is written while `a` is still being read; sharing would corrupt both"
    );
    assert_eq!(compiled.physical_image_count(), 2);
}

/// Executing a graph must leave the backend holding exactly what it held before,
/// plus the pool's own resources — and destroying the pool must return it to
/// where it started.
#[test]
fn a_frame_leaks_nothing() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let before = harness.recorder.total_live_objects();

    for frame in 0..8 {
        let mut graph = harness.graph();
        let color = graph.create_image("scene", scene_color());
        let depth = graph.create_image("depth", scene_depth());
        graph
            .add_render_pass("forward")
            .clear_color(color, [0.0; 4])
            .clear_depth(depth)
            .execute(|_| {});
        let compiled = graph.compile(&pool).expect("a legal frame");
        harness.record(|encoder| {
            compiled
                .execute(harness.device.as_ref(), &mut pool, encoder, None)
                .expect("executed");
        });
        pool.retire_unused(harness.device.as_ref());
        assert_eq!(
            pool.image_count(),
            2,
            "frame {frame}: a steady-state frame must reuse its transients"
        );
    }

    // Two images and two views live in the pool; nothing else accumulated.
    assert_eq!(
        harness.recorder.live_objects(ObjectKind::Image),
        2,
        "the pool holds one image per transient, and no frame added another"
    );
    assert_eq!(harness.recorder.live_objects(ObjectKind::CommandBuffer), 0);
    pool.destroy(harness.device.as_ref());
    assert_eq!(harness.recorder.total_live_objects(), before);
    harness.recorder.assert_valid();
}
