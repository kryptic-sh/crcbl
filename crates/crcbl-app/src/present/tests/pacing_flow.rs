//! Pacing the display: the resolution policy, the runtime switches and the
//! waits a frame takes on the present behind it.

use super::*;

// ---- pacing, without a device ----------------------------------------------

/// One 60 Hz cycle, for the observations below. The figures are arbitrary —
/// the resolution reads the arm, never the duration — but a plausible one
/// keeps the failure messages readable.
const OBSERVED_CYCLE: Duration = Duration::from_nanos(16_666_666);

/// The quantum a [`DisplayTiming::Stepped`] panel moves in — half the cycle
/// above, so the pair is the shape the seam's mapping actually produces: a
/// cycle that is a whole multiple of its step, and not equal to it, which
/// would have been reported as [`DisplayTiming::Fixed`] instead.
const OBSERVED_STEP: Duration = Duration::from_nanos(8_333_333);

/// Every [`DisplayTiming`] arm, for the exhaustive sweeps below.
///
/// Written out rather than derived, so that a fifth arm on the enum is a
/// compile-time decision here and not a case these tests quietly stop
/// covering.
const OBSERVATIONS: [DisplayTiming; 4] = [
    DisplayTiming::Unknown,
    DisplayTiming::Fixed {
        cycle: OBSERVED_CYCLE,
    },
    DisplayTiming::Variable {
        shortest: OBSERVED_CYCLE,
    },
    DisplayTiming::Stepped {
        cycle: OBSERVED_CYCLE,
        step: OBSERVED_STEP,
    },
];

/// Every (requested, observed) pair the resolution can be handed.
///
/// **This test is the only place three of the four `DisplayTiming` arms
/// execute anywhere in this repo.** Every driver reachable from here
/// reports `Unknown`, so `Fixed`, `Variable` and `Stepped` reach the
/// resolution here and nowhere else, on any machine — which is why the
/// policy is a method with no device in its signature.
#[test]
fn auto_is_the_only_pacing_the_display_can_change() {
    for observed in OBSERVATIONS {
        for requested in [Pacing::Vsync, Pacing::Adaptive, Pacing::Off] {
            assert_eq!(
                requested.resolve(observed),
                requested,
                "{requested:?} was asked for by name; {observed:?} must not overrule it"
            );
        }
        assert_ne!(
            Pacing::Auto.resolve(observed),
            Pacing::Auto,
            "{observed:?} left Auto unresolved, so the loop would be pacing on a request"
        );
    }

    // The policy itself, arm by arm, so a change to it has to be written
    // down here as well as in `resolve`.
    assert_eq!(
        Pacing::Auto.resolve(DisplayTiming::Unknown),
        Pacing::Vsync,
        "a display that would not say is the fallback case"
    );
    assert_eq!(
        Pacing::Auto.resolve(DisplayTiming::Fixed {
            cycle: OBSERVED_CYCLE
        }),
        Pacing::Vsync,
        "a fixed cycle is exactly what vsync is for"
    );
    assert_eq!(
        Pacing::Auto.resolve(DisplayTiming::Variable {
            shortest: OBSERVED_CYCLE
        }),
        Pacing::Adaptive,
        "a free-running display is the case adaptive sync exists for"
    );
    assert_eq!(
        Pacing::Auto.resolve(DisplayTiming::Stepped {
            cycle: OBSERVED_CYCLE,
            step: OBSERVED_STEP
        }),
        Pacing::Adaptive,
        "a quantised cycle is not a fixed one, so a fixed-vblank wait is wrong there too"
    );
}

/// Which of those resolutions costs a swapchain rebuild, decided from the
/// surface's own mode list — no device, no display, just the data a
/// `SurfaceCaps` carries.
///
/// The pairing is the whole point: `Auto` resolving to `Vsync` must leave
/// the swapchain alone, because that is the case every machine in CI takes
/// and a rebuild there would be a start-up cost paid by every run for
/// nothing.
#[test]
fn only_a_display_that_is_not_fixed_costs_a_rebuild() {
    use crcbl_hal::SurfaceCaps;

    let caps = |present_modes: Vec<PresentMode>| SurfaceCaps {
        formats: vec![Format::Bgra8UnormSrgb],
        present_modes,
        composite_alpha: vec![CompositeAlpha::Opaque],
        min_image_count: 2,
        max_image_count: 3,
        current_extent: None,
    };
    let vrr_capable = caps(vec![PresentMode::Fifo, PresentMode::FifoRelaxed]);
    let fifo_only = caps(vec![PresentMode::Fifo]);

    // What a presenter opened on `Auto` is presenting with when the
    // resolution runs: `Auto`'s preference list, resolved once by the
    // surface. Read from the same call the presenter uses rather than written
    // down, so the two cannot drift.
    let opened = vrr_capable.choose_present_mode(Pacing::Auto.preferences());
    assert_eq!(opened, PresentMode::Fifo);

    for observed in OBSERVATIONS {
        let effective = Pacing::Auto.resolve(observed);
        let wanted = vrr_capable.choose_present_mode(effective.preferences());
        let rebuilds = wanted != opened;
        assert_eq!(
            rebuilds,
            matches!(
                observed,
                DisplayTiming::Variable { .. } | DisplayTiming::Stepped { .. }
            ),
            "{observed:?} resolved to {effective:?} and wanted {wanted:?}, \
             which is the wrong side of a swapchain rebuild"
        );
    }

    // The same resolution on a surface that has nothing to rebuild *to*.
    // `choose_present_mode` falls back to Fifo, so the mode does not change
    // and no swapchain is spent finding that out.
    for observed in OBSERVATIONS {
        let effective = Pacing::Auto.resolve(observed);
        assert_eq!(
            fifo_only.choose_present_mode(effective.preferences()),
            fifo_only.choose_present_mode(Pacing::Auto.preferences()),
            "{observed:?} rebuilt a Fifo-only surface to the mode it already had"
        );
    }
}

/// Which present a frame waits for, without a GPU and without spending the
/// time.
#[test]
fn a_frame_waits_for_the_present_frames_in_flight_behind_it() {
    let depth = FRAMES_IN_FLIGHT as u64;

    // Still filling: the first `FRAMES_IN_FLIGHT` frames have nothing that
    // far back, and present ids start at 1 rather than 0.
    for submitted in 0..depth {
        assert_eq!(
            Presenter::present_to_wait_for(submitted, Pacing::Vsync, FRAMES_IN_FLIGHT),
            None,
            "frame {} has only {submitted} presents behind it",
            submitted + 1
        );
    }

    for submitted in depth..depth + 8 {
        let waited = Presenter::present_to_wait_for(submitted, Pacing::Vsync, FRAMES_IN_FLIGHT)
            .expect("the loop has filled");
        assert_eq!(
            waited,
            submitted + 1 - depth,
            "the frame about to start is {}, so it waits {depth} back",
            submitted + 1
        );
        assert!(
            waited < submitted,
            "waiting on present {submitted}, the one just submitted, would drain the \
             pipeline to a single frame"
        );
    }
}

/// `Pacing::Off` asked not to be paced by the display, and a wait for a
/// frame to be on screen is exactly that.
#[test]
fn pacing_off_waits_for_nothing() {
    for submitted in 0..8 {
        assert_eq!(
            Presenter::present_to_wait_for(submitted, Pacing::Off, FRAMES_IN_FLIGHT),
            None,
            "submitted {submitted}"
        );
        assert!(
            Presenter::present_to_wait_for(submitted, Pacing::Adaptive, FRAMES_IN_FLIGHT).is_some()
                == Presenter::present_to_wait_for(submitted, Pacing::Vsync, FRAMES_IN_FLIGHT)
                    .is_some(),
            "adaptive still follows the display when it can, so it waits when vsync does"
        );
    }
}

/// The prefix `crates/crcbl-shell/tests/run-wayland-e2e.sh` greps for, and
/// the start of the line `Presenter::settle_pacing` writes.
const PACING_LINE: &str = "hal: display timing ";

/// **The presenter says which pair it resolved, not just what it landed on.**
///
/// `Pacing::resolve`'s own test walks every (request, observation) pair;
/// what nothing read until now is that a *run* reports the pair it took.
/// "Asked for `Auto`, display said nothing, running vsync" and "asked for
/// `Off`" are different runs, and a line naming only the result cannot tell
/// them apart — so two requests are driven through here and the whole line
/// asserted for each.
///
/// The observation half is `Unknown` in both, because the null device has no
/// display to have a cadence and says so; the other three
/// [`DisplayTiming`] arms need a driver that has never answered anything
/// else on any machine this repo has run on (see
/// [`Presenter::effective_pacing`]).
#[test]
fn the_pacing_resolution_says_which_pair_it_took() {
    use crcbl_hal::CommandEncoderDesc;
    use crcbl_hal::null::NullInstance;

    let logs = crcbl_core::log::capture();
    // A present, because the display is only asked after one — see
    // `settle_pacing` for why that order is the only one that can work.
    for pacing in [Pacing::Auto, Pacing::Off] {
        let (_shell, mut gpu) =
            open_null_context(NullInstance::gpu_driven(), Features::empty(), pacing);
        let acquired = gpu.acquire().expect("acquire").expect("no resize happened");
        let encoder = gpu.device().create_command_encoder(&CommandEncoderDesc {
            label: Some("pacing test"),
            queue: gpu.queue(),
        });
        let command_buffer = encoder.finish().expect("an empty command buffer");
        assert_eq!(
            gpu.submit_and_present(&acquired, command_buffer)
                .expect("present"),
            FrameOutcome::Presented,
        );
        gpu.drain().expect("the frame was submitted and presented");
        gpu.destroy()
            .expect("teardown is in the seam's stated order");
    }

    let records = logs.records();
    let said: Vec<_> = records
        .iter()
        .filter(|record| record.message.starts_with(PACING_LINE))
        .collect();
    assert_eq!(said.len(), 2, "once per presenter: {records:?}");
    assert!(said.iter().all(|record| record.level == log::Level::Info));
    assert_eq!(
        said[0].message, "hal: display timing Unknown; asked for Auto, pacing Vsync",
        "a display that will not say is the vsync fallback, and `Auto` is \
         not the answer it resolved to",
    );
    assert_eq!(
        said[1].message, "hal: display timing Unknown; asked for Off, pacing Off",
        "a concrete request comes back unchanged, and the line still says so",
    );
}

/// The wiring, read off the device rather than off the presenter: every
/// present is numbered, and every frame past the first `FRAMES_IN_FLIGHT`
/// waits for one that has already been presented.
#[test]
fn the_loop_numbers_its_presents_and_waits_for_the_older_ones() {
    use crcbl_hal::null::Event;

    let (mut shell, window, recorder, mut gpu) = null_context("present pacing test", Pacing::Vsync);

    const FRAMES: u64 = 5;
    for _ in 0..FRAMES {
        assert_eq!(
            null_frame(&mut gpu).expect("present"),
            FrameOutcome::Presented,
        );
    }

    let events = recorder.events();
    let presented: Vec<Option<u64>> = events
        .iter()
        .filter_map(|event| match event {
            Event::Presented { present_id, .. } => Some(*present_id),
            _ => None,
        })
        .collect();
    assert_eq!(
        presented,
        (1..=FRAMES).map(Some).collect::<Vec<_>>(),
        "every present is numbered, from one, with no gaps"
    );

    let waited: Vec<u64> = events
        .iter()
        .filter_map(|event| match event {
            Event::PresentWaited { present_id, .. } => Some(*present_id),
            _ => None,
        })
        .collect();
    let depth = FRAMES_IN_FLIGHT as u64;
    assert_eq!(
        waited,
        (1..=FRAMES - depth).collect::<Vec<_>>(),
        "the first {depth} frames wait for nothing and the rest wait {depth} back"
    );

    // The same claim again, from the order of the stream rather than from
    // the counts: a wait never names a present that has not happened.
    let mut presented_so_far = 0;
    for event in &events {
        match event {
            Event::Presented { .. } => presented_so_far += 1,
            Event::PresentWaited { present_id, .. } => assert!(
                *present_id <= presented_so_far,
                "waited for present {present_id} with only {presented_so_far} presented"
            ),
            _ => {}
        }
    }

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// The runtime switch, against a backend that records what the swapchain
/// did: a pacing change rebuilds when — and only when — the present mode
/// moves.
///
/// # What this cannot see
///
/// That the display is asked **once** is structural (one
/// `observed_timing.is_some()` guard) and is not observable here: the null
/// backend answers `DisplayTiming::Unknown` however often it is asked, so a
/// run that queried every frame would record exactly the same events. What
/// is observable is the consequence — an `Auto` that resolves to vsync
/// costs no swapchain, and a later `Auto` settles against the sample
/// already taken rather than starting again from a request.
#[test]
fn a_pacing_switch_rebuilds_the_swapchain_only_when_the_mode_moves() {
    let (mut shell, window, recorder, mut gpu) =
        null_context("pacing switch test", Pacing::default());

    // Before any present there is no observation, so the request is `Auto`
    // and the answer is the vsync the swapchain was opened on.
    assert_eq!(gpu.pacing(), Pacing::Auto, "the default is Auto");
    assert_eq!(gpu.effective_pacing(), Pacing::Vsync);
    assert_eq!(gpu.config.present_mode, PresentMode::Fifo);

    let present = |gpu: &mut Presenter| {
        assert_eq!(null_frame(gpu).expect("present"), FrameOutcome::Presented,);
    };
    for _ in 0..3 {
        present(&mut gpu);
    }

    // The null display says `Unknown`, which is the fallback arm, so the
    // resolution changed nothing and spent nothing.
    assert_eq!(gpu.pacing(), Pacing::Auto, "the request is not rewritten");
    assert_eq!(gpu.effective_pacing(), Pacing::Vsync);
    assert_eq!(
        reconfigures(&recorder),
        0,
        "an Auto that resolved to vsync rebuilt the swapchain it was already using"
    );

    // Vsync by name is the mode already presenting: same answer, and a
    // settings screen re-applying it must not cost a swapchain.
    gpu.set_pacing(Pacing::Vsync).expect("switching to vsync");
    assert_eq!(gpu.pacing(), Pacing::Vsync);
    assert_eq!(gpu.effective_pacing(), Pacing::Vsync);
    assert_eq!(
        reconfigures(&recorder),
        0,
        "vsync over vsync rebuilt the swapchain"
    );

    // Off is a different mode on this surface — no `FifoRelaxed`, so
    // `Mailbox` — and that is what a rebuild is for.
    gpu.set_pacing(Pacing::Off).expect("switching to no sync");
    assert_eq!(gpu.effective_pacing(), Pacing::Off);
    assert_eq!(gpu.config.present_mode, PresentMode::Mailbox);
    assert_eq!(
        reconfigures(&recorder),
        1,
        "the mode moved and the swapchain did not"
    );

    gpu.set_pacing(Pacing::Off)
        .expect("switching to no sync again");
    assert_eq!(
        reconfigures(&recorder),
        1,
        "re-applying the mode in force rebuilt it again"
    );

    // Back to Auto: it settles against the observation already taken —
    // `Unknown`, so vsync — rather than asking the display a second time.
    gpu.set_pacing(Pacing::Auto)
        .expect("switching back to auto");
    assert_eq!(gpu.pacing(), Pacing::Auto);
    assert_eq!(gpu.effective_pacing(), Pacing::Vsync);
    assert_eq!(gpu.config.present_mode, PresentMode::Fifo);
    assert_eq!(reconfigures(&recorder), 2);

    // And the loop still runs on the swapchain all of that rebuilt.
    present(&mut gpu);

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// The rollback when the swapchain cannot be rebuilt: a settings screen
/// whose apply fails must be left describing the swapchain that is still
/// configured, not the pacing that did not take.
///
/// The null backend never fails on its own, so the fault is injected
/// through the recorder — the same knob a reviewer would use to make the
/// rollback observable at all.
#[test]
fn a_failed_pacing_switch_rolls_back_the_request_the_effective_and_the_mode() {
    let (mut shell, window, recorder, mut gpu) =
        null_context("pacing rollback test", Pacing::default());

    // The presenter is on Auto -> vsync -> Fifo, and Off is a different mode
    // on this surface (no `FifoRelaxed`, so Mailbox), so the switch is the
    // one that has to rebuild — and therefore the one that can fail.
    assert_eq!(gpu.pacing(), Pacing::Auto);
    assert_eq!(gpu.effective_pacing(), Pacing::Vsync);
    assert_eq!(gpu.config.present_mode, PresentMode::Fifo);

    recorder.fail_next_reconfigures(1);
    let error = gpu
        .set_pacing(Pacing::Off)
        .expect_err("the injected fault must surface as an error");

    assert!(
        matches!(
            error,
            PresentError::Surface(SurfaceError::Hal(HalError::OutOfDeviceMemory))
        ),
        "{error}"
    );

    // The request, the effective pacing and the swapchain mode rolled back
    // together, rather than any of them describing the change that failed.
    assert_eq!(gpu.pacing(), Pacing::Auto, "the request is not rewritten");
    assert_eq!(
        gpu.effective_pacing(),
        Pacing::Vsync,
        "the effective pacing does not describe a swapchain that does not exist"
    );
    assert_eq!(
        gpu.config.present_mode,
        PresentMode::Fifo,
        "the swapchain is still the one that was configured"
    );
    assert_eq!(
        reconfigures(&recorder),
        0,
        "a failed reconfigure must not record itself as a success"
    );

    // The fault was consumed, not latched: the same switch succeeds now,
    // and the presenter stayed usable throughout.
    gpu.set_pacing(Pacing::Off)
        .expect("the fault was injected once, not forever");
    assert_eq!(gpu.effective_pacing(), Pacing::Off);
    assert_eq!(gpu.config.present_mode, PresentMode::Mailbox);

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}

/// **A frame whose pacing wait timed out is still rendered and still
/// presented**, which is the whole of the policy that arm exists to carry
/// out: a frame skipped because the *last* one was late is two frames lost
/// instead of one.
///
/// The observable is the recorder's event sequence for the one frame, and
/// it has to separate three candidate presenters rather than two. One that
/// renders anyway leaves `wait timed out`, an `acquire` and a `present`.
/// One that treated the timeout the way it treats
/// [`SurfaceError::OutOfDate`] would leave the lapsed wait and **nothing
/// else** — no image was ever taken — and hand its caller
/// [`FrameOutcome::Reconfigured`] for a frame that never reached the
/// display. One that let the error propagate leaves that same truncated
/// sequence but fails the frame outright, so the outcome assertion is what
/// separates those two from each other and the sequence is what separates
/// both from the right answer.
///
/// Naming the lapsed wait apart from an answered one is the other half.
/// Every candidate above presents on a frame whose wait *succeeded*, so an
/// assertion that could not see the refusal would pass on an injection that
/// silently reached nothing — which is exactly what an injection on a device
/// without [`Features::PRESENT_FEEDBACK`] does, and why this presenter asks
/// for the capability on an adapter built to have it.
///
/// The frame after it is the seam's other claim — "let the next wait catch
/// up" — and it is testable only because
/// [`Recorder::report_present_wait_timeouts`](crcbl_hal::null::Recorder::report_present_wait_timeouts)
/// is counted rather than latched.
#[test]
fn a_timed_out_pacing_wait_still_renders_and_presents_the_frame() {
    use crcbl_hal::null::NullInstance;

    let (mut shell, window, recorder, mut gpu) = null_context_with(
        NullInstance::gpu_driven().with_present_feedback(),
        "timed-out wait test",
        Pacing::Vsync,
        Features::PRESENT_FEEDBACK,
    );
    assert!(
        gpu.device()
            .caps()
            .features
            .contains(Features::PRESENT_FEEDBACK),
        "a device that cannot observe presents cannot be told one was late, \
         and every assertion below would pass without the injection landing"
    );

    // Fill the pipeline: the first `FRAMES_IN_FLIGHT` frames have nothing
    // far enough behind them to wait for, so none of them would consume the
    // injection or exercise the arm.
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

    // The control: the same frame with its wait answered, so the sequence
    // below is this one with the wait's answer changed and nothing else.
    recorder.clear();
    assert_eq!(
        null_frame(&mut gpu).expect("a healthy frame"),
        FrameOutcome::Presented
    );
    assert_eq!(
        paced_frame_sequence(&recorder),
        ["wait", "acquire", "present"],
        "a paced frame waits, then takes an image, then presents it: {:?}",
        recorder.events()
    );

    recorder.report_present_wait_timeouts(1);
    recorder.clear();
    assert_eq!(
        null_frame(&mut gpu).expect("a display that is behind does not fail the frame"),
        FrameOutcome::Presented,
        "the frame reached the display, so the loop counts it as presented"
    );
    assert_eq!(
        paced_frame_sequence(&recorder),
        ["wait timed out", "acquire", "present"],
        "the frame is rendered anyway: a presenter that skipped or failed it \
         stops after the wait: {:?}",
        recorder.events()
    );
    assert_eq!(
        reconfigures(&recorder),
        0,
        "and a late display is not a resize, so nothing is rebuilt"
    );

    // The next wait catches up, which the arm's comment promises and only a
    // counted injection can show.
    recorder.clear();
    assert_eq!(
        null_frame(&mut gpu).expect("a healthy frame"),
        FrameOutcome::Presented
    );
    assert_eq!(
        paced_frame_sequence(&recorder),
        ["wait", "acquire", "present"],
        "the stall was one frame's, not this device's forever"
    );

    gpu.destroy().expect("teardown");
    shell.destroy_window(window).expect("the window goes away");
}
