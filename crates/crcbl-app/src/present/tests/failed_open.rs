//! An open, a submit or a read-back that fails part way leaves nothing alive:
//! no surface, swapchain, semaphore or buffer, at each place it can fail.

use super::*;

use crate::readback::{
    ReadbackError,
    ReadbackLayout,
    wait_for_readback,
};
use crcbl_hal::null::{
    Event,
    NullInstance,
    ObjectKind,
    Recorder,
};

/// A request on `recorder`'s null instance, polled until it fails.
fn open_error(recorder: &Recorder, desc: &PresenterDesc<'_>) -> PresentError {
    let (shell, window) = shell();
    let opened = Presenter::request_open_on(
        Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone())),
        &shell,
        window,
        (320, 240),
        desc,
    )
    .and_then(|mut pending| {
        loop {
            if let Some(presenter) = pending.poll()? {
                break Ok(presenter);
            }
        }
    });
    opened.expect_err("the injected failure ends the open")
}

/// A presenter on `recorder`'s null instance, to share a device from.
fn first_window(recorder: &Recorder) -> (HeadlessShell, WindowId, Presenter) {
    let (shell, window) = shell();
    let pending = Presenter::request_open_on(
        Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone())),
        &shell,
        window,
        (320, 240),
        &PresenterDesc::default(),
    )
    .expect("the null backend opens everywhere");
    (shell, window, finish_open(pending))
}

/// How many objects of `kind` `recorder` has seen made.
fn created(recorder: &Recorder, kind: ObjectKind) -> usize {
    recorder
        .events()
        .iter()
        .filter(|event| matches!(event, Event::Created { kind: made, .. } if *made == kind))
        .count()
}

/// The creations an open makes before its timeline semaphore: an image and a
/// view for each image of the ring.
fn creations_before_the_timeline() -> u32 {
    let recorder = Recorder::new();
    let (_shell, _window, gpu) = first_window(&recorder);
    let images = gpu.config.image_count;
    gpu.destroy().expect("teardown");
    images * 2
}

#[test]
fn a_device_request_refused_at_once_leaves_no_surface() {
    let recorder = Recorder::new();
    let granted = NullInstance::gpu_driven()
        .adapter_caps(crcbl_hal::AdapterId(0))
        .expect("the null adapter opens")
        .features;
    let missing = Features::all() - granted;
    let error = open_error(
        &recorder,
        &PresenterDesc {
            required_features: missing,
            ..PresenterDesc::default()
        },
    );
    assert!(
        matches!(
            error,
            PresentError::Hal(HalError::UnsupportedFeatures { .. })
        ),
        "{error}"
    );
    assert_eq!(created(&recorder, ObjectKind::Surface), 1);
    assert_eq!(recorder.total_live_objects(), 0);
}

#[test]
fn a_device_request_rejected_later_leaves_no_surface() {
    let recorder = Recorder::new();
    recorder.set_device_latency(2);
    recorder.fail_next_device_request();
    let error = open_error(&recorder, &PresenterDesc::default());
    assert!(
        matches!(error, PresentError::Hal(HalError::Backend(_))),
        "{error}"
    );
    assert_eq!(created(&recorder, ObjectKind::Surface), 1);
    assert_eq!(recorder.total_live_objects(), 0);
}

#[test]
fn an_open_dropped_before_its_device_arrives_leaves_no_surface() {
    let recorder = Recorder::new();
    recorder.set_device_latency(2);
    let (shell, window) = shell();
    let mut pending = Presenter::request_open_on(
        Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone())),
        &shell,
        window,
        (320, 240),
        &PresenterDesc::default(),
    )
    .expect("the request is accepted");
    assert!(pending.poll().expect("still pending").is_none());
    assert_eq!(recorder.live_objects(ObjectKind::Surface), 1);
    drop(pending);
    assert_eq!(recorder.total_live_objects(), 0);
}

#[test]
fn a_failed_swapchain_leaves_no_surface() {
    let recorder = Recorder::new();
    recorder.fail_create_after(0);
    let error = open_error(&recorder, &PresenterDesc::default());
    assert!(matches!(error, PresentError::Surface(_)), "{error}");
    assert_eq!(created(&recorder, ObjectKind::Surface), 1);
    assert_eq!(recorder.total_live_objects(), 0);
}

#[test]
fn a_failed_timeline_leaves_no_swapchain_or_surface() {
    let recorder = Recorder::new();
    recorder.fail_create_after(creations_before_the_timeline());
    let error = open_error(&recorder, &PresenterDesc::default());
    assert!(matches!(error, PresentError::Hal(_)), "{error}");
    assert_eq!(
        created(&recorder, ObjectKind::Swapchain),
        1,
        "the failure came after the swapchain"
    );
    assert_eq!(recorder.total_live_objects(), 0);
}

#[test]
fn an_open_failed_at_any_creation_leaves_nothing_alive() {
    // The ring's images and views, then the timeline.
    let expected = creations_before_the_timeline() + 1;
    for creations in 0..expected {
        let recorder = Recorder::new();
        recorder.fail_create_after(creations);
        open_error(&recorder, &PresenterDesc::default());
        assert_eq!(recorder.total_live_objects(), 0, "creation {creations}");
    }
}

#[test]
fn a_shared_open_that_fails_leaves_only_what_was_there() {
    let before_timeline = creations_before_the_timeline();
    for (what, creations, swapchains) in [
        ("the swapchain", 0, 1),
        ("the timeline", before_timeline, 2),
    ] {
        let recorder = Recorder::new();
        let (shell, window, first) = first_window(&recorder);
        let live = recorder.total_live_objects();
        recorder.fail_create_after(creations);
        let refused = first
            .shared()
            .open(&shell, window, (200, 100), &PresenterDesc::default());
        assert!(refused.is_err(), "{what} fails the open");
        assert_eq!(created(&recorder, ObjectKind::Swapchain), swapchains);
        assert_eq!(recorder.total_live_objects(), live, "after {what} failed");
        first.destroy().expect("teardown");
    }
}

#[test]
fn a_start_refused_on_one_driver_alone_leaves_no_surface_behind_the_retry() {
    let recorder = Recorder::new();
    let (_shell, mut pending) = adapter_walk_request(None);
    pending.backend = Some(crate::backend::GpuBackend::Null);
    pending.display_driver = Some("one_driver.json".into());
    // The one driver's surface can be served by no adapter of its instance.
    recorder.refuse_surface_on(crcbl_hal::AdapterId(0));
    pending.stage = OpenStage::Instance(crate::backend::opened(
        crate::backend::GpuBackend::Null,
        Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone())),
    ));
    let gpu = finish_open(pending);
    assert_eq!(created(&recorder, ObjectKind::Surface), 1);
    assert_eq!(recorder.total_live_objects(), 0);
    gpu.destroy().expect("teardown");
}

#[test]
fn a_failed_read_back_leaves_no_buffers() {
    let recorder = Recorder::new();
    let (_shell, _window, mut gpu) = first_window(&recorder);
    let frame = gpu
        .acquire()
        .expect("acquire")
        .expect("an image is available");
    let commands = gpu
        .device()
        .create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("failed read-back"),
            queue: gpu.queue(),
        })
        .finish()
        .expect("an empty command buffer");
    // The staging buffer is let through; the read-back request is not.
    recorder.fail_create_after(1);
    let error = gpu
        .submit_present_and_read_back(&frame, commands)
        .expect_err("the read-back request fails");
    assert!(
        matches!(error, ReadbackError::Hal(HalError::OutOfDeviceMemory)),
        "{error}"
    );
    assert_eq!(recorder.live_objects(ObjectKind::Buffer), 0);
    assert_eq!(recorder.live_objects(ObjectKind::CommandBuffer), 0);
    gpu.destroy().expect("teardown");
}

/// An empty command buffer on `gpu`'s queue, as a frame hands one over.
fn empty_commands(gpu: &Presenter) -> CommandBufferHandle {
    gpu.device()
        .create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("failed frame"),
            queue: gpu.queue(),
        })
        .finish()
        .expect("an empty command buffer")
}

#[test]
fn a_failed_submit_destroys_the_frame_s_command_buffer_alone() {
    let recorder = Recorder::new();
    let (_shell, _window, mut gpu) = first_window(&recorder);
    let frame = gpu
        .acquire()
        .expect("acquire")
        .expect("an image is available");
    let commands = empty_commands(&gpu);
    let also = empty_commands(&gpu);
    recorder.fail_next_submit();
    let error = gpu
        .submit_and_present_with::<PresentError>(&frame, commands, &[also], |_, _| Ok(()))
        .expect_err("the submit fails");
    assert!(
        matches!(error, PresentError::Hal(HalError::OutOfDeviceMemory)),
        "{error}"
    );
    assert_eq!(
        recorder.live_objects(ObjectKind::CommandBuffer),
        1,
        "what rides with the frame stays the caller's"
    );
    gpu.device().destroy_command_buffer(also);
    gpu.destroy().expect("teardown");
    assert_eq!(recorder.total_live_objects(), 0);
}

#[test]
fn a_read_back_refused_before_its_submit_destroys_the_command_buffer() {
    let recorder = Recorder::new();
    let (_shell, _window, mut gpu) = first_window(&recorder);
    let frame = gpu
        .acquire()
        .expect("acquire")
        .expect("an image is available");
    let commands = empty_commands(&gpu);
    // The staging buffer is the first creation.
    recorder.fail_create_after(0);
    gpu.submit_present_and_read_back(&frame, commands)
        .expect_err("the staging buffer fails");
    assert_eq!(recorder.live_objects(ObjectKind::Buffer), 0);
    assert_eq!(recorder.live_objects(ObjectKind::CommandBuffer), 0);
    gpu.destroy().expect("teardown");
}

#[test]
fn a_failed_poll_destroys_the_read_back() {
    let recorder = Recorder::new();
    let (_shell, _window, gpu) = first_window(&recorder);
    let device = gpu.device();
    let mut layout = ReadbackLayout::for_extent((4, 4)).expect("fits");
    let staging = device
        .create_buffer(&crcbl_hal::BufferDesc {
            label: None,
            size: layout.byte_count,
            usage: crcbl_hal::BufferUsage::TRANSFER_DST,
            memory: crcbl_hal::MemoryLocation::HostReadback,
        })
        .expect("a staging buffer");
    // The poll is refused for a destination of the wrong length.
    layout.staged_capacity -= 1;
    let error =
        wait_for_readback(device, staging, &layout, "failed poll").expect_err("the poll fails");
    assert!(
        matches!(error, ReadbackError::Hal(HalError::InvalidDescriptor(_))),
        "{error}"
    );
    assert_eq!(recorder.live_objects(ObjectKind::Readback), 0);
    device.destroy_buffer(staging);
    gpu.destroy().expect("teardown");
}
