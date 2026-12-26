//! Bind groups, their views and root signature budgets.

use super::*;

/// A group bound many times in one encoder hands over its references once,
/// and a later bind hands over only what an `update_bind_group` added.
///
/// The first half is the cost: a frame that binds one group over and over
/// used to clone the group's whole reference list on every bind, and
/// the count the device hands the encoder is what would move if it did
/// again. The second half is the lifetime contract the saving must not
/// cost: a resource written into the group after its first bind is named
/// by the second, so the encoder has to hold it too — which it would not if
/// "already bound" meant "skip" rather than "skip what is already held".
/// Both buffers and the group are destroyed before the submission, so the
/// clean drain afterwards is the encoder's references at work.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_group_bound_repeatedly_is_retained_once_and_an_update_is_retained_too() {
    const BINDS: usize = 8;

    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let storage = |label| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size: 256,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::DeviceLocal,
            })
            .expect("a storage buffer")
    };
    let first = storage("crcbl-dx12 first bound buffer");
    let second = storage("crcbl-dx12 buffer written by an update");
    let raw = |buffer| device.inner.buffer(buffer).expect("a live buffer").raw;
    let (first_raw, second_raw) = (raw(first), raw(second));

    let set_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("crcbl-dx12 one storage buffer"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::COMPUTE,
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
                count: 1,
                flags: BindingFlags::empty(),
            }],
        })
        .expect("one read-only storage buffer");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("crcbl-dx12 one storage buffer"),
            bind_group_layouts: &[set_layout],
            push_constants: None,
        })
        .expect("a root signature with one descriptor table");
    let entry = |buffer| BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::whole_buffer(buffer),
    };
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("crcbl-dx12 rebound group"),
            layout: set_layout,
            entries: &[entry(first)],
            variable_count: None,
        })
        .expect("a bind group over the first buffer");

    let mut encoder = Dx12CommandEncoder::new(
        Arc::clone(&device.inner),
        &CommandEncoderDesc {
            label: Some("crcbl-dx12 rebinding encoder"),
            queue,
        },
    );
    encoder.begin_compute_pass(&ComputePassDesc {
        label: None,
        timestamp_writes: None,
        statistics_writes: None,
    });
    for _ in 0..BINDS {
        encoder.bind_group(0, group, &[], pipeline_layout);
    }
    assert_eq!(
        encoder.group_references(),
        1,
        "{BINDS} binds of a one-resource group took more than one reference"
    );
    assert!(encoder.holds(&first_raw), "the bound buffer is not held");

    device
        .update_bind_group(group, &[entry(second)])
        .expect("the group's one binding rewritten");
    for _ in 0..BINDS {
        encoder.bind_group(0, group, &[], pipeline_layout);
    }
    assert_eq!(
        encoder.group_references(),
        2,
        "a bind after the update must take the one reference it added, once"
    );
    assert!(
        encoder.holds(&second_raw),
        "the buffer the update wrote is named by the later binds and must be held"
    );
    assert!(
        encoder.holds(&first_raw),
        "the first buffer is still named by the earlier binds"
    );
    encoder.end_compute_pass();

    device.destroy_bind_group(group);
    device.destroy_buffer(first);
    device.destroy_buffer(second);
    drop((first_raw, second_raw));
    let buffer = Box::new(encoder)
        .finish()
        .unwrap_or_else(|error| panic!("stage=finish: {error:?}"));
    device
        .submit(queue, &SubmitInfo::new(&[buffer]))
        .unwrap_or_else(|error| panic!("stage=submit: {error:?}"));
    device.destroy_command_buffer(buffer);
    device
        .wait_idle()
        .unwrap_or_else(|error| panic!("stage=wait_idle: {error:?}"));
    assert_eq!(
        device.state().retire.pending(),
        0,
        "the retire queue held references past an idle device, so it leaks"
    );

    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group_layout(set_layout);
}

/// **A pipeline layout that does not fit D3D12's root budget is refused
/// here, by name, rather than at the draw that would have bound nothing.**
///
/// The boundary is the assertion. A root descriptor costs two of the
/// signature's 64 DWORDs, so 32 dynamic bindings are exactly the budget and
/// 36 are over it — and the accepted half is what stops this from passing
/// with a backend that refused every dynamic binding. `crcbl_dx12::root`'s
/// own test covers the arithmetic on any host; this is the half that says
/// the refusal reaches `create_pipeline_layout`, and that D3D12 really does
/// serialise the signature the accepted arm asks for.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_root_signature_over_the_budget_is_refused_at_pipeline_layout_creation() {
    let (_instance, device) = open_device();
    assert!(
        device.caps().limits.max_bind_groups >= 4,
        "the counts below assume four sets are allowed"
    );

    let set_of = |bindings: u32| {
        let entries: Vec<BindGroupLayoutEntry> = (0..bindings)
            .map(|binding| BindGroupLayoutEntry {
                binding,
                visibility: ShaderStages::COMPUTE,
                kind: BindingKind::UniformBuffer { dynamic: true },
                count: 1,
                flags: BindingFlags::empty(),
            })
            .collect();
        device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("root budget"),
                entries: &entries,
            })
            .expect("dynamic uniform buffers are a layout this backend plans")
    };
    // Four sets, because that is what `max_bind_groups` allows: eight
    // dynamic bindings each is 32 root descriptors and exactly 64 DWORDs;
    // nine each is 36 and 72.
    let fits = set_of(8);
    let over = set_of(9);

    device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("exactly the budget"),
            bind_group_layouts: &[fits; 4],
            push_constants: None,
        })
        .map(|layout| device.destroy_pipeline_layout(layout))
        .expect("32 root descriptors are exactly D3D12's 64 root DWORDs");

    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("over the budget"),
            bind_group_layouts: &[over; 4],
            push_constants: None,
        })
        .expect_err("36 root descriptors are 72 root DWORDs");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a signature that does not fit is not {error:?}");
    };
    assert!(text.contains("72 root DWORD(s)"), "{text}");
    assert!(text.contains("holds 64"), "{text}");

    device.destroy_bind_group_layout(over);
    device.destroy_bind_group_layout(fits);
}

/// **D3D12 serialises the root-constants parameter this backend builds, and
/// refuses to be talked into one it has no room for.**
///
/// `crcbl_dx12::root`'s own tests check the register, the word count and the
/// budget arithmetic on any host. This is the half that needs a device:
/// `D3D12SerializeRootSignature` is what says a `D3D12_ROOT_CONSTANTS` with
/// this `ShaderRegister` and `Num32BitValues` is a parameter at all, and it
/// reports a malformed one as a blob of text nothing else in this crate
/// would produce.
///
/// The accepted arm is what stops this passing against a backend that
/// refused every range — which is exactly what it did before this slice. The
/// whole-budget arm is the one the reported limit makes reachable: the seam
/// has no way to say "shared with your bind groups", so a caller may ask for
/// all of `max_push_constant_size` and a table besides, and that has to be a
/// refusal by name rather than a serialiser error.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_root_constants_parameter_serialises_and_its_budget_is_shared() {
    let (_instance, device) = open_device();
    let limit = device.caps().limits.max_push_constant_size;
    assert!(
        device.caps().features.contains(Features::PUSH_CONSTANTS) && limit > 0,
        "root constants are core D3D12, so every device must report them"
    );

    let range = |size| crcbl_hal::PushConstantRange {
        stages: ShaderStages::COMPUTE,
        offset: 0,
        size,
    };
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("root constants"),
            bind_group_layouts: &[],
            push_constants: Some(range(16)),
        })
        .expect("D3D12 serialises a 4-DWORD root-constants parameter");
    device.destroy_pipeline_layout(layout);

    // The whole signature, spent on constants and nothing else: the ceiling
    // the adapter reports, which must be a signature D3D12 accepts or the
    // number is wrong.
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("the whole root signature"),
            bind_group_layouts: &[],
            push_constants: Some(range(limit)),
        })
        .expect("max_push_constant_size must be a range D3D12 accepts");
    device.destroy_pipeline_layout(layout);
    still_alive(&device, "a root-constants signature");

    // And one byte past it is refused by the limit, before any signature is
    // serialised.
    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("past the budget"),
            bind_group_layouts: &[],
            push_constants: Some(range(limit + 4)),
        })
        .expect_err("four bytes more than the whole root signature");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a range past the limit is not {error:?}");
    };
    assert!(text.contains("max_push_constant_size"), "{text}");

    // A range that fits *alone* and not beside a bind group is the case only
    // the shared budget catches, and it names the DWORDs on both sides.
    let set = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("one table"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::COMPUTE,
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            }],
        })
        .expect("a one-binding layout");
    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("the whole budget and a table"),
            bind_group_layouts: &[set],
            push_constants: Some(range(limit)),
        })
        .expect_err("the table costs a DWORD the constants already spent");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a signature that does not fit is not {error:?}");
    };
    assert!(text.contains("push-constant word(s)"), "{text}");
    assert!(text.contains("holds 64"), "{text}");

    // The same table with a range small enough to leave room for it does
    // serialise, so the refusal above is the arithmetic rather than a
    // blanket refusal of the combination.
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("a table and room for it"),
            bind_group_layouts: &[set],
            push_constants: Some(range(limit - 4)),
        })
        .expect("63 words and one table are exactly the budget");
    device.destroy_pipeline_layout(layout);
    device.destroy_bind_group_layout(set);
    still_alive(&device, "a signature with a table and root constants");
}

/// The shader-visible view heap has room past the size it was until
/// 2026-10-27, when the renderer on the mesh path ran it out: one group of
/// [`PAST_THE_OLD_HEAP`] views, partially bound so no view has to exist.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn one_bind_group_takes_more_views_than_the_heap_once_held() {
    let (_instance, device) = open_device();
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("past the old heap"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: crcbl_hal::SampleType::Float,
                },
                count: PAST_THE_OLD_HEAP,
                flags: BindingFlags::VARIABLE_COUNT | BindingFlags::PARTIALLY_BOUND,
            }],
        })
        .expect("a bindless layout under max_bindless_descriptors");
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("past the old heap"),
            layout,
            entries: &[],
            variable_count: Some(PAST_THE_OLD_HEAP),
        })
        .expect("the view heap has room for the block");
    device.destroy_bind_group(group);
    device.destroy_bind_group_layout(layout);
}

/// Twice the shader-visible view heap this backend allocated until
/// 2026-10-27, and under [`binding::VIEW_DESCRIPTORS`] now.
const PAST_THE_OLD_HEAP: u32 = 8192;

/// **A uniform buffer smaller than D3D12's constant-buffer block gets a view
/// over it and the device survives.**
///
/// The reproduction of the call that killed the engine's D3D12 frame, at the
/// two sizes it died at: `forward params` is 16 bytes and `forward cull
/// params` is 112, and a constant buffer view's `SizeInBytes` has to be a
/// multiple of 256. Rounding the view up over an unpadded resource is
/// `CreateConstantBufferView` writing a view past the end of its buffer,
/// which is `DXGI_ERROR_INVALID_CALL` and a removed device — reported at
/// whatever call comes next, which is why [`still_alive`] asks the device
/// rather than reading this call's own `Ok`.
///
/// The storage buffer beside them is the other half: a writable binding is a
/// UAV, which needs the resource created with `ALLOW_UNORDERED_ACCESS`.
///
/// # What only CI can settle
///
/// Whether D3D12 accepts the descriptors. `crcbl_dx12::buffer`'s own tests
/// run on any host and cover the arithmetic; that a padded buffer is one the
/// runtime will take a 256-byte view of is a claim about a driver.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_uniform_buffer_under_one_block_and_a_storage_buffer_both_get_views() {
    let (_instance, device) = open_device();

    // The two sizes from the frame, and one that is already a whole block.
    let uniforms: Vec<BufferHandle> = [16u64, 112, 256]
        .iter()
        .map(|&size| {
            device
                .create_buffer(&BufferDesc {
                    label: Some("params"),
                    size,
                    usage: BufferUsage::UNIFORM,
                    memory: MemoryLocation::HostUpload,
                })
                .unwrap_or_else(|error| panic!("a {size}-byte uniform buffer: {error:?}"))
        })
        .collect();
    let counter = device
        .create_buffer(&BufferDesc {
            label: Some("visible count"),
            size: 4,
            usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a storage buffer a shader writes");
    still_alive(&device, "creating the buffers");

    let mut entries: Vec<BindGroupLayoutEntry> = (0..uniforms.len() as u32)
        .map(|binding| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::UniformBuffer { dynamic: false },
            count: 1,
            flags: BindingFlags::empty(),
        })
        .collect();
    entries.push(BindGroupLayoutEntry {
        binding: uniforms.len() as u32,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only: false,
            dynamic: false,
            stride: size_of::<u32>() as u32,
        },
        count: 1,
        flags: BindingFlags::empty(),
    });
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("small uniforms"),
            entries: &entries,
        })
        .expect("uniform and storage buffers are a layout this backend builds");

    let mut bound: Vec<BindGroupEntry> = uniforms
        .iter()
        .enumerate()
        .map(|(binding, &buffer)| BindGroupEntry {
            binding: binding as u32,
            array_index: 0,
            resource: BindingResource::whole_buffer(buffer),
        })
        .collect();
    bound.push(BindGroupEntry {
        binding: uniforms.len() as u32,
        array_index: 0,
        resource: BindingResource::whole_buffer(counter),
    });
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("small uniforms"),
            layout,
            entries: &bound,
            variable_count: None,
        })
        .expect("a constant buffer view of a padded buffer and an unordered access view");
    still_alive(&device, "writing the descriptors");

    device.destroy_bind_group(group);
    device.destroy_bind_group_layout(layout);
    device.destroy_buffer(counter);
    for buffer in uniforms {
        device.destroy_buffer(buffer);
    }
}

/// **A host-visible buffer bound for writing is refused by name, and the
/// device is untouched.**
///
/// D3D12 has no unordered access view of an upload-heap resource: the flag
/// is rejected at creation and the heap pins the resource to a state a
/// shader cannot write from. The seam permits the combination because Vulkan
/// does, so this backend answers with
/// [`HalError::InvalidDescriptor`](crcbl_hal::HalError::InvalidDescriptor)
/// at the binding that asked, rather than letting
/// `CreateUnorderedAccessView` write nothing and take the device down at the
/// next call.
///
/// The read-only twin is the half that keeps the refusal honest: a shader
/// resource view of the same buffer is legal and is what the engine's
/// instance and table buffers take, so a backend that refused every
/// host-visible storage binding would fail here.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_host_visible_buffer_is_refused_for_writing_and_accepted_for_reading() {
    let (_instance, device) = open_device();
    let staged = device
        .create_buffer(&BufferDesc {
            label: Some("instances"),
            size: 64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-visible storage buffer");

    let layout_of = |read_only: bool| {
        device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("staged instances"),
                entries: &[BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    kind: BindingKind::StorageBuffer {
                        read_only,
                        dynamic: false,
                        stride: size_of::<u32>() as u32,
                    },
                    count: 1,
                    flags: BindingFlags::empty(),
                }],
            })
            .expect("a storage buffer binding")
    };
    let bind_to = |layout| {
        device.create_bind_group(&BindGroupDesc {
            label: Some("staged instances"),
            layout,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::whole_buffer(staged),
            }],
            variable_count: None,
        })
    };

    let writable = layout_of(false);
    let error = bind_to(writable).expect_err("D3D12 has no UAV of an upload-heap buffer");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a heap that cannot carry a UAV is not {error:?}");
    };
    assert!(text.contains("HostUpload"), "{text}");
    assert!(text.contains("DeviceLocal"), "{text}");
    still_alive(&device, "refusing the writable binding");

    let readable = layout_of(true);
    let group = bind_to(readable).expect("a shader resource view of an upload-heap buffer");
    still_alive(&device, "writing the read-only descriptor");

    device.destroy_bind_group(group);
    device.destroy_bind_group_layout(readable);
    device.destroy_bind_group_layout(writable);
    device.destroy_buffer(staged);
}

/// **A layout that puts a container's resources at other registers is
/// refused at `create_compute_pipeline`, naming both sides**, rather than
/// handed to `CreateComputePipelineState` for an `E_INVALIDARG` that names
/// neither.
///
/// `compute_probe`'s container reads `b0`, `t1` and `u2`. The layout here
/// declares the same three bindings numbered 2, 0 and 1, so every register
/// moves. The probe's own layout, numbered as the source is, builds the same
/// pipeline in [`ComputeProbe::new`] first — so the refusal is the check
/// firing, not this backend refusing the module.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_layout_that_moves_a_containers_registers_is_refused_by_name() {
    let (_instance, device) = open_device();
    let probe = ComputeProbe::new(&device);
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("compute_probe.slang"),
            dxil: &crcbl_shaders::COMPUTE_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .expect("the committed DXIL is accepted");
    let storage = |binding, read_only| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only,
            dynamic: false,
            stride: size_of::<u32>() as u32,
        },
        count: 1,
        flags: BindingFlags::empty(),
    };
    let set_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("moved probe"),
            entries: &[
                storage(0, true),
                storage(1, false),
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::COMPUTE,
                    kind: BindingKind::UniformBuffer { dynamic: false },
                    count: 1,
                    flags: BindingFlags::empty(),
                },
            ],
        })
        .expect("a layout D3D12 can express");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("moved probe"),
            bind_group_layouts: &[set_layout],
            push_constants: None,
        })
        .expect("a root signature with one descriptor table");

    let error = device
        .create_compute_pipeline(&ComputePipelineDesc {
            label: Some("moved probe"),
            layout: pipeline_layout,
            compute: ShaderEntry {
                module,
                entry_point: PROBE_ENTRY,
            },
            workgroup_size: [crcbl_shaders::compute_probe::WORKGROUP_SIZE, 1, 1],
        })
        .expect_err("no register the container reads is one the layout declares");
    let HalError::ShaderCompilation(text) = &error else {
        panic!("a register disagreement is not {error:?}");
    };
    assert!(
        text.contains(&format!(
            "`moved probe` {PROBE_ENTRY} declares CBV b0 space0; layout set 0 binding 0 \
             (StorageBuffer) is t0 space0; layout set 0 binding 2 (UniformBuffer) is b2 \
             space0"
        )),
        "{text}"
    );
    assert!(
        text.contains("register(<class><binding>, space<set>)"),
        "{text}"
    );

    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group_layout(set_layout);
    device.destroy_shader_module(module);
    probe.destroy(&device);
}
