//! What an opened device reports about itself.

use super::*;

/// The device opens, says which backend it is, and has exactly the queue
/// this backend creates.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_device_reports_dx12_and_one_graphics_queue() {
    let (_instance, device) = open_device();
    assert_eq!(device.backend(), BackendKind::Dx12);
    assert!(
        device.queue(QueueKind::Graphics).is_some(),
        "every device creates a DIRECT queue"
    );
    assert!(
        device.queue(QueueKind::Compute).is_none(),
        "no COMPUTE queue is created while ASYNC_COMPUTE_QUEUE is unreported"
    );
    assert!(device.queue(QueueKind::Transfer).is_none());
    // A queue handle is per device, not per process.
    let (_second_instance, other) = open_device();
    assert_ne!(
        device.queue(QueueKind::Graphics),
        other.queue(QueueKind::Graphics),
        "two devices must not issue the same queue handle"
    );
}

/// `caps` is the adapter's caps: D3D12 enables nothing and disables nothing,
/// so a device that reported less than its adapter would be lying about
/// hardware it can use.
///
/// **Every limit, with nothing normalised.** The timestamp clock's rate used
/// to be the one exception — an adapter has no queue to ask
/// `GetTimestampFrequency` — and it no longer crosses the seam at all, so
/// there is no field to exclude and this compares the whole struct.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_device_caps_match_the_adapter_they_came_from() {
    let instance = open_instance();
    let adapter = pinned_adapter(&instance);
    let info = instance
        .adapters()
        .into_iter()
        .find(|info| info.id == adapter)
        .expect("the pin resolved against this same enumeration");
    let caps = instance
        .adapter_caps(info.id)
        .expect("the pinned adapter opens");
    let device = instance
        .open_device(&device_desc(adapter))
        .expect("a D3D12 device opens with no required features");
    assert_eq!(device.caps().features, caps.features);
    assert!(
        caps.features.contains(Features::TIMESTAMP_QUERY),
        "an adapter that stopped reporting timestamps would make every timestamp \
         assertion in this suite vacuous: {:?}",
        caps.features
    );
    assert_eq!(device.caps().limits, caps.limits);
}

/// A device is granted only what it asked for, though D3D12 enables
/// nothing: asked for timestamps alone it reports timestamps alone, with
/// the limits of a device that has nothing else, and asked for nothing it
/// reports nothing.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_device_reports_only_what_it_asked_for() {
    let instance = open_instance();
    let adapter = pinned_adapter(&instance);
    let caps = instance
        .adapter_caps(adapter)
        .expect("the pinned adapter opens");
    assert!(
        caps.features.contains(Features::DESCRIPTOR_INDEXING),
        "an adapter with no bindless would make the limits half vacuous: {:?}",
        caps.features
    );
    for asked in [Features::TIMESTAMP_QUERY, Features::empty()] {
        let device = instance
            .open_device(&DeviceDesc {
                optional_features: asked,
                ..device_desc(adapter)
            })
            .expect("a D3D12 device opens with no required features");
        assert_eq!(device.caps().features, asked);
        assert_eq!(device.caps().limits, adapter::limits_of(asked));
        assert_ne!(
            device.caps().limits.max_bindless_descriptors,
            caps.limits.max_bindless_descriptors,
            "bindless was not asked for, so its limit is the floor's"
        );
    }
}

/// **`Features::PRESENT_FEEDBACK` is reported, and the seam's immediate
/// answers do not depend on a swapchain existing.**
///
/// The flag is read once at device open, before any swapchain — which is
/// the whole reason a per-swapchain capability has to be answered at device
/// level — so this is where the claim is checked. `crcbl_dx12::adapter`
/// argues why it is unconditional here where `crcbl-vk` has to probe.
///
/// Red when the flag stops being reported, and red if it ever creeps into
/// [`Features::GPU_DRIVEN`], which it must not: the seam says a device without
/// present feedback renders the same frames.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn every_device_reports_present_feedback_and_it_is_not_a_gpu_driven_flag() {
    let (_instance, device) = open_device();
    assert!(
        device.caps().features.contains(Features::PRESENT_FEEDBACK),
        "every D3D12 machine can create a waitable swapchain: {:?}",
        device.caps().features
    );
    assert!(
        !Features::GPU_DRIVEN.contains(Features::PRESENT_FEEDBACK),
        "pacing is not part of the GPU-driven bundle"
    );
}
