//! The seam, exercised the way a real consumer will exercise it.
//!
//! This file is the load-bearing half of the crate's test suite, and it is an
//! *integration* test rather than a unit test for one reason: an in-crate test
//! can reach private items, so it cannot prove anything about what the crate
//! exposes. This one compiles against `crcbl-hal`'s public API only.
//!
//! It asserts three things:
//!
//! 1. **The seam is usable through trait objects.** Everything after
//!    construction goes through `Box<dyn Instance>` / `Box<dyn Device>` /
//!    `Box<dyn CommandEncoder>`. If any trait stopped being object-safe, this
//!    file would not compile.
//! 2. **No backend-specific type appears in a public signature.** Every value
//!    produced by the seam is bound to an explicitly written type here. The only
//!    concrete backend type named anywhere is [`NullInstance`] at construction,
//!    plus the [`Recorder`] used to read the stream back — everything else is a
//!    trait object, a POD descriptor, or a handle. A method that returned a
//!    backend type would force a `crcbl_hal::null::…` name into one of these
//!    annotations.
//! 3. **The recorded stream is what the frame asked for**, including pass order.
//!
//! It also runs the *same frame function* against both null presets, which is
//! the property capability-driven degradation depends on: one renderer, two
//! [`GeometryPath`](crcbl_hal::GeometryPath) values, differing only in the draw
//! tail.

use crcbl_hal::null::{
    Command,
    NullInstance,
    ObjectKind,
    Recorder,
};

/// Bytes of the buffer the frame's argument structures live in.
///
/// Named, and the draw count below derived from it, because they were two bare
/// literals that had already drifted: the count said 1024 structures of 20
/// bytes — 20,480 bytes — out of this 4,096-byte buffer, and nothing noticed
/// until `crcbl_hal::indirect` started checking the span. A fixture that reads
/// five times past the end of its own buffer is not a frame worth asserting on.
const DRAW_ARGS_BUFFER_BYTES: u64 = 4096;

/// The most argument structures [`DRAW_ARGS_BUFFER_BYTES`] can actually hold.
const MAX_DRAWS_THAT_FIT: u32 = (DRAW_ARGS_BUFFER_BYTES / DRAW_INDEXED_ARGS_BYTES) as u32;
use crcbl_hal::{
    AdapterInfo,
    Barriers,
    BufferBarrier,
    BufferDesc,
    BufferHandle,
    BufferUsage,
    ClearValue,
    ColorAttachment,
    ColorTargetState,
    CommandBufferHandle,
    CommandEncoder,
    CommandEncoderDesc,
    DRAW_INDEXED_ARGS_BYTES,
    DepthStencilAttachment,
    DepthStencilState,
    Device,
    DeviceCaps,
    DeviceDesc,
    DeviceRequestState,
    DrawIndirect,
    DrawIndirectCount,
    Extent3d,
    Features,
    Format,
    GeometryPath,
    GraphicsPipelineDesc,
    GraphicsPipelineHandle,
    HalError,
    ImageDesc,
    ImageHandle,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewHandle,
    ImageViewType,
    Instance,
    LoadOp,
    MemoryLocation,
    MultisampleState,
    PendingDevice,
    PresentInfo,
    PresentMode,
    PrimitiveState,
    QueueHandle,
    QueueKind,
    ReadbackDesc,
    ReadbackHandle,
    ReadbackState,
    Rect2d,
    RenderPassDesc,
    ShaderEntry,
    ShaderModuleDesc,
    ShaderModuleHandle,
    StoreOp,
    SubmitInfo,
    SurfaceCaps,
    SurfaceHandle,
    SurfaceTarget,
    SwapchainDesc,
    SwapchainHandle,
    Viewport,
    depth,
};

/// A minimal valid SPIR-V header — magic word plus version.
const SPIRV: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 0, 0];

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;

/// Everything a frame needs, all named by handle rather than by backend type.
struct Frame {
    device: Box<dyn Device>,
    queue: QueueHandle,
    surface: SurfaceHandle,
    swapchain: SwapchainHandle,
    color: ImageHandle,
    color_view: ImageViewHandle,
    depth_image: ImageHandle,
    depth_view: ImageViewHandle,
    draw_args: BufferHandle,
    draw_count: BufferHandle,
    pipeline: GraphicsPipelineHandle,
    geometry: GeometryPath,
}

/// Builds a device and its per-frame resources from a boxed instance.
///
/// Every binding below carries an explicit type annotation on purpose: a
/// backend type escaping through a public signature would have to be written
/// here, and there is nowhere to write one.
fn setup(instance: &dyn Instance) -> Frame {
    let adapters: Vec<AdapterInfo> = instance.adapters();
    assert_eq!(adapters.len(), 1);
    let caps: DeviceCaps = instance
        .adapter_caps(adapters[0].id)
        .expect("a listed adapter describes itself");
    let geometry: GeometryPath = caps.geometry_path();

    // Ask only for what the adapter has; everything else degrades.
    let required = if caps.supports(Features::GPU_DRIVEN) {
        Features::GPU_DRIVEN
    } else {
        Features::COMPUTE
    };
    let device: Box<dyn Device> = instance
        .create_device(&DeviceDesc {
            label: Some("frame device"),
            adapter: adapters[0].id,
            required_features: required,
            optional_features: Features::TIMESTAMP_QUERY | Features::DEBUG_MARKERS,
            compatible_surface: None,
        })
        .expect("the adapter satisfies what we asked for");
    assert_eq!(device.caps().geometry_path(), geometry);
    assert_eq!(device.preferred_geometry_path(), geometry);

    let queue: QueueHandle = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue always exists");

    // SAFETY: `Offscreen` carries no platform pointers, so
    // `create_surface`'s contract — live handles that outlive the surface — is
    // vacuously satisfied.
    let surface: SurfaceHandle =
        unsafe { instance.create_surface(&SurfaceTarget::Offscreen) }.expect("offscreen surface");

    let surface_caps: SurfaceCaps = instance
        .surface_caps(surface, adapters[0].id)
        .expect("surface caps");
    let present_format: Format = surface_caps.preferred_format().expect("a surface format");
    assert!(
        present_format.is_srgb(),
        "the tonemap pass writes display-referred values into an sRGB swapchain"
    );
    let present_mode: PresentMode =
        surface_caps.choose_present_mode(&[PresentMode::Mailbox, PresentMode::Fifo]);

    let swapchain: SwapchainHandle = device
        .create_swapchain(&SwapchainDesc {
            label: Some("main"),
            surface,
            format: present_format,
            extent: (WIDTH, HEIGHT),
            image_count: 2,
            present_mode,
            composite_alpha: surface_caps.composite_alpha[0],
        })
        .expect("swapchain");

    // HDR offscreen target: RGBA16F, as the engine draws.
    let color: ImageHandle = device
        .create_image(&ImageDesc {
            label: Some("hdr"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(WIDTH, HEIGHT),
            format: Format::Rgba16Float,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::SAMPLED,
        })
        .expect("hdr target");
    assert!(Format::Rgba16Float.is_hdr_capable());

    let color_view: ImageViewHandle = device
        .create_image_view(&ImageViewDesc {
            label: Some("hdr view"),
            image: color,
            view_type: ImageViewType::D2,
            format: Format::Rgba16Float,
            range: ImageSubresourceRange::all(Format::Rgba16Float),
        })
        .expect("hdr view");

    let depth_image: ImageHandle = device
        .create_image(&ImageDesc {
            label: Some("depth"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(WIDTH, HEIGHT),
            format: Format::D32Float,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
        })
        .expect("depth target");
    let depth_view: ImageViewHandle = device
        .create_image_view(&ImageViewDesc {
            label: Some("depth view"),
            image: depth_image,
            view_type: ImageViewType::D2,
            format: Format::D32Float,
            range: ImageSubresourceRange::all(Format::D32Float),
        })
        .expect("depth view");

    let draw_args: BufferHandle = device
        .create_buffer(&BufferDesc {
            label: Some("draw args"),
            size: DRAW_ARGS_BUFFER_BYTES,
            usage: BufferUsage::INDIRECT | BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("draw args");
    let draw_count: BufferHandle = device
        .create_buffer(&BufferDesc {
            label: Some("draw count"),
            size: 4,
            usage: BufferUsage::INDIRECT | BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("draw count");

    let module: ShaderModuleHandle = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("opaque"),
            spirv: &SPIRV,
            wgsl: None,
            msl: None,
            dxil: &[],
        })
        .expect("shader module");
    let layout = device
        .create_pipeline_layout(&crcbl_hal::PipelineLayoutDesc {
            label: Some("opaque"),
            bind_group_layouts: &[],
            push_constants: None,
        })
        .expect("pipeline layout");
    let pipeline: GraphicsPipelineHandle = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("opaque"),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vs_main",
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: "fs_main",
            }),
            primitive: PrimitiveState::default(),
            // Reversed-Z by default; the test below checks the compare op that
            // actually reached the backend.
            depth_stencil: Some(DepthStencilState::default()),
            multisample: MultisampleState::default(),
            color_targets: &[ColorTargetState::opaque(Format::Rgba16Float)],
        })
        .expect("graphics pipeline");
    assert_eq!(
        DepthStencilState::default().depth_compare,
        crcbl_hal::CompareOp::Greater
    );

    Frame {
        device,
        queue,
        surface,
        swapchain,
        color,
        color_view,
        depth_image,
        depth_view,
        draw_args,
        draw_count,
        pipeline,
        geometry,
    }
}

/// Records and submits one frame. Identical for both presets except the draw
/// tail, which is exactly the split GPU-driven rendering makes.
fn render(frame: &Frame) {
    let device: &dyn Device = frame.device.as_ref();
    let acquired = device
        .acquire_next_frame(frame.swapchain)
        .expect("acquire never fails on an offscreen swapchain");

    let mut encoder: Box<dyn CommandEncoder> = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("frame"),
        queue: frame.queue,
    });

    encoder.begin_debug_label("frame");
    encoder.clear_buffer(frame.draw_count, 0, 4);
    encoder.pipeline_barrier(&Barriers {
        buffers: &[
            BufferBarrier::new(
                frame.draw_args,
                crcbl_hal::ResourceState::ShaderWrite,
                crcbl_hal::ResourceState::IndirectArgument,
            ),
            BufferBarrier::new(
                frame.draw_count,
                crcbl_hal::ResourceState::TransferDst,
                crcbl_hal::ResourceState::IndirectArgument,
            ),
        ],
        images: &[
            crcbl_hal::ImageBarrier::new(
                frame.color,
                ImageSubresourceRange::all(Format::Rgba16Float),
                crcbl_hal::ResourceState::Undefined,
                crcbl_hal::ResourceState::ColorAttachment,
            ),
            // A fresh image's only legal source state is Undefined, and the pass
            // writes the depth attachment (`read_only: false` pairs with
            // `DepthStencilWrite`), so the reference frame must transition it too —
            // wgpu auto-transitions and the null backend checks handles, not
            // states, and a strict Vulkan backend otherwise records a VUID.
            crcbl_hal::ImageBarrier::new(
                frame.depth_image,
                ImageSubresourceRange::all(Format::D32Float),
                crcbl_hal::ResourceState::Undefined,
                crcbl_hal::ResourceState::DepthStencilWrite,
            ),
        ],
        global: false,
    });

    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("opaque"),
        color_attachments: &[ColorAttachment {
            view: frame.color_view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color([0.0, 0.0, 0.0, 1.0]),
        }],
        depth_stencil_attachment: Some(DepthStencilAttachment {
            read_only: false,
            view: frame.depth_view,
            depth_load: LoadOp::Clear,
            depth_store: StoreOp::Store,
            stencil_load: LoadOp::DontCare,
            stencil_store: StoreOp::Discard,
            clear: ClearValue::default(),
        }),
        render_area: Rect2d::from_size(WIDTH, HEIGHT),
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.set_viewport(&Viewport::from_size(WIDTH, HEIGHT));
    encoder.set_scissor(&Rect2d::from_size(WIDTH, HEIGHT));
    encoder.bind_graphics_pipeline(frame.pipeline);

    // The one place the two presets differ.
    if device.caps().supports(Features::DRAW_INDIRECT_COUNT) {
        encoder.draw_indexed_indirect_count(&DrawIndirectCount {
            args: frame.draw_args,
            args_offset: 0,
            count_buffer: frame.draw_count,
            count_offset: 0,
            max_draw_count: MAX_DRAWS_THAT_FIT,
            stride: DRAW_INDEXED_ARGS_BYTES as u32,
        });
    } else {
        // No GPU-read count: one indirect call per bucket, fixed on the CPU.
        encoder.draw_indexed_indirect(&DrawIndirect {
            args: frame.draw_args,
            offset: 0,
            draw_count: 1,
            stride: DRAW_INDEXED_ARGS_BYTES as u32,
        });
    }

    encoder.end_render_pass();
    encoder.end_debug_label();

    let command_buffer: CommandBufferHandle = encoder.finish().expect("finish");

    // The acquire/present semaphores splice in without a branch — `None`
    // on an implicit-acquire backend simply contributes nothing.
    let waits: Vec<_> = acquired
        .acquire_semaphore
        .into_iter()
        .map(|semaphore| crcbl_hal::SemaphoreWait {
            semaphore,
            value: 0,
        })
        .collect();
    let signals: Vec<_> = acquired
        .present_semaphore
        .into_iter()
        .map(|semaphore| crcbl_hal::SemaphoreSignal {
            semaphore,
            value: 0,
        })
        .collect();
    device
        .submit(
            frame.queue,
            &SubmitInfo {
                command_buffers: &[command_buffer],
                waits: &waits,
                signals: &signals,
            },
        )
        .expect("submit");

    let present_waits: Vec<_> = acquired.present_semaphore.into_iter().collect();
    device
        .present(
            frame.queue,
            &PresentInfo {
                swapchain: frame.swapchain,
                waits: &present_waits,
                present_id: None,
            },
        )
        .expect("present");

    device.destroy_command_buffer(command_buffer);
}

/// The whole point: one frame function, two geometry paths, no `#[cfg]` and no
/// backend type in sight.
#[test]
fn the_same_frame_runs_on_both_geometry_paths_through_trait_objects() {
    for (preset, expected_geometry) in [
        (NullInstance::gpu_driven(), GeometryPath::IndirectCount),
        (NullInstance::portable(), GeometryPath::IndirectPerBatch),
    ] {
        let recorder = Recorder::new();
        let instance: Box<dyn Instance> = Box::new(preset.with_recorder(recorder.clone()));

        let frame = setup(instance.as_ref());
        assert_eq!(frame.geometry, expected_geometry);

        recorder.clear();
        render(&frame);
        recorder.assert_valid();

        let mut expected = vec![
            "BeginDebugLabel",
            "ClearBuffer",
            "Barrier",
            "BeginRenderPass",
            "SetViewport",
            "SetScissor",
            "BindGraphicsPipeline",
        ];
        expected.push(match expected_geometry {
            GeometryPath::IndirectCount => "DrawIndexedIndirectCount",
            _ => "DrawIndexedIndirect",
        });
        expected.extend(["EndRenderPass", "EndDebugLabel"]);
        assert_eq!(
            recorder.command_names(),
            expected,
            "geometry {expected_geometry:?}"
        );
        assert_eq!(recorder.pass_labels(), vec!["opaque".to_string()]);

        // The reference frame has to be valid on a strict backend too: the depth
        // image is fresh (`Undefined`) and the pass writes it (`read_only: false`
        // pairs with `DepthStencilWrite`), so the frame's barrier must transition
        // it. wgpu auto-transitions and the null backend checks handles, not
        // states — this assertion is the only thing that sees a missing depth
        // transition, which is a VUID on a faithful Vulkan backend.
        let barrier_images = recorder
            .commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Barrier { images, .. } => Some(images),
                _ => None,
            })
            .expect("the frame records one barrier");
        assert!(
            barrier_images.iter().any(|barrier| {
                barrier.image == frame.depth_image
                    && barrier.from == crcbl_hal::ResourceState::Undefined
                    && barrier.to == crcbl_hal::ResourceState::DepthStencilWrite
            }),
            "the depth image is transitioned into the pass, not entered in Undefined: {barrier_images:?}"
        );

        // The depth attachment reached the backend cleared to the reversed-Z
        // far plane, not to the conventional-Z 1.0.
        let cleared = recorder
            .commands()
            .into_iter()
            .find_map(|command| match command {
                Command::BeginRenderPass {
                    depth_stencil_attachment: Some(attachment),
                    ..
                } => Some(attachment.clear.depth),
                _ => None,
            })
            .expect("the opaque pass has a depth attachment");
        assert_eq!(cleared, depth::CLEAR);
        assert_eq!(cleared, 0.0);

        // Tearing down releases everything the frame created.
        frame.device.destroy_swapchain(frame.swapchain);
        instance.destroy_surface(frame.surface);
    }
}

/// Generic use still works: the traits are `?Sized`-friendly, so the same
/// function accepts `&dyn Device` and a concrete backend alike.
#[test]
fn the_seam_is_also_usable_generically() {
    fn geometry_of<D: Device + ?Sized>(device: &D) -> GeometryPath {
        device.caps().geometry_path()
    }

    let instance: Box<dyn Instance> = Box::new(NullInstance::gpu_driven());
    let adapters = instance.adapters();
    let device: Box<dyn Device> = instance
        .create_device(&DeviceDesc::for_adapter(adapters[0].id))
        .expect("device");

    // Through the trait object …
    assert_eq!(geometry_of(device.as_ref()), GeometryPath::IndirectCount);
    // … and monomorphised over the boxed type.
    assert_eq!(geometry_of(&*device), GeometryPath::IndirectCount);
}

/// A frame that creates transients and destroys them must leave the backend
/// exactly as it found it. This is the leak assertion the graph's transient
/// pool leans on.
#[test]
fn a_full_setup_and_teardown_leaks_nothing() {
    let recorder = Recorder::new();
    let instance: Box<dyn Instance> =
        Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone()));
    assert_eq!(recorder.total_live_objects(), 0);

    {
        let device: Box<dyn Device> = instance
            .create_device(&DeviceDesc::for_adapter(instance.adapters()[0].id))
            .expect("device");
        let buffer = device
            .create_buffer(&BufferDesc {
                label: Some("scratch"),
                size: 256,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("buffer");
        let image = device
            .create_image(&ImageDesc {
                label: Some("scratch"),
                image_type: ImageType::D2,
                extent: Extent3d::d2(16, 16),
                format: Format::Rgba8Unorm,
                mip_levels: Extent3d::d2(16, 16).full_mip_levels(ImageType::D2),
                samples: 1,
                usage: ImageUsage::SAMPLED | ImageUsage::TRANSFER_DST,
            })
            .expect("image");
        assert_eq!(recorder.live_objects(ObjectKind::Buffer), 1);
        assert_eq!(recorder.live_objects(ObjectKind::Image), 1);

        device.destroy_buffer(buffer);
        device.destroy_image(image);
    }

    assert_eq!(
        recorder.total_live_objects(),
        0,
        "every object created above was destroyed"
    );
}

/// Errors are usable from outside without naming a backend type, and they name
/// the specific gap rather than merely failing.
#[test]
fn errors_cross_the_seam_intact() {
    let instance: Box<dyn Instance> = Box::new(NullInstance::portable());
    let error: HalError = instance
        .create_device(&DeviceDesc::for_adapter(instance.adapters()[0].id))
        .expect_err("the portable preset has no timeline semaphore");
    let text = error.to_string();
    assert!(text.contains("TIMELINE_SEMAPHORE"), "{text}");
    assert!(matches!(error, HalError::UnsupportedFeatures { .. }));
}

/// The `crcbl screenshot` shape, written the way the CLI and the
/// golden-image e2e write it: render, copy to a readable buffer, then
/// **poll with a deadline** rather than block.
///
/// This exact loop is what has to work in a browser, where a blocking read is
/// impossible. Nothing here is native-only, and nothing here names a backend
/// type.
#[test]
fn the_screenshot_readback_path_polls_instead_of_blocking() {
    let recorder = Recorder::new();
    let instance: Box<dyn Instance> =
        Box::new(NullInstance::portable().with_recorder(recorder.clone()));
    let adapters = instance.adapters();
    let device: Box<dyn Device> = instance
        .create_device(&DeviceDesc {
            required_features: Features::COMPUTE,
            ..DeviceDesc::for_adapter(adapters[0].id)
        })
        .expect("the portable preset opens");
    let queue = device.queue(QueueKind::Graphics).expect("queue");

    let pixels = WIDTH as u64 * HEIGHT as u64 * u64::from(Format::Rgba8Unorm.block_size());
    let staging: BufferHandle = device
        .create_buffer(&BufferDesc {
            label: Some("screenshot staging"),
            size: pixels,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("staging buffer");
    let source: ImageHandle = device
        .create_image(&ImageDesc {
            label: Some("screenshot source"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(WIDTH, HEIGHT),
            format: Format::Rgba8Unorm,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
        })
        .expect("source image");

    // Record and submit the copy.
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("screenshot"),
        queue,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[],
        images: &[crcbl_hal::ImageBarrier::new(
            source,
            ImageSubresourceRange::all(Format::Rgba8Unorm),
            crcbl_hal::ResourceState::ColorAttachment,
            crcbl_hal::ResourceState::TransferSrc,
        )],
        global: false,
    });
    encoder.copy_image_to_buffer(&crcbl_hal::BufferImageCopy {
        buffer: staging,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: source,
        image_subresource: crcbl_hal::ImageSubresourceLayers {
            aspect: crcbl_hal::ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: crcbl_hal::Offset3d::default(),
        image_extent: Extent3d::d2(WIDTH, HEIGHT),
    });
    let command_buffer = encoder.finish().expect("finish");
    device
        .submit(queue, &SubmitInfo::new(&[command_buffer]))
        .expect("submit");

    // Make the backend behave like a browser: the map does not resolve on the
    // first poll.
    recorder.set_readback_latency(2);

    let request: ReadbackHandle = device
        .request_readback(&ReadbackDesc {
            label: Some("screenshot"),
            buffer: staging,
            offset: 0,
            size: pixels,
            after: None,
        })
        .expect("request readback");

    // The poll loop. Bounded by an iteration deadline rather than a sleep, per
    // `docs/process.md`'s frame-poll discipline.
    let mut image = vec![0u8; pixels as usize];
    let mut polls = 0;
    let mut state = ReadbackState::Pending;
    while polls < 16 {
        polls += 1;
        state = device
            .poll_readback(request, &mut image)
            .expect("poll readback");
        if state.is_ready() {
            break;
        }
        // A real caller renders the next frame here; the point is that it can.
    }
    assert_eq!(state, ReadbackState::Ready, "readback never completed");
    assert_eq!(polls, 3, "two pending polls, then the ready one");
    assert_eq!(image.len(), pixels as usize);
    assert!(image.iter().all(|byte| *byte == 0));

    device.destroy_readback(request);
    device.destroy_buffer(staging);
    device.destroy_image(source);
    device.destroy_command_buffer(command_buffer);
    assert_eq!(recorder.total_live_objects(), 0, "nothing leaked");
}

/// A device keeps working after the `Instance` that made it is dropped —
/// [`crate::device`]'s rule 1, checked from outside the crate because that is
/// where the `'static` in `Box<dyn Device>` is actually relied upon.
#[test]
fn a_device_outlives_the_instance_that_made_it() {
    let device: Box<dyn Device> = {
        let instance: Box<dyn Instance> = Box::new(NullInstance::gpu_driven());
        let adapters = instance.adapters();
        instance
            .create_device(&DeviceDesc::for_adapter(adapters[0].id))
            .expect("device")
    };
    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("the device is still usable");
    device.destroy_buffer(buffer);
}

// ---------------------------------------------------------------------------
// Polled device creation
// ---------------------------------------------------------------------------

/// The browser's start-up path, with no browser: request a device, get
/// `Pending` for a few frames, then get the device — and it works.
///
/// This is the device-creation twin of the readback poll loop above, and it
/// exists for the same reason: `create_device` blocks, and a `create_device`
/// that a caller could not avoid would be unimplementable on wasm32. A test
/// that only ever called the blocking wrapper would never once execute the
/// `Pending` arm.
#[test]
fn a_device_request_can_take_several_polls_and_still_produce_a_working_device() {
    let recorder = Recorder::new();
    let instance: Box<dyn Instance> =
        Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone()));
    let adapters: Vec<AdapterInfo> = instance.adapters();

    // Make the backend behave like a browser: `requestDevice` does not resolve
    // on the frame it was asked on.
    recorder.set_device_latency(3);

    let mut pending: Box<dyn PendingDevice> = instance
        .request_device(&DeviceDesc::for_adapter(adapters[0].id))
        .expect("the request itself is accepted immediately");
    assert_eq!(pending.backend(), crcbl_hal::BackendKind::Null);

    let mut polls = 0;
    let device: Box<dyn Device> = loop {
        polls += 1;
        assert!(polls < 16, "the request never completed");
        match pending.poll().expect("polling a healthy request") {
            DeviceRequestState::Pending => {}
            DeviceRequestState::Ready(device) => break device,
        }
    };
    assert_eq!(polls, 4, "three Pending polls, then the device");

    // And it is a real device, not a token.
    let buffer: BufferHandle = device
        .create_buffer(&BufferDesc {
            label: Some("from a polled device"),
            size: 256,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("the polled device creates resources");
    device.destroy_buffer(buffer);
    assert_eq!(recorder.live_objects(ObjectKind::Buffer), 0);
}

/// A backend whose creation is instant completes on the **first** poll, which
/// is what `crcbl-vk` does and what the blocking wrapper depends on.
#[test]
fn a_request_with_no_latency_is_ready_at_once() {
    let instance: Box<dyn Instance> = Box::new(NullInstance::portable());
    let adapters: Vec<AdapterInfo> = instance.adapters();
    let mut pending: Box<dyn PendingDevice> = instance
        .request_device(&DeviceDesc {
            label: Some("portable"),
            adapter: adapters[0].id,
            required_features: Features::empty(),
            optional_features: Features::COMPUTE,
            compatible_surface: None,
        })
        .expect("request");
    let state = pending.poll().expect("poll");
    assert!(state.is_ready(), "nothing to wait for, so nothing waits");
    let device: Box<dyn Device> = state.into_device().expect("ready carries the device");
    assert_eq!(
        device.caps().geometry_path(),
        GeometryPath::IndirectPerBatch
    );
}

/// The device leaves the request exactly once. A second poll is a caller bug
/// and says so rather than handing out a second device.
#[test]
fn polling_a_completed_request_is_an_error_not_a_second_device() {
    let instance: Box<dyn Instance> = Box::new(NullInstance::gpu_driven());
    let adapters: Vec<AdapterInfo> = instance.adapters();
    let mut pending: Box<dyn PendingDevice> = instance
        .request_device(&DeviceDesc::for_adapter(adapters[0].id))
        .expect("request");
    assert!(pending.poll().expect("first poll").is_ready());
    let error: HalError = pending.poll().expect_err("the device was already taken");
    assert!(
        matches!(error, HalError::InvalidDescriptor(_)),
        "wrong error: {error}"
    );
}

/// Everything decidable without a driver is decided by `request_device`
/// itself — the seam's contract, and what keeps a caller from discovering a
/// typo'd adapter index N frames later.
#[test]
fn what_can_fail_immediately_does_fail_immediately() {
    let instance: Box<dyn Instance> = Box::new(NullInstance::portable());
    let recorder = Recorder::new();
    let slow: Box<dyn Instance> =
        Box::new(NullInstance::portable().with_recorder(recorder.clone()));
    recorder.set_device_latency(5);

    let unknown = instance.request_device(&DeviceDesc::for_adapter(crcbl_hal::AdapterId(7)));
    assert!(
        matches!(unknown, Err(HalError::NoSuchAdapter(7))),
        "an unknown adapter is not a deferred failure"
    );

    // The portable preset has no timeline semaphore, which the headless
    // default requires,
    // and the latency must not delay *that* answer either.
    let too_much = slow.request_device(&DeviceDesc::for_adapter(slow.adapters()[0].id));
    match too_much {
        Err(HalError::UnsupportedFeatures { missing }) => {
            assert!(missing.contains(Features::TIMELINE_SEMAPHORE));
        }
        other => panic!("a required feature the adapter lacks must be refused up front: {other:?}"),
    }
}

/// The blocking wrapper is still the blocking wrapper: it drains the simulated
/// latency for the caller, so every native call site is unchanged by polling.
#[test]
fn create_device_still_blocks_through_the_latency() {
    let recorder = Recorder::new();
    let instance: Box<dyn Instance> =
        Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone()));
    recorder.set_device_latency(4);
    let device: Box<dyn Device> = instance
        .create_device(&DeviceDesc::for_adapter(instance.adapters()[0].id))
        .expect("the wrapper polls until it is ready");
    assert_eq!(device.caps().geometry_path(), GeometryPath::IndirectCount);
}
