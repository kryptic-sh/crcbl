//! Unit tests for the null backend.
//!
//! The "is the seam usable from outside the crate" property is checked by
//! `tests/seam_from_outside.rs` instead — an in-crate test can reach private
//! items and so cannot prove anything about leakage.

mod bindings;
mod devices;
mod mesh;
mod pipelines;
mod queries;
mod recording;
mod resources;
mod semaphores;
mod swapchain;

use super::*;

use crate::{
    BindGroupLayoutEntry, BindingKind, BindingModel, BufferUsage, ClearValue, ColorAttachment,
    ColorTargetState, DepthStencilState, Extent3d, GeometryPath, ImageAspect,
    ImageSubresourceRange, ImageViewType, LightingPath, LoadOp, MultisampleState, PrimitiveState,
    PushConstantRange, ResourceState, SampleType, SemaphoreSignal, ShaderEntry, StoreOp, depth,
};

/// The SPIR-V magic number, so test modules look like modules.
const SPIRV: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 0, 0];

fn boxed(instance: NullInstance) -> (Recorder, Box<dyn Instance>) {
    let recorder = instance.recorder();
    (recorder, Box::new(instance))
}

/// Opens a device that enables everything the adapter offers.
///
/// `DeviceDesc::for_adapter` alone enables only `GPU_DRIVEN`; optional features
/// must be *asked* for, which is the behaviour a real backend has and the reason
/// this helper spells it out.
fn open(instance: &dyn Instance) -> Box<dyn Device> {
    let adapters = instance.adapters();
    instance
        .create_device(&DeviceDesc {
            optional_features: Features::all(),
            ..DeviceDesc::for_adapter(adapters[0].id)
        })
        .expect("the gpu_driven adapter has compute and a timeline semaphore")
}

// --- object-lifetime contract (see `crate::device`) --------------------------

/// Rule 3: a surface from one instance must not be usable by a device from
/// another. Handle *bits* collide freely — both instances issue slot 0,
/// generation 1 — so this can only be caught by the owner side table, which is
/// exactly the point of the obligation.
#[test]
fn a_surface_from_another_instance_is_a_foreign_object() {
    // One shared recorder, so both instances' objects live in the same pools —
    // the hardest case, and the one a naive "does the handle resolve?" check
    // gets wrong.
    let recorder = Recorder::new();
    let first = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let second = NullInstance::gpu_driven().with_recorder(recorder.clone());

    // SAFETY: an offscreen target holds no platform pointers.
    let foreign = unsafe { second.create_surface(&SurfaceTarget::Offscreen) }.expect("surface");

    let error = first
        .surface_caps(foreign, AdapterId(0))
        .expect_err("the surface belongs to the other instance");
    assert!(
        matches!(
            error,
            HalError::ForeignObject {
                kind: "surface",
                ..
            }
        ),
        "{error:?}"
    );

    let error = first
        .create_device(&DeviceDesc {
            compatible_surface: Some(foreign),
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect_err("foreign compatible_surface");
    assert!(matches!(error, HalError::ForeignObject { .. }), "{error:?}");

    let device = open(&first);
    let error = device
        .create_swapchain(&SwapchainDesc {
            label: None,
            surface: foreign,
            format: Format::Bgra8UnormSrgb,
            extent: (8, 8),
            image_count: 2,
            present_mode: PresentMode::Fifo,
            composite_alpha: CompositeAlpha::Opaque,
        })
        .expect_err("foreign surface");
    assert!(
        matches!(error, SurfaceError::Hal(HalError::ForeignObject { .. })),
        "{error:?}"
    );

    // And destroying it through the wrong instance must be a no-op, not a
    // silent free of someone else's object.
    first.destroy_surface(foreign);
    assert!(
        second.surface_caps(foreign, AdapterId(0)).is_ok(),
        "the owning instance's surface survived the foreign destroy"
    );
    second.destroy_surface(foreign);
}

/// Rule 3, device scope: two devices from the *same* instance still do not
/// share resources.
#[test]
fn a_buffer_from_another_device_is_a_foreign_object() {
    let instance = NullInstance::gpu_driven();
    let first = open(&instance);
    let second = open(&instance);

    let buffer = first
        .create_buffer(&BufferDesc {
            label: Some("first device's"),
            size: 16,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("buffer");

    let error = second
        .write_buffer(buffer, 0, &[0; 4])
        .expect_err("the buffer belongs to the other device");
    assert!(
        matches!(error, HalError::ForeignObject { kind: "buffer", .. }),
        "{error:?}"
    );
    // The owning device is unaffected.
    first.write_buffer(buffer, 0, &[0; 4]).expect("write");

    // Destroying through the wrong device must not free it.
    second.destroy_buffer(buffer);
    first.write_buffer(buffer, 0, &[0; 4]).expect("still alive");
    first.destroy_buffer(buffer);
    assert!(first.write_buffer(buffer, 0, &[0; 4]).is_err());
}

/// A recorded command naming another device's handle is a validation error
/// distinct from a dead one — the fixes differ.
#[test]
fn commands_naming_a_foreign_handle_are_recorded_as_such() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let first = open(instance.as_ref());
    let second = open(instance.as_ref());
    let queue = first.queue(QueueKind::Graphics).expect("queue");

    let foreign = second
        .create_buffer(&BufferDesc {
            label: None,
            size: 16,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");

    let mut encoder = first.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.clear_buffer(foreign, 0, 4);
    let _ = encoder.finish().expect("finish");

    let errors = recorder.validation_errors();
    assert!(
        errors.iter().any(|error| matches!(
            error,
            ValidationError::ForeignHandle {
                command: "ClearBuffer",
                ..
            }
        )),
        "{errors:?}"
    );
    assert!(
        !errors
            .iter()
            .any(|error| matches!(error, ValidationError::DeadHandle { .. })),
        "a live-but-foreign handle is not a dead one: {errors:?}"
    );
}

/// Rule 2: destroying the surface invalidates its *handle* immediately and
/// leaves the swapchain built on it working, which is what
/// `Instance::destroy_surface` promises. The caller owes no teardown order.
///
/// The two halves are asserted separately because they fail for different
/// reasons: a whole frame still goes through the swapchain, while the dead
/// handle refuses to have anything new built on it — an error, never undefined
/// behaviour.
#[test]
fn destroying_a_surface_first_leaves_its_swapchain_working() {
    let instance = NullInstance::gpu_driven();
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

    // The surface handle dies here, mid-life of the swapchain on it.
    instance.destroy_surface(surface);

    // A whole frame still goes through: the backend deferred the real teardown
    // and the swapchain never consults the surface table again.
    let frame = device
        .acquire_next_frame(swapchain)
        .expect("still acquirable");
    device
        .present(
            queue,
            &PresentInfo {
                swapchain,
                waits: frame.present_semaphore.as_slice(),
                present_id: Some(1),
            },
        )
        .expect("still presentable");
    device
        .wait_until_presented(swapchain, 1, Duration::from_secs(30))
        .expect("the frame landed");

    // But nothing new can be built on the dead surface handle.
    let error = device.create_swapchain(&desc).expect_err("dead surface");
    assert!(
        matches!(error, SurfaceError::Hal(HalError::InvalidHandle { .. })),
        "{error:?}"
    );

    device.destroy_swapchain(swapchain);
    let error = device
        .acquire_next_frame(swapchain)
        .expect_err("dead swapchain");
    assert!(
        matches!(error, SurfaceError::Hal(HalError::InvalidHandle { .. })),
        "{error:?}"
    );
}

/// Rule 1: a device keeps working after its instance is dropped. If the null
/// backend held a borrow rather than a shared handle, this would not compile;
/// if it held a raw pointer, it would be a use-after-free.
#[test]
fn a_device_outlives_its_instance() {
    let recorder = Recorder::new();
    let device = {
        let instance: Box<dyn Instance> =
            Box::new(NullInstance::gpu_driven().with_recorder(recorder.clone()));
        let adapters = instance.adapters();
        instance
            .create_device(&DeviceDesc {
                optional_features: Features::all(),
                ..DeviceDesc::for_adapter(adapters[0].id)
            })
            .expect("device")
        // `instance` is dropped here.
    };

    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("after the instance went away"),
            size: 32,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("the device still works");
    device
        .write_buffer(buffer, 0, &[1, 2, 3, 4])
        .expect("write");
    device.destroy_buffer(buffer);
    device.wait_idle().expect("wait idle");
    assert_eq!(recorder.total_live_objects(), 0);
}

// --- readback ---------------------------------------------------------------

#[test]
fn readback_completes_and_yields_the_buffers_bytes() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("culling stats"),
            size: 16,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("readback buffer");

    let request = device
        .request_readback(&ReadbackDesc {
            label: Some("stats"),
            buffer,
            offset: 4,
            size: 8,
            after: None,
        })
        .expect("request");

    let mut out = [0xFFu8; 8];
    assert_eq!(
        device.poll_readback(request, &mut out).expect("poll"),
        ReadbackState::Ready
    );
    assert_eq!(out, [0; 8], "nothing executed, so the bytes are zeros");

    // Polling again is legal and idempotent until the request is destroyed.
    assert_eq!(
        device.poll_readback(request, &mut out).expect("poll"),
        ReadbackState::Ready
    );

    device.destroy_readback(request);
    assert!(
        device.poll_readback(request, &mut out).is_err(),
        "a destroyed readback must not resolve"
    );
    device.destroy_buffer(buffer);
    assert_eq!(recorder.total_live_objects(), 0);
}

/// The property a blocking API could never have: a caller must be able to be
/// told "not yet" and come back next frame. This is what the browser's
/// `mapAsync` does on every readback, so the poll loop has to be exercised.
#[test]
fn a_pending_readback_reports_pending_and_leaves_the_output_untouched() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    recorder.set_readback_latency(3);

    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 4,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("readback buffer");
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset: 0,
            size: 4,
            after: None,
        })
        .expect("request");

    let mut out = [0xAAu8; 4];
    for poll in 0..3 {
        assert_eq!(
            device.poll_readback(request, &mut out).expect("poll"),
            ReadbackState::Pending,
            "poll {poll}"
        );
        assert_eq!(out, [0xAA; 4], "a pending poll must not write the output");
    }
    assert_eq!(
        device.poll_readback(request, &mut out).expect("poll"),
        ReadbackState::Ready
    );
    assert_eq!(out, [0; 4]);

    device.destroy_readback(request);
    device.destroy_buffer(buffer);
}

#[test]
fn readback_validates_its_buffer_memory_range_and_output_length() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);

    // Wrong memory location: WebGPU would reject the MAP_READ usage too.
    let upload = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 8,
            usage: crate::BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("buffer");
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: upload,
            offset: 0,
            size: 8,
            after: None,
        })
        .expect_err("not host-readable");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    let readable = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 8,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("buffer");

    // Out of range.
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readable,
            offset: 4,
            size: 8,
            after: None,
        })
        .expect_err("past the end");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // Output slice must match the requested size exactly.
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readable,
            offset: 0,
            size: 8,
            after: None,
        })
        .expect("request");
    let error = device
        .poll_readback(request, &mut [0; 4])
        .expect_err("wrong output length");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // Destroying the source between request and poll is caught, not read.
    device.destroy_buffer(readable);
    let error = device
        .poll_readback(request, &mut [0; 8])
        .expect_err("source is gone");
    assert!(matches!(error, HalError::InvalidHandle { .. }), "{error:?}");
    device.destroy_readback(request);
}

#[test]
fn a_readback_may_name_an_explicit_completion_point() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("frame"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("semaphore");
    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 4,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("buffer");

    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset: 0,
            size: 4,
            after: Some(SemaphoreWait {
                semaphore,
                value: 3,
            }),
        })
        .expect("request");
    assert_eq!(
        device.poll_readback(request, &mut [0; 4]).expect("poll"),
        ReadbackState::Ready
    );

    // A dead semaphore in `after` is caught at request time.
    device.destroy_semaphore(semaphore);
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset: 0,
            size: 4,
            after: Some(SemaphoreWait {
                semaphore,
                value: 3,
            }),
        })
        .expect_err("dead semaphore");
    assert!(matches!(error, HalError::InvalidHandle { .. }), "{error:?}");

    device.destroy_readback(request);
    device.destroy_buffer(buffer);
}

/// Obligation 3 covers queues too. `submit`, `present` and
/// `create_command_encoder` used to ignore the queue argument entirely, so
/// another device's handle — synthesised from the kind index alone, and
/// therefore *identical* — submitted happily.
#[test]
fn a_queue_from_another_device_is_foreign() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let first = open(instance.as_ref());
    let second = open(instance.as_ref());

    let mine = first.queue(QueueKind::Graphics).expect("queue");
    let theirs = second.queue(QueueKind::Graphics).expect("queue");
    assert_ne!(
        mine, theirs,
        "two devices must not synthesise the same queue handle"
    );

    let error = first
        .submit(theirs, &SubmitInfo::new(&[]))
        .expect_err("that queue belongs to the other device");
    assert!(
        matches!(error, HalError::ForeignObject { kind: "queue", .. }),
        "{error:?}"
    );

    // An encoder created against a foreign queue reports it at `finish`, where
    // there is an error path — `create_command_encoder` has none.
    let encoder = first.create_command_encoder(&CommandEncoderDesc {
        label: None,
        queue: theirs,
    });
    let error = encoder.finish().expect_err("foreign queue");
    assert!(
        matches!(error, HalError::ForeignObject { kind: "queue", .. }),
        "{error:?}"
    );

    // The device's own queue still works.
    first.submit(mine, &SubmitInfo::new(&[])).expect("submit");
    let _ = recorder;
}

/// A rejected poll must not consume one of the simulated latency's polls: the
/// caller would otherwise observe a shorter latency than it configured, which
/// makes the latency it is being tested against a lie.
#[test]
fn a_rejected_poll_does_not_advance_the_simulated_readback() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    recorder.set_readback_latency(2);

    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 8,
            usage: crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("buffer");
    let readback = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer,
            offset: 0,
            size: 8,
            after: None,
        })
        .expect("readback");

    // Three polls with the wrong slice length. Each must be rejected and change
    // nothing.
    let mut wrong = [0u8; 4];
    for _ in 0..3 {
        let error = device
            .poll_readback(readback, &mut wrong)
            .expect_err("the slice is the wrong length");
        assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    }

    let mut right = [0u8; 8];
    for poll in 0..2 {
        assert_eq!(
            device.poll_readback(readback, &mut right).expect("poll"),
            ReadbackState::Pending,
            "poll {poll} must still be pending: the configured latency is 2"
        );
    }
    assert_eq!(
        device.poll_readback(readback, &mut right).expect("poll"),
        ReadbackState::Ready
    );
}

/// A device that arrived through the polled path is the same device the
/// blocking wrapper would have produced, ownership stamping included: a buffer
/// from one is foreign to the other.
#[test]
fn a_polled_device_stamps_its_own_ownership_like_any_other() {
    let (_recorder, instance) = boxed(NullInstance::gpu_driven());
    let adapter = instance.adapters()[0].id;

    let mut request = instance
        .request_device(&DeviceDesc::for_adapter(adapter))
        .expect("request");
    let polled = request
        .poll()
        .expect("poll")
        .into_device()
        .expect("ready on the first poll");
    let blocking = instance
        .create_device(&DeviceDesc::for_adapter(adapter))
        .expect("the blocking wrapper");

    let buffer = polled
        .create_buffer(&BufferDesc {
            label: Some("polled device's buffer"),
            size: 64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("create");
    let error = blocking
        .write_buffer(buffer, 0, &[0u8; 4])
        .expect_err("another device's buffer is foreign");
    assert!(matches!(error, HalError::ForeignObject { .. }), "{error:?}");
    polled.destroy_buffer(buffer);
}

/// **A mesh dispatch's arguments are stepped by the same rules a draw's are.**
///
/// `plan_mesh_indirect` had been on the seam with no caller since the argument
/// rules moved there: `draw_mesh_tasks_indirect` recorded whatever offset,
/// stride and count it was handed. The structure is three words rather than a
/// draw's four or five, and every other rule is the same one, because they are
/// all rules about stepping an array of structures in a buffer.
///
/// **What turns it red.** Dropping the call — the first refusal. Measuring the
/// arguments against a draw structure rather than a mesh one — the third, where
/// a stride of twelve is one whole mesh structure and less than a draw's
/// sixteen. The accepting arm is what stops the refusals going vacuous.
#[test]
fn a_mesh_dispatch_is_held_to_the_seams_argument_rules() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
    let args = device
        .create_buffer(&BufferDesc {
            label: Some("mesh dispatch args"),
            size: 64,
            usage: BufferUsage::INDIRECT | BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    let pass = RenderPassDesc {
        label: Some("mesh indirect"),
        color_attachments: &[],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(16, 16),
        timestamp_writes: None,
        statistics_writes: None,
    };
    let record = |draw: DrawIndirect| {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.begin_render_pass(&pass);
        encoder.draw_mesh_tasks_indirect(&draw);
        encoder.end_render_pass();
        encoder.finish()
    };
    let stride = u32::try_from(crate::MESH_DISPATCH_ARGS_BYTES).expect("three words fit a u32");

    recorder.clear();
    // Two tightly packed structures from an aligned offset: the last byte read
    // is 4 + 12 + 12 = 28, inside 64.
    record(DrawIndirect {
        args,
        offset: 4,
        draw_count: 2,
        stride,
    })
    .expect("a mesh dispatch inside its buffer obeys the seam's rules");

    for (draw, what) in [
        (
            DrawIndirect {
                args,
                offset: 2,
                draw_count: 1,
                stride: 0,
            },
            "an offset that is not a multiple of four",
        ),
        (
            DrawIndirect {
                args,
                offset: 0,
                draw_count: 2,
                stride: stride - 4,
            },
            "a stride below one three-word structure",
        ),
        (
            DrawIndirect {
                args,
                offset: 56,
                draw_count: 1,
                stride: 0,
            },
            "one structure that starts eight bytes from the end",
        ),
    ] {
        let error = record(draw).expect_err(&format!(
            "{what} must fail the finish with an InvalidDescriptor"
        ));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }
}

/// **An indirect draw is held to the seam's argument rules, all three of them,
/// with no device in the room.**
///
/// [`crate::indirect`] states them once — a four-byte-aligned offset, a stride
/// no smaller than one argument structure, and structures that fit inside the
/// buffer — and this backend is the only one that can answer all three in a
/// unit test: it recorded the buffer's size when it created it, where
/// `crcbl-vk` needs a device and `crcbl-webgpu`'s encoder cannot reach a length
/// at all. None of the three is a mistake an API reports: a misaligned indirect
/// offset is `VUID-vkCmdDrawIndirect-offset-02710`, which has no error code —
/// the driver reads the arguments from the wrong bytes and draws something else.
///
/// **The legal draws are half the test.** A check that refused every indirect
/// draw would satisfy the refusals below and break every frame in the
/// workspace, so the accepting side runs first: a multi-draw at a padded
/// stride and a one-draw caller's `stride: 0`, which the seam accepts because
/// a single draw never strides.
///
/// **What turns it red.** Dropping the check from `draw_indirect` or
/// `draw_indexed_indirect` turns its refusals green; using
/// [`structure_bytes`](crate::structure_bytes)`(false)` for the indexed form
/// accepts a 16-byte stride that skips a word of every structure after the
/// first; measuring the buffer by its recorded `bytes` rather than its `size`
/// refuses the legal draws too, because a device-local buffer keeps no
/// contents.
#[test]
fn an_indirect_draw_is_held_to_the_seams_argument_rules() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
    let args = device
        .create_buffer(&BufferDesc {
            label: Some("draw args"),
            size: 64,
            usage: BufferUsage::INDIRECT | BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    // Attachment-less: this test is about the arguments, and a pass with no
    // views to resolve keeps the recorded stream to the draws themselves.
    let pass = RenderPassDesc {
        label: Some("indirect"),
        color_attachments: &[],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(16, 16),
        timestamp_writes: None,
        statistics_writes: None,
    };

    recorder.clear();
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_render_pass(&pass);
    // Two structures 32 bytes apart from offset 4: a padded stride, which is
    // what `Capability::IndirectArgumentPaddedStride` promises is honoured
    // rather than tightened. Last byte read is 4 + 32 + 16 = 52, inside 64.
    encoder.draw_indirect(&DrawIndirect {
        args,
        offset: 4,
        draw_count: 2,
        stride: 32,
    });
    // One draw never strides, so `stride: 0` is legal and never told to an API.
    encoder.draw_indexed_indirect(&DrawIndirect {
        args,
        offset: 0,
        draw_count: 1,
        stride: 0,
    });
    encoder.end_render_pass();
    encoder.finish().expect("both draws obey the seam's rules");
    recorder.assert_valid();
    assert_eq!(
        recorder.command_names(),
        vec![
            "BeginRenderPass",
            "DrawIndirect",
            "DrawIndexedIndirect",
            "EndRenderPass",
        ]
    );

    // One encoder per refusal: the first hard failure is the one `finish`
    // reports, so a second on the same encoder would be masked.
    for (what, command, indexed, draw) in [
        (
            "an offset that is not a multiple of four",
            "DrawIndirect",
            false,
            DrawIndirect {
                args,
                offset: 2,
                draw_count: 1,
                stride: 16,
            },
        ),
        (
            "a stride below one 16-byte structure",
            "DrawIndirect",
            false,
            DrawIndirect {
                args,
                offset: 0,
                draw_count: 2,
                stride: 12,
            },
        ),
        (
            "a stride below one 20-byte indexed structure",
            "DrawIndexedIndirect",
            true,
            DrawIndirect {
                args,
                offset: 0,
                draw_count: 2,
                stride: 16,
            },
        ),
        (
            "two structures 32 bytes apart from offset 32 of a 64-byte buffer",
            "DrawIndirect",
            false,
            DrawIndirect {
                args,
                offset: 32,
                draw_count: 2,
                stride: 32,
            },
        ),
    ] {
        recorder.clear();
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.begin_render_pass(&pass);
        if indexed {
            encoder.draw_indexed_indirect(&draw);
        } else {
            encoder.draw_indirect(&draw);
        }
        encoder.end_render_pass();

        let Err(HalError::InvalidDescriptor(reported)) = encoder.finish() else {
            panic!("{what} must fail the finish with an InvalidDescriptor");
        };
        let errors = recorder.validation_errors();
        let Some(ValidationError::InvalidIndirectArguments {
            command: recorded_command,
            message,
        }) = errors
            .iter()
            .find(|error| matches!(error, ValidationError::InvalidIndirectArguments { .. }))
        else {
            panic!("{what} must be recorded as well as reported: {errors:?}");
        };
        assert_eq!(*recorded_command, command, "{what}");
        assert_eq!(
            *message, reported,
            "{what}: `finish` reports the seam's own message, unchanged"
        );
        // A `finish` that fails publishes no stream at all — it returns before
        // the commands reach the recorder — so the refusal above is the whole
        // of what a test can read back, which is why it is recorded and not
        // only returned.
        assert!(
            recorder.command_names().is_empty(),
            "{what}: a failed finish commits nothing"
        );
    }

    device.destroy_buffer(args);
}

/// **A count-limited draw is held to the seam's rules too — the argument array
/// its plain form already had, and the count word's own offset and bound.**
///
/// [`crate::indirect::plan_count_structures`] states them, and this backend is
/// again the only one that can answer every one without a device: `crcbl-vk`
/// needs a live device to measure either buffer and `crcbl-webgpu` refuses the
/// call outright, WebGPU having no count-buffer draw. None of these is a
/// mistake an API reports: `vkCmdDrawIndirectCount` states `countBufferOffset`'s
/// alignment and range as valid-usage conditions with no error code behind them,
/// so a count word past the end of its buffer means the driver fetches a draw
/// count out of whatever is there and issues that many draws.
///
/// **The legal draws are half the test.** `crcbl-render`'s `EmitTail::Count`
/// path records one of these per bucket every frame, so a check that refused
/// them all would satisfy every refusal below and break the engine. The
/// accepting side runs first, and it includes the case that would go red if the
/// buffers were measured by their recorded `bytes` rather than their `size`:
/// both are device-local, so `bytes` is empty and every count-limited draw
/// would be refused.
///
/// **What turns it red.** Dropping the check from `draw_indirect_count` or
/// `draw_indexed_indirect_count` turns its refusals green; measuring the
/// *argument* buffer where the *count* buffer belongs accepts the count word
/// hanging off the end of the smaller one; using
/// [`structure_bytes`](crate::structure_bytes)`(false)` for the indexed form
/// accepts a 16-byte stride that skips a word of every structure after the
/// first.
#[test]
fn a_count_limited_draw_is_held_to_the_seams_argument_rules() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
    let indirect_buffer = |label, size| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size,
                usage: BufferUsage::INDIRECT | BufferUsage::STORAGE,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("buffer")
    };
    let args = indirect_buffer("count draw args", 64);
    // Two `u32` counts, so an offset of 4 is the last one that fits.
    let counts = indirect_buffer("count draw counts", 8);
    let pass = RenderPassDesc {
        label: Some("indirect count"),
        color_attachments: &[],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(16, 16),
        timestamp_writes: None,
        statistics_writes: None,
    };

    recorder.clear();
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_render_pass(&pass);
    // Two structures 32 bytes apart from offset 0 — a padded stride — with the
    // count at the last offset its 8-byte buffer has room for. Last argument
    // byte read is 32 + 16 = 48, inside 64.
    encoder.draw_indirect_count(&DrawIndirectCount {
        args,
        args_offset: 0,
        count_buffer: counts,
        count_offset: 4,
        max_draw_count: 2,
        stride: 32,
    });
    // Up to one draw never strides, so `stride: 0` is legal here for the reason
    // it is legal in the plain form.
    encoder.draw_indexed_indirect_count(&DrawIndirectCount {
        args,
        args_offset: 44,
        count_buffer: counts,
        count_offset: 0,
        max_draw_count: 1,
        stride: 0,
    });
    encoder.end_render_pass();
    encoder.finish().expect("both draws obey the seam's rules");
    recorder.assert_valid();
    assert_eq!(
        recorder.command_names(),
        vec![
            "BeginRenderPass",
            "DrawIndirectCount",
            "DrawIndexedIndirectCount",
            "EndRenderPass",
        ]
    );

    // One encoder per refusal: the first hard failure is the one `finish`
    // reports, so a second on the same encoder would be masked.
    for (what, command, indexed, draw) in [
        (
            "a count offset that is not a multiple of four",
            "DrawIndirectCount",
            false,
            DrawIndirectCount {
                args,
                args_offset: 0,
                count_buffer: counts,
                count_offset: 2,
                max_draw_count: 1,
                stride: 16,
            },
        ),
        (
            "a count word whose last byte is past its 8-byte buffer",
            "DrawIndirectCount",
            false,
            DrawIndirectCount {
                args,
                args_offset: 0,
                count_buffer: counts,
                count_offset: 8,
                max_draw_count: 1,
                stride: 16,
            },
        ),
        (
            "an argument offset that is not a multiple of four",
            "DrawIndirectCount",
            false,
            DrawIndirectCount {
                args,
                args_offset: 2,
                count_buffer: counts,
                count_offset: 0,
                max_draw_count: 1,
                stride: 16,
            },
        ),
        (
            "a stride below one 20-byte indexed structure",
            "DrawIndexedIndirectCount",
            true,
            DrawIndirectCount {
                args,
                args_offset: 0,
                count_buffer: counts,
                count_offset: 0,
                max_draw_count: 2,
                stride: 16,
            },
        ),
        (
            "two structures 32 bytes apart from offset 32 of a 64-byte buffer",
            "DrawIndirectCount",
            false,
            DrawIndirectCount {
                args,
                args_offset: 32,
                count_buffer: counts,
                count_offset: 0,
                max_draw_count: 2,
                stride: 32,
            },
        ),
    ] {
        recorder.clear();
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.begin_render_pass(&pass);
        if indexed {
            encoder.draw_indexed_indirect_count(&draw);
        } else {
            encoder.draw_indirect_count(&draw);
        }
        encoder.end_render_pass();

        let Err(HalError::InvalidDescriptor(reported)) = encoder.finish() else {
            panic!("{what} must fail the finish with an InvalidDescriptor");
        };
        let errors = recorder.validation_errors();
        let Some(ValidationError::InvalidIndirectArguments {
            command: recorded_command,
            message,
        }) = errors
            .iter()
            .find(|error| matches!(error, ValidationError::InvalidIndirectArguments { .. }))
        else {
            panic!("{what} must be recorded as well as reported: {errors:?}");
        };
        assert_eq!(*recorded_command, command, "{what}");
        assert_eq!(
            *message, reported,
            "{what}: `finish` reports the seam's own message, unchanged"
        );
        assert!(
            recorder.command_names().is_empty(),
            "{what}: a failed finish commits nothing"
        );
    }

    device.destroy_buffer(args);
    device.destroy_buffer(counts);
}
