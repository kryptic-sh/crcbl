//! Bind group layouts, bind groups and dynamic offsets.

use super::*;

/// Vulkan permits a runtime-sized array only on the **highest-numbered** binding
/// of a set, and both backends additionally require it to be the last element of
/// the slice so "the variable binding is `entries.last()`" is a true reading.
/// The seam doc now states both halves; this pins them.
#[test]
fn variable_count_must_be_the_last_and_highest_binding() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let plain = BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::FRAGMENT,
        kind: BindingKind::Sampler { comparison: false },
        count: 4,
        flags: crate::BindingFlags::empty(),
    };
    let bindless = BindGroupLayoutEntry {
        binding: 1,
        visibility: ShaderStages::FRAGMENT,
        kind: BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        },
        count: 1 << 16,
        flags: crate::BindingFlags::VARIABLE_COUNT | crate::BindingFlags::PARTIALLY_BOUND,
    };
    let error = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: None,
            entries: &[bindless, plain],
        })
        .expect_err("VARIABLE_COUNT must come last");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    // Last in the slice but *not* the highest binding number: Vulkan refuses
    // this, and the null backend used to accept it.
    let error = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: None,
            entries: &[
                BindGroupLayoutEntry {
                    binding: 7,
                    ..plain
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    ..bindless
                },
            ],
        })
        .expect_err("VARIABLE_COUNT must be the highest binding number");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    assert!(
        device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: None,
                entries: &[plain, bindless],
            })
            .is_ok()
    );
}

/// A duplicated binding number is a caller bug `crcbl-vk` names and the null
/// backend used to wave through.
#[test]
fn a_duplicated_binding_number_is_refused() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let entry = BindGroupLayoutEntry {
        binding: 3,
        visibility: ShaderStages::FRAGMENT,
        kind: BindingKind::Sampler { comparison: false },
        count: 1,
        flags: crate::BindingFlags::empty(),
    };
    let error = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: None,
            entries: &[entry, entry],
        })
        .expect_err("binding 3 twice");
    assert!(error.to_string().contains("twice"), "{error}");
}

// --- validation the null backend used to skip --------------------------------
//
// The null backend is documented as the reference validator the graph suite
// runs against, so anything it accepts that `crcbl-vk` rejects lets CI
// green-light a command stream Vulkan refuses. These pin the gaps closed.

/// A bind group must be checked against the layout it claims to conform to:
/// the binding must exist, the array index must be inside it, and the resource
/// must be the right *kind*. None of that used to happen here.
#[test]
fn a_bind_group_is_checked_against_its_layout() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);

    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("frame"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::ALL,
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
                count: 2,
                flags: crate::BindingFlags::empty(),
            }],
        })
        .expect("set layout");
    let buffer = device
        .create_buffer(&BufferDesc {
            label: None,
            size: 64,
            usage: crate::BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    let sampler = device
        .create_sampler(&crate::SamplerDesc::default())
        .expect("sampler");

    let entry = |binding, array_index, resource| BindGroupEntry {
        binding,
        array_index,
        resource,
    };
    fn group<'a>(
        layout: crate::BindGroupLayoutHandle,
        entries: &'a [BindGroupEntry],
    ) -> BindGroupDesc<'a> {
        BindGroupDesc {
            label: None,
            layout,
            entries,
            variable_count: None,
        }
    }

    device
        .create_bind_group(&group(
            layout,
            &[entry(0, 1, crate::BindingResource::whole_buffer(buffer))],
        ))
        .expect("index 1 of a two-element binding is in range");

    let error = device
        .create_bind_group(&group(
            layout,
            &[entry(7, 0, crate::BindingResource::whole_buffer(buffer))],
        ))
        .expect_err("binding 7 is not declared");
    assert!(error.to_string().contains("does not declare"), "{error}");

    let error = device
        .create_bind_group(&group(
            layout,
            &[entry(0, 2, crate::BindingResource::whole_buffer(buffer))],
        ))
        .expect_err("index 2 of a two-element binding is out of range");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    let error = device
        .create_bind_group(&group(
            layout,
            &[entry(0, 0, crate::BindingResource::Sampler(sampler))],
        ))
        .expect_err("a sampler cannot fill a storage-buffer binding");
    assert!(error.to_string().contains('0'), "{error}");
}

/// **A host-visible buffer cannot fill a binding a shader writes**, and it can
/// still fill every read-only one.
///
/// The seam rule [`MemoryLocation`] states: D3D12's upload and readback heaps
/// admit no unordered access view, so the combination the other three backends
/// permit is one that removes a D3D12 device. `crcbl-dx12` refuses it at the
/// view it would have built; the null backend refuses the class, so a call site
/// meets it in the no-GPU suite instead of on a WARP run.
///
/// The read-only half is the assertion that keeps the refusal honest. Every
/// uniform block and every staged instance and material table in the engine is a
/// host-visible buffer behind a read-only binding, so a check that refused those
/// too would take the engine down rather than the bug.
#[test]
fn a_host_visible_buffer_cannot_fill_a_writable_storage_binding() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);

    let layout_of = |read_only| {
        device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("staged instances"),
                entries: &[BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::COMPUTE,
                    kind: BindingKind::StorageBuffer {
                        read_only,
                        dynamic: false,
                        stride: 4,
                    },
                    count: 1,
                    flags: crate::BindingFlags::empty(),
                }],
            })
            .expect("a storage-buffer layout")
    };
    let writable = layout_of(false);
    let readable = layout_of(true);

    let buffer_in = |memory| {
        device
            .create_buffer(&BufferDesc {
                label: Some("instances"),
                size: 64,
                usage: BufferUsage::STORAGE,
                memory,
            })
            .expect("the null backend always allocates")
    };
    let group_of = |layout, buffer| {
        device.create_bind_group(&BindGroupDesc {
            label: None,
            layout,
            entries: &[BindGroupEntry {
                binding: 3,
                array_index: 0,
                resource: crate::BindingResource::whole_buffer(buffer),
            }],
            variable_count: None,
        })
    };

    // What the rule forbids, in both host-visible locations.
    for memory in [MemoryLocation::HostUpload, MemoryLocation::HostReadback] {
        let buffer = buffer_in(memory);
        let error =
            group_of(writable, buffer).expect_err("a host-visible buffer bound for writing");
        let text = error.to_string();
        assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
        assert!(text.contains("binding 3"), "{memory:?}: {text}");
        assert!(text.contains(&format!("{memory:?}")), "{memory:?}: {text}");
        assert!(text.contains("DeviceLocal"), "{memory:?}: {text}");
        assert!(
            text.contains("ALLOW_UNORDERED_ACCESS"),
            "{memory:?}: {text}"
        );

        // ...and the same buffer through a read-only binding is the engine's
        // own staged-table shape, which must stay legal.
        let group = group_of(readable, buffer).unwrap_or_else(|why| {
            panic!("a read-only binding of a {memory:?} buffer is legal everywhere: {why}")
        });
        device.destroy_bind_group(group);
        device.destroy_buffer(buffer);
    }

    // And the location the rule requires passes through both.
    let device_local = buffer_in(MemoryLocation::DeviceLocal);
    for layout in [writable, readable] {
        let group = group_of(layout, device_local).expect("a device-local storage buffer");
        device.destroy_bind_group(group);
    }

    device.destroy_buffer(device_local);
    device.destroy_bind_group_layout(writable);
    device.destroy_bind_group_layout(readable);
}

/// `update_bind_group` on a layout without `UPDATE_AFTER_BIND` is the error
/// `Device::update_bind_group` promises, and `crcbl-vk` produces. The null
/// backend used to accept it, which made the doc untestable. The recorder
/// counts the update that went through and not the one refused.
#[test]
fn updating_a_group_without_update_after_bind_is_refused() {
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let device = open(&instance);
    let slot = |flags| BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::ALL,
        kind: BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        },
        count: 1,
        flags,
    };

    let plain = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: None,
            entries: &[slot(crate::BindingFlags::empty())],
        })
        .expect("layout");
    let plain_group = device
        .create_bind_group(&BindGroupDesc {
            label: None,
            layout: plain,
            entries: &[],
            variable_count: None,
        })
        .expect("group");
    let error = device
        .update_bind_group(plain_group, &[])
        .expect_err("no UPDATE_AFTER_BIND");
    assert!(matches!(error, HalError::Unsupported { .. }), "{error:?}");
    assert_eq!(
        recorder.bind_group_updates(),
        0,
        "a refused update is not a write"
    );

    let bindless = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: None,
            entries: &[slot(crate::BindingFlags::UPDATE_AFTER_BIND)],
        })
        .expect("layout");
    let bindless_group = device
        .create_bind_group(&BindGroupDesc {
            label: None,
            layout: bindless,
            entries: &[],
            variable_count: None,
        })
        .expect("group");
    device
        .update_bind_group(bindless_group, &[])
        .expect("UPDATE_AFTER_BIND is what the flag is for");
    assert_eq!(recorder.bind_group_updates(), 1);
}

/// A live group's entries are read back by its handle — the creation's, with
/// an accepted update written over the element it names — and a destroyed
/// group has none.
#[test]
fn a_bind_groups_entries_are_read_back_by_its_handle() {
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let device = open(&instance);
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: None,
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::ALL,
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: crate::BindingFlags::UPDATE_AFTER_BIND,
            }],
        })
        .expect("layout");
    let buffer = || {
        device
            .create_buffer(&BufferDesc {
                label: None,
                size: 256,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            })
            .expect("buffer")
    };
    let (first, second) = (buffer(), buffer());
    let entry = |buffer| BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: crate::BindingResource::whole_buffer(buffer),
    };

    let group = device
        .create_bind_group(&BindGroupDesc {
            label: None,
            layout,
            entries: &[entry(first)],
            variable_count: None,
        })
        .expect("group");
    assert_eq!(recorder.bind_group_entries(group), Some(vec![entry(first)]));

    device
        .update_bind_group(group, &[entry(second)])
        .expect("UPDATE_AFTER_BIND");
    assert_eq!(
        recorder.bind_group_entries(group),
        Some(vec![entry(second)]),
        "the update replaces the element it names"
    );

    device.destroy_bind_group(group);
    assert_eq!(recorder.bind_group_entries(group), None);
}

/// A buffer range longer than the slot's limit is refused, in both spellings.
///
/// The two range limits are the ones a caller walks into by accident rather
/// than by asking for something exotic: the uniform ceiling is 64 KiB on the
/// desktop preset, small enough that an ordinary table outgrows it, and the
/// buffer itself is created without complaint because a buffer that size is
/// perfectly legal — binding *all of it* to a uniform slot is what is not.
///
/// Both spellings are checked because `WHOLE_BUFFER` is the commoner one and
/// carries no number to compare: a check reading only explicit sizes would pass
/// every `whole_buffer` binding, which is most of them. The `offset` case is
/// what shows the sentinel is resolved against what is actually bound — one
/// alignment in, the same over-large buffer fits.
///
/// The step is the slot's own
/// [`Limits::min_uniform_buffer_offset_alignment`](crate::Limits::min_uniform_buffer_offset_alignment)
/// or
/// [`min_storage_buffer_offset_alignment`](crate::Limits::min_storage_buffer_offset_alignment)
/// rather than one byte, because a binding offset is held to that alignment
/// too — see
/// [`check_binding_offset_alignment`](crate::check_binding_offset_alignment).
/// A one-byte step is a binding no device this backend stands in for accepts,
/// so it is not the way to spell "a little way into the buffer".
#[test]
fn a_buffer_range_over_the_slots_limit_is_refused() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let limits = device.caps().limits;

    for (kind, ceiling, named, alignment) in [
        (
            BindingKind::UniformBuffer { dynamic: false },
            limits.max_uniform_buffer_range,
            "max_uniform_buffer_range",
            limits.min_uniform_buffer_offset_alignment,
        ),
        (
            BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: 4,
            },
            limits.max_storage_buffer_range,
            "max_storage_buffer_range",
            limits.min_storage_buffer_offset_alignment,
        ),
    ] {
        let layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("one buffer"),
                entries: &[BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    kind,
                    count: 1,
                    flags: crate::BindingFlags::empty(),
                }],
            })
            .expect("a single-buffer layout");
        let buffer = device
            .create_buffer(&BufferDesc {
                label: Some("one aligned step too long"),
                size: ceiling + alignment,
                usage: BufferUsage::UNIFORM | BufferUsage::STORAGE,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a buffer of any size is legal; binding all of it is not");
        let group_of = |offset, size| {
            device.create_bind_group(&BindGroupDesc {
                label: None,
                layout,
                entries: &[BindGroupEntry {
                    binding: 0,
                    array_index: 0,
                    resource: crate::BindingResource::Buffer {
                        buffer,
                        offset,
                        size,
                    },
                }],
                variable_count: None,
            })
        };

        // `bound` is what each spelling actually binds, which is the number the
        // refusal has to name: the sentinel covers the whole buffer, the
        // explicit size covers what it says.
        for (case, offset, size, bound) in [
            (
                "whole buffer",
                0,
                crate::BindingResource::WHOLE_BUFFER,
                ceiling + alignment,
            ),
            ("explicit size", 0, ceiling + 1, ceiling + 1),
        ] {
            let error = group_of(offset, size).expect_err("a range over the ceiling");
            let text = error.to_string();
            assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
            assert!(text.contains("binding 0"), "{case}: {text}");
            assert!(text.contains(named), "{case}: {text}");
            assert!(text.contains(&bound.to_string()), "{case}: {text}");
            assert!(text.contains(&ceiling.to_string()), "{case}: {text}");
        }

        // Exactly the ceiling is allowed, by either spelling.
        group_of(alignment, crate::BindingResource::WHOLE_BUFFER)
            .expect("one aligned step in, the rest of the buffer is exactly the ceiling");
        group_of(0, ceiling).expect("a range of exactly the ceiling");
    }
}

/// **A buffer binding's offset is held to the alignment its slot requires, with
/// no device in the room.**
///
/// [`Limits`] says outright that
/// [`min_uniform_buffer_offset_alignment`](crate::Limits::min_uniform_buffer_offset_alignment)
/// and
/// [`min_storage_buffer_offset_alignment`](crate::Limits::min_storage_buffer_offset_alignment)
/// are alignments a binding offset must be a multiple of rather than ceilings,
/// and until [`crate::check_binding_offset_alignment`] existed only `crcbl-vk`
/// and the two deferred backends read either field — so the reference
/// implementation, which is what every no-GPU test measures a backend against,
/// could not state the rule at all. Vulkan reports the violation as
/// `VUID-VkWriteDescriptorSet-descriptorType-00327`: a validation message
/// naming a descriptor type rather than the caller's binding, and only with the
/// layers loaded.
///
/// **The accepting half runs first.** The two alignments differ on the desktop
/// preset — 64 for uniform, 16 for storage — so an offset legal in one slot is
/// refused in the other, which is what shows the check reads the slot rather
/// than one shared number.
#[test]
fn a_binding_offset_is_held_to_its_slots_alignment() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let limits = device.caps().limits;
    assert_eq!(limits.min_uniform_buffer_offset_alignment, 64);
    assert_eq!(limits.min_storage_buffer_offset_alignment, 16);

    let slot = |binding, kind| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind,
        count: 1,
        flags: crate::BindingFlags::empty(),
    };
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("one of each buffer kind"),
            entries: &[
                slot(0, BindingKind::UniformBuffer { dynamic: false }),
                slot(
                    1,
                    BindingKind::StorageBuffer {
                        read_only: true,
                        dynamic: false,
                        stride: 4,
                    },
                ),
            ],
        })
        .expect("a two-buffer layout");
    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("bound at several offsets"),
            size: 1024,
            usage: BufferUsage::UNIFORM | BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    let group_of = |uniform_offset, storage_offset| {
        let at = |binding, offset| BindGroupEntry {
            binding,
            array_index: 0,
            resource: crate::BindingResource::Buffer {
                buffer,
                offset,
                size: 256,
            },
        };
        device.create_bind_group(&BindGroupDesc {
            label: None,
            layout,
            entries: &[at(0, uniform_offset), at(1, storage_offset)],
            variable_count: None,
        })
    };

    let group = group_of(128, 32).expect("128 is a multiple of 64 and 32 of 16");
    device.destroy_bind_group(group);

    // 32 is a legal *storage* offset and an illegal uniform one.
    let error = group_of(32, 32).expect_err("32 is not a multiple of 64");
    let text = error.to_string();
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    assert!(text.contains("binding 0"), "{text}");
    assert!(text.contains("64-byte"), "{text}");

    let error = group_of(128, 8).expect_err("8 is not a multiple of 16");
    let text = error.to_string();
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
    assert!(text.contains("binding 1"), "{text}");
    assert!(text.contains("16-byte"), "{text}");

    device.destroy_buffer(buffer);
    device.destroy_bind_group_layout(layout);
}

/// **A bind's dynamic offsets are held to the same alignment, and to the count
/// the layout declares.**
///
/// The bind-time half of the rule above — [`crate::check_dynamic_offsets`]. A
/// dynamic offset is added to the descriptor's own offset before the shader
/// sees it, so it satisfies the same alignment, and Vulkan reports a violation
/// as `VUID-vkCmdBindDescriptorSets-pDynamicOffsets-01971`. The count is the
/// worse of the two to get wrong and is not a violation of anything: the
/// offsets are positional, so one too few silently shifts every later offset
/// onto the wrong slot and the shader reads the wrong bytes with nothing
/// objecting anywhere.
///
/// This backend answers both out of what it already recorded — the layout a
/// bind group was created against, and the slots that layout declares — where
/// `crcbl-vk` needs a device and a `VkDescriptorSetLayout` to reach the same
/// verdict and `crcbl-webgpu`'s encoder cannot reach a layout at all.
///
/// **The accepting bind runs first**, and it is the shape `crcbl-render` uses
/// for per-draw data: a dynamic uniform buffer stepped by a multiple of the
/// device's own alignment.
#[test]
fn a_binds_dynamic_offsets_are_held_to_the_layouts_slots() {
    let (recorder, instance) = boxed(NullInstance::gpu_driven());
    let device = open(instance.as_ref());
    let queue = device.queue(QueueKind::Compute).expect("compute queue");
    let limits = device.caps().limits;

    let slot = |binding, kind| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind,
        count: 1,
        flags: crate::BindingFlags::empty(),
    };
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("two dynamic slots"),
            entries: &[
                slot(0, BindingKind::UniformBuffer { dynamic: true }),
                slot(
                    1,
                    BindingKind::StorageBuffer {
                        read_only: true,
                        dynamic: true,
                        stride: 4,
                    },
                ),
            ],
        })
        .expect("a two-slot dynamic layout");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("dynamic"),
            bind_group_layouts: &[layout],
            push_constants: None,
        })
        .expect("pipeline layout");
    let buffer = device
        .create_buffer(&BufferDesc {
            label: Some("per-draw data"),
            size: 1024,
            usage: BufferUsage::UNIFORM | BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    let at = |binding| BindGroupEntry {
        binding,
        array_index: 0,
        resource: crate::BindingResource::Buffer {
            buffer,
            offset: 0,
            size: 256,
        },
    };
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("dynamic"),
            layout,
            entries: &[at(0), at(1)],
            variable_count: None,
        })
        .expect("both offsets are zero, which every alignment divides");

    let pass = ComputePassDesc {
        label: Some("dynamic"),
        timestamp_writes: None,
        statistics_writes: None,
    };

    recorder.clear();
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.begin_compute_pass(&pass);
    encoder.bind_group(
        0,
        group,
        &[
            u32::try_from(limits.min_uniform_buffer_offset_alignment * 2).expect("64 fits a u32"),
            u32::try_from(limits.min_storage_buffer_offset_alignment * 2).expect("16 fits a u32"),
        ],
        pipeline_layout,
    );
    encoder.end_compute_pass();
    encoder
        .finish()
        .expect("both offsets are aligned and counted");
    recorder.assert_valid();
    assert_eq!(
        recorder.command_names(),
        vec!["BeginComputePass", "BindGroup", "EndComputePass"]
    );

    // One encoder per refusal: the first hard failure is the one `finish`
    // reports, so a second on the same encoder would be masked.
    for (what, offsets, expected) in [
        (
            "32 is a legal storage offset and an illegal uniform one",
            &[32u32, 32][..],
            "binding 0",
        ),
        ("8 is not a multiple of 16", &[128, 8][..], "binding 1"),
        (
            "one offset short shifts every later one onto the wrong slot",
            &[128][..],
            "dynamic-offset binding(s)",
        ),
        ("no offsets at all", &[][..], "dynamic-offset binding(s)"),
    ] {
        recorder.clear();
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.begin_compute_pass(&pass);
        encoder.bind_group(0, group, offsets, pipeline_layout);
        encoder.end_compute_pass();

        let Err(HalError::InvalidDescriptor(reported)) = encoder.finish() else {
            panic!("{what} must fail the finish with an InvalidDescriptor");
        };
        assert!(reported.contains(expected), "{what}: {reported}");
        let errors = recorder.validation_errors();
        let Some(ValidationError::InvalidDynamicOffsets {
            command, message, ..
        }) = errors
            .iter()
            .find(|error| matches!(error, ValidationError::InvalidDynamicOffsets { .. }))
        else {
            panic!("{what} must be recorded as well as reported: {errors:?}");
        };
        assert_eq!(*command, "BindGroup", "{what}");
        assert_eq!(
            *message, reported,
            "{what}: `finish` reports the seam's own message, unchanged"
        );
        assert!(
            recorder.command_names().is_empty(),
            "{what}: a failed finish commits nothing"
        );
    }

    device.destroy_bind_group(group);
    device.destroy_buffer(buffer);
    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group_layout(layout);
}
