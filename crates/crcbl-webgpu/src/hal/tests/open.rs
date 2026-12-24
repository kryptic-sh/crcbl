//! Instance open and device request tests.

use crcbl_core::SurfaceTarget;
use crcbl_hal::{DeviceDesc, HalError, Instance, PendingDevice};

use super::*;

// ── (a) instance open ──────────────────────────────────────────────────────

#[test]
fn instance_open_settles_to_an_instance_on_the_browsers_two_replies() {
    let mut open = WebGpuInstanceOpen::start();
    let channel = open.channel();

    // Nothing fed yet: both questions are in flight, which is `Pending`.
    assert!(
        matches!(Pin::new(&mut open).poll(&mut noop_context()), Poll::Pending),
        "an unanswered enumeration polls Pending"
    );

    // The adapter alone is not enough: `surface_caps` is synchronous once the
    // instance exists, so an instance built before the canvas answer arrived
    // would have nothing to answer a canvas query with but a guess.
    let info = granted_adapter();
    feed(&channel, |w| w.adapter(0, &info, &device_caps()));
    assert!(
        matches!(Pin::new(&mut open).poll(&mut noop_context()), Poll::Pending),
        "an unanswered canvas capability query polls Pending"
    );

    feed(&channel, |w| w.surface_caps(1, &browser_canvas_caps()));
    let Poll::Ready(Ok(instance)) = Pin::new(&mut open).poll(&mut noop_context()) else {
        panic!("the second reply must settle the open future");
    };
    assert_eq!(instance.adapters(), vec![info]);
    assert_eq!(
        instance.adapter_caps(AdapterId(0)).ok(),
        Some(device_caps())
    );
    assert_eq!(instance.backend(), BackendKind::WebGpu);
}

/// A canvas query the browser refused is an `Err` from `surface_caps`, not a
/// failed open: the reason belongs to the call whose `Err` half is ordinary, and
/// an offscreen surface on the same instance does not depend on it.
#[test]
fn a_refused_canvas_query_opens_the_instance_and_fails_the_canvas_call() {
    let mut open = WebGpuInstanceOpen::start();
    let channel = open.channel();
    feed(&channel, |w| {
        w.adapter(0, &granted_adapter(), &device_caps());
        w.surface_caps_failed(
            1,
            "getPreferredCanvasFormat() answered \"rgba16float\"",
            crate::SurfaceCapsFailure::Backend,
        );
    });
    let Poll::Ready(Ok(instance)) = Pin::new(&mut open).poll(&mut noop_context()) else {
        panic!("a refused canvas query must still open the instance");
    };

    let canvas = unsafe { instance.create_surface(&SurfaceTarget::Web { canvas_id: 7 }) }
        .expect("a Web canvas surface is reachable");
    let Err(HalError::Backend(reason)) = instance.surface_caps(canvas, AdapterId(0)) else {
        panic!("the canvas query answers the refusal it was given");
    };
    assert!(reason.contains("rgba16float"), "{reason}");

    let offscreen = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }
        .expect("an offscreen surface is reachable");
    assert!(
        instance.surface_caps(offscreen, AdapterId(0)).is_ok(),
        "a ring of GPUTextures is not described by the canvas answer",
    );
}

/// **A refused reply buffer ends the open rather than hanging it.** A buffer
/// naming a sequence nothing asked is refused whole, the real adapter answer
/// with it, so a future that went on polling `Pending` would wait for ever on
/// an answer that already came and went.
#[test]
fn a_refused_reply_buffer_fails_the_open_instead_of_hanging_it() {
    let mut open = WebGpuInstanceOpen::start();
    let channel = open.channel();
    // Sequences 0 and 1 are the open's two questions; 7 is nobody's.
    feed(&channel, |w| {
        w.adapter(0, &granted_adapter(), &device_caps());
        w.surface_caps(7, &browser_canvas_caps());
    });
    let Poll::Ready(Err(HalError::Backend(reason))) = Pin::new(&mut open).poll(&mut noop_context())
    else {
        panic!("a refused reply buffer must settle the open future to an Err");
    };
    assert!(names_the_refused_sequence(&reason, 7), "{reason}");
}

// ── (c) device request ─────────────────────────────────────────────────────

#[test]
fn a_device_request_polls_ready_on_a_device_reply() {
    let instance = opened_instance();
    let channel = instance.channel();
    let desc = DeviceDesc {
        label: Some("engine"),
        adapter: AdapterId(0),
        required_features: Features::COMPUTE,
        optional_features: Features::empty(),
        compatible_surface: None,
    };

    let mut pending = instance.open_device(&desc).expect("the request encodes");
    assert_eq!(pending.backend(), BackendKind::WebGpu);
    let sequence = pending.sequence().expect("a fresh request waits");

    // Before the reply, the request is Pending.
    assert!(
        matches!(pending.poll(), Ok(crcbl_hal::DeviceRequestState::Pending)),
        "an unanswered request polls Pending"
    );

    feed(&channel, |w| w.device(sequence, &device_caps()));
    let state = pending.poll().expect("the poll succeeds");
    assert!(state.is_ready(), "the device opens on the device reply");
    let device = state.into_device().expect("the device is there");
    assert_eq!(device.caps(), device_caps());

    // Polling again after Ready is a caller bug, reported not repeated.
    assert!(
        matches!(pending.poll(), Err(HalError::InvalidDescriptor(_))),
        "a poll after completion is refused"
    );
}

/// The device request's poll is the open future's shape, and a refused buffer
/// is its `Err` for the open future's reason.
#[test]
fn a_refused_reply_buffer_fails_the_device_request_instead_of_hanging_it() {
    let instance = opened_instance();
    let channel = instance.channel();
    let desc = DeviceDesc::for_adapter(AdapterId(0));
    let mut pending = instance.open_device(&desc).expect("the request encodes");
    let sequence = pending.sequence().expect("a fresh request waits");

    let stray = sequence + 5;
    feed(&channel, |w| {
        w.device(sequence, &device_caps());
        w.device(stray, &device_caps());
    });
    let Err(HalError::Backend(reason)) = pending.poll() else {
        panic!("a refused reply buffer must fail the device request");
    };
    assert!(names_the_refused_sequence(&reason, stray), "{reason}");
}

#[test]
fn a_device_request_for_an_unknown_adapter_is_refused_up_front() {
    let instance = opened_instance();
    let desc = DeviceDesc::for_adapter(AdapterId(9));
    assert!(
        matches!(instance.open_device(&desc), Err(HalError::NoSuchAdapter(9))),
        "an adapter this instance never enumerated is an Err from the request"
    );
}
