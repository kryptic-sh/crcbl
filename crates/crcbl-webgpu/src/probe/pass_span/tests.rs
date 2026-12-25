use crcbl_hal::DeviceCaps;

use super::shim::{
    __crcbl_web_gpu_probe_pass_span, __crcbl_web_gpu_probe_pass_span_len,
    __crcbl_web_gpu_probe_pass_span_ptr, __crcbl_web_gpu_probe_pass_span_state,
    __crcbl_web_gpu_probe_pass_span_supported,
};
use super::*;
use crate::probe::DEVICE_OPENED;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{deliver, device_caps, grant, granted, open_device, take_frame};
use crate::{Command, ReplyWriter};

/// **The shader writes the loop it is timed for.** The WGSL is a string, so
/// nothing but this holds it to the constants above — and a loop a compiler
/// is free to delete would leave the busy pass as empty as the idle one,
/// which is a measurement of nothing that reads exactly like a measurement.
#[test]
fn the_pass_span_shader_writes_the_loop_it_is_timed_for() {
    for (name, expected) in [
        (
            "the loop bound",
            format!("i < {PROBE_PASS_SPAN_ITERATIONS}u"),
        ),
        (
            "the dependent step",
            format!("acc = acc * {PROBE_PASS_SPAN_MULTIPLIER}u + {PROBE_PASS_SPAN_INCREMENT}u"),
        ),
        (
            "the store that keeps it",
            format!("out[gid.x % {PROBE_PASS_SPAN_SLOTS}u] = acc"),
        ),
        (
            "one invocation per slot",
            format!("@workgroup_size({PROBE_PASS_SPAN_SLOTS})"),
        ),
    ] {
        assert!(
            PROBE_PASS_SPAN_WGSL.contains(&expected),
            "{name}: the shader does not write `{expected}`, so the pass being timed is not \
             the one these constants describe"
        );
    }
    assert_eq!(
        PROBE_PASS_SPAN_PIPELINE_DESC.workgroup_size,
        [PROBE_PASS_SPAN_SLOTS, 1, 1],
        "the descriptor's workgroup size disagrees with the module's"
    );
}

/// **Every pass gets two queries of its own, and no two passes share one.**
/// The layout is arithmetic in one function and the JS side reads the array
/// with the same view of it, so a collision here would have two passes
/// overwriting each other's boundaries and the difference between them
/// reading as a plausible number.
///
/// Monotonic as well as distinct, because the run order the gate reads the
/// array as depends on it: submission `0`'s queries all precede submission
/// `1`'s, and inside a submission the empty passes precede the busy ones.
#[test]
fn every_pass_span_pass_gets_two_queries_of_its_own() {
    let mut seen: Vec<u32> = Vec::new();
    for submit in 0..PROBE_PASS_SPAN_SUBMITS {
        for busy in [false, true] {
            for pass in 0..PROBE_PASS_SPAN_PASSES {
                let opening = probe_pass_span_query(submit, busy, pass);
                seen.push(opening);
                seen.push(opening + 1);
            }
        }
    }
    assert_eq!(
        seen,
        (0..PROBE_PASS_SPAN_QUERIES).collect::<Vec<u32>>(),
        "the query layout is not the whole set in encode order"
    );
    assert_eq!(
        PROBE_PASS_SPAN_SUBMITS, 2,
        "`probe_pass_span_command_buffer` names two command buffers and no more"
    );
    assert_ne!(
        PROBE_PASS_SPAN_COMMAND_BUFFER, PROBE_PASS_SPAN_COMMAND_BUFFER_SECOND,
        "both submissions' command buffers are live at once, so they cannot share a handle"
    );
}

/// A device without `timestamp-query` gets no set of another kind —
/// `a_timestamp_request_without_the_feature_encodes_nothing_and_says_why`'s
/// claim for this probe's frame, and for its reason.
#[test]
fn a_pass_span_request_without_the_feature_encodes_nothing_and_says_why() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_pass_span_supported(), 0);
    assert_eq!(__crcbl_web_gpu_probe_pass_span(64), 0);
    assert!(take_frame().is_empty(), "a refused request encodes nothing");
    assert_eq!(
        __crcbl_web_gpu_probe_pass_span_state(),
        PASS_SPAN_UNSUPPORTED
    );
    assert_eq!(__crcbl_web_gpu_probe_pass_span_len(), 0);
}

/// **Two submissions of timed passes, and one read that covers every
/// boundary** — the measuring frame as a command stream.
///
/// The pipeline's resources, then a command encoder per submission, the
/// reset the seam requires of every caller, the empty passes, the passes
/// that bind and dispatch, a finish and a submit each, and the direct read.
/// The two kinds of pass are asserted whole rather than by name: a busy pass
/// that lost its `Dispatch`, or an idle pass that gained one, would give the
/// same names and replay as a frame measuring one thing twice.
#[test]
fn the_pass_span_export_encodes_two_submissions_of_timed_passes() {
    grant(&granted("has timestamps"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(
        1,
        &DeviceCaps {
            features: Features::COMPUTE | Features::TIMESTAMP_QUERY,
            ..device_caps()
        },
    );
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_eq!(__crcbl_web_gpu_probe_pass_span_supported(), 1);
    assert_eq!(__crcbl_web_gpu_probe_pass_span(7), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();

    let mut expected = vec![
        "CreateQuerySet",
        "CreateBuffer",
        "CreateShaderModule",
        "CreateBindGroupLayout",
        "CreateBindGroup",
        "CreatePipelineLayout",
        "CreateComputePipeline",
    ];
    for submit in 0..PROBE_PASS_SPAN_SUBMITS {
        expected.push("CreateCommandEncoder");
        if submit == 0 {
            expected.push("ResetQuerySet");
        }
        for _ in 0..PROBE_PASS_SPAN_PASSES {
            expected.push("BeginComputePass");
            expected.push("EndComputePass");
        }
        for _ in 0..PROBE_PASS_SPAN_PASSES {
            expected.push("BeginComputePass");
            expected.push("BindComputePipeline");
            expected.push("BindGroup");
            expected.push("Dispatch");
            expected.push("EndComputePass");
        }
        expected.push("Finish");
        expected.push("Submit");
    }
    expected.push("QueryResults");
    assert_eq!(names, expected);

    assert_eq!(
        frame[0],
        Command::CreateQuerySet {
            set: PROBE_PASS_SPAN_SET,
            label: Some("crcbl-webgpu pass-span set".into()),
            kind: QueryKind::Timestamp,
            count: PROBE_PASS_SPAN_QUERIES,
        }
    );
    // The first empty pass of the first submission, and the first busy one:
    // the two differ in what they record and in nothing else, which is what
    // makes the difference between their spans attributable to the work.
    let idle = names
        .iter()
        .position(|name| *name == "BeginComputePass")
        .expect("the frame opens a pass");
    assert_eq!(
        frame[idle],
        Command::BeginComputePass {
            label: Some(PROBE_PASS_SPAN_PASS_LABEL.into()),
            timestamp_writes: Some(PassTimestampWrites {
                set: PROBE_PASS_SPAN_SET,
                beginning_of_pass: probe_pass_span_query(0, false, 0),
                end_of_pass: probe_pass_span_query(0, false, 0) + 1,
            }),
        }
    );
    let busy = idle + (PROBE_PASS_SPAN_PASSES as usize) * 2;
    assert_eq!(
        frame[busy],
        Command::BeginComputePass {
            label: Some(PROBE_PASS_SPAN_PASS_LABEL.into()),
            timestamp_writes: Some(PassTimestampWrites {
                set: PROBE_PASS_SPAN_SET,
                beginning_of_pass: probe_pass_span_query(0, true, 0),
                end_of_pass: probe_pass_span_query(0, true, 0) + 1,
            }),
        }
    );
    assert_eq!(frame[busy + 3], Command::Dispatch { x: 7, y: 1, z: 1 });

    // Every pass in the frame names a distinct pair, covering the set.
    let mut written: Vec<u32> = frame
        .iter()
        .filter_map(|command| match command {
            Command::BeginComputePass {
                timestamp_writes: Some(writes),
                ..
            } => Some([writes.beginning_of_pass, writes.end_of_pass]),
            _ => None,
        })
        .flatten()
        .collect();
    written.sort_unstable();
    assert_eq!(written, (0..PROBE_PASS_SPAN_QUERIES).collect::<Vec<u32>>());

    assert_eq!(
        frame[frame.len() - 1],
        Command::QueryResults {
            set: PROBE_PASS_SPAN_SET,
            first_query: 0,
            query_count: PROBE_PASS_SPAN_QUERIES,
        }
    );
    assert_eq!(__crcbl_web_gpu_probe_pass_span_state(), PASS_SPAN_WAITING);

    // And the answer reaches the bytes exports. Sequence: the enumeration
    // spent 0 and the device request 1, so the frame above starts at 2 and
    // the awaited read is its last command.
    let read = 2 + (frame.len() as u64) - 1;
    let ticks: Vec<u64> = (0..u64::from(PROBE_PASS_SPAN_QUERIES))
        .map(|query| 1_000 + query)
        .collect();
    let mut replies = ReplyWriter::new();
    replies.query_results(read, PROBE_PASS_SPAN_SET, 0, &ticks);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_pass_span_state(), PASS_SPAN_READY);
    let len = __crcbl_web_gpu_probe_pass_span_len() as usize;
    assert_eq!(len, ticks.len() * 8);
    let ptr = __crcbl_web_gpu_probe_pass_span_ptr();
    assert!(!ptr.is_null());
    // SAFETY: the length above is the probe's own, and nothing has called
    // back into wasm since it was read.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    let read_back: Vec<u64> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|word| u64::from_le_bytes(*word))
        .collect();
    assert_eq!(read_back, ticks);
}
