use super::shim::{
    __crcbl_web_gpu_probe_occlusion, __crcbl_web_gpu_probe_occlusion_bytes_len,
    __crcbl_web_gpu_probe_occlusion_bytes_ptr, __crcbl_web_gpu_probe_occlusion_poll,
    __crcbl_web_gpu_probe_occlusion_reason_len, __crcbl_web_gpu_probe_occlusion_reason_ptr,
    __crcbl_web_gpu_probe_occlusion_state, __crcbl_web_gpu_probe_occlusion_values_len,
    __crcbl_web_gpu_probe_occlusion_values_ptr, __crcbl_web_gpu_probe_occlusion_values_state,
};
use super::*;
use crate::probe::PROBE;
use crate::probe::tests::{deliver, export_reason, open_device, take_frame};
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The occlusion probe's readback bytes, read the way JS reads them.
fn occlusion_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_occlusion_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_occlusion_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the occlusion probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::occlusion` bytes,
    // which nothing between the two calls above can have moved — neither
    // export allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// The occlusion probe's direct-read values, read the way JS reads them.
fn occlusion_values() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_occlusion_values_len() as usize;
    let ptr = __crcbl_web_gpu_probe_occlusion_values_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the occlusion probe answered a values length with no pointer"
    );
    // SAFETY: as `occlusion_bytes`, on `Probe::occlusion_values`.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// An occlusion request before a device opens is refused and encodes nothing.
#[test]
fn an_occlusion_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_occlusion(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_UNASKED);
    assert_eq!(
        __crcbl_web_gpu_probe_occlusion_values_state(),
        OCCLUSION_VALUES_UNASKED
    );
}

/// **The setup frame is the whole spine, in the order a caller records it.**
///
/// The set, the two buffers, the sentinel upload, the encoder, the reset over
/// the whole range, the resolve over the sentinel, the copy, the finish, the
/// submit, the readback request and the direct-read ask — and the reset is in
/// there although WebGPU has no reset, because the seam requires every caller
/// to record one and a frame that skipped it would not be the frame a caller
/// writes.
#[test]
fn the_occlusion_export_encodes_the_whole_query_spine() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_occlusion(), 1);
    let frame = take_frame();
    let names: Vec<&str> = frame.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateQuerySet",
            "CreateBuffer",
            "CreateBuffer",
            "WriteBuffer",
            "CreateCommandEncoder",
            "ResetQuerySet",
            "ResolveQuerySet",
            "CopyBufferToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
            "QueryResults",
        ],
    );
    assert_eq!(
        frame[0],
        Command::CreateQuerySet {
            set: PROBE_OCCLUSION_SET,
            label: Some("crcbl-webgpu occlusion set".into()),
            kind: QueryKind::Occlusion,
            count: PROBE_OCCLUSION_QUERIES,
        }
    );
    assert_eq!(
        frame[6],
        Command::ResolveQuerySet {
            set: PROBE_OCCLUSION_SET,
            first_query: 0,
            query_count: PROBE_OCCLUSION_QUERIES,
            dst: PROBE_OCCLUSION_RESOLVE_BUFFER,
            dst_offset: 0,
        }
    );
    assert_eq!(
        frame[11],
        Command::QueryResults {
            set: PROBE_OCCLUSION_SET,
            first_query: 0,
            query_count: PROBE_OCCLUSION_QUERIES,
        }
    );
    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_REQUESTED);
    assert_eq!(
        __crcbl_web_gpu_probe_occlusion_values_state(),
        OCCLUSION_VALUES_WAITING
    );
}

/// **The sentinel covers the whole destination**, so a resolve that reached
/// only part of it leaves the rest saying so rather than reading as a zero the
/// resolve wrote. And the sentinel is not zero, which is the value the gate
/// asserts the resolve produces.
#[test]
fn the_occlusion_sentinel_covers_the_destination_and_is_not_the_answer() {
    let sentinel = probe_occlusion_sentinel_bytes();
    assert_eq!(sentinel.len() as u64, PROBE_OCCLUSION_BYTES);
    assert_eq!(sentinel.len() as u64, probe_occlusion_copy().size);
    assert_eq!(
        sentinel.len() as u64,
        probe_occlusion_resolve_buffer_desc().size
    );
    assert!(
        sentinel
            .iter()
            .all(|byte| *byte == PROBE_OCCLUSION_SENTINEL)
    );
    assert_ne!(PROBE_OCCLUSION_SENTINEL, 0);
}

/// **The resolve destination carries the usage WebGPU demands of one.**
/// `QUERY_RESOLVE` is the bit the replayer refuses a resolve without, and the
/// two transfer bits are what let the sentinel in and the values out.
#[test]
fn the_occlusion_resolve_destination_is_usable_as_one() {
    let desc = probe_occlusion_resolve_buffer_desc();
    assert!(desc.usage.contains(BufferUsage::QUERY_RESOLVE));
    assert!(desc.usage.contains(BufferUsage::TRANSFER_DST));
    assert!(desc.usage.contains(BufferUsage::TRANSFER_SRC));
    assert_eq!(desc.memory, MemoryLocation::DeviceLocal);
    // And the readback buffer is a separate one, because WebGPU lets
    // `MAP_READ` combine with `COPY_DST` and nothing else.
    assert_ne!(PROBE_OCCLUSION_RESOLVE_BUFFER, PROBE_OCCLUSION_BUFFER);
    assert_eq!(
        probe_occlusion_buffer_desc().memory,
        MemoryLocation::HostReadback
    );
}

/// The whole occlusion exchange through the exports alone: request, poll, a
/// `ReadbackReady` carrying zeros for every query, and a `QueryResults`
/// carrying the same values the other way. A `cargo test` has no
/// `navigator.gpu`, so the replayer is stood in for by a `ReplyWriter` — which
/// is why this proves the state machine and the browser gate proves the value.
#[test]
fn both_occlusion_reads_reach_their_exports_as_the_values_the_browser_answered() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_occlusion(), 1);
    let setup = take_frame();
    // The direct-read ask is the frame's last command, and the poll below is
    // the next command on the channel.
    let values_sequence = 1 + setup.len() as u64;
    let poll_sequence = 2 + setup.len() as u64;

    assert_eq!(__crcbl_web_gpu_probe_occlusion_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_OCCLUSION_READBACK,
        }]
    );

    let resolved = vec![0u8; PROBE_OCCLUSION_BYTES as usize];
    let values = vec![0u64; PROBE_OCCLUSION_QUERIES as usize];
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_OCCLUSION_READBACK, &resolved);
    replies.query_results(values_sequence, PROBE_OCCLUSION_SET, 0, &values);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_READY);
    assert_eq!(occlusion_bytes(), resolved);
    assert_eq!(
        __crcbl_web_gpu_probe_occlusion_values_state(),
        OCCLUSION_VALUES_READY
    );
    assert_eq!(
        occlusion_values().len() as u64,
        PROBE_OCCLUSION_BYTES,
        "one little-endian u64 per query"
    );
    assert!(occlusion_values().iter().all(|byte| *byte == 0));
}

/// **A direct read the replayer could not serve answers an empty list**, and
/// that is the only way `Reply::QueryResults` can say so — so the exports must
/// not report it as a `READY` with values. The state is `READY` and the length
/// is zero, which is what the gate distinguishes.
#[test]
fn an_unservable_direct_read_answers_ready_with_no_values() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_occlusion(), 1);
    let values_sequence = 1 + take_frame().len() as u64;

    let mut replies = ReplyWriter::new();
    replies.query_results(values_sequence, PROBE_OCCLUSION_SET, 0, &[]);
    deliver(replies.bytes());

    assert_eq!(
        __crcbl_web_gpu_probe_occlusion_values_state(),
        OCCLUSION_VALUES_READY
    );
    assert_eq!(__crcbl_web_gpu_probe_occlusion_values_len(), 0);
    assert!(occlusion_values().is_empty());
}

/// A `ReadbackFailed` naming the poll's sequence ends the occlusion probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_occlusion_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_OCCLUSION_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(advanced);
    assert_eq!(
        probe,
        ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        }
    );
}

/// A `ReadbackFailed` naming **another** probe's sequence leaves the occlusion
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn an_occlusion_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_OCCLUSION_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackPending` for the poll's sequence still drops the occlusion probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_occlusion_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_OCCLUSION_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

/// The occlusion probe's `Failed` reaches the ABI: the state export answers
/// [`OCCLUSION_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_occlusion_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().occlusion = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_occlusion_state(), OCCLUSION_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_occlusion_reason_ptr,
            __crcbl_web_gpu_probe_occlusion_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
