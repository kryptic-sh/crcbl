//! Submitting frames: the extra batch and its hook, retirement, the ring
//! and the device's own errors.

use super::*;

// ---- frames ------------------------------------------------------------------

/// The whole join, against the null backend: shell → surface → device →
/// swapchain → acquire → submit → present → teardown, through the blocking
/// [`Presenter::open`].
#[test]
fn the_join_runs_end_to_end_on_the_null_backend() {
    use crcbl_hal::CommandEncoderDesc;

    let (mut shell, window) = shell();
    let mut events = 0;
    let extent = wait_for_configure(&mut shell, window, &mut |_| events += 1).expect("configured");

    let mut gpu = Presenter::open(
        &shell,
        window,
        extent,
        &PresenterDesc {
            label: "presenter test",
            backend: Some(GpuBackend::Null),
            ..PresenterDesc::default()
        },
    )
    .expect("the null backend opens everywhere");
    assert_eq!(gpu.extent(), extent);

    for _ in 0..4 {
        let Some(acquired) = gpu.acquire().expect("acquire") else {
            continue;
        };
        let encoder = gpu.device().create_command_encoder(&CommandEncoderDesc {
            label: Some("presenter test"),
            queue: gpu.queue(),
        });
        let command_buffer = encoder.finish().expect("an empty command buffer");
        assert_eq!(
            gpu.submit_and_present(&acquired, command_buffer)
                .expect("present"),
            FrameOutcome::Presented,
        );
    }

    gpu.resize((640, 480)).expect("resize");
    assert_eq!(
        gpu.acquire().expect("acquire").map(|f| f.extent),
        Some((640, 480))
    );
    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// **A wait that finishes unsatisfied does not retire the buffer it was
/// waiting on.**
///
/// `wait_semaphores` answers `Ok(false)` for a wait it did not satisfy, and
/// `retire_to` used to discard that `bool` and destroy the command buffer on
/// the next line — freeing memory the device may still be reading. `u64::MAX`
/// did not make it unreachable: the null device answers from its recorded
/// timeline and never looks at `timeout_ns`, which is exactly what this
/// fixture leans on.
///
/// The queue is loaded directly rather than by rendering, because a frame
/// this presenter submits signals the value it then waits for — there is no
/// sequence of public calls that leaves a value outstanding, which is why
/// the arm went unexercised.
#[test]
fn an_unsatisfied_wait_leaves_the_command_buffer_in_flight() {
    use crcbl_hal::null::NullInstance;

    let (_shell, mut gpu) = open_null_context(
        NullInstance::gpu_driven(),
        Features::TIMELINE_SEMAPHORE,
        Pacing::Off,
    );
    let semaphore = gpu.timeline.expect("the preset carries a timeline");

    // A value nothing has signalled. The device's timeline sits below it,
    // so the wait completes and reports that it was not satisfied.
    let command_buffer = gpu
        .device
        .create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("never submitted"),
            queue: gpu.queue,
        })
        .finish()
        .expect("an empty encoder finishes");
    let outstanding = u64::MAX / 2;
    gpu.in_flight.push_back((outstanding, command_buffer));

    let error = gpu
        .retire_to(0)
        .expect_err("the wait cannot be satisfied, so the buffer must not be retired");
    assert!(
        matches!(error, PresentError::Unusable(_)),
        "an unsatisfied wait is not a HAL failure — the call succeeded and said no: {error:?}"
    );
    assert_eq!(
        gpu.in_flight.front().map(|(value, _)| *value),
        Some(outstanding),
        "the buffer stays queued, still owned: dropping it here would leak it instead of \
         freeing it once the timeline catches up"
    );

    // And the same call retires it once the timeline has reached the value,
    // so the refusal is about *this* wait and not about the queue being
    // non-empty.
    gpu.device
        .signal_semaphore(semaphore, outstanding)
        .expect("the host can advance a timeline");
    gpu.retire_to(0)
        .expect("a satisfied wait retires the buffer");
    assert!(gpu.in_flight.is_empty(), "nothing is left in flight");
}

/// **A frame is recorded while only the one before it may still run**:
/// after every submit, the frame just submitted is the only one left in
/// flight, so the next frame's writes into the `FRAMES_IN_FLIGHT`-deep
/// ring land in a slot the GPU has finished with. Under `Pacing::Off`,
/// where no present wait holds the CPU back and this retirement is the
/// only thing that does.
#[test]
fn the_loop_keeps_one_frame_executing_while_it_records_the_next() {
    let (mut shell, window, _recorder, mut gpu) =
        null_context("frames in flight test", Pacing::Off);

    for frame in 1..=5u64 {
        null_frame(&mut gpu).expect("present");
        let in_flight: Vec<u64> = gpu.in_flight.iter().map(|(value, _)| *value).collect();
        assert_eq!(
            in_flight,
            vec![frame],
            "after frame {frame}'s submit only it may still run"
        );
        assert!(
            in_flight.len() < FRAMES_IN_FLIGHT,
            "the ring would be overrun"
        );
    }

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// **A deeper ring keeps more frames executing and waits further back**: the
/// depth the caller asks for is the depth both the retirement and the
/// present wait use, not the default.
#[test]
fn a_deeper_ring_keeps_more_frames_in_flight() {
    use crcbl_hal::null::{Event, NullInstance, Recorder};

    const DEPTH: usize = FRAMES_IN_FLIGHT + 1;
    let (shell, window) = shell();
    let recorder = Recorder::new();
    let pending = Presenter::request_open_on(
        Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone())),
        &shell,
        window,
        (320, 240),
        &PresenterDesc {
            label: "deep ring test",
            pacing: Pacing::Vsync,
            frames_in_flight: DEPTH,
            ..PresenterDesc::default()
        },
    )
    .expect("the null backend opens everywhere");
    let mut gpu = finish_open(pending);
    assert_eq!(gpu.frames_in_flight(), DEPTH);

    const FRAMES: u64 = 6;
    for _ in 0..FRAMES {
        null_frame(&mut gpu).expect("present");
    }
    assert_eq!(
        gpu.in_flight.len(),
        DEPTH - 1,
        "all but one slot of the ring may still be executing"
    );
    let waited: Vec<u64> = recorder
        .events()
        .iter()
        .filter_map(|event| match event {
            Event::PresentWaited { present_id, .. } => Some(*present_id),
            _ => None,
        })
        .collect();
    let depth = DEPTH as u64;
    assert_eq!(
        waited,
        (1..=FRAMES - depth).collect::<Vec<_>>(),
        "the first {depth} frames wait for nothing and the rest wait {depth} back"
    );
    gpu.destroy().expect("teardown");
}

/// An error the device reported **outside any call** stops the frame.
///
/// This is the failure mode P5.13 found in a browser and could not see from
/// the code: WebGPU hands back a pipeline object whose shader did not
/// compile and delivers the reason to the device's error channel later, so
/// every subsequent submit is silently discarded and the page draws nothing
/// while reporting itself healthy. `acquire` asks the device before it
/// records anything, which is the only point in a frame where that answer
/// can still change what happens.
#[test]
fn a_device_error_raised_between_calls_fails_the_next_frame() {
    let (mut shell, window, recorder, mut gpu) =
        null_context("device error test", Pacing::default());

    // The control: a device with nothing to report does not fail a frame.
    assert!(
        gpu.acquire().expect("a healthy device acquires").is_some(),
        "an unprovoked drain must not break every frame"
    );

    recorder.report_device_error("shader module 3 failed to compile");
    let error = gpu
        .acquire()
        .expect_err("the device reported an error before this frame");
    assert!(
        error.to_string().contains("shader module 3"),
        "the reason must survive to the caller, not just the fact: {error}"
    );

    // Reported once. A latched error would turn one bad pipeline into a
    // frame loop that can never run again.
    assert!(
        gpu.acquire()
            .expect("the error was already reported")
            .is_some(),
        "taking an error must clear it"
    );

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// An error raised on the way out still reaches the caller.
///
/// `acquire` drains the out-of-band channel at the top of a frame, so
/// everything after the last one — the final submit completing, the
/// teardown calls themselves — had no reader at all, and a run that
/// violated the specification while shutting down exited 0.
#[test]
fn a_device_error_raised_during_teardown_fails_the_run() {
    let (mut shell, window, recorder, gpu) = null_context("teardown error", Pacing::default());

    recorder.report_device_error("the swapchain was destroyed while still in use");
    let error = gpu
        .destroy()
        .expect_err("the device had an error left to report");
    assert!(
        error.to_string().contains("destroyed while still in use"),
        "the reason must survive teardown, not just the fact: {error}"
    );

    shell.destroy_window(window).expect("the window goes away");
}

// ---- the submit's extra batch and its hook ------------------------------------

/// **What rides with a frame is submitted in the frame's own batch, after
/// it, and the hook runs after the present and before a suboptimal
/// rebuild.**
///
/// The seam the engine's `--screenshot` uses: the copy out of the presented
/// image must be in the same submission as the frame that drew it, and its
/// bytes are read once the present has answered — on the image that was
/// presented, so before a rebuild could replace it.
#[test]
fn a_submit_carries_what_rides_with_it_and_reports_the_present_to_its_hook() {
    use crcbl_hal::null::Event;

    let (mut shell, window, recorder, mut gpu) = null_context("extra batch test", Pacing::Vsync);
    recorder.report_suboptimal_acquires(1);

    let acquired = gpu.acquire().expect("acquire").expect("a frame");
    let record = |gpu: &Presenter, label| {
        gpu.device()
            .create_command_encoder(&crcbl_hal::CommandEncoderDesc {
                label: Some(label),
                queue: gpu.queue(),
            })
            .finish()
            .expect("an empty command buffer")
    };
    let frame = record(&gpu, "the frame");
    let copy = record(&gpu, "the copy");
    recorder.clear();

    let mut seen = Vec::new();
    let outcome = gpu
        .submit_and_present_with::<PresentError>(&acquired, frame, &[copy], |device, outcome| {
            seen.push((outcome, presentation_sequence(&recorder)));
            device.destroy_command_buffer(copy);
            Ok(())
        })
        .expect("present");
    assert_eq!(outcome, FrameOutcome::Presented);
    assert_eq!(
        seen,
        [(FrameOutcome::Presented, vec!["present"])],
        "the hook ran once, after the present and before the rebuild"
    );
    assert_eq!(
        presentation_sequence(&recorder),
        ["present", "reconfigure"],
        "and the suboptimal rebuild still came after it"
    );
    let batches: Vec<Vec<CommandBufferHandle>> = recorder
        .events()
        .iter()
        .filter_map(|event| match event {
            Event::Submitted {
                command_buffers, ..
            } => Some(command_buffers.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        batches,
        [vec![frame, copy]],
        "one submission, the frame first and what rides with it after"
    );
    // The suboptimal rebuild drains the ring, so what joined it is read from
    // what was destroyed: the copy once, by the hook, and the frame once, by
    // the drain. A copy that had joined the ring would be destroyed again.
    assert!(gpu.in_flight.is_empty(), "the rebuild drained the ring");
    let destroyed = recorder
        .events()
        .iter()
        .filter(|event| {
            matches!(
                event,
                Event::Destroyed {
                    kind: crcbl_hal::null::ObjectKind::CommandBuffer
                }
            )
        })
        .count();
    assert_eq!(
        destroyed, 2,
        "only the frame's own buffer joins the ring; the rest are the caller's"
    );

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// **An out-of-date present reaches the hook before the rebuild, and an
/// error from the hook ends the frame there.**
///
/// The engine's `--screenshot` refuses a frame that never reached anything
/// rather than retrying it later; that refusal has to come before the
/// swapchain is rebuilt, or the run would rebuild and then fail.
#[test]
fn an_out_of_date_present_reaches_the_hook_before_the_rebuild() {
    let (mut shell, window, recorder, mut gpu) = null_context("hook refusal test", Pacing::Vsync);

    let acquired = gpu.acquire().expect("acquire").expect("a frame");
    recorder.report_swapchain_out_of_date();
    let frame = gpu
        .device()
        .create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("hook refusal test"),
            queue: gpu.queue(),
        })
        .finish()
        .expect("an empty command buffer");
    let refused = gpu
        .submit_and_present_with(&acquired, frame, &[], |_, outcome| {
            assert_eq!(outcome, FrameOutcome::Reconfigured);
            Err(PresentError::Unusable("the caller refused this frame"))
        })
        .expect_err("the hook's refusal ends the frame");
    assert!(
        matches!(
            refused,
            PresentError::Unusable("the caller refused this frame")
        ),
        "{refused}"
    );
    assert_eq!(
        reconfigures(&recorder),
        0,
        "nothing ran after the hook refused, so nothing was rebuilt"
    );

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}
