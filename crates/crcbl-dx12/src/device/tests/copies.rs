//! Buffer and image copies, and the ones D3D12 cannot express.

use super::*;

/// A buffer copy moves the bytes, at both offsets, and nothing else.
///
/// The window is deliberately not the whole buffer: a copy that ignored one
/// of the two offsets would still move the right *number* of bytes, and only
/// the poison either side of the window catches it.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_buffer_to_buffer_copy_moves_the_bytes_at_both_offsets() {
    let (_instance, device) = open_device();
    let source = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-dx12 copy source"),
            size: 64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an upload buffer");
    let payload: Vec<u8> = (0..64u8).collect();
    device
        .write_buffer(source, 0, &payload)
        .expect("an upload buffer is host-visible");
    let readback = readback_buffer(&device, 64);

    run(&device, |encoder| {
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: source,
            src_offset: 8,
            dst: readback,
            dst_offset: 16,
            size: 32,
        });
    });

    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a readback");
    let bytes = drain(&device, request, 64);
    let mut want = vec![POISON; 64];
    want[16..48].copy_from_slice(&payload[8..40]);
    assert_eq!(bytes, want, "the copy landed at the wrong offsets");

    device.destroy_readback(request);
    device.destroy_buffer(readback);
    device.destroy_buffer(source);
}

/// The copies D3D12 cannot place are refused by name, before anything is
/// recorded.
///
/// Every case here is a rule the seam has no field for, so a backend that
/// did not check would hand D3D12 a footprint it rejects — and a rejected
/// `CopyTextureRegion` returns `void`, so the failure would arrive as a
/// readback of the wrong bytes rather than as an error.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_copy_d3d12_cannot_place_is_refused_by_name() {
    let (instance, device) = open_device();
    // **The dirty report is the point of this test.** The refusal asserted
    // below is D3D12's own — the seam does not reject this row pitch before
    // the call, which is exactly why the layer has something to say about
    // it. So the teardown assertion stands down here, the way `crcbl-vk`'s
    // gate tests decline to call `Headless::finish`.
    instance.defuse();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    // 63 texels is 252 bytes a row, which is not a multiple of D3D12's
    // 256-byte pitch — the case that makes the whole rule visible.
    let narrow = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
            Extent3d::d2(63, 4),
        ))
        .expect("a 63-texel-wide image");
    let wide = device
        .create_image(&image(
            Format::Rgba8Unorm,
            ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
            TARGET,
        ))
        .expect("a 64-texel-wide image");
    let readback = readback_buffer(&device, TARGET_BYTES * 2);

    type Case = (&'static str, &'static str, BufferImageCopy);
    let cases: Vec<Case> = vec![
        (
            "an unaligned row pitch",
            "row pitch",
            BufferImageCopy {
                image_extent: Extent3d::d2(63, 4),
                ..whole_image_copy(readback, 0, narrow)
            },
        ),
        (
            "an unaligned buffer offset",
            "multiple of",
            whole_image_copy(readback, 4, wide),
        ),
        (
            "a region past the mip",
            "runs past mip",
            BufferImageCopy {
                image_offset: Offset3d { x: 4, y: 0, z: 0 },
                ..whole_image_copy(readback, 0, wide)
            },
        ),
        (
            "a mip the image does not have",
            "mips",
            BufferImageCopy {
                image_subresource: ImageSubresourceLayers {
                    aspect: ImageAspect::COLOR,
                    mip: 3,
                    base_layer: 0,
                    layer_count: 1,
                },
                ..whole_image_copy(readback, 0, wide)
            },
        ),
        (
            "a buffer too small for the region",
            "byte buffer",
            whole_image_copy(readback, (TARGET_BYTES + 512) as u64, wide),
        ),
    ];
    assert!(!cases.is_empty(), "nothing to check");
    for (what, fragment, copy) in cases {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.copy_image_to_buffer(&copy);
        let error = encoder
            .finish()
            .err()
            .unwrap_or_else(|| panic!("{what} was accepted"));
        let HalError::InvalidDescriptor(text) = error else {
            panic!("{what}: expected InvalidDescriptor, got {error:?}");
        };
        assert!(
            text.contains(fragment),
            "{what}: the refusal must name the rule; got {text}"
        );
    }

    // And the aligned copy of the same image really is accepted, so the
    // refusals above are about the layout and not about the image.
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.copy_image_to_buffer(&whole_image_copy(readback, 0, wide));
    let accepted = encoder
        .finish()
        .expect("a 256-byte-pitch copy at offset zero is exactly what D3D12 wants");
    device.destroy_command_buffer(accepted);

    device.destroy_buffer(readback);
    device.destroy_image(wide);
    device.destroy_image(narrow);
}

/// **The image-to-image copies D3D12 cannot express are refused by name.**
///
/// The happy path is driven on this same runner by
/// `crates/crcbl/tests/hal_seam_e2e/copies.rs`'s `exercise_image_to_image_copy`,
/// which reads the destination back and compares it texel for texel — so
/// what is left uncovered, and what this covers, is every pair the seam lets
/// a caller write and `CopyTextureRegion` would either reject or perform
/// wrongly. Each is a caller bug rather than a missing feature, so each is
/// [`HalError::InvalidDescriptor`] naming the rule it broke.
///
/// **Nothing here reaches the debug layer**, unlike
/// `a_copy_d3d12_cannot_place_is_refused_by_name`: every refusal below is
/// this crate's, decided before a D3D12 call is made, so the teardown
/// assertion stands.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_image_to_image_copy_d3d12_cannot_express_is_refused_by_name() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let transfer = ImageUsage::TRANSFER_SRC | ImageUsage::TRANSFER_DST;
    let source = device
        .create_image(&image(Format::Rgba8Unorm, transfer, TARGET))
        .expect("a transfer-only colour image");
    let destination = device
        .create_image(&image(Format::Rgba8Unorm, transfer, TARGET))
        .expect("a second one");
    let other_format = device
        .create_image(&image(Format::Bgra8Unorm, transfer, TARGET))
        .expect("the same extent in another format");
    let two_deep = Extent3d {
        width: TARGET.width,
        height: TARGET.height,
        depth_or_layers: 2,
    };
    let volume = device
        .create_image(&ImageDesc {
            image_type: ImageType::D3,
            extent: two_deep,
            ..image(Format::Rgba8Unorm, transfer, TARGET)
        })
        .expect("a volume of the same footprint");
    let array = device
        .create_image(&image(Format::Rgba8Unorm, transfer, two_deep))
        .expect("a two-layer array of the same footprint");

    let layers = ImageSubresourceLayers {
        aspect: ImageAspect::COLOR,
        mip: 0,
        base_layer: 0,
        layer_count: 1,
    };
    let whole = ImageCopy {
        src: source,
        src_subresource: layers,
        src_offset: Offset3d::default(),
        dst: destination,
        dst_subresource: layers,
        dst_offset: Offset3d::default(),
        extent: TARGET,
    };

    type Case = (&'static str, &'static str, ImageCopy);
    let cases: Vec<Case> = vec![
        (
            "two different formats",
            "same format",
            ImageCopy {
                dst: other_format,
                ..whole
            },
        ),
        (
            "a volume and a flat image",
            "not the same region",
            ImageCopy {
                dst: volume,
                ..whole
            },
        ),
        (
            "one subresource on both sides",
            "same subresource",
            ImageCopy {
                dst: source,
                ..whole
            },
        ),
        (
            "a mip the destination does not have",
            "mips",
            ImageCopy {
                dst_subresource: ImageSubresourceLayers { mip: 3, ..layers },
                ..whole
            },
        ),
        (
            "a source region past the mip",
            "runs past mip",
            ImageCopy {
                src_offset: Offset3d { x: 4, y: 0, z: 0 },
                ..whole
            },
        ),
        (
            "more layers written than read",
            "array layers",
            ImageCopy {
                dst: array,
                dst_subresource: ImageSubresourceLayers {
                    layer_count: 2,
                    ..layers
                },
                ..whole
            },
        ),
        (
            "a plane a colour format does not have",
            "exactly one plane",
            ImageCopy {
                dst_subresource: ImageSubresourceLayers {
                    aspect: ImageAspect::DEPTH,
                    ..layers
                },
                ..whole
            },
        ),
    ];
    assert!(!cases.is_empty(), "nothing to check");
    for (what, fragment, copy) in cases {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.copy_image_to_image(&copy);
        let error = encoder
            .finish()
            .err()
            .unwrap_or_else(|| panic!("{what} was accepted"));
        let HalError::InvalidDescriptor(text) = error else {
            panic!("{what}: expected InvalidDescriptor, got {error:?}");
        };
        assert!(
            text.contains(fragment),
            "{what}: the refusal must name the rule; got {text}"
        );
    }

    // And the well-formed copy of the same two images records, so none of
    // the refusals above is this entry point refusing everything.
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.copy_image_to_image(&whole);
    let accepted = encoder
        .finish()
        .expect("two subresources of one format and one sample count is the copy D3D12 takes");
    device.destroy_command_buffer(accepted);

    device.destroy_image(array);
    device.destroy_image(volume);
    device.destroy_image(other_format);
    device.destroy_image(destination);
    device.destroy_image(source);
}
