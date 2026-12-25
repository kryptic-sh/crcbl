use super::shim::{
    __crcbl_web_gpu_probe_fill, __crcbl_web_gpu_probe_fill_bytes_len,
    __crcbl_web_gpu_probe_fill_bytes_ptr, __crcbl_web_gpu_probe_fill_poll,
    __crcbl_web_gpu_probe_fill_reason_len, __crcbl_web_gpu_probe_fill_reason_ptr,
    __crcbl_web_gpu_probe_fill_state,
};
use super::*;
use crate::probe::tests::{deliver, export_reason, open_device, take_frame};
use crate::probe::{
    PROBE, PROBE_COPY_CHAIN_HOST_BUFFER, PROBE_COPY_CHAIN_PIPELINE, PROBE_COPY_CHAIN_READBACK,
    PROBE_COPY_CHAIN_SHADER_MODULE, PROBE_COPY_CHAIN_STORAGE_BUFFER, ReadbackState,
};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The fill probe's bytes, read the way JS reads them.
fn fill_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_fill_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_fill_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(!ptr.is_null(), "the fill answered a length with no pointer");
    // SAFETY: `ptr` and `len` are this thread's `Probe::fill` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}
/// **Every fill handle is generation four and distinct from the copy chain's**
/// — the two probes share generation 4 and the kinds they both use are given
/// distinct indices, so their live resources never collide in the shared page.
#[test]
fn the_fill_handles_are_generation_four_and_distinct_from_the_copychain() {
    for bits in [
        PROBE_FILL_STORAGE_BUFFER.to_bits(),
        PROBE_FILL_HOST_BUFFER.to_bits(),
        PROBE_FILL_SHADER_MODULE.to_bits(),
        PROBE_FILL_BIND_GROUP_LAYOUT.to_bits(),
        PROBE_FILL_BIND_GROUP.to_bits(),
        PROBE_FILL_PIPELINE_LAYOUT.to_bits(),
        PROBE_FILL_PIPELINE.to_bits(),
        PROBE_FILL_COMMAND_BUFFER.to_bits(),
        PROBE_FILL_QUEUE.to_bits(),
        PROBE_FILL_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 4, "every fill handle is generation four");
    }
    // The buffer kind is shared with the copy chain (which uses indices 0 and
    // 1), so the fill's two buffers take 2 and 3 and must not collide.
    for (fill, chain) in [
        (
            PROBE_FILL_STORAGE_BUFFER.to_bits(),
            PROBE_COPY_CHAIN_STORAGE_BUFFER.to_bits(),
        ),
        (
            PROBE_FILL_HOST_BUFFER.to_bits(),
            PROBE_COPY_CHAIN_HOST_BUFFER.to_bits(),
        ),
        (
            PROBE_FILL_SHADER_MODULE.to_bits(),
            PROBE_COPY_CHAIN_SHADER_MODULE.to_bits(),
        ),
        (
            PROBE_FILL_PIPELINE.to_bits(),
            PROBE_COPY_CHAIN_PIPELINE.to_bits(),
        ),
        (
            PROBE_FILL_READBACK.to_bits(),
            PROBE_COPY_CHAIN_READBACK.to_bits(),
        ),
    ] {
        assert_ne!(fill, chain, "a fill handle collides with the copy chain's");
    }
}
/// The fill half: **one export, a whole frame** that dispatches a pattern into
/// a storage buffer, zeroes its first half with a `clear_buffer`, and copies it
/// out. The `ClearBuffer` between the pass and the copy is the point.
#[test]
fn the_fill_export_encodes_the_dispatch_the_fill_and_the_copy() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_fill(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateBuffer",
            "CreateBuffer",
            "CreateShaderModule",
            "CreateBindGroupLayout",
            "CreateBindGroup",
            "CreatePipelineLayout",
            "CreateComputePipeline",
            "CreateCommandEncoder",
            "BeginComputePass",
            "BindComputePipeline",
            "BindGroup",
            "Dispatch",
            "EndComputePass",
            "ClearBuffer",
            "CopyBufferToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame dispatches, fills half the buffer to zero, then copies and reads back"
    );
    // The fill zeroes exactly the first half of the storage buffer.
    assert!(commands.contains(&Command::ClearBuffer {
        buffer: PROBE_FILL_STORAGE_BUFFER,
        offset: 0,
        size: PROBE_FILL_ZEROED_BYTES,
    }));
}
/// A fill request before a device opens is refused and encodes nothing.
#[test]
fn a_fill_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_fill(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_UNASKED);
}
/// The whole fill exchange through the exports alone: a `ReadbackReady`
/// carrying the first half zeroed and the second half still the pattern, which
/// reaches the bytes exports and is what the gate checks.
#[test]
fn the_fill_readback_reaches_the_bytes_exports_zeroed_then_pattern() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_fill(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_fill_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_FILL_READBACK,
        }]
    );

    // The bytes a real `clearBuffer` over the first half would leave: zeros to
    // `PROBE_FILL_ZEROED_BYTES`, then the dispatch's pattern for the rest.
    let total = (PROBE_FILL_SLOTS as usize) * 4;
    let zeroed = PROBE_FILL_ZEROED_BYTES as usize;
    let mut filled = vec![0u8; zeroed];
    while filled.len() < total {
        filled.extend_from_slice(&PROBE_FILL_PATTERN_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_FILL_READBACK, &filled);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_READY);
    let bytes = fill_bytes();
    assert_eq!(bytes, filled);
    assert!(
        bytes[..zeroed].iter().all(|&byte| byte == 0),
        "the fill zeroed its whole sub-range"
    );
    assert_eq!(&bytes[zeroed..zeroed + 4], PROBE_FILL_PATTERN_BYTES);
    // The pattern is a value a zero fill cannot leave — the evidence the fill
    // stopped at its size and did not zero the whole buffer.
    assert_ne!(PROBE_FILL_PATTERN_BYTES, [0, 0, 0, 0]);
}
/// A `ReadbackFailed` naming the poll's sequence ends the fill probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_fill_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_FILL_READBACK,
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
/// A `ReadbackFailed` naming **another** probe's sequence leaves the fill
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_fill_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_FILL_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// A `ReadbackPending` for the poll's sequence still drops the fill probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_fill_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_FILL_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}
/// The fill probe's `Failed` reaches the ABI: the state export answers
/// [`FILL_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_fill_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().fill = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_fill_state(), FILL_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_fill_reason_ptr,
            __crcbl_web_gpu_probe_fill_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
