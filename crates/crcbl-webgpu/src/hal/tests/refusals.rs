//! Unsupported capability, unwired op, and timeline semaphore refusal tests.

use crcbl_core::Handle;
use crcbl_hal::{CommandEncoderDesc, Device, HalError, QueueKind};

use super::*;

// ── (f) an unwired op fails loudly at finish ───────────────────────────────

#[test]
fn finish_fails_loudly_after_recording_an_unwired_op() {
    let (_channel, device) = device_on_fresh_channel();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });

    // `draw_mesh_tasks` has no stream command and never will — WebGPU has no
    // mesh stage — so recording it must make finish refuse rather than replay a
    // command buffer missing the draw.
    encoder.draw_mesh_tasks(1, 1, 1);
    let Err(HalError::Unsupported { what, .. }) = encoder.finish() else {
        panic!("finish must refuse a recorded unwired op");
    };
    assert!(
        what.contains("mesh"),
        "the error names what is missing: {what}"
    );
}

// ── refusals of needed-but-unwired Device methods ──────────────────────────

#[test]
fn needed_but_unwired_device_methods_refuse_loudly() {
    let (_channel, device) = device_on_fresh_channel();
    assert!(
        matches!(
            device.query_results(
                Handle::from_bits((1 << 32) | 2).expect("a real handle"),
                0,
                &mut [0u64; 1],
            ),
            Err(HalError::InvalidHandle { .. })
        ),
        "a set this device never created names no pool, whatever the browser would say"
    );
    assert!(
        matches!(
            device.create_mesh_pipeline(&mesh_pipeline_desc()),
            Err(HalError::Unsupported { .. })
        ),
        "a mesh pipeline is legitimately refused: WebGPU has no mesh stage"
    );
}

/// **Every capability this backend declares unsupported is refused by the call
/// that names it** — the half of the parity contract the native seam suite
/// cannot reach here.
///
/// `crcbl-webgpu` is the one backend `crates/crcbl/tests/hal_seam_e2e.rs` cannot
/// open: `crcbl::backend::open` answers "the crcbl-webgpu backend is not active
/// in this build — it reaches a device only on wasm32". So the driver that holds
/// every other backend to `(Support::No, Exercise::Refused)` has never run
/// against this one, and its unconditional `Support::No` rows have never been
/// held to a refusal by it.
///
/// It needs no browser, which is the point. `WebGpuDevice` records commands to a
/// stream rather than executing them, so a refusal is a decision this crate
/// makes in Rust and is observable in an ordinary unit test.
///
/// # What this covers, and what it does not
///
/// The rows whose refusal is a single device call: the four timeline rows,
/// through `create_semaphore`, and `PipelineStatisticsQuery` through
/// `create_query_set`. The rest — `PushConstants`, `MeshShading`,
/// `DrawIndirectCount`, `UpdateBindGroup`, `BindlessDescriptorArray`,
/// `PolygonModeLine` — need a pipeline or a layout built first, which is the
/// seam suite's `exercise_*` machinery and is not worth a second copy here.
/// Those stay uncovered on this backend and the backlog says so.
///
/// `IndirectArgumentPaddedStride` was on that list and is not a refusal any
/// more: the stride crosses the stream whole and `web/engine/gpu-replay.js`
/// unrolls the draw at `offset + i * stride`, so the declaration is
/// `Support::Yes` and the browser gate's indirect group is what holds it to a
/// value.
#[test]
fn a_capability_declared_unsupported_is_refused_by_its_own_call() {
    use crcbl_hal::{Capability, QueryKind, QuerySetDesc, SemaphoreDesc, SemaphoreKind, Support};

    let (_channel, device) = device_on_fresh_channel();

    // The declarations under test, so a row that changed side would fail here
    // rather than silently stop being checked.
    for capability in [
        Capability::TimelineSemaphore,
        Capability::CpuTimelineWait,
        Capability::CpuTimelineSignal,
        Capability::TimelineWaitBeforeSignal,
        Capability::PipelineStatisticsQuery,
        Capability::OcclusionQuery,
    ] {
        assert!(
            matches!(device.supports(capability), Support::No(_)),
            "{capability:?} is no longer declared unsupported on this backend, so this test is \
             asserting a refusal the seam no longer promises"
        );
    }

    let timeline = device.create_semaphore(&SemaphoreDesc {
        label: Some("refused timeline"),
        kind: SemaphoreKind::Timeline { initial_value: 0 },
    });
    assert!(
        matches!(timeline, Err(HalError::Unsupported { .. })),
        "a timeline semaphore is declared unsupported and create_semaphore answered {timeline:?}. \
         The seam documents Unsupported for this, and a caller branching on that variant to pick \
         a fallback would miss any other error"
    );

    let statistics = device.create_query_set(&QuerySetDesc {
        label: Some("refused statistics"),
        kind: QueryKind::PipelineStatistics,
        count: 1,
    });
    assert!(
        matches!(statistics, Err(HalError::Unsupported { .. })),
        "a pipeline-statistics query set is declared unsupported and create_query_set answered \
         {statistics:?}"
    );

    // `UpdateBindGroup`, which needs no bind group to reach: this backend
    // refuses unconditionally and reads neither argument, because a
    // `GPUBindGroup` exposes a label and nothing else. Recorded here as a
    // *third* row that "needs a layout or a bind group built first" turned out
    // not to need one — the claim was made about a category rather than checked
    // per member.
    let updated =
        device.update_bind_group(Handle::from_bits((7 << 32) | 1).expect("a handle"), &[]);
    assert!(
        matches!(updated, Err(HalError::Unsupported { .. })),
        "update_bind_group is declared unsupported and answered {updated:?}"
    );
    assert!(
        matches!(device.supports(Capability::UpdateBindGroup), Support::No(_)),
        "UpdateBindGroup is no longer declared unsupported"
    );

    // **The occlusion set, which is the seam refusing rather than the browser.**
    // WebGPU would serve one — `'occlusion'` needs no `GPUFeatureName` — and
    // `crcbl_hal::CommandEncoder` has no verb that would write it, so this
    // backend declines the kind exactly as the other four do. The sentence is
    // asserted rather than only the variant, because a refusal carrying some
    // other reason would be a different decision wearing this one's shape.
    let occlusion = device.create_query_set(&QuerySetDesc {
        label: Some("refused occlusion"),
        kind: QueryKind::Occlusion,
        count: 1,
    });
    assert!(
        matches!(
            occlusion,
            Err(HalError::Unsupported { backend, what })
                if backend == BackendKind::WebGpu && what == crcbl_hal::NO_OCCLUSION_QUERY_VERB
        ),
        "an occlusion set is refused at the seam: {occlusion:?}"
    );

    // **The accepting side, so this is not a test that passes by refusing
    // everything.** A binary semaphore is declared supported and must still be
    // served; the query spine's own accepting half is
    // `the_query_spine_reaches_the_stream`, which needs a device carrying
    // `'timestamp-query'` and so cannot be driven from this one.
    device
        .create_semaphore(&SemaphoreDesc {
            label: Some("served binary"),
            kind: SemaphoreKind::Binary,
        })
        .expect("a binary semaphore is declared supported");
}

/// **The encoder's refusals too**, for the three capabilities whose call is
/// recorded rather than returned.
///
/// A sibling of
/// [`a_capability_declared_unsupported_is_refused_by_its_own_call`], and split
/// from it because the channel differs: `CommandEncoder`'s verbs return nothing,
/// so a refusal is recorded and surfaces at `finish`. A caller who never called
/// `finish` would never see it, which is worth asserting in its own right.
///
/// **These three were recorded as needing "a pipeline or a layout built first"
/// and do not.** `record_unsupported` sets a field; it reads no pass state and
/// needs no pipeline, so an encoder and one call reach all three. That claim was
/// made about all seven uncovered rows at once without checking them
/// individually — the four that genuinely do need a pipeline or a bind group are
/// `PushConstants`, `UpdateBindGroup`, `BindlessDescriptorArray` and
/// `PolygonModeLine`.
#[test]
fn an_encoder_verb_declared_unsupported_is_refused_at_finish() {
    use crcbl_hal::{Capability, DrawIndirectCount, Support};

    let (_channel, device) = device_on_fresh_channel();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue");

    for capability in [
        Capability::DrawIndirectCount,
        Capability::MeshShading,
        Capability::TaskShaderStage,
    ] {
        assert!(
            matches!(device.supports(capability), Support::No(_)),
            "{capability:?} is no longer declared unsupported, so this test asserts a refusal the \
             seam no longer promises"
        );
    }

    let count = DrawIndirectCount {
        args: Handle::from_bits((3 << 32) | 1).expect("a real handle"),
        args_offset: 0,
        count_buffer: Handle::from_bits((3 << 32) | 2).expect("a real handle"),
        count_offset: 0,
        max_draw_count: 1,
        stride: 16,
    };

    // Each verb on its own encoder, so one refusal cannot mask another: the
    // recorder keeps the *first* it is given and drops the rest.
    for (what, record) in [
        ("draw_indirect_count", 0),
        ("draw_indexed_indirect_count", 1),
        ("draw_mesh_tasks", 2),
    ] {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        match record {
            0 => encoder.draw_indirect_count(&count),
            1 => encoder.draw_indexed_indirect_count(&count),
            _ => encoder.draw_mesh_tasks(1, 1, 1),
        }
        let finished = encoder.finish();
        assert!(
            matches!(finished, Err(HalError::Unsupported { .. })),
            "{what} is declared unsupported and finish answered {finished:?}. The seam documents \
             Unsupported, and a caller branching on that variant to pick a fallback would miss \
             any other error"
        );
    }

    // **An encoder that recorded nothing must still finish**, or the assertions
    // above would pass on a backend that refused every command buffer.
    let clean = device
        .create_command_encoder(&CommandEncoderDesc { label: None, queue })
        .finish();
    assert!(
        clean.is_ok(),
        "an encoder with no unsupported verb in it failed to finish: {clean:?}"
    );
}

// ── semaphores: the timeline half refuses, the binary half does not ────────

/// **A semaphore call that cannot do anything must not report that it did.**
///
/// The three timeline entry points used to answer `Ok`: `create_semaphore`
/// handed out a pool slot, `semaphore_value` answered `0` for ever, and
/// `wait_semaphores` answered `Ok(true)` for a wait it never evaluated. A caller
/// polling for progress therefore saw success and no movement, with nothing in
/// any return value to say why — which is the one failure a caller cannot
/// detect, and the reason
/// [`Capability::TimelineSemaphore`](crcbl_hal::Capability::TimelineSemaphore)
/// declares the *behaviour* rather than the return code.
///
/// **What turns it red.** Any of the three going back to `Ok`. Refusing the
/// binary kind as well — WSI acquire is where binary semaphores come from and
/// `crcbl_hal::sync` requires every device to hand one out, so a backend that
/// refused both would satisfy every assertion about the timeline half and still
/// be wrong. And the declarations drifting from the calls: `supports` is checked
/// against the same three here, because a declaration nobody compares to
/// behaviour is what this whole enum exists to stop.
#[test]
fn the_timeline_semaphore_calls_refuse_instead_of_succeeding_at_nothing() {
    use crcbl_hal::{Capability, SemaphoreDesc, SemaphoreKind, SemaphoreWait, Support};

    let (_channel, device) = device_on_fresh_channel();

    let timeline = device.create_semaphore(&SemaphoreDesc {
        label: Some("frames in flight"),
        kind: SemaphoreKind::Timeline { initial_value: 0 },
    });
    assert!(
        matches!(
            timeline,
            Err(HalError::Unsupported {
                backend: BackendKind::WebGpu,
                ..
            })
        ),
        "a timeline this backend cannot advance must be refused, not handed out: {timeline:?}"
    );

    // The binary kind still works, and is what the seam requires every device to
    // give. It is also what makes the assertion above about the *kind* rather
    // than about `create_semaphore` refusing everything.
    let binary = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("acquire"),
            kind: SemaphoreKind::Binary,
        })
        .expect("WSI acquire needs a binary semaphore on every device");

    let value = device.semaphore_value(binary);
    assert!(
        matches!(value, Err(HalError::Unsupported { .. })),
        "every semaphore here is binary and has no counter; 0 forever is the answer this \
         refusal replaced: {value:?}"
    );
    let waited = device.wait_semaphores(
        &[SemaphoreWait {
            semaphore: binary,
            value: 1,
        }],
        0,
    );
    assert!(
        matches!(waited, Err(HalError::Unsupported { .. })),
        "there is no timeline to block on, so Ok(true) would be claiming a wait was satisfied \
         that was never evaluated: {waited:?}"
    );
    let signalled = device.signal_semaphore(binary, 1);
    assert!(
        matches!(signalled, Err(HalError::Unsupported { .. })),
        "there is no timeline to advance, so Ok(()) would be claiming a signal landed somewhere \
         nothing can observe: {signalled:?}"
    );
    device.destroy_semaphore(binary);

    // And the declarations say the same thing the calls do. The fixture's device
    // reports no TIMELINE_SEMAPHORE, exactly as a browser's does.
    assert!(
        !device
            .caps()
            .features
            .contains(Features::TIMELINE_SEMAPHORE)
    );
    for capability in [
        Capability::TimelineSemaphore,
        Capability::CpuTimelineWait,
        Capability::CpuTimelineSignal,
        Capability::TimelineWaitBeforeSignal,
    ] {
        assert!(
            matches!(device.supports(capability), Support::No(_)),
            "{capability} is refused at the call site and must be declared refused too"
        );
    }
    assert_eq!(device.supports(Capability::BinarySemaphore), Support::Yes);
}

/// A mesh-pipeline descriptor shaped only enough to be refused before anything
/// reads its stages.
fn mesh_pipeline_desc() -> crcbl_hal::MeshPipelineDesc<'static> {
    crcbl_hal::MeshPipelineDesc {
        label: None,
        layout: Handle::from_bits((1 << 32) | 3).expect("a real handle"),
        task: None,
        task_workgroup_size: [1, 1, 1],
        mesh: crcbl_hal::ShaderEntry {
            module: Handle::from_bits((1 << 32) | 4).expect("a real handle"),
            entry_point: "main",
        },
        mesh_workgroup_size: [1, 1, 1],
        fragment: None,
        primitive: crcbl_hal::PrimitiveState::default(),
        depth_stencil: None,
        multisample: crcbl_hal::MultisampleState::default(),
        color_targets: &[],
    }
}
