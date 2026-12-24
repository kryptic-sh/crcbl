//! Descriptor and seam validation tests.

use crcbl_core::Handle;
use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingFlags,
    BindingKind, BindingResource, ComputePipelineDesc, Device, Extent3d, HalError, ImageAspect,
    ImageDesc, ImageSubresourceRange, ImageType, ImageUsage, ImageViewDesc, ImageViewType,
    ReadbackDesc, SamplerDesc, ShaderEntry, ShaderModuleDesc, ShaderStages, SurfaceHandle,
    SwapchainDesc,
};

use crate::decode_stream;

use super::*;

/// A zero-size buffer is refused here, and nothing is encoded for it.
///
/// **The seam's rule that this backend alone did not keep.**
/// `BufferDesc::size` is documented "must be non-zero"; the null, Vulkan, Metal
/// and D3D12 backends each answer [`HalError::InvalidDescriptor`], and this one
/// allocated a handle, encoded a `CreateBuffer` and answered `Ok`. Nothing
/// downstream would have caught it — the stream refuses malformed streams, not
/// invalid descriptors.
///
/// The four native backends are held to the same rule by
/// `a_zero_size_buffer_is_refused_by_every_backend` in
/// `crates/crcbl/tests/hal_seam_e2e.rs`, which cannot reach this one: that suite
/// is a native binary and `CRCBL_GPU` names no browser. This is the WebGPU half,
/// and it is the half that was wrong.
///
/// **Both halves are the check.** A refusal alone is satisfiable by a backend
/// that refuses everything, so the encoder is asserted silent: a rejected
/// descriptor must not have put a command on the wire for a handle the caller
/// never received. A legal size beside it keeps the check a floor rather than a
/// refusal of small buffers.
#[test]
fn a_zero_size_buffer_is_refused_without_encoding_anything() {
    let (channel, device) = device_on_fresh_channel();

    for memory in [
        MemoryLocation::DeviceLocal,
        MemoryLocation::HostUpload,
        MemoryLocation::HostReadback,
    ] {
        let error = device
            .create_buffer(&BufferDesc {
                size: 0,
                memory,
                ..buffer_desc()
            })
            .err()
            .unwrap_or_else(|| {
                panic!("a zero-size buffer in {memory:?} must be refused, not served")
            });
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{memory:?}: a zero size is a caller bug named in the descriptor, not an \
             unsupported feature: {error}"
        );
    }
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    assert!(
        names(&channel).is_empty(),
        "a refused descriptor must not reach the wire: the replayer would make a \
         buffer for a handle this call never handed back, and got {:?}",
        names(&channel)
    );

    // The smallest legal size still works, and does encode.
    device
        .create_buffer(&BufferDesc {
            size: 1,
            ..buffer_desc()
        })
        .expect("one byte is a legal buffer");
    assert_eq!(
        names(&channel),
        vec!["CreateBuffer"],
        "one byte must still reach the replayer, or the check above is refusing \
         every buffer and this test would not know"
    );
}

/// A view of mips or layers the image does not have is refused, and nothing is
/// encoded for it.
///
/// **The seam's subresource rule, which this backend tracked no state to ask.**
/// `Device::create_image_view` documents an out-of-range subresource as
/// [`HalError::InvalidDescriptor`]; `crcbl-mtl` and `crcbl-dx12` refuse one
/// from their own image tables, and this device kept no image table at all, so
/// the range was encoded exactly as handed over. The browser does refuse a bad
/// `createView` — but a frame later, in its own words about a texture, through
/// `take_error`, rather than as this call's answer.
///
/// The volume case is the one a wrong reading of `Extent3d::depth_or_layers`
/// inverts: it is a 3D image's *depth*, so a 64-deep image has **one** array
/// layer, and filing the raw field would serve a view of its 64th.
///
/// **Both halves are the check.** Each refusal is paired with the encoder
/// falling silent — a rejected descriptor must not put a command on the wire
/// for a handle the caller never received — and with a legal view beside it,
/// which is what stops a `check` that refused everything passing this test.
#[test]
fn a_view_of_mips_or_layers_the_image_lacks_is_refused_without_encoding_anything() {
    let (channel, device) = device_on_fresh_channel();
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    let format = Format::Rgba8Unorm;
    let image = |image_type, depth_or_layers, mip_levels| {
        device
            .create_image(&ImageDesc {
                label: Some("view subject"),
                image_type,
                extent: Extent3d {
                    width: 8,
                    height: 8,
                    depth_or_layers,
                },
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

    // Four mips over three array layers — no two of the image's numbers agree
    // — and a 64-deep volume, which has one array layer.
    let array = image(ImageType::D2, 3, 4);
    let volume = image(ImageType::D3, 64, 1);
    assert_eq!(
        names(&channel),
        vec!["CreateImage", "CreateImage"],
        "both images must reach the replayer before anything below is judged"
    );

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
        assert_eq!(
            names(&channel),
            vec!["CreateImage", "CreateImage"],
            "{what}: a refused descriptor must not reach the wire, and got {:?}",
            names(&channel)
        );
    }

    // An image this device never created is a handle error rather than a
    // descriptor one, and is also not encoded.
    let stranger = view(
        Handle::from_bits(1 << 32).expect("a non-zero generation"),
        0,
        all,
        0,
        all,
    )
    .expect_err("an image handle this device never issued is not viewable");
    assert!(
        matches!(stranger, HalError::InvalidHandle { .. }),
        "{stranger:?}"
    );

    // …and the legal views still go through, or the refusals above are a
    // device that refuses every view and this test would not know.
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
        view(handle, base_mip, mip_count, base_layer, layer_count)
            .unwrap_or_else(|error| panic!("{what} is a legal view: {error:?}"));
    }
    assert_eq!(
        names(&channel),
        vec![
            "CreateImage",
            "CreateImage",
            "CreateImageView",
            "CreateImageView",
            "CreateImageView",
            "CreateImageView",
        ],
        "every legal view must still reach the replayer"
    );

    // **A frame the swapchain hands out is an image too**, and one
    // `acquire_next_frame` mints rather than `create_image`. Unrecorded it
    // would be an unknown handle above, so a view of an acquired frame — which
    // `crcbl-vk` serves, its WSI images sitting in the very pool
    // `create_image_view` looks in — would be refused on this backend alone.
    // A canvas texture is one mip of one array layer, which is the shape a view
    // of it is held to.
    let handles = HandlePool::new();
    let swapchain = device
        .create_swapchain(&SwapchainDesc {
            label: Some("canvas"),
            surface: handles.alloc(),
            format: Format::Rgba8UnormSrgb,
            extent: (64, 48),
            image_count: 2,
            present_mode: PresentMode::Fifo,
            composite_alpha: CompositeAlpha::Opaque,
        })
        .expect("a 64x48 swapchain is a size a canvas can have");
    let frame = device
        .acquire_next_frame(swapchain)
        .expect("WebGPU's acquire answers in the call");
    // The swapchain's own format, not this test's image format: a view may not
    // reinterpret, so a view of the acquired texture asks for what the canvas
    // was configured with. Asking for `Rgba8Unorm` here is refused, which is
    // the rule and not an accident of this fixture.
    let frame_view = |base_mip, mip_count, base_layer, layer_count| {
        device.create_image_view(&ImageViewDesc {
            label: Some("frame subrange"),
            image: frame.image,
            view_type: ImageViewType::D2Array,
            format: Format::Rgba8UnormSrgb,
            range: ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip,
                mip_count,
                base_layer,
                layer_count,
            },
        })
    };
    frame_view(0, all, 0, all)
        .expect("the whole of an acquired frame is a view a caller may ask for");
    frame_view(1, all, 0, all)
        .expect_err("a canvas texture has one mip, so there is no second one to view");
    frame_view(0, all, 1, all)
        .expect_err("a canvas texture has one array layer, so there is no second one to view");
    view(frame.image, 0, all, 0, all)
        .expect_err("a view may not reinterpret the canvas's format as another");
}

/// The seam's checks that this backend used to run nowhere at all.
///
/// Each is a rule `crcbl-hal` states and provides the check for, that every
/// other backend calls and this one did not — so a descriptor breaking it was
/// refused on four backends and encoded here. None of the three can be caught
/// downstream: `web/engine/gpu-replay.js` re-checks only what WebGPU itself has
/// a rule about, and WebGPU has no rule about any of these. A zero `count` and
/// a duplicate binding are not WebGPU errors; `workgroupSize` is dropped on the
/// wire, because `GPUComputePipelineDescriptor` has no member for it; and a
/// module carrying only SPIR-V becomes a `createShaderModule` with empty
/// `code`, which fails later naming neither the module nor the format shipped.
///
/// Every case pairs its refusal with the nearest legal descriptor, which must
/// still encode — a check that refused everything would satisfy the first half
/// alone, and this suite would not know.
#[test]
fn the_seam_checks_this_backend_skipped_now_run_before_anything_is_encoded() {
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    let entry = |binding, count, flags| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only: true,
            dynamic: false,
            stride: 4,
        },
        count,
        flags,
    };

    // `check_entries`: a zero count, and a binding declared twice.
    for (case, entries) in [
        ("a zero count", vec![entry(0, 0, BindingFlags::empty())]),
        (
            "a binding declared twice",
            vec![
                entry(0, 1, BindingFlags::empty()),
                entry(0, 1, BindingFlags::empty()),
            ],
        ),
    ] {
        let (channel, device) = device_on_fresh_channel();
        let error = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("layout"),
                entries: &entries,
            })
            .err()
            .unwrap_or_else(|| panic!("{case} is a caller bug the seam states"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{case}: {error}"
        );
        assert!(
            names(&channel).is_empty(),
            "{case} reached the wire: {:?}",
            names(&channel)
        );
    }
    // …and a layout that breaks neither still encodes.
    let (channel, device) = device_on_fresh_channel();
    device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("layout"),
            entries: &[entry(0, 1, BindingFlags::empty())],
        })
        .expect("one storage binding breaks no rule");
    assert_eq!(names(&channel), vec!["CreateBindGroupLayout"]);

    // `check_workgroup_size`: zero in an axis, and past this device's ceiling.
    // The two handles are never resolved — the check runs before the descriptor
    // is encoded, which is the property under test — but they must be handles a
    // pool actually issued, since `from_bits` refuses a made-up bit pattern.
    let handles = HandlePool::new();
    let ceiling = Limits::minimum().max_compute_workgroup_size;
    for (case, size) in [
        ("zero in an axis", [1, 0, 1]),
        ("past the device's ceiling", [ceiling[0] + 1, 1, 1]),
    ] {
        let (channel, device) = device_on_fresh_channel();
        let error = device
            .create_compute_pipeline(&ComputePipelineDesc {
                label: Some("compute"),
                layout: handles.alloc(),
                compute: ShaderEntry {
                    module: handles.alloc(),
                    entry_point: "main",
                },
                workgroup_size: size,
            })
            .err()
            .unwrap_or_else(|| panic!("{case} launches nothing this device can run"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{case}: {error}"
        );
        assert!(
            names(&channel).is_empty(),
            "{case} reached the wire: {:?}",
            names(&channel)
        );
    }
    // …and the largest size the device does allow still encodes.
    let (channel, device) = device_on_fresh_channel();
    device
        .create_compute_pipeline(&ComputePipelineDesc {
            label: Some("compute"),
            layout: handles.alloc(),
            compute: ShaderEntry {
                module: handles.alloc(),
                entry_point: "main",
            },
            workgroup_size: [ceiling[0], 1, 1],
        })
        .expect("the device's own ceiling is a size it can launch");
    assert_eq!(names(&channel), vec!["CreateComputePipeline"]);

    // A module carrying every format but the one this backend compiles.
    let (channel, device) = device_on_fresh_channel();
    let error = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("spirv only"),
            spirv: &[0x0723_0203],
            wgsl: None,
            msl: Some("kernel void main() {}"),
            dxil: &[],
        })
        .expect_err("WebGPU compiles WGSL and nothing else");
    let HalError::ShaderCompilation(message) = &error else {
        panic!("an unusable module is a compilation failure, not {error}");
    };
    // Both sides, which is what `ShaderModuleDesc::unusable` exists to say.
    assert!(message.contains("spirv only"), "{message}");
    assert!(message.contains("WGSL"), "{message}");
    assert!(
        names(&channel).is_empty(),
        "an uncompilable module reached the wire: {:?}",
        names(&channel)
    );
    // …and the same module with WGSL on it encodes.
    device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("wgsl"),
            spirv: &[],
            wgsl: Some("@compute @workgroup_size(1) fn main() {}"),
            msl: None,
            dxil: &[],
        })
        .expect("WGSL is what this backend compiles");
    assert_eq!(names(&channel), vec!["CreateShaderModule"]);
}

/// `ImageDesc::check` and the swapchain extent rule, neither of which this
/// backend used to run.
///
/// The image rules are the seam's, moved out of the null backend so a second
/// caller could have them rather than a second copy of them; the extent rule is
/// the one sentence every other backend already answers and
/// `crates/crcbl/tests/hal_seam_e2e.rs` asserts — a suite that is a native
/// binary and so cannot reach this backend, which is why the rule went
/// unenforced here and why the test has to live in this file.
///
/// The replayer stands in for neither: `createTexture` and `context.configure`
/// throw, and what comes back is the browser's sentence about a texture or a
/// canvas, a frame late through `take_error`, rather than the seam's about a
/// descriptor.
#[test]
fn image_and_swapchain_descriptors_are_checked_before_anything_is_encoded() {
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    let image = |mip_levels, samples, extent| ImageDesc {
        label: Some("image"),
        image_type: ImageType::D2,
        extent,
        format: Format::Rgba8UnormSrgb,
        mip_levels,
        samples,
        usage: ImageUsage::SAMPLED,
    };
    let one = Extent3d {
        width: 64,
        height: 64,
        depth_or_layers: 1,
    };

    for (case, desc) in [
        ("a zero extent", image(1, 1, Extent3d { width: 0, ..one })),
        ("no mip levels at all", image(0, 1, one)),
        ("more mips than the extent holds", image(99, 1, one)),
        (
            "a sample count that is not a power of two",
            image(1, 3, one),
        ),
    ] {
        let (channel, device) = device_on_fresh_channel();
        let error = device
            .create_image(&desc)
            .expect_err("{case} describes no image any device could make");
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{case}: {error}"
        );
        assert!(
            names(&channel).is_empty(),
            "{case} reached the wire: {:?}",
            names(&channel)
        );
    }
    // …and an ordinary image still encodes.
    let (channel, device) = device_on_fresh_channel();
    device
        .create_image(&image(1, 1, one))
        .expect("a 64x64 single-sampled image breaks no rule");
    assert_eq!(names(&channel), vec!["CreateImage"]);

    // The swapchain extent. The surface handle is never resolved — the check
    // runs before the descriptor is encoded, which is the property under test —
    // but it must be one a pool issued, since `from_bits` refuses a made-up
    // pattern.
    let handles = HandlePool::new();
    let surface: SurfaceHandle = handles.alloc();
    let swapchain = |extent| SwapchainDesc {
        label: Some("swapchain"),
        surface,
        format: Format::Rgba8UnormSrgb,
        extent,
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    for extent in [(0, 48), (64, 0), (0, 0)] {
        let (channel, device) = device_on_fresh_channel();
        let error = device
            .create_swapchain(&swapchain(extent))
            .expect_err("a zero extent means 'not yet', not 'guess a size'");
        // The sentence every backend answers, which the agnostic suite matches
        // on and this backend is not in.
        assert!(
            format!("{error}").contains("do not create one yet"),
            "{extent:?}: {error}"
        );
        assert!(
            names(&channel).is_empty(),
            "{extent:?} reached the wire: {:?}",
            names(&channel)
        );

        // And the reconfigure path, which is the one the rule is really about:
        // a window minimised mid-run resizes its swapchain to zero.
        let error = device
            .reconfigure_swapchain(handles.alloc(), &swapchain(extent))
            .expect_err("a minimised window means 'not yet' on this path too");
        assert!(
            format!("{error}").contains("do not create one yet"),
            "{extent:?} on reconfigure: {error}"
        );
        assert!(
            names(&channel).is_empty(),
            "{extent:?} reached the wire on reconfigure: {:?}",
            names(&channel)
        );
    }

    // …and a swapchain with a real extent still encodes, on both paths.
    let (channel, device) = device_on_fresh_channel();
    let handle = device
        .create_swapchain(&swapchain((64, 48)))
        .expect("a 64x48 swapchain is a size a surface can have");
    device
        .reconfigure_swapchain(handle, &swapchain((32, 24)))
        .expect("so is 32x24");
    assert_eq!(
        names(&channel),
        vec!["CreateSwapchain", "ReconfigureSwapchain"]
    );
}

/// The anisotropy **floor**, which this backend ran no check for at all — and
/// the ceiling, which it deliberately does not run.
///
/// `create_sampler` used to allocate a handle and encode the descriptor
/// whatever was in it, so a `0.5` or a `NAN` crossed to the browser and came
/// back — if at all — as `createSampler`'s sentence a frame later through
/// `take_error`. The floor is device-independent, so it is the seam's answer
/// here as on every other backend.
///
/// **The accepting arm above `1.0` is the load-bearing one.** This device
/// reports `max_sampler_anisotropy: 1.0`, meaning "no ceiling this backend can
/// guarantee" rather than "more than one is refused" — WebGPU has no query for
/// a device's maximum. `16.0` being *accepted* against a reported limit of
/// `1.0` is what pins that decision down: the day someone folds the floor and
/// the ceiling into one call and wires it here, this is the assertion that goes
/// red instead of anisotropic filtering going quietly unreachable. See
/// `docs/browser.md`, "Anisotropy: the limit says one, the replayer
/// passes more through".
#[test]
fn a_samplers_anisotropy_is_held_to_the_floor_and_not_to_the_reported_ceiling() {
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    let sampler = |anisotropy| SamplerDesc {
        label: Some("anisotropy"),
        anisotropy,
        ..SamplerDesc::default()
    };

    for (case, anisotropy) in [
        ("below the floor", 0.5),
        // Neither comparison catches this on its own: `NAN < 1.0` is `false`
        // and so is `NAN > max`, which is how a NaN reached a driver on every
        // backend before the floor was written to take it.
        ("a NaN", f32::NAN),
    ] {
        let (channel, device) = device_on_fresh_channel();
        let error = device
            .create_sampler(&sampler(anisotropy))
            .err()
            .unwrap_or_else(|| panic!("{case} is below the value that disables anisotropy"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{case}: {error}"
        );
        assert!(
            names(&channel).is_empty(),
            "{case} reached the wire: {:?}",
            names(&channel)
        );
    }

    let ceiling = device_caps().limits.max_sampler_anisotropy;
    assert_eq!(
        ceiling, 1.0,
        "this fixture is the reported-limit-of-one case the arm below is about"
    );
    for (case, anisotropy) in [
        ("the floor exactly", 1.0),
        ("well above the reported limit", 16.0),
    ] {
        let (channel, device) = device_on_fresh_channel();
        device
            .create_sampler(&sampler(anisotropy))
            .unwrap_or_else(|error| panic!("{case} must reach the replayer: {error}"));
        assert_eq!(names(&channel), vec!["CreateSampler"], "{case}");
    }
}

/// A write or a readback past the end of the buffer it names, and a handle this
/// device never issued.
///
/// Both ranges are decidable here and were decided nowhere: `write_buffer`
/// checked only that its end address fits a `u64`, and `request_readback`
/// checked nothing at all. `queue.writeBuffer` past the end *is* a WebGPU
/// validation error, so the refusal did arrive — a frame later, in the
/// browser's words, through `take_error`, which is the same "arrives, but not
/// from the call" exception `create_pipeline_layout` documents. The seam says
/// `InvalidDescriptor` from the call, as the other four backends answer.
///
/// The stale-handle arm is the half a size table makes possible at all: with no
/// record of the buffer there is nothing to compare against, so a handle from a
/// destroyed or foreign buffer used to encode a command naming an id the
/// replayer would fail to resolve, a frame away.
#[test]
fn a_write_or_readback_past_the_end_of_its_buffer_is_refused() {
    let (channel, device) = device_on_fresh_channel();
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    // `buffer_desc` is 256 bytes.
    let buffer = device.create_buffer(&buffer_desc()).expect("a buffer");
    assert_eq!(names(&channel), vec!["CreateBuffer"]);

    let readback = |offset, size| {
        device.request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset,
            size,
            after: None,
        })
    };

    // One byte past the end, from both directions, on both calls.
    for (case, error) in [
        (
            "a write past the end",
            device.write_buffer(buffer, 250, &[0; 7]),
        ),
        (
            "a write starting past the end",
            device.write_buffer(buffer, 256, &[0; 1]),
        ),
    ] {
        let error = error.expect_err("{case} runs off the end of a 256-byte buffer");
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{case}: {error}"
        );
        assert!(format!("{error}").contains("256-byte"), "{case}: {error}");
    }
    for (case, offset, size) in [
        ("a readback past the end", 250, 7),
        ("a readback starting past the end", 256, 1),
    ] {
        let error = readback(offset, size).expect_err("{case} reads off the end");
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{case}: {error}"
        );
        assert!(format!("{error}").contains("256-byte"), "{case}: {error}");
    }
    assert_eq!(
        names(&channel),
        vec!["CreateBuffer"],
        "a refused range must not reach the wire"
    );

    // Exactly to the end is legal on both, which is what keeps the two checks
    // from being off-by-one in the direction that refuses valid work.
    device
        .write_buffer(buffer, 250, &[0; 6])
        .expect("a write ending exactly at the end is in range");
    readback(250, 6).expect("so is a readback");

    // And a destroyed buffer is stale rather than silently encoded — the arm
    // the table makes possible at all, since with no record there is nothing to
    // compare a range against. (A buffer from *another* device is not tested
    // here: `device_on_fresh_channel` gives each device its own `HandlePool`
    // starting at the same place, so two devices' first buffers share their
    // bits. Cross-device handles are the agnostic suite's
    // `a_handle_from_one_device_is_foreign_to_another`, on backends whose
    // handles carry a device tag.)
    device.destroy_buffer(buffer);
    let error = device
        .write_buffer(buffer, 0, &[0; 4])
        .expect_err("a destroyed buffer is not one to write into");
    assert!(
        matches!(error, HalError::InvalidHandle { .. }),
        "a stale handle is stale, not a bad descriptor: {error}"
    );
}

/// The two binding rules that need the layout's `BindingKind` and the buffer's
/// size and location together, neither of which this backend used to keep.
///
/// A range over the slot's ceiling is what WebGPU calls
/// `maxUniformBufferBindingSize` and validates itself, so that one did arrive —
/// through `take_error`, a frame late, rather than from the call. The
/// device-local rule has no WebGPU equivalent at all: the browser is happy to
/// bind a `COPY_DST | STORAGE` buffer to a writable slot, so a caller who got
/// it wrong found out on D3D12 or not at all.
///
/// `WHOLE_BUFFER` is the arm that decides whether the size table was worth
/// keeping: it is the commoner spelling and carries no number, so before there
/// was a size to resolve it against, checking explicit sizes alone would have
/// been a guard that misses most bindings.
#[test]
fn a_buffer_binding_is_held_to_its_slots_ceiling_and_memory() {
    let (channel, device) = device_on_fresh_channel();
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    // `Limits::minimum` puts the uniform ceiling at 64 KiB and the storage one
    // far above it, which is why the ceiling arms use a uniform slot.
    let ceiling = Limits::minimum().max_uniform_buffer_range;
    let layout_of = |kind| {
        device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("one buffer"),
                entries: &[BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    kind,
                    count: 1,
                    flags: BindingFlags::empty(),
                }],
            })
            .expect("one buffer binding")
    };
    let buffer_of = |size, memory| {
        device
            .create_buffer(&BufferDesc {
                size,
                memory,
                ..buffer_desc()
            })
            .expect("a buffer")
    };
    let group_of = |layout, buffer, offset, size| {
        device.create_bind_group(&BindGroupDesc {
            label: None,
            layout,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::Buffer {
                    buffer,
                    offset,
                    size,
                },
            }],
            variable_count: None,
        })
    };

    let uniform = layout_of(BindingKind::UniformBuffer { dynamic: false });
    let writable = layout_of(BindingKind::StorageBuffer {
        read_only: false,
        dynamic: false,
        stride: 4,
    });
    let read_only = layout_of(BindingKind::StorageBuffer {
        read_only: true,
        dynamic: false,
        stride: 4,
    });
    let small = buffer_of(4096, MemoryLocation::DeviceLocal);
    let over = buffer_of(ceiling + 4096, MemoryLocation::DeviceLocal);
    let upload = buffer_of(4096, MemoryLocation::HostUpload);
    let readback = buffer_of(4096, MemoryLocation::HostReadback);
    let encoded = names(&channel).len();

    // An explicit range one byte over the uniform ceiling…
    let error = group_of(uniform, small, 0, ceiling + 1)
        .expect_err("a range over the ceiling is not a binding this device can make");
    assert!(
        format!("{error}").contains(&ceiling.to_string()),
        "the refusal names the limit: {error}"
    );
    // …and the same ceiling reached through `WHOLE_BUFFER`, which is the arm a
    // size table exists for.
    let error = group_of(uniform, over, 0, BindingResource::WHOLE_BUFFER)
        .expect_err("a whole buffer over the ceiling is over it too");
    assert!(
        format!("{error}").contains(&ceiling.to_string()),
        "the whole-buffer arm names the limit: {error}"
    );

    for (case, buffer) in [("HostUpload", upload), ("HostReadback", readback)] {
        let error = group_of(writable, buffer, 0, BindingResource::WHOLE_BUFFER)
            .expect_err("a shader cannot write host-visible memory");
        let text = format!("{error}");
        assert!(text.contains(case), "{case}: {text}");
        assert!(text.contains("DeviceLocal"), "{case}: {text}");

        // The same buffer in a read-only slot is untouched by the rule.
        group_of(read_only, buffer, 0, BindingResource::WHOLE_BUFFER)
            .expect("a read-only storage binding of host memory is fine");
    }

    // A binding the layout does not declare is a caller bug, not a pass.
    let error = device
        .create_bind_group(&BindGroupDesc {
            label: None,
            layout: uniform,
            entries: &[BindGroupEntry {
                binding: 7,
                array_index: 0,
                resource: BindingResource::Buffer {
                    buffer: small,
                    offset: 0,
                    size: BindingResource::WHOLE_BUFFER,
                },
            }],
            variable_count: None,
        })
        .expect_err("binding 7 is not in a layout that declares only binding 0");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error}");

    // Nothing refused reached the wire — only the four accepted bind groups
    // (two read-only arms) and the creates before them.
    let after = names(&channel);
    assert_eq!(
        after.iter().filter(|n| **n == "CreateBindGroup").count(),
        2,
        "only the two read-only arms may have encoded: {after:?}"
    );
    assert_eq!(
        after.len(),
        encoded + 2,
        "a refused binding must not reach the wire: {after:?}"
    );

    // …and an ordinary in-range device-local binding still encodes.
    group_of(uniform, small, 0, BindingResource::WHOLE_BUFFER)
        .expect("4096 bytes of device-local memory is an ordinary uniform binding");
    assert_eq!(names(&channel).len(), encoded + 3);
}

/// A buffer binding's offset is held to the alignment its slot requires, which
/// this backend used to send to the wire unmeasured.
///
/// [`crcbl_hal::check_binding_offset_alignment`] is the rule, and it needs only
/// the slot's [`BindingKind`] and the offset in the descriptor — no buffer
/// record at all — so it is the cheapest of the three rules
/// `check_buffer_bindings` answers and was the one missing. A browser reports
/// the violation as a `GPUValidationError` on the queue: asynchronous, so it
/// arrives after `create_bind_group` has already returned a handle the caller
/// went on using.
///
/// The device here is opened on [`Limits::desktop`] rather than the suite's
/// usual [`Limits::minimum`], because the two alignments are equal on the
/// minimum (256 apiece) and an offset legal in one slot and refused in the
/// other is what shows the check reads the *slot* rather than one shared
/// number.
///
/// **The accepting arm runs first**, and the wire is counted at the end: a
/// check that refused every binding would satisfy both refusals below and
/// break every frame.
#[test]
fn a_binding_offset_is_held_to_its_slots_alignment() {
    let channel = SharedChannel::new();
    let device = WebGpuDevice::new(
        channel.clone(),
        DeviceCaps {
            features: Features::COMPUTE,
            limits: Limits::desktop(),
        },
        HandlePool::new(),
        canvas_surfaces(),
    );
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    assert_eq!(Limits::desktop().min_uniform_buffer_offset_alignment, 64);
    assert_eq!(Limits::desktop().min_storage_buffer_offset_alignment, 16);

    let layout_of = |kind| {
        device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("one buffer"),
                entries: &[BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    kind,
                    count: 1,
                    flags: BindingFlags::empty(),
                }],
            })
            .expect("one buffer binding")
    };
    let uniform = layout_of(BindingKind::UniformBuffer { dynamic: false });
    let storage = layout_of(BindingKind::StorageBuffer {
        read_only: true,
        dynamic: false,
        stride: 4,
    });
    let buffer = device
        .create_buffer(&BufferDesc {
            size: 4096,
            memory: MemoryLocation::DeviceLocal,
            ..buffer_desc()
        })
        .expect("a buffer");
    let group_of = |layout, offset| {
        device.create_bind_group(&BindGroupDesc {
            label: None,
            layout,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::Buffer {
                    buffer,
                    offset,
                    size: 256,
                },
            }],
            variable_count: None,
        })
    };
    let encoded = names(&channel).len();

    group_of(uniform, 128).expect("128 is a multiple of 64");
    group_of(storage, 32).expect("32 is a multiple of 16");

    // 32 is a legal *storage* offset and an illegal uniform one.
    let error = group_of(uniform, 32).expect_err("32 is not a multiple of 64");
    let text = format!("{error}");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{text}");
    assert!(text.contains("binding 0"), "{text}");
    assert!(text.contains("64-byte"), "{text}");

    let error = group_of(storage, 8).expect_err("8 is not a multiple of 16");
    let text = format!("{error}");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{text}");
    assert!(text.contains("16-byte"), "{text}");

    let after = names(&channel);
    assert_eq!(
        after.len(),
        encoded + 2,
        "the two aligned bindings encoded and neither refusal did: {after:?}"
    );
}

/// A present with no frame to present, which three backends refuse and this one
/// answered `Ok` to.
///
/// The second arm is the one that matters: `reconfigure_swapchain` clears the
/// acquired pair *and destroys the image behind it*, so a present after one is
/// a use-after-free that reached the replayer as an ordinary command. The seam
/// entry that recorded this hole believed `crcbl-vk` had it too; it does not —
/// its reconfigure replaces the whole swapchain entry, whose `acquired` starts
/// `None`, and its present already refused.
#[test]
fn a_present_with_no_acquired_frame_is_refused() {
    let (channel, device) = device_on_fresh_channel();
    let names = |channel: &SharedChannel| -> Vec<&'static str> {
        channel
            .with(|c| c.encode(|stream| decode_stream(stream.bytes())))
            .expect("the channel is not borrowed")
            .expect("the writer's own bytes decode")
            .iter()
            .map(crate::Command::name)
            .collect()
    };
    let handles = HandlePool::new();
    let queue: crcbl_hal::QueueHandle = handles.alloc();
    let desc = |extent| SwapchainDesc {
        label: Some("swapchain"),
        surface: handles.alloc(),
        format: Format::Rgba8UnormSrgb,
        extent,
        image_count: 2,
        present_mode: PresentMode::Fifo,
        composite_alpha: CompositeAlpha::Opaque,
    };
    let swapchain = device
        .create_swapchain(&desc((64, 48)))
        .expect("a swapchain");
    let present_now = || {
        device.present(
            queue,
            &crcbl_hal::PresentInfo {
                swapchain,
                waits: &[],
                present_id: None,
            },
        )
    };

    // Nothing acquired yet.
    let error = present_now().expect_err("there is no frame to present");
    assert!(
        format!("{error}").contains("without a matching acquire_next_frame"),
        "the wording every other backend answers: {error}"
    );
    let before = names(&channel);
    assert!(
        !before.contains(&"Present"),
        "a refused present must not reach the wire: {before:?}"
    );

    // Acquired: the present goes through.
    device
        .acquire_next_frame(swapchain)
        .expect("an acquire on a live swapchain");
    present_now().expect("an acquired frame is one to present");
    assert!(names(&channel).contains(&"Present"));

    // …and only once. The pair stays filed until the next acquire retires it,
    // so `SwapchainState::presented` is what makes a second present a refusal
    // here, where the other backends simply take their slot.
    let error = present_now().expect_err("that frame has already been presented");
    assert!(
        format!("{error}").contains("without a matching acquire_next_frame"),
        "{error}"
    );

    // A fresh acquire clears it again.
    device
        .acquire_next_frame(swapchain)
        .expect("a second acquire");
    present_now().expect("a newly acquired frame is one to present");

    // …and a reconfigure clears it again, which is the use-after-free arm: the
    // image that pair named has been destroyed by the reconfigure.
    device
        .reconfigure_swapchain(swapchain, &desc((32, 24)))
        .expect("a reconfigure");
    let error = present_now().expect_err("the reconfigure destroyed the frame that was acquired");
    assert!(
        format!("{error}").contains("without a matching acquire_next_frame"),
        "{error}"
    );
}
