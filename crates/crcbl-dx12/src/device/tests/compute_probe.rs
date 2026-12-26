//! The compute probe and what a dispatch of it must write.

use super::*;

// --- the compute path ---
//
// The D3D12 half of `crcbl-vk`'s `vk_e2e/compute.rs` and `crcbl-mtl`'s
// dispatch tests: the same shader, the same expectations and the same
// sentinel. `dispatch` returns nothing, so a backend that recorded no
// `Dispatch` at all would submit cleanly and leave a buffer full of
// [`PROBE_SENTINEL`] — only reading the destination back tells the two
// apart, which is why `compute_probe.slang` exists.

/// Workgroups the probe's buffers are sized for.
///
/// Eight, so the indirect dispatch can ask for two and leave six
/// workgroups' worth of untouched sentinel behind it — which is what tells
/// "the argument buffer was read" apart from "everything was dispatched
/// anyway".
pub(super) const PROBE_GROUPS: u32 = 8;

/// Elements the probe transforms.
pub(super) const PROBE_ELEMENTS: u32 = PROBE_GROUPS * crcbl_shaders::compute_probe::WORKGROUP_SIZE;

/// What the destination holds before every dispatch.
///
/// Deliberately not zero and deliberately not a square: a destination that
/// was never written must not be confusable with one the shader wrote, and
/// zero is both its own square and what fresh device memory tends to be.
pub(super) const PROBE_SENTINEL: u32 = 0xDEAD_BEEF;

/// Bytes one probe buffer occupies.
const fn probe_bytes() -> u64 {
    PROBE_ELEMENTS as u64 * 4
}

/// Bytes between the two `Params` blocks of a dynamic probe's uniform
/// buffer.
///
/// `D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT`, which is what
/// `crcbl_dx12::adapter` reports as
/// `min_uniform_buffer_offset_alignment` — a root CBV's address must be a
/// multiple of it, so this is the smallest non-zero dynamic offset a caller
/// may pass here.
pub(super) const PROBE_PARAMS_STRIDE: u32 = 256;

/// The element count the *second* `Params` block carries.
///
/// Not [`PROBE_ELEMENTS`] and not a multiple of the workgroup size, so a
/// dispatch that read the second block leaves a boundary partway through a
/// group and the sentinel behind it — while one that read the first writes
/// every element and leaves no sentinel at all. The two readbacks cannot be
/// confused, which is what makes the offset provable rather than assumed.
pub(super) const PROBE_DYNAMIC_COUNT: u32 = PROBE_ELEMENTS / 2 + 1;

/// The probe's input, one distinct value per index.
///
/// Distinct matters: with a constant input, a shader that indexed `source`
/// wrongly would still produce the right number in every slot. `index + 1`
/// avoids zero, whose square is itself.
fn probe_source() -> Vec<u32> {
    (0..PROBE_ELEMENTS).map(|index| index + 1).collect()
}

/// What the destination must hold for `elements` dispatched elements, and
/// the sentinel beyond them.
///
/// Written out here rather than derived from the shader: squaring is a
/// closed form the test states for itself, which is the whole reason the
/// probe squares.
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

/// Everything one compute dispatch needs, built through the seam.
pub(super) struct ComputeProbe {
    params: BufferHandle,
    source: BufferHandle,
    destination: BufferHandle,
    /// The upload-heap buffer the sentinel is copied from before each run.
    ///
    /// A copy rather than `clear_buffer`: the sentinel is non-zero and the
    /// seam's clear writes zero, so the reset is a transfer the encoder
    /// already records.
    sentinel: BufferHandle,
    /// Host-readable copy target, so the result can be asserted rather than
    /// assumed.
    staging: BufferHandle,
    pub(super) set_layout: BindGroupLayoutHandle,
    group: BindGroupHandle,
    pub(super) pipeline_layout: PipelineLayoutHandle,
    pub(super) pipeline: ComputePipelineHandle,
    /// What [`run`](Self::run) passes to `bind_group`. Empty unless the
    /// probe was built by [`dynamic`](Self::dynamic), and writable so one
    /// probe can be run at two offsets — which is what makes a difference in
    /// the readback a statement about the offset and nothing else.
    pub(super) dynamic_offsets: Vec<u32>,
}

impl ComputeProbe {
    /// Builds the pipeline, stages the input in, and leaves every buffer in
    /// the state [`run`](Self::run) expects.
    ///
    /// The destination is left in `TransferSrc` rather than `Undefined`
    /// because D3D12 checks a transition's *before* state: every run starts
    /// from the same place only if the setup ends where a run ends.
    pub(super) fn new(device: &Dx12Device) -> Self {
        Self::build(device, false)
    }

    /// The same probe with binding 0 declared `dynamic`, so it becomes a
    /// **root CBV** rather than an entry in the set's descriptor table.
    ///
    /// Its uniform buffer holds two `Params` blocks
    /// [`PROBE_PARAMS_STRIDE`] apart: the first says every element, the
    /// second says [`PROBE_DYNAMIC_COUNT`]. Which one the shader reads is
    /// decided entirely by the dynamic offset a bind passes, and the two
    /// produce different destinations.
    pub(super) fn dynamic(device: &Dx12Device) -> Self {
        Self::build(device, true)
    }

    fn build(device: &Dx12Device, dynamic: bool) -> Self {
        let mut params = crcbl_shaders::compute_probe::Params {
            count: PROBE_ELEMENTS,
        }
        .to_bytes()
        .to_vec();
        if dynamic {
            // Zero padding out to the stride, then the second block. The
            // gap is never read: a root CBV reads `Params` from whichever
            // of the two addresses it was given.
            params.resize(PROBE_PARAMS_STRIDE as usize, 0);
            params.extend_from_slice(
                &crcbl_shaders::compute_probe::Params {
                    count: PROBE_DYNAMIC_COUNT,
                }
                .to_bytes(),
            );
        }
        let source_bytes: Vec<u8> = probe_source()
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();

        let staged = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe upload"),
                size: params.len() as u64 + probe_bytes(),
                usage: BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a staging buffer");
        device.write_buffer(staged, 0, &params).expect("write");
        device
            .write_buffer(staged, params.len() as u64, &source_bytes)
            .expect("write");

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

        let device_buffer = |label, usage| {
            device
                .create_buffer(&BufferDesc {
                    label: Some(label),
                    size: probe_bytes(),
                    usage,
                    memory: MemoryLocation::DeviceLocal,
                })
                .unwrap_or_else(|error| panic!("stage=create_buffer({label}): {error:?}"))
        };
        let params_buffer = device
            .create_buffer(&BufferDesc {
                label: Some("compute probe params"),
                size: params.len() as u64,
                usage: BufferUsage::UNIFORM | BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a uniform buffer");
        let source = device_buffer(
            "compute probe source",
            BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
        );
        let destination = device_buffer(
            "compute probe destination",
            BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
        );
        let staging = readback_buffer(device, probe_bytes() as usize);

        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                buffers: &[
                    buffer_barrier(
                        params_buffer,
                        ResourceState::Undefined,
                        ResourceState::TransferDst,
                    ),
                    buffer_barrier(source, ResourceState::Undefined, ResourceState::TransferDst),
                ],
                ..Barriers::default()
            });
            encoder.copy_buffer_to_buffer(&BufferCopy {
                src: staged,
                src_offset: 0,
                dst: params_buffer,
                dst_offset: 0,
                size: params.len() as u64,
            });
            encoder.copy_buffer_to_buffer(&BufferCopy {
                src: staged,
                src_offset: params.len() as u64,
                dst: source,
                dst_offset: 0,
                size: probe_bytes(),
            });
            encoder.pipeline_barrier(&Barriers {
                buffers: &[
                    buffer_barrier(
                        params_buffer,
                        ResourceState::TransferDst,
                        ResourceState::ShaderRead,
                    ),
                    buffer_barrier(
                        source,
                        ResourceState::TransferDst,
                        ResourceState::ShaderRead,
                    ),
                    buffer_barrier(
                        destination,
                        ResourceState::Undefined,
                        ResourceState::TransferSrc,
                    ),
                ],
                ..Barriers::default()
            });
        });
        device.destroy_buffer(staged);

        let set_layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("compute probe"),
                entries: &[
                    BindGroupLayoutEntry {
                        binding: 0,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::UniformBuffer { dynamic },
                        count: 1,
                        flags: BindingFlags::empty(),
                    },
                    BindGroupLayoutEntry {
                        binding: 1,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::StorageBuffer {
                            read_only: true,
                            dynamic: false,
                            stride: size_of::<u32>() as u32,
                        },
                        count: 1,
                        flags: BindingFlags::empty(),
                    },
                    BindGroupLayoutEntry {
                        binding: 2,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::StorageBuffer {
                            read_only: false,
                            dynamic: false,
                            stride: size_of::<u32>() as u32,
                        },
                        count: 1,
                        flags: BindingFlags::empty(),
                    },
                ],
            })
            .expect("the probe's layout");
        let pipeline_layout = device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("compute probe"),
                bind_group_layouts: &[set_layout],
                push_constants: None,
            })
            .expect("a root signature with one descriptor table");
        let group = device
            .create_bind_group(&BindGroupDesc {
                label: Some("compute probe"),
                layout: set_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        array_index: 0,
                        // **One block, not the whole buffer**, when the
                        // binding is dynamic: the offset is added on top of
                        // this one, and `offset + dynamic + size` has to
                        // stay inside the buffer. Bound whole, the second
                        // block would be out of range.
                        resource: if dynamic {
                            BindingResource::Buffer {
                                buffer: params_buffer,
                                offset: 0,
                                size: crcbl_shaders::compute_probe::PARAMS_BYTES as u64,
                            }
                        } else {
                            BindingResource::whole_buffer(params_buffer)
                        },
                    },
                    BindGroupEntry {
                        binding: 1,
                        array_index: 0,
                        resource: BindingResource::whole_buffer(source),
                    },
                    BindGroupEntry {
                        binding: 2,
                        array_index: 0,
                        resource: BindingResource::whole_buffer(destination),
                    },
                ],
                variable_count: None,
            })
            .expect("a bind group over the probe's three buffers");

        let module = device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("compute_probe.slang"),
                dxil: &crcbl_shaders::COMPUTE_PROBE.dxil_containers(),
                ..ShaderModuleDesc::default()
            })
            .expect("the committed DXIL is accepted");
        let pipeline = device
            .create_compute_pipeline(&ComputePipelineDesc {
                label: Some("compute probe"),
                layout: pipeline_layout,
                compute: ShaderEntry {
                    module,
                    entry_point: PROBE_ENTRY,
                },
                // The shader's own number, not a literal: `crcbl-shaders`
                // checks this constant against the `[numthreads(…)]` in
                // `compute_probe.slang`, and this backend checks it again
                // against the container it is handing to D3D12.
                workgroup_size: [crcbl_shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
            })
            .unwrap_or_else(|error| panic!("stage=create_compute_pipeline: {error:?}"));
        device.destroy_shader_module(module);

        Self {
            params: params_buffer,
            source,
            destination,
            sentinel,
            staging,
            set_layout,
            group,
            pipeline_layout,
            pipeline,
            dynamic_offsets: if dynamic { vec![0] } else { Vec::new() },
        }
    }

    /// Resets the destination to the sentinel, runs `record` inside a
    /// compute pass, and reads the destination back.
    ///
    /// `record` is the *only* thing that varies between the direct and
    /// indirect tests, so both go through the same barriers and the same
    /// readback — and a difference in the result is a difference in the
    /// dispatch.
    ///
    /// `timestamps` brackets that compute pass. It is a parameter rather
    /// than something the timestamp test records for itself because the
    /// seam has no free-standing timestamp left: the two queries are named
    /// by the pass descriptor, and this method owns the descriptor. The
    /// reset the seam requires of every caller goes in beside it, outside
    /// the pass where the seam puts it.
    ///
    /// `statistics` counts the same pass, for the same reason.
    pub(super) fn run(
        &self,
        device: &Dx12Device,
        timestamps: Option<crcbl_hal::PassTimestampWrites>,
        statistics: Option<crcbl_hal::PassStatisticsWrites>,
        record: impl FnOnce(&mut dyn CommandEncoder),
    ) -> Vec<u32> {
        run(device, |encoder| {
            self.record(encoder, timestamps, statistics, record);
        });

        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("compute probe readback"),
                buffer: self.staging,
                offset: 0,
                size: probe_bytes(),
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let bytes = drain(device, request, probe_bytes() as usize);
        device.destroy_readback(request);
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    }

    /// Everything [`run`](Self::run) records, for a caller that submits it
    /// itself.
    pub(super) fn record(
        &self,
        encoder: &mut dyn CommandEncoder,
        timestamps: Option<crcbl_hal::PassTimestampWrites>,
        statistics: Option<crcbl_hal::PassStatisticsWrites>,
        dispatch: impl FnOnce(&mut dyn CommandEncoder),
    ) {
        encoder.pipeline_barrier(&Barriers {
            buffers: &[buffer_barrier(
                self.destination,
                ResourceState::TransferSrc,
                ResourceState::TransferDst,
            )],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: self.sentinel,
            src_offset: 0,
            dst: self.destination,
            dst_offset: 0,
            size: probe_bytes(),
        });
        // `ShaderReadWrite`, not `ShaderWrite`: a barrier names the
        // access the *descriptor* permits rather than the one the
        // source performs, and an unordered-access view is both.
        encoder.pipeline_barrier(&Barriers {
            buffers: &[buffer_barrier(
                self.destination,
                ResourceState::TransferDst,
                ResourceState::ShaderReadWrite,
            )],
            ..Barriers::default()
        });

        if let Some(writes) = timestamps {
            let first = writes.beginning_of_pass.min(writes.end_of_pass);
            let last = writes.beginning_of_pass.max(writes.end_of_pass);
            encoder.reset_query_set(writes.set, first..last + 1);
        }
        encoder.begin_compute_pass(&ComputePassDesc {
            label: Some("compute probe"),
            timestamp_writes: timestamps,
            statistics_writes: statistics,
        });
        encoder.bind_compute_pipeline(self.pipeline);
        // Inside the pass, because the open scope is the only signal the
        // seam gives the backend about which bind point a group is for.
        encoder.bind_group(0, self.group, &self.dynamic_offsets, self.pipeline_layout);
        dispatch(encoder);
        encoder.end_compute_pass();

        encoder.pipeline_barrier(&Barriers {
            buffers: &[buffer_barrier(
                self.destination,
                ResourceState::ShaderReadWrite,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: self.destination,
            src_offset: 0,
            dst: self.staging,
            dst_offset: 0,
            size: probe_bytes(),
        });
    }

    pub(super) fn destroy(self, device: &Dx12Device) {
        device.destroy_compute_pipeline(self.pipeline);
        device.destroy_bind_group(self.group);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group_layout(self.set_layout);
        device.destroy_buffer(self.staging);
        device.destroy_buffer(self.sentinel);
        device.destroy_buffer(self.destination);
        device.destroy_buffer(self.source);
        device.destroy_buffer(self.params);
    }
}

/// The probe's entry point, which is also its container's file name.
pub(super) const PROBE_ENTRY: &str = "computeMain";

/// Compares a probe result against what the CPU says it should be, and says
/// which element disagreed first.
///
/// The element count is asserted before the values: a readback that came
/// back short would otherwise satisfy a `zip` over nothing at all.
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
            "{what}: element {index} is {got} ({got:#x}), expected {want} ({want:#x}). \
             {} of {} elements were expected to be written.",
            expected
                .iter()
                .filter(|value| **value != PROBE_SENTINEL)
                .count(),
            expected.len()
        );
    }
}
