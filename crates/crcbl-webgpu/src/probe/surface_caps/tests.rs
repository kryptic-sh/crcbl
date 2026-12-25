use crcbl_hal::{CompositeAlpha, Format, PresentMode};

use super::shim::{
    __crcbl_web_gpu_probe_surface_caps, __crcbl_web_gpu_probe_surface_caps_cause,
    __crcbl_web_gpu_probe_surface_caps_format, __crcbl_web_gpu_probe_surface_caps_has_extent,
    __crcbl_web_gpu_probe_surface_caps_present_modes,
    __crcbl_web_gpu_probe_surface_caps_reason_len, __crcbl_web_gpu_probe_surface_caps_reason_ptr,
    __crcbl_web_gpu_probe_surface_caps_state,
};
use super::*;
use crate::probe::shim::{
    __crcbl_web_gpu_probe_adapter_state, __crcbl_web_gpu_probe_device,
    __crcbl_web_gpu_probe_device_state,
};
use crate::probe::tests::{deliver, device_caps, grant, granted, take_frame, waiting_replies};
use crate::probe::{ADAPTER_UNASKED, DEVICE_OPENED};
use crate::{Command, ReplyWriter, tag};

/// The reason the last `caps_state` call left, read the way JS reads it.
fn caps_reason() -> String {
    let len = __crcbl_web_gpu_probe_surface_caps_reason_len() as usize;
    let ptr = __crcbl_web_gpu_probe_surface_caps_reason_ptr();
    assert!(
        !ptr.is_null(),
        "the probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::caps_reason`, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's reason is a Rust String")
}
/// The capabilities a browser answers with, as `gpu-replay.js` builds them:
/// the sRGB counterpart of the preferred canvas format first, then the other
/// counterpart, then the two formats a canvas can be configured with —
/// `preferred` leading that pair. One present mode, no extent.
///
/// `preferred` is named as its **counterpart** because that is what
/// `preferred_format` picks and therefore what the format export reports; the
/// linear pair is what a `GPUCanvasContext.configure` may be handed.
/// The `-srgb` counterpart of a canvas format, for [`canvas_caps`].
fn srgb_of(format: Format) -> Format {
    match format {
        Format::Rgba8Unorm => Format::Rgba8UnormSrgb,
        Format::Bgra8Unorm => Format::Bgra8UnormSrgb,
        other => panic!("{other:?} is not a canvas format"),
    }
}
fn canvas_caps(preferred: Format) -> crcbl_hal::SurfaceCaps {
    let other = if preferred == Format::Rgba8Unorm {
        Format::Bgra8Unorm
    } else {
        Format::Rgba8Unorm
    };
    crcbl_hal::SurfaceCaps {
        formats: vec![srgb_of(preferred), srgb_of(other), preferred, other],
        present_modes: vec![PresentMode::Fifo],
        composite_alpha: vec![CompositeAlpha::Opaque, CompositeAlpha::PreMultiplied],
        min_image_count: 2,
        max_image_count: 2,
        current_extent: None,
    }
}
/// The whole capability exchange through the exports alone, which is what
/// the browser gate drives — and the numbers it reads are the record's, not
/// zeros.
#[test]
fn the_exports_carry_a_capability_query_out_and_the_surfaces_answer_back() {
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_UNASKED
    );
    // Nothing answered yet: the documented `0`, which is also why these are
    // read only after `state` said `ANSWERED`.
    assert_eq!(__crcbl_web_gpu_probe_surface_caps_format(), 0);
    assert_eq!(__crcbl_web_gpu_probe_surface_caps_present_modes(), 0);
    assert_eq!(__crcbl_web_gpu_probe_surface_caps_has_extent(), 0);

    assert_eq!(__crcbl_web_gpu_probe_surface_caps(), 1);
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_WAITING
    );
    // One command and one wait, both counted rather than merely present: a
    // second copy of either would be a reply the channel has no home for,
    // and `SURFACE_CAPS_WAITING` above cannot tell one query from two.
    assert_eq!(waiting_replies(), 1);
    assert_eq!(take_frame(), vec![Command::SurfaceCaps]);

    let mut replies = ReplyWriter::new();
    replies.surface_caps(0, &canvas_caps(Format::Bgra8Unorm));
    deliver(replies.bytes());

    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_ANSWERED
    );
    assert_eq!(caps_reason(), "");
    // `Bgra8UnormSrgb` rather than the list's first entry by accident:
    // `preferred_format` takes the first sRGB entry, and the list leads with
    // the counterpart of what this browser preferred.
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_format(),
        u32::from(tag::format_code(Format::Bgra8UnormSrgb))
    );
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_present_modes(),
        1 << tag::PRESENT_MODE_FIFO
    );
    assert_eq!(__crcbl_web_gpu_probe_surface_caps_has_extent(), 0);
}
/// **The format export is the record's, not a constant.** A second run with
/// the other canvas format has to move it, or the browser gate's round-trip
/// check is comparing something fixed against something live.
#[test]
fn the_format_export_follows_the_format_the_reply_carried() {
    assert_eq!(__crcbl_web_gpu_probe_surface_caps(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.surface_caps(0, &canvas_caps(Format::Rgba8Unorm));
    deliver(replies.bytes());
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_ANSWERED
    );
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_format(),
        u32::from(tag::format_code(Format::Rgba8UnormSrgb))
    );
    assert_ne!(
        tag::format_code(Format::Rgba8UnormSrgb),
        tag::format_code(Format::Bgra8UnormSrgb),
        "the two canvas formats must differ for this to notice anything"
    );
}
/// An extent that crossed is reported as present, so the gate's "a browser
/// reports none" check is reading a field rather than a hard-wired zero.
#[test]
fn an_extent_that_crossed_is_reported_as_present() {
    assert_eq!(__crcbl_web_gpu_probe_surface_caps(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut caps = canvas_caps(Format::Bgra8Unorm);
    caps.current_extent = Some((1280, 800));
    let mut replies = ReplyWriter::new();
    replies.surface_caps(0, &caps);
    deliver(replies.bytes());
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_ANSWERED
    );
    assert_eq!(__crcbl_web_gpu_probe_surface_caps_has_extent(), 1);
}
/// Every present mode has its own bit, so a word carrying one mode cannot
/// read as carrying another.
#[test]
fn each_present_mode_lands_on_its_own_bit() {
    assert_eq!(__crcbl_web_gpu_probe_surface_caps(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut caps = canvas_caps(Format::Bgra8Unorm);
    caps.present_modes = vec![PresentMode::Fifo, PresentMode::Mailbox];
    let mut replies = ReplyWriter::new();
    replies.surface_caps(0, &caps);
    deliver(replies.bytes());
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_ANSWERED
    );
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_present_modes(),
        (1 << tag::PRESENT_MODE_FIFO) | (1 << tag::PRESENT_MODE_MAILBOX)
    );
}
/// **A refusal is an answer.** It carries what the browser said and the
/// cause a caller branches on, and it leaves the capability numbers at their
/// "nothing answered" value rather than at whatever a previous query left.
///
/// [`SurfaceCapsFailure::Backend`] is the only cause an argument-less query
/// has, and the replayer raises it when the browser names a canvas format
/// this seam has no [`Format`] for.
#[test]
fn a_refused_query_reports_its_cause_and_no_capabilities() {
    assert_eq!(__crcbl_web_gpu_probe_surface_caps(), 1);
    assert_eq!(take_frame(), vec![Command::SurfaceCaps]);

    let mut replies = ReplyWriter::new();
    replies.surface_caps_failed(
        0,
        "getPreferredCanvasFormat() answered \"rgba32float\"",
        SurfaceCapsFailure::Backend,
    );
    deliver(replies.bytes());

    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_REFUSED
    );
    assert!(caps_reason().contains("rgba32float"), "{}", caps_reason());
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_cause(),
        u32::from(tag::SURFACE_CAPS_FAILURE_BACKEND)
    );
    assert_eq!(__crcbl_web_gpu_probe_surface_caps_format(), 0);
    assert_eq!(__crcbl_web_gpu_probe_surface_caps_present_modes(), 0);
    assert_eq!(__crcbl_web_gpu_probe_surface_caps_has_extent(), 0);
}
/// The query needs neither an adapter nor a device to have been asked for,
/// which is the difference from the device request: that one names an
/// adapter, so it refuses until one is granted, and this one names nothing.
#[test]
fn a_capability_query_needs_no_granted_adapter_the_way_a_device_request_does() {
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_UNASKED);
    assert_eq!(__crcbl_web_gpu_probe_device(), 0);
    assert_eq!(__crcbl_web_gpu_probe_surface_caps(), 1);
    assert_eq!(take_frame().len(), 1);
}
/// A drifted format lands on whichever probe asked first, and must not read
/// as a surface that refused.
#[test]
fn a_reply_answering_a_query_nobody_made_is_undecodable_rather_than_refused() {
    assert_eq!(__crcbl_web_gpu_probe_surface_caps(), 1);
    assert_eq!(take_frame().len(), 1);

    let mut replies = ReplyWriter::new();
    replies.surface_caps(9_999, &canvas_caps(Format::Bgra8Unorm));
    deliver(replies.bytes());

    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_UNDECODABLE
    );
    assert!(caps_reason().contains("9999"), "{}", caps_reason());
}
/// **One buffer, three probes.** The capability query is the third, and its
/// answer must survive a drain another probe's `state` call performed.
#[test]
fn one_drain_hands_the_capability_probe_its_answer_too() {
    grant(&granted("three at once"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_surface_caps(), 1);
    assert_eq!(take_frame().len(), 2);

    // Sequence 0 was the enumeration; the device took 1 and the query 2.
    let mut replies = ReplyWriter::new();
    replies.device(1, &device_caps());
    replies.surface_caps(2, &canvas_caps(Format::Bgra8Unorm));
    deliver(replies.bytes());

    // The device is asked first, so it is the call that drains. The
    // capability answer must survive that.
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_state(),
        SURFACE_CAPS_ANSWERED
    );
    assert_eq!(
        __crcbl_web_gpu_probe_surface_caps_format(),
        u32::from(tag::format_code(Format::Bgra8UnormSrgb))
    );
}
