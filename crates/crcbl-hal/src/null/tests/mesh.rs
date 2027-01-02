//! The mesh and task stages: their capability gates and dispatches.

use super::*;

/// Opens a null device reporting exactly `extra` beyond the `gpu_driven`
/// preset, plus a shader module and a pipeline layout to build pipelines from.
///
/// The preset deliberately omits both mesh flags, so this is what lets one test
/// model a device that has the capability and another model a device that does
/// not — the two sides of the degradation rule.
fn mesh_fixture(extra: Features) -> (Box<dyn Device>, ShaderModuleHandle, PipelineLayoutHandle) {
    let mut caps = NullInstance::gpu_driven()
        .adapter_caps(crate::AdapterId(0))
        .expect("the adapter describes itself");
    caps.features |= extra;
    let instance = NullInstance::new(caps);
    let device = instance
        .create_device(&DeviceDesc {
            optional_features: caps.features,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("the preset opens");
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("mesh_shader.slang"),
            spirv: &SPIRV,
            wgsl: None,
            msl: None,
            dxil: &[],
        })
        .expect("module");
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("mesh"),
            bind_group_layouts: &[],
            push_constants: None,
        })
        .expect("pipeline layout");
    (device, module, layout)
}

/// A mesh pipeline descriptor over `module`, with `task` optional.
fn mesh_desc<'a>(
    module: ShaderModuleHandle,
    layout: PipelineLayoutHandle,
    task: Option<ShaderEntry<'a>>,
) -> MeshPipelineDesc<'a> {
    MeshPipelineDesc {
        label: Some("mesh triangle"),
        layout,
        task,
        // `mesh_shader.slang`'s own numbers: `[numthreads(3, 1, 1)]` on both
        // mesh entry points, `[numthreads(1, 1, 1)]` on `taskMain`.
        task_workgroup_size: [1, 1, 1],
        mesh: ShaderEntry {
            module,
            entry_point: "meshMain",
        },
        mesh_workgroup_size: [3, 1, 1],
        fragment: Some(ShaderEntry {
            module,
            entry_point: "fragmentMain",
        }),
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        color_targets: &[],
    }
}

/// **The capability guard.** A device that does not report `MESH_SHADER` must
/// refuse a mesh pipeline at creation, by name — not accept it and fail at the
/// draw, where the diagnosis is a frame away from the mistake.
///
/// The `gpu_driven` preset omits both mesh flags on purpose, so this is the
/// device the majority of the suite already runs against.
#[test]
fn a_device_without_mesh_shader_refuses_a_mesh_pipeline() {
    let (device, module, layout) = mesh_fixture(Features::empty());
    assert!(!device.caps().supports(Features::MESH_SHADER));
    let error = device
        .create_mesh_pipeline(&mesh_desc(module, layout, None))
        .expect_err("the preset reports no MESH_SHADER");
    let HalError::Unsupported { backend, what } = error else {
        panic!("the refusal must name the capability, not be a generic failure");
    };
    assert_eq!(backend, BackendKind::Null);
    assert!(what.contains("MESH_SHADER"), "{what}");
}

/// The two mesh stages are reported separately, so they are refused
/// separately: a device with the mesh stage and no task stage takes a mesh
/// pipeline and refuses one carrying a task entry point.
#[test]
fn the_task_stage_is_refused_on_its_own_flag() {
    let (device, module, layout) = mesh_fixture(Features::MESH_SHADER);
    device
        .create_mesh_pipeline(&mesh_desc(module, layout, None))
        .expect("MESH_SHADER alone is enough for a mesh + fragment pipeline");

    let task = ShaderEntry {
        module,
        entry_point: "taskMain",
    };
    let error = device
        .create_mesh_pipeline(&mesh_desc(module, layout, Some(task)))
        .expect_err("this device has no task stage");
    let HalError::Unsupported { what, .. } = error else {
        panic!("the refusal must name the capability");
    };
    assert!(what.contains("TASK_SHADER"), "{what}");
}

/// One storage-buffer binding visible to `stage`, which is the shape
/// `mesh_shader.slang` pulls its vertices through.
fn visible_to(stage: ShaderStages) -> [BindGroupLayoutEntry; 1] {
    [BindGroupLayoutEntry {
        binding: 0,
        visibility: stage,
        kind: BindingKind::StorageBuffer {
            read_only: true,
            dynamic: false,
            stride: 4,
        },
        count: 1,
        flags: crate::BindingFlags::empty(),
    }]
}

/// The two capability-gated stages, each with a device that has it and a device
/// that does not — so one loop covers both sides of both flags.
///
/// The "lacks it" device for `TASK` still has `MESH_SHADER`, because that is
/// the device the split exists for: a real adapter reports the task stage only
/// alongside the mesh stage, and what is being checked is that the *second*
/// flag is read on its own rather than implied by the first.
const GATED_STAGES: [(ShaderStages, Features, Features, &str); 2] = [
    (
        ShaderStages::MESH,
        Features::MESH_SHADER,
        Features::empty(),
        "MESH_SHADER",
    ),
    (
        ShaderStages::TASK,
        Features::MESH_SHADER.union(Features::TASK_SHADER),
        Features::MESH_SHADER,
        "TASK_SHADER",
    ),
];

/// **The visibility guard**, which is what lets a mesh shader read a buffer at
/// all: a bind-group layout may name a mesh stage, and only on a device that
/// reports it.
///
/// Both halves are load-bearing. Refused on a capable device, the mesh path
/// could only ever draw constants; accepted on an incapable one, the layout
/// carries `VK_SHADER_STAGE_MESH_BIT_EXT` into `vkCreateDescriptorSetLayout`,
/// where the refusal names neither the binding nor the missing capability.
#[test]
fn a_mesh_visible_layout_needs_the_matching_capability() {
    for (stage, with, without, name) in GATED_STAGES {
        let entries = visible_to(stage);
        let desc = BindGroupLayoutDesc {
            label: Some("mesh shader vertices"),
            entries: &entries,
        };

        let (device, ..) = mesh_fixture(with);
        device
            .create_bind_group_layout(&desc)
            .unwrap_or_else(|error| panic!("a device reporting {name} must accept it: {error}"));

        let (device, ..) = mesh_fixture(without);
        let error = device
            .create_bind_group_layout(&desc)
            .expect_err("this device does not report the stage");
        let HalError::Unsupported { backend, what } = error else {
            panic!("the refusal must name the capability, not be a generic failure");
        };
        assert_eq!(backend, BackendKind::Null);
        assert!(what.contains(name), "{what}");
    }
}

/// The same rule on the other surface that names stages: a push-constant range
/// read by a mesh stage.
///
/// Vulkan refuses `VK_SHADER_STAGE_MESH_BIT_EXT` in a `VkPushConstantRange` on
/// a device without the feature exactly as it refuses one in a set layout, so
/// the two are checked together or the layout path is the only one policed.
#[test]
fn a_push_constant_range_naming_a_mesh_stage_needs_the_capability() {
    for (stage, with, without, name) in GATED_STAGES {
        let describe = |stages| PipelineLayoutDesc {
            label: Some("mesh shader constants"),
            bind_group_layouts: &[],
            push_constants: Some(PushConstantRange {
                stages,
                offset: 0,
                size: 16,
            }),
        };

        let (device, ..) = mesh_fixture(with);
        device
            .create_pipeline_layout(&describe(stage))
            .unwrap_or_else(|error| panic!("a device reporting {name} must accept it: {error}"));

        let (device, ..) = mesh_fixture(without);
        let error = device
            .create_pipeline_layout(&describe(stage))
            .expect_err("this device does not report the stage");
        let HalError::Unsupported { what, .. } = error else {
            panic!("the refusal must name the capability");
        };
        assert!(what.contains(name), "{what}");
    }
}

/// The guard must be invisible to everything that came before it: a layout and
/// a push-constant range naming only the stages every device has are accepted
/// on a device with both mesh flags, one of them, and neither.
///
/// This is the assertion that would have caught folding the mesh bits into
/// `ShaderStages::ALL` — which is why the stage set here is `ALL` rather than
/// `VERTEX | FRAGMENT`.
#[test]
fn the_guaranteed_stages_are_unaffected_on_every_device() {
    for extra in [
        Features::empty(),
        Features::MESH_SHADER,
        Features::MESH_SHADER | Features::TASK_SHADER,
    ] {
        let (device, ..) = mesh_fixture(extra);
        let entries = visible_to(ShaderStages::ALL);
        let layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("frame"),
                entries: &entries,
            })
            .unwrap_or_else(|error| panic!("{extra:?} must not disturb a raster layout: {error}"));
        device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("frame"),
                bind_group_layouts: &[layout],
                push_constants: Some(PushConstantRange {
                    stages: ShaderStages::ALL,
                    offset: 0,
                    size: 16,
                }),
            })
            .unwrap_or_else(|error| panic!("{extra:?} must not disturb a raster layout: {error}"));
    }
}

/// The whole path on a device that has both stages: create, bind, dispatch,
/// destroy — and the dispatch lands in the command stream as its own command,
/// the way `draw` and `draw_indexed` do, so a frame's shape stays assertable
/// with no GPU in the room.
///
/// **Both forms of the dispatch**, because they are the two halves of one
/// claim: the CPU-counted one carries its extents and the indirect one carries
/// the buffer and offset a driver would read them from. A renderer that moved
/// its dispatch onto the GPU records the second, and a stream that could only
/// show the first would report the move as a missing draw.
#[test]
fn a_mesh_dispatch_is_recorded_like_any_other_draw() {
    let mut caps = NullInstance::gpu_driven()
        .adapter_caps(crate::AdapterId(0))
        .expect("the adapter describes itself");
    caps.features |= Features::MESH_SHADER | Features::TASK_SHADER;
    let instance = NullInstance::new(caps);
    let recorder = instance.recorder();
    let device = instance
        .create_device(&DeviceDesc {
            optional_features: caps.features,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("the preset opens");
    assert_eq!(
        device.caps().geometry_path(),
        GeometryPath::MeshShader,
        "a device with the flag must select the path the flag is for"
    );
    let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("mesh_shader.slang"),
            spirv: &SPIRV,
            wgsl: None,
            msl: None,
            dxil: &[],
        })
        .expect("module");
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("mesh"),
            bind_group_layouts: &[],
            push_constants: None,
        })
        .expect("pipeline layout");
    let task = ShaderEntry {
        module,
        entry_point: "taskMain",
    };
    let pipeline = device
        .create_mesh_pipeline(&mesh_desc(module, layout, Some(task)))
        .expect("both stages are reported");
    // Two argument structures of three `u32` group counts each, which is what
    // the seam documents one structure to be. Two rather than one because the
    // draw below reads the structure at `MESH_DISPATCH_ARGS_BYTES`, and a
    // buffer holding only the first one ends exactly where that read begins —
    // which is what this fixture asked for until `plan_mesh_indirect` gained a
    // caller and said so.
    let mesh_args = device
        .create_buffer(&BufferDesc {
            label: Some("mesh dispatch args"),
            size: crate::MESH_DISPATCH_ARGS_BYTES * 2,
            usage: BufferUsage::INDIRECT | BufferUsage::STORAGE,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    recorder.clear();

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("mesh frame"),
        queue,
    });
    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("mesh"),
        color_attachments: &[],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(16, 16),
        timestamp_writes: None,
        statistics_writes: None,
    });
    // The same `bind_graphics_pipeline` a raster pipeline uses: the seam gives
    // both kinds one handle type, so there is no second bind to get wrong.
    encoder.bind_graphics_pipeline(pipeline);
    encoder.draw_mesh_tasks(3, 2, 1);
    let indirect = DrawIndirect {
        args: mesh_args,
        offset: crate::MESH_DISPATCH_ARGS_BYTES,
        draw_count: 1,
        stride: u32::try_from(crate::MESH_DISPATCH_ARGS_BYTES).expect("three words fit a u32"),
    };
    encoder.draw_mesh_tasks_indirect(&indirect);
    encoder.end_render_pass();
    let commands = encoder.finish().expect("recording succeeded");

    assert_eq!(
        recorder.command_names(),
        vec![
            "BeginRenderPass",
            "BindGraphicsPipeline",
            "DrawMeshTasks",
            "DrawMeshTasksIndirect",
            "EndRenderPass",
        ]
    );
    assert!(
        recorder
            .commands()
            .contains(&Command::DrawMeshTasks { x: 3, y: 2, z: 1 }),
        "the workgroup counts must survive into the stream, not merely the \
         command's name: {:?}",
        recorder.commands()
    );
    assert!(
        recorder
            .commands()
            .contains(&Command::DrawMeshTasksIndirect(indirect)),
        "the argument buffer and its offset must survive into the stream too — \
         they are the whole of what the indirect form says: {:?}",
        recorder.commands()
    );

    device.destroy_command_buffer(commands);
    device.destroy_buffer(mesh_args);
    // One destroy for both pipeline kinds, which is the other half of sharing
    // the handle type — a mesh pipeline left in the pool here would show up as
    // a leak at teardown.
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_pipeline_layout(layout);
    device.destroy_shader_module(module);
}

/// A mesh dispatch outside a render pass is the same mistake as a `draw`
/// outside one, and must be reported the same way.
///
/// The indirect form is held to one rule more, and it is the rule that form
/// adds: the argument buffer is the whole of what the call says, so a handle
/// that names nothing is a dispatch reading its group counts from a dead
/// allocation. Both are asserted from one recording, because the null backend
/// records every violation rather than stopping at the first.
#[test]
fn a_mesh_dispatch_outside_a_render_pass_is_refused() {
    let mut caps = NullInstance::gpu_driven()
        .adapter_caps(crate::AdapterId(0))
        .expect("the adapter describes itself");
    caps.features |= Features::MESH_SHADER;
    let instance = NullInstance::new(caps);
    let device = instance
        .create_device(&DeviceDesc {
            optional_features: caps.features,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("the preset opens");
    let recorder = instance.recorder();
    let queue = device.queue(QueueKind::Graphics).expect("graphics queue");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
    encoder.draw_mesh_tasks(1, 1, 1);
    // Created and destroyed before the call, so the handle is well-formed and
    // names nothing — which is what `need_live` is for and what a handle the
    // test never created could not distinguish.
    let dead = device
        .create_buffer(&BufferDesc {
            label: Some("mesh dispatch args"),
            size: 12,
            usage: BufferUsage::INDIRECT,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("buffer");
    device.destroy_buffer(dead);
    encoder.draw_mesh_tasks_indirect(&DrawIndirect {
        args: dead,
        offset: 0,
        draw_count: 1,
        stride: 12,
    });
    let commands = encoder.finish().expect("recorded, and carried past");
    let errors = recorder.validation_errors();
    for command in ["DrawMeshTasks", "DrawMeshTasksIndirect"] {
        assert!(
            errors.iter().any(|error| matches!(
                error,
                ValidationError::OutsidePass {
                    command: outside,
                    expected: "render",
                } if *outside == command
            )),
            "{command} outside a pass went unreported: {errors:?}"
        );
    }
    assert!(
        errors.iter().any(|error| matches!(
            error,
            ValidationError::DeadHandle {
                command: "DrawMeshTasksIndirect",
                kind: ObjectKind::Buffer,
                ..
            }
        )),
        "{errors:?}"
    );
    device.destroy_command_buffer(commands);
}
