//! Command recording: pass scopes, encoder order and the event stream.

use super::*;

/// Scope violations are recorded, not panicked on, so one run reports every
/// problem in a frame instead of only the first.
#[test]
fn scope_violations_are_recorded() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("queue");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("bad frame"),
        queue,
    });
    // A draw with no render pass open.
    encoder.draw(0..3, 0..1);
    // A dispatch with no compute pass open.
    encoder.dispatch(1, 1, 1);
    // Closing a pass that was never opened.
    encoder.end_render_pass();
    // A pass left open at finish.
    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("cull"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    // A copy inside a pass.
    encoder.clear_buffer(
        crcbl_core::Handle::from_bits(1 << 32).expect("non-zero generation"),
        0,
        4,
    );
    // An unclosed pass is the one violation that is *also* an `Err`: the seam's
    // `finish` doc names it and `crcbl-vk` returns one, because
    // `vkEndCommandBuffer` inside a rendering scope is itself illegal. Every
    // other violation above is recorded and carried past.
    let error = encoder
        .finish()
        .expect_err("a pass left open must fail the finish, not just be recorded");
    assert!(
        error.to_string().contains("still open"),
        "{error}: the error must name the unclosed pass"
    );

    let errors = recorder.validation_errors();
    assert!(
        errors.iter().any(|error| matches!(
            error,
            ValidationError::OutsidePass {
                command: "Draw",
                ..
            }
        )),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|error| matches!(
            error,
            ValidationError::OutsidePass {
                command: "Dispatch",
                ..
            }
        )),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|error| matches!(error, ValidationError::UnopenedPass { .. })),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|error| matches!(
            error,
            ValidationError::InsidePass {
                command: "ClearBuffer"
            }
        )),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|error| matches!(error, ValidationError::UnclosedPass)),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|error| matches!(error, ValidationError::DeadHandle { .. })),
        "a made-up buffer handle must be caught: {errors:?}"
    );
}

/// **An encoder overtaken by a later one records nothing more** — the rule
/// `crcbl-webgpu`'s one implicit-current encoder imposes, reported once per
/// encoder whether it is a command or the finish that arrives late.
#[test]
fn recording_into_an_overtaken_encoder_is_rejected() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("queue");

    let mut early = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("early"),
        queue,
    });
    early.insert_debug_marker("before the later one: fine");
    let mut later = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("later"),
        queue,
    });
    later.insert_debug_marker("the newest: fine");
    let later = later.finish().expect("the newest encoder finishes");
    device.destroy_command_buffer(later);
    recorder.assert_valid();

    early.insert_debug_marker("overtaken");
    early.insert_debug_marker("reported once");
    let early = early.finish().expect("recorded, not refused");
    device.destroy_command_buffer(early);
    assert_eq!(
        recorder.validation_errors(),
        [ValidationError::InterleavedEncoder {
            command: "DebugMarker",
            encoder: Some("early".to_string()),
            newer: Some("later".to_string()),
        }]
    );

    // A finish alone is as late as a command.
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("queue");
    let early = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    let later = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    drop(later);
    let early = early.finish().expect("recorded, not refused");
    device.destroy_command_buffer(early);
    assert_eq!(
        recorder.validation_errors(),
        [ValidationError::InterleavedEncoder {
            command: "Finish",
            encoder: None,
            newer: None,
        }]
    );
}

/// **The rule is per device, and dropping an overtaken encoder is fine**: an
/// encoder on another device does not overtake one, and an encoder abandoned
/// unfinished records nothing for a later one to steal.
#[test]
fn encoders_on_two_devices_or_dropped_ones_do_not_interleave() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let first = open(instance.as_ref());
    let second = open(instance.as_ref());
    let first_queue = first.queue(QueueKind::Graphics).expect("queue");
    let second_queue = second.queue(QueueKind::Graphics).expect("queue");

    let on_first = first.create_command_encoder(&CommandEncoderDesc {
        label: None,
        queue: first_queue,
    });
    let abandoned = first.create_command_encoder(&CommandEncoderDesc {
        label: None,
        queue: first_queue,
    });
    drop(abandoned);
    let mut on_second = second.create_command_encoder(&CommandEncoderDesc {
        label: None,
        queue: second_queue,
    });
    on_second.insert_debug_marker("second device");
    let on_second = on_second.finish().expect("finished");
    second.destroy_command_buffer(on_second);
    let mut newest = first.create_command_encoder(&CommandEncoderDesc {
        label: None,
        queue: first_queue,
    });
    drop(on_first);
    newest.insert_debug_marker("first device, newest");
    let newest = newest.finish().expect("finished");
    first.destroy_command_buffer(newest);
    recorder.assert_valid();
}

#[test]
fn nested_passes_are_rejected() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("queue");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("outer"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("inner"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.end_compute_pass();
    let _ = encoder.finish().expect("finish");

    let errors = recorder.validation_errors();
    assert!(
        errors
            .iter()
            .any(|error| matches!(error, ValidationError::NestedPass { .. })),
        "{errors:?}"
    );
    assert_eq!(
        recorder.pass_labels(),
        vec!["outer".to_string(), "inner".to_string()],
        "both passes are still recorded — the stream is complete even when invalid"
    );
}

/// A frame recorded exactly the way topic 03 describes: cull in compute, then
/// draw indirect with a GPU-side count, then present. This is the shape the
/// render graph's own suite will assert on at P1.
#[test]
fn a_gpu_driven_frame_records_the_expected_stream() {
    /// Bytes the frame's argument buffer holds.
    ///
    /// It is also what bounds the draw's `max_draw_count` below, which is why
    /// the two are derived from one constant rather than written twice:
    /// `max_draw_count` is the ceiling on what the GPU *could* read whatever
    /// the count buffer ends up saying, so every structure it names has to be
    /// inside this. The frame used to name 4096 draws — this figure read as a
    /// count rather than a size — which is twenty times the buffer it reads
    /// from, and every byte of the overrun is somebody else's memory.
    const ARGS_BUFFER_BYTES: u64 = 1 << 12;

    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Graphics).expect("queue");

    // Resources.
    let instances = device
        .create_buffer(&BufferDesc {
            label: Some("instances"),
            size: 1 << 16,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("instances");
    let draw_args = device
        .create_buffer(&BufferDesc {
            label: Some("draw args"),
            size: ARGS_BUFFER_BYTES,
            usage: crate::BufferUsage::INDIRECT | crate::BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("draw args");
    let draw_count = device
        .create_buffer(&BufferDesc {
            label: Some("draw count"),
            size: 4,
            usage: crate::BufferUsage::INDIRECT
                | crate::BufferUsage::STORAGE
                | crate::BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("draw count");
    let indices = device
        .create_buffer(&BufferDesc {
            label: Some("index pool"),
            size: 1 << 16,
            usage: crate::BufferUsage::INDEX,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("indices");

    let color = device
        .create_image(&ImageDesc {
            label: Some("hdr"),
            image_type: ImageType::D2,
            extent: crate::Extent3d::d2(1920, 1080),
            format: Format::Rgba16Float,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::SAMPLED,
        })
        .expect("hdr target");
    let color_view = device
        .create_image_view(&ImageViewDesc {
            label: Some("hdr view"),
            image: color,
            view_type: crate::ImageViewType::D2,
            format: Format::Rgba16Float,
            range: crate::ImageSubresourceRange::all(Format::Rgba16Float),
        })
        .expect("hdr view");
    let depth_image = device
        .create_image(&ImageDesc {
            label: Some("depth"),
            image_type: ImageType::D2,
            extent: crate::Extent3d::d2(1920, 1080),
            format: Format::D32Float,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
        })
        .expect("depth target");
    let depth_view = device
        .create_image_view(&ImageViewDesc {
            label: Some("depth view"),
            image: depth_image,
            view_type: crate::ImageViewType::D2,
            format: Format::D32Float,
            range: crate::ImageSubresourceRange::all(Format::D32Float),
        })
        .expect("depth view");

    // Pipelines.
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("frame"),
            spirv: &SPIRV,
            wgsl: None,
            msl: None,
            dxil: &[],
        })
        .expect("module");
    let set_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("frame set"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::ALL,
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
                count: 1,
                flags: crate::BindingFlags::empty(),
            }],
        })
        .expect("set layout");
    let bind_group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("frame"),
            layout: set_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: crate::BindingResource::whole_buffer(instances),
            }],
            variable_count: None,
        })
        .expect("bind group");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("frame"),
            bind_group_layouts: &[set_layout],
            push_constants: None,
        })
        .expect("pipeline layout");
    let cull = device
        .create_compute_pipeline(&ComputePipelineDesc {
            label: Some("cull"),
            layout: pipeline_layout,
            compute: ShaderEntry {
                module,
                entry_point: "cull_main",
            },
            workgroup_size: [64, 1, 1],
        })
        .expect("cull pipeline");
    let opaque = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("opaque"),
            layout: pipeline_layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vs_main",
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: "fs_main",
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState::default()),
            multisample: MultisampleState::default(),
            color_targets: &[ColorTargetState::opaque(Format::Rgba16Float)],
        })
        .expect("opaque pipeline");

    let timers = device
        .create_query_set(&QuerySetDesc {
            label: Some("pass timers"),
            kind: QueryKind::Timestamp,
            count: 4,
        })
        .expect("timers");

    recorder.clear();

    // The frame itself.
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("frame"),
        queue,
    });
    encoder.reset_query_set(timers, 0..4);
    encoder.clear_buffer(draw_count, 0, 4);
    encoder.pipeline_barrier(&Barriers {
        buffers: &[crate::BufferBarrier::new(
            draw_count,
            ResourceState::TransferDst,
            ResourceState::ShaderReadWrite,
        )],
        images: &[],
        global: false,
    });

    encoder.begin_compute_pass(&ComputePassDesc {
        label: Some("cull"),
        timestamp_writes: Some(crate::PassTimestampWrites {
            set: timers,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        statistics_writes: None,
    });
    encoder.bind_compute_pipeline(cull);
    encoder.bind_group(0, bind_group, &[], pipeline_layout);
    encoder.dispatch(64, 1, 1);
    encoder.end_compute_pass();

    encoder.pipeline_barrier(&Barriers {
        buffers: &[
            crate::BufferBarrier::new(
                draw_args,
                ResourceState::ShaderWrite,
                ResourceState::IndirectArgument,
            ),
            crate::BufferBarrier::new(
                draw_count,
                ResourceState::ShaderReadWrite,
                ResourceState::IndirectArgument,
            ),
        ],
        images: &[crate::ImageBarrier::new(
            color,
            crate::ImageSubresourceRange::all(Format::Rgba16Float),
            ResourceState::Undefined,
            ResourceState::ColorAttachment,
        )],
        global: false,
    });

    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("opaque"),
        color_attachments: &[ColorAttachment {
            view: color_view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color([0.0, 0.0, 0.0, 1.0]),
        }],
        depth_stencil_attachment: Some(crate::DepthStencilAttachment {
            view: depth_view,
            read_only: false,
            depth_load: LoadOp::Clear,
            depth_store: StoreOp::Store,
            stencil_load: LoadOp::DontCare,
            stencil_store: StoreOp::Discard,
            clear: ClearValue::default(),
        }),
        render_area: Rect2d::from_size(1920, 1080),
        timestamp_writes: Some(crate::PassTimestampWrites {
            set: timers,
            beginning_of_pass: 2,
            end_of_pass: 3,
        }),
        statistics_writes: None,
    });
    encoder.set_viewport(&Viewport::from_size(1920, 1080));
    encoder.set_scissor(&Rect2d::from_size(1920, 1080));
    encoder.bind_graphics_pipeline(opaque);
    encoder.bind_group(0, bind_group, &[], pipeline_layout);
    encoder.bind_index_buffer(indices, 0, IndexFormat::Uint32);
    encoder.draw_indexed_indirect_count(&DrawIndirectCount {
        args: draw_args,
        args_offset: 0,
        count_buffer: draw_count,
        count_offset: 0,
        max_draw_count: u32::try_from(ARGS_BUFFER_BYTES / crate::DRAW_INDEXED_ARGS_BYTES)
            .expect("the structures that fit the argument buffer"),
        stride: u32::try_from(crate::DRAW_INDEXED_ARGS_BYTES).expect("five words"),
    });
    encoder.end_render_pass();

    let command_buffer = encoder.finish().expect("finish");
    device
        .submit(queue, &SubmitInfo::new(&[command_buffer]))
        .expect("submit");

    recorder.assert_valid();
    assert_eq!(
        recorder.command_names(),
        vec![
            "ResetQuerySet",
            "ClearBuffer",
            "Barrier",
            "BeginComputePass",
            "BindComputePipeline",
            "BindGroup",
            "Dispatch",
            "EndComputePass",
            "Barrier",
            "BeginRenderPass",
            "SetViewport",
            "SetScissor",
            "BindGraphicsPipeline",
            "BindGroup",
            "BindIndexBuffer",
            "DrawIndexedIndirectCount",
            "EndRenderPass",
        ]
    );
    assert_eq!(
        recorder.pass_labels(),
        vec!["cull".to_string(), "opaque".to_string()],
        "cull runs before the draws that consume its output"
    );

    // The clear value that reached the backend is the reversed-Z far plane.
    let depth_clear = recorder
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
    assert_eq!(depth_clear, depth::CLEAR);
    assert_eq!(depth_clear, 0.0);

    let events = recorder.events();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Submitted { .. })),
        "the submit must appear in the stream"
    );
    let finished_at = events
        .iter()
        .position(|event| matches!(event, Event::Finished { .. }))
        .expect("finish event");
    let submitted_at = events
        .iter()
        .position(|event| matches!(event, Event::Submitted { .. }))
        .expect("submit event");
    assert!(finished_at < submitted_at, "recording precedes submission");
}
