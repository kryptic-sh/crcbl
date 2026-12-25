use super::shim::{
    __crcbl_web_gpu_probe_stencil, __crcbl_web_gpu_probe_stencil_bytes_len,
    __crcbl_web_gpu_probe_stencil_bytes_ptr, __crcbl_web_gpu_probe_stencil_poll,
    __crcbl_web_gpu_probe_stencil_reason_len, __crcbl_web_gpu_probe_stencil_reason_ptr,
    __crcbl_web_gpu_probe_stencil_state,
};
use super::*;
use crate::probe::tests::{deliver, export_reason, open_device, take_frame, wgsl_colour};
use crate::probe::{PROBE, PROBE_DEPTH_IMAGE};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The stencil probe's bytes, read the way JS reads them.
fn stencil_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_stencil_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_stencil_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the stencil probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::stencil` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **The shader paints the two colours the gate tells apart, on the right
/// sides of the `select`.**
///
/// The whole `select(…)` is matched rather than the two colours separately:
/// with the arms swapped each colour is still present, the shader still
/// compiles, and the probe reports the exact opposite of what happened.
#[test]
fn the_stencil_wgsl_paints_the_colours_the_gate_asserts() {
    let select = format!(
        "select({}, {}, vertex < 3u)",
        wgsl_colour(PROBE_STENCIL_SECOND_BYTES),
        wgsl_colour(PROBE_STENCIL_FIRST_BYTES),
    );
    assert!(
        PROBE_STENCIL_WGSL.contains(&select),
        "the WGSL gives vertices 0..3 the first colour and 3..6 the second: {PROBE_STENCIL_WGSL}"
    );
}

/// **The clear the pass loads with is the background byte for byte**, so a
/// texel no draw reached reads back as the value the gate calls "neither
/// reference took effect" rather than as something near it.
#[test]
fn the_stencil_clear_is_the_background_colour_the_gate_asserts() {
    let clear = probe_stencil_clear_value();
    for (channel, byte) in clear.color.iter().zip(PROBE_STENCIL_BACKGROUND_BYTES) {
        let encoded = (channel * 255.0).round() as u8;
        assert_eq!(encoded, byte, "the clear encodes to the background bytes");
    }
    assert_eq!(clear.stencil, PROBE_STENCIL_CLEARED);
}

/// **No two of the three colours are a channel permutation of each other**,
/// so a path that swapped `r` and `b` on the way out cannot turn one reading
/// into another — which would make the probe report a pass for a failure.
/// Each channel is also a mid-tone, away from the `0` and `255` an untouched
/// or saturated one reads as.
#[test]
fn the_three_stencil_colours_survive_a_channel_swap() {
    let sorted = |bytes: [u8; 4]| {
        let mut rgb = [bytes[0], bytes[1], bytes[2]];
        rgb.sort_unstable();
        rgb
    };
    let background = sorted(PROBE_STENCIL_BACKGROUND_BYTES);
    let first = sorted(PROBE_STENCIL_FIRST_BYTES);
    let second = sorted(PROBE_STENCIL_SECOND_BYTES);
    assert_ne!(background, first);
    assert_ne!(background, second);
    assert_ne!(first, second);
    for bytes in [
        PROBE_STENCIL_BACKGROUND_BYTES,
        PROBE_STENCIL_FIRST_BYTES,
        PROBE_STENCIL_SECOND_BYTES,
    ] {
        let [r, g, b, a] = bytes;
        assert_eq!(a, 255, "every colour is opaque");
        assert!(
            r != g && g != b && r != b,
            "the three channels differ: {bytes:?}"
        );
        for channel in [r, g, b] {
            assert!(
                channel > 0 && channel < 255,
                "every channel is a mid-tone: {bytes:?}"
            );
        }
    }
}

/// **Every stencil handle is generation nine**, a generation past the depth
/// probe's `8 << 32` and every probe before it: the two images, their two
/// views, the readback buffer, the command buffer, the queue and the readback
/// are all live at once and none may land in another probe's slot in the
/// shared page.
#[test]
fn the_stencil_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_STENCIL_IMAGE.to_bits(),
        PROBE_STENCIL_IMAGE_VIEW.to_bits(),
        PROBE_STENCIL_PLANE_IMAGE.to_bits(),
        PROBE_STENCIL_PLANE_VIEW.to_bits(),
        PROBE_STENCIL_BUFFER.to_bits(),
        PROBE_STENCIL_SHADER_MODULE.to_bits(),
        PROBE_STENCIL_PIPELINE_LAYOUT.to_bits(),
        PROBE_STENCIL_PIPELINE.to_bits(),
        PROBE_STENCIL_COMMAND_BUFFER.to_bits(),
        PROBE_STENCIL_QUEUE.to_bits(),
        PROBE_STENCIL_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 9, "every stencil handle is generation nine");
    }
    // The two images and the two views share a generation, so their indices
    // are what keeps them apart.
    assert_ne!(
        PROBE_STENCIL_IMAGE.to_bits(),
        PROBE_STENCIL_PLANE_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_STENCIL_IMAGE_VIEW.to_bits(),
        PROBE_STENCIL_PLANE_VIEW.to_bits()
    );
    // A generation clear of the depth probe (`8 << 32`), the nearest
    // neighbour.
    assert_ne!(PROBE_STENCIL_IMAGE.to_bits(), PROBE_DEPTH_IMAGE.to_bits());
}

/// **The pipeline compares `Equal`, writes no stencil back, and carries no
/// reference of its own to compete with the pass's.**
///
/// Each of those is load-bearing: a comparison other than `Equal` would let
/// the miss through, and a non-zero write mask would let the first draw
/// change the plane the second is tested against. The reference is absent by
/// construction — `StencilState` has no such field — so what is checkable
/// here is the other half: both of the probe's values differ from
/// [`stencil::INITIAL_REFERENCE`](crcbl_hal::stencil::INITIAL_REFERENCE),
/// which is what a pass whose `setStencilReference` never arrived would
/// compare against.
#[test]
fn the_stencil_pipeline_can_only_be_satisfied_by_the_per_pass_reference() {
    let stencil = probe_stencil_pipeline_desc()
        .depth_stencil
        .and_then(|ds| ds.stencil)
        .expect("the stencil pipeline has a stencil state");
    assert_eq!(stencil.front, stencil.back);
    assert_eq!(stencil.front.compare, CompareOp::Equal);
    assert_eq!(stencil.write_mask, 0, "nothing writes the plane back");
    assert_eq!(stencil.read_mask, PROBE_STENCIL_READ_MASK);
    // The two values are distinct, so each of the gate's three readings has
    // exactly one cause.
    assert_ne!(PROBE_STENCIL_CLEARED, PROBE_STENCIL_MISS);
    // And neither is the initial reference a fresh pass holds, so a probe
    // whose references never arrived cannot look like one whose did.
    assert_ne!(PROBE_STENCIL_CLEARED, crcbl_hal::stencil::INITIAL_REFERENCE);
    assert_ne!(PROBE_STENCIL_MISS, crcbl_hal::stencil::INITIAL_REFERENCE);
}

/// The stencil half: **one export, a whole frame** whose two draws are each
/// preceded by a `SetStencilReference`, in that order — and whose first one
/// comes before the pipeline bind, so a replayer that reset the reference on
/// a bind would show up in the readback.
#[test]
fn the_stencil_export_encodes_a_reference_before_each_draw() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_stencil(), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateImage",
            "CreateImageView",
            "CreateImage",
            "CreateImageView",
            "CreateBuffer",
            "CreateShaderModule",
            "CreatePipelineLayout",
            "CreateGraphicsPipeline",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "SetStencilReference",
            "BindGraphicsPipeline",
            "Draw",
            "SetStencilReference",
            "Draw",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "each draw is preceded by its own stencil reference"
    );
    // The values and their order, which the name list above cannot see. The
    // matching reference comes first: reversing the two would make "the
    // stencil test is not enabled" and "both references were applied" produce
    // the same texel.
    let references: Vec<u32> = commands
        .iter()
        .filter_map(|command| match command {
            Command::SetStencilReference { reference } => Some(*reference),
            _ => None,
        })
        .collect();
    assert_eq!(references, vec![PROBE_STENCIL_CLEARED, PROBE_STENCIL_MISS]);
    // The two draws cover the same triangle from different vertex ranges, so
    // the colour is the only thing that differs between them.
    let draws: Vec<(u32, u32)> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Draw { vertices, .. } => Some((vertices.start, vertices.end)),
            _ => None,
        })
        .collect();
    assert_eq!(draws, vec![(0, 3), (3, 6)]);
    // The pass clears the stencil plane and stores it, and has the colour
    // target the copy afterwards reads.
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
    assert_eq!(pass.0, vec![probe_stencil_color_attachment()]);
    assert_eq!(pass.1, Some(probe_stencil_attachment()));
}

/// A stencil request before a device opens is refused and encodes nothing.
#[test]
fn a_stencil_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_stencil(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_UNASKED);
}

/// The whole stencil exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the first draw's colour for every texel, which
/// reaches the bytes exports. A `cargo test` has no `navigator.gpu`, so the
/// replayer is stood in for by a `ReplyWriter` — which is why this proves the
/// state machine and the browser gate proves the value.
#[test]
fn the_stencil_readback_reaches_the_bytes_exports_as_the_first_draws_colour() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_stencil(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_stencil_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_STENCIL_READBACK,
        }]
    );

    let texels = (PROBE_STENCIL_SIZE as usize) * (PROBE_STENCIL_SIZE as usize);
    let mut masked = Vec::new();
    for _ in 0..texels {
        masked.extend_from_slice(&PROBE_STENCIL_FIRST_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_STENCIL_READBACK, &masked);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_READY);
    assert_eq!(stencil_bytes(), masked);
    assert_eq!(&stencil_bytes()[..4], PROBE_STENCIL_FIRST_BYTES);
}

/// A `ReadbackFailed` naming the poll's sequence ends the stencil probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_stencil_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_STENCIL_READBACK,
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

/// A `ReadbackFailed` naming **another** probe's sequence leaves the stencil
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_stencil_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_STENCIL_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}

/// A `ReadbackPending` for the poll's sequence still drops the stencil probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_stencil_back_to_pending() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_STENCIL_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, ReadbackState::Pending);
}

/// The stencil probe's `Failed` reaches the ABI: the state export answers
/// [`STENCIL_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_stencil_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().stencil = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_stencil_state(), STENCIL_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_stencil_reason_ptr,
            __crcbl_web_gpu_probe_stencil_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
