//! What reaches the page when handles on the channel go: a failed or abandoned
//! open, a run's end, and a second open before the page has drained.

use super::*;

use crcbl_core::SurfaceTarget;
use crcbl_hal::{
    DeviceDesc,
    DeviceRequestState,
    HalError,
    Instance,
    PendingDevice,
    SurfaceHandle,
};

use super::super::channel::page;
use super::super::pending::WebGpuPendingDevice;

/// A canvas surface on a fresh instance, its creation already drained.
fn surface_on_instance() -> (WebGpuInstance, SurfaceHandle) {
    let instance = opened_instance();
    // SAFETY: a canvas id is a key into the page's registry, not a pointer.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Web { canvas_id: 1 }) }
        .expect("a canvas surface");
    page::drain().expect("the open installed a channel");
    (instance, surface)
}

/// A device request for `surface`, drained as the page would take it.
fn request(instance: &WebGpuInstance, surface: SurfaceHandle) -> WebGpuPendingDevice {
    let pending = instance
        .open_device(&DeviceDesc {
            label: None,
            adapter: granted_adapter().id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: Some(surface),
        })
        .expect("the request is encoded");
    page::drain().expect("installed");
    pending
}

#[test]
fn a_rejected_device_request_still_delivers_the_surfaces_destroy() {
    let (instance, surface) = surface_on_instance();
    let mut pending = request(&instance, surface);
    feed(&instance.channel(), |w| {
        w.device_failed(
            pending.sequence().expect("waiting"),
            "no",
            Features::empty(),
        );
    });
    assert!(pending.poll().is_err());
    instance.destroy_surface(surface);
    drop(pending);
    drop(instance);
    assert_eq!(page::drain(), Some((vec!["DestroySurface"], true)));
    assert_eq!(page::drain(), None, "and the channel is gone with it");
}

#[test]
fn an_open_dropped_while_pending_still_delivers_the_surfaces_destroy() {
    let (instance, surface) = surface_on_instance();
    let pending = request(&instance, surface);
    drop(pending);
    instance.destroy_surface(surface);
    drop(instance);
    assert_eq!(page::drain(), Some((vec!["DestroySurface"], true)));
}

#[test]
fn an_instance_dropped_while_its_device_lives_does_not_end_the_stream() {
    let (instance, surface) = surface_on_instance();
    let mut pending = request(&instance, surface);
    feed(&instance.channel(), |w| {
        w.device(pending.sequence().expect("waiting"), &device_caps());
    });
    let Ok(DeviceRequestState::Ready(device)) = pending.poll() else {
        panic!("the browser granted the device");
    };
    drop(pending);
    drop(instance);
    assert_eq!(page::drain(), Some((vec![], false)));
    device.destroy_buffer(
        device
            .create_buffer(&buffer_desc())
            .expect("the device still encodes"),
    );
    assert_eq!(
        page::drain(),
        Some((vec!["CreateBuffer", "DestroyBuffer"], false))
    );
    drop(device);
    assert_eq!(page::drain(), Some((vec![], true)));
}

#[test]
fn an_open_retried_before_the_drain_goes_on_the_same_stream() {
    let (instance, surface) = surface_on_instance();
    instance.destroy_surface(surface);
    drop(instance);
    let retry = WebGpuInstanceOpen::start();
    assert_eq!(
        page::drain(),
        Some((
            vec!["DestroySurface", "EnumerateAdapters", "SurfaceCaps"],
            false
        ))
    );
    drop(retry);
    assert_eq!(page::drain(), Some((vec![], true)));
}

#[test]
fn an_open_while_another_instance_lives_is_refused() {
    let (first, _surface) = surface_on_instance();
    let mut second = WebGpuInstanceOpen::start();
    let polled = Pin::new(&mut second).poll(&mut noop_context());
    assert!(
        matches!(polled, Poll::Ready(Err(HalError::Backend(_)))),
        "the page reads one channel, so this open would never be answered: {polled:?}"
    );
    drop(second);
    assert_eq!(
        page::drain(),
        Some((vec![], false)),
        "the refused open leaves the live instance's stream alone"
    );
    drop(first);
}
