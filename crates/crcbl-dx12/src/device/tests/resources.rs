//! Buffers, images, views and samplers, and their lifetimes.

use super::*;

/// Every [`MemoryLocation`] the seam has, so the buffer tests cover all
/// three rather than the one that was convenient.
const LOCATIONS: &[MemoryLocation] = &[
    MemoryLocation::DeviceLocal,
    MemoryLocation::HostUpload,
    MemoryLocation::HostReadback,
];

/// **A resource destroyed while its submission is in flight is not freed
/// under the GPU.**
///
/// This is what `crate::retire` exists for, and the two halves it can pin
/// deterministically are here:
///
/// * The copy still delivers the right bytes although `destroy_buffer` ran
///   between `submit` and completion. A backend whose `destroy_buffer`
///   released the last reference would be reading freed driver memory —
///   which is the bug, and which WARP is free to survive by luck, so this
///   half is necessary and not sufficient.
/// * The handle is genuinely dead the moment `destroy_buffer` returns, so
///   the reference that keeps the resource alive is the submission's and not
///   a destroy that quietly deferred.
/// * The retire queue drains to empty once the device is idle, so the
///   references it took are released rather than leaked for the process's
///   life.
///
/// The half that is **not** here is "nothing is released early", which is a
/// race at this level and is pinned instead by `crate::retire`'s own unit
/// tests over a payload that records its release.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_buffer_destroyed_while_its_submission_is_in_flight_survives_it() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let source = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-dx12 doomed source"),
            size: 64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an upload buffer");
    let payload: Vec<u8> = (0..64u8).map(|byte| byte ^ 0x5A).collect();
    device
        .write_buffer(source, 0, &payload)
        .expect("an upload buffer is host-visible");
    let readback = readback_buffer(&device, 64);

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-dx12 doomed copy"),
        queue,
    });
    encoder.copy_buffer_to_buffer(&BufferCopy {
        src: source,
        src_offset: 0,
        dst: readback,
        dst_offset: 0,
        size: 64,
    });
    let command_buffer = encoder.finish().expect("a recorded copy");
    device
        .submit(queue, &SubmitInfo::new(&[command_buffer]))
        .expect("a copy submits");

    // Destroyed with the submission in flight — the whole point. The
    // command buffer goes too: `ExecuteCommandLists` does not retain the
    // list any more than it retains the resources, so this is the release
    // the retire queue is actually the only thing standing between.
    device.destroy_buffer(source);
    device.destroy_command_buffer(command_buffer);
    let error = device
        .write_buffer(source, 0, &[0u8; 4])
        .expect_err("the handle died with the destroy, whatever the resource did");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "buffer"),
        "{error:?}"
    );
    let error = device
        .submit(queue, &SubmitInfo::new(&[command_buffer]))
        .expect_err("the command buffer's handle died too");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "command buffer"),
        "{error:?}"
    );

    device.wait_idle().expect("the copy completes");
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a readback");
    assert_eq!(
        drain(&device, request, 64),
        payload,
        "the copy read a buffer that had already been freed"
    );

    device.wait_idle().expect("nothing is left in flight");
    assert_eq!(
        device.state().retire.pending(),
        0,
        "the retire queue held references past an idle device, so it leaks"
    );

    device.destroy_readback(request);
    device.destroy_buffer(readback);
}

/// A readback names a range of a `HostReadback` buffer, and every other
/// shape is refused by name.
///
/// The two rejected memory locations are the point: D3D12 will map an
/// upload buffer, so a backend that only checked "is it mappable" would
/// accept one and hand back write-combined memory the CPU reads at a crawl
/// and the GPU never wrote.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_readback_refuses_the_buffers_and_ranges_it_cannot_serve() {
    let (_instance, device) = open_device();
    let readback = readback_buffer(&device, 64);
    let private = device
        .create_buffer(&buffer(64, MemoryLocation::DeviceLocal))
        .expect("a device-local buffer");
    let upload = device
        .create_buffer(&buffer(64, MemoryLocation::HostUpload))
        .expect("an upload buffer");

    let refusals: Vec<(&str, BufferHandle, u64, u64)> = vec![
        ("a device-local buffer", private, 0, 4),
        ("an upload buffer", upload, 0, 4),
        ("a range past the end", readback, 48, 32),
        ("a range that overflows", readback, u64::MAX, 8),
    ];
    assert!(!refusals.is_empty(), "nothing to check");
    for (what, handle, offset, size) in refusals {
        let error = device
            .request_readback(&ReadbackDesc {
                label: None,
                buffer: handle,
                offset,
                size,
                after: None,
            })
            .err()
            .unwrap_or_else(|| panic!("{what} was accepted"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }

    // The readback buffer itself is accepted, so the refusals are about the
    // location and the range rather than about readbacks.
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a HostReadback buffer is what a readback is for");
    // The output length is the contract, not a hint: a short slice would
    // otherwise be filled with a prefix the caller reads as the whole thing.
    let mut wrong = [0u8; 8];
    let error = device
        .poll_readback(request, &mut wrong)
        .expect_err("8 bytes is not 64");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    assert_eq!(
        drain(&device, request, 64),
        vec![POISON; 64],
        "nothing was submitted, so the readback is what the priming left"
    );

    // A destroyed readback stops resolving.
    device.destroy_readback(request);
    let error = device
        .poll_readback(request, &mut [0u8; 64])
        .expect_err("the readback was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "readback"),
        "{error:?}"
    );

    device.destroy_buffer(upload);
    device.destroy_buffer(private);
    device.destroy_buffer(readback);
}

/// A buffer of every memory location creates and destroys, and a destroyed
/// handle fails **as a stale handle** rather than as anything else.
///
/// The variant matters and is the reason this asserts on it: a
/// `DeviceLocal` buffer that is still alive fails `write_buffer` with
/// `InvalidDescriptor`, so "it returned an error" would pass whether or not
/// the handle was ever invalidated.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_buffers_of_every_memory_location_create_and_then_stop_resolving() {
    let (_instance, device) = open_device();
    assert!(!LOCATIONS.is_empty(), "nothing to check");
    for &location in LOCATIONS {
        let handle = device
            .create_buffer(&buffer(4096, location))
            .unwrap_or_else(|error| panic!("{location:?}: {error:?}"));

        device.destroy_buffer(handle);

        let error = device
            .write_buffer(handle, 0, &[0u8; 4])
            .expect_err("the handle was destroyed");
        assert!(
            matches!(error, HalError::InvalidHandle { kind, .. } if kind == "buffer"),
            "{location:?}: expected a stale-handle failure, got {error:?}"
        );
    }
    let error = device
        .create_buffer(&buffer(0, MemoryLocation::HostUpload))
        .expect_err("a zero-byte buffer is not a buffer");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
}

/// A `HostUpload` buffer is on the GPU upload heap exactly where the device
/// has one, judged by asking D3D12 for the heap afresh rather than by the
/// answer the device kept, and is written and read through the mapping on
/// either.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_upload_buffer_is_on_the_gpu_upload_heap_where_the_device_has_one() {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_FEATURE_D3D12_OPTIONS16, D3D12_FEATURE_DATA_D3D12_OPTIONS16,
    };

    let (_instance, device) = open_device();
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
    // SAFETY: `options` is a live local of the payload type D3D12 documents
    // for this feature id, and the size passed is that type's own.
    let asked = unsafe {
        device.inner.raw.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS16,
            core::ptr::from_mut(&mut options).cast(),
            u32::try_from(size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS16>()).expect("small"),
        )
    };
    let supported = asked.is_ok() && options.GPUUploadHeapSupported.as_bool();
    eprintln!("GPUUploadHeapSupported: {supported}");

    let upload = device
        .create_buffer(&buffer(16, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    let resource = device.inner.buffer(upload).expect("the buffer").raw;
    let mut properties = D3D12_HEAP_PROPERTIES::default();
    // SAFETY: `resource` is a live committed resource this device made, and
    // `properties` is a live local the call writes through.
    unsafe { resource.GetHeapProperties(Some(&raw mut properties), None) }
        .expect("a committed resource has heap properties");
    let expected = if supported {
        D3D12_HEAP_TYPE_GPU_UPLOAD
    } else {
        D3D12_HEAP_TYPE_UPLOAD
    };
    assert_eq!(properties.Type, expected, "supported: {supported}");

    device
        .write_buffer(upload, 0, &[0x5A; 16])
        .expect("written through the mapping");
    assert_eq!(read_back(&device, upload, 16), [0x5A; 16]);
    device.destroy_buffer(upload);
}

/// `write_buffer` writes, at the offset it was given, and refuses the
/// location D3D12 cannot map.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn write_buffer_writes_host_visible_memory_and_refuses_what_d3d12_cannot_map() {
    let (_instance, device) = open_device();

    // Two writes, so the result is fully determined whatever D3D12 left in
    // the fresh allocation: fill, then overwrite a window at an offset.
    // Read back through the mapping even though an upload heap is
    // write-combined — reading it is slow rather than wrong, and this is
    // the only buffer `write_buffer` is allowed to have touched.
    let upload = device
        .create_buffer(&buffer(16, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    device
        .write_buffer(upload, 0, &[0xAA; 16])
        .expect("HostUpload is what write_buffer is for");
    device
        .write_buffer(upload, 4, &[0x01, 0x02, 0x03, 0x04])
        .expect("a window at an offset");
    let mut expected = [0xAA_u8; 16];
    expected[4..8].copy_from_slice(&[0x01, 0x02, 0x03, 0x04]);
    assert_eq!(
        read_back(&device, upload, 16),
        expected,
        "write_buffer either wrote nothing or ignored the offset"
    );

    // **Mappable is not the rule; HostUpload is.** A readback heap can be
    // mapped and is still refused, because the seam documents
    // `write_buffer` as an upload path and `HostReadback` is the cached,
    // debug-only ring a copy fills. This backend gated on `is_mappable()`
    // until 2026-09-03, so the same call succeeded here and errored on the
    // reference backend.
    let readback = device
        .create_buffer(&buffer(16, MemoryLocation::HostReadback))
        .expect("a readback buffer");
    let error = device
        .write_buffer(readback, 0, &[0xAA; 16])
        .expect_err("a readback heap is not an upload target");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(text.contains("HostReadback"), "{text}");

    let private = device
        .create_buffer(&buffer(16, MemoryLocation::DeviceLocal))
        .expect("a device-local buffer");
    let error = device
        .write_buffer(private, 0, &[0u8; 4])
        .expect_err("a default-heap buffer cannot be mapped");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(text.contains("DeviceLocal"), "{text}");
    assert!(
        text.contains("copy"),
        "the refusal must say what would make it work: {text}"
    );

    // Out of range is the other refusal the seam names, and it is asserted
    // against the *upload* buffer on purpose: the location gate answers
    // first, so the same call on `readback` comes back refused for its heap
    // and proves nothing about the range. Both refusals are
    // `InvalidDescriptor`, which is why the text is read rather than the
    // variant alone — a range check that never ran would otherwise pass
    // here.
    let error = device
        .write_buffer(upload, 13, &[0u8; 4])
        .expect_err("13..17 does not fit in 16 bytes");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(
        text.contains("13..17"),
        "the refusal must name the range that did not fit: {text}"
    );

    for handle in [readback, upload, private] {
        device.destroy_buffer(handle);
    }
}

/// Images, views and samplers all the way through, and the handles stop
/// resolving when they are destroyed.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_images_views_and_samplers_create_and_destroy() {
    let (_instance, device) = open_device();
    let extent = Extent3d::d2(64, 64);
    let handle = device
        .create_image(&ImageDesc {
            mip_levels: extent.full_mip_levels(ImageType::D2),
            ..image(
                Format::Rgba8Unorm,
                ImageUsage::SAMPLED | ImageUsage::COLOR_ATTACHMENT,
                extent,
            )
        })
        .expect("a 2D colour image");

    let view = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect("a whole-image view");

    // One mip of the chain, which is the case the ALL sentinel resolution
    // has to get right.
    let one_mip = device
        .create_image_view(&ImageViewDesc {
            range: ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 1,
                mip_count: 1,
                base_layer: 0,
                layer_count: 1,
            },
            ..whole(handle, Format::Rgba8Unorm)
        })
        .expect("a single-mip view");
    assert_ne!(view, one_mip);

    let sampler = device
        .create_sampler(&SamplerDesc {
            label: Some("crcbl-dx12 test sampler"),
            ..SamplerDesc::default()
        })
        .expect("the seam's default sampler");

    device.destroy_image_view(one_mip);
    device.destroy_image_view(view);
    device.destroy_sampler(sampler);
    device.destroy_image(handle);

    let error = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect_err("the image was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "image"),
        "{error:?}"
    );
}

/// **Every descriptor a view took goes back when the view is destroyed.**
///
/// The key is the descriptor *address*, which is what a leak moves and a
/// correct free does not: creating and destroying the same view repeatedly
/// must keep handing back the same slot. Counting views would pass whether
/// or not the heap slots were ever returned, and the heap grows a chunk at a
/// time, so a leak of a handful would not even show up as a failure to
/// allocate.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn destroying_a_view_returns_every_descriptor_it_took() {
    let (_instance, device) = open_device();
    // Sampled *and* rendered to, so the view really owns two descriptors in
    // two different heaps — the case a free that only released one leaves
    // behind.
    let handle = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::SAMPLED | ImageUsage::COLOR_ATTACHMENT,
            Extent3d::d2(16, 16),
        ))
        .expect("a colour image");

    let mut addresses = Vec::new();
    for round in 0..4 {
        let view = device
            .create_image_view(&whole(handle, Format::Rgba8Unorm))
            .unwrap_or_else(|error| panic!("round {round}: {error:?}"));
        {
            let mut state = device.state();
            let local = handle::local::<ViewEntry, _>("view", view, device.inner.owner)
                .expect("this device's own handle");
            let entry = state
                .views
                .get(local)
                .expect("the view is live")
                .descriptors;
            let srv = entry
                .shader_resource
                .expect("a SAMPLED image view owns a shader resource view");
            let rtv = entry
                .render_target
                .expect("a COLOR_ATTACHMENT image view owns a render target view");
            addresses.push((
                state.descriptors.cpu_handle(srv).ptr,
                state.descriptors.cpu_handle(rtv).ptr,
            ));
        }
        device.destroy_image_view(view);
    }
    assert_eq!(addresses.len(), 4, "the loop did not run");
    let first = addresses[0];
    for (round, pair) in addresses.iter().enumerate() {
        assert_eq!(
            *pair, first,
            "round {round} took a different descriptor pair, so the previous round's was \
             never freed"
        );
    }
    device.destroy_image(handle);
}

/// A sampler's descriptor comes back too, by the same test.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn destroying_a_sampler_returns_its_descriptor() {
    let (_instance, device) = open_device();
    let mut addresses = Vec::new();
    for round in 0..4 {
        let sampler = device
            .create_sampler(&SamplerDesc::default())
            .unwrap_or_else(|error| panic!("round {round}: {error:?}"));
        {
            let mut state = device.state();
            let local = handle::local::<SamplerEntry, _>("sampler", sampler, device.inner.owner)
                .expect("this device's own handle");
            let slot = state.samplers.get(local).expect("the sampler is live").slot;
            addresses.push(state.descriptors.cpu_handle(slot).ptr);
        }
        device.destroy_sampler(sampler);
    }
    assert_eq!(addresses.len(), 4, "the loop did not run");
    assert!(
        addresses.iter().all(|&ptr| ptr == addresses[0]),
        "a sampler descriptor was not freed: {addresses:?}"
    );
}

/// A sampled depth image is stored typeless and read through the depth
/// plane's own format, which is what makes a shadow map creatable at all.
///
/// The falsifying value is a backend that stored `D32_FLOAT`: D3D12 refuses
/// a shader resource view on a fully-typed depth resource, and refuses it by
/// writing nothing and returning `void`, so this would pass creation and
/// sample black.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_sampled_depth_image_gets_both_of_its_views() {
    let (_instance, device) = open_device();
    let handle = device
        .create_image(&image(
            Format::D32Float,
            ImageUsage::SAMPLED | ImageUsage::DEPTH_STENCIL_ATTACHMENT,
            Extent3d::d2(32, 32),
        ))
        .expect("a sampled depth image");

    let view = device
        .create_image_view(&whole(handle, Format::D32Float))
        .expect("a depth view of a depth image");
    {
        let state = device.state();
        let local = handle::local::<ViewEntry, _>("view", view, device.inner.owner)
            .expect("this device's own handle");
        let descriptors = state
            .views
            .get(local)
            .expect("the view is live")
            .descriptors;
        assert!(
            descriptors.shader_resource.is_some(),
            "a SAMPLED depth image must get a shader resource view"
        );
        assert!(
            descriptors.depth_stencil.is_some(),
            "a DEPTH_STENCIL_ATTACHMENT image must get a depth stencil view"
        );
        assert!(descriptors.render_target.is_none());
        assert!(descriptors.unordered_access.is_none());
    }
    device.destroy_image_view(view);
    device.destroy_image(handle);
}

/// The image descriptors D3D12 cannot satisfy are refused before anything is
/// created.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn images_d3d12_cannot_create_are_refused_by_name() {
    let (_instance, device) = open_device();
    let base = image(
        Format::Rgba8Unorm,
        ImageUsage::SAMPLED,
        Extent3d::d2(16, 16),
    );

    let refusals: Vec<(&str, ImageDesc<'_>)> = vec![
        (
            "a zero extent",
            ImageDesc {
                extent: Extent3d::d2(0, 16),
                ..base
            },
        ),
        (
            "no usage at all",
            ImageDesc {
                usage: ImageUsage::empty(),
                ..base
            },
        ),
        (
            "a sample count that is not a power of two",
            ImageDesc { samples: 3, ..base },
        ),
        (
            "a multisampled mip chain",
            ImageDesc {
                samples: 4,
                mip_levels: 4,
                ..base
            },
        ),
        (
            "an extent past the device's ceiling",
            ImageDesc {
                extent: Extent3d::d2(device.caps().limits.max_image_2d + 1, 16),
                ..base
            },
        ),
    ];
    assert!(!refusals.is_empty(), "nothing to check");
    for (what, desc) in refusals {
        let error = device
            .create_image(&desc)
            .err()
            .unwrap_or_else(|| panic!("{what} was accepted"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }
}

/// A view format that differs from its image's is refused, with the reason
/// in the message — this backend's one documented divergence from
/// `crcbl-mtl`.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_differing_view_format_is_refused_and_says_why() {
    let (_instance, device) = open_device();
    let handle = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::SAMPLED,
            Extent3d::d2(32, 32),
        ))
        .expect("a linear image");

    let error = device
        .create_image_view(&ImageViewDesc {
            format: Format::Rgba8UnormSrgb,
            ..whole(handle, Format::Rgba8Unorm)
        })
        .expect_err("D3D12 needs a typeless resource to cast between fully typed formats");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(text.contains("typeless"), "{text}");

    // The same-format view is still fine, so the refusal is about the cast
    // and not about the image.
    let view = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect("a same-format view");
    device.destroy_image_view(view);
    device.destroy_image(handle);
}

/// An image with only transfer usage has no D3D12 view, and says so rather
/// than handing back a view that names nothing.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_transfer_only_image_has_no_view_to_create() {
    let (_instance, device) = open_device();
    let handle = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::TRANSFER_SRC | ImageUsage::TRANSFER_DST,
            Extent3d::d2(16, 16),
        ))
        .expect("a transfer-only image");
    let error = device
        .create_image_view(&whole(handle, Format::Rgba8Unorm))
        .expect_err("there is no descriptor kind for a transfer-only image");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    device.destroy_image(handle);
}

/// A view whose shape does not match its image's is refused, because D3D12
/// would write it and say nothing.
///
/// The two cases are the two silent losses: a 3D view of a 2D image is a
/// descriptor the runtime ignores, and a non-array view starting at a
/// non-zero layer has no field to carry the layer, so it would quietly view
/// layer zero.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_view_whose_shape_disagrees_with_its_image_is_refused() {
    let (_instance, device) = open_device();
    let layered = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::SAMPLED,
            Extent3d {
                width: 32,
                height: 32,
                depth_or_layers: 6,
            },
        ))
        .expect("a six-layer 2D image");

    let wrong_shape = device
        .create_image_view(&ImageViewDesc {
            view_type: ImageViewType::D3,
            ..whole(layered, Format::Rgba8Unorm)
        })
        .expect_err("a volume view of a layered 2D image is not a D3D12 view");
    assert!(
        matches!(wrong_shape, HalError::InvalidDescriptor(_)),
        "{wrong_shape:?}"
    );

    let dropped_layer = device
        .create_image_view(&ImageViewDesc {
            view_type: ImageViewType::D2,
            range: ImageSubresourceRange {
                base_layer: 3,
                layer_count: 1,
                ..ImageSubresourceRange::all(Format::Rgba8Unorm)
            },
            ..whole(layered, Format::Rgba8Unorm)
        })
        .expect_err("a D2 view has no first-slice field to carry layer 3");
    let HalError::InvalidDescriptor(text) = dropped_layer else {
        panic!("expected InvalidDescriptor, got {dropped_layer:?}");
    };
    assert!(
        text.contains("D2Array"),
        "the refusal must say the fix: {text}"
    );

    // The array view of the same layer really is accepted, so the two
    // refusals above are about the shape and not about the image.
    let view = device
        .create_image_view(&ImageViewDesc {
            view_type: ImageViewType::D2Array,
            range: ImageSubresourceRange {
                base_layer: 3,
                layer_count: 1,
                ..ImageSubresourceRange::all(Format::Rgba8Unorm)
            },
            ..whole(layered, Format::Rgba8Unorm)
        })
        .expect("an array view can start where it likes");
    device.destroy_image_view(view);

    // And a cube view of the same six layers, which is the case the seam has
    // a view type for and no image type.
    let cube = device
        .create_image_view(&ImageViewDesc {
            view_type: ImageViewType::Cube,
            ..whole(layered, Format::Rgba8Unorm)
        })
        .expect("six layers are a cube");
    device.destroy_image_view(cube);
    device.destroy_image(layered);
}

/// Anisotropy is bounded on both sides, and a point filter beside it is
/// refused rather than silently dropped.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn d3d12_samplers_reject_anisotropy_outside_the_reported_cap() {
    let (_instance, device) = open_device();
    let cap = device.caps().limits.max_sampler_anisotropy;
    assert!(
        cap > 1.0,
        "this backend reports SAMPLER_ANISOTROPY, so the cap must exceed the value that \
         disables it"
    );

    let too_much = device.create_sampler(&SamplerDesc {
        anisotropy: cap + 1.0,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(too_much, Err(HalError::InvalidDescriptor(_))),
        "{too_much:?}"
    );

    let too_little = device.create_sampler(&SamplerDesc {
        anisotropy: 0.5,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(too_little, Err(HalError::InvalidDescriptor(_))),
        "{too_little:?}"
    );

    let point_with_anisotropy = device.create_sampler(&SamplerDesc {
        anisotropy: cap,
        mip_filter: FilterMode::Nearest,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(point_with_anisotropy, Err(HalError::InvalidDescriptor(_))),
        "D3D12 has no point-filtered anisotropic sampler: {point_with_anisotropy:?}"
    );

    // And a comparison sampler at the cap is accepted — the shadow-map
    // shape, with the reversed-Z comparison the seam documents.
    let sampler = device
        .create_sampler(&SamplerDesc {
            label: Some("shadow"),
            anisotropy: cap,
            compare: Some(CompareOp::Greater),
            ..SamplerDesc::default()
        })
        .expect("a comparison sampler at the reported cap");
    device.destroy_sampler(sampler);
}
