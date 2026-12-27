//! Query reads wait for the submission that named the set.

use super::*;
use crcbl_hal::{
    ClearValue,
    ColorAttachment,
    ColorTargetState,
    CommandEncoderDesc,
    Device,
    Extent3d,
    Format,
    GraphicsPipelineDesc,
    GraphicsPipelineHandle,
    ImageDesc,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewHandle,
    ImageViewType,
    LoadOp,
    MultisampleState,
    PassTimestampWrites,
    PrimitiveState,
    QueryKind,
    QuerySetDesc,
    QuerySetHandle,
    QueueKind,
    ReadbackDesc,
    ReadbackState,
    Rect2d,
    RenderPassDesc,
    ShaderEntry,
    StoreOp,
    SubmitInfo,
    Viewport,
};
const SIDE: u32 = 2048;
/// Fullscreen instances of the long job; the short job draws one.
const LONG: u32 = 32;
/// Two conversions of one sample differ by their "now" correlation.
const SAME_NS: u64 = 100_000;

// `discard_fragment` keeps hidden-surface removal from shading only the last
// instance, and the loop's result reaches the colour so it is not removed.
const BUSY_MSL: &str = r"
#include <metal_stdlib>
using namespace metal;
struct V { float4 position [[position]]; float seed [[flat]]; };
[[vertex]] V vertexMain(uint v [[vertex_id]], uint i [[instance_id]]) {
    float2 p[3] = { float2(-1,-1), float2(3,-1), float2(-1,3) };
    V o; o.position = float4(p[v], 0, 1); o.seed = float(i); return o;
}
[[fragment]] float4 fragmentMain(V in [[stage_in]]) {
    float x = in.seed + in.position.x * 0.001;
    for (int k = 0; k < 400; ++k) x = fract(x * 1.1731 + 0.1317);
    if (x > 2.0) discard_fragment();
    return float4(x, x, x, 1);
}
";

struct Job {
    pipeline: GraphicsPipelineHandle,
    view: ImageViewHandle,
    queue: QueueHandle,
}

impl Job {
    fn submit(
        &self,
        device: &MetalDevice,
        set: QuerySetHandle,
        instances: u32,
        waits: &[SemaphoreWait],
    ) {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: None,
            queue: self.queue,
        });
        encoder.reset_query_set(set, 0..2);
        encoder.begin_render_pass(&RenderPassDesc {
            label: Some("busy pass"),
            color_attachments: &[ColorAttachment {
                view: self.view,
                resolve: None,
                load: LoadOp::Clear,
                store: StoreOp::Store,
                clear: ClearValue::color(CLEAR),
            }],
            depth_stencil_attachment: None,
            render_area: Rect2d::from_size(SIDE, SIDE),
            timestamp_writes: Some(PassTimestampWrites {
                set,
                beginning_of_pass: 0,
                end_of_pass: 1,
            }),
            statistics_writes: None,
        });
        encoder.set_viewport(&Viewport::from_size(SIDE, SIDE));
        encoder.set_scissor(&Rect2d::from_size(SIDE, SIDE));
        encoder.bind_graphics_pipeline(self.pipeline);
        encoder.draw(0..3, 0..instances);
        encoder.end_render_pass();
        let commands = encoder.finish().expect("recorded");
        device
            .submit(
                self.queue,
                &SubmitInfo {
                    command_buffers: &[commands],
                    waits,
                    signals: &[],
                },
            )
            .expect("submitted");
        device.destroy_command_buffer(commands);
    }
}

fn set_of_two(device: &MetalDevice) -> QuerySetHandle {
    device
        .create_query_set(&QuerySetDesc {
            label: Some("query read regression"),
            kind: QueryKind::Timestamp,
            count: 2,
        })
        .expect("a timestamp set")
}

fn read(device: &MetalDevice, set: QuerySetHandle) -> Result<[u64; 2], String> {
    let mut out = [u64::MAX; 2];
    device
        .query_results(set, 0, &mut out)
        .map(|()| out)
        .map_err(|error| error.to_string())
}

fn close(left: [u64; 2], right: [u64; 2]) -> bool {
    left[0].abs_diff(right[0]) <= SAME_NS && left[1].abs_diff(right[1]) <= SAME_NS
}

/// Submits the long job held behind a timeline gate, proves it is in flight,
/// reads while the gate is shut and compares that read with one after
/// `wait_idle`.
fn busy_read(
    device: &MetalDevice,
    job: &Job,
    set: QuerySetHandle,
    instances: u32,
) -> ([u64; 2], [u64; 2]) {
    let gate = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("query read busy gate"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("a timeline semaphore");
    job.submit(
        device,
        set,
        instances,
        &[SemaphoreWait {
            semaphore: gate,
            value: 1,
        }],
    );
    let marker = readback_buffer(device, 4);
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: marker,
            offset: 0,
            size: 4,
            after: None,
        })
        .expect("a marker readback");
    let mut bytes = [0u8; 4];
    let busy = device.poll_readback(request, &mut bytes).expect("poll") == ReadbackState::Pending;
    assert!(
        busy,
        "the gated job finished before the query read, so the read proves nothing"
    );
    let (sent, received) = std::sync::mpsc::channel();
    let (returned, early) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut out = [u64::MAX; 2];
            let result = device.query_results(set, 0, &mut out);
            sent.send(())
                .expect("the receiver outlives the thread inside the scope");
            result.map(|()| out).map_err(|error| error.to_string())
        });
        let returned = received
            .recv_timeout(std::time::Duration::from_millis(250))
            .is_ok();
        device
            .signal_semaphore(gate, 1)
            .expect("the CPU side of the gate");
        (
            returned,
            reader.join().expect("the reader thread did not panic"),
        )
    });
    assert!(
        !returned,
        "query_results returned while its timed submission was held behind a shut gate"
    );
    let early = early.expect("a query read on a live set");
    device.wait_idle().expect("idle");
    let late = read(device, set).expect("a query read after wait_idle");
    device.destroy_readback(request);
    device.destroy_buffer(marker);
    device.destroy_semaphore(gate);
    (early, late)
}

/// **A query read on a fresh or reused set waits for the submission that wrote
/// it, and never returns zeros or the previous frame's values early; a read
/// on a retired set does not wait for a later submission that never named
/// it.**
///
/// **What turns it red.** Dropping the wait makes the read return while the
/// timed submission is still held behind the shut gate: zeros on the fresh set
/// and the previous pass's values on the reused set, failing the gate check
/// and the read after `wait_idle`. The gate holds the submission in flight,
/// and the liveness poll just before the read confirms it has not finished.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_metal_query_read_waits_for_the_submission_that_named_the_set() {
    let (_validated, device) = open_device();
    let raw = &device.inner.raw;
    if !raw.supportsCounterSampling(crate::adapter::TIMESTAMP_SAMPLING_POINT)
        || crate::adapter::counter_set(raw, QueryKind::Timestamp).is_none()
    {
        eprintln!("query read regression: this device cannot sample timestamp counters");
        return;
    }
    let module = device
        .create_shader_module(&msl_module(BUSY_MSL, "busy"))
        .expect("compiles");
    let layout = empty_layout(&device);
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("busy"),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vertexMain",
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: "fragmentMain",
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &[ColorTargetState::opaque(Format::Rgba8Unorm)],
        })
        .expect("a pipeline");
    let image = device
        .create_image(&ImageDesc {
            label: Some("busy target"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(SIDE, SIDE),
            format: Format::Rgba8Unorm,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT,
        })
        .expect("a target");
    let view = device
        .create_image_view(&ImageViewDesc {
            label: None,
            image,
            view_type: ImageViewType::D2,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange::all(Format::Rgba8Unorm),
        })
        .expect("a view");
    let queue = device.queue(QueueKind::Graphics).expect("a queue");
    let job = Job {
        pipeline,
        view,
        queue,
    };

    let fresh = set_of_two(&device);
    let (early, late) = busy_read(&device, &job, fresh, LONG);
    assert!(
        close(early, late),
        "a fresh set read early as {early:?} while its submission was busy and {late:?} \
         after wait_idle"
    );
    assert!(
        early[0] != 0 && early[1] > early[0],
        "a fresh set's read after waiting was {early:?}"
    );
    device.destroy_query_set(fresh);

    let reused = set_of_two(&device);
    job.submit(&device, reused, 1, &[]);
    device.wait_idle().expect("idle");
    let previous = read(&device, reused).expect("the first frame's values");
    let (early, late) = busy_read(&device, &job, reused, LONG);
    assert!(
        close(early, late),
        "a reused set read early as {early:?} while its new submission was busy and \
         {late:?} after wait_idle"
    );
    assert!(
        early[0].abs_diff(previous[0]) > SAME_NS || early[1].abs_diff(previous[1]) > SAME_NS,
        "a reused set returned the previous values {previous:?} instead of the new \
         submission's {early:?}"
    );
    device.destroy_query_set(reused);

    // A retired set must not wait for a later submission that never named it.
    let retired = set_of_two(&device);
    job.submit(&device, retired, 1, &[]);
    device.wait_idle().expect("idle");
    let before = read(&device, retired).expect("the retired frame's values");
    let gate = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("query read gate"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("a timeline semaphore");
    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[SemaphoreWait {
                    semaphore: gate,
                    value: 1,
                }],
                signals: &[],
            },
        )
        .expect("a gated submission is accepted");
    let (sent, received) = std::sync::mpsc::channel();
    let (returned, result) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut out = [u64::MAX; 2];
            let result = device.query_results(retired, 0, &mut out);
            sent.send(())
                .expect("the receiver outlives the thread inside the scope");
            result.map(|()| out)
        });
        // Kept below the roughly 5.01 s at which Metal kills a gated command
        // buffer (measured on an M3 Pro): past it the wait ends in
        // kIOGPUCommandBufferCallbackErrorTimeout and the test fails in
        // fault.rs instead of on its own assert.
        let returned = received
            .recv_timeout(std::time::Duration::from_secs(2))
            .is_ok();
        device
            .signal_semaphore(gate, 1)
            .expect("the CPU side of the gate");
        (
            returned,
            reader.join().expect("the reader thread did not panic"),
        )
    });
    assert!(
        returned,
        "query_results on a retired set blocked behind a later submission that never named it"
    );
    let after = result.expect("a read of the retired set");
    assert!(
        close(after, before),
        "a retired set read as {before:?} before and {after:?} after a later gated submission"
    );
    device.wait_idle().expect("the gate is open");
    device.destroy_semaphore(gate);
    device.destroy_query_set(retired);

    device.destroy_image_view(view);
    device.destroy_image(image);
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_pipeline_layout(layout);
    device.destroy_shader_module(module);
}
