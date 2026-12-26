//! Shader modules, pipeline layouts and pipelines, and what they refuse.

use super::*;

/// A stand-in DXIL container. The null backend compiles nothing, so only its
/// presence is ever read — but it opens with the container magic so a reader
/// does not mistake it for arbitrary bytes.
const DXIL: &[u8] = b"DXBC\x00";

#[test]
fn shader_modules_reject_non_spirv() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let error = device
        .create_shader_module(&ShaderModuleDesc {
            label: None,
            spirv: &[0xDEAD_BEEF],
            wgsl: None,
            msl: None,
            dxil: &[],
        })
        .expect_err("not SPIR-V");
    assert!(matches!(error, HalError::ShaderCompilation(_)), "{error:?}");
    assert!(
        device
            .create_shader_module(&ShaderModuleDesc {
                label: None,
                spirv: &[],
                wgsl: None,
                msl: None,
                dxil: &[],
            })
            .is_err()
    );
    assert!(
        device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("cull"),
                spirv: &SPIRV,
                wgsl: None,
                msl: None,
                dxil: &[],
            })
            .is_ok()
    );
}

/// The null backend compiles nothing, so it accepts any artifact format on its
/// own — including a text one with no SPIR-V beside it, which is a legal
/// descriptor the SPIR-V magic-number check must not reject.
#[test]
fn shader_modules_accept_a_text_artifact_with_or_without_spirv() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    assert!(
        device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("wgsl only"),
                spirv: &[],
                wgsl: Some("@fragment fn main() {}"),
                msl: None,
                dxil: &[],
            })
            .is_ok()
    );
    assert!(
        device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("msl only"),
                spirv: &[],
                wgsl: None,
                msl: Some("[[fragment]] float4 main() { return 0; }"),
                dxil: &[],
            })
            .is_ok(),
        "MSL alone is a legal descriptor; crcbl-mtl is the backend that reads it"
    );
    assert!(
        device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("dxil only"),
                spirv: &[],
                wgsl: None,
                msl: None,
                dxil: &[("vertexMain", DXIL)],
            })
            .is_ok(),
        "DXIL alone is a legal descriptor; crcbl-dx12 is the backend that reads it"
    );
    assert!(
        device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("all four"),
                spirv: &SPIRV,
                wgsl: Some("@fragment fn main() {}"),
                msl: Some("[[fragment]] float4 main() { return 0; }"),
                dxil: &[("vertexMain", DXIL)],
            })
            .is_ok()
    );
}

/// A descriptor carrying no artifact at all names the gap rather than producing
/// a module handle no pipeline could use.
#[test]
fn a_shader_module_with_no_artifact_names_the_gap() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let error = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("empty.slang"),
            spirv: &[],
            wgsl: None,
            msl: None,
            dxil: &[],
        })
        .expect_err("a descriptor with no artifact is not a shader");
    let text = error.to_string();
    assert!(text.contains("empty.slang"), "{text}");
    assert!(text.contains("was given nothing"), "{text}");
}

/// What each call site supplied survives the module's destruction, which is
/// what makes "did this caller offer every format it has" assertable at all —
/// every real caller destroys its modules the moment its pipelines exist.
#[test]
fn created_shader_modules_are_logged_with_the_formats_they_carried() {
    let instance = NullInstance::gpu_driven();
    let recorder = instance.recorder();
    let device = open(&instance);
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("mesh.slang"),
            spirv: &SPIRV,
            wgsl: Some("@vertex fn vertexMain() {}"),
            msl: Some("[[vertex]] void vertexMain() {}"),
            dxil: &[("vertexMain", DXIL)],
        })
        .expect("every format");
    device.destroy_shader_module(module);
    assert_eq!(
        recorder.shader_modules_created(),
        vec![(Some("mesh.slang".to_string()), ShaderSources::all())]
    );
    recorder.clear();
    assert!(recorder.shader_modules_created().is_empty());
}

/// **A module that offers DXIL must offer it for every stage it is used at, and
/// the refusal names the entry point.**
///
/// A DXIL container is compiled for one entry point, so this is the one
/// artifact format a call site can under-supply: offer the vertex container and
/// not the fragment one and the SPIR-V, WGSL and MSL backends keep drawing
/// while D3D12 has no bytecode for half the pipeline. This backend compiles
/// nothing, so what it checks is the claim — and checking it here is what puts
/// the failure in the no-GPU suite rather than on the one machine with a D3D12
/// driver.
#[test]
fn a_stage_whose_entry_point_has_no_dxil_container_is_refused_by_name() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("ui"),
            bind_group_layouts: &[],
            push_constants: None,
        })
        .expect("pipeline layout");
    let targets = [ColorTargetState::opaque(Format::Rgba16Float)];
    let pipeline = |module| GraphicsPipelineDesc {
        label: Some("ui compositing"),
        layout,
        vertex: ShaderEntry {
            module,
            entry_point: "vertexMain",
        },
        fragment: Some(ShaderEntry {
            module,
            entry_point: "fragmentMain",
        }),
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        color_targets: &targets,
    };
    let module = |dxil| ShaderModuleDesc {
        label: Some("ui.slang"),
        spirv: &SPIRV,
        wgsl: None,
        msl: None,
        dxil,
    };

    let half = device
        .create_shader_module(&module(&[("vertexMain", DXIL)]))
        .expect("one container is still a module");
    let error = device
        .create_graphics_pipeline(&pipeline(half))
        .expect_err("the fragment stage has no container");
    assert!(matches!(error, HalError::ShaderCompilation(_)), "{error:?}");
    let text = error.to_string();
    assert!(text.contains("ui.slang"), "{text}");
    assert!(text.contains("fragmentMain"), "{text}");
    assert!(text.contains("vertexMain"), "{text}");

    // The same pipeline over a module carrying both containers is built, so the
    // refusal above is the missing container and not something else about the
    // descriptor.
    let both = device
        .create_shader_module(&module(&[("vertexMain", DXIL), ("fragmentMain", DXIL)]))
        .expect("module");
    device
        .create_graphics_pipeline(&pipeline(both))
        .expect("both stages have a container");

    // And a module that offered no DXIL at all is held to nothing: it made no
    // claim, and each of the other three artifacts carries every entry point.
    let none = device
        .create_shader_module(&module(&[]))
        .expect("SPIR-V alone is a module");
    device
        .create_graphics_pipeline(&pipeline(none))
        .expect("a module offering no DXIL claims nothing");
}

/// The trap the seam exists to make visible: a layout that asks for
/// push constants on a device without them fails at *creation*, not by silently
/// dropping the writes at record time.
#[test]
fn push_constants_and_bindless_fail_loudly_on_the_portable_preset() {
    let instance = NullInstance::portable();
    let device = instance
        .create_device(&DeviceDesc {
            required_features: Features::COMPUTE,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("the portable preset opens");

    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("frame"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::ALL,
                kind: BindingKind::UniformBuffer { dynamic: true },
                count: 1,
                flags: crate::BindingFlags::empty(),
            }],
        })
        .expect("a plain layout is fine without push constants");

    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: None,
            bind_group_layouts: &[layout],
            push_constants: Some(PushConstantRange {
                stages: ShaderStages::ALL,
                offset: 0,
                size: 64,
            }),
        })
        .expect_err("the portable preset has no push constants");
    assert!(matches!(error, HalError::Unsupported { .. }), "{error:?}");

    // Bindless flags are refused for the same reason.
    let error = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("bindless textures"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                count: 1 << 16,
                flags: crate::BindingFlags::PARTIALLY_BOUND
                    | crate::BindingFlags::UPDATE_AFTER_BIND
                    | crate::BindingFlags::VARIABLE_COUNT,
            }],
        })
        .expect_err("the portable preset has no descriptor indexing");
    assert!(matches!(error, HalError::Unsupported { .. }), "{error:?}");

    // And so are timeline semaphores.
    let error = device
        .create_semaphore(&SemaphoreDesc {
            label: None,
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect_err("the portable preset has no timeline semaphores");
    assert!(matches!(error, HalError::Unsupported { .. }), "{error:?}");
}

/// A device that does not report [`Features::COMPUTE`] refuses a compute
/// pipeline, and takes a graphics one from the same module and layout.
///
/// Neither [`NullInstance`] preset can reach this arm — both carry `COMPUTE` —
/// so until this test the refusal was code no run had ever entered, and the bit
/// existed only for a device nothing constructed. The graphics half is what
/// makes it a *targeted* refusal rather than a device that fails at everything:
/// a fixture broken in some unrelated way would satisfy the first assertion on
/// its own.
#[test]
fn a_device_without_compute_refuses_a_compute_pipeline() {
    let mut caps = NullInstance::gpu_driven()
        .adapter_caps(crate::AdapterId(0))
        .expect("the adapter describes itself");
    caps.features.remove(Features::COMPUTE);
    let instance = NullInstance::new(caps);
    // `DeviceDesc::for_adapter` requires `COMPUTE` outright — it is one of the
    // two flags the engine cannot work without — so the baseline has to be
    // written out here rather than spread from it. That is also why neither
    // preset can reach this arm: nothing in the engine opens such a device.
    let device = instance
        .create_device(&DeviceDesc {
            required_features: Features::TIMELINE_SEMAPHORE,
            optional_features: caps.features,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("a device with no compute still opens");
    assert!(
        !device.caps().supports(Features::COMPUTE),
        "the fixture was meant to withhold COMPUTE"
    );

    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("cull.slang"),
            spirv: &SPIRV,
            wgsl: None,
            msl: None,
            dxil: &[],
        })
        .expect("module");
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("cull"),
            bind_group_layouts: &[],
            push_constants: None,
        })
        .expect("pipeline layout");

    let error = device
        .create_compute_pipeline(&ComputePipelineDesc {
            label: Some("cull"),
            layout,
            compute: ShaderEntry {
                module,
                entry_point: "cull_main",
            },
            workgroup_size: [64, 1, 1],
        })
        .expect_err("this device reports no COMPUTE");
    let HalError::Unsupported { backend, what } = error else {
        panic!("the refusal must name the capability, not be a generic failure");
    };
    assert_eq!(backend, BackendKind::Null);
    assert!(what.contains("compute"), "{what}");

    device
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
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &[ColorTargetState::opaque(Format::Rgba16Float)],
        })
        .expect("the refusal is the compute stage's, not the whole device's");
}

/// `PushConstantRange { offset: u32::MAX, size: 1 }` panicked in debug and
/// wrapped to `0` in release — which then *passed* the limit check it was
/// supposed to fail.
#[test]
fn a_push_constant_range_that_overflows_is_refused_not_wrapped() {
    let instance = NullInstance::gpu_driven();
    let device = open(&instance);
    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: None,
            bind_group_layouts: &[],
            push_constants: Some(PushConstantRange {
                stages: ShaderStages::ALL,
                offset: u32::MAX,
                size: 1,
            }),
        })
        .expect_err("the range ends past every possible budget");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");
}
