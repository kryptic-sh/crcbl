//! GPU clock, timestamp query, resolve, and query-set creation exercises.

use crcbl::hal::{
    Barriers,
    BufferDesc,
    BufferUsage,
    ClearValue,
    ColorAttachment,
    CommandEncoderDesc,
    Extent3d,
    HalError,
    ImageBarrier,
    ImageDesc,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewType,
    LoadOp,
    MemoryLocation,
    PrimitiveState,
    QueryKind,
    QuerySetDesc,
    QuerySetHandle,
    Rect2d,
    ResourceState,
    StoreOp,
    SubmitInfo,
};

use super::compute::{
    ComputeProbe,
    PROBE_GROUPS,
};
use super::harness::{
    Exercise,
    Headless,
    poisoned,
};
use super::raster::{
    RASTER_FORMAT,
    RASTER_TRIANGLE_VERTICES,
    Raster,
};

/// The `u64` a query resolve destination holds before the resolve.
///
/// [`FILL_POISON`]'s job, one type wider. A resolve that was accepted and
/// dropped leaves this behind, so "the destination was never written" stays
/// distinguishable from "the queries really did read back these numbers"
/// instead of being folded into it. No counter a device hands out reaches this
/// value within a process's lifetime, so it cannot be mistaken for a timestamp
/// either.
const QUERY_POISON: u64 = 0x5A5A_5A5A_5A5A_5A5A;

/// Queries the timestamp exercise writes: a pair bracketing a **render** pass
/// that draws, a pair bracketing a **compute** pass that dispatches, then one
/// around each kind of pass with nothing to run.
///
/// **Both kinds of pass, because the capability covers two paths.**
/// Since timestamps moved into the pass descriptor they live on
/// [`RenderPassDesc`](crcbl::hal::RenderPassDesc) *and*
/// [`ComputePassDesc`](crcbl::hal::ComputePassDesc), and on `crcbl-webgpu` those
/// are two different stream commands carrying two different pairs of queries,
/// decoded separately in `web/engine/gpu-replay.js`. A render-only exercise left
/// that second encoding untested. `crcbl-vk` and `crcbl-dx12` funnel both kinds
/// through one `open_pass_timestamps`, so for them this is the same path twice —
/// which is a fine thing for a test to prove rather than assume.
const TIMESTAMP_QUERIES: u32 = 8;

/// Where the compute pass's pair sits in the set, after the render pass's.
const TIMESTAMP_COMPUTE_FIRST: u32 = 2;

/// Where the empty compute pass's pair sits in the set.
const TIMESTAMP_EMPTY_FIRST: u32 = 4;

/// Where the clear-only render pass's pair sits in the set.
const TIMESTAMP_CLEAR_FIRST: u32 = 6;

/// Bytes one resolved query occupies, and so the stride
/// [`resolve_query_set`](crcbl::hal::CommandEncoder::resolve_query_set) writes
/// into its destination.
const QUERY_RESULT_BYTES: u64 = size_of::<u64>() as u64;

/// Side of the square attachment a timed render pass covers.
///
/// Large so that each of the [`TIMED_DRAW_INSTANCES`] triangles of the timed
/// draw shades a great many fragments.
const TIMED_TARGET_EXTENT: u32 = 1024;

/// Times the triangle is drawn over itself in the timed render pass of
/// [`exercise_timestamp_query`].
///
/// The amount of work between that pass's two timestamps, so the number to raise
/// if a device reports them as one tick.
const TIMED_DRAW_INSTANCES: u32 = 1;

/// Longest a timed pass of this suite may be reported to have taken.
///
/// One second, which is not a performance bound — the software rasterisers this
/// suite runs on in CI are entitled to be slow, and a loaded machine slower
/// still. It is a **unit** bound, and enormously loose on purpose: the mistakes
/// it exists to catch are off by six orders of magnitude or more (a period
/// applied as a frequency, a microsecond count reported as nanoseconds), so a
/// number a real device could reach cannot also be one of them.
const TIMED_PASS_CEILING_NANOS: u64 = 1_000_000_000;

/// How many queries the creation-only exercise asks a set to hold.
///
/// More than one, so that reading one past the end has an in-range read beside
/// it to be compared against.
const CREATED_QUERIES: u32 = 2;

/// **The GPU's clock, read from the CPU, brackets a pass the GPU timed.**
///
/// The claim is the timebase, not merely a clock: a read before a timed clear
/// is submitted and one after it has finished must hold the pass's two
/// timestamps between them. A clock in the right unit on another timebase — a
/// QPC value, a raw tick count, a clock zeroed at device open — fails the
/// bracket; a read that does not move reads the same value twice, which is the
/// silently ignored case.
pub(super) fn exercise_gpu_clock(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let before = match device.gpu_clock() {
        Ok(nanos) => nanos,
        Err(error) => return Exercise::Refused(error),
    };
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("gpu clock exercise"),
            kind: QueryKind::Timestamp,
            count: 2,
        })
        .expect("a device reading its GPU clock times passes too");
    let target = device
        .create_image(&ImageDesc {
            label: Some("clock-bracketed clear target"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(TIMED_TARGET_EXTENT, TIMED_TARGET_EXTENT),
            format: RASTER_FORMAT,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT,
        })
        .expect("a colour attachment");
    let view = device
        .create_image_view(&ImageViewDesc {
            label: Some("clock-bracketed clear view"),
            image: target,
            view_type: ImageViewType::D2,
            format: RASTER_FORMAT,
            range: ImageSubresourceRange::all(RASTER_FORMAT),
        })
        .expect("a view of a colour attachment");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("gpu clock exercise"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            target,
            ImageSubresourceRange::all(RASTER_FORMAT),
            ResourceState::Undefined,
            ResourceState::ColorAttachment,
        )],
        ..Barriers::default()
    });
    encoder.reset_query_set(set, 0..2);
    encoder.begin_render_pass(&crcbl::hal::RenderPassDesc {
        label: Some("clock-bracketed clear"),
        color_attachments: &[ColorAttachment {
            view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color([0.25, 0.5, 0.75, 1.0]),
        }],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(TIMED_TARGET_EXTENT, TIMED_TARGET_EXTENT),
        timestamp_writes: Some(crcbl::hal::PassTimestampWrites {
            set,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        statistics_writes: None,
    });
    encoder.end_render_pass();
    let commands = encoder.finish().expect("a timed clear records");
    device
        .submit(headless.queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    let after = device.gpu_clock().expect("the clock read once reads again");
    let mut nanos = [QUERY_POISON; 2];
    device
        .query_results(set, 0, &mut nanos)
        .expect("reading a set this exercise created, over the range it created it with");
    device.destroy_command_buffer(commands);
    device.destroy_image_view(view);
    device.destroy_image(target);
    device.destroy_query_set(set);

    let [start, end] = nanos;
    if before == after {
        return Exercise::SilentlyIgnored;
    }
    assert!(
        before <= start && start <= end && end <= after,
        "the GPU clock read {before} before a timed clear was submitted and {after} after it \
         finished, and the clear's own timestamps were {start} and {end}. A clock on the \
         timestamps' timebase holds them between its two reads, so this one is another clock \
         or another unit."
    );
    eprintln!(
        "crcbl hal seam e2e: the GPU clock bracketed the timed clear by {} ns before and {} ns \
         after",
        start - before,
        after - end,
    );
    Exercise::Worked
}

/// Drives a [`QueryKind::Timestamp`] set through both of the seam's read paths
/// and reports whether what came back could have come from a clock.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// A render pass draws a triangle over a [`TIMED_TARGET_EXTENT`]-square
/// attachment and a compute pass dispatches [`ComputeProbe`], each with a
/// [`PassTimestampWrites`] naming both of its boundaries, and each closing
/// timestamp must be **strictly greater** than its opening one. That is the one
/// relationship every API's timestamps obey without knowing the device:
/// Vulkan's `vkCmdWriteTimestamp2` and D3D12's `EndQuery` both record a raw
/// tick whose scale is `VkPhysicalDeviceLimits::timestampPeriod` or
/// `ID3D12CommandQueue::GetTimestampFrequency`, Metal's
/// `MTLCounterSampleBuffer` records an `MTLTimestamp`, and WebGPU's
/// `timestampWrites` records nanoseconds outright — four units, one shared
/// property, and [`Device::query_results`] reports all four in the same unit —
/// **nanoseconds** — because each backend converts. A magic number would be a
/// different assertion on every device; this is the same assertion on all of
/// them.
///
/// Three failures it cannot be green through. Timestamp writes accepted and
/// dropped — which the seam explicitly permits on a device *without*
/// [`Features::TIMESTAMP_QUERY`], and which is therefore exactly what a wrong
/// `Support::Yes` looks like — read back two zeros. A counter that is not
/// running reads back the same value twice. A query nothing wrote leaves
/// [`QUERY_POISON`] in the destination. None of the three satisfies
/// `end > start` against a written destination.
///
/// **The work is what makes the strict inequality safe.** An empty pass is two
/// adjacent writes, and a pass that only clears may be no more than a metadata
/// write to the hardware, so either can be reported as one tick by a device
/// with a coarse counter. A draw and a dispatch both have to run shaders.
///
/// **A pass with nothing to run is timed too**, an empty compute pass and a
/// render pass that only clears, and each is held to having both queries
/// written and not closing before it opened. Metal is why: it drops the samples
/// of a compute encoder that runs no dispatch, which `crcbl-mtl` answers with a
/// dispatch of its own, and it runs no fragment stage for a clear-only pass.
/// Only the empty compute pair notices if the first stops being handled, and
/// the clear-only pair checks the second through the seam.
///
/// **The magnitude is checked too, because the unit is half the claim**, and
/// only in one direction — which is worth saying plainly. The seam reports
/// nanoseconds, so [`TIMED_PASS_CEILING_NANOS`] catches a conversion that went
/// the wrong way: `crcbl-dx12` multiplying by `GetTimestampFrequency` instead of
/// dividing inflates a duration by the square of the frequency, and nothing
/// about "the clock moved" would notice.
///
/// There is **no cross-backend floor**, and there cannot be one here. A backend
/// that forgot to convert and handed the seam its raw ticks under-reports by
/// exactly its period — ten on the radv Navi 31 this workspace tests against,
/// and *one* on a device whose tick already is a nanosecond, where the two are
/// the same number. So no bound this exercise can state distinguishes them on
/// every device. What does is a suite that knows the device:
/// `crcbl-vk`'s `per_pass_gpu_timers_report_real_numbers` holds a real frame to
/// a floor, and `crcbl-dx12`'s
/// `d3d12_timestamps_advance_and_both_read_paths_report_the_same_ticks` converts
/// the resolve's ticks itself and demands the read match.
///
/// # Why the results are read before they are resolved
///
/// [`Device::query_results`] runs first and the resolve into a buffer only
/// afterwards, because a resolve *waits* for availability — `crcbl-vk` issues
/// `vkCmdCopyQueryPoolResults` with `VK_QUERY_RESULT_WAIT_BIT` — and a query
/// that was reset and never written never becomes available. Reading the
/// non-blocking path first means a backend whose pass timestamps are a silent
/// no-op fails this exercise rather than hanging the suite inside it.
pub(super) fn exercise_timestamp_query(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let set = match device.create_query_set(&QuerySetDesc {
        label: Some("timestamp exercise"),
        kind: QueryKind::Timestamp,
        count: TIMESTAMP_QUERIES,
    }) {
        Ok(set) => set,
        Err(error) => return Exercise::Refused(error),
    };

    let raster = Raster::open(headless);
    let pipeline = raster
        .pipeline(device, "timed draw", PrimitiveState::default(), None)
        .expect("a plain raster pipeline");
    let probe = ComputeProbe::new(headless);
    let target = device
        .create_image(&ImageDesc {
            label: Some("timed draw target"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(TIMED_TARGET_EXTENT, TIMED_TARGET_EXTENT),
            format: RASTER_FORMAT,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT,
        })
        .expect("a colour attachment");
    let view = device
        .create_image_view(&ImageViewDesc {
            label: Some("timed draw view"),
            image: target,
            view_type: ImageViewType::D2,
            format: RASTER_FORMAT,
            range: ImageSubresourceRange::all(RASTER_FORMAT),
        })
        .expect("a view of a colour attachment");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("timestamp exercise"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            target,
            ImageSubresourceRange::all(RASTER_FORMAT),
            ResourceState::Undefined,
            ResourceState::ColorAttachment,
        )],
        ..Barriers::default()
    });
    // Always reset before writing: Vulkan requires it and every other backend
    // accepts it, which is why the seam has callers do it unconditionally.
    encoder.reset_query_set(set, 0..TIMESTAMP_QUERIES);
    // The timed work, and the only shape the seam can time: a pass.
    encoder.begin_render_pass(&crcbl::hal::RenderPassDesc {
        label: Some("timed draw"),
        color_attachments: &[ColorAttachment {
            view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color([0.25, 0.5, 0.75, 1.0]),
        }],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(TIMED_TARGET_EXTENT, TIMED_TARGET_EXTENT),
        timestamp_writes: Some(crcbl::hal::PassTimestampWrites {
            set,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        statistics_writes: None,
    });
    encoder.set_viewport(&crcbl::hal::Viewport::from_size(
        TIMED_TARGET_EXTENT,
        TIMED_TARGET_EXTENT,
    ));
    encoder.set_scissor(&Rect2d::from_size(TIMED_TARGET_EXTENT, TIMED_TARGET_EXTENT));
    encoder.bind_graphics_pipeline(pipeline);
    encoder.bind_group(0, raster.pair_group, &[], raster.pipeline_layout);
    encoder.draw(0..RASTER_TRIANGLE_VERTICES, 0..TIMED_DRAW_INSTANCES);
    encoder.end_render_pass();

    // **The second path the capability covers**: the compute pass's two queries
    // have to be carried, encoded and written as well.
    encoder.pipeline_barrier(&Barriers {
        buffers: &[crcbl::hal::BufferBarrier {
            buffer: probe.destination,
            from: ResourceState::Undefined,
            to: ResourceState::ShaderReadWrite,
            queue_transfer: None,
        }],
        ..Barriers::default()
    });
    encoder.begin_compute_pass(&crcbl::hal::ComputePassDesc {
        label: Some("timed dispatch"),
        timestamp_writes: Some(crcbl::hal::PassTimestampWrites {
            set,
            beginning_of_pass: TIMESTAMP_COMPUTE_FIRST,
            end_of_pass: TIMESTAMP_COMPUTE_FIRST + 1,
        }),
        statistics_writes: None,
    });
    encoder.bind_compute_pipeline(probe.pipeline);
    encoder.bind_group(0, probe.bind_group, &[], probe.pipeline_layout);
    encoder.dispatch(PROBE_GROUPS, 1, 1);
    encoder.end_compute_pass();

    // The two passes with nothing to run, for the reason the doc comment gives.
    encoder.begin_compute_pass(&crcbl::hal::ComputePassDesc {
        label: Some("timed empty compute pass"),
        timestamp_writes: Some(crcbl::hal::PassTimestampWrites {
            set,
            beginning_of_pass: TIMESTAMP_EMPTY_FIRST,
            end_of_pass: TIMESTAMP_EMPTY_FIRST + 1,
        }),
        statistics_writes: None,
    });
    encoder.end_compute_pass();
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            target,
            ImageSubresourceRange::all(RASTER_FORMAT),
            ResourceState::ColorAttachment,
            ResourceState::ColorAttachment,
        )],
        ..Barriers::default()
    });
    encoder.begin_render_pass(&crcbl::hal::RenderPassDesc {
        label: Some("timed clear-only pass"),
        color_attachments: &[ColorAttachment {
            view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color([0.25, 0.5, 0.75, 1.0]),
        }],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(TIMED_TARGET_EXTENT, TIMED_TARGET_EXTENT),
        timestamp_writes: Some(crcbl::hal::PassTimestampWrites {
            set,
            beginning_of_pass: TIMESTAMP_CLEAR_FIRST,
            end_of_pass: TIMESTAMP_CLEAR_FIRST + 1,
        }),
        statistics_writes: None,
    });
    encoder.end_render_pass();

    let outcome = match encoder.finish() {
        Err(error) => Exercise::Refused(error),
        Ok(commands) => {
            device
                .submit(headless.queue, &SubmitInfo::new(&[commands]))
                .expect("submit");
            device.wait_idle().expect("idle");
            device.destroy_command_buffer(commands);

            // Primed rather than zeroed: a query nothing wrote does not
            // reliably read back as zero — vk returns whatever the pool held —
            // so zero is not the sentinel it looks like. `QUERY_POISON` is a
            // value no clock produces, which makes "this query was never
            // written" distinguishable from "this query holds a tick".
            let mut nanos = [QUERY_POISON; TIMESTAMP_QUERIES as usize];
            device
                .query_results(set, 0, &mut nanos)
                .expect("reading a set this exercise created, over the range it created it with");
            let [
                start,
                end,
                compute_start,
                compute_end,
                empty_start,
                empty_end,
                clear_start,
                clear_end,
            ] = nanos;
            if start == 0 && end == 0 {
                // The documented degrade for a device without the feature, and
                // therefore what a wrong `Support::Yes` produces.
                Exercise::SilentlyIgnored
            } else {
                assert!(
                    end > start,
                    "the timestamps bracketing a render pass that drew a triangle came back as \
                     {start} then {end}. A clock that ran cannot report the closing \
                     write at or before the opening one, so either the writes did not land where \
                     they were asked to or the counter behind them is not moving."
                );
                let elapsed = end - start;
                assert!(
                    elapsed < TIMED_PASS_CEILING_NANOS,
                    "the timed draw of one triangle is reported as {elapsed} nanoseconds. \
                     The seam's unit is nanoseconds and no device is that slow, so this is a \
                     conversion applied the wrong way round rather than a slow machine."
                );
                eprintln!(
                    "crcbl hal seam e2e: the timed draw took {micros:.3} µs",
                    micros = elapsed as f64 / 1_000.0,
                );

                // The compute pass's pair, held to the same claim as the render
                // pass's: a zero is a query nothing wrote, and on a backend
                // where the two pass kinds are separate encodings —
                // `crcbl-webgpu` carries them as different stream commands —
                // these compute pairs are the only things that read the second
                // one.
                // Both sentinels, because which one an unwritten query keeps is
                // the backend's business: vk zeroes the whole read when any
                // query in the range is unavailable — measured, it zeroes the
                // render pair too, which the branch above catches first — while
                // a backend that wrote the render pair and dropped this one
                // leaves either a zero or the poison this read was primed with.
                // That asymmetric case is the one this exists for, since
                // `crcbl-webgpu` encodes the two pass kinds separately.
                assert!(
                    !(compute_start == 0 && compute_end == 0)
                        && compute_start != QUERY_POISON
                        && compute_end != QUERY_POISON,
                    "the render pass wrote {start} then {end} and the compute pass left \
                     {compute_start} and {compute_end} — still the poison this read was primed \
                     with, so nothing wrote those two queries. The pass descriptor carried them \
                     and something between there and the device dropped them, which on a backend \
                     encoding compute and render passes separately is a whole path failing while \
                     the other passes."
                );
                assert!(
                    compute_end > compute_start,
                    "the compute pass that dispatched the probe opened at {compute_start} and \
                     closed at {compute_end}. A clock that ran cannot report the closing write at \
                     or before the opening one."
                );
                eprintln!(
                    "crcbl hal seam e2e: the timed dispatch spanned {} ns",
                    compute_end - compute_start,
                );
                for (pass, opened, closed) in [
                    ("empty compute", empty_start, empty_end),
                    ("clear-only render", clear_start, clear_end),
                ] {
                    assert!(
                        ![opened, closed].contains(&0) && ![opened, closed].contains(&QUERY_POISON),
                        "the {pass} pass left {opened} and {closed}, so at least one of its two \
                         queries was never written. On Metal that is an encoder whose samples \
                         were dropped for want of work."
                    );
                    assert!(
                        closed >= opened,
                        "the {pass} pass opened at {opened} and closed at {closed}, which is a \
                         clock running backwards or two queries read in the wrong order."
                    );
                    eprintln!(
                        "crcbl hal seam e2e: the {pass} pass spanned {} ns",
                        closed - opened,
                    );
                }
                // The refusal that keeps the pair meaningful, on a backend that
                // has just shown it takes the pair at all. A pass writing both
                // ends into one query measures nothing anywhere — WebGPU
                // requires the two to be distinct outright — and every backend
                // implements the check, but until now only `crcbl-hal`'s null
                // backend asserted it: vk's could be deleted with all seventeen
                // of these tests green.
                let mut coincident = device.create_command_encoder(&CommandEncoderDesc {
                    label: Some("timestamps into one query"),
                    queue: headless.queue,
                });
                coincident.reset_query_set(set, 0..TIMESTAMP_QUERIES);
                coincident.begin_render_pass(&crcbl::hal::RenderPassDesc {
                    label: Some("both ends into query 0"),
                    color_attachments: &[ColorAttachment {
                        view,
                        resolve: None,
                        load: LoadOp::Clear,
                        store: StoreOp::Store,
                        clear: ClearValue::color([0.25, 0.5, 0.75, 1.0]),
                    }],
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(TIMED_TARGET_EXTENT, TIMED_TARGET_EXTENT),
                    timestamp_writes: Some(crcbl::hal::PassTimestampWrites {
                        set,
                        beginning_of_pass: 0,
                        end_of_pass: 0,
                    }),
                    statistics_writes: None,
                });
                coincident.end_render_pass();
                let refusal = coincident.finish();
                assert!(
                    matches!(refusal, Err(HalError::InvalidDescriptor(_))),
                    "a pass writing both timestamps into one query must be refused as \
                     InvalidDescriptor — the indices are numbers the caller can correct, and a \
                     pass that measures nothing is worse than one that refuses: {:?}",
                    refusal.map(|_| "recorded successfully")
                );

                // **The read's own bounds, on the one kind with a live pool.**
                // A read of `0..count` has already succeeded above, and `Ok`
                // alone is what a backend doing nothing answers to everything —
                // it is the refusal beside it that makes the success mean
                // something. This pair used to sit in
                // `exercise_query_set_creation`, on an occlusion set; the seam
                // refuses that kind on every backend now, so a timestamp set is
                // the only pool left to ask it of.
                let mut past_the_end = [0u64; TIMESTAMP_QUERIES as usize + 1];
                match device.query_results(set, 0, &mut past_the_end) {
                    Err(HalError::InvalidDescriptor(_)) => {}
                    Ok(()) => panic!(
                        "reading {} queries out of a {TIMESTAMP_QUERIES}-query set succeeded. \
                         Every value past the end is whatever the read ran into, and a caller \
                         has no way to know it.",
                        past_the_end.len()
                    ),
                    Err(error) => panic!(
                        "reading {} queries out of a {TIMESTAMP_QUERIES}-query set was refused \
                         with {error}, and the seam documents InvalidDescriptor for a range that \
                         exceeds the set. A caller cannot tell an over-long read from a dead \
                         handle if both answer the same way.",
                        past_the_end.len()
                    ),
                }

                exercise_timestamp_resolve(headless, set, nanos)
            }
        }
    };

    device.destroy_image_view(view);
    device.destroy_image(target);
    device.destroy_query_set(set);
    device.destroy_graphics_pipeline(pipeline);
    probe.destroy(device);
    raster.destroy(device);
    outcome
}

/// The second half of [`exercise_timestamp_query`]: the same queries, read
/// again through [`resolve_query_set`](crcbl::hal::CommandEncoder::resolve_query_set).
///
/// The destination is primed with [`QUERY_POISON`] first, so a resolve that was
/// accepted and dropped is `SilentlyIgnored` rather than an unexplained
/// mismatch.
///
/// # The two paths are in different units, so they are held to a *ratio*
///
/// [`Device::query_results`] reports nanoseconds and `resolve_query_set` writes
/// the device's own values — it is a GPU-side copy with nothing to convert
/// with, which the seam documents on both calls. So the second read cannot be
/// compared to `nanos` for equality, and it is not compared to a plausible
/// range either: one scale relates every pair, so
/// `nanos[i] * raw[j] == nanos[j] * raw[i]` for all of them, whatever that
/// scale is. That is what a backend reading a different pool, a different range
/// or a different stride cannot produce — its numbers have no scale relating
/// them to the ones already returned — and it holds identically on a backend
/// where the scale is one.
///
/// The products are taken in `u128`: a timestamp is a full `u64` off a
/// free-running counter, so two of them multiplied leave `u64` at once.
///
/// This cannot block: `nanos` is only reached because the queries have already
/// been observed as available.
fn exercise_timestamp_resolve(
    headless: &Headless,
    set: QuerySetHandle,
    nanos: [u64; TIMESTAMP_QUERIES as usize],
) -> Exercise {
    const BYTES: u64 = TIMESTAMP_QUERIES as u64 * QUERY_RESULT_BYTES;
    let device = headless.device.as_ref();

    let prime = device
        .create_buffer(&BufferDesc {
            label: Some("timestamp resolve prime"),
            size: BYTES,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    let resolved = device
        .create_buffer(&BufferDesc {
            label: Some("timestamp resolve"),
            size: BYTES,
            usage: BufferUsage::QUERY_RESOLVE
                | BufferUsage::TRANSFER_DST
                | BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local buffer");
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("timestamp resolve readback"),
            size: BYTES,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");

    let primer: Vec<u8> = core::iter::repeat_n(QUERY_POISON, TIMESTAMP_QUERIES as usize)
        .flat_map(u64::to_le_bytes)
        .collect();
    device
        .write_buffer(prime, 0, &primer)
        .expect("a host-upload buffer is what write_buffer is for");

    let barrier = |buffer, from, to| crcbl::hal::BufferBarrier {
        buffer,
        from,
        to,
        queue_transfer: None,
    };
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("timestamp resolve"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            resolved,
            ResourceState::Undefined,
            ResourceState::TransferDst,
        )],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
        src: prime,
        src_offset: 0,
        dst: resolved,
        dst_offset: 0,
        size: BYTES,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            resolved,
            ResourceState::TransferDst,
            ResourceState::TransferDst,
        )],
        ..Barriers::default()
    });
    encoder.resolve_query_set(set, 0..TIMESTAMP_QUERIES, resolved, 0);
    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            resolved,
            ResourceState::TransferDst,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
        src: resolved,
        src_offset: 0,
        dst: staging,
        dst_offset: 0,
        size: BYTES,
    });

    let outcome = match encoder.finish() {
        Err(error) => Exercise::Refused(error),
        Ok(commands) => {
            device
                .submit(headless.queue, &SubmitInfo::new(&[commands]))
                .expect("submit");
            device.wait_idle().expect("idle");
            device.destroy_command_buffer(commands);

            let mut bytes = poisoned(BYTES as usize);
            headless.readback(staging, BYTES, &mut bytes);
            let words: Vec<u64> = bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|word| u64::from_le_bytes(*word))
                .collect();
            if words.iter().all(|word| *word == QUERY_POISON) {
                Exercise::SilentlyIgnored
            } else {
                // The anchor is the query with the largest raw reading, so the
                // cross-multiplication is never against a zero — a pair where
                // both sides are zero relates to everything and would make this
                // vacuous.
                let anchor = (0..words.len())
                    .max_by_key(|index| words[*index])
                    .expect("the resolve wrote at least one word");
                for index in 0..words.len() {
                    // `nanos[i] = round(raw[i] * scale)` on both sides, so the
                    // cross products differ by at most half a nanosecond of raw
                    // on each — hence the tolerance, which is the two readings
                    // themselves rather than a number picked to fit.
                    let left = u128::from(nanos[anchor]) * u128::from(words[index]);
                    let right = u128::from(nanos[index]) * u128::from(words[anchor]);
                    let slack = u128::from(words[anchor]) + u128::from(words[index]);
                    assert!(
                        left.abs_diff(right) <= slack,
                        "resolve_query_set wrote {words:?} for the same queries \
                         Device::query_results had just read as {nanos:?} nanoseconds. Query \
                         {index} does not sit on the same scale as query {anchor}, so one of the \
                         two read paths is reaching a different pool, a different range or a \
                         different stride."
                    );
                }
                Exercise::Worked
            }
        }
    };

    device.destroy_buffer(staging);
    device.destroy_buffer(resolved);
    device.destroy_buffer(prime);
    outcome
}

/// Drives what the seam actually offers for a [`QueryKind::Occlusion`] or
/// [`QueryKind::PipelineStatistics`] set: creating one, recording against it,
/// and reading it.
///
/// # This deliberately asserts nothing about a count
///
/// Both kinds count something a *draw* produces — occlusion counts samples that
/// passed the depth test, pipeline statistics count invocations and primitives
/// — and every API scopes them with a begin/end pair around that draw:
/// `vkCmdBeginQuery`/`vkCmdEndQuery`, D3D12's `BeginQuery`/`EndQuery`, Metal's
/// `setVisibilityResultMode:offset:` on a render encoder, WebGPU's
/// `beginOcclusionQuery` inside a render pass with an `occlusionQuerySet`
/// attached. **[`crcbl::hal::CommandEncoder`] has no such verb for a draw** —
/// its query vocabulary is `reset_query_set`, `resolve_query_set` and the pass
/// descriptor's `timestamp_writes` and `statistics_writes` — so no work this
/// exercise records reaches these pools, and there is no number to be
/// plausible about. Asserting on a resolve of them would be
/// asserting on queries that were never begun: the value is whatever "not
/// written" resolves to, which is zero on the backend that has them, and zero
/// is also what a backend doing nothing produces.
///
/// For occlusion the missing verb is the whole of it. A statistics query is
/// scoped by a pass instead, through `statistics_writes`, and its counts are
/// asserted against draws of known size by `crcbl-vk`'s `a_render_pass_counts_*`
/// tests, the one backend that fills the verb so far.
///
/// # What it does assert
///
/// The refusal, in full: a backend declaring these unsupported must fail
/// `create_query_set` with [`HalError::Unsupported`], and for
/// [`QueryKind::Occlusion`] that is now **every** backend — see
/// [`crcbl::hal::NO_OCCLUSION_QUERY_VERB`], which is the sentence each of them
/// refuses with and the row `crcbl_hal::DIVERGENCES` carries four of.
///
/// And, for a backend declaring support — which today only
/// [`QueryKind::PipelineStatistics`] can be — that the handle reaches the
/// command stream: the set is reset through a submitted command buffer, so a
/// backend handing out a handle its own encoder does not recognise fails at
/// `finish`. Vulkan needs that reset before any read besides, since a pool that
/// was never reset may not be read at all.
///
/// **No read here any more.** The `0..count` read and the refused read one query
/// past it used to be driven on an occlusion set, which was the only pool this
/// function could both create and read; that kind is refused now, so the pair
/// moved to [`exercise_timestamp_query`], where the queries were really written.
///
/// [`QueryKind::PipelineStatistics`] has no [`Device::query_results`] read,
/// because one of its queries is several counts where that read takes one
/// `u64`; it has its own, `Device::pipeline_statistics`, driven by the tests
/// named above.
/// The descriptor no backend may accept: a set of no queries.
///
/// A named helper because the exercise asks for it twice — once on a device
/// that has the capability and once on a device that does not — and the two
/// calls must differ in nothing but that.
fn zero_query_desc(kind: QueryKind) -> QuerySetDesc<'static> {
    QuerySetDesc {
        label: Some("a query set of no queries"),
        kind,
        count: 0,
    }
}

pub(super) fn exercise_query_set_creation(headless: &Headless, kind: QueryKind) -> Exercise {
    let device = headless.device.as_ref();
    let set = match device.create_query_set(&QuerySetDesc {
        label: Some("query set exercise"),
        kind,
        count: CREATED_QUERIES,
    }) {
        Ok(set) => set,
        Err(error) => {
            // A device that cannot make this kind of set still must not make a
            // set of no queries. Which refusal it gives is unspecified here —
            // backends check the count and the capability in different orders —
            // so only "not created" is asserted.
            assert!(
                device.create_query_set(&zero_query_desc(kind)).is_err(),
                "{kind:?}: this backend refused a {CREATED_QUERIES}-query set and then created \
                 one of no queries at all. Every read of that handle is out of range."
            );
            return Exercise::Refused(error);
        }
    };

    // On a device that *can* make the set, the seam names the answer: a zero
    // count is a bad descriptor, not an absent capability. Every backend
    // refuses it for its own API's reason — WebGPU's `count` has a minimum of
    // one, Metal's zero-length buffer comes back nil — and until this assertion
    // existed nothing held them to agreeing.
    match device.create_query_set(&zero_query_desc(kind)) {
        Err(HalError::InvalidDescriptor(_)) => {}
        Ok(_) => panic!(
            "{kind:?}: this backend created a query set of no queries. Its handle names a set \
             whose every read is out of range, so the mistake would surface at the read."
        ),
        Err(error) => panic!(
            "{kind:?}: a query set of no queries was refused with {error}, where the seam \
             documents InvalidDescriptor. This device has the capability, so a caller cannot \
             tell a bad count from a missing feature if both answer the same way."
        ),
    }

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("query set exercise"),
        queue: headless.queue,
    });
    encoder.reset_query_set(set, 0..CREATED_QUERIES);

    let outcome = match encoder.finish() {
        Err(error) => Exercise::Refused(error),
        Ok(commands) => {
            device
                .submit(headless.queue, &SubmitInfo::new(&[commands]))
                .expect("submit");
            device.wait_idle().expect("idle");
            device.destroy_command_buffer(commands);

            // No read: one `u64` per query is not a statistics pool's layout
            // (see the note above), and the occlusion kind never reaches
            // here, being refused at `create_query_set` on every backend.
            Exercise::Worked
        }
    };

    device.destroy_query_set(set);
    outcome
}
