//! Buffers, images, views and samplers: creation, writes and refusals.

use super::*;

#[test]
fn buffers_round_trip_through_the_host_and_reject_the_wrong_memory() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);

    let upload = device
        .create_buffer(&BufferDesc {
            label: Some("staging"),
            size: 16,
            usage: crate::BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("staging buffer");
    device
        .write_buffer(upload, 4, &[1, 2, 3, 4])
        .expect("write");

    // Out-of-range writes are caught, not silently truncated.
    let error = device
        .write_buffer(upload, 14, &[0; 8])
        .expect_err("write past the end");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // Device-local memory is not host-writable.
    let device_local = device
        .create_buffer(&BufferDesc {
            label: Some("vertex pool"),
            size: 16,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("device local buffer");
    let error = device
        .write_buffer(device_local, 0, &[0; 4])
        .expect_err("device-local memory is not mappable");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // A zero-size buffer is a descriptor bug.
    let error = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 0,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect_err("zero size");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
}

/// The bytes a host write left behind are readable, which is what lets a test
/// check the *content* of an upload rather than only its offset and length.
///
/// A packed record written to the wrong offset is caught by
/// [`Event::BufferWritten`]; one written to the right offset with its fields
/// permuted is not, and that is the failure this exists for.
#[test]
fn a_written_buffer_reports_the_bytes_that_landed_in_it() {
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let device = open(&instance);
    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("table"),
            size: 8,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("buffer");

    assert_eq!(
        recorder.buffer_bytes(buffer),
        Some(vec![0u8; 8]),
        "a fresh buffer reads as zeroes, so a slot nothing wrote is \
         distinguishable from one that was written"
    );
    device
        .write_buffer(buffer, 4, &[1, 2, 3, 4])
        .expect("write");
    assert_eq!(
        recorder.buffer_bytes(buffer),
        Some(vec![0, 0, 0, 0, 1, 2, 3, 4]),
        "the write must land at its offset and nowhere else"
    );

    device.destroy_buffer(buffer);
    assert_eq!(
        recorder.buffer_bytes(buffer),
        None,
        "a destroyed buffer holds nothing, rather than the bytes of whatever \
         takes its slot next"
    );
}

#[test]
fn destroyed_handles_are_rejected_rather_than_aliased() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 8,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("buffer");
    device.destroy_buffer(buffer);

    let error = device
        .write_buffer(buffer, 0, &[0])
        .expect_err("stale handle");
    let HalError::InvalidHandle { kind, bits } = error else {
        panic!("expected InvalidHandle, got {error:?}");
    };
    assert_eq!(kind, "buffer");
    assert_eq!(bits, buffer.to_bits());

    // The slot is recycled with a new generation, so the old handle stays dead
    // even though a new buffer now occupies the same index.
    let fresh = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 8,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("buffer");
    assert_eq!(fresh.index(), buffer.index());
    assert_ne!(fresh.to_bits(), buffer.to_bits());
    assert!(device.write_buffer(buffer, 0, &[0]).is_err());
    assert!(device.write_buffer(fresh, 0, &[0]).is_ok());
}

/// A view of mips or layers the image does not have is refused, and a 3D
/// image's depth is not mistaken for its layer count.
///
/// **The reference backend could not state this rule at all.** `create_image`
/// filed `Detail::None`, so neither the mip count nor the layer count was
/// recorded anywhere, and `create_image_view` checked only that the handle was
/// live — `crcbl-mtl` and `crcbl-dx12` refused these from their own copies of
/// the rules while this backend, `crcbl-vk` and `crcbl-webgpu` served them.
/// [`ImageViewDesc::check`] is where the rule lives now; `Detail::Image` is the
/// slot that lets this backend ask it.
///
/// The volume case is the one a wrong reading of
/// [`Extent3d::depth_or_layers`](crate::Extent3d::depth_or_layers) inverts:
/// filing the raw field would make a 64-deep 3D image look 64 layers deep, so
/// the second layer of it would be served instead of refused.
///
/// The accepted views are what stop the refusals going vacuous: a backend that
/// refused every view would satisfy every `expect_err` below.
#[test]
fn a_view_of_mips_or_layers_the_image_lacks_is_refused() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let format = Format::Rgba8Unorm;
    let image = |image_type, extent, mip_levels| {
        device
            .create_image(&ImageDesc {
                label: Some("view subject"),
                image_type,
                extent,
                format,
                mip_levels,
                samples: 1,
                usage: ImageUsage::SAMPLED,
            })
            .expect("the descriptor is one this device serves")
    };
    let view = |image, base_mip, mip_count, base_layer, layer_count| {
        device.create_image_view(&ImageViewDesc {
            label: Some("subrange"),
            image,
            view_type: ImageViewType::D2Array,
            format,
            range: ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip,
                mip_count,
                base_layer,
                layer_count,
            },
        })
    };
    let all = ImageSubresourceRange::ALL;

    // Four mips over three array layers: no two of the image's numbers agree,
    // so a body comparing mips against layers would not pass by coincidence.
    let array = image(
        ImageType::D2,
        Extent3d {
            width: 8,
            height: 8,
            depth_or_layers: 3,
        },
        4,
    );
    // A 64-deep volume, which has one array layer.
    let volume = image(
        ImageType::D3,
        Extent3d {
            width: 8,
            height: 8,
            depth_or_layers: 64,
        },
        1,
    );

    for (handle, base_mip, mip_count, base_layer, layer_count, what) in [
        (
            array,
            0,
            all,
            0,
            all,
            "the whole image through both sentinels",
        ),
        (array, 3, all, 2, all, "the last mip of the last layer"),
        (array, 1, 2, 1, 2, "a subrange ending exactly at the end"),
        (volume, 0, all, 0, all, "the whole volume"),
    ] {
        let handle = view(handle, base_mip, mip_count, base_layer, layer_count)
            .unwrap_or_else(|error| panic!("{what} is a legal view: {error:?}"));
        device.destroy_image_view(handle);
    }

    for (handle, base_mip, mip_count, base_layer, layer_count, what) in [
        (array, 4, all, 0, all, "a view starting past the last mip"),
        (array, 0, all, 3, all, "a view starting past the last layer"),
        (array, 0, 0, 0, all, "a view of no mip levels"),
        (array, 0, all, 0, 0, "a view of no layers"),
        (array, 2, 3, 0, all, "a mip range running past the last mip"),
        (array, 0, all, 1, 3, "a layer range past the last layer"),
        (
            volume,
            0,
            all,
            1,
            all,
            "the second array layer of a 64-deep volume, which has one",
        ),
    ] {
        let error = view(handle, base_mip, mip_count, base_layer, layer_count)
            .expect_err(&format!("{what} must be refused"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }

    device.destroy_image(array);
    device.destroy_image(volume);
}

#[test]
fn images_are_validated_against_the_devices_limits() {
    let instance = NullInstance::portable();
    let device = instance
        .create_device(&DeviceDesc {
            required_features: Features::COMPUTE,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("device");
    let too_big = ImageDesc {
        label: None,
        image_type: ImageType::D2,
        // Above the 8192 floor that `Limits::minimum` reports.
        extent: crate::Extent3d::d2(16384, 16384),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::SAMPLED,
    };
    assert!(device.create_image(&too_big).is_err());
    assert!(
        device
            .create_image(&ImageDesc {
                extent: crate::Extent3d::d2(0, 8),
                ..too_big
            })
            .is_err(),
        "a zero extent is a descriptor bug"
    );
    assert!(
        device
            .create_image(&ImageDesc {
                extent: crate::Extent3d::d2(4096, 4096),
                mip_levels: 0,
                ..too_big
            })
            .is_err(),
        "an image needs at least one mip level"
    );
}

/// A buffer's label is read back by its handle, and a handle that is not a
/// live buffer has none.
#[test]
fn a_buffer_label_is_read_back_by_its_handle() {
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let device = open(&instance);
    let buffer = |label| {
        device
            .create_buffer(&BufferDesc {
                label,
                size: 16,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a buffer")
    };
    let named = buffer(Some("named"));
    let unnamed = buffer(None);
    assert_eq!(recorder.buffer_label(named).as_deref(), Some("named"));
    assert_eq!(recorder.buffer_label(unnamed), None);
    device.destroy_buffer(named);
    assert_eq!(
        recorder.buffer_label(named),
        None,
        "a dead handle has no label"
    );
    device.destroy_buffer(unnamed);
}

/// This backend checked the anisotropy ceiling and never the floor, so a value
/// below the one that disables anisotropy — and a `NAN`, which no backend's
/// `< 1.0` caught — were served here while `crcbl-vk`, `crcbl-mtl` and
/// `crcbl-dx12` refused them.
///
/// The `gpu_driven` preset rather than `portable`: the latter reports
/// `max_sampler_anisotropy: 1.0`, where the floor and the ceiling are the same
/// number and neither refusal is distinguishable from the other's.
#[test]
fn a_samplers_anisotropy_is_held_to_the_floor_as_well_as_the_ceiling() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let ceiling = device.caps().limits.max_sampler_anisotropy;
    assert!(
        ceiling > 1.0,
        "this preset must report a real ceiling, got {ceiling}"
    );
    let sampler = |anisotropy| crate::SamplerDesc {
        label: Some("anisotropy"),
        anisotropy,
        ..crate::SamplerDesc::default()
    };

    // The accepting arms first, so a `create_sampler` that refused everything
    // could not satisfy the refusals below unnoticed.
    for (case, anisotropy) in [("the floor exactly", 1.0), ("the ceiling exactly", ceiling)] {
        device
            .create_sampler(&sampler(anisotropy))
            .unwrap_or_else(|error| panic!("{case} is a sampler this device can make: {error}"));
    }

    for (case, anisotropy) in [
        ("below the floor", 0.5),
        // `NAN < 1.0` and `NAN > ceiling` are both `false`, so the two
        // comparison-shaped checks this backend and every other one had let it
        // through to the driver.
        ("a NaN", f32::NAN),
        ("past the ceiling", ceiling + 1.0),
    ] {
        let error = device
            .create_sampler(&sampler(anisotropy))
            .expect_err(&format!("{case} must be refused"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{case}: {error:?}"
        );
    }
}

/// Image validation used to compare `max(width, height)` against
/// `max_image_2d` for every image type, leaving `max_image_3d` read by nothing,
/// a volume's depth checked against nothing, and `samples` unvalidated.
#[test]
fn images_are_validated_per_type_and_sample_count() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let limits = device.caps().limits;
    let base = ImageDesc {
        label: None,
        image_type: ImageType::D3,
        extent: crate::Extent3d {
            width: 4,
            height: 4,
            depth_or_layers: limits.max_image_3d + 1,
        },
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::SAMPLED,
    };

    let error = device
        .create_image(&base)
        .expect_err("a volume's depth is bounded by max_image_3d");
    assert!(error.to_string().contains("max_image_3d"), "{error}");

    let legal_extent = crate::Extent3d {
        width: 4,
        height: 4,
        depth_or_layers: 4,
    };
    device
        .create_image(&ImageDesc {
            extent: legal_extent,
            ..base
        })
        .expect("a 4x4x4 volume is fine");

    // A sample count is a mask underneath, so `3` is `TYPE_1 | TYPE_2`.
    let error = device
        .create_image(&ImageDesc {
            extent: legal_extent,
            samples: 3,
            ..base
        })
        .expect_err("3 is not a power of two");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    let error = device
        .create_image(&ImageDesc {
            extent: legal_extent,
            samples: limits.max_sample_count * 2,
            ..base
        })
        .expect_err("past the device's ceiling");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // An image nothing may ever do anything with is a caller bug.
    let error = device
        .create_image(&ImageDesc {
            extent: legal_extent,
            usage: ImageUsage::empty(),
            ..base
        })
        .expect_err("no usage flags");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // A volume's depth joins the mip chain; a 4x4x4 one has three levels.
    let error = device
        .create_image(&ImageDesc {
            extent: legal_extent,
            mip_levels: 4,
            ..base
        })
        .expect_err("a 4x4x4 volume has three mip levels, not four");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
}

/// [`Recorder::fail_create_after`] lets the named number of creations through,
/// fails the next one with nothing created, and **runs out** — whichever kind
/// of object each creation is.
#[test]
fn an_injected_creation_failure_lands_once_on_the_named_creation() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let buffer = BufferDesc {
        label: None,
        size: 16,
        usage: BufferUsage::UNIFORM,
        memory: MemoryLocation::HostUpload,
    };

    recorder.fail_create_after(2);
    let first = device
        .create_buffer(&buffer)
        .expect("the first gets through");
    let sampler = device
        .create_sampler(&crate::SamplerDesc::default())
        .expect("so does the second, of another kind");
    assert!(recorder.create_failure_pending());
    let live = recorder.total_live_objects();
    let refused = device
        .create_buffer(&buffer)
        .expect_err("the third is the injected one");
    assert!(matches!(refused, HalError::OutOfDeviceMemory), "{refused}");
    assert_eq!(
        recorder.total_live_objects(),
        live,
        "a refusal creates nothing"
    );
    assert!(!recorder.create_failure_pending());
    let after = device
        .create_buffer(&buffer)
        .expect("and it does not repeat");

    // A withdrawn one is never delivered.
    recorder.fail_create_after(0);
    recorder.cancel_create_failure();
    let spared = device.create_buffer(&buffer).expect("withdrawn");

    for handle in [first, after, spared] {
        device.destroy_buffer(handle);
    }
    device.destroy_sampler(sampler);
    assert_eq!(recorder.total_live_objects(), 0);
    recorder.assert_valid();
}
