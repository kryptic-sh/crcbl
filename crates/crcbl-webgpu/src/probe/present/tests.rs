use super::shim::{
    __crcbl_web_gpu_probe_present, __crcbl_web_gpu_probe_present_bytes_len,
    __crcbl_web_gpu_probe_present_bytes_ptr, __crcbl_web_gpu_probe_present_poll,
    __crcbl_web_gpu_probe_present_reason_len, __crcbl_web_gpu_probe_present_reason_ptr,
    __crcbl_web_gpu_probe_present_state,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{
    deliver, export_reason, grant, granted, open_device, take_frame, waiting_replies,
};
use crate::probe::{
    DEVICE_WAITING, PROBE, PROBE_DRAW_IMAGE, PROBE_FILL_READBACK, PROBE_READBACK_SIZE,
    PROBE_SURFACE, ReadbackState,
};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The present probe's bytes, read the way JS reads them.
fn present_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_present_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_present_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the present answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::present` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}
/// **Every present handle is a generation past every other probe's**, which is
/// the whole point of `5 << 32`: the present frame has a surface, a swapchain,
/// an image, a view, a buffer, a command buffer, a queue and a readback all
/// live at once, and none of them may land in the slot the copy-chain or fill
/// probe (both at `4 << 32`) files its own resources under in the shared page.
#[test]
fn the_present_handles_are_a_generation_past_every_other_probe() {
    for bits in [
        PROBE_PRESENT_SURFACE.to_bits(),
        PROBE_PRESENT_SWAPCHAIN.to_bits(),
        PROBE_PRESENT_IMAGE.to_bits(),
        PROBE_PRESENT_VIEW.to_bits(),
        PROBE_PRESENT_BUFFER.to_bits(),
        PROBE_PRESENT_COMMAND_BUFFER.to_bits(),
        PROBE_PRESENT_QUEUE.to_bits(),
        PROBE_PRESENT_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 5, "every present handle is generation five");
    }
    // A generation clear of the copy-chain and fill probes (both `4 << 32`),
    // and of every earlier probe below that.
    assert_ne!(PROBE_PRESENT_IMAGE.to_bits(), PROBE_DRAW_IMAGE.to_bits());
    assert_ne!(
        PROBE_PRESENT_READBACK.to_bits(),
        PROBE_FILL_READBACK.to_bits()
    );
    assert_ne!(PROBE_PRESENT_SURFACE.to_bits(), PROBE_SURFACE.to_bits());
}
/// The present half: **one export, a whole frame** that creates a surface,
/// configures a swapchain on it, acquires the frame, clears the *acquired*
/// view, copies it out, submits, presents (a no-op) and reads back — the first
/// probe to drive a real canvas context. The copy is recorded before the
/// present, which is what makes the acquired frame observable.
#[test]
fn the_present_export_encodes_the_surface_swapchain_acquire_clear_and_present() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_present(7), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateSurface",
            "CreateSwapchain",
            "AcquireNextFrame",
            "CreateBuffer",
            "CreateCommandEncoder",
            "BeginRenderPass",
            "EndRenderPass",
            "CopyImageToBuffer",
            "Finish",
            "Submit",
            "Present",
            "RequestReadback",
        ],
        "the frame configures a canvas, acquires, clears, copies, submits, presents and reads back"
    );
    // The acquire binds the present probe's own image and view under the
    // swapchain, and the present names that swapchain with no waits — the
    // no-op the browser composites on rAF.
    assert!(commands.contains(&Command::AcquireNextFrame {
        swapchain: PROBE_PRESENT_SWAPCHAIN,
        image: PROBE_PRESENT_IMAGE,
        view: PROBE_PRESENT_VIEW,
    }));
    assert!(commands.contains(&Command::Present {
        swapchain: PROBE_PRESENT_SWAPCHAIN,
        waits: Vec::new(),
        present_id: None,
    }));
}
/// **The present probe asks for an sRGB swapchain and expects the encoded
/// bytes**, which is the whole of what lets group X see a canvas presenting
/// unencoded frames.
///
/// Both halves are load-bearing and both are checked against the transfer
/// function rather than against themselves: a linear swapchain reads the clear
/// colour straight back, and expected bytes that drifted onto the unencoded
/// ones would pass on exactly the build that shipped a whole transfer function
/// too dark. The third assertion is the one that keeps the *colour* honest —
/// `0.0` and `1.0` are fixed points of the encode, so a probe clearing to red
/// cannot tell the two targets apart in any channel.
#[test]
fn the_present_probe_asks_for_an_srgb_swapchain_and_expects_encoded_bytes() {
    assert!(
        probe_present_swapchain_desc().format.is_srgb(),
        "a linear swapchain reads the clear colour back unchanged and proves nothing",
    );
    for channel in 0..3 {
        let linear = PROBE_PRESENT_COLOR[channel];
        // The sRGB transfer function, above its linear toe — every component
        // here is well past `0.0031308`.
        let encoded = 1.055 * linear.powf(1.0 / 2.4) - 0.055;
        assert_eq!(
            PROBE_PRESENT_COLOR_BYTES[channel],
            byte_of(encoded),
            "channel {channel} of PROBE_PRESENT_COLOR_BYTES is not the sRGB encode of {linear}",
        );
        assert_eq!(
            PROBE_PRESENT_UNENCODED_BYTES[channel],
            byte_of(linear),
            "channel {channel} of PROBE_PRESENT_UNENCODED_BYTES is not {linear} unencoded",
        );
        let apart =
            PROBE_PRESENT_COLOR_BYTES[channel].abs_diff(PROBE_PRESENT_UNENCODED_BYTES[channel]);
        assert!(
            apart > PROBE_PRESENT_COLOR_TOLERANCE * 2,
            "channel {channel} moves only {apart} levels under the encode, which the \
             gate's tolerance of {PROBE_PRESENT_COLOR_TOLERANCE} cannot separate",
        );
    }
    // Alpha is never encoded, so it is the one component the two agree on.
    assert_eq!(
        PROBE_PRESENT_COLOR_BYTES[3],
        PROBE_PRESENT_UNENCODED_BYTES[3]
    );
}
/// A unorm component as the byte it is stored in, for the check above.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the argument is clamped into 0..=255 on the line before the cast"
)]
fn byte_of(value: f32) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}
/// **Nothing waits on the setup frame**: every command in it is caller-
/// allocated and answered by nothing — the present included, being a no-op —
/// so the wait belongs to the poll, not here.
#[test]
fn the_present_setup_frame_registers_no_wait_because_the_poll_is_what_is_awaited() {
    open_device();
    let before = waiting_replies();
    assert_eq!(__crcbl_web_gpu_probe_present(7), 1);
    assert_eq!(waiting_replies(), before);
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_REQUESTED);
}
/// **A device has to have opened first**, the draw probe's ordering rule:
/// every command after the surface is a device method.
#[test]
fn a_present_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_present(7), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_UNASKED);

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_present(7), 0);
    assert_eq!(take_frame().len(), 1);
}
/// The whole present exchange through the exports alone: request, poll, and a
/// `ReadbackReady` carrying the presented pixels — which reach the bytes
/// exports as the present colour. The browser gate's path with the replayer
/// replaced by a `ReplyWriter`, as a `cargo test` has no `navigator.gpu`.
#[test]
fn the_present_readback_reaches_the_bytes_exports_as_the_present_colour() {
    // `open_device` spends sequences 0 (the adapter) and 1 (the device), so
    // the setup frame starts at 2 and the poll that follows it is the command
    // after the frame's own — read the length off the frame rather than
    // hard-wiring it.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_present(7), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_REQUESTED);

    assert_eq!(__crcbl_web_gpu_probe_present_poll(), 1);
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_PRESENT_READBACK,
        }]
    );

    let mut presented = Vec::new();
    for _ in 0..(PROBE_READBACK_SIZE * PROBE_READBACK_SIZE) {
        presented.extend_from_slice(&PROBE_PRESENT_COLOR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_PRESENT_READBACK, &presented);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_READY);
    assert_eq!(present_bytes(), presented);
    assert_eq!(&present_bytes()[..4], PROBE_PRESENT_COLOR_BYTES);
}
/// A `ReadbackPending` for the poll's sequence drops the present back to
/// `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s
/// pending arm, tested at the enum because the sequence is known there.
#[test]
fn a_readback_pending_reply_drops_the_present_back_to_pending() {
    let mut present = ReadbackState::Waiting { sequence: 7 };
    let advanced = present.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_PRESENT_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(present, ReadbackState::Pending);
}
/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_present_bytes_into_ready() {
    let mut present = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![255, 0, 0, 255];
    let advanced = present.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_PRESENT_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(present, ReadbackState::Ready { bytes });
}
/// A reply for another sequence leaves the present waiting, exactly as it
/// leaves every other probe: one channel carries every probe's replies, and
/// each takes only its own.
#[test]
fn a_present_probe_ignores_a_reply_for_another_sequence() {
    let mut present = ReadbackState::Waiting { sequence: 7 };
    let advanced = present.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_PRESENT_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(present, ReadbackState::Waiting { sequence: 7 });
}
/// A `ReadbackFailed` naming the poll's sequence ends the present probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_present_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_PRESENT_READBACK,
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
/// A `ReadbackFailed` naming **another** probe's sequence leaves the present
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_present_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_PRESENT_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// The present probe's `Failed` reaches the ABI: the state export answers
/// [`PRESENT_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_present_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().present = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(__crcbl_web_gpu_probe_present_state(), PRESENT_FAILED);
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_present_reason_ptr,
            __crcbl_web_gpu_probe_present_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
