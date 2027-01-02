//! The HAL impls against an injected reply channel.
//!
//! No browser and no shim: a test builds the replies the browser would send with
//! [`ReplyWriter`], hands them to the channel through
//! [`StreamChannel::commit_replies`](crate::web::StreamChannel::commit_replies),
//! and the impl under test drains them exactly as it would a shim-committed
//! buffer. The command side is checked by decoding the stream the impl left.

use core::future::Future;
use core::pin::Pin;
use core::task::{
    Context,
    Poll,
    Waker,
};

use crcbl_hal::{
    AdapterId,
    AdapterInfo,
    BackendKind,
    BufferDesc,
    BufferUsage,
    CompositeAlpha,
    DeviceCaps,
    DeviceType,
    Features,
    Format,
    Limits,
    MemoryLocation,
    PresentMode,
    SurfaceCaps,
};

use crate::ReplyWriter;

use super::channel::{
    HandlePool,
    SharedChannel,
};
use super::device::WebGpuDevice;
use super::instance::{
    SurfaceTable,
    WebGpuInstance,
};
use super::open::WebGpuInstanceOpen;

mod open;
mod queries;
mod readback;
mod recording;
mod refusals;
mod surfaces;
mod swapchain;
mod teardown;
mod validation;

// ── fixtures ───────────────────────────────────────────────────────────────

/// An adapter shaped the way the browser's replayer builds one.
fn granted_adapter() -> AdapterInfo {
    AdapterInfo {
        id: AdapterId(0),
        name: "llvmpipe".into(),
        vendor_id: 0,
        device_id: 0,
        device_type: DeviceType::Other,
        driver: String::new(),
        backend: BackendKind::WebGpu,
        luid: None,
    }
}

/// What the browser's replayer answers `Command::SurfaceCaps` with where
/// `getPreferredCanvasFormat()` is `"rgba8unorm"` — `web/engine/gpu-replay.js`'s
/// `surfaceCapsFor`, field for field: the sRGB counterpart of the preference
/// first, then the other counterpart, then the two formats a canvas can actually
/// be configured with, the preference still ahead of the other.
fn browser_canvas_caps() -> SurfaceCaps {
    SurfaceCaps {
        formats: vec![
            Format::Rgba8UnormSrgb,
            Format::Bgra8UnormSrgb,
            Format::Rgba8Unorm,
            Format::Bgra8Unorm,
        ],
        present_modes: vec![PresentMode::Fifo],
        composite_alpha: vec![CompositeAlpha::Opaque, CompositeAlpha::PreMultiplied],
        min_image_count: 2,
        max_image_count: 2,
        current_extent: None,
    }
}

/// The surfaces a device built without an instance answers for: every one a
/// canvas offering [`browser_canvas_caps`], which is what a stray handle gets
/// on an opened instance too.
fn canvas_surfaces() -> std::sync::Arc<SurfaceTable> {
    std::sync::Arc::new(SurfaceTable::new(Ok(browser_canvas_caps())))
}

fn device_caps() -> DeviceCaps {
    DeviceCaps {
        features: Features::COMPUTE,
        limits: Limits::minimum(),
    }
}

fn buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("test"),
        size: 256,
        usage: BufferUsage::STORAGE,
        memory: MemoryLocation::DeviceLocal,
    }
}

fn noop_context() -> Context<'static> {
    Context::from_waker(Waker::noop())
}

/// Commit a reply stream to `channel`, the way a shim would.
fn feed(channel: &SharedChannel, build: impl FnOnce(&mut ReplyWriter)) {
    let mut writer = ReplyWriter::new();
    build(&mut writer);
    let accepted = channel.with(|c| c.commit_replies(writer.bytes()));
    assert!(accepted, "the channel must accept the injected replies");
}

/// Drive an open future to its instance on the two replies the open waits for.
///
/// `enumerate_adapters` is the first awaited command on a fresh channel and the
/// canvas capability query the second, so their sequences are 0 and 1.
fn opened_instance() -> WebGpuInstance {
    let mut open = WebGpuInstanceOpen::start();
    let channel = open.channel();
    feed(&channel, |w| {
        w.adapter(0, &granted_adapter(), &device_caps());
        w.surface_caps(1, &browser_canvas_caps());
    });
    match Pin::new(&mut open).poll(&mut noop_context()) {
        Poll::Ready(Ok(instance)) => instance,
        other => panic!("the instance must open on the browser's two replies, got {other:?}"),
    }
}

/// A device on a fresh channel, without the open/request dance — for tests that
/// only care what the device encodes.
fn device_on_fresh_channel() -> (SharedChannel, WebGpuDevice) {
    let channel = SharedChannel::new();
    let device = WebGpuDevice::new(
        channel.clone(),
        device_caps(),
        HandlePool::new(),
        canvas_surfaces(),
    );
    (channel, device)
}

/// The same, on a device that opened with `'timestamp-query'`.
///
/// The query-spine tests in `queries` need a set they can actually get: the occlusion
/// kind is refused on every backend (`crcbl_hal::NO_OCCLUSION_QUERY_VERB`) and
/// the statistics kind has no `GPUQueryType`, so `QueryKind::Timestamp` on a
/// device carrying the feature is the one set this backend hands out.
fn timestamp_device_on_fresh_channel() -> (SharedChannel, WebGpuDevice) {
    let channel = SharedChannel::new();
    let device = WebGpuDevice::new(
        channel.clone(),
        DeviceCaps {
            features: Features::COMPUTE | Features::TIMESTAMP_QUERY,
            limits: Limits::minimum(),
        },
        HandlePool::new(),
        canvas_surfaces(),
    );
    (channel, device)
}

/// Whether `message` is the refusal of a reply buffer that answered `sequence`,
/// which nothing was waiting on — the decode error named, sequence and all.
fn names_the_refused_sequence(message: &str, sequence: u64) -> bool {
    message.contains("reply buffer was refused")
        && message.contains(&crate::DecodeError::UnexpectedSequence { sequence }.to_string())
}
