use super::shim::{
    __crcbl_web_gpu_probe_draw, __crcbl_web_gpu_probe_draw_bytes_len,
    __crcbl_web_gpu_probe_draw_bytes_ptr, __crcbl_web_gpu_probe_draw_poll,
    __crcbl_web_gpu_probe_draw_reason_len, __crcbl_web_gpu_probe_draw_reason_ptr,
    __crcbl_web_gpu_probe_draw_state,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{
    deliver, export_reason, grant, granted, open_device, take_frame, waiting_replies,
};
use crate::probe::{
    DEVICE_WAITING, PROBE, PROBE_GRAPHICS_PIPELINE, PROBE_IMAGE, PROBE_READBACK,
    PROBE_READBACK_CLEAR_BYTES, PROBE_READBACK_SIZE, ReadbackState,
};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The draw probe's bytes, read the way JS reads them.
fn draw_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_draw_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_draw_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(!ptr.is_null(), "the draw answered a length with no pointer");
    // SAFETY: `ptr` and `len` are this thread's `Probe::draw` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}
/// **Every draw handle is a generation past every other probe's**, which is
/// the whole point of `2 << 32`: the draw frame has an image, a view, a
/// buffer, a shader module, a pipeline layout, a pipeline, a command buffer, a
/// queue and a readback all live at once, and none of them may land in the
/// slot the readback or graphics-pipeline probe (both at `1 << 32`) files its
/// own resources under in the shared page.
#[test]
fn the_draw_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_DRAW_IMAGE.to_bits(),
        PROBE_DRAW_IMAGE_VIEW.to_bits(),
        PROBE_DRAW_BUFFER.to_bits(),
        PROBE_DRAW_SHADER_MODULE.to_bits(),
        PROBE_DRAW_PIPELINE_LAYOUT.to_bits(),
        PROBE_DRAW_PIPELINE.to_bits(),
        PROBE_DRAW_COMMAND_BUFFER.to_bits(),
        PROBE_DRAW_QUEUE.to_bits(),
        PROBE_DRAW_READBACK.to_bits(),
    ] {
        assert_eq!(bits, 2 << 32, "every draw handle is generation two");
    }
    // The graphics-pipeline probe (group R) and the readback probe (group S)
    // both sit at `1 << 32`, so the draw probe is one generation clear of both.
    assert_ne!(
        PROBE_DRAW_PIPELINE.to_bits(),
        PROBE_GRAPHICS_PIPELINE.to_bits()
    );
    assert_ne!(PROBE_DRAW_IMAGE.to_bits(), PROBE_IMAGE.to_bits());
    assert_ne!(PROBE_DRAW_READBACK.to_bits(), PROBE_READBACK.to_bits());
}
/// The draw half: **one export, a whole frame** that clears and then draws.
/// The pipeline's three resources come first, then the encoder and a render
/// pass that clears — and, unlike the readback probe's clear-only pass, binds
/// the pipeline and draws before the copy, the finish, the submit and the
/// `request_readback` that the poll will chase.
#[test]
fn the_draw_export_encodes_the_pipeline_the_clear_the_bind_and_the_draw() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_draw(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "Draw",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame builds the pipeline, then clears, binds, draws and reads back"
    );
    // The two commands the draw arms add inside the pass, verbatim: the bind
    // names the draw pipeline, and the draw is three vertices of one instance
    // — the fullscreen triangle.
    assert!(commands.contains(&Command::BindGraphicsPipeline {
        pipeline: PROBE_DRAW_PIPELINE,
    }));
    assert!(commands.contains(&Command::Draw {
        vertices: 0..3,
        instances: 0..1,
    }));
}
/// **Nothing waits on the setup frame**: every command in it is caller-
/// allocated and answered by nothing, so the wait belongs to the poll, not
/// here — a registered wait would hold a slot for a reply never coming.
#[test]
fn the_draw_setup_frame_registers_no_wait_because_the_poll_is_what_is_awaited() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_draw(), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_REQUESTED);
}
/// **A device has to have opened first**, the readback probe's ordering rule:
/// every command the frame carries is a device method.
#[test]
fn a_draw_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_draw(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_UNASKED);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_draw(), 0);
    assert_eq!(take_frame().len(), 1);
}
/// The whole draw exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the drawn pixels — which reach the bytes exports
/// as the draw colour. This is the browser gate's path with the replayer
/// replaced by a `ReplyWriter`, as a `cargo test` has no `navigator.gpu`.
#[test]
fn the_draw_readback_reaches_the_bytes_exports_as_the_drawn_colour() {
    // `open_device` spends sequences 0 (the adapter) and 1 (the device), so
    // the setup frame starts at 2 and the poll that follows it is the command
    // after the frame's own — read the length off the frame rather than
    // hard-wiring it so a later command added to the frame does not silently
    // point the reply at the wrong sequence.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_draw(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_draw_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_DRAW_READBACK,
        }]
    );

    let mut drawn = Vec::new();
    for _ in 0..(PROBE_READBACK_SIZE * PROBE_READBACK_SIZE) {
        drawn.extend_from_slice(&PROBE_DRAW_COLOR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_DRAW_READBACK, &drawn);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_READY);
    assert_eq!(draw_bytes(), drawn);
    assert_eq!(&draw_bytes()[..4], PROBE_DRAW_COLOR_BYTES);
    // The draw colour is not the clear's byte form the pass loaded with —
    // the whole evidence the gate reads back from the browser. The draw
    // probe's clear shares the readback probe's channels, so its bytes are
    // `PROBE_READBACK_CLEAR_BYTES`.
    assert_ne!(PROBE_DRAW_COLOR_BYTES, PROBE_READBACK_CLEAR_BYTES);
}
/// A `ReadbackPending` for the poll's sequence drops the draw back to
/// `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s pending
/// arm, tested at the enum because the sequence is known there.
#[test]
fn a_readback_pending_reply_drops_the_draw_back_to_pending() {
    let mut draw = ReadbackState::Waiting { sequence: 7 };
    let advanced = draw.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_DRAW_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(draw, ReadbackState::Pending);
}
/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_draw_bytes_into_ready() {
    let mut draw = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![255, 0, 0, 255];
    let advanced = draw.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_DRAW_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(draw, ReadbackState::Ready { bytes });
}
/// A reply for another sequence leaves the draw waiting, exactly as it leaves
/// every other probe: one channel carries every probe's replies, and each
/// takes only its own.
#[test]
fn a_draw_probe_ignores_a_reply_for_another_sequence() {
    let mut draw = ReadbackState::Waiting { sequence: 7 };
    let advanced = draw.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_DRAW_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(draw, ReadbackState::Waiting { sequence: 7 });
}
/// A `ReadbackFailed` naming the poll's sequence ends the draw probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_draw_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_DRAW_READBACK,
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
/// A `ReadbackFailed` naming **another** probe's sequence leaves the draw
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_draw_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_DRAW_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// The draw probe's `Failed` reaches the ABI: the state export answers
/// [`DRAW_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_draw_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().draw = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_draw_state(), DRAW_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_draw_reason_ptr,
            __crcbl_web_gpu_probe_draw_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
