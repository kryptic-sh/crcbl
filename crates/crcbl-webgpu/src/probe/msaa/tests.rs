use super::shim::{
    __crcbl_web_gpu_probe_msaa, __crcbl_web_gpu_probe_msaa_bytes_len,
    __crcbl_web_gpu_probe_msaa_bytes_ptr, __crcbl_web_gpu_probe_msaa_poll,
    __crcbl_web_gpu_probe_msaa_reason_len, __crcbl_web_gpu_probe_msaa_reason_ptr,
    __crcbl_web_gpu_probe_msaa_samples, __crcbl_web_gpu_probe_msaa_state,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{
    deliver, device_caps, export_reason, grant, granted, open_device, take_frame,
};
use crate::probe::{DEVICE_OPENED, PROBE, PROBE_STENCIL_IMAGE};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};
use crcbl_hal::{DeviceCaps, Features, Limits};

/// The MSAA probe's bytes, read the way JS reads them.
fn msaa_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_msaa_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_msaa_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the MSAA probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::msaa` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}

/// **The clear and the poison are not a channel permutation of each other**,
/// so a path that swapped `r` and `b` on the way out cannot turn "the resolve
/// was dropped" into "the resolve ran". Each colour channel is a mid-tone,
/// away from the `0` and `255` an untouched or saturated one reads as, and the
/// two alphas differ so a resolve that left alpha alone is its own reading.
#[test]
fn the_msaa_clear_and_poison_survive_a_channel_swap() {
    let sorted = |bytes: [u8; 4]| {
        let mut channels = bytes;
        channels.sort_unstable();
        channels
    };
    assert_ne!(
        sorted(PROBE_MSAA_CLEAR_BYTES),
        sorted(PROBE_MSAA_POISON_BYTES)
    );
    assert_ne!(PROBE_MSAA_CLEAR_BYTES[3], PROBE_MSAA_POISON_BYTES[3]);
    for bytes in [PROBE_MSAA_CLEAR_BYTES, PROBE_MSAA_POISON_BYTES] {
        let [r, g, b, _] = bytes;
        assert!(
            r != g && g != b && r != b,
            "the three colour channels differ: {bytes:?}"
        );
        for channel in [r, g, b] {
            assert!(
                channel > 0 && channel < 255,
                "every colour channel is a mid-tone: {bytes:?}"
            );
        }
    }
    // And every channel is far enough from its counterpart that a resolve
    // which wrote one channel and dropped another is visible rather than
    // arguable.
    for (clear, poison) in PROBE_MSAA_CLEAR_BYTES
        .iter()
        .zip(PROBE_MSAA_POISON_BYTES.iter())
    {
        assert!(
            clear.abs_diff(*poison) > 16,
            "{clear} and {poison} are too close to tell apart"
        );
    }
}

/// The clear value the pass carries is the bytes the gate asserts, through
/// the one conversion between them.
#[test]
fn the_msaa_clear_is_the_colour_the_gate_asserts() {
    let clear = probe_msaa_clear_value();
    for (channel, byte) in clear.color.iter().zip(PROBE_MSAA_CLEAR_BYTES) {
        let encoded = (channel * 255.0).round() as u8;
        assert_eq!(encoded, byte, "the clear encodes to the asserted bytes");
    }
}

/// The prime covers the **whole** resolve target with the poison, in the
/// channel order the readback compares in. A prime that covered less would
/// leave the uncovered part undefined, and an undefined byte that happened to
/// equal the clear reads as a resolve that ran.
#[test]
fn the_msaa_prime_is_the_poison_over_the_whole_target() {
    let prime = probe_msaa_prime_bytes();
    assert_eq!(prime.len() as u64, PROBE_MSAA_BYTES);
    assert_eq!(prime.len() as u64, probe_msaa_prime_buffer_desc().size);
    assert_eq!(prime.len() as u64, probe_msaa_buffer_desc().size);
    for texel in prime.as_chunks::<4>().0 {
        assert_eq!(*texel, PROBE_MSAA_POISON_BYTES);
    }
}

/// **A row of the copy is a multiple of 256 bytes, and there is more than one
/// of them.** The first is what `copyBufferToTexture` and
/// `copyTextureToBuffer` both require of a tightly packed copy; the second is
/// what makes a resolve that wrote only row zero fail here.
#[test]
fn the_msaa_copy_rows_are_aligned_and_there_is_more_than_one() {
    assert_eq!((PROBE_MSAA_WIDTH as usize) * 4 % 256, 0);
    const { assert!(PROBE_MSAA_HEIGHT > 1) };
    assert_eq!(
        PROBE_MSAA_BYTES,
        u64::from(PROBE_MSAA_WIDTH) * u64::from(PROBE_MSAA_HEIGHT) * 4
    );
}

/// **Every MSAA handle is generation ten**, a generation past the stencil
/// probe's `9 << 32` and every probe before it: the two images, their two
/// views, the two buffers, the command buffer, the queue and the readback are
/// all live at once and none may land in another probe's slot in the shared
/// page.
#[test]
fn the_msaa_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_MSAA_IMAGE.to_bits(),
        PROBE_MSAA_RESOLVE_IMAGE.to_bits(),
        PROBE_MSAA_IMAGE_VIEW.to_bits(),
        PROBE_MSAA_RESOLVE_VIEW.to_bits(),
        PROBE_MSAA_PRIME_BUFFER.to_bits(),
        PROBE_MSAA_BUFFER.to_bits(),
        PROBE_MSAA_COMMAND_BUFFER.to_bits(),
        PROBE_MSAA_QUEUE.to_bits(),
        PROBE_MSAA_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 10, "every MSAA handle is generation ten");
    }
    // The pairs that share a generation are kept apart by their indices.
    assert_ne!(
        PROBE_MSAA_IMAGE.to_bits(),
        PROBE_MSAA_RESOLVE_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_MSAA_IMAGE_VIEW.to_bits(),
        PROBE_MSAA_RESOLVE_VIEW.to_bits()
    );
    assert_ne!(
        PROBE_MSAA_PRIME_BUFFER.to_bits(),
        PROBE_MSAA_BUFFER.to_bits()
    );
    // A generation clear of the stencil probe (`9 << 32`), the nearest
    // neighbour.
    assert_ne!(PROBE_MSAA_IMAGE.to_bits(), PROBE_STENCIL_IMAGE.to_bits());
}

/// **The multisampled target is the only multisampled thing, and the resolve
/// target is the only one anything copies.** Both halves are what make the
/// readback mean something: a single-sampled source would make the resolve a
/// no-op the gate could not see, and a multisampled destination is a transfer
/// source WebGPU has no usage bit for.
#[test]
fn the_msaa_source_is_multisampled_and_only_the_resolve_target_is_copied() {
    let source = probe_msaa_image_desc();
    let target = probe_msaa_resolve_image_desc();
    assert_eq!(source.samples, PROBE_MSAA_SAMPLES);
    const { assert!(PROBE_MSAA_SAMPLES > 1) };
    assert_eq!(source.usage, ImageUsage::COLOR_ATTACHMENT);
    assert_eq!(target.samples, 1);
    assert!(target.usage.contains(ImageUsage::COLOR_ATTACHMENT));
    assert!(target.usage.contains(ImageUsage::TRANSFER_DST));
    assert!(target.usage.contains(ImageUsage::TRANSFER_SRC));
    assert_eq!(source.extent, target.extent);
    assert_eq!(source.format, target.format);
    // Both copies name the resolve target, never the multisampled source.
    assert_eq!(probe_msaa_prime_copy().image, PROBE_MSAA_RESOLVE_IMAGE);
    assert_eq!(probe_msaa_copy().image, PROBE_MSAA_RESOLVE_IMAGE);
}

/// The MSAA half: **one export, a whole frame** whose pass has no draws at
/// all and whose one attachment names the primed target as its resolve.
#[test]
fn the_msaa_export_encodes_a_clear_that_resolves_into_the_primed_target() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_msaa(), 1);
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
            "CreateBuffer",
            "WriteBuffer",
            "CreateCommandEncoder",
            "CopyBufferToImage",
            "BeginRenderPass",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "RequestReadback",
        ],
        "the prime lands before the pass, and the pass has no contents"
    );
    // The whole claim of the probe: the pass's one attachment is the
    // multisampled view, and it names the single-sampled one as its resolve.
    let pass = commands
        .iter()
        .find_map(|command| match command {
            Command::BeginRenderPass {
                color_attachments, ..
            } => Some(color_attachments.clone()),
            _ => None,
        })
        .expect("the frame begins a render pass");
    assert_eq!(pass, vec![probe_msaa_color_attachment()]);
    assert_eq!(pass[0].view, PROBE_MSAA_IMAGE_VIEW);
    assert_eq!(pass[0].resolve, Some(PROBE_MSAA_RESOLVE_VIEW));
    // And the prime really carries the poison, rather than an empty write
    // that would leave the target undefined.
    let written = commands
        .iter()
        .find_map(|command| match command {
            Command::WriteBuffer { buffer, data, .. } => Some((*buffer, data.clone())),
            _ => None,
        })
        .expect("the frame writes the prime buffer");
    assert_eq!(written.0, PROBE_MSAA_PRIME_BUFFER);
    assert_eq!(written.1, probe_msaa_prime_bytes());
}

/// An MSAA request before a device opens is refused and encodes nothing.
#[test]
fn an_msaa_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_msaa(), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_UNASKED);
    assert_eq!(__crcbl_web_gpu_probe_msaa_samples(), 0);
}

/// The whole MSAA exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the clear colour for every texel, which reaches
/// the bytes exports. A `cargo test` has no `navigator.gpu`, so the replayer
/// is stood in for by a `ReplyWriter` — which is why this proves the state
/// machine and the browser gate proves the value.
#[test]
fn the_msaa_readback_reaches_the_bytes_exports_as_the_clear_colour() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_msaa_samples(), PROBE_MSAA_SAMPLES);
    assert_eq!(__crcbl_web_gpu_probe_msaa(), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_msaa_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_MSAA_READBACK,
        }]
    );

    let mut resolved = Vec::new();
    while (resolved.len() as u64) < PROBE_MSAA_BYTES {
        resolved.extend_from_slice(&PROBE_MSAA_CLEAR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_MSAA_READBACK, &resolved);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_READY);
    assert_eq!(msaa_bytes(), resolved);
    assert_eq!(&msaa_bytes()[..4], PROBE_MSAA_CLEAR_BYTES);
}

/// A `ReadbackFailed` naming the poll's sequence ends the MSAA probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_msaa_poll_carries_its_reason_into_failed() {
    let mut probe = GatedReadbackState::Active(ReadbackState::Waiting { sequence: 7 });
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_MSAA_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(advanced);
    assert_eq!(
        probe,
        GatedReadbackState::Active(ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        })
    );
}

/// A `ReadbackFailed` naming **another** probe's sequence leaves the MSAA
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn an_msaa_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = GatedReadbackState::Active(ReadbackState::Waiting { sequence: 7 });
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_MSAA_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(
        probe,
        GatedReadbackState::Active(ReadbackState::Waiting { sequence: 7 })
    );
}

/// A `ReadbackPending` for the poll's sequence still drops the MSAA probe
/// back to `Pending`, so the next frame polls again — the arm the failure
/// arm was added above.
#[test]
fn a_readback_pending_reply_drops_the_msaa_back_to_pending() {
    let mut probe = GatedReadbackState::Active(ReadbackState::Waiting { sequence: 7 });
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_MSAA_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(probe, GatedReadbackState::Active(ReadbackState::Pending));
}

/// The MSAA probe's `Failed` reaches the ABI: the state export answers
/// [`MSAA_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_msaa_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().msaa = GatedReadbackState::Active(ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        });
    });
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_msaa_reason_ptr,
            __crcbl_web_gpu_probe_msaa_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}

/// **A device below [`PROBE_MSAA_SAMPLES`] leaves the group unexercised, not
/// passed.** Nothing goes on the stream, the state says why, and the sample
/// count the device reported is readable — so the gate can name the number
/// rather than guess at the reason.
#[test]
fn a_device_below_the_probes_sample_count_encodes_nothing_and_says_what_it_reported() {
    grant(&granted("one sample only"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(
        1,
        &DeviceCaps {
            features: Features::COMPUTE,
            limits: Limits {
                max_sample_count: 1,
                ..device_caps().limits
            },
        },
    );
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_eq!(__crcbl_web_gpu_probe_msaa_samples(), 1);
    assert_eq!(__crcbl_web_gpu_probe_msaa(), 0);
    assert_eq!(__crcbl_web_gpu_probe_msaa_state(), MSAA_UNSUPPORTED);
    // And there is nothing to poll for either, so a gate that polls blindly
    // cannot put a command on the stream for a frame that was never encoded.
    assert_eq!(__crcbl_web_gpu_probe_msaa_poll(), 0);
    assert_eq!(
        take_frame(),
        vec![],
        "an unsupported device leaves the stream empty"
    );
}
