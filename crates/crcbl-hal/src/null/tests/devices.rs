//! Adapters and the devices opened on them, through to their loss.

use super::*;

#[test]
fn the_two_presets_select_the_documented_paths() {
    let a = NullInstance::gpu_driven();
    let b = NullInstance::portable();
    let (a_caps, b_caps) = (
        a.adapter_caps(crate::AdapterId(0))
            .expect("the adapter describes itself"),
        b.adapter_caps(crate::AdapterId(0))
            .expect("the adapter describes itself"),
    );
    assert_eq!(a_caps.binding_model(), BindingModel::Bindless);
    assert_eq!(a_caps.geometry_path(), GeometryPath::IndirectCount);
    assert_eq!(b_caps.binding_model(), BindingModel::ArrayPages);
    assert_eq!(b_caps.geometry_path(), GeometryPath::IndirectPerBatch);
    // Neither preset reports ray tracing, so neither may select it. When a
    // preset grows the flags this is the assertion that has to be revisited.
    assert_eq!(a_caps.lighting_path(), LightingPath::Rasterised);
    assert_eq!(b_caps.lighting_path(), LightingPath::Rasterised);
    assert_eq!(a.backend(), BackendKind::Null);

    let caps = b
        .adapter_caps(crate::AdapterId(0))
        .expect("the adapter describes itself");
    for absent in [
        Features::DESCRIPTOR_INDEXING,
        Features::BUFFER_DEVICE_ADDRESS,
        Features::DRAW_INDIRECT_COUNT,
        Features::MULTI_DRAW_INDIRECT,
        Features::PUSH_CONSTANTS,
        Features::TIMELINE_SEMAPHORE,
    ] {
        assert!(
            !caps.supports(absent),
            "the portable preset must not claim {absent:?} — it models WebGPU"
        );
    }
    assert!(
        caps.supports(Features::COMPUTE),
        "GPU culling runs on the portable preset"
    );
}

/// `required` has to be able to fail, and it has to name the gap — a
/// requirement that cannot be refused is not a gate. The portable preset lacks a
/// timeline semaphore, which the headless default does require, so this is the
/// refusal the seam owes with nothing contrived to provoke it.
#[test]
fn the_portable_preset_refuses_the_headless_default_and_names_the_gap() {
    let instance = NullInstance::portable();
    let error = instance
        .create_device(&DeviceDesc::for_adapter(AdapterId(0)))
        .expect_err("the portable preset has no timeline semaphore");
    let HalError::UnsupportedFeatures { missing } = error else {
        panic!("expected UnsupportedFeatures, got {error:?}");
    };
    assert!(missing.contains(Features::TIMELINE_SEMAPHORE));
    assert!(
        !missing.contains(Features::COMPUTE),
        "the portable preset has compute"
    );
    // The bindless half is *optional* now: absent, and not a reason to refuse.
    assert!(
        !missing.contains(Features::DESCRIPTOR_INDEXING),
        "an optional feature must never appear in the gap"
    );
}

#[test]
fn unknown_adapters_are_rejected() {
    let instance = NullInstance::gpu_driven();
    let error = instance
        .create_device(&DeviceDesc {
            adapter: AdapterId(7),
            ..DeviceDesc::for_adapter(AdapterId(7))
        })
        .expect_err("there is one adapter");
    assert!(matches!(error, HalError::NoSuchAdapter(7)), "{error:?}");
}

#[test]
fn queue_families_follow_the_adapter_features() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    assert!(device.queue(QueueKind::Graphics).is_some());
    assert!(device.queue(QueueKind::Compute).is_some());
    assert!(device.queue(QueueKind::Transfer).is_some());
    assert_ne!(
        device.queue(QueueKind::Graphics),
        device.queue(QueueKind::Compute),
        "distinct families must have distinct handles"
    );

    let instance = NullInstance::portable();
    let device = instance
        .create_device(&DeviceDesc {
            required_features: Features::COMPUTE,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("the portable preset has compute");
    assert!(
        device.queue(QueueKind::Graphics).is_some(),
        "the graphics queue always exists"
    );
    assert!(device.queue(QueueKind::Compute).is_none());
    assert!(device.queue(QueueKind::Transfer).is_none());
}

/// **Every listed adapter answers its caps, and an id past the list is named
/// as the one that is not there.**
#[test]
fn every_listed_adapter_answers_its_caps_and_no_other_does() {
    let instance = NullInstance::portable().with_adapters(2);
    for adapter in instance.adapters() {
        assert_eq!(
            instance.adapter_caps(adapter.id).ok(),
            Some(
                NullInstance::portable()
                    .adapter_caps(AdapterId(0))
                    .expect("listed")
            ),
            "{adapter:?}"
        );
    }
    assert!(matches!(
        instance.adapter_caps(AdapterId(2)),
        Err(HalError::NoSuchAdapter(2))
    ));

    let recorder = Recorder::new();
    let refusing = NullInstance::portable()
        .with_adapters(2)
        .with_recorder(recorder.clone());
    recorder.refuse_device_on(AdapterId(0));
    assert!(matches!(
        refusing.adapter_caps(AdapterId(0)),
        Err(HalError::Backend(_))
    ));
    assert!(
        refusing.adapter_caps(AdapterId(1)).is_ok(),
        "only the adapter named refuses"
    );
}

/// **An instance can report a list of adapters, and every id in it works.**
///
/// One adapter is the default and stays the default, because it is what every
/// other test in this workspace has been written against. What matters here is
/// that the list is not the only shape: `crcbl/src/engine.rs` walks it, and a
/// walk over one element has one outcome.
///
/// The ids and the *names* are both asserted, and the names are not decoration:
/// the engine logs the adapter it took, and a list whose entries all read "null
/// adapter" would leave that line unable to say which one that was.
#[test]
fn an_instance_reports_the_adapters_it_was_built_with() {
    let one = NullInstance::gpu_driven();
    let listed = one.adapters();
    assert_eq!(listed.len(), 1, "one adapter is still the default");
    assert_eq!(listed[0].id, AdapterId(0));
    assert_eq!(
        listed[0].name, "null adapter",
        "a lone adapter keeps the preset's plain name"
    );

    let many = NullInstance::gpu_driven().with_adapters(3);
    let listed = many.adapters();
    assert_eq!(
        listed.iter().map(|adapter| adapter.id).collect::<Vec<_>>(),
        vec![AdapterId(0), AdapterId(1), AdapterId(2)],
        "the ids are the indices, which is what `AdapterId` means"
    );
    assert_eq!(
        listed
            .iter()
            .map(|adapter| &*adapter.name)
            .collect::<Vec<_>>(),
        vec!["null adapter #0", "null adapter #1", "null adapter #2"],
        "distinguishable, or the engine's adapter line names nothing"
    );

    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { many.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    for adapter in &listed {
        many.surface_caps(surface, adapter.id)
            .unwrap_or_else(|error| panic!("{:?} serves this surface: {error}", adapter.name));
        many.create_device(&DeviceDesc::for_adapter(adapter.id))
            .unwrap_or_else(|error| panic!("{:?} opens a device: {error}", adapter.name));
    }
    // One past the end is still no adapter at all, on both calls.
    let past = AdapterId(3);
    assert!(
        matches!(
            many.surface_caps(surface, past),
            Err(HalError::NoSuchAdapter(3))
        ),
        "an id off the end of the list must not resolve"
    );
    assert!(matches!(
        many.create_device(&DeviceDesc::for_adapter(past)),
        Err(HalError::NoSuchAdapter(3))
    ));
    many.destroy_surface(surface);

    assert!(
        NullInstance::gpu_driven()
            .with_adapters(0)
            .adapters()
            .is_empty(),
        "a machine with no GPU is a real state, and the engine has an answer for it"
    );
}

/// **A refused adapter never serves a surface, and its neighbours are
/// untouched.**
///
/// The injection `crcbl/src/engine.rs`'s adapter walk exists for: an `Err` from
/// [`Instance::surface_caps`] means "not this one", so the engine's loop is
/// only a loop if some adapter can say it and some other adapter can still say
/// `Ok`. Both halves are asserted here, and the baseline before the injection
/// too — without it a `refuse_surface_on` that did nothing at all would be
/// indistinguishable from one that refused everything, since the assertion
/// below would be reading an adapter that never worked.
///
/// The latch is the third half: [`Recorder::refuse_surface_on`] is permanent by
/// design, so the second ask gets the same answer as the first. A counted
/// refusal would be spent by start-up's own walk and let the rejected adapter
/// answer the engine's next question — the resize-time `surface_caps` — as if
/// it had been serving all along.
#[test]
fn a_refused_adapter_never_serves_a_surface_while_its_neighbours_do() {
    let instance = NullInstance::gpu_driven().with_adapters(2);
    let recorder = instance.recorder();
    // SAFETY: an offscreen target holds no platform pointers.
    let surface = unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");
    for id in [AdapterId(0), AdapterId(1)] {
        assert!(
            instance.surface_caps(surface, id).is_ok(),
            "the baseline: both adapters serve before anything is injected"
        );
    }

    recorder.refuse_surface_on(AdapterId(0));
    let refused = instance
        .surface_caps(surface, AdapterId(0))
        .expect_err("the refused adapter has no path to this surface");
    assert!(
        matches!(
            refused,
            HalError::Unsupported {
                backend: BackendKind::Null,
                ..
            }
        ),
        "the variant `crcbl-vk` refuses with, so the engine's arm sees the real shape: {refused}"
    );
    assert!(
        instance
            .surface_caps(surface, AdapterId(0))
            .is_err_and(|error| matches!(error, HalError::Unsupported { .. })),
        "latched: asking again does not clear it"
    );

    let served = instance
        .surface_caps(surface, AdapterId(1))
        .expect("the refusal is keyed to an adapter, not to the instance");
    assert!(
        served.preferred_format().is_some(),
        "a serving adapter offers a format, which is what makes the engine take it"
    );

    // Only `surface_caps` refuses. Documented on the injector, and asserted so
    // that widening it later is a decision rather than an accident.
    instance
        .create_device(&DeviceDesc::for_adapter(AdapterId(0)))
        .expect("a device from a refused adapter still opens");
    instance.destroy_surface(surface);
}

/// The device-loss injection, from the seam's side: it reaches every call that
/// can report it, it does not wear off, and it is not the out-of-band error
/// channel wearing a different hat.
///
/// The last two are the point. `report_device_error` is one-shot and
/// recoverable by contract — `crcbl/src/engine.rs` asserts that taking the error
/// clears it — so a hook that latched *there* would have broken the caller it
/// was meant to leave alone. These are two states with two lifetimes, and the
/// assertions below are what keep them apart.
#[test]
fn a_lost_device_reports_it_from_every_call_that_can_and_never_recovers() {
    let instance = NullInstance::gpu_driven();
    let recorder = instance.recorder();
    let device = open(&instance);
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("every device has a graphics queue");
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
    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("uploads"),
            size: 64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("create");
    let encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    let command_buffer = encoder.finish().expect("an empty command buffer");

    recorder.lose_device("gpu hang: the driver reset the adapter");

    // A handle-taking call, a queue-taking call, the one that takes neither,
    // and a presentation call — the four shapes a caller has.
    let write = device
        .write_buffer(buffer, 0, &[1u8; 4])
        .expect_err("the device is gone");
    let submit = device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[command_buffer],
                waits: &[],
                signals: &[],
            },
        )
        .expect_err("the device is gone");
    let idle = device.wait_idle().expect_err("the device is gone");
    let acquire = device
        .acquire_next_frame(swapchain)
        .expect_err("the device is gone");
    for error in [write, submit, idle] {
        assert!(
            matches!(&error, HalError::DeviceLost(message) if message.contains("gpu hang")),
            "the driver's own words have to survive to the caller: {error}"
        );
    }
    assert!(
        matches!(
            &acquire,
            SurfaceError::Hal(HalError::DeviceLost(message)) if message.contains("gpu hang")
        ),
        "a presentation call reports it in the presentation vocabulary, as `crcbl-vk` does: \
         {acquire}"
    );

    // A queue call naming no work at all still reports it. `vkQueueSubmit` with
    // an empty batch is still a queue operation, and a dead queue cannot
    // perform one — this is the only call whose sole gate is the queue's.
    let bare = device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[],
            },
        )
        .expect_err("the device is gone");
    assert!(
        matches!(&bare, HalError::DeviceLost(message) if message.contains("gpu hang")),
        "{bare}"
    );

    // It stays lost. `report_device_error` is the one that clears when taken;
    // this is the one that cannot be waited out.
    for attempt in 0..4 {
        assert!(
            device.wait_idle().is_err(),
            "attempt {attempt} succeeded on a device that is gone for good"
        );
    }

    // And it is not the out-of-band channel: nothing was queued there, so a
    // caller draining it hears nothing and learns of the loss from its next
    // real call, which is where a driver puts it.
    assert!(
        device.take_error().is_none(),
        "device loss must not be delivered as a recoverable out-of-band error"
    );

    // Teardown still works, as it does on a real driver: a caller holding
    // objects when the device died must be able to release them.
    let live = recorder.total_live_objects();
    device.destroy_buffer(buffer);
    device.destroy_command_buffer(command_buffer);
    device.destroy_swapchain(swapchain);
    instance.destroy_surface(surface);
    assert!(
        recorder.total_live_objects() < live,
        "a lost device that refuses to let go of its objects leaks every one of them"
    );
}

/// The simulated device latency applies to requests made *after* it is set, and
/// each request counts down on its own — the same contract
/// `set_readback_latency` carries, and the one a test that opens two devices in
/// one process depends on.
#[test]
fn device_latency_applies_per_request_and_only_after_it_is_set() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let adapter = instance.adapters()[0].id;

    // Requested before the latency is set: unaffected.
    let mut instant = instance
        .request_device(&DeviceDesc::for_adapter(adapter))
        .expect("request");
    recorder.set_device_latency(2);
    assert!(
        instant.poll().expect("poll").is_ready(),
        "a request already in flight must not pick up a latency set later"
    );

    // Two requests after it: both count down independently.
    let mut first = instance
        .request_device(&DeviceDesc::for_adapter(adapter))
        .expect("request");
    let mut second = instance
        .request_device(&DeviceDesc::for_adapter(adapter))
        .expect("request");
    for _ in 0..2 {
        assert!(!first.poll().expect("poll").is_ready());
        assert!(!second.poll().expect("poll").is_ready());
    }
    assert!(first.poll().expect("poll").is_ready());
    assert!(second.poll().expect("poll").is_ready());
}
