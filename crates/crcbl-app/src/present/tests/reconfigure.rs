//! Resizes, out-of-date swapchains and device loss: every reconfigure the
//! presenter performs, and the faults it refuses to rebuild past.

use super::*;

/// **When the compositor picks a different size, the presenter adopts it —
/// and stops asking once it has.**
///
/// "Obligation 3: the answer, not the request". A window system may hand
/// back a swapchain smaller than the one asked for, and a caller that keeps
/// rendering at its requested extent draws off the end of the image. The
/// branch that writes the answer back into `configured_extent` and `config`
/// existed and was reachable from no test in this workspace and no device
/// it can run headlessly: the null backend had no window system to disagree
/// with, so the acquired extent was the configured one by construction.
/// `Recorder::clamp_acquired_extent_to` is what makes it disagree.
///
/// Both halves matter. `config.extent` has to move too, because `resize`
/// early-returns when the requested extent already matches it — leaving it
/// holding the size the shell asked for made a resize back to the
/// compositor's own choice look like a change and reconfigure for nothing.
#[test]
fn a_compositors_own_extent_is_adopted_and_then_agreed_with() {
    use crcbl_hal::null::{NullInstance, Recorder};

    let clamped = (256, 200);
    let recorder = Recorder::new();
    recorder.clamp_acquired_extent_to(clamped);
    let (_shell, mut gpu) = open_null_context(
        NullInstance::gpu_driven().with_recorder(recorder),
        Features::empty(),
        Pacing::Off,
    );
    assert_ne!(
        gpu.configured_extent, clamped,
        "the fixture must start at a different size, or this checks nothing"
    );

    let acquired = gpu
        .acquire()
        .expect("the null swapchain acquires")
        .expect("a frame, not a skipped one");
    assert_eq!(
        acquired.extent, clamped,
        "the injector is what makes the two disagree"
    );
    // The images the frame will draw into are that size too: the injector
    // clamps where a platform does, when the ring is built, and
    // `build_ring` creates the images and records the swapchain's extent
    // from one variable. Not asserted here because the null backend keeps
    // no image detail to read it back from — it is structural, and stated
    // where it is made rather than checked where it is used.
    assert_eq!(
        gpu.configured_extent, clamped,
        "the presenter renders at the answer, not the request"
    );
    assert_eq!(
        gpu.config.extent, clamped,
        "and the config holds it too, or a resize back to this size looks like a change"
    );

    // Having adopted it, the sizes agree and the branch stops firing. A
    // standing clamp is what lets this be observed: the second acquire
    // reports the same extent and must change nothing.
    let logs = crcbl_core::log::capture();
    gpu.acquire()
        .expect("the second acquire succeeds")
        .expect("a frame");
    assert_eq!(
        (gpu.configured_extent, gpu.config.extent),
        (clamped, clamped)
    );
    assert!(
        !logs
            .records()
            .iter()
            .any(|record| record.message.contains("swapchain configured at")),
        "the sizes already agree, so nothing is re-adopted: {:?}",
        logs.records()
    );
}

/// **A resize after presenting reconfigures with nothing in flight.** Every
/// command buffer the presenter submitted is destroyed before the swapchain
/// is reconfigured: D3D12's `ResizeBuffers` refuses while one still holds a
/// back buffer, which is what a bar resized in place after it had drawn hit.
#[test]
fn a_resize_after_presenting_reconfigures_with_nothing_in_flight() {
    use crcbl_hal::null::{Event, ObjectKind};

    let (mut shell, window, recorder, mut gpu) = null_context("resize drain test", Pacing::Vsync);
    for _ in 0..FRAMES_IN_FLIGHT + 1 {
        null_frame(&mut gpu).expect("present");
    }
    assert!(
        !gpu.in_flight.is_empty(),
        "frames are in flight before the resize, or this checks nothing"
    );

    gpu.resize((640, 480)).expect("a resize after presenting");
    assert!(gpu.in_flight.is_empty(), "nothing is left in flight");
    let events = recorder.events();
    let reconfigured = events
        .iter()
        .position(|event| {
            matches!(
                event,
                Event::Reconfigured {
                    extent: (640, 480),
                    ..
                }
            )
        })
        .expect("the resize reconfigured the swapchain");
    let before = &events[..reconfigured];
    let count = |kind: fn(&Event) -> bool| before.iter().filter(|event| kind(event)).count();
    let finished = count(|event| matches!(event, Event::Finished { .. }));
    let destroyed = count(|event| {
        matches!(
            event,
            Event::Destroyed {
                kind: ObjectKind::CommandBuffer
            }
        )
    });
    assert!(finished > 0);
    assert_eq!(
        destroyed, finished,
        "every command buffer is destroyed before the reconfigure"
    );

    null_frame(&mut gpu).expect("a frame at the new size");
    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

// ---- resize and device loss, injected -----------------------------------

/// The start of the line [`Presenter::reconfigure`] writes.
///
/// A rebuild that *failed* records no event, so the recorder alone cannot
/// tell a presenter that never tried to rebuild from one that tried and was
/// refused — and on a lost device those are the two candidate policies.
/// This line is what tells them apart.
const RECONFIGURE_LINE: &str = "hal: reconfiguring the swapchain to ";

/// **An acquire that reports the swapchain out of date is expected traffic,
/// not a failed frame**: it rebuilds and hands the frame back as skipped.
///
/// Reachable on a real driver only while someone drags a window edge, which
/// is why `crcbl-vk` had to carry the only test of it. The recorder's
/// out-of-date latch is what brings it to a machine with no GPU.
#[test]
fn an_out_of_date_acquire_reconfigures_the_swapchain_and_skips_the_frame() {
    let (mut shell, window, recorder, mut gpu) =
        null_context("out-of-date acquire test", Pacing::Vsync);

    // Nothing has been submitted, so no pacing wait is due and `acquire`
    // is the *only* call that can report this. The frame after it is the
    // one that would wait, and that case is its own test below.
    assert_eq!(
        Presenter::present_to_wait_for(
            gpu.submitted,
            gpu.effective_pacing(),
            gpu.frames_in_flight()
        ),
        None,
        "this test is about the acquire, so nothing else must be able to answer first"
    );

    recorder.report_swapchain_out_of_date();
    assert!(
        gpu.acquire()
            .expect("out of date is expected traffic, not an error")
            .is_none(),
        "an out-of-date acquire skips the frame; it does not hand out an image"
    );
    assert_eq!(
        reconfigures(&recorder),
        1,
        "the swapchain is rebuilt once, by the arm that caught it"
    );
    assert_eq!(presents(&recorder), 0, "a skipped frame presents nothing");

    // Handling it is what cleared it, so the next frame is an ordinary one.
    assert_eq!(
        null_frame(&mut gpu).expect("the rebuilt swapchain works"),
        FrameOutcome::Presented
    );
    assert_eq!(
        reconfigures(&recorder),
        1,
        "nothing rebuilt it a second time"
    );
    assert_eq!(presents(&recorder), 1);

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// **Present is the usual place a resize is noticed**, and the presenter
/// says so in a comment; this is the assertion behind the comment.
///
/// The frame is recorded and submitted before the present refuses it, so
/// the outcome a loop records is [`FrameOutcome::Reconfigured`] — which is
/// what the engine's frame budget counts against its never-presents cap.
#[test]
fn an_out_of_date_present_rebuilds_and_reports_the_frame_as_reconfigured() {
    let (mut shell, window, recorder, mut gpu) =
        null_context("out-of-date present test", Pacing::Vsync);

    let acquired = gpu
        .acquire()
        .expect("acquire")
        .expect("the swapchain is healthy when the frame starts");
    // The resize lands after the image was handed out, which is the case
    // acquire cannot catch.
    recorder.report_swapchain_out_of_date();

    let encoder = gpu
        .device()
        .create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("out-of-date present test"),
            queue: gpu.queue(),
        });
    let command_buffer = encoder.finish().expect("an empty command buffer");
    assert_eq!(
        gpu.submit_and_present(&acquired, command_buffer)
            .expect("a resize noticed at present is not a failed frame"),
        FrameOutcome::Reconfigured
    );
    assert_eq!(reconfigures(&recorder), 1);
    assert_eq!(
        presents(&recorder),
        0,
        "the present that reported the swapchain out of date did not present"
    );

    assert_eq!(
        null_frame(&mut gpu).expect("the rebuilt swapchain works"),
        FrameOutcome::Presented
    );
    assert_eq!(reconfigures(&recorder), 1);
    assert_eq!(presents(&recorder), 1);

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// **The pacing wait's own out-of-date arm**, which is the third and least
/// obvious of the three: it does nothing, deliberately, and leaves the
/// acquire behind it to reconfigure.
///
/// Without that arm the wait's error would propagate and a resize would
/// fail the frame — on a code path that only runs once the pipeline is
/// `FRAMES_IN_FLIGHT` deep and only on a display that is pacing, which is
/// why it needed a swapchain that can be made out of date on demand.
#[test]
fn an_out_of_date_pacing_wait_leaves_the_acquire_behind_it_to_reconfigure() {
    let (mut shell, window, recorder, mut gpu) =
        null_context("out-of-date wait test", Pacing::Vsync);

    // Fill the pipeline, so the next frame really does wait for an older
    // present rather than skipping the wait the way the first ones do.
    for _ in 0..=FRAMES_IN_FLIGHT {
        assert_eq!(
            null_frame(&mut gpu).expect("a healthy frame"),
            FrameOutcome::Presented
        );
    }
    assert!(
        Presenter::present_to_wait_for(
            gpu.submitted,
            gpu.effective_pacing(),
            gpu.frames_in_flight()
        )
        .is_some(),
        "the rest of this test asserts nothing unless the next frame is one that waits"
    );
    let waits = recorder
        .events()
        .iter()
        .filter(|event| matches!(event, crcbl_hal::null::Event::PresentWaited { .. }))
        .count();
    assert!(
        waits > 0,
        "and nothing unless the waits are actually reaching the device"
    );

    recorder.report_swapchain_out_of_date();
    assert!(
        gpu.acquire()
            .expect("a wait that reports a resize is not a failed frame")
            .is_none(),
        "the acquire behind it is what reconfigures and skips"
    );
    assert_eq!(reconfigures(&recorder), 1);
    assert_eq!(
        recorder
            .events()
            .iter()
            .filter(|event| matches!(event, crcbl_hal::null::Event::PresentWaited { .. }))
            .count(),
        waits,
        "the refused wait recorded nothing, so the arm ran on a real refusal"
    );

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// **A lost device surfaces and stays surfaced.** The decision in
/// `docs/backends.md` is that the engine does not rebuild its way out of
/// one: `HalError::DeviceLost` propagates, wearing the presentation vocabulary
/// the seam gives it, and every later frame says the same thing.
///
/// The contrast with `report_device_error` is the point. That one is
/// one-shot by contract — the
/// `a_device_error_raised_between_calls_fails_the_next_frame` test asserts
/// that taking it clears it — so until the recorder could express a
/// *permanent* loss, "this device is gone and stays gone" had no test on
/// any backend.
#[test]
fn a_lost_device_fails_every_frame_after_it_and_rebuilds_nothing() {
    let (mut shell, window, recorder, mut gpu) = null_context("device loss test", Pacing::Vsync);

    // The control: the same presenter, one healthy frame.
    assert_eq!(
        null_frame(&mut gpu).expect("a healthy frame"),
        FrameOutcome::Presented
    );
    let presented = presents(&recorder);
    assert_eq!(presented, 1);

    // A rebuild that *fails* records no event, so the recorder alone cannot
    // tell a presenter that never tried to rebuild from one that tried and
    // was refused — and those are the two policies. The log line can, and a
    // real resize first is what proves this capture would have seen one.
    let logs = crcbl_core::log::capture();
    let rebuilds_logged = || {
        logs.records()
            .iter()
            .filter(|record| record.message.starts_with(RECONFIGURE_LINE))
            .count()
    };
    gpu.resize((320, 240))
        .expect("a resize the device can still do");
    assert_eq!(rebuilds_logged(), 1, "{:?}", logs.records());
    let rebuilt = reconfigures(&recorder);
    assert_eq!(rebuilt, 1, "and the rebuild really happened");

    recorder.lose_device("gpu hang: the driver reset the adapter");

    let mut errors: Vec<PresentError> = Vec::new();
    for attempt in 0..3u32 {
        match null_frame(&mut gpu) {
            Ok(outcome) => panic!("frame {attempt} ran on a device that is gone: {outcome:?}"),
            Err(error) => errors.push(error),
        }
    }
    assert_eq!(
        errors.len(),
        3,
        "every frame after the loss failed, not just the first"
    );
    for error in &errors {
        assert!(
            matches!(
                error,
                PresentError::Surface(SurfaceError::Hal(HalError::DeviceLost(_)))
            ),
            "{error}"
        );
        assert!(
            error.to_string().contains("gpu hang"),
            "the driver's own words are what a player's log has to carry: {error}"
        );
    }

    assert_eq!(
        reconfigures(&recorder),
        rebuilt,
        "the presenter must not rebuild the swapchain out from under a lost device"
    );
    assert_eq!(
        rebuilds_logged(),
        1,
        "and must not so much as attempt one: {:?}",
        logs.records()
    );
    assert_eq!(
        presents(&recorder),
        presented,
        "and nothing reached the screen after the loss"
    );

    // Teardown reports it too rather than pretending the wait succeeded.
    let teardown = gpu
        .destroy()
        .expect_err("waiting for a dead device to go idle cannot succeed");
    assert!(
        matches!(teardown, PresentError::Hal(HalError::DeviceLost(_))),
        "{teardown}"
    );
    shell.destroy_window(window).expect("the window goes away");
}

/// **A suboptimal frame is presented and *then* the swapchain is rebuilt**,
/// and that order is the whole of what separates this arm from every other
/// reconfigure the presenter does.
///
/// The observable is the recorder's event *sequence*, not its counts,
/// because the counts cannot tell the candidate presenters apart. One that
/// ignores [`AcquiredFrame::suboptimal`] records the present and no rebuild.
/// One that treated it the way it treats
/// [`SurfaceError::OutOfDate`] would rebuild *instead* of presenting — a
/// rebuild with nothing on the display ahead of it, and a
/// [`FrameOutcome::Reconfigured`] for a frame that in fact went out. Only a
/// `present` followed by a `reconfigure`, on the one frame, is
/// [`Presenter::submit_and_present`] doing what it says.
///
/// `report_suboptimal_acquires` is *counted* rather than latched, so the
/// frame after it is an ordinary one again; the umbrella's driven test runs
/// the same report through a loop with a budget.
#[test]
fn a_suboptimal_frame_is_presented_and_then_the_swapchain_is_rebuilt() {
    let (mut shell, window, recorder, mut gpu) =
        null_context("suboptimal frame test", Pacing::Vsync);

    // The control: an undisturbed frame presents and rebuilds nothing, so
    // the sequence below is this one plus what the flag added.
    recorder.clear();
    assert_eq!(
        null_frame(&mut gpu).expect("a healthy frame"),
        FrameOutcome::Presented
    );
    assert_eq!(
        presentation_sequence(&recorder),
        ["present"],
        "nothing rebuilds a swapchain the surface still fits"
    );

    recorder.report_suboptimal_acquires(1);
    recorder.clear();
    assert_eq!(
        null_frame(&mut gpu).expect("a suboptimal frame is not a failed one"),
        FrameOutcome::Presented,
        "the frame reached the display, so the loop counts it as presented"
    );
    assert_eq!(
        presentation_sequence(&recorder),
        ["present", "reconfigure"],
        "the rebuild has to come after the present, not instead of it: {:?}",
        recorder.events()
    );

    // And it stops, because the report was spent by the acquire that read
    // it.
    recorder.clear();
    assert_eq!(
        null_frame(&mut gpu).expect("a healthy frame"),
        FrameOutcome::Presented
    );
    assert_eq!(
        presentation_sequence(&recorder),
        ["present"],
        "the rebuilt swapchain is not suboptimal again"
    );

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}
