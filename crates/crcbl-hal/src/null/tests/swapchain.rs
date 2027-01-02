//! Swapchains: acquire, present, reconfigure and injected faults.

use super::*;

/// A device with timeline semaphores gets binary acquire/present semaphores;
/// the portable preset, modelling WebGPU's implicit `getCurrentTexture`, gets
/// `None` for both. The renderer's splice is
/// the same code in each case — see [`crate::swapchain`].
#[test]
fn swapchain_acquire_matches_each_presets_sync_model() {
    for (instance, features, expect_semaphores) in [
        (NullInstance::gpu_driven(), Features::GPU_DRIVEN, true),
        (NullInstance::portable(), Features::COMPUTE, false),
    ] {
        let device = instance
            .create_device(&DeviceDesc {
                required_features: features,
                ..DeviceDesc::for_adapter(AdapterId(0))
            })
            .expect("device");
        // SAFETY: the offscreen target holds no pointers, so the contract on
        // `create_surface` is vacuous for it.
        let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }
            .expect("offscreen surface");

        let caps = instance
            .surface_caps(surface, AdapterId(0))
            .expect("surface caps");
        let format = caps.preferred_format().expect("a format");
        let swapchain = device
            .create_swapchain(&SwapchainDesc {
                label: Some("main"),
                surface,
                format,
                extent: (320, 200),
                image_count: 3,
                present_mode: caps.choose_present_mode(&[PresentMode::Mailbox, PresentMode::Fifo]),
                composite_alpha: CompositeAlpha::Opaque,
            })
            .expect("swapchain");

        let first = device.acquire_next_frame(swapchain).expect("acquire");
        assert_eq!(first.index, 0);
        assert!(!first.suboptimal);
        assert_eq!(first.acquire_semaphore.is_some(), expect_semaphores);
        assert_eq!(first.present_semaphore.is_some(), expect_semaphores);
        // The image, the view and the extent are never optional: every backend
        // has all three, which is why they sit beside the semaphores instead of
        // being rebuilt by every caller.
        assert_eq!(first.extent, (320, 200));

        // The ring rotates and eventually wraps.
        let second = device.acquire_next_frame(swapchain).expect("acquire");
        assert_eq!(second.index, 1);
        assert_ne!(second.image, first.image);
        assert_ne!(
            second.view, first.view,
            "one view per ring image, not one shared view"
        );
        let third = device.acquire_next_frame(swapchain).expect("acquire");
        assert_eq!(third.index, 2);
        let wrapped = device.acquire_next_frame(swapchain).expect("acquire");
        assert_eq!(wrapped.index, 0);
        assert_eq!(wrapped.image, first.image);

        let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
        let waits: Vec<_> = wrapped.present_semaphore.into_iter().collect();
        device
            .present(
                queue,
                &PresentInfo {
                    swapchain,
                    waits: &waits,
                    present_id: None,
                },
            )
            .expect("present");

        // Reconfiguring keeps the handle valid and restarts the ring.
        device
            .reconfigure_swapchain(
                swapchain,
                &SwapchainDesc {
                    label: Some("main"),
                    surface,
                    format,
                    extent: (640, 400),
                    image_count: 3,
                    present_mode: PresentMode::Fifo,
                    composite_alpha: CompositeAlpha::Opaque,
                },
            )
            .expect("reconfigure");
        let after = device.acquire_next_frame(swapchain).expect("acquire");
        assert_eq!(after.index, 0);
        // Obligation 3: the frame reports the size it was configured at, and a
        // reconfigure shows up in it immediately.
        assert_eq!(after.extent, (640, 400));
        // A reconfigure reissues the images *and* their views, so anything held
        // across it is dead — the generational handle turning a stale reference
        // into a clean failure rather than an alias. `crcbl-vk` must do the
        // same, and this is the cheap place to find out that a caller cached
        // one.
        assert_ne!(after.image, first.image);
        assert_ne!(after.view, first.view);
        assert!(
            device
                .create_image_view(&ImageViewDesc {
                    label: None,
                    image: first.image,
                    view_type: ImageViewType::D2,
                    format,
                    range: ImageSubresourceRange::all(format),
                })
                .is_err(),
            "an image handle must not survive a reconfigure"
        );

        device.destroy_swapchain(swapchain);
        instance.destroy_surface(surface);
    }
}

/// Regression test. `reconfigure_swapchain` used to replace only the images and
/// their views, leaving the acquire/present semaphore vectors at their original
/// length — so growing the image count and acquiring past the old length
/// indexed off the end of them and panicked. The four vectors are one
/// invariant; `build_ring` is what keeps them so.
#[test]
fn reconfiguring_to_a_larger_ring_reissues_the_semaphores_too() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let desc = SwapchainDesc {
        label: None,
        surface,
        format: Format::Bgra8UnormSrgb,
        extent: (8, 8),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device.create_swapchain(&desc).expect("swapchain");
    device
        .reconfigure_swapchain(
            swapchain,
            &SwapchainDesc {
                image_count: 3,
                ..desc
            },
        )
        .expect("reconfigure");

    // The third acquire is the one that used to panic.
    for expected in 0..3 {
        let frame = device.acquire_next_frame(swapchain).expect("acquire");
        assert_eq!(frame.index, expected);
        assert!(
            frame.acquire_semaphore.is_some() && frame.present_semaphore.is_some(),
            "a semaphore-carrying ring has a pair per slot, for every slot"
        );
    }

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

/// The seam's answer for a device that cannot observe presents: the wait is
/// answered rather than refused, it still resolves what it was given, and not
/// even an injected timeout makes it refuse.
///
/// All three halves matter. A refusal would put a branch on every frame of
/// every caller for a condition that cannot change after device creation, and
/// the caller that skipped the branch would turn a missing capability into a
/// failed frame. Answering it without looking at the handle would let a wait on
/// a destroyed swapchain — a real ordering bug in a frame loop — pass unnoticed
/// on the one backend whose whole job is noticing. And
/// [`Recorder::report_present_wait_timeouts`] must not reach past the
/// capability: a device that cannot observe presents cannot observe one being
/// late either, so the report stays owed until a device that claims
/// [`Features::PRESENT_FEEDBACK`] takes it — which is what the second device
/// below is for, and what proves the first one refrained rather than having
/// nothing to refrain from.
#[test]
fn a_present_wait_is_answered_not_refused_and_still_checks_its_swapchain() {
    let instance = NullInstance::gpu_driven();
    let recorder = instance.recorder();
    let device = open(&instance);
    assert!(
        !device.caps().features.contains(Features::PRESENT_FEEDBACK),
        "there is no display under this backend, so it must not claim to see one"
    );
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let swapchain = device
        .create_swapchain(&SwapchainDesc {
            label: None,
            surface,
            format: Format::Bgra8UnormSrgb,
            extent: (8, 8),
            image_count: 2,
            present_mode: PresentMode::Fifo,
            composite_alpha: CompositeAlpha::Opaque,
        })
        .expect("swapchain");

    device
        .wait_until_presented(swapchain, 7, Duration::from_secs(30))
        .expect("a device without the capability answers, it does not refuse");
    assert!(
        recorder.events().contains(&Event::PresentWaited {
            swapchain,
            present_id: 7,
            timed_out: false,
        }),
        "the request is what a test of a caller's pacing reads, so it is recorded"
    );

    // Nor can a timeout be injected onto a device that cannot observe presents:
    // the seam's `Ok` is unconditional there, so the injection is left owed
    // rather than spent by a device that had no business honouring it.
    recorder.report_present_wait_timeouts(1);
    device
        .wait_until_presented(swapchain, 7, Duration::from_secs(30))
        .expect("still no capability, so still no refusal to make");
    let capable = NullInstance::gpu_driven()
        .with_present_feedback()
        .with_recorder(recorder.clone());
    let paced = open(&capable);
    assert!(
        paced.caps().features.contains(Features::PRESENT_FEEDBACK),
        "the builder is what makes the injection above reachable at all"
    );
    // SAFETY: an offscreen target holds no platform pointers.
    let other_surface =
        unsafe { capable.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let other_swapchain = paced
        .create_swapchain(&SwapchainDesc {
            label: None,
            surface: other_surface,
            format: Format::Bgra8UnormSrgb,
            extent: (8, 8),
            image_count: 2,
            present_mode: PresentMode::Fifo,
            composite_alpha: CompositeAlpha::Opaque,
        })
        .expect("swapchain");
    let lapsed = paced
        .wait_until_presented(other_swapchain, 7, Duration::from_secs(30))
        .expect_err("the report was still owed, so the first device that can honour it does");
    assert!(matches!(lapsed, SurfaceError::Timeout), "{lapsed}");
    paced.destroy_swapchain(other_swapchain);
    capable.destroy_surface(other_surface);

    device.destroy_swapchain(swapchain);
    let error = device
        .wait_until_presented(swapchain, 8, Duration::from_secs(30))
        .expect_err("the swapchain is gone");
    assert!(
        matches!(error, SurfaceError::Hal(HalError::InvalidHandle { .. })),
        "{error}"
    );
    instance.destroy_surface(surface);
}

/// A present needs a frame to present, on the backend whose whole purpose is to
/// model the seam's rules with no driver in the room.
///
/// This was the last of those rules the null backend could not state: it kept a
/// ring cursor but no record of the outstanding acquire, so it had nothing to
/// refuse a present against, while `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` had
/// each been answering "present without a matching `acquire_next_frame`" all
/// along. `a_present_without_an_acquire_is_refused` in
/// `crates/crcbl/tests/hal_seam_e2e.rs` is the same assertions against a real
/// device; this is the half that needs no ICD.
///
/// The reconfigure arm is the one with teeth. A reconfigure reissues the whole
/// ring, so an index acquired before it points into images that no longer
/// exist — presenting it is a use-after-free rather than a stale number.
#[test]
fn a_present_without_a_matching_acquire_is_refused() {
    let instance = NullInstance::gpu_driven();
    let recorder = instance.recorder();
    let device = open(&instance);
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("every device has a graphics queue");
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let desc = |extent| SwapchainDesc {
        label: None,
        surface,
        format: Format::Bgra8UnormSrgb,
        extent,
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device.create_swapchain(&desc((8, 8))).expect("swapchain");
    let present_now = || {
        device.present(
            queue,
            &PresentInfo {
                swapchain,
                waits: &[],
                present_id: None,
            },
        )
    };
    let refused = |error: SurfaceError, case: &str| {
        let SurfaceError::Hal(HalError::InvalidDescriptor(message)) = error else {
            panic!("{case} was refused as the wrong kind of error: {error}");
        };
        assert!(
            message.contains("without a matching acquire_next_frame"),
            "{case}: {message}"
        );
    };

    recorder.clear();
    refused(
        present_now().expect_err("nothing has been acquired yet"),
        "a present before any acquire",
    );
    assert_eq!(
        recorder.events().len(),
        0,
        "a refused present must record nothing: {:?}",
        recorder.events()
    );

    // Acquired, so it goes through — a backend that refused every present would
    // satisfy the assertion above and fail this one.
    device.acquire_next_frame(swapchain).expect("acquire");
    present_now().expect("an acquired frame is one to present");

    // The present took the slot, so the same frame cannot go twice.
    refused(
        present_now().expect_err("that frame has already been presented"),
        "a second present of the same frame",
    );

    // And a reconfigure reissues the ring the index pointed into.
    device.acquire_next_frame(swapchain).expect("acquire");
    device
        .reconfigure_swapchain(swapchain, &desc((16, 16)))
        .expect("reconfigure");
    refused(
        present_now().expect_err("the reconfigure destroyed the frame that was acquired"),
        "a present across a reconfigure",
    );

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

/// The out-of-date injection, from the seam's side: while the latch is set,
/// **all three** of the calls a frame makes on a swapchain report
/// [`SurfaceError::OutOfDate`], and only a reconfigure that actually rebuilt
/// something clears it.
///
/// All three, because a resize does not pick one: a frame loop that handles it
/// at acquire and not at present — or the reverse — works on the driver it was
/// written against and stalls on the next one. And a *failed* reconfigure must
/// not clear it, or a caller whose rebuild ran out of memory would go straight
/// back to presenting against a swapchain the surface has outgrown.
#[test]
fn an_out_of_date_swapchain_fails_every_presentation_call_until_a_reconfigure_clears_it() {
    let instance = NullInstance::gpu_driven();
    let recorder = instance.recorder();
    let device = open(&instance);
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("every device has a graphics queue");
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let desc = SwapchainDesc {
        label: None,
        surface,
        format: Format::Bgra8UnormSrgb,
        extent: (8, 8),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device.create_swapchain(&desc).expect("swapchain");

    // The control: a swapchain nobody has resized answers all three.
    let frame = device.acquire_next_frame(swapchain).expect("acquire");
    device
        .present(
            queue,
            &PresentInfo {
                swapchain,
                waits: frame.present_semaphore.as_slice(),
                present_id: Some(1),
            },
        )
        .expect("present");
    device
        .wait_until_presented(swapchain, 1, Duration::from_secs(30))
        .expect("wait");

    recorder.clear();
    recorder.report_swapchain_out_of_date();

    let acquire = device
        .acquire_next_frame(swapchain)
        .expect_err("the surface moved under the swapchain");
    assert!(matches!(acquire, SurfaceError::OutOfDate), "{acquire}");
    let present = device
        .present(
            queue,
            &PresentInfo {
                swapchain,
                waits: frame.present_semaphore.as_slice(),
                present_id: Some(2),
            },
        )
        .expect_err("and present is where a resize is usually noticed");
    assert!(matches!(present, SurfaceError::OutOfDate), "{present}");
    let wait = device
        .wait_until_presented(swapchain, 1, Duration::from_secs(30))
        .expect_err("and the pacing wait cannot wait for a frame that will not land");
    assert!(matches!(wait, SurfaceError::OutOfDate), "{wait}");
    assert_eq!(
        recorder.events().len(),
        0,
        "a refused presentation call must record nothing: {:?}",
        recorder.events()
    );

    // The handle is still resolved first, so a swapchain the caller destroyed
    // reports the caller's own bug rather than the resize sitting on top of it.
    let doomed = device.create_swapchain(&desc).expect("swapchain");
    device.destroy_swapchain(doomed);
    let dead = device
        .acquire_next_frame(doomed)
        .expect_err("a destroyed swapchain hands out nothing");
    assert!(
        matches!(dead, SurfaceError::Hal(HalError::InvalidHandle { .. })),
        "an out-of-date latch must not mask a stale handle: {dead}"
    );

    // A reconfigure that failed rebuilt nothing, so it clears nothing.
    recorder.fail_next_reconfigures(1);
    device
        .reconfigure_swapchain(swapchain, &desc)
        .expect_err("the injected fault");
    let still = device
        .acquire_next_frame(swapchain)
        .expect_err("a rebuild that did not happen has not fixed anything");
    assert!(matches!(still, SurfaceError::OutOfDate), "{still}");

    // One that succeeded does.
    device
        .reconfigure_swapchain(swapchain, &desc)
        .expect("reconfigure");
    device
        .acquire_next_frame(swapchain)
        .expect("the rebuilt swapchain matches the surface again");

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

/// The suboptimal injection, from the seam's side: it reaches
/// [`AcquiredFrame::suboptimal`], every presentation call keeps working while it
/// is owed, and **it runs out**.
///
/// Running out is the half that had to be decided rather than copied. Its
/// sibling [`Recorder::report_swapchain_out_of_date`] latches, because a
/// driver's out-of-date swapchain stays out of date until something rebuilds it
/// and a caller that ignores it has to keep being told. A latch here would
/// behave the other way round: the engine answers a suboptimal frame by
/// reconfiguring, so a latch would have a driven loop rebuild on every frame it
/// ever ran, and a test of that loop would hang instead of failing. A count
/// cannot do that.
#[test]
fn a_suboptimal_acquire_is_counted_out_and_presents_all_the_same() {
    let instance = NullInstance::gpu_driven();
    let recorder = instance.recorder();
    let device = open(&instance);
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("every device has a graphics queue");
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let desc = SwapchainDesc {
        label: None,
        surface,
        format: Format::Bgra8UnormSrgb,
        extent: (8, 8),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device.create_swapchain(&desc).expect("swapchain");

    // The control: nothing has moved under this swapchain.
    assert!(
        !device
            .acquire_next_frame(swapchain)
            .expect("acquire")
            .suboptimal,
        "a swapchain nobody has disturbed still matches its surface"
    );

    const OWED: u32 = 2;
    recorder.report_suboptimal_acquires(OWED);
    for spent in 0..OWED {
        let frame = device
            .acquire_next_frame(swapchain)
            .expect("a suboptimal swapchain hands out frames; it does not refuse them");
        assert!(frame.suboptimal, "acquire {spent} of the {OWED} injected");
        let present_id = u64::from(spent) + 1;
        device
            .present(
                queue,
                &PresentInfo {
                    swapchain,
                    waits: frame.present_semaphore.as_slice(),
                    present_id: Some(present_id),
                },
            )
            .expect("and presents them, which is the whole difference from out of date");
        device
            .wait_until_presented(swapchain, present_id, Duration::from_secs(30))
            .expect("a frame that reached the swapchain can be waited for");
    }

    assert!(
        !device
            .acquire_next_frame(swapchain)
            .expect("acquire")
            .suboptimal,
        "the injection is spent; a report that did not run out would reconfigure forever"
    );

    // A refused acquire spends none of it: the out-of-date latch answers before
    // the count is read, so what a caller is owed outlives the resize it is
    // about to handle rather than being eaten by it.
    recorder.report_suboptimal_acquires(1);
    recorder.report_swapchain_out_of_date();
    let refused = device
        .acquire_next_frame(swapchain)
        .expect_err("the surface moved under the swapchain");
    assert!(matches!(refused, SurfaceError::OutOfDate), "{refused}");
    device
        .reconfigure_swapchain(swapchain, &desc)
        .expect("reconfigure");
    assert!(
        device
            .acquire_next_frame(swapchain)
            .expect("acquire")
            .suboptimal,
        "the refused acquire consumed nothing"
    );

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

/// The present-wait timeout, from the seam's side: a device that claims
/// [`Features::PRESENT_FEEDBACK`] can be made to let a wait lapse, the frame it
/// was waiting on is still there to be acquired and presented, and **it runs
/// out**.
///
/// The capability is half the mechanism. `wait_until_presented` has two legal
/// answers and the flag is what picks between them, so a null device that never
/// claimed the flag could only ever give the immediate one — which is why the
/// timeout arm of every frame loop in this workspace was unreachable until
/// [`NullInstance::with_present_feedback`] existed.
/// [`a_present_wait_is_answered_not_refused_and_still_checks_its_swapchain`]
/// covers the other side, that the flag is load-bearing rather than decorative:
/// the same injection reaches nothing on a device that does not claim it.
///
/// Running out rather than latching is the decision this injector owed. A latch
/// would not spin the way a latched suboptimal report would — the caller's
/// answer to a timeout is to render the frame anyway, so nothing rebuilds and
/// nothing retries — but nothing would clear it either: a resize is cleared by
/// the rebuild that answers it, and no caller has an action that makes a
/// stalled compositor catch up. The seam calls a timeout expected traffic that
/// the next wait catches up from, so the recovery is part of the behaviour, and
/// only a count lets a test watch it happen.
#[test]
fn a_present_wait_times_out_while_it_is_owed_and_is_counted_out() {
    let instance = NullInstance::gpu_driven().with_present_feedback();
    let recorder = instance.recorder();
    let device = open(&instance);
    assert!(
        device.caps().features.contains(Features::PRESENT_FEEDBACK),
        "the injection below reaches nothing on a device that cannot observe presents"
    );
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("every device has a graphics queue");
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let desc = SwapchainDesc {
        label: None,
        surface,
        format: Format::Bgra8UnormSrgb,
        extent: (8, 8),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device.create_swapchain(&desc).expect("swapchain");

    // The control: nothing has been injected, so the capable device answers
    // exactly as the featureless one did.
    device
        .wait_until_presented(swapchain, 1, Duration::from_secs(30))
        .expect("a wait nobody delayed is answered at once");
    assert_eq!(
        recorder.events().last(),
        Some(&Event::PresentWaited {
            swapchain,
            present_id: 1,
            timed_out: false,
        }),
        "and is recorded as answered, which is what the injected ones are read against"
    );

    const OWED: u32 = 2;
    recorder.report_present_wait_timeouts(OWED);
    for spent in 0..OWED {
        let present_id = u64::from(spent) + 1;
        let lapsed = device
            .wait_until_presented(swapchain, present_id, Duration::from_secs(30))
            .expect_err("a timeout is still owed, so this wait must lapse");
        assert!(
            matches!(lapsed, SurfaceError::Timeout),
            "wait {spent} of the {OWED} injected: {lapsed}"
        );
        assert_eq!(
            recorder.events().last(),
            Some(&Event::PresentWaited {
                swapchain,
                present_id,
                timed_out: true,
            }),
            "the refusal is recorded beside the request, or a caller that renders \
             the frame anyway leaves a stream indistinguishable from never waiting"
        );

        // And the swapchain is untouched by it: a compositor that is behind has
        // not taken the frame loop's images away, which is the whole reason the
        // seam says to render anyway rather than to skip or to fail.
        let frame = device
            .acquire_next_frame(swapchain)
            .expect("a late display is not a swapchain that refuses images");
        device
            .present(
                queue,
                &PresentInfo {
                    swapchain,
                    waits: frame.present_semaphore.as_slice(),
                    present_id: Some(present_id),
                },
            )
            .expect("nor one that refuses presents");
    }

    device
        .wait_until_presented(swapchain, 2, Duration::from_secs(30))
        .expect("the injection is spent, so the next wait catches up");

    // A refused wait spends none of it: the out-of-date latch answers before the
    // count is read, so what a caller is owed outlives the resize rather than
    // being eaten by it — and the refused wait records nothing at all.
    recorder.report_present_wait_timeouts(1);
    recorder.report_swapchain_out_of_date();
    let events = recorder.events().len();
    let refused = device
        .wait_until_presented(swapchain, 2, Duration::from_secs(30))
        .expect_err("the surface moved under the swapchain");
    assert!(matches!(refused, SurfaceError::OutOfDate), "{refused}");
    assert_eq!(
        recorder.events().len(),
        events,
        "a wait that was never answered is not a wait that happened"
    );
    device
        .reconfigure_swapchain(swapchain, &desc)
        .expect("reconfigure");
    let lapsed = device
        .wait_until_presented(swapchain, 2, Duration::from_secs(30))
        .expect_err("the refused wait consumed nothing");
    assert!(matches!(lapsed, SurfaceError::Timeout), "{lapsed}");

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

/// Regression test. `reconfigure_swapchain` used to destroy the old ring before
/// building the new one, so a reconfigure that *failed* left the swapchain
/// naming destroyed images and views — a call that returned `Err` having broken
/// the object it was handed. The seam's promise is that a frame's image and
/// view are usable; a failed call must not be able to break it.
#[test]
fn a_failed_reconfigure_leaves_the_swapchain_usable() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let desc = SwapchainDesc {
        label: None,
        surface,
        format: Format::Bgra8UnormSrgb,
        extent: (8, 8),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device.create_swapchain(&desc).expect("swapchain");
    let before = device.acquire_next_frame(swapchain).expect("acquire");

    // Past `max_image_2d`, so the ring cannot be built.
    let limit = device.caps().limits.max_image_2d;
    device
        .reconfigure_swapchain(
            swapchain,
            &SwapchainDesc {
                extent: (limit + 1, limit + 1),
                ..desc
            },
        )
        .expect_err("an oversized extent cannot be configured");

    // The old ring is untouched. The handle `before` named is still alive —
    // which is the whole property: the failed call destroyed nothing.
    let probe = device
        .create_image_view(&ImageViewDesc {
            label: None,
            image: before.image,
            view_type: ImageViewType::D2,
            format: Format::Bgra8UnormSrgb,
            range: ImageSubresourceRange::all(Format::Bgra8UnormSrgb),
        })
        .expect("the image the earlier frame named must still exist");
    device.destroy_image_view(probe);

    // And the ring still comes round to exactly the slot it did before, with
    // the same handles and the same extent, rather than to a reissued one.
    let mut wrapped = device.acquire_next_frame(swapchain).expect("acquire");
    while wrapped.index != before.index {
        wrapped = device.acquire_next_frame(swapchain).expect("acquire");
    }
    assert_eq!(
        (wrapped.image, wrapped.view, wrapped.extent),
        (before.image, before.view, before.extent),
        "a failed reconfigure must change nothing"
    );

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

#[test]
fn destroying_a_swapchain_releases_its_images_and_semaphores() {
    let instance = NullInstance::gpu_driven();
    let recorder = instance.recorder();
    let device = open(&instance);
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let before_images = recorder.live_objects(ObjectKind::Image);
    let before_views = recorder.live_objects(ObjectKind::ImageView);
    let before_semaphores = recorder.live_objects(ObjectKind::Semaphore);

    let swapchain = device
        .create_swapchain(&SwapchainDesc {
            label: None,
            surface,
            format: Format::Bgra8UnormSrgb,
            extent: (8, 8),
            image_count: 2,
            present_mode: PresentMode::Fifo,
            composite_alpha: CompositeAlpha::Opaque,
        })
        .expect("swapchain");
    assert_eq!(recorder.live_objects(ObjectKind::Image), before_images + 2);
    assert_eq!(
        recorder.live_objects(ObjectKind::ImageView),
        before_views + 2,
        "the swapchain owns a view per image, handed out on AcquiredFrame"
    );
    assert_eq!(
        recorder.live_objects(ObjectKind::Semaphore),
        before_semaphores + 4,
        "two images, each with an acquire and a present semaphore"
    );

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
    assert_eq!(recorder.live_objects(ObjectKind::Image), before_images);
    assert_eq!(recorder.live_objects(ObjectKind::ImageView), before_views);
    assert_eq!(
        recorder.live_objects(ObjectKind::Semaphore),
        before_semaphores
    );
    assert_eq!(recorder.total_live_objects(), 0, "nothing leaked");
}

#[test]
fn a_swapchain_needs_a_live_surface_and_a_real_extent() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let desc = SwapchainDesc {
        label: None,
        surface,
        format: Format::Bgra8UnormSrgb,
        extent: (0, 8),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    assert!(device.create_swapchain(&desc).is_err(), "zero extent");

    instance.destroy_surface(surface);
    let desc = SwapchainDesc {
        extent: (8, 8),
        ..desc
    };
    let error = device.create_swapchain(&desc).expect_err("dead surface");
    assert!(
        matches!(error, SurfaceError::Hal(HalError::InvalidHandle { .. })),
        "{error:?}"
    );
}

/// `SwapchainDesc::format` must be one of `SurfaceCaps::formats`, and the ring
/// size must be clamped to the min/max the same backend reports.
#[test]
fn a_swapchain_format_must_be_one_the_surface_offers() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    // SAFETY: `Offscreen` names no platform object.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let caps = instance
        .surface_caps(surface, AdapterId(0))
        .expect("surface caps");

    let desc = |format| SwapchainDesc {
        label: None,
        surface,
        format,
        extent: (64, 48),
        image_count: 99,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };

    let error = device
        .create_swapchain(&desc(Format::D32Float))
        .expect_err("no surface presents a depth format");
    assert!(
        matches!(error, SurfaceError::Hal(HalError::InvalidDescriptor(_))),
        "{error:?}"
    );

    let swapchain = device
        .create_swapchain(&desc(caps.formats[0]))
        .expect("a reported format is accepted");

    // 99 images is clamped to the reported maximum, not to a literal that
    // happens to agree with it.
    let mut seen = std::collections::HashSet::new();
    for _ in 0..(caps.max_image_count + 1) {
        let frame = device
            .acquire_next_frame(swapchain)
            .expect("the ring hands out images");
        seen.insert(frame.image);
        device
            .present(
                device.queue(QueueKind::Graphics).expect("queue"),
                &PresentInfo {
                    swapchain,
                    waits: &[],
                    present_id: None,
                },
            )
            .expect("present");
    }
    assert!(
        seen.len() as u32 <= caps.max_image_count,
        "the ring must hold at most {} images, saw {}",
        caps.max_image_count,
        seen.len()
    );

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

/// `SwapchainDesc::composite_alpha` must be one of
/// `SurfaceCaps::composite_alpha`, on create and on reconfigure alike, since
/// both build the ring through the same check.
#[test]
fn a_swapchain_composite_alpha_must_be_one_the_surface_offers() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    // SAFETY: `Offscreen` names no platform object.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let caps = instance
        .surface_caps(surface, AdapterId(0))
        .expect("surface caps");

    let desc = |composite_alpha| SwapchainDesc {
        label: None,
        surface,
        format: caps.formats[0],
        extent: (64, 48),
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha,
    };
    let refused: Vec<_> = [
        CompositeAlpha::Opaque,
        CompositeAlpha::PreMultiplied,
        CompositeAlpha::PostMultiplied,
        CompositeAlpha::Inherit,
    ]
    .into_iter()
    .filter(|alpha| !caps.composite_alpha.contains(alpha))
    .collect();
    assert!(
        !refused.is_empty(),
        "this surface offers every mode, so nothing below is refused: {:?}",
        caps.composite_alpha
    );

    for &alpha in &refused {
        let error = device
            .create_swapchain(&desc(alpha))
            .expect_err("a mode the surface does not offer");
        let SurfaceError::Hal(HalError::InvalidDescriptor(message)) = error else {
            panic!("{alpha:?} was refused as the wrong kind of error: {error:?}");
        };
        assert!(message.contains(&format!("{alpha:?}")), "{message}");
    }

    let swapchain = device
        .create_swapchain(&desc(caps.composite_alpha[0]))
        .expect("a reported mode is accepted");
    for &alpha in &refused {
        assert!(
            matches!(
                device.reconfigure_swapchain(swapchain, &desc(alpha)),
                Err(SurfaceError::Hal(HalError::InvalidDescriptor(_)))
            ),
            "reconfiguring to {alpha:?}"
        );
    }

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
}

/// Each image and view of a ring is a creation that can fail, and whichever
/// one does, what the ring had made by then goes with it. A failed create
/// leaves nothing; a failed reconfigure leaves the old ring, still usable.
#[test]
fn a_ring_failed_at_any_creation_leaves_nothing_of_itself() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    // SAFETY: the offscreen target holds no pointers, so the contract on
    // `create_surface` is vacuous for it.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    let device = open(instance.as_ref());
    let desc = SwapchainDesc {
        label: None,
        surface,
        format: Format::Bgra8UnormSrgb,
        extent: (64, 64),
        image_count: 3,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };

    let before = recorder.total_live_objects();
    let mut creations = 0;
    let swapchain = loop {
        recorder.fail_create_after(creations);
        match device.create_swapchain(&desc) {
            Ok(swapchain) => break swapchain,
            Err(_) => assert_eq!(
                recorder.total_live_objects(),
                before,
                "create failed at creation {creations}"
            ),
        }
        creations += 1;
    };
    recorder.cancel_create_failure();
    assert_eq!(creations, 6, "an image and a view for each of the ring");

    let live = recorder.total_live_objects();
    let wider = SwapchainDesc {
        extent: (128, 64),
        ..desc
    };
    for creations in 0..6 {
        recorder.fail_create_after(creations);
        device
            .reconfigure_swapchain(swapchain, &wider)
            .expect_err("the injected failure");
        assert_eq!(
            recorder.total_live_objects(),
            live,
            "reconfigure failed at creation {creations}"
        );
    }
    let frame = device
        .acquire_next_frame(swapchain)
        .expect("the old ring is kept");
    assert_eq!(frame.extent, desc.extent);

    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
    recorder.assert_valid();
}
