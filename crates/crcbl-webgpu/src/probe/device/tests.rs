use super::shim::{
    __crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_features_hi,
    __crcbl_web_gpu_probe_device_features_lo, __crcbl_web_gpu_probe_device_max_image_2d,
    __crcbl_web_gpu_probe_device_reason_len, __crcbl_web_gpu_probe_device_reason_ptr,
    __crcbl_web_gpu_probe_device_state,
};
use super::*;
use crate::probe::shim::{
    __crcbl_web_gpu_probe_adapter_features_lo, __crcbl_web_gpu_probe_adapter_max_image_2d,
    __crcbl_web_gpu_probe_adapter_state, __crcbl_web_gpu_probe_adapters,
};
use crate::probe::tests::{deliver, device_caps, grant, granted, take_frame, text};
use crate::probe::{ADAPTER_GRANTED, ADAPTER_WAITING};
use crate::web::shim::__crcbl_web_gpu_stream_len;
use crate::{Command, ReplyWriter};

/// The reason the last `device_state` call left, read the way JS reads it.
fn device_reason() -> String {
    let len = __crcbl_web_gpu_probe_device_reason_len() as usize;
    let ptr = __crcbl_web_gpu_probe_device_reason_ptr();
    assert!(
        !ptr.is_null(),
        "the probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::reason`, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's reason is a Rust String")
}
/// The device half of the exchange, through the exports alone — the second
/// round trip the browser gate drives.
#[test]
fn the_exports_carry_a_device_request_out_and_the_devices_own_capabilities_back() {
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_UNASKED);
    grant(&granted("Cherry MX Blue GPU"));

    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_WAITING);
    assert_eq!(
        take_frame(),
        vec![Command::RequestDevice {
            adapter: AdapterId(0),
            label: Some("crcbl-webgpu probe".into()),
            required_features: Features::COMPUTE,
            optional_features: Features::TIMESTAMP_QUERY
                .union(Features::DEPTH_CLAMP)
                .union(Features::INDIRECT_FIRST_INSTANCE)
                .union(Features::TEXTURE_COMPRESSION_BC),
            compatible_surface: None,
        }]
    );

    // Sequence 1: the enumeration spent 0.
    let mut replies = ReplyWriter::new();
    replies.device(1, &device_caps());
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);
    assert_eq!(device_reason(), "");
    let bits = device_caps().features.bits();
    assert_eq!(
        u64::from(__crcbl_web_gpu_probe_device_features_lo()),
        bits & 0xFFFF_FFFF
    );
    assert_eq!(
        u64::from(__crcbl_web_gpu_probe_device_features_hi()),
        bits >> 32
    );
    assert_eq!(
        __crcbl_web_gpu_probe_device_max_image_2d(),
        device_caps().limits.max_image_2d
    );
}
/// **The device's numbers are not the adapter's**, and the two sets of
/// exports must not read the same store. The corpus here is built so that
/// every one of the three differs.
#[test]
fn the_device_exports_do_not_answer_with_the_adapters_capabilities() {
    let adapter = granted("capable");
    grant(&adapter);
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(1, &device_caps());
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);

    assert_ne!(
        adapter.1.features,
        device_caps().features,
        "the corpus would not notice a copy otherwise"
    );
    assert_ne!(
        adapter.1.limits.max_image_2d,
        device_caps().limits.max_image_2d
    );
    assert_eq!(
        __crcbl_web_gpu_probe_adapter_features_lo(),
        adapter.1.features.bits() as u32
    );
    assert_eq!(
        __crcbl_web_gpu_probe_device_features_lo(),
        device_caps().features.bits() as u32
    );
    assert_eq!(
        __crcbl_web_gpu_probe_adapter_max_image_2d(),
        adapter.1.limits.max_image_2d
    );
    assert_eq!(
        __crcbl_web_gpu_probe_device_max_image_2d(),
        device_caps().limits.max_image_2d
    );
}
/// The descriptor names an adapter, so there has to be one. Nothing may be
/// encoded before there is.
#[test]
fn a_device_request_before_an_adapter_is_granted_is_refused_and_encodes_nothing() {
    assert_eq!(__crcbl_web_gpu_probe_device(), 0);
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_UNASKED);
    // Not even a channel: refusing before installing one is what keeps the
    // "another channel is installed" answer meaningful.
    assert_eq!(__crcbl_web_gpu_stream_len(), 0);

    // …and it is still refused while the enumeration is in flight.
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_WAITING);
    assert_eq!(__crcbl_web_gpu_probe_device(), 0);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);
}
/// A refusal carries what the browser said and leaves the numbers at their
/// "nothing opened" value rather than at whatever a previous answer left.
#[test]
fn a_refused_device_request_reports_its_reason_and_no_capabilities() {
    grant(&granted("has an adapter, will not open it"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);

    let mut replies = ReplyWriter::new();
    replies.device_failed(
        1,
        "no WebGPU feature satisfies Features(TIMELINE_SEMAPHORE)",
        Features::TIMELINE_SEMAPHORE,
    );
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_FAILED);
    assert!(
        device_reason().contains("TIMELINE_SEMAPHORE"),
        "{}",
        device_reason()
    );
    assert_eq!(__crcbl_web_gpu_probe_device_features_lo(), 0);
    assert_eq!(__crcbl_web_gpu_probe_device_features_hi(), 0);
    assert_eq!(__crcbl_web_gpu_probe_device_max_image_2d(), 0);
}
/// **One buffer, two probes.** Both answers arrive in the same frame and
/// whichever export is asked first is what decodes it — so the other's
/// answer has to have been absorbed by then rather than dropped with the
/// buffer.
#[test]
fn one_drain_hands_both_probes_their_own_answer() {
    // Ask for both before either is answered, so the two replies land
    // together.
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);
    let mut replies = ReplyWriter::new();
    let (info, caps) = granted("both at once");
    replies.adapter(0, &info, &caps);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_GRANTED);

    // The device request first: a second enumeration puts the adapter probe
    // back to `Waiting`, and the descriptor has no adapter to name then.
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(take_frame().len(), 2);

    let mut replies = ReplyWriter::new();
    replies.device(1, &device_caps());
    let (info, caps) = granted("answered second");
    replies.adapter(2, &info, &caps);
    deliver(replies.bytes());

    // The device is asked first, so it is the call that drains. The
    // adapter's answer must survive that.
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_GRANTED);
    assert_eq!(text(), "answered second");
}
/// A drifted format lands on whichever probe asked first, and must not read
/// as a browser that refused a device.
#[test]
fn a_reply_answering_a_device_request_nobody_made_is_undecodable_rather_than_failed() {
    grant(&granted("adapter"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);

    let mut replies = ReplyWriter::new();
    replies.device(9_999, &device_caps());
    deliver(replies.bytes());

    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_UNDECODABLE);
    assert!(device_reason().contains("9999"), "{}", device_reason());
}
