use super::shim::{
    __crcbl_web_gpu_probe_depth, __crcbl_web_gpu_probe_depth_bytes_len,
    __crcbl_web_gpu_probe_depth_bytes_ptr, __crcbl_web_gpu_probe_depth_poll,
    __crcbl_web_gpu_probe_depth_reason_len, __crcbl_web_gpu_probe_depth_reason_ptr,
    __crcbl_web_gpu_probe_depth_state,
};
use super::*;
use crate::probe::tests::{deliver, export_reason, open_device, take_frame};
use crate::probe::{PROBE, PROBE_INDIRECT_DRAW_IMAGE};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The depth probe's bytes, read the way JS reads them.
fn depth_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_depth_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_depth_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the depth probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::depth` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **Every depth handle is generation eight**, a generation past the indirect
/// probe's `7 << 32` and every probe before it: the atlas, its view, the host
/// buffer, the command buffer, the queue and the readback are all live at once
/// and none may land in another probe's slot in the shared page.
#[test]
fn the_depth_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_DEPTH_IMAGE.to_bits(),
        PROBE_DEPTH_IMAGE_VIEW.to_bits(),
        PROBE_DEPTH_BUFFER.to_bits(),
        PROBE_DEPTH_COMMAND_BUFFER.to_bits(),
        PROBE_DEPTH_QUEUE.to_bits(),
        PROBE_DEPTH_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 8, "every depth handle is generation eight");
    }
    // A generation clear of the indirect probe (`7 << 32`), the nearest
    // neighbour.
    assert_ne!(
        PROBE_DEPTH_IMAGE.to_bits(),
        PROBE_INDIRECT_DRAW_IMAGE.to_bits()
    );
}

/// **The copy names the depth plane and the whole subresource**, which is
/// what WebGPU permits and nothing else: an `'all'` aspect or a partial
/// region is refused by the replayer or by the browser, and either way the
/// atlas comes back as nothing.
#[test]
fn the_depth_copy_names_the_depth_aspect_of_the_whole_subresource() {
    let copy = probe_depth_copy();
    assert_eq!(copy.image_subresource.aspect, ImageAspect::DEPTH);
    assert_eq!(copy.image_offset, Offset3d { x: 0, y: 0, z: 0 });
    assert_eq!(
        copy.image_extent,
        Extent3d::d2(PROBE_DEPTH_SIZE, PROBE_DEPTH_SIZE)
    );
    // Tightly packed, and the row that produces is already aligned to
    // WebGPU's `bytesPerRow` rule — a fixed number in the specification
    // rather than a limit anything reports, and one the seam has no padding
    // field to satisfy any other way.
    const BYTES_PER_ROW_ALIGNMENT: u32 = 256;
    assert_eq!(copy.buffer_row_length, 0);
    assert_eq!(
        PROBE_DEPTH_SIZE * 4 % BYTES_PER_ROW_ALIGNMENT,
        0,
        "a depth32float row {PROBE_DEPTH_SIZE} texels wide must already be aligned"
    );
}

/// The depth half: **one export, a whole frame** that clears a `depth32float`
/// atlas and copies its depth plane out. No pipeline and no draw — the clear
/// is the write.
#[test]
fn the_depth_export_encodes_the_clear_pass_and_the_plane_copy() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_depth(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the frame clears a depth attachment and copies its plane out"
    );
    let want = probe_depth_copy();
    assert!(
        commands.iter().any(|command| matches!(
            command,
            Command::CopyImageToBuffer {
                buffer,
                buffer_offset,
                buffer_row_length,
                buffer_image_height,
                image,
                image_subresource,
                image_offset,
                image_extent,
            } if *buffer == want.buffer
                && *buffer_offset == want.buffer_offset
                && *buffer_row_length == want.buffer_row_length
                && *buffer_image_height == want.buffer_image_height
                && *image == want.image
                && *image_subresource == want.image_subresource
                && *image_offset == want.image_offset
                && *image_extent == want.image_extent
        )),
        "the frame carries the depth-plane copy field for field"
    );
    // The pass has NO colour attachment and a stored depth one. Both halves
    // matter: a colour attachment beside it would make the readback a colour
    // readback, and a discarded depth attachment leaves the plane undefined.
    let pass = commands
        .iter()
        .find_map(|command| match command {
            Command::BeginRenderPass {
                color_attachments,
                depth_stencil_attachment,
                ..
            } => Some((color_attachments.clone(), *depth_stencil_attachment)),
            _ => None,
        })
        .expect("the frame begins a render pass");
    assert!(pass.0.is_empty(), "the depth pass has no colour attachment");
    assert_eq!(pass.1, Some(probe_depth_attachment()));
}

/// A depth request before a device opens is refused and encodes nothing.
#[test]
fn a_depth_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_depth(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_UNASKED);
}

/// The whole depth exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying [`PROBE_DEPTH_CLEAR`] for every texel, which
/// reaches the bytes exports. A `cargo test` has no `navigator.gpu`, so the
/// replayer is stood in for by a `ReplyWriter`.
#[test]
fn the_depth_readback_reaches_the_bytes_exports_as_the_cleared_depth() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_depth(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_depth_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_DEPTH_READBACK,
        }]
    );

    let texels = (PROBE_DEPTH_SIZE as usize) * (PROBE_DEPTH_SIZE as usize);
    let mut cleared = Vec::new();
    for _ in 0..texels {
        cleared.extend_from_slice(&PROBE_DEPTH_CLEAR.to_le_bytes());
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_DEPTH_READBACK, &cleared);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_READY);
    assert_eq!(depth_bytes(), cleared);
    // The clear value is neither of the two numbers an unwritten depth plane
    // holds, which is what makes the gate's comparison evidence.
    const { assert!(PROBE_DEPTH_CLEAR > 0.0 && PROBE_DEPTH_CLEAR < 1.0) };
}

/// A `ReadbackFailed` naming the poll's sequence ends the depth probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_depth_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_DEPTH_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the depth
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_depth_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_DEPTH_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackPending` for the poll's sequence still drops the depth probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_depth_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_DEPTH_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

/// The depth probe's `Failed` reaches the ABI: the state export answers
/// [`DEPTH_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_depth_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().depth = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_depth_state(), DEPTH_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_depth_reason_ptr,
            __crcbl_web_gpu_probe_depth_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
