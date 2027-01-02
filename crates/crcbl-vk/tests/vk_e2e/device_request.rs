//! `Instance::request_device`, and what the device it hands back reports about
//! itself.
//!
//! The only module here that does not use [`Headless`](crate::harness::Headless)
//! — every question in it is about device *creation*, so it opens its own. The
//! two argument errors are decided before a `VkDevice` exists; the polled
//! `request_device` path is the one every other test in the suite skips by
//! going through the blocking `create_device` wrapper; and
//! `a_device_opens_with_whatever_mesh_and_ray_tracing_the_adapter_reports` is
//! the only place the mesh-shading and ray-tracing feature chain is asked for
//! at all, because the harness's own device deliberately does not ask. Without
//! that test the enable path runs on no machine.
//!
//! Nothing here asserts a *best* path, only that the report is consistent with
//! the limits beside it — which is what a renderer branches on, and the only
//! claim that holds on both radv and lavapipe.

use crate::harness::instance;
use crcbl_hal::{
    BindingModel,
    BufferDesc,
    BufferUsage,
    DeviceDesc,
    Features,
    GeometryPath,
    Instance,
    LightingPath,
    MemoryLocation,
};

/// Everything this backend reports about mesh shading and ray tracing.
const STAGES: Features = Features::MESH_SHADER
    .union(Features::TASK_SHADER)
    .union(Features::ACCELERATION_STRUCTURE)
    .union(Features::RAY_QUERY)
    .union(Features::RAY_TRACING_PIPELINE);

/// The two `request_device` argument errors, neither of which any vk test
/// asserted. Both are decided before a `VkDevice` exists, so they need nothing
/// from the driver beyond an open instance.
#[test]
#[ignore = "needs a real Vulkan implementation; run tests/run-vk-e2e.sh"]
fn request_device_names_an_unknown_adapter_and_an_absent_feature() {
    let instance = instance();
    let adapters = instance.adapters();
    assert!(
        !adapters.is_empty(),
        "open() rejects an adapter-less loader"
    );

    let past_the_end = u32::try_from(adapters.len()).expect("a handful of adapters");
    let error = instance
        .create_device(&DeviceDesc::for_adapter(crcbl_hal::AdapterId(past_the_end)))
        .expect_err("there is no adapter one past the last");
    assert!(
        matches!(error, crcbl_hal::HalError::NoSuchAdapter(index) if index == past_the_end),
        "the error names the index that was asked for: {error}"
    );

    // `adapter::features_of` never sets `SHADER_DEBUG_PRINTF` — it needs the
    // layer's printf feature wired to a message handler and lands with the
    // debug UI — so it is the one capability no adapter here can satisfy,
    // whatever driver this is.
    let adapter = &adapters[0];
    assert!(
        !instance
            .adapter_caps(adapter.id)
            .expect("a listed adapter describes itself")
            .supports(Features::SHADER_DEBUG_PRINTF),
        "this backend reports SHADER_DEBUG_PRINTF absent until it works"
    );
    let error = instance
        .create_device(&DeviceDesc {
            label: Some("impossible"),
            adapter: adapter.id,
            required_features: Features::SHADER_DEBUG_PRINTF,
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect_err("a required feature the adapter lacks is refused");
    let crcbl_hal::HalError::UnsupportedFeatures { missing } = error else {
        panic!("a feature gap is UnsupportedFeatures, not {error:?}");
    };
    assert_eq!(
        missing,
        Features::SHADER_DEBUG_PRINTF,
        "the error carries the exact gap, so the log says which capability to \
         go look up"
    );

    instance.validation_report().assert_clean();
}

/// The polled device-creation path, which every other test in this suite skips
/// by going through the blocking `create_device` wrapper.
///
/// `vkCreateDevice` is synchronous, so this backend's first poll is always
/// `Ready` — and the contract's other half is that there is no *second* device
/// behind it. Until now that was asserted only against the null backend.
#[test]
#[ignore = "needs a real Vulkan implementation; run tests/run-vk-e2e.sh"]
fn a_device_request_hands_its_device_over_exactly_once() {
    let instance = instance();
    let adapter = instance.adapters().remove(0);
    let mut pending = instance
        .request_device(&DeviceDesc {
            label: Some("polled"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("the request is accepted");
    assert_eq!(pending.backend(), crcbl_hal::BackendKind::Vulkan);

    let device = match pending.poll().expect("the first poll succeeds") {
        crcbl_hal::DeviceRequestState::Ready(device) => device,
        crcbl_hal::DeviceRequestState::Pending => {
            panic!("vkCreateDevice already ran, so this backend never defers")
        }
    };

    let error = pending
        .poll()
        .expect_err("polling a finished request must not produce a second device");
    assert!(
        matches!(error, crcbl_hal::HalError::InvalidDescriptor(_)),
        "a poll after Ready is a caller bug with a message, not a device: {error}"
    );

    // And the device the one successful poll produced is a working one.
    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("from a polled request"),
            size: 64,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostUpload,
        })
        .expect("the polled device works");
    device.write_buffer(buffer, 0, &[5; 64]).expect("write");
    device.destroy_buffer(buffer);
    device.wait_idle().expect("idle");
    drop(device);
    drop(pending);

    instance.validation_report().assert_clean();
}

/// Opening a device with whatever mesh shading and ray tracing this adapter
/// turns out to have.
///
/// Reporting the capability is only honest if the extensions and feature
/// structs behind it are ones `vkCreateDevice` actually accepts, and nothing
/// else in this suite asks for any of them — the harness's own device
/// deliberately does not — so without this the enable path runs on no machine
/// at all. On radv that means the whole chain is negotiated for real; on
/// lavapipe the same call must open a device with none of it, which is the
/// other half of "these are optional".
#[test]
#[ignore = "needs a real Vulkan implementation; run tests/run-vk-e2e.sh"]
fn a_device_opens_with_whatever_mesh_and_ray_tracing_the_adapter_reports() {
    let instance = instance();
    let adapter = instance.adapters().remove(0);
    let wanted = instance
        .adapter_caps(adapter.id)
        .expect("a listed adapter describes itself")
        .features
        .intersection(STAGES);
    eprintln!("vk e2e: {} reports {wanted:?}", adapter.name);

    let device = instance
        .create_device(&DeviceDesc {
            label: Some("mesh and ray tracing"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: STAGES,
            compatible_surface: None,
        })
        .expect("optional capabilities never refuse a device");
    let granted = device.caps().features.intersection(STAGES);
    assert_eq!(
        granted, wanted,
        "{}: asking for every one of them optionally must grant exactly the \
         ones the adapter reported — more is an extension enabled on a guess, \
         less is a report the device cannot back",
        adapter.name
    );
    // The dependency rule survives the intersection with the request, which is
    // the one place it can be lost.
    if granted.intersects(Features::RAY_QUERY | Features::RAY_TRACING_PIPELINE) {
        assert!(
            granted.contains(Features::ACCELERATION_STRUCTURE),
            "{}",
            adapter.name
        );
    }
    if granted.contains(Features::TASK_SHADER) {
        assert!(granted.contains(Features::MESH_SHADER), "{}", adapter.name);
    }
    assert_eq!(
        device.caps().lighting_path() == LightingPath::RayTraced,
        granted.contains(Features::RAY_QUERY | Features::ACCELERATION_STRUCTURE),
        "{}: the lighting path and the granted features must agree",
        adapter.name
    );
    drop(device);

    // And a caller that asks for none of it gets a device with none of it —
    // the guarantee that mesh and ray support changed device creation for
    // nobody else.
    let plain = instance
        .create_device(&DeviceDesc {
            label: Some("no mesh, no rays"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("a device opens");
    assert!(
        plain.caps().features.intersection(STAGES).is_empty(),
        "{}: an extension nobody asked for must not be enabled",
        adapter.name
    );
    drop(plain);

    instance.validation_report().assert_clean();
}

/// The path selection, against whatever this machine actually is. The assertion
/// is not "the best path" — lavapipe may not reach it — but that the *report is
/// consistent* with the limits beside it, which is what a renderer branches on.
#[test]
#[ignore = "needs a real Vulkan implementation; run tests/run-vk-e2e.sh"]
fn the_selected_paths_agree_with_the_reported_features() {
    let instance = instance();
    let adapters = instance.adapters();
    // Without this the whole test is a loop over an empty list — every
    // assertion below is skipped and the test passes having checked nothing.
    // `open()` already refuses an adapter-less loader, so this is also the
    // check that it did.
    assert!(
        !adapters.is_empty(),
        "open() rejects an adapter-less loader"
    );
    for adapter in adapters {
        let caps = instance
            .adapter_caps(adapter.id)
            .expect("a listed adapter describes itself");
        assert_eq!(
            caps.binding_model() == BindingModel::Bindless,
            caps.supports(Features::DESCRIPTOR_INDEXING),
            "{}: the binding model and the feature must agree",
            adapter.name
        );
        assert_eq!(
            caps.geometry_path() == GeometryPath::IndirectCount,
            caps.supports(Features::DRAW_INDIRECT_COUNT) && !caps.supports(Features::MESH_SHADER),
            "{}: the geometry path and the features must agree",
            adapter.name
        );
        assert_eq!(
            caps.lighting_path() == LightingPath::RayTraced,
            caps.supports(Features::RAY_QUERY | Features::ACCELERATION_STRUCTURE),
            "{}: the lighting path and the features must agree",
            adapter.name
        );
        if caps.binding_model() == BindingModel::Bindless {
            assert!(caps.limits.max_bindless_descriptors > 0, "{}", adapter.name);
        }
        if caps.geometry_path() == GeometryPath::IndirectCount {
            assert!(caps.limits.max_draw_indirect_count > 1, "{}", adapter.name);
        }
        if !caps.supports(Features::GPU_DRIVEN) {
            eprintln!(
                "vk e2e: {} degrades, missing {:?}",
                adapter.name,
                caps.missing(Features::GPU_DRIVEN)
            );
        }
        // `Features::TIMESTAMP_QUERY` has no limit beside it to be consistent
        // with: a timestamp's scale never reaches the seam, because
        // `Device::query_results` reports nanoseconds and this backend converts.
        // What there is to check is the number a device hands back, and
        // `queries.rs` checks it against a clock.
    }
}

/// **A device's limits are narrowed to the features that device was granted,
/// not the adapter's.**
///
/// `Instance::adapter_caps`' limits are gated on what the adapter *supports*. A device
/// opened from it may be granted less, and until `gate_limits_on_features` ran
/// twice this backend handed that device the adapter's numbers verbatim: on
/// radv, a device that asked for nothing reported `max_sampler_anisotropy: 16`
/// and then answered `Unsupported` to every sampler above 1.0. A caller reading
/// the limit to decide what to ask for — which is exactly what the seam says
/// the field is for — was refused by the device that reported it.
///
/// **Only one direction is asserted**: a feature absent means its limit is at
/// the floor. The converse is not a rule, because a device may genuinely have
/// `max_draw_indirect_count == 1` with the feature present.
///
/// The second device is the control. Without it, a backend that narrowed every
/// limit to its floor unconditionally would pass the first half and have made
/// the whole `Limits` struct useless — so where a feature *is* granted, its
/// limit has to be above the floor it would otherwise have been pinned to.
/// Asked for as `optional_features` so this runs on lavapipe, which has none of
/// them, as well as on hardware that has them all.
#[test]
#[ignore = "needs a real Vulkan implementation; run tests/run-vk-e2e.sh"]
fn a_devices_limits_are_narrowed_to_the_features_it_was_granted() {
    const GATED: Features = Features::SAMPLER_ANISOTROPY
        .union(Features::DRAW_INDIRECT_COUNT)
        .union(Features::PUSH_CONSTANTS)
        .union(Features::DESCRIPTOR_INDEXING);

    let instance = instance();
    let adapter = instance.adapters().remove(0);

    let bare = instance
        .create_device(&DeviceDesc {
            label: Some("granted nothing"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("a device asking for no optional feature opens everywhere");
    let caps = bare.caps();
    assert!(
        !caps.features.intersects(GATED),
        "a device that asked for none of {GATED:?} was granted {:?}, so the assertions \
         below would be checking nothing",
        caps.features.intersection(GATED)
    );
    assert_eq!(
        caps.limits.max_sampler_anisotropy, 1.0,
        "without SAMPLER_ANISOTROPY, 1.0 is the only value create_sampler accepts, so it \
         is the only ceiling this device can honestly report"
    );
    assert_eq!(
        caps.limits.max_draw_indirect_count, 1,
        "without DRAW_INDIRECT_COUNT a draw is one draw"
    );
    assert_eq!(
        caps.limits.max_push_constant_size, 0,
        "without PUSH_CONSTANTS there is nowhere to put one"
    );
    assert_eq!(
        caps.limits.max_bindless_descriptors, 0,
        "without DESCRIPTOR_INDEXING there is no bindless table to size"
    );
    drop(bare);

    // The control: whatever this adapter does have, granted, must show up as a
    // limit above the floor above. Only the anisotropy ceiling is checked,
    // because it is the one Vulkan pins to a value — a device supporting the
    // feature reports more than the 1.0 that means "off" — while the other
    // three have adapter-dependent numbers this cannot predict.
    let full = instance
        .create_device(&DeviceDesc {
            label: Some("granted whatever there is"),
            adapter: adapter.id,
            required_features: Features::empty(),
            optional_features: GATED,
            compatible_surface: None,
        })
        .expect("optional features never make an open fail");
    let caps = full.caps();
    if caps.features.contains(Features::SAMPLER_ANISOTROPY) {
        assert!(
            caps.limits.max_sampler_anisotropy > 1.0,
            "{} grants SAMPLER_ANISOTROPY and then reports a ceiling of {}, which is the \
             value that disables it — the narrowing flattened a limit it should have left \
             alone",
            adapter.name,
            caps.limits.max_sampler_anisotropy
        );
    } else {
        eprintln!(
            "vk e2e: {} has no SAMPLER_ANISOTROPY, so the control arm asserted nothing",
            adapter.name
        );
    }
    drop(full);

    instance.validation_report().assert_clean();
}
