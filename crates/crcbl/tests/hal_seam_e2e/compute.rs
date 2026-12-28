//! Compute-probe fixture and compute dispatch / binding-order obligations.

use crcbl::hal::{
    Barriers,
    BufferDesc,
    BufferUsage,
    CommandEncoderDesc,
    Device,
    Features,
    MemoryLocation,
    ResourceState,
    SubmitInfo,
};

use super::harness::{
    Headless,
    poisoned,
};

// --- the compute path ------------------------------------------------------

/// Workgroups the probe's buffers are sized for.
///
/// Eight, so `dispatch_indirect` can ask for two and leave six workgroups' worth
/// of untouched sentinel behind it — which is what tells "the argument buffer
/// was read" apart from "everything was dispatched anyway".
pub(super) const PROBE_GROUPS: u32 = 8;

/// Elements the probe transforms.
pub(super) const PROBE_ELEMENTS: u32 = PROBE_GROUPS * crcbl::shaders::compute_probe::WORKGROUP_SIZE;

/// What the destination buffer holds before every dispatch.
///
/// Deliberately not zero, and deliberately not a square: a destination that was
/// never written must not be confusable with one the shader wrote, and zero is
/// both its own square and what fresh device memory tends to be.
pub(super) const PROBE_SENTINEL: u32 = 0xDEAD_BEEF;

/// The probe's input, one distinct value per index.
///
/// Distinct matters: with a constant input, a shader that indexed `source`
/// wrongly would still produce the right number in every slot. `index + 1`
/// avoids zero, whose square is itself.
pub(super) fn probe_source() -> Vec<u32> {
    (0..PROBE_ELEMENTS).map(|index| index + 1).collect()
}

/// What the destination must hold for `elements` dispatched elements, and the
/// sentinel beyond them.
///
/// Written out here rather than derived from the shader: squaring is a closed
/// form the test states for itself, which is the whole reason the probe squares.
pub(super) fn probe_expected(elements: u32) -> Vec<u32> {
    probe_source()
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            if (index as u32) < elements {
                value * value
            } else {
                PROBE_SENTINEL
            }
        })
        .collect()
}

/// Bytes one probe buffer occupies.
pub(super) const fn probe_bytes() -> u64 {
    PROBE_ELEMENTS as u64 * 4
}

/// Everything one compute dispatch needs, built through the seam.
pub(super) struct ComputeProbe {
    params: crcbl::hal::BufferHandle,
    source: crcbl::hal::BufferHandle,
    pub(super) destination: crcbl::hal::BufferHandle,
    /// Host-readable copy target, so the result can be asserted rather than
    /// assumed.
    staging: crcbl::hal::BufferHandle,
    /// A host buffer holding nothing but [`PROBE_SENTINEL`], copied over the
    /// destination before each run. See [`ComputeProbe::run`] for why this is a
    /// copy and not a fill.
    sentinel: crcbl::hal::BufferHandle,
    bind_group_layout: crcbl::hal::BindGroupLayoutHandle,
    pub(super) bind_group: crcbl::hal::BindGroupHandle,
    pub(super) pipeline_layout: crcbl::hal::PipelineLayoutHandle,
    pub(super) pipeline: crcbl::hal::ComputePipelineHandle,
}

impl ComputeProbe {
    /// Builds the pipeline and stages the input in.
    pub(super) fn new(headless: &Headless) -> Self {
        let device = headless.device.as_ref();
        let params = crcbl::shaders::compute_probe::Params {
            count: PROBE_ELEMENTS,
        }
        .to_bytes();
        let source_bytes: Vec<u8> = probe_source()
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();

        let upload = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe upload"),
                size: (params.len() + source_bytes.len()) as u64,
                usage: BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a staging buffer");
        device.write_buffer(upload, 0, &params).expect("write");
        device
            .write_buffer(upload, params.len() as u64, &source_bytes)
            .expect("write");

        let params_buffer = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe params"),
                size: crcbl::shaders::compute_probe::PARAMS_BYTES as u64,
                usage: BufferUsage::UNIFORM | BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a uniform buffer");
        let source = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe source"),
                size: probe_bytes(),
                usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a source buffer");
        let destination = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe destination"),
                size: probe_bytes(),
                usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a destination buffer");
        let staging = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe readback"),
                size: probe_bytes(),
                usage: BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::HostReadback,
            })
            .expect("a readback buffer");
        let sentinel = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe sentinel"),
                size: probe_bytes(),
                usage: BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a sentinel buffer");
        let sentinel_bytes: Vec<u8> = core::iter::repeat_n(PROBE_SENTINEL, PROBE_ELEMENTS as usize)
            .flat_map(u32::to_le_bytes)
            .collect();
        device
            .write_buffer(sentinel, 0, &sentinel_bytes)
            .expect("write");

        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("compute probe upload"),
            queue: headless.queue,
        });
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: upload,
            src_offset: 0,
            dst: params_buffer,
            dst_offset: 0,
            size: params.len() as u64,
        });
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: upload,
            src_offset: params.len() as u64,
            dst: source,
            dst_offset: 0,
            size: probe_bytes(),
        });
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                crcbl::hal::BufferBarrier {
                    buffer: params_buffer,
                    from: ResourceState::TransferDst,
                    to: ResourceState::ShaderRead,
                    queue_transfer: None,
                },
                crcbl::hal::BufferBarrier {
                    buffer: source,
                    from: ResourceState::TransferDst,
                    to: ResourceState::ShaderRead,
                    queue_transfer: None,
                },
            ],
            ..Barriers::default()
        });
        let commands = encoder.finish().expect("recording succeeded");
        device
            .submit(headless.queue, &SubmitInfo::new(&[commands]))
            .expect("submit");
        device.wait_idle().expect("idle");
        device.destroy_command_buffer(commands);
        device.destroy_buffer(upload);

        let layout_entries = [
            crcbl::hal::BindGroupLayoutEntry {
                binding: 0,
                visibility: crcbl::hal::ShaderStages::COMPUTE,
                kind: crcbl::hal::BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: crcbl::hal::BindingFlags::empty(),
            },
            crcbl::hal::BindGroupLayoutEntry {
                binding: 1,
                visibility: crcbl::hal::ShaderStages::COMPUTE,
                kind: crcbl::hal::BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: crcbl::hal::BindingFlags::empty(),
            },
            crcbl::hal::BindGroupLayoutEntry {
                binding: 2,
                visibility: crcbl::hal::ShaderStages::COMPUTE,
                kind: crcbl::hal::BindingKind::StorageBuffer {
                    read_only: false,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: crcbl::hal::BindingFlags::empty(),
            },
        ];
        let bind_group_layout = device
            .create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
                label: Some("compute probe"),
                entries: &layout_entries,
            })
            .expect("the probe's layout");

        let group_entries = [
            crcbl::hal::BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: crcbl::hal::BindingResource::whole_buffer(params_buffer),
            },
            crcbl::hal::BindGroupEntry {
                binding: 1,
                array_index: 0,
                resource: crcbl::hal::BindingResource::whole_buffer(source),
            },
            crcbl::hal::BindGroupEntry {
                binding: 2,
                array_index: 0,
                resource: crcbl::hal::BindingResource::whole_buffer(destination),
            },
        ];
        let bind_group = device
            .create_bind_group(&crcbl::hal::BindGroupDesc {
                label: Some("compute probe"),
                layout: bind_group_layout,
                entries: &group_entries,
                variable_count: None,
            })
            .expect("a bind group");

        let set_layouts = [bind_group_layout];
        let pipeline_layout = device
            .create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
                label: Some("compute probe"),
                bind_group_layouts: &set_layouts,
                push_constants: None,
            })
            .expect("a pipeline layout");

        // All four blobs, because all four backends run this file. The vk and
        // mtl copies this came from each passed only their own and `&[]` for the
        // rest, which is exactly the shape that let the suites diverge.
        let module = device
            .create_shader_module(&crcbl::hal::ShaderModuleDesc {
                label: Some("compute_probe.slang"),
                spirv: crcbl::shaders::COMPUTE_PROBE.spirv(),
                wgsl: crcbl::shaders::COMPUTE_PROBE.wgsl(),
                msl: crcbl::shaders::COMPUTE_PROBE.msl(),
                dxil: &crcbl::shaders::COMPUTE_PROBE.dxil_containers(),
            })
            .expect("the committed shader is accepted");
        // The manifest's name rather than a literal: it is read out of the
        // artifact's own entry-point table by the compile script, so a Slang
        // release that renamed it would fail here rather than in a driver.
        let entry_point = crcbl::shaders::COMPUTE_PROBE
            .entry_point(crcbl::shaders::Stage::Compute)
            .expect("the probe has exactly one compute entry point");
        let pipeline = device
            .create_compute_pipeline(&crcbl::hal::ComputePipelineDesc {
                label: Some("compute probe"),
                layout: pipeline_layout,
                compute: crcbl::hal::ShaderEntry {
                    module,
                    entry_point,
                },
                // The shader's own number, not a literal: `crcbl-shaders` checks
                // this constant against the `[numthreads(…)]` in
                // `compute_probe.slang`, and the backend checks it again against
                // what it is compiling.
                workgroup_size: [crcbl::shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
            })
            .expect("a compute pipeline");
        device.destroy_shader_module(module);

        Self {
            params: params_buffer,
            source,
            destination,
            staging,
            sentinel,
            bind_group_layout,
            bind_group,
            pipeline_layout,
            pipeline,
        }
    }

    /// Fills the destination with the sentinel, runs `record` inside a compute
    /// pass, and reads the destination back.
    ///
    /// `record` is the *only* thing that varies between the dispatch and the
    /// indirect-dispatch tests, so both go through the same barriers and the
    /// same readback and a difference in the result is a difference in the
    /// dispatch.
    fn run(
        &self,
        headless: &Headless,
        record: impl FnOnce(&mut dyn crcbl::hal::CommandEncoder),
    ) -> Vec<u32> {
        self.run_unbound(headless, |encoder| {
            encoder.bind_compute_pipeline(self.pipeline);
            // Inside the pass, because the open scope is the only signal the
            // seam gives the backend about which bind point a group is for.
            encoder.bind_group(0, self.bind_group, &[], self.pipeline_layout);
            record(encoder);
        })
    }

    /// [`run`](Self::run) with nothing bound: `record` opens the pass empty and
    /// binds what it dispatches with, in whatever order it is asking about.
    fn run_unbound(
        &self,
        headless: &Headless,
        record: impl FnOnce(&mut dyn crcbl::hal::CommandEncoder),
    ) -> Vec<u32> {
        let device = headless.device.as_ref();
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("compute probe dispatch"),
            queue: headless.queue,
        });
        let buffer_barrier = |buffer, from, to| crcbl::hal::BufferBarrier {
            buffer,
            from,
            to,
            queue_transfer: None,
        };
        // `TransferSrc` as the source state is vacuous on the first run and is
        // the real prior use on every later one — a buffer barrier carries no
        // layout, so naming a wider source scope than happened costs a stage
        // mask and cannot be wrong.
        encoder.pipeline_barrier(&Barriers {
            buffers: &[buffer_barrier(
                self.destination,
                ResourceState::TransferSrc,
                ResourceState::TransferDst,
            )],
            ..Barriers::default()
        });
        // A copy from a host buffer already full of the sentinel rather than
        // `fill_buffer`, which is the one adaptation this test needed to become
        // backend-agnostic: `crcbl-vk`'s copy filled with
        // [`PROBE_SENTINEL`] directly, and wgpu refuses a non-zero fill outright
        // — it only offers `clear_buffer`, and the seam reports that as
        // `HalError::Unsupported`. A zero fill would defeat the whole point,
        // because zero is exactly the value an unwritten destination is
        // indistinguishable from.
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: self.sentinel,
            src_offset: 0,
            dst: self.destination,
            dst_offset: 0,
            size: probe_bytes(),
        });
        // `ShaderReadWrite`, not `ShaderWrite`, even though `compute_probe.slang`
        // only ever assigns to `destination`. A barrier names the access the
        // *descriptor* permits rather than the one the source performs, and a
        // read-write storage binding is read-write unless the shader marks it
        // non-readable — which Slang does not emit for an `RWStructuredBuffer`.
        // Naming the write alone leaves the fill's transfer write unsynchronised
        // against a read the driver is entitled to make.
        encoder.pipeline_barrier(&Barriers {
            buffers: &[buffer_barrier(
                self.destination,
                ResourceState::TransferDst,
                ResourceState::ShaderReadWrite,
            )],
            ..Barriers::default()
        });

        encoder.begin_compute_pass(&crcbl::hal::ComputePassDesc {
            label: Some("compute probe"),
            timestamp_writes: None,
            statistics_writes: None,
        });
        record(encoder.as_mut());
        encoder.end_compute_pass();

        encoder.pipeline_barrier(&Barriers {
            buffers: &[buffer_barrier(
                self.destination,
                ResourceState::ShaderReadWrite,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: self.destination,
            src_offset: 0,
            dst: self.staging,
            dst_offset: 0,
            size: probe_bytes(),
        });
        let commands = encoder.finish().expect("recording succeeded");
        device
            .submit(headless.queue, &SubmitInfo::new(&[commands]))
            .expect("submit");
        device.wait_idle().expect("idle");
        device.destroy_command_buffer(commands);

        let mut bytes = poisoned(probe_bytes() as usize);
        headless.readback(self.staging, probe_bytes(), &mut bytes);
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    }

    pub(super) fn destroy(self, device: &dyn Device) {
        device.destroy_compute_pipeline(self.pipeline);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group(self.bind_group);
        device.destroy_bind_group_layout(self.bind_group_layout);
        device.destroy_buffer(self.sentinel);
        device.destroy_buffer(self.staging);
        device.destroy_buffer(self.destination);
        device.destroy_buffer(self.source);
        device.destroy_buffer(self.params);
    }
}

/// Compares a probe result against what the CPU says it should be, and says
/// which element disagreed first.
///
/// The element count is asserted before the values: a readback that came back
/// short would otherwise satisfy a `zip` over nothing at all.
pub(super) fn assert_probe(actual: &[u32], expected: &[u32], what: &str) {
    assert_eq!(
        actual.len(),
        PROBE_ELEMENTS as usize,
        "{what}: the readback is not the whole destination buffer"
    );
    assert_eq!(expected.len(), actual.len(), "{what}: expectation length");
    if let Some((index, (got, want))) = actual
        .iter()
        .zip(expected)
        .enumerate()
        .find(|(_, (got, want))| got != want)
    {
        panic!(
            "{what}: element {index} is {got} ({got:#x}), expected {want} ({want:#x}). {} of \
             {} elements were expected to be written.",
            expected.iter().filter(|v| **v != PROBE_SENTINEL).count(),
            expected.len()
        );
    }
}

/// A dispatch that really ran, and really wrote the values it was asked for.
///
/// Migrated from `crcbl-vk`'s `vk_e2e/compute.rs`. The distinction it exists
/// for: `dispatch` returns nothing, so a backend that recorded no dispatch at
/// all would submit cleanly, present cleanly and leave a buffer full of
/// [`PROBE_SENTINEL`]. Only reading the destination back tells the two apart.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_compute_dispatch_writes_the_values_it_was_asked_for() {
    let headless = Headless::open();
    let device = headless.device.as_ref();
    // Not a skip. `Features::COMPUTE` exists so a device without compute can
    // say so; a device that opened a graphics queue and reports no compute on
    // any real backend is a capability-reporting bug, not a machine to tiptoe
    // around.
    assert!(
        device.caps().features.contains(Features::COMPUTE),
        "this device reports no compute; caps say {:?}",
        device.caps().features
    );

    let probe = ComputeProbe::new(&headless);
    let values = probe.run(&headless, |encoder| {
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    });

    assert_probe(&values, &probe_expected(PROBE_ELEMENTS), "a full dispatch");
    assert!(
        !values.contains(&PROBE_SENTINEL),
        "a full dispatch must leave no element unwritten"
    );

    // The second arm the wgpu and dx12 copies carried and the Metal one did not.
    // On Metal this ends a compute encoder with no dispatch: the API layer warns
    // about the empty encoder and reports "unused binding in encoder" for buffers
    // 0, 1 and 2. Those empty-encoder and unused-binding cases are why the seam
    // suite keeps warnings on `nslog`; the header of `run-mtl-e2e.sh` explains
    // the empty encoders shared with the hardware harness.
    let empty = probe.run(&headless, |_| {});
    assert!(
        empty.iter().all(|value| *value == PROBE_SENTINEL),
        "a compute pass with no dispatch in it must write nothing, or the assertion above \
         was about the sentinel copy rather than about the dispatch; got {:?}…",
        &empty[..4]
    );

    probe.destroy(device);
    headless.finish();
}

/// **A group bound before its pipeline is still bound when the dispatch runs.**
///
/// The seam permits either order, as Vulkan does, and D3D12 does not: a root
/// argument is an index into the command list's root signature, and changing
/// the root signature leaves the arguments set under the old one stale. `crcbl-dx12`
/// sets the layout's signature itself when a group arrives with no pipeline, and
/// then the pipeline sets its own — the same object, built from the same layout.
/// Whether that second set keeps the group is the driver's answer, so it is
/// measured here rather than assumed: a group that was dropped leaves the
/// destination holding [`PROBE_SENTINEL`], or the list fails to close.
///
/// Every other test here binds the pipeline first, which is why nothing caught
/// the order before.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_group_bound_before_its_pipeline_is_still_bound_at_the_dispatch() {
    let headless = Headless::open();
    let device = headless.device.as_ref();
    let probe = ComputeProbe::new(&headless);

    let values = probe.run_unbound(&headless, |encoder| {
        encoder.bind_group(0, probe.bind_group, &[], probe.pipeline_layout);
        encoder.bind_compute_pipeline(probe.pipeline);
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    });

    assert_probe(
        &values,
        &probe_expected(PROBE_ELEMENTS),
        "a dispatch whose group was bound before its pipeline",
    );

    probe.destroy(device);
    headless.finish();
}

/// `dispatch_indirect` reads its workgroup count out of GPU memory, at the
/// offset it was given.
///
/// Migrated from `crcbl-vk`'s `vk_e2e/compute.rs`. The argument buffer carries a
/// **decoy** at offset zero that would dispatch every workgroup, so three
/// different failures are distinguishable here rather than confusable: a backend
/// that ignored the offset dispatches eight groups and overwrites the tail; a
/// backend that ignored the argument buffer entirely writes nothing; a correct
/// one writes exactly the front of the buffer and leaves the sentinel behind it.
///
/// # The argument encoding
///
/// `crcbl-hal` does not spell the dispatch-argument layout —
/// [`CommandEncoder::dispatch_indirect`](crcbl::hal::CommandEncoder::dispatch_indirect)
/// names a buffer and an offset and nothing else — so this test writes the one
/// every backend's native API already fixes: three little-endian `u32`s, `x`,
/// `y`, `z`. That is `VkDispatchIndirectCommand`, `D3D12_DISPATCH_ARGUMENTS`,
/// `MTLDispatchThreadgroupsIndirectArguments` and WebGPU's
/// `dispatchWorkgroupsIndirect` block, all four identical. A backend whose
/// encoding differed would fail this test, which is the right place to find out.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn an_indirect_dispatch_reads_its_workgroup_count_from_the_buffer() {
    let headless = Headless::open();
    let device = headless.device.as_ref();
    let probe = ComputeProbe::new(&headless);

    /// Workgroups the real arguments ask for. Fewer than [`PROBE_GROUPS`], so
    /// the difference is visible in the readback.
    const DISPATCHED_GROUPS: u32 = 2;
    /// Where the real arguments live. Non-zero, and the decoy sits at zero.
    const ARGS_OFFSET: u64 = 16;

    let mut args_bytes = vec![0u8; ARGS_OFFSET as usize + 12];
    for (slot, value) in [PROBE_GROUPS, 1, 1].iter().enumerate() {
        args_bytes[slot * 4..slot * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (slot, value) in [DISPATCHED_GROUPS, 1, 1].iter().enumerate() {
        let at = ARGS_OFFSET as usize + slot * 4;
        args_bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    let upload = device
        .create_buffer(&BufferDesc {
            label: Some("dispatch args upload"),
            size: args_bytes.len() as u64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a staging buffer");
    device.write_buffer(upload, 0, &args_bytes).expect("write");
    let args = device
        .create_buffer(&BufferDesc {
            label: Some("dispatch args"),
            size: args_bytes.len() as u64,
            usage: BufferUsage::INDIRECT | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("an indirect buffer");

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("dispatch args upload"),
        queue: headless.queue,
    });
    encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
        src: upload,
        src_offset: 0,
        dst: args,
        dst_offset: 0,
        size: args_bytes.len() as u64,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[crcbl::hal::BufferBarrier {
            buffer: args,
            from: ResourceState::TransferDst,
            to: ResourceState::IndirectArgument,
            queue_transfer: None,
        }],
        ..Barriers::default()
    });
    let commands = encoder.finish().expect("recording succeeded");
    device
        .submit(headless.queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);
    device.destroy_buffer(upload);

    let values = probe.run(&headless, |encoder| {
        encoder.dispatch_indirect(args, ARGS_OFFSET);
    });

    let dispatched = DISPATCHED_GROUPS * crcbl::shaders::compute_probe::WORKGROUP_SIZE;
    assert!(
        dispatched > 0 && dispatched < PROBE_ELEMENTS,
        "the indirect dispatch must cover part of the buffer, not none and not all"
    );
    assert_probe(&values, &probe_expected(dispatched), "an indirect dispatch");
    // Said again in its own words, because the two halves fail for different
    // reasons: the front proves work happened, the tail proves the *count* came
    // from the buffer at the offset that was named.
    assert!(
        values[..dispatched as usize]
            .iter()
            .all(|value| *value != PROBE_SENTINEL),
        "the dispatched workgroups wrote nothing"
    );
    assert!(
        values[dispatched as usize..]
            .iter()
            .all(|value| *value == PROBE_SENTINEL),
        "the workgroups past the indirect count ran anyway — the argument buffer or its \
         offset was not honoured"
    );

    device.destroy_buffer(args);
    probe.destroy(device);
    headless.finish();
}
