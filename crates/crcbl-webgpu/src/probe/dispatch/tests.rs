use super::shim::{
    __crcbl_web_gpu_probe_dispatch, __crcbl_web_gpu_probe_dispatch_bytes_len,
    __crcbl_web_gpu_probe_dispatch_bytes_ptr, __crcbl_web_gpu_probe_dispatch_poll,
    __crcbl_web_gpu_probe_dispatch_reason_len, __crcbl_web_gpu_probe_dispatch_reason_ptr,
    __crcbl_web_gpu_probe_dispatch_state,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{
    deliver, export_reason, grant, granted, open_device, take_frame, waiting_replies,
};
use crate::probe::{
    DEVICE_WAITING, PROBE, PROBE_COMPUTE_PIPELINE, PROBE_DRAW_BUFFER, PROBE_DRAW_READBACK,
    ReadbackState,
};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The dispatch probe's bytes, read the way JS reads them.
fn compute_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_dispatch_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_dispatch_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the dispatch answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::compute` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}
/// **Every dispatch handle is a generation past every other probe's**, which
/// is the whole point of `3 << 32`: the dispatch frame has two buffers, a
/// shader, a bind-group layout, a bind group, a pipeline layout, a pipeline, a
/// command buffer, a queue and a readback all live at once, and none of them
/// may land in the slot the readback (`1 << 32`) or draw (`2 << 32`) probe
/// files its own resources under in the shared page. The two buffers are the
/// one case that shares a type, so they differ by index within generation 3.
#[test]
fn the_dispatch_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_HOST_BUFFER.to_bits(),
        PROBE_DISPATCH_SHADER_MODULE.to_bits(),
        PROBE_DISPATCH_BIND_GROUP_LAYOUT.to_bits(),
        PROBE_DISPATCH_BIND_GROUP.to_bits(),
        PROBE_DISPATCH_PIPELINE_LAYOUT.to_bits(),
        PROBE_DISPATCH_PIPELINE.to_bits(),
        PROBE_DISPATCH_COMMAND_BUFFER.to_bits(),
        PROBE_DISPATCH_QUEUE.to_bits(),
        PROBE_DISPATCH_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 3, "every dispatch handle is generation three");
    }
    // The two buffers share a kind, so they must not share bits.
    assert_ne!(
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits(),
        PROBE_DISPATCH_HOST_BUFFER.to_bits()
    );
    // A generation clear of both the readback probe (`1 << 32`) and the draw
    // probe (`2 << 32`).
    assert_ne!(
        PROBE_DISPATCH_STORAGE_BUFFER.to_bits(),
        PROBE_DRAW_BUFFER.to_bits()
    );
    assert_ne!(
        PROBE_DISPATCH_PIPELINE.to_bits(),
        PROBE_COMPUTE_PIPELINE.to_bits()
    );
    assert_ne!(
        PROBE_DISPATCH_READBACK.to_bits(),
        PROBE_DRAW_READBACK.to_bits()
    );
}
/// The dispatch half: **one export, a whole frame** that dispatches into a
/// storage buffer and copies it out. The two buffers and the pipeline's four
/// resources come first, then the encoder and a compute pass that binds the
/// pipeline, binds the storage group and dispatches before the buffer→buffer
/// copy, the finish, the submit and the `request_readback` the poll chases.
#[test]
fn the_compute_export_encodes_the_pipeline_the_bind_and_the_dispatch() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_dispatch(), 1);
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
            "CopyBufferToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame builds the pipeline, then binds, dispatches and reads back"
    );
    // The three commands the dispatch arms add inside the pass, verbatim: the
    // pipeline bind names the dispatch pipeline, the group binds the storage
    // buffer at slot 0 with no dynamic offsets, and the dispatch is one
    // workgroup in each dimension.
    assert!(commands.contains(&Command::BindComputePipeline {
        pipeline: PROBE_DISPATCH_PIPELINE,
    }));
    assert!(commands.contains(&Command::BindGroup {
        slot: 0,
        group: PROBE_DISPATCH_BIND_GROUP,
        dynamic_offsets: Vec::new(),
        layout: PROBE_DISPATCH_PIPELINE_LAYOUT,
    }));
    assert!(commands.contains(&Command::Dispatch { x: 1, y: 1, z: 1 }));
}
/// **Nothing waits on the setup frame**: every command in it is caller-
/// allocated and answered by nothing, so the wait belongs to the poll, not
/// here — [`the_draw_setup_frame_registers_no_wait_because_the_poll_is_what_is_awaited`]'s
/// rule on the dispatch's frame.
#[test]
fn the_compute_setup_frame_registers_no_wait_because_the_poll_is_what_is_awaited() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_dispatch(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(__crcbl_web_gpu_probe_dispatch_state(), DISPATCH_REQUESTED);
}
/// **A device has to have opened first**, the readback probe's ordering rule:
/// every command the frame carries is a device method.
#[test]
fn a_compute_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_dispatch(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_dispatch_state(), DISPATCH_UNASKED);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_dispatch(), 0);
    assert_eq!(take_frame().len(), 1);
}
/// The whole dispatch exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the dispatched pattern — which reaches the bytes
/// exports. This is the browser gate's path with the replayer replaced by a
/// `ReplyWriter`, as a `cargo test` has no `navigator.gpu`.
#[test]
fn the_compute_readback_reaches_the_bytes_exports_as_the_dispatch_pattern() {
    // `open_device` spends sequences 0 and 1, so the setup frame starts at 2
    // and the poll follows it — read the length off the frame rather than
    // hard-wiring it, so a later command added to the frame does not point the
    // reply at the wrong sequence.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_dispatch(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_dispatch_state(), DISPATCH_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_dispatch_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_dispatch_state(), DISPATCH_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_DISPATCH_READBACK,
        }]
    );

    let mut written = Vec::new();
    for _ in 0..PROBE_DISPATCH_SLOTS {
        written.extend_from_slice(&PROBE_DISPATCH_PATTERN_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_DISPATCH_READBACK, &written);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_dispatch_state(), DISPATCH_READY);
    assert_eq!(compute_bytes(), written);
    assert_eq!(&compute_bytes()[..4], PROBE_DISPATCH_PATTERN_BYTES);
    // The pattern is a value a zero-initialised buffer cannot hold — the whole
    // evidence the gate reads back from the browser.
    assert_ne!(PROBE_DISPATCH_PATTERN_BYTES, [0, 0, 0, 0]);
}
/// A `ReadbackPending` for the poll's sequence drops the dispatch back to
/// `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s
/// pending arm.
#[test]
fn a_readback_pending_reply_drops_the_dispatch_back_to_pending() {
    let mut compute = ReadbackState::Waiting { sequence: 7 };
    let advanced = compute.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_DISPATCH_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(compute, ReadbackState::Pending);
}
/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_dispatch_bytes_into_ready() {
    let mut compute = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![0xEF, 0xBE, 0xAD, 0xDE];
    let advanced = compute.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_DISPATCH_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(compute, ReadbackState::Ready { bytes });
}
/// A reply for another sequence leaves the dispatch waiting, exactly as it
/// leaves every other probe.
#[test]
fn a_compute_probe_ignores_a_reply_for_another_sequence() {
    let mut compute = ReadbackState::Waiting { sequence: 7 };
    let advanced = compute.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_DISPATCH_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(compute, ReadbackState::Waiting { sequence: 7 });
}
/// A `ReadbackFailed` naming the poll's sequence ends the dispatch probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_dispatch_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_DISPATCH_READBACK,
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
/// A `ReadbackFailed` naming **another** probe's sequence leaves the dispatch
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_dispatch_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_DISPATCH_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// The dispatch probe's `Failed` reaches the ABI: the state export answers
/// [`DISPATCH_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_dispatch_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().compute = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_dispatch_state(), DISPATCH_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_dispatch_reason_ptr,
            __crcbl_web_gpu_probe_dispatch_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
