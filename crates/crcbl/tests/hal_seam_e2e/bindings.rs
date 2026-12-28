//! Bindless descriptor arrays, `update_bind_group`, storage-image bindings, and
//! sampler anisotropy.

use crcbl::hal::{
    Barriers,
    BufferDesc,
    BufferUsage,
    CommandEncoderDesc,
    Device,
    Format,
    HalError,
    ImageViewType,
    MemoryLocation,
    ResourceState,
    SamplerDesc,
    SubmitInfo,
};

use super::compute::{
    PROBE_ELEMENTS,
    PROBE_GROUPS,
    PROBE_SENTINEL,
    assert_probe,
    probe_bytes,
    probe_expected,
    probe_source,
};
use super::harness::{
    Exercise,
    Headless,
    poisoned,
};
use super::push_constants::primed_dispatch;
use super::raster::staged_buffer;

/// The anisotropy value that means "off", and so the floor every backend takes.
///
/// Named because three things read it: the exercise below asks for more than
/// this when a device's ceiling *is* this, `SamplerDesc::check_anisotropy_floor`
/// refuses less, and a ceiling reported at this value means the device cannot
/// filter anisotropically at all.
pub(super) const ANISOTROPY_OFF: f32 = 1.0;

/// What the destination the group starts out naming holds before either
/// dispatch.
///
/// Distinct from [`UPDATE_POISON_SECOND`] and not merely "some poison": the two
/// destinations are the same size and the same shape, so a prime that landed on
/// the wrong one is only visible if the primes differ. Both are also larger than
/// any word a dispatch can write — see the assertion below — which is what makes
/// "still primed" and "written" separable without comparing against the whole
/// expectation.
const UPDATE_POISON_FIRST: u32 = 0xC0FF_EE01;

/// What the destination the update repoints the group *to* holds before either
/// dispatch.
const UPDATE_POISON_SECOND: u32 = 0xF00D_BA02;

// The premises the four readings in `exercise_update_bind_group` rest on,
// checked at compile time because every side is a constant.
const _: () = {
    assert!(
        UPDATE_POISON_FIRST != UPDATE_POISON_SECOND,
        "the two destinations are primed with the same value, so a dispatch that wrote the wrong \
         one reads back exactly like one that wrote the right one"
    );
    assert!(
        UPDATE_POISON_FIRST != PROBE_SENTINEL && UPDATE_POISON_SECOND != PROBE_SENTINEL,
        "a poison equal to PROBE_SENTINEL would let another compute exercise's primer read as \
         this one's"
    );
    // `probe_source` is `index + 1` over `PROBE_ELEMENTS` elements and the
    // shader squares it, so this is the largest word either dispatch can write.
    let largest_written = PROBE_ELEMENTS * PROBE_ELEMENTS;
    assert!(
        UPDATE_POISON_FIRST > largest_written,
        "UPDATE_POISON_FIRST is inside the range of squares the probe writes, so an element the \
         dispatch did write is no longer distinguishable from one it did not"
    );
    assert!(
        UPDATE_POISON_SECOND > largest_written,
        "UPDATE_POISON_SECOND is inside the range of squares the probe writes, so an element the \
         dispatch did write is no longer distinguishable from one it did not"
    );
};

/// One of [`exercise_update_bind_group`]'s two destinations, with everything
/// that makes its contents evidence.
///
/// The three buffers travel together because they are one claim: `buffer` is
/// what the bind group may name, `prime` is the host copy of [`poison`](Self::poison)
/// that goes over it before every dispatch, and `staging` is where it comes home
/// through. Splitting them into loose arguments put the run helper over
/// `clippy::too_many_arguments` and made it possible to prime one destination
/// and read the other.
struct Destination {
    /// The device-local storage buffer the probe's binding 2 may point at.
    buffer: crcbl::hal::BufferHandle,
    /// A host buffer holding nothing but [`poison`](Self::poison), copied over
    /// [`buffer`](Self::buffer) before each dispatch. A copy rather than a
    /// `fill_buffer` for [`ComputeProbe::run`]'s reason: wgpu offers only a zero
    /// fill, and zero is exactly what an unwritten destination looks like.
    prime: crcbl::hal::BufferHandle,
    /// Host-readable copy target, so the result is asserted rather than assumed.
    staging: crcbl::hal::BufferHandle,
    /// This destination's own primer value.
    poison: u32,
}

impl Destination {
    fn open(headless: &Headless, label: &'static str, poison: u32) -> Self {
        let device = headless.device.as_ref();
        let buffer = device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size: probe_bytes(),
                usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a device-local storage buffer");
        let prime = device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size: probe_bytes(),
                usage: BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a host-upload buffer");
        let staging = device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size: probe_bytes(),
                usage: BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::HostReadback,
            })
            .expect("a host-readback buffer");
        let primer: Vec<u8> = core::iter::repeat_n(poison, PROBE_ELEMENTS as usize)
            .flat_map(u32::to_le_bytes)
            .collect();
        device
            .write_buffer(prime, 0, &primer)
            .expect("a host-upload buffer is what write_buffer is for");
        Self {
            buffer,
            prime,
            staging,
            poison,
        }
    }

    /// The words the last dispatch left in this destination.
    fn read(&self, headless: &Headless) -> Vec<u32> {
        let mut bytes = poisoned(probe_bytes() as usize);
        headless.readback(self.staging, probe_bytes(), &mut bytes);
        let values: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect();
        // Before any caller compares it. A readback that came back short would
        // otherwise satisfy `untouched` over nothing at all, and would panic on
        // the slice in a failure message rather than saying what went wrong.
        assert_eq!(
            values.len(),
            PROBE_ELEMENTS as usize,
            "the readback is not the whole destination buffer"
        );
        values
    }

    /// Whether `values` is this destination's primer and nothing else.
    fn untouched(&self, values: &[u32]) -> bool {
        values.iter().all(|value| *value == self.poison)
    }

    fn destroy(&self, device: &dyn Device) {
        device.destroy_buffer(self.staging);
        device.destroy_buffer(self.prime);
        device.destroy_buffer(self.buffer);
    }
}

/// Primes **both** destinations, runs `record` inside a compute pass, and copies
/// both back.
///
/// Both, on one submission, every time — which is the whole design. The question
/// this exercise asks is *which* buffer a dispatch reached, and a run that
/// primed or read only the buffer it expected could not tell a dispatch that
/// went to the other one from a dispatch that never ran. The barrier shape is
/// [`ComputeProbe::run`]'s, and for its reasons.
fn update_bind_group_dispatch(
    headless: &Headless,
    first: &Destination,
    second: &Destination,
    record: impl FnOnce(&mut dyn crcbl::hal::CommandEncoder),
) -> Result<(), HalError> {
    let device = headless.device.as_ref();
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("update bind group exercise"),
        queue: headless.queue,
    });
    let barrier = |buffer, from, to| crcbl::hal::BufferBarrier {
        buffer,
        from,
        to,
        queue_transfer: None,
    };
    let both = |from, to| {
        [
            barrier(first.buffer, from, to),
            barrier(second.buffer, from, to),
        ]
    };
    // `TransferSrc` as the source state is vacuous on the first run and is the
    // real prior use on the second — a buffer barrier carries no layout, so
    // naming a wider source scope than happened costs a stage mask and cannot be
    // wrong. [`ComputeProbe::run`] says the same at more length.
    encoder.pipeline_barrier(&Barriers {
        buffers: &both(ResourceState::TransferSrc, ResourceState::TransferDst),
        ..Barriers::default()
    });
    for destination in [first, second] {
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: destination.prime,
            src_offset: 0,
            dst: destination.buffer,
            dst_offset: 0,
            size: probe_bytes(),
        });
    }
    // `ShaderReadWrite` rather than `ShaderWrite`, for the reason
    // [`ComputeProbe::run`] gives: the barrier names what the *descriptor*
    // permits, and Slang emits no `NonReadable` for an `RWStructuredBuffer`.
    encoder.pipeline_barrier(&Barriers {
        buffers: &both(ResourceState::TransferDst, ResourceState::ShaderReadWrite),
        ..Barriers::default()
    });

    encoder.begin_compute_pass(&crcbl::hal::ComputePassDesc {
        label: Some("update bind group probe"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    record(encoder.as_mut());
    encoder.end_compute_pass();

    encoder.pipeline_barrier(&Barriers {
        buffers: &both(ResourceState::ShaderReadWrite, ResourceState::TransferSrc),
        ..Barriers::default()
    });
    for destination in [first, second] {
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: destination.buffer,
            src_offset: 0,
            dst: destination.staging,
            dst_offset: 0,
            size: probe_bytes(),
        });
    }

    let commands = encoder.finish()?;
    device
        .submit(headless.queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);
    Ok(())
}

/// Drives [`Capability::UpdateBindGroup`] and reports whether a descriptor
/// written into a live group is the descriptor the next dispatch used.
///
/// # Why this one needs its own fixture
///
/// [`ComputeProbe`] cannot answer it twice over. Its layout carries
/// [`BindingFlags::empty()`](crcbl::hal::BindingFlags) on every entry, which
/// `crcbl-vk` refuses a rewrite against per *layout* rather than per device; and
/// it owns one destination, while the observable here is which of **two** a
/// dispatch reached. So this builds the third compute fixture in the file: the
/// same committed `compute_probe.slang` and the same three-binding layout, with
/// the flag on binding 2 and a second destination beside the first.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// Two dispatches with one `update_bind_group` between them, and **both**
/// destinations primed with their own poison — [`UPDATE_POISON_FIRST`] and
/// [`UPDATE_POISON_SECOND`] — before each. The first dispatch runs with the group
/// as created, naming `first`; the update rewrites binding 2 to name `second`;
/// the second dispatch runs with nothing else changed. The four readings of that
/// second run are all distinct, which is what the two poisons buy:
///
/// * `first` still primed and `second` holding the squares — the rewrite decided
///   where the dispatch wrote. [`Exercise::Worked`].
/// * `first` holding the squares and `second` still primed — the call was
///   accepted and the dispatch went where it always went.
///   [`Exercise::SilentlyIgnored`], which is the failure the declaration exists
///   to catch.
/// * both still primed — nothing ran at all. A panic rather than an outcome: the
///   *first* dispatch is asserted before the update, so the fixture has already
///   shown this pipeline writes.
/// * anything else — the panic names which buffer disagreed and where.
///
/// # The flag is asked for directly, not inferred
///
/// [`Capability::UpdateBindGroup`] is the rewrite, not the flag: `crcbl-vk`
/// refuses a rewrite whose layout lacks
/// [`BindingFlags::UPDATE_AFTER_BIND`](crcbl::hal::BindingFlags::UPDATE_AFTER_BIND),
/// while `crcbl-mtl` declares the capability `Support::Yes` and refuses the flag
/// at layout creation. So the fixture asks for a layout carrying the flag first
/// and falls back to the flagless layout when the backend refuses the stronger
/// form; which form ran is printed rather than left silent.
///
/// # The update is issued between submissions, and the seam does not say whether
/// it could be issued anywhere else
///
/// Both dispatches are separate command buffers, each submitted and waited on,
/// with the rewrite in the gap. That is the only timing every backend agrees on,
/// and it is agreement rather than caution: `crcbl-mtl`'s `binding` module
/// states that an update does not reach a command buffer that already bound
/// the group's flat bindings — the values are copied onto the encoder when
/// `bind_group` runs — while a bindless table's shared address buffer reaches
/// a pending command buffer without its residency following. So on Metal a flat
/// binding's rewrite only ever shows up at the *next* bind, which is what the
/// second submission is.
///
/// What the seam says is narrower than what a caller needs, and the gap is worth
/// naming rather than working around silently.
/// [`Device::update_bind_group`](crcbl::hal::Device::update_bind_group) covers
/// exactly one timing: with `UPDATE_AFTER_BIND` the call "may be called while
/// command buffers referencing the group are pending". It says nothing about a
/// group updated while a command buffer that bound it is still *recording*, and
/// the backends would not agree if it did — `crcbl-dx12` writes descriptors
/// straight into the shader-visible heap a recorded bind already points at,
/// while `crcbl-mtl` copied the values onto the encoder and will not see the
/// write. A capability whose legal timing is unstated cannot be exercised
/// portably at that timing, so this drives the stated one.
///
/// Two further things the seam documents and two backends do not do, found while
/// writing this and left as findings rather than changed here: `crcbl-mtl` and
/// `crcbl-dx12` accept a rewrite against a layout with no `UPDATE_AFTER_BIND`,
/// where the seam documents [`HalError::Unsupported`] — and on Metal that is the
/// only kind of layout there is, so the documented rule would make its
/// `Support::Yes` describe a call that can never succeed.
///
/// # A refusal can arrive at four different points
///
/// `create_bind_group_layout` is the first, and it is where the flag is judged.
/// `create_bind_group` and `create_pipeline_layout` follow, because a backend
/// that gained the layout and not the group would refuse there.
/// `update_bind_group` itself is the fourth and is where `crcbl-webgpu` lands,
/// on immutable WebGPU bind groups. A backend
/// that defers its errors would refuse at
/// [`finish`](crcbl::hal::CommandEncoder::finish) instead, which
/// [`update_bind_group_dispatch`] returns rather than unwrapping. All of them
/// are [`Exercise::Refused`].
///
/// The shader module and the pipelines are the steps that panic instead: every
/// backend this suite runs already dispatches this exact artifact in
/// [`a_compute_dispatch_writes_the_values_it_was_asked_for`], so a refusal there
/// is a broken fixture rather than a capability answer.
pub(super) fn exercise_update_bind_group(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    // `UPDATE_AFTER_BIND` is asked for where a backend will take it, because it
    // is the stronger form of this capability — the rewrite happens while the
    // group is bound. Which backends those are is **asked, not inferred**.
    //
    // It used to be inferred from `DESCRIPTOR_INDEXING`, on the reasoning that a
    // bindless-capable backend supports update-after-bind too. They are separate
    // `BindingFlags` and the heuristic broke the moment one backend had one
    // without the other: `crcbl-mtl` gained bindless, took this branch, and
    // refused the flag — flat values are copied onto the encoder at bind time,
    // so a later write reaches nothing there, while a table's shared address
    // buffer reaches a pending command buffer without its residency following.
    // That scored a capability the backend genuinely supports as "declared
    // supported and refused it".
    //
    // So the layout is built with the flag and rebuilt without it if the
    // backend says no, and which form ran is printed rather than left silent.
    let strong = crcbl::hal::BindingFlags::UPDATE_AFTER_BIND;
    let flags = match device.create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
        label: Some("update bind group flag probe"),
        entries: &[crcbl::hal::BindGroupLayoutEntry {
            binding: 0,
            visibility: crcbl::hal::ShaderStages::COMPUTE,
            kind: crcbl::hal::BindingKind::StorageBuffer {
                read_only: false,
                dynamic: false,
                stride: size_of::<u32>() as u32,
            },
            count: 1,
            flags: strong,
        }],
    }) {
        Ok(layout) => {
            device.destroy_bind_group_layout(layout);
            println!("crcbl hal seam e2e: update_bind_group runs the UPDATE_AFTER_BIND form");
            strong
        }
        Err(_) => {
            println!(
                "crcbl hal seam e2e: this backend refuses UPDATE_AFTER_BIND, so update_bind_group \
                 runs the plain form — the capability is the rewrite, not the flag"
            );
            crcbl::hal::BindingFlags::empty()
        }
    };

    let params = staged_buffer(
        headless,
        "update bind group params",
        &crcbl::shaders::compute_probe::Params {
            count: PROBE_ELEMENTS,
        }
        .to_bytes(),
        BufferUsage::UNIFORM,
        ResourceState::ShaderRead,
    );
    let source_bytes: Vec<u8> = probe_source()
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let source = staged_buffer(
        headless,
        "update bind group source",
        &source_bytes,
        BufferUsage::STORAGE,
        ResourceState::ShaderRead,
    );
    let first = Destination::open(headless, "update bind group first", UPDATE_POISON_FIRST);
    let second = Destination::open(headless, "update bind group second", UPDATE_POISON_SECOND);

    // `compute_probe.slang`'s own three bindings, and the flag on the one this
    // exercise rewrites.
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
            flags,
        },
    ];

    let outcome = match device.create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
        label: Some("update bind group probe"),
        entries: &layout_entries,
    }) {
        Err(error) => Exercise::Refused(error),
        Ok(bind_group_layout) => {
            let group_entries = [
                crcbl::hal::BindGroupEntry {
                    binding: 0,
                    array_index: 0,
                    resource: crcbl::hal::BindingResource::whole_buffer(params),
                },
                crcbl::hal::BindGroupEntry {
                    binding: 1,
                    array_index: 0,
                    resource: crcbl::hal::BindingResource::whole_buffer(source),
                },
                crcbl::hal::BindGroupEntry {
                    binding: 2,
                    array_index: 0,
                    resource: crcbl::hal::BindingResource::whole_buffer(first.buffer),
                },
            ];
            let outcome = match device.create_bind_group(&crcbl::hal::BindGroupDesc {
                label: Some("update bind group probe"),
                layout: bind_group_layout,
                entries: &group_entries,
                variable_count: None,
            }) {
                Err(error) => Exercise::Refused(error),
                Ok(bind_group) => {
                    let set_layouts = [bind_group_layout];
                    let outcome =
                        match device.create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
                            label: Some("update bind group probe"),
                            bind_group_layouts: &set_layouts,
                            push_constants: None,
                        }) {
                            Err(error) => Exercise::Refused(error),
                            Ok(pipeline_layout) => {
                                let outcome = update_bind_group_rewrite(
                                    headless,
                                    &first,
                                    &second,
                                    bind_group,
                                    pipeline_layout,
                                );
                                // Borrowed by the call, not taken — exactly as
                                // the bind group below is.
                                device.destroy_pipeline_layout(pipeline_layout);
                                outcome
                            }
                        };
                    device.destroy_bind_group(bind_group);
                    outcome
                }
            };
            device.destroy_bind_group_layout(bind_group_layout);
            outcome
        }
    };

    second.destroy(device);
    first.destroy(device);
    device.destroy_buffer(source);
    device.destroy_buffer(params);
    outcome
}

/// The two dispatches and the rewrite between them, once the layout, the group
/// and the pipeline layout have all been accepted.
///
/// Split out of [`exercise_update_bind_group`] so the part that is about
/// `update_bind_group` is not four `match` arms deep in the part that is about
/// building a compute pipeline. Its caller destroys everything it is handed.
fn update_bind_group_rewrite(
    headless: &Headless,
    first: &Destination,
    second: &Destination,
    bind_group: crcbl::hal::BindGroupHandle,
    pipeline_layout: crcbl::hal::PipelineLayoutHandle,
) -> Exercise {
    let device = headless.device.as_ref();
    let module = device
        .create_shader_module(&crcbl::hal::ShaderModuleDesc {
            label: Some("compute_probe.slang"),
            spirv: crcbl::shaders::COMPUTE_PROBE.spirv(),
            wgsl: crcbl::shaders::COMPUTE_PROBE.wgsl(),
            msl: crcbl::shaders::COMPUTE_PROBE.msl(),
            dxil: &crcbl::shaders::COMPUTE_PROBE.dxil_containers(),
        })
        .expect("the committed shader is accepted");
    let entry_point = crcbl::shaders::COMPUTE_PROBE
        .entry_point(crcbl::shaders::Stage::Compute)
        .expect("the probe has exactly one compute entry point");
    let pipeline = device
        .create_compute_pipeline(&crcbl::hal::ComputePipelineDesc {
            label: Some("update bind group probe"),
            layout: pipeline_layout,
            compute: crcbl::hal::ShaderEntry {
                module,
                entry_point,
            },
            workgroup_size: [crcbl::shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
        })
        .expect("a compute pipeline");
    device.destroy_shader_module(module);

    let dispatch = |encoder: &mut dyn crcbl::hal::CommandEncoder| {
        encoder.bind_compute_pipeline(pipeline);
        // Inside the pass, because the open scope is the only signal the seam
        // gives the backend about which bind point a group is for.
        encoder.bind_group(0, bind_group, &[], pipeline_layout);
        encoder.dispatch(PROBE_GROUPS, 1, 1);
    };
    let squares = probe_expected(PROBE_ELEMENTS);

    let outcome = match update_bind_group_dispatch(headless, first, second, dispatch) {
        Err(error) => Exercise::Refused(error),
        Ok(()) => {
            // **The fixture asserts itself before it asserts the capability.**
            // Every reading below is "which buffer did the dispatch reach", and
            // that question is only meaningful once this dispatch is known to
            // reach one.
            assert_probe(
                &first.read(headless),
                &squares,
                "before the rewrite, the buffer the group was created naming",
            );
            let before_second = second.read(headless);
            assert!(
                second.untouched(&before_second),
                "before the rewrite, the buffer the group does not name yet already holds {:#010x?} \
                 where {:#010x} was primed. Nothing has rewritten anything at this point, so this \
                 is the fixture writing to the wrong buffer rather than a capability answer.",
                &before_second[..4],
                second.poison
            );

            match device.update_bind_group(
                bind_group,
                &[crcbl::hal::BindGroupEntry {
                    binding: 2,
                    array_index: 0,
                    resource: crcbl::hal::BindingResource::whole_buffer(second.buffer),
                }],
            ) {
                Err(error) => Exercise::Refused(error),
                Ok(()) => match update_bind_group_dispatch(headless, first, second, dispatch) {
                    Err(error) => Exercise::Refused(error),
                    Ok(()) => update_bind_group_verdict(headless, first, second, &squares),
                },
            }
        }
    };

    device.destroy_compute_pipeline(pipeline);
    outcome
}

/// Reads both destinations after the second dispatch and says which of the four
/// readings it is.
fn update_bind_group_verdict(
    headless: &Headless,
    first: &Destination,
    second: &Destination,
    squares: &[u32],
) -> Exercise {
    let after_first = first.read(headless);
    let after_second = second.read(headless);
    let first_untouched = first.untouched(&after_first);
    let second_untouched = second.untouched(&after_second);

    if first_untouched && after_second == squares {
        Exercise::Worked
    } else if second_untouched && after_first == squares {
        // The rewrite was accepted and the dispatch went where it always went.
        eprintln!(
            "crcbl hal seam e2e: after update_bind_group the dispatch still wrote the buffer the \
             group was created naming, and the buffer it was rewritten onto still holds \
             {:#010x}",
            second.poison
        );
        Exercise::SilentlyIgnored
    } else if first_untouched && second_untouched {
        panic!(
            "neither destination was written by the second dispatch: the first still holds \
             {:#010x} and the second still holds {:#010x}. The first dispatch wrote its \
             destination — that is asserted above — so this is not a pipeline that does nothing; \
             the rewrite pointed binding 2 somewhere neither of these buffers is.",
            first.poison, second.poison
        )
    } else {
        panic!(
            "the second dispatch left a reading none of the three outcomes describes. The first \
             destination begins {:#010x?} (primed with {:#010x}) and the second begins {:#010x?} \
             (primed with {:#010x}); both were expected to be either their own primer throughout \
             or the squares beginning {:#010x?}. Two destinations written, or one written \
             partially, is a rewrite that reached the descriptor and named the wrong range.",
            &after_first[..4],
            first.poison,
            &after_second[..4],
            second.poison,
            &squares[..4],
        )
    }
}

// --- the bindless path -----------------------------------------------------

/// The word every element of the bindless destination holds before the dispatch.
///
/// [`FILL_POISON`]'s job for this exercise, and a different value from it, from
/// [`PUSH_CONSTANT_POISON`] and from every word the source buffers hold, so that
/// "this destination was never written" stays separable from "the shader wrote
/// it" and from "some other exercise's primer reached it".
const BINDLESS_POISON: u32 = 0xB0B0_0B0B;

/// Descriptors the array binding declares room for, against the
/// `SOURCE_COUNT` the bind group actually uses.
///
/// **The shader's own capacity, and it has to be exactly that.**
/// `bindless_probe.slang` declares a sized array inside a `ParameterBlock` —
/// Metal refuses an unbounded one outright — and Vulkan's rule for a sized array
/// is that it be no larger than its binding's `descriptorCount`. A layout
/// declaring fewer would describe a shader other than the one dispatched below,
/// so this is read from the shader rather than chosen here.
///
/// It is still a *ceiling*:
/// [`BindingFlags::VARIABLE_COUNT`](crcbl::hal::BindingFlags::VARIABLE_COUNT)
/// makes the layout's count the upper bound and
/// [`BindGroupDesc::variable_count`](crcbl::hal::BindGroupDesc) the length the
/// group chooses inside it, and the group below chooses `SOURCE_COUNT`. A
/// ceiling equal to the length would be satisfied by a backend that ignored the
/// field and sized the array from the layout, which is exactly the fixed-array
/// downgrade this capability separates out — the two assertions under this are
/// what keep them apart.
const BINDLESS_CEILING: u32 = crcbl::shaders::bindless_probe::SOURCE_CAPACITY;

const _: () = assert!(
    BINDLESS_CEILING > crcbl::shaders::bindless_probe::SOURCE_COUNT,
    "the layout's ceiling and the group's length are the same number, so a backend that ignored \
     variable_count and sized the array from its layout would pass this exercise"
);

const _: () = assert!(
    // Strictly less, which on integers is `BINDLESS_CEILING + 1 <=` and is the
    // spelling the linter leaves alone: the one buffer of headroom is the
    // destination's, in the set beside this one.
    BINDLESS_CEILING < crcbl::hal::PORTABLE_STORAGE_BUFFERS_PER_STAGE,
    "the array's ceiling plus the destination is more storage buffers in one stage than a WebGPU \
     device guarantees, so this layout is one a portable backend may refuse for a reason that has \
     nothing to do with bindless"
);

/// Word `word` of source buffer `source`, as the caller writes it and as the
/// shader must read it back.
///
/// **Distinct across every source *and* every word**, which is what makes the
/// two failure modes separable. A backend that bound the array's first
/// descriptor for every index — the flat-argument-table shape — returns source
/// 0's block four times over; one that read each buffer at the wrong offset
/// returns the right source with its words rotated. A constant per buffer would
/// hide the second and a constant everywhere would hide both.
///
/// The high byte is a fixed tag so that no word can collide with
/// [`BINDLESS_POISON`] or be zero, which the two `SilentlyIgnored` arms below
/// depend on.
const fn bindless_word(source: u32, word: u32) -> u32 {
    0xBD00_0000 | (source << 8) | word
}

// The premise both `SilentlyIgnored` arms rest on, checked at compile time
// because every side is a constant. A source word equal to the poison would make
// a dispatch that never ran read back as one that worked, and a source word of
// zero would do the same for an array whose descriptors delivered nothing.
const _: () = {
    let mut source = 0;
    while source < crcbl::shaders::bindless_probe::SOURCE_COUNT {
        let mut word = 0;
        while word < crcbl::shaders::bindless_probe::WORDS_PER_SOURCE {
            assert!(
                bindless_word(source, word) != BINDLESS_POISON,
                "a source word equals BINDLESS_POISON, so a dispatch that never ran and one that \
                 read the array are no longer distinguishable"
            );
            assert!(
                bindless_word(source, word) != 0,
                "a source word is zero, so an array that delivered nothing and one that was read \
                 are no longer distinguishable"
            );
            word += 1;
        }
        source += 1;
    }
};

/// What the destination must hold when every descriptor was read from the buffer
/// the group put in it.
fn bindless_expected() -> Vec<u32> {
    use crcbl::shaders::bindless_probe::{
        SOURCE_COUNT,
        WORDS_PER_SOURCE,
    };
    (0..SOURCE_COUNT)
        .flat_map(|source| (0..WORDS_PER_SOURCE).map(move |word| bindless_word(source, word)))
        .collect()
}

/// Drives [`Capability::BindlessDescriptorArray`](crcbl::hal::Capability::BindlessDescriptorArray)
/// and reports whether the words a shader read out of a descriptor array are the
/// words the caller put in its descriptors.
///
/// # Why this one needs its own fixture, and its own shader
///
/// Nothing else here can answer it. Every other layout in this file is a fixed
/// list of scalar bindings, and — until `bindless_probe.slang` — no committed
/// artifact declared a resource array at all: every `Texture2DArray` in
/// `crcbl-shaders` is one layered image rather than an array of descriptors, no
/// committed SPIR-V declared `RuntimeDescriptorArray`, and no WGSL contained
/// `binding_array`. So the capability was `Unexercised` while every backend
/// declared an answer for it.
///
/// The layout is the capability's own definition: a
/// [`BindingFlags::VARIABLE_COUNT`](crcbl::hal::BindingFlags::VARIABLE_COUNT)
/// entry declaring a [`BINDLESS_CEILING`] it does not fill, and a
/// [`BindGroupDesc::variable_count`](crcbl::hal::BindGroupDesc) choosing the
/// length inside it. It is the only entry of its own bind group, because the
/// shader declares the array inside a `ParameterBlock` and Slang gives such a
/// block a descriptor set to itself — so this exercise builds **two** groups,
/// the destination at set 0 and the table at set 1, and the array is trivially
/// both the last entry and the highest binding number
/// `crcbl_hal::BindGroupLayoutDesc::check_entries` requires it to be.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// The destination is primed with [`BINDLESS_POISON`] through a copy from a host
/// buffer — a copy rather than a `fill_buffer`, for the reason
/// [`ComputeProbe::run`] gives — and each of the array's descriptors gets a
/// **different** buffer holding [`bindless_word`]'s pattern. Then one workgroup
/// per descriptor is dispatched and the destination is read back:
///
/// * the pattern — every descriptor was read from its own buffer, at the right
///   offsets. [`Exercise::Worked`].
/// * [`BINDLESS_POISON`] throughout — the prime landed and the dispatch produced
///   nothing at all. [`Exercise::SilentlyIgnored`].
/// * zeros throughout — the prime was overwritten, so the shader ran, and every
///   descriptor it read delivered nothing. [`Exercise::SilentlyIgnored`] as
///   well, because both are the seam accepting a request and changing nothing
///   observable.
/// * anything else — the array was bound wrongly, and the panic names the first
///   element that disagreed and what the two most likely shapes look like.
///
/// # A refusal can arrive at four different points
///
/// `crcbl-mtl` **used to** refuse every
/// [`BindingFlags`](crcbl::hal::BindingFlags) here and no longer does: it binds
/// the table as a Metal argument buffer of device addresses, and refuses only
/// the flags it genuinely cannot serve. `crcbl-webgpu` refuses because WebGPU
/// has no binding arrays at all. A backend that
/// accepted the layout and not the group would refuse at `create_bind_group` —
/// which is where they also refuse `variable_count` — and one that defers
/// its errors would refuse at [`finish`](crcbl::hal::CommandEncoder::finish), so
/// every step is matched rather than the first alone.
///
/// The shader module is the one step that panics instead, for
/// [`exercise_push_constants_on_compute`]'s reason: it is reached only after the
/// layout was accepted, which no backend without descriptor arrays gets to.
pub(super) fn exercise_bindless_descriptor_array(headless: &Headless) -> Exercise {
    use crcbl::shaders::bindless_probe::{
        DESTINATION_BYTES,
        SOURCE_BYTES,
        SOURCE_COUNT,
    };

    let device = headless.device.as_ref();

    let prime = device
        .create_buffer(&BufferDesc {
            label: Some("bindless prime"),
            size: DESTINATION_BYTES,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    let primer: Vec<u8> = core::iter::repeat_n(BINDLESS_POISON, bindless_expected().len())
        .flat_map(u32::to_le_bytes)
        .collect();
    device
        .write_buffer(prime, 0, &primer)
        .expect("a host-upload buffer is what write_buffer is for");

    let destination = device
        .create_buffer(&BufferDesc {
            label: Some("bindless destination"),
            size: DESTINATION_BYTES,
            usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local buffer");
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("bindless readback"),
            size: DESTINATION_BYTES,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");

    // One buffer per descriptor, each with its own contents. Distinct buffers
    // rather than one buffer at four offsets: two descriptors resolving to the
    // same object would let a backend that dropped one of them still look
    // correct.
    let upload = device
        .create_buffer(&BufferDesc {
            label: Some("bindless source upload"),
            size: SOURCE_BYTES * u64::from(SOURCE_COUNT),
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    let source_bytes: Vec<u8> = bindless_expected()
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    device
        .write_buffer(upload, 0, &source_bytes)
        .expect("write");
    let sources: Vec<crcbl::hal::BufferHandle> = (0..SOURCE_COUNT)
        .map(|index| {
            device
                .create_buffer(&BufferDesc {
                    label: Some(&format!("bindless source {index}")),
                    size: SOURCE_BYTES,
                    usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
                    memory: MemoryLocation::DeviceLocal,
                })
                .expect("a device-local buffer")
        })
        .collect();

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("bindless upload"),
        queue: headless.queue,
    });
    for (index, source) in sources.iter().enumerate() {
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: upload,
            src_offset: SOURCE_BYTES * index as u64,
            dst: *source,
            dst_offset: 0,
            size: SOURCE_BYTES,
        });
    }
    let barriers: Vec<crcbl::hal::BufferBarrier> = sources
        .iter()
        .map(|source| crcbl::hal::BufferBarrier {
            buffer: *source,
            from: ResourceState::TransferDst,
            to: ResourceState::ShaderRead,
            queue_transfer: None,
        })
        .collect();
    encoder.pipeline_barrier(&Barriers {
        buffers: &barriers,
        ..Barriers::default()
    });
    let commands = encoder.finish().expect("recording succeeded");
    device
        .submit(headless.queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);
    device.destroy_buffer(upload);

    // **Two layouts, because the shader's array is a `ParameterBlock`.** Slang
    // gives such a block a descriptor set of its own, so the committed
    // artifacts put `destination` at set 0 binding 0 and the table at set 1
    // binding 0 — `crcbl_shaders::bindless_probe` records it per target. The
    // array is therefore the only entry of its own layout, which satisfies
    // `check_entries`' rule that a `VARIABLE_COUNT` entry be both last in its
    // slice and its highest binding number without the two competing for one
    // set.
    let destination_entries = [crcbl::hal::BindGroupLayoutEntry {
        binding: 0,
        visibility: crcbl::hal::ShaderStages::COMPUTE,
        kind: crcbl::hal::BindingKind::StorageBuffer {
            read_only: false,
            dynamic: false,
            stride: size_of::<u32>() as u32,
        },
        count: 1,
        flags: crcbl::hal::BindingFlags::empty(),
    }];
    let table_entries = [crcbl::hal::BindGroupLayoutEntry {
        binding: 0,
        visibility: crcbl::hal::ShaderStages::COMPUTE,
        kind: crcbl::hal::BindingKind::StorageBuffer {
            read_only: true,
            dynamic: false,
            stride: size_of::<u32>() as u32,
        },
        count: BINDLESS_CEILING,
        // `VARIABLE_COUNT` alone. `PARTIALLY_BOUND` would say the shader may
        // read a descriptor the group never wrote, and this group writes
        // every descriptor it declares — declaring it would widen what a
        // backend is allowed to leave uninitialised without widening
        // anything this exercise observes, and reading an unwritten
        // descriptor is undefined rather than wrong.
        flags: crcbl::hal::BindingFlags::VARIABLE_COUNT,
    }];
    // The destination's layout carries no `BindingFlags` at all, so a backend
    // that refuses this capability refuses the *second* one — which is why the
    // first is not matched: a failure there would be a plain storage buffer
    // being refused, which every other exercise in this file would have caught
    // first.
    let destination_layout = device
        .create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
            label: Some("bindless destination"),
            entries: &destination_entries,
        })
        .expect("a layout holding one storage buffer");
    let outcome = match device.create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
        label: Some("bindless probe"),
        entries: &table_entries,
    }) {
        Err(error) => Exercise::Refused(error),
        Ok(table_layout) => {
            let destination_group = device
                .create_bind_group(&crcbl::hal::BindGroupDesc {
                    label: Some("bindless destination"),
                    layout: destination_layout,
                    entries: &[crcbl::hal::BindGroupEntry {
                        binding: 0,
                        array_index: 0,
                        resource: crcbl::hal::BindingResource::whole_buffer(destination),
                    }],
                    variable_count: None,
                })
                .expect("a group holding one storage buffer");
            let table_entries: Vec<crcbl::hal::BindGroupEntry> = sources
                .iter()
                .enumerate()
                .map(|(index, source)| crcbl::hal::BindGroupEntry {
                    binding: 0,
                    // The whole bindless write path in one field: one entry per
                    // descriptor, each naming which element of the array it
                    // fills.
                    array_index: index as u32,
                    resource: crcbl::hal::BindingResource::whole_buffer(*source),
                })
                .collect();
            let outcome = match device.create_bind_group(&crcbl::hal::BindGroupDesc {
                label: Some("bindless probe"),
                layout: table_layout,
                entries: &table_entries,
                // Below `BINDLESS_CEILING`: the length is chosen here, which is
                // what the capability is.
                variable_count: Some(SOURCE_COUNT),
            }) {
                Err(error) => Exercise::Refused(error),
                Ok(table_group) => {
                    let outcome = bindless_dispatch(
                        headless,
                        [destination_layout, table_layout],
                        [destination_group, table_group],
                        prime,
                        destination,
                        staging,
                    );
                    device.destroy_bind_group(table_group);
                    outcome
                }
            };
            device.destroy_bind_group(destination_group);
            device.destroy_bind_group_layout(table_layout);
            outcome
        }
    };
    device.destroy_bind_group_layout(destination_layout);

    for source in sources {
        device.destroy_buffer(source);
    }
    device.destroy_buffer(staging);
    device.destroy_buffer(destination);
    device.destroy_buffer(prime);
    outcome
}

/// Builds the pipeline over both set layouts, binds both groups, dispatches one
/// workgroup per bound descriptor, and says which of the outcomes the readback
/// is.
///
/// `set_layouts` and `bind_groups` are in set order — the destination at 0 and
/// the descriptor table at 1 — because that is the order a pipeline layout
/// numbers them in and the order the shader's artifacts declare.
///
/// Split out of [`exercise_bindless_descriptor_array`] so that the buffers and
/// the descriptor array — which is what that function is about — are not
/// interleaved with a pipeline every other compute exercise here also builds.
fn bindless_dispatch(
    headless: &Headless,
    set_layouts: [crcbl::hal::BindGroupLayoutHandle; 2],
    bind_groups: [crcbl::hal::BindGroupHandle; 2],
    prime: crcbl::hal::BufferHandle,
    destination: crcbl::hal::BufferHandle,
    staging: crcbl::hal::BufferHandle,
) -> Exercise {
    use crcbl::shaders::bindless_probe::{
        DESTINATION_BYTES,
        SOURCE_COUNT,
        WORKGROUP_SIZE,
    };

    let device = headless.device.as_ref();
    // Set 0 then set 1, in the order the artifacts number them: the
    // destination, then the descriptor table the `ParameterBlock` moved into a
    // set of its own.
    let pipeline_layout = match device.create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
        label: Some("bindless probe"),
        bind_group_layouts: &set_layouts,
        push_constants: None,
    }) {
        Err(error) => return Exercise::Refused(error),
        Ok(pipeline_layout) => pipeline_layout,
    };

    let module = device
        .create_shader_module(&crcbl::hal::ShaderModuleDesc {
            label: Some("bindless_probe.slang"),
            spirv: crcbl::shaders::BINDLESS_PROBE.spirv(),
            // `wgsl` is `None`, and that is the artifact rather than an
            // omission: `crcbl-webgpu` refuses this layout above and could
            // never reach here. The MSL is real — the shader's
            // array is a bounded `ParameterBlock` precisely so that Metal has
            // something loadable — and this line is now taken, because
            // `crcbl-mtl` binds the table as an argument buffer.
            wgsl: crcbl::shaders::BINDLESS_PROBE.wgsl(),
            msl: crcbl::shaders::BINDLESS_PROBE.msl(),
            dxil: &crcbl::shaders::BINDLESS_PROBE.dxil_containers(),
        })
        .expect(
            "this backend accepted a VARIABLE_COUNT layout and then refused the committed \
             bindless_probe artifact — that is a fixture problem rather than a capability answer",
        );
    let entry_point = crcbl::shaders::BINDLESS_PROBE
        .entry_point(crcbl::shaders::Stage::Compute)
        .expect("the probe has exactly one compute entry point");
    let outcome = match device.create_compute_pipeline(&crcbl::hal::ComputePipelineDesc {
        label: Some("bindless probe"),
        layout: pipeline_layout,
        compute: crcbl::hal::ShaderEntry {
            module,
            entry_point,
        },
        workgroup_size: [WORKGROUP_SIZE, 1, 1],
    }) {
        Err(error) => Exercise::Refused(error),
        Ok(pipeline) => {
            let read = primed_dispatch(
                headless,
                prime,
                destination,
                staging,
                DESTINATION_BYTES,
                |e| {
                    e.bind_compute_pipeline(pipeline);
                    for (set, group) in bind_groups.iter().enumerate() {
                        e.bind_group(set as u32, *group, &[], pipeline_layout);
                    }
                    // One workgroup per bound descriptor: the shader takes its
                    // array index from `SV_GroupID`, which is the dynamically
                    // uniform value descriptor indexing is defined for.
                    e.dispatch(SOURCE_COUNT, 1, 1);
                },
            );
            device.destroy_compute_pipeline(pipeline);
            match read {
                Err(error) => Exercise::Refused(error),
                Ok(words) => bindless_outcome(&words),
            }
        }
    };
    device.destroy_shader_module(module);
    device.destroy_pipeline_layout(pipeline_layout);
    outcome
}

/// Which outcome a bindless readback is.
fn bindless_outcome(words: &[u32]) -> Exercise {
    let want = bindless_expected();
    if words == want.as_slice() {
        return Exercise::Worked;
    }
    if words.iter().all(|word| *word == BINDLESS_POISON) {
        eprintln!(
            "crcbl hal seam e2e: the destination still holds {BINDLESS_POISON:#010x} throughout, \
             so the dispatch wrote nothing at all"
        );
        return Exercise::SilentlyIgnored;
    }
    if words.iter().all(|word| *word == 0) {
        eprintln!(
            "crcbl hal seam e2e: the dispatch overwrote the prime with zeros, so the shader ran \
             and every descriptor it read through the array delivered nothing"
        );
        return Exercise::SilentlyIgnored;
    }

    use crcbl::shaders::bindless_probe::WORDS_PER_SOURCE;
    let index = words
        .iter()
        .zip(&want)
        .position(|(got, expected)| got != expected)
        .expect("the two agree word for word only on the arm above");
    let block = index as u32 / WORDS_PER_SOURCE;
    let flat = words
        .as_chunks::<{ WORDS_PER_SOURCE as usize }>()
        .0
        .iter()
        .all(|chunk| chunk == &want[..WORDS_PER_SOURCE as usize]);
    panic!(
        "element {index} of the destination came back {:#010x} where {:#010x} was written into \
         descriptor {block}'s own buffer. The dispatch left {words:#010x?} against \
         {want:#010x?}.\n  Every word here came out of the descriptor array and landed somewhere \
         the array did not put it, which is a wrong picture with a clean log. \
         {}",
        words[index],
        want[index],
        if flat {
            "Every block holds the FIRST descriptor's words, which is the flat-argument-table \
             shape: the array's index was dropped and one descriptor answered for all of them."
        } else {
            "The blocks differ from each other, so the array was indexed — a descriptor was \
             filled from the wrong buffer, or a buffer was read at the wrong offset."
        },
    )
}

/// Drives [`Capability::StorageImageBinding`](crcbl::hal::Capability::StorageImageBinding):
/// a layout holding [`BindingKind::StorageImage`](crcbl::hal::BindingKind::StorageImage)
/// entries, and a pipeline layout over it.
///
/// **A LAYOUT AND NOT A DISPATCH, WHICH IS WHAT THE CAPABILITY SAYS IT IS.** Its
/// own words are "a `BindingKind::StorageImage` entry in a bind group layout …
/// so the layout cannot be built at all, rather than the binding merely being
/// slower" — the refusal it exists to describe arrives at layout creation, on
/// every backend that has one, and a shader that writes through the binding
/// would be observing something the capability does not claim. No committed
/// artifact declares a storage image in any case: neither the `.slang` sources
/// nor the WGSL the WebGPU path carries has one, so a dispatch here would need a
/// fifth shader before it could assert anything.
///
/// **The pipeline layout is what stops this asserting that a handle came back.**
/// `create_bind_group_layout` on a backend that streams its commands answers
/// `Ok` without a device having seen the descriptor, so building the layout
/// alone would be the "every return value said success" shape the declaration
/// test exists to catch. A pipeline layout is where D3D12 serialises the root
/// signature the descriptor ranges went into and where Vulkan and Metal size
/// their tables, so it is the first call that must read the entry to succeed.
///
/// **Two entries, so neither new field is dead.** One writable `D2` slot and one
/// read-only `D2Array` one, in two different formats — a mapping that dropped
/// the `view_type` or the `format` still builds this layout, but a backend that
/// went on to disagree with the bound view about either would have nothing here
/// to disagree *with* if both entries were the same.
///
/// [`Format::Rgba8Unorm`] and [`Format::Rgba16Float`] are the two formats every
/// backend allows as a storage texture, WebGPU included — its list excludes
/// every sRGB, depth and block-compressed format, and the seam's remaining
/// colour formats are gated behind WebGPU features `crcbl_hal::Features` has no
/// bit to ask for.
pub(super) fn exercise_storage_image_binding(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let entries = [
        crcbl::hal::BindGroupLayoutEntry {
            binding: 0,
            visibility: crcbl::hal::ShaderStages::COMPUTE,
            kind: crcbl::hal::BindingKind::StorageImage {
                read_only: false,
                view_type: ImageViewType::D2,
                format: Format::Rgba8Unorm,
            },
            count: 1,
            flags: crcbl::hal::BindingFlags::empty(),
        },
        crcbl::hal::BindGroupLayoutEntry {
            binding: 1,
            visibility: crcbl::hal::ShaderStages::COMPUTE,
            kind: crcbl::hal::BindingKind::StorageImage {
                read_only: true,
                view_type: ImageViewType::D2Array,
                format: Format::Rgba16Float,
            },
            count: 1,
            flags: crcbl::hal::BindingFlags::empty(),
        },
    ];

    let layout = match device.create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
        label: Some("storage image binding exercise"),
        entries: &entries,
    }) {
        Ok(layout) => layout,
        // The capability's refusal is `Unsupported` and nothing else. An
        // `InvalidDescriptor` here would be this exercise writing a layout the
        // seam's own rules reject, which is a broken test rather than a backend
        // declining a capability — and reporting it as a refusal would let a
        // `Support::No` be satisfied by a typo.
        Err(error @ HalError::Unsupported { .. }) => return Exercise::Refused(error),
        Err(error) => panic!(
            "a two-entry storage-image layout was refused with {error}, and \
             Capability::StorageImageBinding is declared through HalError::Unsupported. Either \
             this exercise builds a layout the seam rejects for an unrelated reason, or the \
             backend is reporting a capability refusal under the wrong error."
        ),
    };

    let set_layouts = [layout];
    let outcome = match device.create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
        label: Some("storage image binding exercise"),
        bind_group_layouts: &set_layouts,
        push_constants: None,
    }) {
        Ok(pipeline_layout) => {
            device.destroy_pipeline_layout(pipeline_layout);
            Exercise::Worked
        }
        Err(error @ HalError::Unsupported { .. }) => Exercise::Refused(error),
        Err(error) => panic!(
            "the bind group layout was built and the pipeline layout over it was refused with \
             {error}. A backend that accepts a storage-image entry and then cannot put it in a \
             root signature or an argument table has declared something it does not do."
        ),
    };

    device.destroy_bind_group_layout(layout);
    outcome
}

/// **A `SamplerDesc` with anisotropy above `1.0`** — which is what
/// [`Capability::SamplerAnisotropy`](crcbl::hal::Capability::SamplerAnisotropy)
/// says it is, and the whole of it.
///
/// # This is narrower than it looks, and that is the point
///
/// It was unexercised for a long time on the reasoning that "the observable is a
/// filtered texel", needing a shader that samples a minified texture at a
/// grazing angle. That argues against a *different* capability — one about
/// filtering quality — and the enum does not define this one that way. It is the
/// same correction [`exercise_storage_image_binding`] came out of: the row was
/// about the layout, not about a shader reading it.
///
/// # What actually makes this a check rather than "a handle came back"
///
/// Three things, and none of them needs a texel:
///
/// * **The limit has to agree with the claim.** A backend declaring support must
///   report a [`Limits::max_sampler_anisotropy`](crcbl::hal::Limits) above
///   `1.0`; one is the value that *disables* anisotropy, so a device claiming the
///   capability and capping it at one has claimed something it cannot do. That
///   is a disagreement between two seam surfaces, and it is exactly the shape a
///   backend gets wrong by reporting a feature bit it never wired to a limit.
/// * **Validation is the observer for the accepting case.** This suite runs
///   under the Vulkan validation layers in CI, where creating a sampler with
///   `anisotropyEnable` on a device that did not enable `samplerAnisotropy` is
///   an error rather than a silent pass — so a backend that shrugs and hands back
///   a handle it should have refused is caught by the layer, not by an
///   assertion here that could not see it.
/// * **The refusing case is checked in full.** A backend declaring no support
///   must refuse the descriptor, and the driver holds it to
///   [`HalError::Unsupported`] like every other row.
///
/// What it still does not assert is that the sampler *filters* anisotropically.
/// That is a golden's job and it is one no backend-agnostic suite can do without
/// a committed texture-sampling artifact per backend; see the module header.
pub(super) fn exercise_sampler_anisotropy(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let limit = device.caps().limits.max_sampler_anisotropy;

    // Asked for at the device's own cap rather than at a number written here: the
    // descriptor documents itself as capped by that limit, so a constant would be
    // testing this suite's guess about the hardware on any device that reports
    // less.
    //
    // **Except where the cap is 1.0, which is the value that turns anisotropy
    // off.** A device that cannot filter anisotropically reports exactly that,
    // so asking at its cap asks for no anisotropy at all — the call succeeds
    // having done nothing, and this reported a silent drop for a backend that
    // was behaving correctly. The capability under exercise is anisotropic
    // filtering, so the value asked for has to be one that turns it on, and on
    // such a device the seam requires that to be refused.
    let asked = if limit > ANISOTROPY_OFF {
        limit
    } else {
        ANISOTROPY_OFF + 1.0
    };
    let sampler = match device.create_sampler(&SamplerDesc {
        label: Some("anisotropy exercise"),
        anisotropy: asked,
        ..SamplerDesc::default()
    }) {
        Ok(sampler) => sampler,
        Err(error) => return Exercise::Refused(error),
    };
    device.destroy_sampler(sampler);

    // The cross-check, and it runs only on the accepting path because a backend
    // that refused has already answered. Getting here with a cap of 1.0 means
    // the backend accepted a value above the ceiling it reported, on a device
    // it says cannot filter anisotropically — the request went somewhere and
    // did nothing.
    if limit <= ANISOTROPY_OFF {
        eprintln!(
            "crcbl hal seam e2e: this device caps anisotropy at {limit}, which is the value that \
             disables it, and {asked}x was accepted anyway"
        );
        return Exercise::SilentlyIgnored;
    }
    Exercise::Worked
}
