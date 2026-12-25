use super::shim::{
    __crcbl_web_gpu_probe_indirect_draw, __crcbl_web_gpu_probe_indirect_draw_bytes_len,
    __crcbl_web_gpu_probe_indirect_draw_bytes_ptr, __crcbl_web_gpu_probe_indirect_draw_poll,
    __crcbl_web_gpu_probe_indirect_draw_reason_len, __crcbl_web_gpu_probe_indirect_draw_reason_ptr,
    __crcbl_web_gpu_probe_indirect_draw_state,
};
use super::*;
use crate::probe::tests::{deliver, export_reason, open_device, take_frame};
use crate::probe::{
    PROBE, PROBE_DRAW_IMAGE, PROBE_DRAW_READBACK, PROBE_READBACK_CLEAR_BYTES, PROBE_READBACK_SIZE,
    ReadbackState,
};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The indirect probe's bytes, read the way JS reads them —
/// [`draw_bytes`]'s indirect sibling.
fn indirect_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_indirect_draw_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_indirect_draw_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the indirect probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::indirect` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}
/// **Every indirect handle is a generation past every other probe's** — the
/// point of `7 << 32`: the indirect frame has an image, a view, three buffers,
/// a shader module, a pipeline layout, a pipeline, a command buffer, a queue
/// and a readback live at once, and none may land in another probe's slot in
/// the shared page. The three buffers share the generation but not the index.
#[test]
fn the_indirect_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_INDIRECT_DRAW_IMAGE.to_bits(),
        PROBE_INDIRECT_DRAW_IMAGE_VIEW.to_bits(),
        PROBE_INDIRECT_DRAW_BUFFER.to_bits(),
        PROBE_INDIRECT_DRAW_ARGS_BUFFER.to_bits(),
        PROBE_INDIRECT_DRAW_INDEX_BUFFER.to_bits(),
        PROBE_INDIRECT_DRAW_SHADER_MODULE.to_bits(),
        PROBE_INDIRECT_DRAW_PIPELINE_LAYOUT.to_bits(),
        PROBE_INDIRECT_DRAW_PIPELINE.to_bits(),
        PROBE_INDIRECT_DRAW_COMMAND_BUFFER.to_bits(),
        PROBE_INDIRECT_DRAW_QUEUE.to_bits(),
        PROBE_INDIRECT_DRAW_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 7, "every indirect handle is generation seven");
    }
    // The three buffers are distinct by index within the shared generation.
    assert_ne!(
        PROBE_INDIRECT_DRAW_BUFFER.to_bits(),
        PROBE_INDIRECT_DRAW_ARGS_BUFFER.to_bits()
    );
    assert_ne!(
        PROBE_INDIRECT_DRAW_ARGS_BUFFER.to_bits(),
        PROBE_INDIRECT_DRAW_INDEX_BUFFER.to_bits()
    );
    // And a generation clear of the draw probe it mirrors.
    assert_ne!(
        PROBE_INDIRECT_DRAW_IMAGE.to_bits(),
        PROBE_DRAW_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_INDIRECT_DRAW_READBACK.to_bits(),
        PROBE_DRAW_READBACK.to_bits()
    );
}
/// The indirect half: **one export, a whole frame** that fills the args and
/// index buffers with `WriteBuffer`, then clears, binds the pipeline and index
/// buffer, and records a `DrawIndexedIndirect` — the draw probe's frame with
/// the draw made indirect. The two writes land before the encoder so
/// `queue.writeBuffer` is ordered ahead of the submit that reads them.
#[test]
fn the_indirect_export_encodes_the_writes_the_bind_and_the_indirect_draw() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_indirect_draw(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateBuffer",
            "CreateBuffer",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "WriteBuffer",
            "WriteBuffer",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "BindIndexBuffer",
            "DrawIndexedIndirect",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame builds the pipeline, fills the buffers, binds and draws indirect, then reads back"
    );
    // The args write carries the padded pair and its decoy, and the indirect
    // draw reads them from offset 0 at the padded stride.
    assert!(commands.contains(&Command::WriteBuffer {
        buffer: PROBE_INDIRECT_DRAW_ARGS_BUFFER,
        offset: 0,
        data: PROBE_INDIRECT_DRAW_ARGS_BYTES.to_vec(),
    }));
    assert!(commands.contains(&Command::DrawIndexedIndirect {
        buffer: PROBE_INDIRECT_DRAW_ARGS_BUFFER,
        offset: 0,
        draw_count: PROBE_INDIRECT_DRAW_DRAWS,
        stride: PROBE_INDIRECT_DRAW_STRIDE,
    }));
}
/// **The args buffer is laid out so that a replayer which ignored the stride
/// cannot leave the draw colour** — which is the whole of what the browser
/// gate's indirect group holds
/// `Capability::IndirectArgumentPaddedStride`'s `Support::Yes` to, asserted
/// here on the bytes rather than trusted from a comment.
///
/// Three offsets and one rule: the structure at 0 and the decoy one *tight*
/// stride in have `indexCount == 0`, and only the structure at
/// [`PROBE_INDIRECT_DRAW_STRIDE`] has the fullscreen triangle's three indices. A
/// walk at the tight stride, a draw count of one, or no draw at all
/// therefore all leave the clear.
///
/// **What turns it red.** The stride shrinking to the tight one, so the
/// padded and decoy structures become the same words; the drawing structure
/// moving to offset 0, which a tight walk would reach too; the decoy growing
/// a draw, which would make a tight walk pass; or the buffer no longer
/// covering the last offset the walk lands on, which WebGPU refuses rather
/// than draws.
#[test]
fn only_the_structure_at_the_padded_stride_draws_the_triangle() {
    let index_count = |at: u32| -> u32 {
        let at = at as usize;
        u32::from_le_bytes(
            PROBE_INDIRECT_DRAW_ARGS_BYTES[at..at + 4]
                .try_into()
                .expect("four bytes of an argument structure"),
        )
    };

    // Both constants are literals, so this one settles before the test runs
    // — which is the earliest a stride that stopped being padded can be
    // caught, and clippy asks for it in this form rather than as an
    // assertion nothing can fail at runtime.
    const {
        assert!(
            PROBE_INDIRECT_DRAW_STRIDE > PROBE_INDIRECT_DRAW_TIGHT_STRIDE,
            "the stride the draw walks at must be wider than the structure, or nothing about \
             it is padded"
        );
    }
    assert_eq!(
        PROBE_INDIRECT_DRAW_STRIDE % 4,
        0,
        "every offset the walk lands on is an indirectOffset, which WebGPU requires to be a \
         multiple of four"
    );
    assert_eq!(
        PROBE_INDIRECT_DRAW_ARGS_BYTES.len() as u32,
        PROBE_INDIRECT_DRAW_STRIDE * (PROBE_INDIRECT_DRAW_DRAWS - 1)
            + PROBE_INDIRECT_DRAW_TIGHT_STRIDE,
        "the buffer must cover the last structure the padded walk reads and no more, or the \
         browser refuses the draw instead of making it"
    );

    assert_eq!(
        index_count(0),
        0,
        "the first structure must draw nothing, or the picture is the same whatever the \
         stride was"
    );
    assert_eq!(
        index_count(PROBE_INDIRECT_DRAW_TIGHT_STRIDE),
        0,
        "the decoy a tightly packed walk lands on must draw nothing, or that walk leaves the \
         draw colour too and the gate cannot tell the two apart"
    );
    assert_eq!(
        index_count(PROBE_INDIRECT_DRAW_STRIDE),
        3,
        "the structure at the padded stride is the only one that draws, and it draws the \
         fullscreen triangle's three indices"
    );
}
/// **A device has to have opened first**, the draw probe's ordering rule:
/// every command the frame carries is a device method.
#[test]
fn an_indirect_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_indirect_draw(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(
        __crcbl_web_gpu_probe_indirect_draw_state(),
        INDIRECT_DRAW_UNASKED
    );
}
/// The whole indirect exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the drawn pixels — which reach the bytes exports as
/// the draw colour, proving the indirect draw put exactly what a direct draw
/// would. The browser gate's path with the replayer replaced by a
/// `ReplyWriter`, as a `cargo test` has no `navigator.gpu`.
#[test]
fn the_indirect_readback_reaches_the_bytes_exports_as_the_drawn_colour() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_indirect_draw(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(
        __crcbl_web_gpu_probe_indirect_draw_state(),
        INDIRECT_DRAW_REQUESTED
    );

    assert_eq!(__crcbl_web_gpu_probe_indirect_draw_poll(), 1);
    assert_eq!(
        __crcbl_web_gpu_probe_indirect_draw_state(),
        INDIRECT_DRAW_WAITING
    );
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_INDIRECT_DRAW_READBACK,
        }]
    );

    let mut drawn = Vec::new();
    for _ in 0..(PROBE_READBACK_SIZE * PROBE_READBACK_SIZE) {
        drawn.extend_from_slice(&PROBE_INDIRECT_DRAW_COLOR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_INDIRECT_DRAW_READBACK, &drawn);
    deliver(replies.bytes());

    assert_eq!(
        __crcbl_web_gpu_probe_indirect_draw_state(),
        INDIRECT_DRAW_READY
    );
    assert_eq!(indirect_bytes(), drawn);
    assert_eq!(&indirect_bytes()[..4], PROBE_INDIRECT_DRAW_COLOR_BYTES);
    // The draw colour is not the clear the pass loaded with — the whole
    // evidence the gate reads back from the browser.
    assert_ne!(PROBE_INDIRECT_DRAW_COLOR_BYTES, PROBE_READBACK_CLEAR_BYTES);
}
/// A `ReadbackPending` for the poll's sequence drops the indirect probe back
/// to `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s
/// pending arm.
#[test]
fn a_readback_pending_reply_drops_the_indirect_probe_back_to_pending() {
    let mut indirect = ReadbackState::Waiting { sequence: 7 };
    let advanced = indirect.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_INDIRECT_DRAW_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(indirect, ReadbackState::Pending);
}
/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_indirect_bytes_into_ready() {
    let mut indirect = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![255, 0, 0, 255];
    let advanced = indirect.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_INDIRECT_DRAW_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(indirect, ReadbackState::Ready { bytes });
}
/// A `ReadbackFailed` naming the poll's sequence ends the indirect draw probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_indirect_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_INDIRECT_DRAW_READBACK,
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
/// A `ReadbackFailed` naming **another** probe's sequence leaves the indirect draw
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn an_indirect_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_INDIRECT_DRAW_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// The indirect draw probe's `Failed` reaches the ABI: the state export answers
/// [`INDIRECT_DRAW_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_indirect_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().indirect = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(
        __crcbl_web_gpu_probe_indirect_draw_state(),
        INDIRECT_DRAW_FAILED
    );
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_indirect_draw_reason_ptr,
            __crcbl_web_gpu_probe_indirect_draw_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
