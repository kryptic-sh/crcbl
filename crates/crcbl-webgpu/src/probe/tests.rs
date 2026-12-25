mod drift;

use crcbl_hal::{AdapterId, AdapterInfo, BackendKind, DeviceCaps, DeviceType, Features, Limits};

use super::shim::{
    __crcbl_web_gpu_probe_adapter_state, __crcbl_web_gpu_probe_adapter_text_len,
    __crcbl_web_gpu_probe_adapter_text_ptr, __crcbl_web_gpu_probe_adapters,
    __crcbl_web_gpu_probe_device, __crcbl_web_gpu_probe_device_state,
};
use super::*;
use crate::web::shim::{
    __crcbl_web_gpu_reply_buffer, __crcbl_web_gpu_reply_commit, __crcbl_web_gpu_stream_len,
    __crcbl_web_gpu_stream_ptr, __crcbl_web_gpu_stream_release,
};
use crate::{Command, ReplyWriter, decode_stream, tag};

/// The text the last `state` call left, read the way JS reads it.
pub(in crate::probe) fn text() -> String {
    let len = __crcbl_web_gpu_probe_adapter_text_len() as usize;
    let ptr = __crcbl_web_gpu_probe_adapter_text_ptr();
    assert!(
        !ptr.is_null(),
        "the probe answered a length with no pointer"
    );
    // SAFETY: `ptr` and `len` are this thread's `Probe::text`, which nothing
    // between the two calls above can have moved — neither export allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's text is a Rust String")
}

/// Reads the frame out through the transport exports, as the shim does, and
/// returns what it decoded.
pub(in crate::probe) fn take_frame() -> Vec<Command> {
    let len = __crcbl_web_gpu_stream_len() as usize;
    assert!(len >= tag::HEADER_BYTES, "no channel is installed");
    let ptr = __crcbl_web_gpu_stream_ptr();
    // SAFETY: the pair the two calls above just handed out, and nothing
    // encodes between them.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    let commands = decode_stream(bytes).expect("the writer's own bytes decode");
    assert_eq!(__crcbl_web_gpu_stream_release(), 1);
    commands
}

/// Hands `bytes` to wasm the way `putReplyStream` does.
pub(in crate::probe) fn deliver(bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).expect("a test buffer fits");
    let ptr = __crcbl_web_gpu_reply_buffer(len);
    assert!(!ptr.is_null(), "wasm would not take the replies");
    // SAFETY: `ptr` and `len` are what the call above just returned, and
    // nothing has called back into wasm since.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, len as usize) };
    assert_eq!(__crcbl_web_gpu_reply_commit(len), 1);
}

/// An adapter, and its caps: a feature set spanning both halves of the
/// `u64` and a `max_image_2d` no default would produce, so the three
/// numeric exports cannot pass by reading zero or by swapping their halves.
pub(in crate::probe) fn granted(name: &str) -> (AdapterInfo, DeviceCaps) {
    let info = AdapterInfo {
        id: AdapterId(0),
        name: name.into(),
        vendor_id: 0,
        device_id: 0,
        device_type: DeviceType::Other,
        driver: String::new(),
        backend: BackendKind::WebGpu,
        luid: None,
    };
    let caps = DeviceCaps {
        // `COMPUTE` is bit 8, `RAY_QUERY` bit 24, `ACCELERATION_STRUCTURE`
        // bit 26 — all in the low word, which is why the corpus in
        // `tests/replies` carries the high-word case the enum cannot reach
        // yet.
        features: Features::COMPUTE | Features::RAY_QUERY,
        limits: Limits {
            max_image_2d: 16384,
            ..Limits::minimum()
        },
    };
    (info, caps)
}

/// The capabilities an opened device answers with — deliberately *less*
/// than [`granted`]'s adapter, which is what a WebGPU device is: the
/// features that were asked for, and the specification's default limits.
pub(in crate::probe) fn device_caps() -> DeviceCaps {
    DeviceCaps {
        features: Features::COMPUTE,
        limits: Limits {
            max_image_2d: 8192,
            ..Limits::minimum()
        },
    }
}

/// Enumerates, grants `adapter`, and leaves the probe with an adapter.
pub(in crate::probe) fn grant(adapter: &(AdapterInfo, DeviceCaps)) {
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 1);
    assert_eq!(take_frame(), vec![Command::EnumerateAdapters]);
    let mut replies = ReplyWriter::new();
    replies.adapter(0, &adapter.0, &adapter.1);
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_GRANTED);
}

/// How many sequences the probe's own channel is still waiting on.
///
/// Reached through the thread-local rather than through an export, because
/// there is no export for it: what it is here to observe is a *negative* —
/// see the test below.
pub(in crate::probe) fn waiting_replies() -> usize {
    PROBE.with(|probe| {
        probe
            .borrow()
            .channel
            .as_ref()
            .map_or(0, |channel| channel.waiting_replies())
    })
}

/// Grants an adapter, opens a device, and leaves the probe with both.
///
/// What a buffer command needs on this side: `create_buffer` is a device
/// method, so the export refuses until the device request it made has been
/// answered.
pub(in crate::probe) fn open_device() {
    grant(&granted("has a device"));
    assert_eq!(__crcbl_web_gpu_probe_device(), 1);
    assert_eq!(take_frame().len(), 1);
    let mut replies = ReplyWriter::new();
    replies.device(1, &device_caps());
    deliver(replies.bytes());
    assert_eq!(__crcbl_web_gpu_probe_device_state(), DEVICE_OPENED);
}

/// How a probe spells one `Rgba8Unorm` colour in WGSL: each channel as its
/// byte over the format's maximum, in `r, g, b, a` order.
///
/// Built here from the byte constants rather than copied out of the shader,
/// so the assertions below compare the string with the values the gate reads
/// back instead of with themselves.
pub(in crate::probe) fn wgsl_colour(bytes: [u8; 4]) -> String {
    format!(
        "vec4<f32>({}.0/255.0, {}.0/255.0, {}.0/255.0, {}.0/255.0)",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
}

/// The probe must not take a channel from an engine that has one, because
/// replacing it would strand the frame the shim is part-way through.
#[test]
fn the_probe_refuses_when_another_channel_is_already_installed() {
    let engine = Rc::new(StreamChannel::new());
    assert!(install(&engine));
    assert_eq!(__crcbl_web_gpu_probe_adapters(), 0);
    assert_eq!(__crcbl_web_gpu_probe_adapter_state(), ADAPTER_UNASKED);
}

// -----------------------------------------------------------------------
// Every readback probe's failure arm
// -----------------------------------------------------------------------
//
// `absorb` is a pure function over `&[(u64, Reply)]`, so a browser refusing
// a map is an ordinary unit test here: no device, no canvas, no wasm. Three
// questions per probe, and the middle one is the one that matters —
// **every probe reads the same drained buffer**, so a probe that absorbed a
// failure naming another probe's sequence would report the wrong thing
// broken, and a copy-paste slip across so many near-identical arms is
// exactly how that happens.

// -----------------------------------------------------------------------
// The failure arm's other half: the state code and the reason exports
// -----------------------------------------------------------------------
//
// The `absorb` tests above prove the enum reaches `Failed`. These prove the
// ABI does: `Failed` is a state code JS can branch on and a reason JS can
// print, and without both halves the browser's words stop at the enum.

/// One probe's reason, read through its two exports the way JS reads it —
/// [`device_reason`]'s shape, taken as a pair of exports so every readback
/// probe shares it instead of repeating it once per probe.
pub(in crate::probe) fn export_reason(
    ptr: extern "C" fn() -> *const u8,
    len: extern "C" fn() -> u32,
) -> String {
    let len = len() as usize;
    let ptr = ptr();
    if len == 0 {
        return String::new();
    }
    assert!(!ptr.is_null(), "a probe answered a length with no pointer");
    // SAFETY: `ptr` and `len` are this thread's reason `String`, which
    // nothing between the two calls above can have moved — neither export
    // allocates.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    String::from_utf8(bytes.to_vec()).expect("the probe's reason is a Rust String")
}
