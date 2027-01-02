//! Which error the device entry points answer with.

use super::*;

/// **The entry points that crossed over must never answer `Unsupported`
/// again.**
///
/// This is the half that rots. The test above asserts that what this backend
/// refuses still refuses; without its inverse, an entry point that was
/// implemented and then *regressed* to a refusal — a merge that reverted a
/// match arm, a refactor that reinstated a stub — would go on passing all
/// of these tests. `crcbl-mtl` added this after exactly that happened.
///
/// Each call below is given deliberately bad arguments, because the claim is
/// not that they succeed: it is that they now *diagnose*. A stale handle is
/// [`HalError::InvalidHandle`], a descriptor D3D12 cannot express is
/// [`HalError::InvalidDescriptor`], an artifact it cannot use is
/// [`HalError::ShaderCompilation`] — and none of them is
/// [`HalError::Unsupported`].
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn the_entry_points_that_landed_never_answer_unsupported_again() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    let landed: Vec<(&str, HalError)> = vec![
        (
            "shader modules",
            device
                .create_shader_module(&ShaderModuleDesc {
                    label: Some("nothing.slang"),
                    ..ShaderModuleDesc::default()
                })
                .expect_err("a descriptor with no artifact is not a shader"),
        ),
        (
            "bind group layouts",
            device
                .create_bind_group_layout(&BindGroupLayoutDesc {
                    label: None,
                    entries: &[BindGroupLayoutEntry {
                        binding: 0,
                        visibility: ShaderStages::ALL,
                        kind: BindingKind::UniformBuffer { dynamic: true },
                        // A dynamic binding is one root descriptor, so an
                        // array of them has nothing to offset per element.
                        count: 4,
                        flags: BindingFlags::empty(),
                    }],
                })
                .expect_err("a root descriptor is not an array"),
        ),
        (
            "pipeline layouts",
            device
                .create_pipeline_layout(&PipelineLayoutDesc {
                    label: None,
                    bind_group_layouts: &[unissued()],
                    push_constants: None,
                })
                .expect_err("that bind group layout was never issued"),
        ),
        (
            "bind groups",
            device
                .create_bind_group(&BindGroupDesc {
                    label: None,
                    layout: unissued(),
                    entries: &[],
                    variable_count: None,
                })
                .expect_err("that bind group layout was never issued"),
        ),
        (
            "bind group updates",
            device
                .update_bind_group(
                    unissued(),
                    &[BindGroupEntry {
                        binding: 0,
                        array_index: 0,
                        resource: BindingResource::Sampler(unissued()),
                    }],
                )
                .expect_err("that sampler was never issued"),
        ),
        (
            "graphics pipelines",
            device
                .create_graphics_pipeline(&GraphicsPipelineDesc {
                    label: None,
                    layout: unissued(),
                    vertex: ShaderEntry {
                        module: unissued(),
                        entry_point: "vertexMain",
                    },
                    fragment: None,
                    primitive: PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: MultisampleState::default(),
                    color_targets: &[],
                })
                .expect_err("that pipeline layout was never issued"),
        ),
        (
            // The last `Device` call to arrive, and the one whose regression
            // this list would otherwise not catch: a `create_mesh_pipeline`
            // reverted to a refusal answers `Unsupported` for a descriptor
            // that is merely wrong, which is what every entry here rules out.
            "mesh pipelines",
            device
                .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
                    label: None,
                    layout: unissued(),
                    task: None,
                    task_workgroup_size: [1, 1, 1],
                    mesh: ShaderEntry {
                        module: unissued(),
                        entry_point: "meshMain",
                    },
                    mesh_workgroup_size: [1, 1, 1],
                    fragment: None,
                    primitive: PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: MultisampleState::default(),
                    color_targets: &[],
                })
                .expect_err("that pipeline layout was never issued"),
        ),
        (
            "compute pipelines",
            device
                .create_compute_pipeline(&ComputePipelineDesc {
                    label: None,
                    layout: unissued(),
                    compute: ShaderEntry {
                        module: unissued(),
                        entry_point: "computeMain",
                    },
                    workgroup_size: [crcbl_shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
                })
                .expect_err("that pipeline layout was never issued"),
        ),
        (
            "semaphore waits",
            device
                .wait_semaphores(
                    &[SemaphoreWait {
                        semaphore: unissued(),
                        value: 1,
                    }],
                    0,
                )
                .expect_err("that semaphore was never issued"),
        ),
        (
            "query sets",
            device
                .create_query_set(&QuerySetDesc {
                    label: None,
                    kind: QueryKind::Timestamp,
                    count: 0,
                })
                .expect_err("a set of no queries is not a query heap"),
        ),
        (
            "query reads",
            device
                .query_results(unissued(), 0, &mut [0u64; 1])
                .expect_err("that query set was never issued"),
        ),
    ];
    assert!(!landed.is_empty(), "nothing to check");
    for (what, error) in &landed {
        assert!(
            !matches!(error, HalError::Unsupported { .. }),
            "{what} answered Unsupported, so the slice regressed to a refusal: {error:?}"
        );
    }

    type Landed = (&'static str, fn(&mut dyn CommandEncoder));
    let recording: &[Landed] = &[
        ("graphics pipelines", |encoder| {
            encoder.bind_graphics_pipeline(unissued());
        }),
        ("bind groups", |encoder| {
            encoder.bind_group(0, unissued(), &[], unissued());
        }),
        ("push constants", |encoder| {
            encoder.push_constants(ShaderStages::ALL, 0, &[0u8; 4], unissued());
        }),
        ("draws", |encoder| encoder.draw(0..3, 0..1)),
        // Both mesh draws, because they are two entry points and either
        // could regress to a refusal on its own. Each refuses here for the
        // reason the plain draw above does — no pipeline is bound — which is
        // an `InvalidDescriptor` and not an `Unsupported`.
        ("mesh draws", |encoder| encoder.draw_mesh_tasks(1, 1, 1)),
        ("indirect mesh draws", |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args: unissued(),
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        }),
        // The buffer clear, and the one this list would otherwise not catch
        // regressing: a `clear_buffer` reverted to a refusal would answer
        // `Unsupported` for a handle that is merely dead. **This backend
        // now refuses no command at all** — the non-zero fill was the last
        // one it chose, and it went when the seam dropped the value, so the
        // test that held the refusals has no subject left and is gone.
        ("buffer clears", |encoder| {
            encoder.clear_buffer(unissued(), 0, 4);
        }),
        ("image-to-image copies", |encoder| {
            let layers = ImageSubresourceLayers {
                aspect: ImageAspect::COLOR,
                mip: 0,
                base_layer: 0,
                layer_count: 1,
            };
            encoder.copy_image_to_image(&ImageCopy {
                src: unissued(),
                src_subresource: layers,
                src_offset: Offset3d::default(),
                dst: unissued(),
                dst_subresource: layers,
                dst_offset: Offset3d::default(),
                extent: Extent3d::d2(1, 1),
            });
        }),
        // Each opens the pass first, because the scope is what decides the
        // bind point and a compute command outside one is a descriptor
        // error rather than a handle one — which would pass this test
        // without ever reaching the code it is about.
        ("compute pipelines", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.bind_compute_pipeline(unissued());
        }),
        ("dispatches", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.dispatch(1, 1, 1);
        }),
        ("indirect dispatches", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.dispatch_indirect(unissued(), 0);
        }),
        // All three query verbs, because `reset_query_set` records no
        // command at all: it must still resolve the handle, or the seam
        // suite's "reset it through a submitted command buffer" check would
        // pass against a set this device never issued.
        ("query resets", |encoder| {
            encoder.reset_query_set(unissued(), 0..1);
        }),
        ("pass timestamps", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: Some(crcbl_hal::PassTimestampWrites {
                    set: unissued(),
                    beginning_of_pass: 0,
                    end_of_pass: 1,
                }),
                statistics_writes: None,
            });
            encoder.end_compute_pass();
        }),
        ("query resolves", |encoder| {
            encoder.resolve_query_set(unissued(), 0..1, unissued(), 0);
        }),
    ];
    assert!(!recording.is_empty(), "nothing to check");
    for (what, record) in recording {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully against handles nothing issued");
        };
        assert!(
            !matches!(error, HalError::Unsupported { .. }),
            "{what} answered Unsupported, so the slice regressed to a refusal: {error:?}"
        );
    }
}

/// **A handle that cannot resolve is not the same answer as work that has
/// not landed**, and these are the two entry points that say so.
///
/// The crate docs draw the line: `Unsupported` for a call this backend has
/// not written, and [`HalError::InvalidHandle`] for anything it can genuinely
/// diagnose. `query_results` and `semaphore_value` are on the far side of it
/// — they take a handle nothing issued, so "you handed me something that
/// never resolved" is both true and more useful than "queries are not here".
///
/// Asserted beside `create_pipeline_layout`, which refuses the other way,
/// because the claim is about the difference: a backend that answered
/// `Unsupported` everywhere would pass either assertion alone.
/// `create_semaphore` and `create_query_set` both used to stand on the
/// `Unsupported` side and now *succeed*, so they are here as the third
/// answer — calls that landed, checked here so the pair above cannot quietly
/// become a rule about one call each.
///
/// **The `Unsupported` half of that contrast is no longer a `Device` call.**
/// `create_mesh_pipeline` was the last one and mesh shading took it: it now
/// resolves its descriptor, so it is asserted below as a *handle* diagnosis
/// like the two above. What still answers `Unsupported` is the encoder's
/// buffer fill with a **non-zero** value — the zero fill lands — and
/// [`the_commands_this_backend_refuses_still_refuse_and_name_themselves`]
/// is where that is checked.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_query_set_and_a_semaphore_handle_refuse_as_unresolvable_not_as_unimplemented() {
    let (_instance, device) = open_device();

    // Poisoned, so "left untouched" is distinguishable from "written with
    // the zeros a timestamp-less device is allowed to report".
    let mut results = [u64::MAX; 2];
    let error = device
        .query_results(unissued(), 0, &mut results)
        .expect_err("no query set was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "query set"),
        "{error:?}"
    );
    assert_eq!(
        results,
        [u64::MAX; 2],
        "a refused query wrote results anyway: {results:?}"
    );

    let error = device
        .semaphore_value(unissued())
        .expect_err("no semaphore was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );

    // **This block used to assert the opposite, and mesh shading is why it
    // changed.** It read `create_mesh_pipeline` as the unarrived side
    // of the contrast — `Unsupported` rather than blaming the caller's
    // handle — and said in as many words that "a backend that resolved them
    // first would answer `InvalidHandle` and fail this". That is now the
    // correct answer rather than a failure: the call packs a real pipeline
    // state stream, so it diagnoses its descriptor, and the layout is the
    // first handle it resolves. Asserting the kind rather than only the
    // variant is what keeps this a statement about *which* handle was looked
    // at first, so a reordering has to be a deliberate edit here.
    let error = device
        .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
            label: None,
            layout: unissued(),
            task: None,
            task_workgroup_size: [1, 1, 1],
            mesh: ShaderEntry {
                module: unissued(),
                entry_point: "meshMain",
            },
            mesh_workgroup_size: [1, 1, 1],
            fragment: None,
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
        .expect_err("every handle in that descriptor was unissued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "pipeline layout"),
        "{error:?}"
    );

    // The `Unsupported` side of the contrast still exists — the binary
    // semaphore's CPU-side calls, which
    // `a_cpu_wait_times_out_as_ok_false_and_a_binary_semaphore_has_no_cpu_side`
    // asserts by name — and this comment is the pointer that stops the pair
    // being read as "this backend answers `InvalidHandle` to everything".

    // And the third answer, on the two calls that used to be on the
    // `Unsupported` side: they create the object, and the handle dies with
    // it rather than resolving to whatever takes its slot next.
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("unresolvable-handle probe"),
            kind: QueryKind::Timestamp,
            count: 1,
        })
        .expect("every D3D12 device creates timestamp query heaps");
    device.destroy_query_set(set);
    let error = device
        .query_results(set, 0, &mut results)
        .expect_err("that query set was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "query set"),
        "{error:?}"
    );

    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("unresolvable-handle probe"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("every D3D12 device creates fences");
    device.destroy_semaphore(semaphore);
    // And the handle is dead afterwards rather than resolving to whatever
    // takes its slot next, which is the whole of what `destroy` means here.
    let error = device
        .semaphore_value(semaphore)
        .expect_err("that semaphore was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );

    // **The three entry points that now take a semaphore they cannot get.**
    // `submit` and `request_readback` both work, so neither may answer
    // `Unsupported` — the caller handed over a handle, and no device issued
    // it. Answering "semaphores are not here" would send a reader
    // looking for a missing feature instead of a dead handle.
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let wait = SemaphoreWait {
        semaphore: unissued(),
        value: 1,
    };
    let error = device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[wait],
                signals: &[],
            },
        )
        .expect_err("no semaphore was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );
    let error = device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[SemaphoreSignal {
                    semaphore: unissued(),
                    value: 1,
                }],
            },
        )
        .expect_err("no semaphore was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );
    let readback = device
        .create_buffer(&buffer(TARGET_BYTES as u64, MemoryLocation::HostReadback))
        .expect("a readback buffer");
    let error = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 4,
            after: Some(wait),
        })
        .expect_err("ReadbackDesc::after names a semaphore nothing issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "semaphore"),
        "{error:?}"
    );

    // A readback handle nothing issued is unresolvable too, and the poll
    // must leave the output alone rather than write the zeros a caller would
    // read as data.
    let mut poisoned = [POISON; 4];
    let error = device
        .poll_readback(unissued(), &mut poisoned)
        .expect_err("no readback was ever issued");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "readback"),
        "{error:?}"
    );
    assert_eq!(poisoned, [POISON; 4], "a refused poll wrote to the output");
    device.destroy_buffer(readback);
}

/// **Each constructor asks `crate::grant`, before it resolves a handle.** The
/// checks themselves are unit-tested there on any host; this holds the call
/// sites. Every handle below is unissued, so a pipeline constructor that
/// skipped its check would answer `InvalidHandle` instead; a sampler or query
/// set, which takes no handle, would be made or refused some other way.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_device_refuses_what_it_was_not_granted() {
    let graphics = |device: &Dx12Device, primitive| {
        device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: None,
            layout: unissued(),
            vertex: ShaderEntry {
                module: unissued(),
                entry_point: "vertexMain",
            },
            fragment: None,
            primitive,
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
    };
    let mesh = |device: &Dx12Device, task, primitive| {
        device.create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
            label: None,
            layout: unissued(),
            task,
            task_workgroup_size: [1, 1, 1],
            mesh: ShaderEntry {
                module: unissued(),
                entry_point: "meshMain",
            },
            mesh_workgroup_size: [1, 1, 1],
            fragment: None,
            primitive,
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
    };
    let lines = PrimitiveState {
        polygon_mode: crcbl_hal::PolygonMode::Line,
        ..PrimitiveState::default()
    };
    let clamped = PrimitiveState {
        depth_clamp: true,
        ..PrimitiveState::default()
    };

    let (_instance, bare) = open_device_with(Features::empty());
    let mut refused = vec![
        (
            "anisotropy",
            bare.create_sampler(&SamplerDesc {
                anisotropy: 2.0,
                ..SamplerDesc::default()
            })
            .map(drop),
        ),
        ("wireframe", graphics(&bare, lines).map(drop)),
        ("depth clamp", graphics(&bare, clamped).map(drop)),
        (
            "mesh shading",
            mesh(&bare, None, PrimitiveState::default()).map(drop),
        ),
    ];
    for (what, kind) in [
        ("timestamps", QueryKind::Timestamp),
        ("statistics", QueryKind::PipelineStatistics),
    ] {
        let result = bare.create_query_set(&QuerySetDesc {
            label: None,
            kind,
            count: 1,
        });
        refused.push((what, result.map(drop)));
    }

    // The mesh grant alone, which is what reaches the mesh pipeline's later
    // checks.
    let (_instance, meshes) = open_device_with(Features::MESH_SHADER);
    assert!(
        meshes.caps().features.contains(Features::MESH_SHADER),
        "the pinned adapter has no mesh shading, so three rows below check nothing"
    );
    let task = Some(ShaderEntry {
        module: unissued(),
        entry_point: "taskMain",
    });
    refused.push((
        "task stage",
        mesh(&meshes, task, PrimitiveState::default()).map(drop),
    ));
    refused.push(("mesh wireframe", mesh(&meshes, None, lines).map(drop)));
    refused.push(("mesh depth clamp", mesh(&meshes, None, clamped).map(drop)));

    for (what, result) in refused {
        assert!(
            matches!(
                result,
                Err(HalError::Unsupported {
                    backend: BackendKind::Dx12,
                    ..
                })
            ),
            "{what}: {result:?}"
        );
    }
}

/// **Each gated draw asks `crate::grant` before anything else.** Nothing is
/// bound and no handle below was issued, so a verb that skipped its check would
/// record `InvalidDescriptor` for the missing pipeline instead.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_encoder_refuses_a_draw_it_was_not_granted() {
    let (_instance, device) = open_device_with(Features::empty());
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    type Draw = (&'static str, fn(&mut dyn CommandEncoder));
    let draws: &[Draw] = &[
        ("draw_indirect_count ", |encoder| {
            encoder.draw_indirect_count(&unissued_count_draw());
        }),
        ("draw_indexed_indirect_count ", |encoder| {
            encoder.draw_indexed_indirect_count(&unissued_count_draw());
        }),
        ("draw_mesh_tasks ", |encoder| {
            encoder.draw_mesh_tasks(1, 1, 1);
        }),
        ("draw_mesh_tasks_indirect ", |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args: unissued(),
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        }),
    ];
    for (verb, record) in draws {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        record(encoder.as_mut());
        let result = encoder.finish();
        assert!(
            matches!(
                result,
                Err(HalError::Unsupported {
                    backend: BackendKind::Dx12,
                    what,
                }) if what.starts_with(verb)
            ),
            "{verb}: {result:?}"
        );
    }
}

fn unissued_count_draw() -> DrawIndirectCount {
    DrawIndirectCount {
        args: unissued(),
        args_offset: 0,
        count_buffer: unissued(),
        count_offset: 0,
        max_draw_count: 1,
        stride: 0,
    }
}
