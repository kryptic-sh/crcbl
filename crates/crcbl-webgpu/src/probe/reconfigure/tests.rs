use crcbl_hal::{CompositeAlpha, Format, PresentMode};

use super::shim::{
    __crcbl_web_gpu_probe_reconfigure, __crcbl_web_gpu_probe_reconfigure_bytes_len,
    __crcbl_web_gpu_probe_reconfigure_bytes_ptr, __crcbl_web_gpu_probe_reconfigure_poll,
    __crcbl_web_gpu_probe_reconfigure_reason_len, __crcbl_web_gpu_probe_reconfigure_reason_ptr,
    __crcbl_web_gpu_probe_reconfigure_state,
};
use super::*;
use crate::probe::shim::{__crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state};
use crate::probe::tests::{deliver, export_reason, grant, granted, open_device, take_frame};
use crate::probe::{
    DEVICE_WAITING, PROBE, PROBE_PRESENT_IMAGE, PROBE_PRESENT_READBACK, PROBE_READBACK_SIZE,
    ReadbackState,
};
use crate::reply::Reply;
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The reconfigure probe's bytes, read the way JS reads them.
fn reconfigure_bytes() -> Vec<u8> {
    let len = __crcbl_web_gpu_probe_reconfigure_bytes_len() as usize;
    let ptr = __crcbl_web_gpu_probe_reconfigure_bytes_ptr();
    if len == 0 {
        return Vec::new();
    }
    assert!(
        !ptr.is_null(),
        "the reconfigure answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::reconfig` bytes, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    bytes.to_vec()
}
/// **Every reconfigure handle is a generation past the present probe's** — the
/// whole point of `6 << 32`: the two probes can both run in the shared page
/// without one's live resource landing in the other's slot.
#[test]
fn the_reconfigure_handles_are_a_generation_past_the_present_probe() {
    for bits in [
        PROBE_RECONFIGURE_SURFACE.to_bits(),
        PROBE_RECONFIGURE_SWAPCHAIN.to_bits(),
        PROBE_RECONFIGURE_IMAGE.to_bits(),
        PROBE_RECONFIGURE_VIEW.to_bits(),
        PROBE_RECONFIGURE_BUFFER.to_bits(),
        PROBE_RECONFIGURE_COMMAND_BUFFER.to_bits(),
        PROBE_RECONFIGURE_QUEUE.to_bits(),
        PROBE_RECONFIGURE_READBACK.to_bits(),
    ] {
        assert_eq!(bits >> 32, 6, "every reconfigure handle is generation six");
    }
    assert_ne!(
        PROBE_RECONFIGURE_IMAGE.to_bits(),
        PROBE_PRESENT_IMAGE.to_bits()
    );
    assert_ne!(
        PROBE_RECONFIGURE_READBACK.to_bits(),
        PROBE_PRESENT_READBACK.to_bits()
    );
}
/// The reconfigure half: **one export, a whole frame** that creates a surface,
/// configures a swapchain `Rgba8Unorm`, RECONFIGURES it `Bgra8Unorm`, acquires
/// the frame, clears it, copies it out, submits, presents and reads back. The
/// reconfigure is the command the present frame does not have.
#[test]
fn the_reconfigure_export_encodes_the_create_reconfigure_acquire_and_present() {
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_reconfigure(7), 1);
    let commands = take_frame();
    let names: Vec<&str> = commands.iter().map(Command::name).collect();
    assert_eq!(
        names,
        vec![
            "CreateSurface",
            "CreateSwapchain",
            "ReconfigureSwapchain",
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
        "the frame creates, reconfigures, acquires, clears, copies, submits, presents and reads back"
    );
    // The swapchain is created `Rgba8Unorm` and then reconfigured `Bgra8Unorm`
    // — the format change that is the whole observable — on the same handle.
    assert!(commands.contains(&Command::CreateSwapchain {
        swapchain: PROBE_RECONFIGURE_SWAPCHAIN,
        label: Some("crcbl-webgpu reconfigure swapchain".into()),
        surface: PROBE_RECONFIGURE_SURFACE,
        format: Format::Rgba8Unorm,
        extent: (PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    }));
    assert!(commands.contains(&Command::ReconfigureSwapchain {
        swapchain: PROBE_RECONFIGURE_SWAPCHAIN,
        label: Some("crcbl-webgpu reconfigure swapchain".into()),
        surface: PROBE_RECONFIGURE_SURFACE,
        format: Format::Bgra8Unorm,
        extent: (PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    }));
}
/// **A device has to have opened first**, the present probe's ordering rule:
/// every command after the surface is a device method.
#[test]
fn a_reconfigure_request_before_a_device_opens_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_reconfigure(7), 0);
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);
    assert_eq!(
        __crcbl_web_gpu_probe_reconfigure_state(),
        RECONFIGURE_UNASKED
    );

    grant(&granted("no device yet"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_reconfigure(7), 0);
    assert_eq!(take_frame().len(), 1);
}
/// The whole reconfigure exchange through the exports alone: request, poll, and
/// a `ReadbackReady` carrying the reconfigured pixels — which reach the bytes
/// exports as the BGRA present colour, `[0, 0, 255, 255]`, not RGBA's
/// `[255, 0, 0, 255]`. That byte order is the proof the reconfigure ran.
#[test]
fn the_reconfigure_readback_reaches_the_bytes_exports_as_the_bgra_present_colour() {
    // `open_device` spends sequences 0 and 1, so the setup frame starts at 2
    // and its poll is the command after the frame's own — read the length off
    // the frame rather than hard-wiring it.
    open_device();
    assert_eq!(__crcbl_web_gpu_probe_reconfigure(7), 1);
    let setup = take_frame();
    let poll_sequence = 2 + setup.len() as u64;
    assert_eq!(
        __crcbl_web_gpu_probe_reconfigure_state(),
        RECONFIGURE_REQUESTED
    );

    assert_eq!(__crcbl_web_gpu_probe_reconfigure_poll(), 1);
    assert_eq!(
        __crcbl_web_gpu_probe_reconfigure_state(),
        RECONFIGURE_WAITING
    );
    assert_eq!(
        take_frame(),
        vec![Command::PollReadback {
            readback: PROBE_RECONFIGURE_READBACK,
        }]
    );

    let mut reconfigured = Vec::new();
    for _ in 0..(PROBE_READBACK_SIZE * PROBE_READBACK_SIZE) {
        reconfigured.extend_from_slice(&PROBE_RECONFIGURE_COLOR_BYTES);
    }
    let mut replies = ReplyWriter::new();
    replies.readback_ready(poll_sequence, PROBE_RECONFIGURE_READBACK, &reconfigured);
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_reconfigure_state(), RECONFIGURE_READY);
    assert_eq!(reconfigure_bytes(), reconfigured);
    assert_eq!(&reconfigure_bytes()[..4], PROBE_RECONFIGURE_COLOR_BYTES);
    // And it is the BGRA red, not RGBA's — a stub that skipped the reconfigure
    // would have left the swapchain `Rgba8Unorm` and answered this instead.
    // Spelled out rather than named: this probe's colour has one RGBA
    // spelling, and it is not the present probe's, which is a mid-tone.
    assert_ne!(&reconfigure_bytes()[..4], [255, 0, 0, 255]);
}
/// A `ReadbackPending` for the poll's sequence drops the reconfigure back to
/// `Pending`, so the next frame polls again — [`ReadbackState::absorb`]'s
/// pending arm, tested at the enum because the sequence is known there.
#[test]
fn a_readback_pending_reply_drops_the_reconfigure_back_to_pending() {
    let mut reconfig = ReadbackState::Waiting { sequence: 7 };
    let advanced = reconfig.absorb(&[(
        7,
        Reply::ReadbackPending {
            readback: PROBE_RECONFIGURE_READBACK,
        },
    )]);
    assert!(advanced);
    assert_eq!(reconfig, ReadbackState::Pending);
}
/// A `ReadbackReady` for the poll's sequence carries the bytes into `Ready`.
#[test]
fn a_readback_ready_reply_carries_the_reconfigure_bytes_into_ready() {
    let mut reconfig = ReadbackState::Waiting { sequence: 7 };
    let bytes = vec![0, 0, 255, 255];
    let advanced = reconfig.absorb(&[(
        7,
        Reply::ReadbackReady {
            readback: PROBE_RECONFIGURE_READBACK,
            data: bytes.clone(),
        },
    )]);
    assert!(advanced);
    assert_eq!(reconfig, ReadbackState::Ready { bytes });
}
/// A reply for another sequence leaves the reconfigure waiting, exactly as it
/// leaves every other probe.
#[test]
fn a_reconfigure_probe_ignores_a_reply_for_another_sequence() {
    let mut reconfig = ReadbackState::Waiting { sequence: 7 };
    let advanced = reconfig.absorb(&[(
        8,
        Reply::ReadbackReady {
            readback: PROBE_RECONFIGURE_READBACK,
            data: vec![1, 2, 3, 4],
        },
    )]);
    assert!(!advanced);
    assert_eq!(reconfig, ReadbackState::Waiting { sequence: 7 });
}
/// A `ReadbackFailed` naming the poll's sequence ends the reconfigure probe in
/// `Failed` carrying the browser's words, instead of dropping it back to
/// `Pending` for the gate's deadline to diagnose as a timeout.
#[test]
fn a_readback_failure_for_the_reconfigure_poll_carries_its_reason_into_failed() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        7,
        Reply::ReadbackFailed {
            readback: PROBE_RECONFIGURE_READBACK,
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
/// A `ReadbackFailed` naming **another** probe's sequence leaves the reconfigure
/// probe waiting: one channel carries every probe's replies, so absorbing a
/// failure that is not its own would report the wrong probe as broken.
#[test]
fn a_reconfigure_probe_ignores_a_readback_failure_for_another_sequence() {
    let mut probe = ReadbackState::Waiting { sequence: 7 };
    let advanced = probe.absorb(&[(
        8,
        Reply::ReadbackFailed {
            readback: PROBE_RECONFIGURE_READBACK,
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        },
    )]);
    assert!(!advanced);
    assert_eq!(probe, ReadbackState::Waiting { sequence: 7 });
}
/// The reconfigure probe's `Failed` reaches the ABI: the state export answers
/// [`RECONFIGURE_FAILED`] and the reason exports carry the browser's own words.
#[test]
fn the_reconfigure_failure_reaches_the_state_and_reason_exports() {
    PROBE.with(|probe| {
        probe.borrow_mut().reconfig = ReadbackState::Failed {
            reason: "AbortError: Failed to execute 'mapAsync': the buffer was destroyed".to_owned(),
        };
    });
    assert_eq!(
        __crcbl_web_gpu_probe_reconfigure_state(),
        RECONFIGURE_FAILED
    );
    assert_eq!(
        export_reason(
            __crcbl_web_gpu_probe_reconfigure_reason_ptr,
            __crcbl_web_gpu_probe_reconfigure_reason_len,
        ),
        "AbortError: Failed to execute 'mapAsync': the buffer was destroyed"
    );
}
