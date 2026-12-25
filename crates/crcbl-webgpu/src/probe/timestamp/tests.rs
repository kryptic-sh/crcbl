use crcbl_hal::DeviceCaps;

use super::shim::{
    __crcbl_web_gpu_probe_timestamp, __crcbl_web_gpu_probe_timestamp_len,
    __crcbl_web_gpu_probe_timestamp_ptr, __crcbl_web_gpu_probe_timestamp_state,
    __crcbl_web_gpu_probe_timestamp_supported,
};
use super::*;
use crate::probe::DEVICE_OPENED;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{deliver, device_caps, grant, granted, open_device, take_frame};
use crate::{Command, ReplyWriter};

/// **A device without `timestamp-query` encodes nothing at all**, and says
/// which of the two reasons that was.
///
/// The distinction the export exists for: a probe that quietly did nothing
/// and a browser that cannot serve one read the same from outside, so the
/// supported flag is what the gate reads to tell "this browser has no
/// timestamps" from "the request never happened". A set of another kind
/// encoded here instead would let the whole group pass while proving nothing
/// about timestamps.
#[test]
fn a_timestamp_request_without_the_feature_encodes_nothing_and_says_why() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_timestamp_supported(), 0);
    assert_eq!(__crcbl_web_gpu_probe_timestamp(), 0);
    assert!(take_frame().is_empty(), "a refused request encodes nothing");
    assert_eq!(
        __crcbl_web_gpu_probe_timestamp_state(),
        TIMESTAMP_UNSUPPORTED
    );
    assert_eq!(__crcbl_web_gpu_probe_timestamp_len(), 0);
}

/// **The timed frame is a pass that names both of its queries, and the read
/// that follows it** — the whole of `Capability::TimestampQuery` on this
/// backend, as a command stream.
///
/// The set, the encoder, the reset the seam requires of every caller, the
/// pass carrying its [`PassTimestampWrites`], the finish, the submit and the
/// direct read. The pass command is asserted whole rather than by name: a
/// `BeginComputePass` that arrived with `timestamp_writes: None` would give
/// the same command names and replay as a pass that runs and measures
/// nothing, which is the outcome this capability was refused over.
#[test]
fn the_timestamp_export_encodes_a_pass_that_names_both_its_queries() {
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

    assert_eq!(__crcbl_web_gpu_probe_timestamp_supported(), 1);
    assert_eq!(__crcbl_web_gpu_probe_timestamp(), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateQuerySet",
            "CreateCommandEncoder",
            "ResetQuerySet",
            "BeginComputePass",
            "EndComputePass",
            "Finish",
            "Submit",
            "QueryResults",
        ],
    );
    assert_eq!(
        frame[0],
        Command::CreateQuerySet {
            set: PROBE_TIMESTAMP_SET,
            label: Some("crcbl-webgpu timestamp set".into()),
            kind: QueryKind::Timestamp,
            count: PROBE_TIMESTAMP_QUERIES,
        }
    );
    assert_eq!(
        frame[3],
        Command::BeginComputePass {
            label: Some("crcbl-webgpu timed pass".into()),
            timestamp_writes: Some(PassTimestampWrites {
                set: PROBE_TIMESTAMP_SET,
                beginning_of_pass: 0,
                end_of_pass: 1,
            }),
        }
    );
    assert_eq!(
        frame[7],
        Command::QueryResults {
            set: PROBE_TIMESTAMP_SET,
            first_query: 0,
            query_count: PROBE_TIMESTAMP_QUERIES,
        }
    );
    assert_eq!(__crcbl_web_gpu_probe_timestamp_state(), TIMESTAMP_WAITING);

    // And the answer reaches the bytes exports, in the order it was sent:
    // the opening tick first, the closing one second.
    let mut replies = ReplyWriter::new();
    // Sequence 9: the enumeration spent 0 and the device request 1, then
    // the seven commands of the frame above, so the awaited read is ninth.
    replies.query_results(9, PROBE_TIMESTAMP_SET, 0, &[41, 99]);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_timestamp_state(), TIMESTAMP_READY);
    assert_eq!(__crcbl_web_gpu_probe_timestamp_len(), 16);
    let ptr = __crcbl_web_gpu_probe_timestamp_ptr();
    assert!(!ptr.is_null());
    // SAFETY: the length above is the probe's own, and nothing has called
    // back into wasm since it was read.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, 16) };
    let ticks: Vec<u64> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|word| u64::from_le_bytes(*word))
        .collect();
    assert_eq!(ticks, vec![41, 99]);
}
