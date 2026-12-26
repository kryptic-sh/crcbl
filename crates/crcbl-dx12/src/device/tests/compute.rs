//! Compute passes, dispatches and pipeline compiles.

use super::*;

/// **A dynamic offset reaches the shader as a different constant buffer**,
/// and the offset that proves it is not zero.
///
/// The probe's uniform buffer holds two `Params` blocks
/// [`PROBE_PARAMS_STRIDE`] apart, saying [`PROBE_ELEMENTS`] and
/// [`PROBE_DYNAMIC_COUNT`]. One bind group, one buffer, one pipeline: the
/// **only** difference between the two runs below is the number passed to
/// `bind_group`, and the two destinations differ in more than a hundred
/// elements. So this cannot pass with the offset dropped — that run is the
/// first one, and it is asserted to look different.
///
/// It is also the only test of the root parameter *index*. Binding 0 is a
/// root CBV and bindings 1 and 2 are a descriptor table, so the set is two
/// root parameters of different types; `SetComputeRootConstantBufferView` on
/// the table's index, or the table on the root descriptor's, is a shader
/// reading somewhere else entirely — which is exactly what the destination
/// would show.
///
/// # What only CI can settle
///
/// All of it. `crcbl_dx12::root`'s own tests run anywhere and cover the
/// arithmetic; that D3D12 accepts the signature and that the address
/// arrives at the shader is a claim about a driver.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_dynamic_offset_binds_the_block_of_the_uniform_buffer_it_names() {
    let (_instance, device) = open_device();
    assert_eq!(
        device.caps().limits.min_uniform_buffer_offset_alignment,
        u64::from(PROBE_PARAMS_STRIDE),
        "the offsets below are built on this device's reported alignment"
    );

    let mut probe = ComputeProbe::dynamic(&device);

    // Offset zero: the first block, which says every element.
    probe.dynamic_offsets = vec![0];
    let whole = probe.run(&device, None, None, |encoder| {
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    });
    assert_probe(&whole, &probe_expected(PROBE_ELEMENTS), "at offset 0");

    // The same everything, one number apart: the second block, which says
    // half the elements and one more.
    probe.dynamic_offsets = vec![PROBE_PARAMS_STRIDE];
    let half = probe.run(&device, None, None, |encoder| {
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    });
    assert_probe(
        &half,
        &probe_expected(PROBE_DYNAMIC_COUNT),
        "at a non-zero dynamic offset",
    );
    assert!(
        half.contains(&PROBE_SENTINEL),
        "the second block's count leaves elements unwritten, and none were"
    );
    assert_ne!(
        whole, half,
        "the two runs differ only in the dynamic offset, so an offset that \
         was dropped makes them equal"
    );

    probe.destroy(&device);
}

/// A compute pass's statistics count its dispatch: every invocation of
/// every workgroup, and no graphics stage.
///
/// The count is exact, [`PROBE_GROUPS`] workgroups of the probe's
/// workgroup size, and the readback proves the dispatch ran. D3D12 counts
/// a pass in one query, so the graphics counters are present and zero.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_compute_pass_counts_every_invocation_it_dispatches() {
    let (_instance, device) = open_device();
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 compute statistics"),
            kind: QueryKind::PipelineStatistics,
            count: 1,
        })
        .expect("a statistics set");
    let probe = ComputeProbe::new(&device);
    let values = probe.run(
        &device,
        None,
        Some(crcbl_hal::PassStatisticsWrites { set, query: 0 }),
        |encoder| encoder.dispatch(PROBE_GROUPS, 1, 1),
    );
    assert_probe(
        &values,
        &probe_expected(PROBE_ELEMENTS),
        "the counted pass really dispatched",
    );
    let mut read = [crcbl_hal::PipelineStatistics::default()];
    device
        .pipeline_statistics(set, 0, &mut read)
        .expect("the statistics read back");
    let [counted] = read;
    eprintln!("crcbl-dx12: compute pass statistics {counted:?}");
    assert_eq!(
        counted.compute_invocations,
        Some(u64::from(PROBE_ELEMENTS)),
        "{counted:?}"
    );
    assert_eq!(counted.vertex_invocations, Some(0), "{counted:?}");
    assert_eq!(counted.fragment_invocations, Some(0), "{counted:?}");
    probe.destroy(&device);
    device.destroy_query_set(set);
}

/// **A `workgroup_size` that is not the one the container declares is
/// refused, and an indirect dispatch that would read past its buffer is
/// too.**
///
/// The first is the check the seam's field exists to make possible and that
/// only a backend which can see `[numthreads(…)]` can make — see
/// `crate::dxil`. Without it a caller that wrote `[32, 1, 1]` against this
/// `[numthreads(64, 1, 1)]` shader would compute half as many groups as the
/// work needs and leave the back half of every buffer untouched, on every
/// backend at once.
///
/// The second is the bounds check `ExecuteIndirect` does not do. Both are
/// asserted beside a descriptor that *is* accepted, so neither is a backend
/// refusing everything.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_workgroup_size_the_container_disagrees_with_is_refused_by_name() {
    let (_instance, device) = open_device();
    let probe = ComputeProbe::new(&device);
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("compute_probe.slang"),
            dxil: &crcbl_shaders::COMPUTE_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .expect("the committed DXIL is accepted");
    let desc = |workgroup_size| ComputePipelineDesc {
        label: Some("disagreeing probe"),
        layout: probe.pipeline_layout,
        compute: ShaderEntry {
            module,
            entry_point: PROBE_ENTRY,
        },
        workgroup_size,
    };

    let declared = crcbl_shaders::compute_probe::WORKGROUP_SIZE;
    let error = device
        .create_compute_pipeline(&desc([declared / 2, 1, 1]))
        .expect_err("half the declared thread count is not the shader's own number");
    let HalError::ShaderCompilation(text) = &error else {
        panic!("a descriptor that disagrees with the artifact is not {error:?}");
    };
    assert!(text.contains("numthreads"), "{text}");

    // The same descriptor with the shader's own number is accepted, so the
    // refusal above is the comparison firing rather than this backend
    // refusing every compute pipeline.
    let agreeing = device
        .create_compute_pipeline(&desc([declared, 1, 1]))
        .expect("the container's own thread count");
    device.destroy_compute_pipeline(agreeing);
    device.destroy_shader_module(module);

    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let short = device
        .create_buffer(&BufferDesc {
            label: Some("too short for dispatch arguments"),
            size: 8,
            usage: BufferUsage::INDIRECT,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("an eight-byte buffer");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_compute_pass(&ComputePassDesc {
        label: None,
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.bind_compute_pipeline(probe.pipeline);
    encoder.dispatch_indirect(short, 0);
    encoder.end_compute_pass();
    let error = encoder
        .finish()
        .expect_err("twelve bytes of arguments do not fit in eight");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a short argument buffer is not {error:?}");
    };
    assert!(text.contains("dispatch_indirect"), "{text}");

    device.destroy_buffer(short);
    probe.destroy(&device);
}

/// How long the compile window waits for the other thread's device calls.
///
/// A deadlock bound, not a measurement: once the lock is free the calls are
/// quick, and with the lock held across the compile they never finish
/// at all, because the thread holding it is the one waiting here. The bound
/// is what turns that hang into a failure that names the cause.
const COMPILE_WINDOW_BOUND: Duration = Duration::from_secs(30);

/// **A pipeline compile runs outside the device's state lock, and the
/// module and layout it reads survive being destroyed under it** — the
/// same test `crcbl-vk`'s suite makes of its own compile.
///
/// No timing is involved. The hook runs on this thread inside the compile,
/// once the lock has been released and before `CreateComputePipelineState`,
/// and blocks there until a second thread has created and destroyed a
/// buffer and then destroyed the compile's own module and layout. Only then
/// does the driver compile, and the pipeline it made then runs the probe.
///
/// A compile that held the lock leaves the second thread blocked on it, the
/// hook's wait runs out, and the assertion below fails once the compile
/// returns. The other half — the compile keeps its module and layout alive
/// — is the type system's to guarantee, through the [`Arc`] clones it
/// holds: a use-after-free might still read back correct squares, so the
/// probe's readback here confirms the pipeline works, not that half.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_pipeline_compile_releases_the_device_lock_and_keeps_what_it_reads() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let (_instance, device) = open_device();
    let mut probe = ComputeProbe::new(&device);
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("compile window"),
            bind_group_layouts: &[probe.set_layout],
            push_constants: None,
        })
        .expect("a root signature with one descriptor table");
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("compute_probe.slang"),
            dxil: &crcbl_shaders::COMPUTE_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .expect("the committed DXIL is accepted");

    let (start, started) = mpsc::channel::<()>();
    let (done, finished) = mpsc::channel::<()>();
    let pipeline = std::thread::scope(|scope| {
        let device = &device;
        scope.spawn(move || {
            // Only a hook that never ran ends this wait unanswered —
            // disarmed, which hangs up — and the compile has failed the
            // test by then.
            if started.recv_timeout(COMPILE_WINDOW_BOUND).is_err() {
                return;
            }
            let buffer = device
                .create_buffer(&BufferDesc {
                    label: Some("made during a compile"),
                    size: 256,
                    usage: BufferUsage::STORAGE,
                    memory: MemoryLocation::DeviceLocal,
                })
                .expect("a buffer, while another thread compiles");
            device.destroy_buffer(buffer);
            device.destroy_shader_module(module);
            device.destroy_pipeline_layout(layout);
            // The receiver is gone only if the hook already gave up.
            let _ = done.send(());
        });

        // Recorded rather than asserted inside the hook: a panic there would
        // unwind out of a compile that, in the regression this catches,
        // still holds the lock, and the hang would replace the failure.
        let overlapped = Arc::new(AtomicBool::new(false));
        let window = Arc::clone(&overlapped);
        // Held to the end of this closure: a create that fails before its
        // compile window disarms the hook as this unwinds, which also hangs
        // up on the second thread rather than leaving it waiting.
        let _armed = during_next_pipeline_compile(move || {
            start.send(()).expect("the second thread is waiting");
            let answered = finished.recv_timeout(COMPILE_WINDOW_BOUND).is_ok();
            window.store(answered, Ordering::Release);
        });
        let pipeline = device
            .create_compute_pipeline(&ComputePipelineDesc {
                label: Some("compile window"),
                layout,
                compute: ShaderEntry {
                    module,
                    entry_point: PROBE_ENTRY,
                },
                workgroup_size: [crcbl_shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
            })
            .expect("the compile reads a module and a layout it holds");
        assert!(
            overlapped.load(Ordering::Acquire),
            "another thread's device calls must complete while a pipeline compiles; the \
             compile held the device's state lock across the driver call"
        );
        pipeline
    });

    // The pipeline built from a destroyed module and layout dispatches the
    // probe's own work, so what the driver read was the real thing.
    let original = core::mem::replace(&mut probe.pipeline, pipeline);
    let values = probe.run(&device, None, None, |encoder| {
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    });
    assert_probe(
        &values,
        &probe_expected(PROBE_ELEMENTS),
        "from a pipeline compiled while its module and layout were destroyed",
    );
    device.destroy_compute_pipeline(original);
    probe.destroy(&device);
}

/// The compute scope's own rules, at record time.
///
/// `crcbl-hal`'s null recorder rejects a nested pass, an unclosed one and a
/// dispatch outside one, and the seam says a backend "may assume these
/// hold". This backend does not merely assume: it reports all three, so a
/// graph that mis-nests fails here rather than recording a dispatch onto the
/// graphics bind point — which D3D12 would accept and quietly get wrong.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn compute_commands_outside_a_pass_and_with_no_pipeline_are_refused() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    type Refused = (&'static str, &'static str, fn(&mut dyn CommandEncoder));
    let cases: &[Refused] = &[
        ("outside a compute pass", "dispatch", |encoder| {
            encoder.dispatch(1, 1, 1);
        }),
        (
            "outside a compute pass",
            "bind_compute_pipeline",
            |encoder| {
                encoder.bind_compute_pipeline(unissued());
            },
        ),
        ("no compute pipeline bound", "dispatch", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.dispatch(1, 1, 1);
        }),
        (
            "no compute pipeline bound",
            "dispatch_indirect",
            |encoder| {
                encoder.begin_compute_pass(&ComputePassDesc {
                    label: None,
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                encoder.dispatch_indirect(unissued(), 0);
            },
        ),
        ("do not nest", "a nested compute pass", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
        }),
        ("compute pass still open", "an unclosed pass", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: None,
                timestamp_writes: None,
                statistics_writes: None,
            });
        }),
    ];
    assert!(!cases.is_empty(), "nothing to check");
    for (expected, what, record) in cases {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully, so the encoder reported a lie");
        };
        let HalError::InvalidDescriptor(text) = &error else {
            panic!("{what}: a mis-scoped command is not {error:?}");
        };
        assert!(text.contains(expected), "{what}: {text}");
    }

    // A well-formed empty pass still records on the same device, so the six
    // failures above are the shape of each call rather than the encoder.
    let mut good = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("well-formed compute pass"),
        queue,
    });
    good.begin_compute_pass(&ComputePassDesc {
        label: Some("empty"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    good.end_compute_pass();
    let commands = good.finish().expect("an empty compute pass records");
    device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);
}
