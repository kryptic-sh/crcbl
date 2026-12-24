//! Unit tests for [`super::ForwardRenderer`].

mod draw_pipelines;
mod frame_extents;
mod instance_upload;
pub(super) mod lazy_content;
mod lazy_passes;
mod load_service;
mod mesh_variants;
mod page_reload;
mod partial_builds;
mod shadow_reach;
mod skin_cull;
mod upload_waits;
mod view_pipelines;

use super::*;
use crate::effects::{Antialiasing, EffectOverride};
use crate::scene::{
    DEMO_CUBE, DEMO_DUNES, DEMO_OPEN_BOX, DEMO_PYRAMID, DEMO_TEXTURED, DEMO_TINTED, DEMO_UNTINTED,
};
use crcbl_hal::null::{Event, NullInstance, ObjectKind, Recorder};
use crcbl_hal::{DeviceDesc, DrawIndirect, Features, Instance, QueueKind};

#[test]
fn refused_mesh_color_pipelines_release_successful_depth_pipelines() {
    let recorder = Recorder::new();
    let mut limits = crcbl_hal::Limits::desktop();
    limits.max_color_attachments = 2;
    let features = Features::COMPUTE | Features::MESH_SHADER;
    let instance = NullInstance::new(crcbl_hal::DeviceCaps { features, limits })
        .with_recorder(recorder.clone());
    let device = instance
        .create_device(&DeviceDesc {
            label: None,
            adapter: crcbl_hal::AdapterId(0),
            required_features: features,
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .unwrap();
    let queue = device.queue(QueueKind::Graphics).unwrap();
    let before = recorder.total_live_objects();
    let error = ForwardRenderer::with_scene_on_path(
        device.as_ref(),
        queue,
        Format::Rgba8UnormSrgb,
        &scene::demo(),
        GeometryPath::MeshShader,
    )
    .expect_err("three-target color pipelines must be refused");
    assert!(
        error
            .to_string()
            .contains("3 colour targets exceeds max_color_attachments 2"),
        "{error}"
    );
    assert!(
        recorder.events().iter().any(|event| matches!(
            event,
            Event::Created {
                kind: ObjectKind::GraphicsPipeline,
                ..
            }
        )),
        "the refusal must exercise cleanup of successful pipelines"
    );
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "partial pipeline construction leaked resources"
    );
    recorder.assert_valid();
}

#[test]
fn exact_geometry_path_overrides_preference_and_default_keeps_it() {
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven()
        .with_geometry_preference(GeometryPath::IndirectPerBatch)
        .with_recorder(recorder.clone());
    let device = instance
        .create_device(&DeviceDesc::for_adapter(crcbl_hal::AdapterId(0)))
        .unwrap();
    let queue = device.queue(QueueKind::Graphics).unwrap();
    assert_eq!(device.caps().geometry_path(), GeometryPath::IndirectCount);
    let default = ForwardRenderer::with_scene(
        device.as_ref(),
        queue,
        Format::Rgba8UnormSrgb,
        &scene::demo(),
    )
    .unwrap();
    assert_eq!(default.geometry_path(), GeometryPath::IndirectPerBatch);
    default.destroy(device.as_ref());
    recorder.clear();
    let mut exact = ForwardRenderer::with_scene_on_path(
        device.as_ref(),
        queue,
        Format::Rgba8UnormSrgb,
        &scene::demo(),
        GeometryPath::IndirectCount,
    )
    .unwrap();
    assert_eq!(exact.geometry_path(), GeometryPath::IndirectCount);
    let rendered = frame(device.as_ref(), &mut exact, queue);
    let commands = commands_in_pass(&recorder, "forward");
    assert!(commands.iter().any(|command| matches!(
        command,
        crcbl_hal::null::Command::DrawIndexedIndirectCount(_)
    )));
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, crcbl_hal::null::Command::DrawIndexedIndirect(_)))
    );
    rendered.finish(device.as_ref(), exact);
}

/// **A device with a draw index draws a range of buckets per call, and one
/// without it a call per bucket** — both indirect tails, read off the
/// recorded stream of a whole frame.
///
/// The ranged frame records one bind and one multi-draw per range in the
/// depth prepass, whose draws together cover every bucket exactly once,
/// and no count draw anywhere; the per-bucket frame records the call per
/// bucket it always did. Both frames' counters are what they recorded.
#[test]
fn a_draw_index_puts_the_geometry_passes_on_a_call_per_range() {
    use crcbl_hal::null::Command;

    let _seam = ssao_split_switch();
    for path in [GeometryPath::IndirectCount, GeometryPath::IndirectPerBatch] {
        for ranged in [false, true] {
            let optional = if ranged {
                Features::GPU_DRIVEN | Features::DRAW_INDEX
            } else {
                DeviceDesc::for_adapter(crcbl_hal::AdapterId(0)).optional_features
            };
            let (recorder, device, queue) = open_with(optional);
            let mut renderer = ForwardRenderer::with_scene_on_path(
                device.as_ref(),
                queue,
                Format::Rgba8UnormSrgb,
                &scene::demo(),
                path,
            )
            .expect("the demo scene builds");
            assert_eq!(renderer.range_limit.is_some(), ranged, "{path:?}");
            let buckets = renderer.bucket_modes.len();
            assert!(buckets > 1, "one bucket packs into one call either way");
            let rendered = frame(device.as_ref(), &mut renderer, queue);

            let commands = commands_in_pass(&recorder, "depth-prepass");
            let binds = commands
                .iter()
                .filter(|command| matches!(command, Command::BindGroup { slot: 0, .. }))
                .count();
            let draws: Vec<u32> = commands
                .iter()
                .filter_map(|command| match command {
                    Command::DrawIndexedIndirect(draw) => Some(draw.draw_count),
                    Command::DrawIndexedIndirectCount(draw) => {
                        assert!(!ranged, "{path:?}: a ranged pass records no count draw");
                        assert_eq!(draw.max_draw_count, 1);
                        Some(1)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(binds, draws.len(), "{path:?}: one bind per call");
            assert_eq!(
                draws.iter().sum::<u32>() as usize,
                buckets,
                "{path:?}: every bucket drawn once"
            );
            if ranged {
                assert!(
                    draws.len() < buckets,
                    "{path:?}: {draws:?} is a call per bucket over {buckets} buckets"
                );
            } else {
                assert_eq!(draws, vec![1; buckets], "{path:?}");
            }
            assert!(
                !recorder.commands().iter().any(
                    |command| ranged && matches!(command, Command::DrawIndexedIndirectCount(_))
                ),
                "{path:?}: a ranged frame records no count draw"
            );
            assert_eq!(
                renderer.counters().draws,
                recorded_draws(&recorder) as u64,
                "{path:?}, ranged {ranged}"
            );
            rendered.finish(device.as_ref(), renderer);
            recorder.assert_valid();
        }
    }
}

/// **A scene holding every material mode draws each pipeline's buckets as
/// one ranged call**, because the bucket table is numbered mode-major: the
/// depth prepass records one call per depth pipeline and the colour pass
/// one per sided pipeline, on both indirect tails.
///
/// Numbered mesh by mesh, the same scene alternates modes bucket by bucket
/// and every partition's runs are one bucket long, so the prepass would
/// record a call per bucket — the counts below are what tell the two
/// numberings apart, and the sums are what say every bucket still drew.
#[test]
fn every_mode_partition_of_a_ranged_frame_is_one_call() {
    use crcbl_hal::null::Command;
    use crcbl_shaders::mesh::GpuMaterial;

    let scene = {
        let mut scene = crate::scene::demo();
        while scene.materials.len() < 4 {
            scene.materials.push(GpuMaterial::UNTINTED);
        }
        let rows = [
            0,
            GpuMaterial::ALPHA_MODE_MASK,
            GpuMaterial::DOUBLE_SIDED,
            GpuMaterial::MODE_MASK,
        ];
        for (row, flags) in scene.materials.iter_mut().zip(rows) {
            row.flags = flags;
        }
        scene
    };
    for path in [GeometryPath::IndirectCount, GeometryPath::IndirectPerBatch] {
        let (recorder, device, queue) = open_with(Features::GPU_DRIVEN | Features::DRAW_INDEX);
        let mut renderer = ForwardRenderer::with_scene_on_path(
            device.as_ref(),
            queue,
            Format::Rgba8UnormSrgb,
            &scene,
            path,
        )
        .expect("the four-mode demo builds");
        assert!(renderer.range_limit.is_some(), "{path:?}");
        let buckets = renderer.bucket_modes.len();
        let per_mode = buckets / DEPTH_MODES.len();
        assert_eq!(
            per_mode * DEPTH_MODES.len(),
            buckets,
            "{path:?}: four twins"
        );
        assert!(
            per_mode > 1,
            "{path:?}: a mode of one bucket is one call under either numbering"
        );
        let rendered = frame(device.as_ref(), &mut renderer, queue);

        let draws = |label: &str| -> Vec<u32> {
            commands_in_pass(&recorder, label)
                .iter()
                .filter_map(|command| match command {
                    Command::DrawIndexedIndirect(draw) => Some(draw.draw_count),
                    _ => None,
                })
                .collect()
        };
        let prepass = draws("depth-prepass");
        assert_eq!(
            prepass,
            vec![u32::try_from(per_mode).expect("a few buckets"); DEPTH_MODES.len()],
            "{path:?}: one call per depth pipeline, each a whole mode"
        );
        let forward = draws("forward");
        assert_eq!(
            forward,
            vec![u32::try_from(2 * per_mode).expect("a few buckets"); 2],
            "{path:?}: one call per sided pipeline, each two adjacent modes"
        );
        rendered.finish(device.as_ref(), renderer);
        recorder.assert_valid();
    }
}

/// **Behind an amplification stage the mesh tail records one flat call per
/// partition, and without one a range of buckets per call on a device with
/// a draw index and a call per bucket without** — read off the recorded
/// stream of a whole frame.
///
/// The flat calls are [`flat_dispatch_calls`]: one structure each, the
/// colour pass's sided segments in region 0, under the segment's first
/// bucket's block — whatever the bucket count, and whether or not the
/// device granted a draw index, which the flat call does not read. Without
/// the stage the colour pass's calls, unrolled a structure at a time, are
/// exactly the per-bucket dispatches [`mesh_dispatch_calls`] names — every
/// bucket's own extents, each once. Either way the counters are what the
/// frame recorded.
#[test]
fn the_mesh_tail_records_a_flat_call_per_partition_behind_a_task_stage() {
    use crcbl_hal::null::Command;

    let _seam = ssao_split_switch();
    // `None` is the demo scene; `Some(n)` is `n` copies of its cube, one
    // bucket each, in one material mode — so one run of `n` buckets.
    for cubes in [None, Some(4), Some(33)] {
        for task in [Features::TASK_SHADER, Features::empty()] {
            for ranged in [false, true] {
                let case = format!("{cubes:?} cubes, {task:?}, ranged {ranged}");
                let recorder = Recorder::new();
                let optional = if ranged {
                    task | Features::DRAW_INDEX
                } else {
                    task
                };
                let (device, queue) = open_mesh_path(&recorder, optional);
                let mut scene = scene::demo();
                if let Some(cubes) = cubes {
                    scene.meshes = vec![scene.meshes[DEMO_CUBE].clone(); cubes as usize];
                    scene.capacities.meshes = cubes;
                    scene.capacities.vertices =
                        cubes * crcbl_shaders::mesh::CUBE_VERTEX_COUNT as u32;
                    scene.capacities.indices = cubes * crcbl_shaders::mesh::CUBE_INDEX_COUNT as u32;
                }
                let mut renderer = ForwardRenderer::with_scene_on_path(
                    device.as_ref(),
                    queue,
                    Format::Rgba8UnormSrgb,
                    &scene,
                    GeometryPath::MeshShader,
                )
                .expect("the mesh renderer builds");
                assert_eq!(renderer.range_limit.is_some(), ranged, "{case}");
                assert_eq!(renderer.culls_clusters(), !task.is_empty(), "{case}");
                let buckets = renderer.bucket_constants.len();
                assert!(buckets > 1, "one bucket packs into one call either way");
                let rendered = frame(device.as_ref(), &mut renderer, queue);

                let commands = commands_in_pass(&recorder, "forward");
                let bound: Vec<u32> = commands
                    .iter()
                    .filter_map(|command| match command {
                        Command::BindGroup {
                            slot: 0,
                            dynamic_offsets,
                            ..
                        } => Some(dynamic_offsets[0]),
                        _ => None,
                    })
                    .collect();
                let calls: Vec<DrawIndirect> = commands
                    .iter()
                    .filter_map(|command| match command {
                        Command::DrawMeshTasksIndirect(draw) => Some(*draw),
                        Command::DrawMeshTasks { .. }
                        | Command::DrawIndexedIndirect(_)
                        | Command::DrawIndexedIndirectCount(_) => {
                            panic!("{case}: the mesh tail recorded {command:?}")
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(bound.len(), calls.len(), "{case}: one bind per call");
                assert!(
                    calls
                        .iter()
                        .all(|call| call.stride == crcbl_shaders::draw_gen::MESH_ARGS_SIZE as u32),
                    "{case}: one structure a bucket, or a flat call's one"
                );
                if task.is_empty() {
                    // Each call a structure at a time: what a call per
                    // bucket would have recorded for the buckets it
                    // stands for.
                    let mut unrolled: Vec<DrawIndirect> = calls
                        .iter()
                        .flat_map(|call| {
                            (0..call.draw_count).map(|draw| DrawIndirect {
                                offset: call.offset + u64::from(draw) * u64::from(call.stride),
                                draw_count: 1,
                                ..*call
                            })
                        })
                        .collect();
                    unrolled.sort_by_key(|draw| draw.offset);
                    assert_eq!(
                        unrolled,
                        mesh_dispatch_calls(&renderer),
                        "{case}: every bucket's own extents, each once"
                    );
                    let counts: Vec<u32> = calls.iter().map(|call| call.draw_count).collect();
                    match (ranged, cubes) {
                        (false, _) => assert_eq!(counts, vec![1; buckets], "{case}"),
                        (true, Some(cubes)) => assert_eq!(counts, vec![cubes], "{case}"),
                        (true, None) => assert!(
                            calls.len() < buckets,
                            "{case}: {counts:?} is a call per bucket over {buckets} buckets"
                        ),
                    }
                } else {
                    let (expected, firsts) = flat_dispatch_calls(
                        &renderer,
                        crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED,
                    );
                    assert_eq!(calls, expected, "{case}: one flat call per sided partition");
                    assert_eq!(
                        bound,
                        firsts
                            .iter()
                            .map(|&bucket| renderer.bucket_constants[bucket as usize])
                            .collect::<Vec<_>>(),
                        "{case}: each under its segment's first bucket's block"
                    );
                }
                assert_eq!(
                    renderer.counters().draws,
                    recorded_draws(&recorder) as u64,
                    "{case}"
                );
                rendered.finish(device.as_ref(), renderer);
                recorder.assert_valid();
            }
        }
    }
}

/// **Draw `d` of a ranged mesh call reads the words bucket `first + d`'s own
/// block carries**, in every draw region.
///
/// The host half of `mesh_cluster.slang`'s "One call for a range of
/// buckets": a ranged call binds its first bucket's block alone, and the
/// SPIR-V stages add the draw index to its `start_at` and `bucket` and to
/// the two table words it names. So each bucket's block has to sit one word
/// past the one before in all four, and the table words have to hold the
/// bucket's own cluster base and count — read out of the bytes that reached
/// the device, since a block written wrong leaves the renderer's fields
/// right.
#[test]
fn a_mesh_block_names_the_words_a_ranged_draw_reads() {
    let recorder = Recorder::new();
    let (device, queue) = open_mesh_path(&recorder, Features::TASK_SHADER);
    let renderer = ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb)
        .expect("the mesh renderer builds");
    let blocks = recorder
        .buffer_bytes(renderer.draw_constants)
        .expect("the blocks are live");
    let tables = recorder
        .buffer_bytes(renderer.primary.draws.tables())
        .expect("the tables are live");
    let word = |bytes: &[u8], at: usize| {
        u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
    };
    let buckets = renderer.bucket_constants.len();
    assert!(buckets > 1, "a range needs two buckets to step between");
    let bucket_count = u32::try_from(buckets).expect("a few buckets");
    let stride = renderer.bucket_constants[1] - renderer.bucket_constants[0];
    let block = |region: u32, bucket: u32| {
        let at = ((region * bucket_count + bucket) * stride) as usize;
        let field = |index: usize| word(&blocks, at + index * 4);
        crcbl_shaders::meshlet::ClusterDrawConstants {
            start_at: field(0),
            cluster_base: field(1),
            cluster_count: field(2),
            bucket: field(3),
            group_stride: field(4),
            level_groups_at: field(5),
            cluster_base_at: field(6),
            cluster_count_at: field(7),
            chunk_starts_at: field(8),
            chunk_starts_end: field(9),
        }
    };
    let mut bases = Vec::new();
    for region in 0..crcbl_shaders::draw_gen::DRAW_REGIONS {
        let first = block(region, 0);
        for bucket in 0..bucket_count {
            let own = block(region, bucket);
            assert_eq!(
                word(&tables, own.cluster_base_at as usize * 4),
                own.cluster_base,
                "region {region} bucket {bucket}: the base word holds the base"
            );
            assert_eq!(
                word(&tables, own.cluster_count_at as usize * 4),
                own.cluster_count,
                "region {region} bucket {bucket}: the count word holds the count"
            );
            // What draw `bucket` of a call bound at bucket 0's block reads
            // — and a flat call's workgroup that found bucket `bucket` by
            // searching the chunk starts from bucket 0's word to the
            // region's end.
            assert_eq!(
                (
                    first.start_at + bucket,
                    first.bucket + bucket,
                    first.cluster_base_at + bucket,
                    first.cluster_count_at + bucket,
                    first.group_stride,
                    first.level_groups_at,
                    first.chunk_starts_at + bucket,
                    first.chunk_starts_end,
                ),
                (
                    own.start_at,
                    own.bucket,
                    own.cluster_base_at,
                    own.cluster_count_at,
                    own.group_stride,
                    own.level_groups_at,
                    own.chunk_starts_at,
                    own.chunk_starts_end,
                ),
                "region {region} bucket {bucket}"
            );
            assert_eq!(
                own.chunk_starts_at,
                crcbl_shaders::draw_gen::chunk_start_word(
                    renderer.primary.draws.visible_capacity(),
                    bucket_count,
                    region,
                    bucket,
                ),
                "region {region} bucket {bucket}: the word draw_gen writes its chunks' start into"
            );
            assert_eq!(
                own.chunk_starts_end - own.chunk_starts_at,
                bucket_count - bucket,
                "region {region} bucket {bucket}: the search ends at the region's end word"
            );
            if region == 0 {
                bases.push(own.cluster_base);
            }
        }
    }
    assert!(
        bases.windows(2).any(|pair| pair[0] != pair[1]),
        "the buckets' meshes start at different clusters, so a range reading its \
         first bucket's base for every draw would be seen: {bases:?}"
    );
    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

#[test]
fn exact_geometry_path_builds_supported_tails_and_refuses_missing_features_without_allocating() {
    for features in [
        Features::GPU_DRIVEN,
        Features::COMPUTE | Features::MESH_SHADER,
    ] {
        let recorder = Recorder::new();
        let instance = NullInstance::new(crcbl_hal::DeviceCaps {
            features,
            limits: crcbl_hal::Limits::desktop(),
        })
        .with_recorder(recorder.clone());
        let device = instance
            .create_device(&DeviceDesc {
                label: None,
                adapter: crcbl_hal::AdapterId(0),
                required_features: Features::COMPUTE,
                optional_features: features,
                compatible_surface: None,
            })
            .expect("null device opens");
        let queue = device.queue(QueueKind::Graphics).unwrap();
        for (path, required) in [
            (GeometryPath::IndirectPerBatch, Features::empty()),
            (GeometryPath::IndirectCount, Features::DRAW_INDIRECT_COUNT),
            (GeometryPath::MeshShader, Features::MESH_SHADER),
        ] {
            recorder.clear();
            let result = ForwardRenderer::with_scene_on_path(
                device.as_ref(),
                queue,
                Format::Rgba8UnormSrgb,
                &scene::demo(),
                path,
            );
            if features.contains(required) {
                let renderer = result.expect("supported exact tail builds");
                assert_eq!(renderer.geometry_path(), path);
                renderer.destroy(device.as_ref());
            } else {
                assert!(
                    matches!(result, Err(HalError::UnsupportedFeatures { missing }) if missing == required)
                );
                assert!(
                    recorder.events().is_empty(),
                    "unsupported selection must not touch device objects"
                );
            }
            recorder.assert_valid();
        }
    }
}

pub(super) fn open() -> (Recorder, Box<dyn Device>, QueueHandle) {
    open_with(DeviceDesc::for_adapter(crcbl_hal::AdapterId(0)).optional_features)
}

/// [`open`] asking for `optional_features` instead of
/// [`DeviceDesc::for_adapter`]'s.
///
/// The null preset *has* more than the default request asks for, and a
/// granted feature set is the intersection of the two — so this is how a test
/// reaches a device with something the ordinary one lacks. What it exists for
/// is [`Features::POLYGON_MODE_LINE`]: with the default request, `open`'s
/// device has no line fill mode, which is the other half of the wireframe
/// pair of tests below.
fn open_with(optional_features: Features) -> (Recorder, Box<dyn Device>, QueueHandle) {
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let device = instance
        .create_device(&DeviceDesc {
            optional_features,
            ..DeviceDesc::for_adapter(adapter.id)
        })
        .expect("the null backend always opens");
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    (recorder, device, queue)
}

/// Puts one of [`scene::demo`]'s meshes in the frame the way a caller does.
///
/// **Insertion order is what the caller decides**, and it is load-bearing:
/// the slot an object lands in is topic 25's hysteresis key. So
/// every test below places its objects in the order the frame used to hold
/// them — the cube first, wherever there is one.
/// The label of every graphics pipeline `recorder`'s device has created, in
/// creation order — so `labels[handle.index()]` names the pipeline a bind
/// of `handle` bound.
///
/// What lets two renderers' bind streams be compared: `build` compiles only
/// the mesh pipelines its scene draws with, so two scenes' renderers hand
/// out different handle values for the same pipeline, and a label is what
/// stays the same. Valid only while no graphics pipeline was destroyed,
/// since the pool reuses a freed slot — which this asserts.
fn graphics_pipeline_labels(recorder: &Recorder) -> Vec<String> {
    let events = recorder.events();
    assert!(
        !events.iter().any(|event| matches!(
            event,
            Event::Destroyed {
                kind: ObjectKind::GraphicsPipeline
            }
        )),
        "a graphics pipeline was destroyed, so a handle's index is no longer its creation \
         order"
    );
    events
        .into_iter()
        .filter_map(|event| match event {
            Event::Created {
                kind: ObjectKind::GraphicsPipeline,
                label,
            } => Some(label.unwrap_or_default()),
            _ => None,
        })
        .collect()
}

fn place_demo(
    renderer: &mut ForwardRenderer,
    mesh: usize,
    material: usize,
    transform: Mat4,
) -> InstanceHandle {
    renderer
        .add_instance(&InstanceDesc {
            mesh,
            material,
            transform,
        })
        .expect("a pool of thousands has room for a handful of objects")
}

/// [`scene::demo`]'s cube, placed **first** so it takes the pool slot it has
/// always had.
///
/// `begin_frame` used to write this object for every caller; the tests below
/// that are about a frame with something in it place it themselves now.
pub(super) fn place_cube(renderer: &mut ForwardRenderer, transform: Mat4) -> InstanceHandle {
    place_demo(renderer, DEMO_CUBE, DEMO_UNTINTED, transform)
}

/// The whole renderer builds and tears down against a backend with no
/// driver, which is what makes it testable on every CI leg.
#[test]
fn the_forward_renderer_builds_and_leaks_nothing() {
    let (recorder, device, queue) = open();
    let before = recorder.total_live_objects();
    let renderer = ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb)
        .expect("the null backend accepts every descriptor");
    assert_eq!(renderer.target_format(), Format::Rgba8UnormSrgb);
    assert!(recorder.total_live_objects() > before);
    renderer.destroy(device.as_ref());
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "every object created must be destroyed"
    );
    recorder.assert_valid();
}

/// The uniform ring really rotates, or a spinning cube is a
/// read-after-write hazard across submissions.
#[test]
fn the_uniform_ring_rotates() {
    let (_, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();

    let mut seen = Vec::new();
    for _ in 0..FRAMES_IN_FLIGHT * 2 {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        seen.push(renderer.primary.uniforms[renderer.frame]);
    }
    assert_ne!(
        seen[0], seen[1],
        "consecutive frames must not share a buffer"
    );
    assert_eq!(seen[0], seen[FRAMES_IN_FLIGHT], "and the ring must wrap");
    renderer.destroy(device.as_ref());
}

/// **The tonemap's block is a ring too, and it carries the exposure the
/// caller set.**
///
/// The bytes are the observable rather than the field, because the field is
/// what a renderer that never wired the block up would also have: the claim
/// is that the number reaches the buffer `tonemap.slang` reads, and only the
/// null recorder's write log can say so.
///
/// The default is checked first — a renderer nobody has called
/// [`ForwardRenderer::set_exposure`] on writes the value the shader's
/// `EXPOSURE` constant held, under
/// [`ForwardRenderer::set_tonemap_curve`]'s own default.
#[test]
fn the_tonemap_block_holds_the_exposure_and_rotates_with_the_frame() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();

    renderer
        .begin_frame(device.as_ref(), &camera, &light, (64, 48))
        .expect("write");
    assert_eq!(
        recorder
            .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
            .expect("begin_frame wrote the block"),
        crcbl_shaders::tonemap::TonemapParams {
            exposure: crcbl_shaders::tonemap::DEFAULT_EXPOSURE,
            curve: crcbl_shaders::tonemap::TonemapCurve::Aces,
            auto_exposure: false,
            coverage_alpha: false,
        }
        .to_bytes(),
        "an untouched renderer must write the exposure the constant used to hold, \
         under the operator this renderer starts on",
    );

    // A value that is neither the default nor a bound, so a block left at
    // either would fail.
    renderer.set_exposure(3.5);
    let mut slots = Vec::new();
    for _ in 0..FRAMES_IN_FLIGHT * 2 {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        slots.push(renderer.primary.tonemap_uniforms[renderer.frame]);
        assert_eq!(
            recorder
                .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
                .expect("begin_frame wrote the block"),
            crcbl_shaders::tonemap::TonemapParams {
                exposure: 3.5,
                curve: crcbl_shaders::tonemap::TonemapCurve::Aces,
                auto_exposure: false,
                coverage_alpha: false,
            }
            .to_bytes(),
            "the frame's own block must carry the exposure in force",
        );
    }
    assert_ne!(
        slots[0], slots[1],
        "consecutive frames must not share a block"
    );
    assert_eq!(slots[0], slots[FRAMES_IN_FLIGHT], "and the ring must wrap");

    renderer.destroy(device.as_ref());
}

/// **The curve reaches the block, and a caller can move it off the
/// default.**
///
/// The selector is a lane of the same ring the exposure rides in, and a lane
/// nothing wrote would read as
/// [`TonemapCurve::Clamp`](crcbl_shaders::tonemap::TonemapCurve::Clamp)
/// whatever a caller asked for — a setter that compiles, a frame that looks
/// right, and a curve that never runs. Since the renderer now *starts* on
/// the fit, that failure would read as a working default, so the check runs
/// in both directions: the untouched block carries the fit, and asking for
/// the clamp changes the bytes on every frame of the ring.
#[test]
fn the_tonemap_block_carries_the_curve_a_caller_selected() {
    use crcbl_shaders::tonemap::TonemapCurve;

    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();

    assert_eq!(
        renderer.tonemap_curve(),
        TonemapCurve::Aces,
        "a renderer nobody configured must run the operator the goldens were blessed under",
    );
    renderer
        .begin_frame(device.as_ref(), &camera, &light, (64, 48))
        .expect("write");
    let by_default = recorder
        .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
        .expect("begin_frame wrote the block");

    renderer.set_tonemap_curve(TonemapCurve::Clamp);
    assert_eq!(renderer.tonemap_curve(), TonemapCurve::Clamp);
    for _ in 0..FRAMES_IN_FLIGHT * 2 {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        let written = recorder
            .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
            .expect("begin_frame wrote the block");
        assert_eq!(
            written,
            crcbl_shaders::tonemap::TonemapParams {
                exposure: crcbl_shaders::tonemap::DEFAULT_EXPOSURE,
                curve: TonemapCurve::Clamp,
                auto_exposure: false,
                coverage_alpha: false,
            }
            .to_bytes(),
            "every frame of the ring must carry the selected curve",
        );
        assert_ne!(
            written, by_default,
            "and it must differ from the block a default renderer writes",
        );
    }

    // **A readout runs the clamp whatever was selected**, and the selection
    // survives it: the caller's curve is still the caller's, the frame's is
    // the identity, and the shaded frame after gets the curve back. Asked of
    // the fit, which is the selection a readout has something to lose under.
    renderer.set_tonemap_curve(TonemapCurve::Aces);
    renderer.set_normals_view(true);
    assert_eq!(renderer.tonemap_curve(), TonemapCurve::Aces);
    assert_eq!(renderer.resolved_tonemap_curve(), TonemapCurve::Clamp);
    renderer
        .begin_frame(device.as_ref(), &camera, &light, (64, 48))
        .expect("write");
    assert_eq!(
        recorder
            .buffer_bytes(renderer.primary.tonemap_uniforms[renderer.frame])
            .expect("begin_frame wrote the block"),
        crcbl_shaders::tonemap::TonemapParams {
            exposure: crcbl_shaders::tonemap::DEFAULT_EXPOSURE,
            curve: TonemapCurve::Clamp,
            auto_exposure: false,
            coverage_alpha: false,
        }
        .to_bytes(),
        "a debug view's block must carry the clamp, since its pixels are data",
    );
    renderer.set_normals_view(false);
    assert_eq!(renderer.resolved_tonemap_curve(), TonemapCurve::Aces);

    renderer.destroy(device.as_ref());
}

/// **The exposure is clamped where it is set**, so no caller can reach a
/// frame it cannot get back from.
///
/// Each case is a different way of leaving the range, and the NaN one is the
/// reason [`ForwardRenderer::set_exposure`] does not use `f32::clamp`: that
/// propagates a NaN into the block, which is a frame of NaN pixels with no
/// key to press to escape it.
#[test]
fn the_exposure_setter_clamps_to_a_range_a_caller_can_come_back_from() {
    let (_, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    assert!(
        (renderer.exposure() - crcbl_shaders::tonemap::DEFAULT_EXPOSURE).abs() < f32::EPSILON,
        "the default is {}",
        renderer.exposure(),
    );

    for (asked, expected) in [
        (2.0, 2.0),
        (EXPOSURE_MAX * 4.0, EXPOSURE_MAX),
        (f32::INFINITY, EXPOSURE_MAX),
        (EXPOSURE_MIN / 4.0, EXPOSURE_MIN),
        (0.0, EXPOSURE_MIN),
        (-8.0, EXPOSURE_MIN),
        (f32::NEG_INFINITY, EXPOSURE_MIN),
        (f32::NAN, EXPOSURE_MIN),
    ] {
        renderer.set_exposure(asked);
        assert!(
            (renderer.exposure() - expected).abs() < f32::EPSILON,
            "{asked} was clamped to {}, not {expected}",
            renderer.exposure(),
        );
    }

    renderer.destroy(device.as_ref());
}

/// **The debug views resolve in one order, however they are set.**
///
/// Every one of them rides in one float lane and the shaders test the
/// outermost threshold first, so a renderer with two switches on draws
/// exactly one picture — and which one has to be a rule rather than
/// whichever branch a caller's setter happened to run last. Every
/// combination of the switches is walked, because a precedence written as an
/// `if` chain is right for most of them by accident: a chain in the wrong
/// order agrees with this one on every combination where at most one switch
/// is set.
///
/// **The two innermost views are the exception the walk is worth most for.**
/// [`DebugView::Cascades`] keeps the shaded picture rather than replacing
/// it, so it resolves *last* and its sentinel runs the other way down the
/// lane; [`DebugView::ShadowAtlas`] resolves just above it and carries the
/// *off* sentinel, because it is a pass rather than a branch. Every
/// combination where either is set beside a replacing view is a combination
/// an order written any other way answers differently, and there is no
/// single-switch case that could tell them apart.
///
/// [`ForwardRenderer::debug_view`] is asserted beside the lane, so the value
/// a panel reads back and the value the shader branches on cannot drift —
/// they are the same function.
#[test]
fn the_debug_views_resolve_in_one_order_however_they_are_set() {
    // `w` of the second `float4` of the block — the lane
    // `the_normals_view_moves_the_ambients_last_lane_and_no_other_byte`
    // spells out, and for its reason.
    const AMBIENT_W: usize = 64 + 16 + 12;

    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();

    for bent in [false, true] {
        for motion in [false, true] {
            for occlusion in [false, true] {
                for heatmap in [false, true] {
                    for lod in [false, true] {
                        for normals in [false, true] {
                            for (atlas, cascades) in [false, true]
                                .into_iter()
                                .flat_map(|atlas| [false, true].map(|cascades| (atlas, cascades)))
                            {
                                renderer.set_bent_normal_view(bent);
                                renderer.set_motion_view(motion);
                                renderer.set_occlusion_view(occlusion);
                                renderer.set_heatmap(heatmap);
                                renderer.set_lod_view(lod);
                                renderer.set_normals_view(normals);
                                renderer.set_atlas_view(atlas);
                                renderer.set_cascade_view(cascades);
                                let set = format!(
                                    "bent={bent} motion={motion} occlusion={occlusion} \
                             heatmap={heatmap} lod={lod} normals={normals} \
                             atlas={atlas} cascades={cascades}"
                                );
                                // Each switch reads back what it was set to, whatever
                                // the others are: a caller's toggle is about the
                                // caller's setting, and only `debug_view` is about the
                                // picture.
                                assert_eq!(renderer.bent_normal_view(), bent);
                                assert_eq!(renderer.motion_view(), motion);
                                assert_eq!(renderer.occlusion_view(), occlusion);
                                assert_eq!(renderer.heatmap(), heatmap);
                                assert_eq!(renderer.lod_view(), lod);
                                assert_eq!(renderer.normals_view(), normals);
                                assert_eq!(renderer.atlas_view(), atlas);
                                assert_eq!(renderer.cascade_view(), cascades);

                                let expected = if bent {
                                    DebugView::BentNormal
                                } else if motion {
                                    DebugView::Motion
                                } else if occlusion {
                                    DebugView::AmbientOcclusion
                                } else if heatmap {
                                    DebugView::Heatmap
                                } else if lod {
                                    DebugView::LodTint
                                } else if normals {
                                    DebugView::Normals
                                } else if atlas {
                                    // **Below every replacing view above and
                                    // above the tint below**, which is the
                                    // half of this order no single-switch
                                    // case reaches: with a replacing view
                                    // also set the frame is that view's, and
                                    // with the tint also set the frame is the
                                    // atlas.
                                    DebugView::ShadowAtlas
                                } else if cascades {
                                    // **Last, which is the half of this order a
                                    // chain in any other arrangement would get
                                    // right by accident.** The cascade tint is a
                                    // multiply on the shaded picture, so every
                                    // combination that also names a replacing
                                    // view has to resolve to *that* view — and
                                    // those are exactly the combinations an
                                    // `if cascades` written one line higher
                                    // would answer differently.
                                    DebugView::Cascades
                                } else {
                                    DebugView::Shaded
                                };
                                assert_eq!(renderer.debug_view(), expected, "{set}");

                                renderer
                                    .begin_frame(device.as_ref(), &camera, &light, (64, 48))
                                    .expect("write");
                                let block = recorder
                                    .buffer_bytes(renderer.primary.uniforms[renderer.frame])
                                    .expect("begin_frame wrote the block");
                                let sentinel = match expected {
                                    DebugView::BentNormal => {
                                        mesh::FrameUniforms::BENT_NORMAL_VIEW_ON
                                    }
                                    DebugView::Motion => mesh::FrameUniforms::MOTION_VIEW_ON,
                                    DebugView::AmbientOcclusion => {
                                        mesh::FrameUniforms::OCCLUSION_VIEW_ON
                                    }
                                    DebugView::Heatmap => mesh::FrameUniforms::HEATMAP_VIEW_ON,
                                    DebugView::LodTint => mesh::FrameUniforms::LOD_VIEW_ON,
                                    DebugView::Normals => mesh::FrameUniforms::NORMALS_VIEW_ON,
                                    DebugView::Cascades => mesh::FrameUniforms::CASCADE_VIEW_ON,
                                    // **The atlas view carries the *off*
                                    // sentinel**, which is what makes this
                                    // assertion say something rather than
                                    // restate `debug_view_lane`: the colour
                                    // pass draws the shaded picture and
                                    // `crate::atlas_view`'s pass replaces
                                    // it, so a lane of its own here would be
                                    // a threshold no shader tests.
                                    DebugView::ShadowAtlas | DebugView::Shaded => {
                                        mesh::FrameUniforms::NORMALS_VIEW_OFF
                                    }
                                };
                                assert_eq!(
                                    &block[AMBIENT_W..AMBIENT_W + 4],
                                    &sentinel.to_le_bytes(),
                                    "{set} resolved to {expected:?}, and the lane says otherwise"
                                );
                                // And the resolve comes off for every one of them:
                                // these frames are read back as data, so their colours
                                // have to stay the ones the shader wrote — see
                                // `resolved_effects`. The whole slot rather than one
                                // tier of it, because which tier the default carries
                                // is not what this is about.
                                assert_eq!(
                                    renderer.effects().intersects(Antialiasing::SLOT),
                                    expected == DebugView::Shaded,
                                    "{set}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    renderer.destroy(device.as_ref());
}

/// **The atlas viewer records one pass, and only on the frame it is the view
/// showing.**
///
/// The mechanism no other check in this file can see. Every other debug view
/// is a lane of the frame block, so
/// [`the_debug_views_resolve_in_one_order_however_they_are_set`] observes it
/// by reading four bytes; this one is a *pass*, and "the pass was recorded"
/// is a claim about the command stream and about nothing else. A switch that
/// resolved correctly and recorded nothing would satisfy every other
/// assertion in this module and draw the frame unchanged.
///
/// Three arms, and the third is the one that makes the first two mean
/// something:
///
/// * off — no pass at all, which is what makes the off position
///   bit-identical for every golden in this workspace;
/// * on — the pass, with the full-screen triangle in it;
/// * on **beside a replacing view** — no pass, because
///   [`ForwardRenderer::debug_view`] resolved to that view and the atlas is
///   not what this frame draws. That is the half a `self.atlas_view` read at
///   the recording site would get wrong while passing both arms above.
///
/// [`the_debug_views_resolve_in_one_order_however_they_are_set`]: fn@the_debug_views_resolve_in_one_order_however_they_are_set
/// **The shadow atlas viewer replaces the tonemap and the ground grid, and
/// the draw count follows.**
///
/// The viewer fills every display pixel with a `DontCare` load, so a
/// tonemapped frame or a grid recorded under it is stored and discarded.
/// The pass counts go red if either comes back; the counter goes red if
/// `counters` still charges the frame for the triangles it no longer
/// records.
#[test]
fn the_atlas_viewer_replaces_the_display_passes_and_the_count_follows() {
    let _seam = ssao_split_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    renderer
        .set_ground_grid(device.as_ref(), Some(GridStyle::default()))
        .expect("the null backend builds every pipeline");
    renderer.set_atlas_view(true);
    assert_eq!(renderer.debug_view(), DebugView::ShadowAtlas);

    let viewing = frame(device.as_ref(), &mut renderer, queue);
    let opened = |label: &str| {
        recorder
            .commands()
            .iter()
            .filter(|command| {
                matches!(command.opens_pass(), Some((_, Some(recorded))) if recorded == label)
            })
            .count()
    };
    assert_eq!(opened(crate::atlas_view::LABEL), 1);
    assert_eq!(opened("tonemap"), 0, "the viewer discards the tonemap");
    assert_eq!(opened("grid"), 0, "and the grid drawn over it");
    assert_eq!(
        renderer.counters().draws,
        recorded_draws(&recorder) as u64,
        "the counter charges the frame for exactly the draws it recorded"
    );
    viewing.finish(device.as_ref(), renderer);
}

#[test]
fn the_atlas_viewer_records_its_pass_only_when_it_is_the_view_showing() {
    use crcbl_hal::null::Command;

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let (camera, sun) = (Camera::default(), DirectionalLight::default());

    // How many times the viewer's pass was opened since `from`, which is
    // where the previous arm's commands ended.
    let opened = |from: usize| {
        recorder.commands()[from..]
            .iter()
            .filter(|command| {
                matches!(
                    command.opens_pass(),
                    Some((_, Some(recorded))) if recorded == crate::atlas_view::LABEL
                )
            })
            .count()
    };

    let shaded = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    assert_eq!(
        opened(0),
        0,
        "a frame drawing the shaded picture recorded the atlas viewer's pass"
    );
    let after_shaded = recorder.commands().len();
    shaded.release(device);

    renderer.set_atlas_view(true);
    assert_eq!(renderer.debug_view(), DebugView::ShadowAtlas);
    let viewing = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    assert_eq!(
        opened(after_shaded),
        1,
        "the atlas viewer is on and its pass was not recorded exactly once"
    );
    // And what it recorded is the over-sized triangle and nothing else: a
    // pass that bound a pipeline and drew no vertices would open above and
    // leave the frame the tonemap wrote.
    let drawn: Vec<(u32, u32)> = commands_in_pass(&recorder, crate::atlas_view::LABEL)
        .into_iter()
        .filter_map(|command| match command {
            Command::Draw {
                vertices,
                instances,
            } => Some((
                vertices.end - vertices.start,
                instances.end - instances.start,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(drawn, vec![(crate::atlas_view::FULLSCREEN_VERTICES, 1)]);
    let after_viewing = recorder.commands().len();
    viewing.release(device);

    // The switch left on, and a replacing view asked for over the top of it.
    renderer.set_normals_view(true);
    assert_eq!(
        renderer.debug_view(),
        DebugView::Normals,
        "the atlas view does not lose to a replacing view, so the arm below asks nothing"
    );
    let normals = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    assert_eq!(
        opened(after_viewing),
        0,
        "the frame resolved to the normals view and still recorded the atlas viewer's \
         pass over the top of it"
    );
    normals.release(device);

    renderer.destroy(device);
}

/// **The heatmap moves the ambient's last lane and no other byte**, and
/// switching it off puts the block back.
///
/// The normals view's assertion below, for the outermost of the three: the
/// overlay costs one lane, so every golden image ever blessed is untouched
/// by the feature existing. The `lod_params` row the heatmap reads is
/// written every frame whether it is on or not — it is the numbers the
/// selection used — so this compares two frames of the *same* camera and
/// budget, where that row is equal on both sides and any byte outside the
/// lane is a real difference.
#[test]
fn the_heatmap_moves_the_ambients_last_lane_and_no_other_byte() {
    const AMBIENT_W: usize = 64 + 16 + 12;

    // Held for the whole comparison, and it is not this check's own knob:
    // `r_shadow_filter` and `r_shadow_split` land in the block's
    // `shadow_filter` row on every `begin_frame`, and the filter checks in
    // this module move them under this lock while `cargo test` runs the
    // module's checks as threads of one process. Two frames read either side
    // of such a move differ at that row, which is outside every lane below —
    // one run in twelve, measured 2026-09-04.
    let _filter = shadow_filter_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();
    let block = |renderer: &mut ForwardRenderer| -> Vec<u8> {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        recorder
            .buffer_bytes(renderer.primary.uniforms[renderer.frame])
            .expect("begin_frame wrote the block")
    };

    assert!(
        !renderer.heatmap(),
        "the heatmap has to be off in a renderer nobody has asked",
    );
    let shaded = block(&mut renderer);
    assert_eq!(
        &shaded[AMBIENT_W..AMBIENT_W + 4],
        &mesh::FrameUniforms::NORMALS_VIEW_OFF.to_le_bytes(),
        "an untouched renderer must write the value every golden image was blessed with",
    );

    renderer.set_heatmap(true);
    let heatmap = block(&mut renderer);
    assert_eq!(
        &heatmap[AMBIENT_W..AMBIENT_W + 4],
        &mesh::FrameUniforms::HEATMAP_VIEW_ON.to_le_bytes(),
        "the switch has to reach the lane the mesh stage branches on",
    );
    let outside: Vec<usize> = shaded
        .iter()
        .zip(heatmap.iter())
        .enumerate()
        .filter(|(at, (was, now))| was != now && !(AMBIENT_W..AMBIENT_W + 4).contains(at))
        .map(|(at, _)| at)
        .collect();
    assert!(
        outside.is_empty(),
        "the frame block changed at {outside:?}, which is outside the heatmap's own lane",
    );

    renderer.set_heatmap(false);
    assert_eq!(
        block(&mut renderer),
        shaded,
        "switching the view off has to put the block back, not just stop reporting it",
    );

    renderer.destroy(device.as_ref());
}

/// **The normals view moves one lane of the frame block and nothing else.**
///
/// The mechanism, at the level a null device can observe it: which bytes of
/// the buffer `mesh.slang` reads changed. A field on the renderer would say
/// only that a flag moved; the block is what the shader actually branches on.
///
/// Four claims, and each rules out a different way of passing wrongly:
///
/// * an untouched renderer writes [`FrameUniforms::NORMALS_VIEW_OFF`] — which
///   is what makes every golden image untouched by this feature;
/// * switching on writes [`FrameUniforms::NORMALS_VIEW_ON`] into the lane the
///   shader reads, at the offset `std140` puts it at rather than at one this
///   test picked;
/// * **those four bytes are the only ones that moved**, so the switch did not
///   come at the cost of the ambient colour beside it or of any matrix;
/// * and switching off puts the block back exactly, so the view is a toggle
///   rather than a one-way door.
///
/// [`FrameUniforms::NORMALS_VIEW_OFF`]: crcbl_shaders::mesh::FrameUniforms::NORMALS_VIEW_OFF
/// [`FrameUniforms::NORMALS_VIEW_ON`]: crcbl_shaders::mesh::FrameUniforms::NORMALS_VIEW_ON
#[test]
fn the_normals_view_moves_the_ambients_last_lane_and_no_other_byte() {
    // `w` of the second `float4` of the block: one `float4x4`, one `float4`,
    // then three floats of ambient colour. Spelled as the sum rather than as
    // `92` so that a member arriving before it is a compile-time question
    // about `FrameUniforms`' own layout and not a silent read of a matrix.
    const AMBIENT_W: usize = 64 + 16 + 12;

    // Held for the whole comparison, and it is not this check's own knob:
    // `r_shadow_filter` and `r_shadow_split` land in the block's
    // `shadow_filter` row on every `begin_frame`, and the filter checks in
    // this module move them under this lock while `cargo test` runs the
    // module's checks as threads of one process. Two frames read either side
    // of such a move differ at that row, which is outside every lane below —
    // one run in twelve, measured 2026-09-04.
    let _filter = shadow_filter_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let camera = Camera::default();
    let light = DirectionalLight::default();
    let block = |renderer: &mut ForwardRenderer| -> Vec<u8> {
        renderer
            .begin_frame(device.as_ref(), &camera, &light, (64, 48))
            .expect("write");
        recorder
            .buffer_bytes(renderer.primary.uniforms[renderer.frame])
            .expect("begin_frame wrote the block")
    };

    assert!(
        !renderer.normals_view(),
        "the normals view has to be off in a renderer nobody has asked",
    );
    let shaded = block(&mut renderer);
    assert_eq!(
        &shaded[AMBIENT_W..AMBIENT_W + 4],
        &mesh::FrameUniforms::NORMALS_VIEW_OFF.to_le_bytes(),
        "an untouched renderer must write the value every golden image was blessed with",
    );

    renderer.set_normals_view(true);
    assert!(renderer.normals_view());
    let normals = block(&mut renderer);
    assert_eq!(
        &normals[AMBIENT_W..AMBIENT_W + 4],
        &mesh::FrameUniforms::NORMALS_VIEW_ON.to_le_bytes(),
        "the switch has to reach the lane the fragment stage branches on",
    );
    // The bytes that moved, and they all have to be inside the lane — not
    // *all* of the lane, because `0.0f` and `1.0f` share their two low bytes
    // and an equality against the whole range would be a test about IEEE 754
    // rather than about the block.
    let outside: Vec<usize> = shaded
        .iter()
        .zip(normals.iter())
        .enumerate()
        .filter(|(at, (was, now))| was != now && !(AMBIENT_W..AMBIENT_W + 4).contains(at))
        .map(|(at, _)| at)
        .collect();
    assert!(
        outside.is_empty(),
        "the frame block changed at {outside:?}, which is outside the normals view's own lane",
    );

    renderer.set_normals_view(false);
    assert!(!renderer.normals_view());
    assert_eq!(
        block(&mut renderer),
        shaded,
        "switching the view off has to put the block back, not just stop reporting it",
    );

    renderer.destroy(device.as_ref());
}

/// **A frame uploads the instances a caller moved, and a frame nobody moved
/// anything in uploads nothing at all.**
///
/// The second half is the stronger claim and it is the one that needed the
/// cube to become an ordinary instance: `begin_frame` used to take the
/// cube's transform as an argument and write it into the pool every frame,
/// so that slot was dirty in every ring slot forever and a motionless scene
/// paid a spinning one's transfer. The bytes were identical, so no golden
/// image could ever have shown it — the recorder's write log is the only
/// place the difference is visible.
///
/// The pyramid is here so that "only the one that moved" is a claim about a
/// choice: with one instance in the array, uploading it and uploading
/// everything are the same event.
#[test]
fn only_the_instance_that_moved_is_uploaded() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let instance_buffers = renderer.instances.buffers().to_vec();
    let cube = place_cube(&mut renderer, Mat4::IDENTITY);
    place_demo(
        &mut renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        Mat4::from_translation(Vec3::X),
    );

    // Both instances are dirty in *every* slot when they are inserted, so
    // the first frames upload both however well delta upload works. The ring
    // has to be walked right through before an upload is evidence about the
    // delta rather than about initialisation.
    let frame = |renderer: &mut ForwardRenderer| {
        renderer
            .begin_frame(
                device.as_ref(),
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
    };
    for _ in 0..FRAMES_IN_FLIGHT {
        frame(&mut renderer);
    }
    let instance_writes = |from: usize| -> Vec<(u64, usize)> {
        recorder
            .events()
            .into_iter()
            .skip(from)
            .filter_map(|event| match event {
                crcbl_hal::null::Event::BufferWritten {
                    buffer,
                    offset,
                    len,
                } if instance_buffers.contains(&buffer) => Some((offset, len)),
                _ => None,
            })
            .collect()
    };

    let before = recorder.events().len();
    frame(&mut renderer);
    assert_eq!(
        instance_writes(before),
        [],
        "a frame in which nothing moved must upload no instance bytes at all"
    );

    let before = recorder.events().len();
    let model = ForwardRenderer::spin(1.25);
    renderer.set_instance(
        cube,
        &InstanceDesc {
            mesh: DEMO_CUBE,
            material: DEMO_UNTINTED,
            transform: model,
        },
    );
    frame(&mut renderer);
    assert_eq!(
        renderer
            .instances
            .get(cube)
            .expect("the cube is live")
            .transform,
        model.to_cols_array(),
        "the model matrix must land in the instance, not the uniform block"
    );
    let cube_at = u64::from(renderer.instances.index(cube).expect("the cube is live"))
        * crcbl_shaders::mesh::INSTANCE_STRIDE as u64;
    assert_eq!(
        instance_writes(before),
        [(cube_at, crcbl_shaders::mesh::INSTANCE_STRIDE)],
        "a steady-state frame must upload exactly the one instance that changed"
    );

    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **An object takes one pool slot, a rewrite keeps it, and a removal gives
/// it back for the next object to reuse.**
///
/// The three-call bookkeeping every caller of the instance API depends on,
/// checked on the pool rather than on the recorder. A `set_instance` that
/// inserted instead would take a fresh slot per call — the pool exhausted in
/// a few thousand frames of a caller that writes a transform per frame, which
/// is what every sample does — and every slot it abandoned would stay
/// **live**, so the frame would draw a copy of the object at each transform
/// it had ever been given. Neither is something a golden image would show
/// until the pool ran out.
///
/// `only_the_instance_that_moved_is_uploaded` is the delta half of this and
/// reads the recorder; this is the bookkeeping half and reads the pool, which
/// is where an abandoned slot would still be counted.
///
/// Run over every mesh of [`scene::demo`], because the DAG is the one whose
/// slot carries topic 25's hysteresis state — the reuse below is
/// exactly what [`ForwardRenderer::add_instance`] documents as inheriting a
/// previous occupant's expanded groups.
#[test]
fn an_object_takes_one_slot_and_a_removal_gives_it_back() {
    for mesh in [DEMO_CUBE, DEMO_PYRAMID, DEMO_OPEN_BOX, DEMO_DUNES] {
        let (recorder, device, queue) = open();
        let mut renderer =
            ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
        // The null backend takes an indirect tail, so the DAG is placeable
        // here; the arm that cannot select a level refuses before an
        // application ever calls this.
        assert!(
            renderer.selects_levels(),
            "an indirect tail chooses a level for every mesh, DAG included"
        );
        // What the pool holds before anything is placed, which is nothing: a
        // renderer places no object of its own any more.
        let resident = renderer.instances.len();
        assert_eq!(resident, 0, "a fresh renderer holds no objects");

        let first = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        let handle = place_demo(&mut renderer, mesh, DEMO_UNTINTED, first);
        assert_eq!(
            renderer.instances.len(),
            resident + 1,
            "mesh {mesh}: add_instance takes one slot"
        );

        // The rewrite is the whole test: the same handle, the same slot
        // count, and the new transform in it.
        let second = Mat4::from_translation(Vec3::new(-4.0, 5.0, -6.0));
        renderer.set_instance(
            handle,
            &InstanceDesc {
                mesh,
                material: DEMO_UNTINTED,
                transform: second,
            },
        );
        assert_eq!(
            renderer.instances.len(),
            resident + 1,
            "mesh {mesh}: set_instance must rewrite its instance, not insert a second"
        );
        assert_eq!(
            renderer.instances.slot_count(),
            u32::try_from(resident + 1).expect("a handful of instances"),
            "mesh {mesh}: set_instance must not have reached past the slot it holds"
        );
        assert_eq!(
            renderer
                .instances
                .get(handle)
                .unwrap_or_else(|| panic!("mesh {mesh}: the instance is live"))
                .transform,
            second.to_cols_array(),
            "mesh {mesh}: set_instance must have written the second transform"
        );

        // And a removal gives the slot back, so a caller toggling an object
        // is not a leak either.
        renderer.remove_instance(handle);
        assert_eq!(
            renderer.instances.len(),
            resident,
            "mesh {mesh}: remove_instance must free the slot rather than hide the object"
        );
        place_demo(&mut renderer, mesh, DEMO_UNTINTED, first);
        assert_eq!(
            renderer.instances.slot_count(),
            u32::try_from(resident + 1).expect("a handful of instances"),
            "mesh {mesh}: the object after a removal must reuse the freed slot"
        );

        renderer.destroy(device.as_ref());
        recorder.assert_valid();
    }
}

/// **The description resolves to the ids the renderer used to hand itself**:
/// one table entry per description mesh, in description order, with the DAG
/// occupying one per level after them — and every level's vertex base
/// measured from level 0's, which is zero.
///
/// Upload order is what decides a mesh id, and `cull.slang` reads a bounding
/// box out of the entry the *instance* names. So a description walked in
/// another order, or a DAG whose levels landed among the flat meshes, would
/// leave every instance naming a mesh that is not its own: the cube culled
/// against the pyramid's box, the dunes patch drawn as an open box. Every
/// one of those is a frame that still looks like a frame.
///
/// The bases are asserted against the table bytes rather than against
/// `ResidentMesh`, because the table is what the GPU reads.
#[test]
fn the_description_resolves_to_the_ids_it_was_written_in() {
    let (recorder, device, queue) = open();
    let renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");

    assert_eq!(
        renderer.mesh_ids,
        [0, 1, 2, 3],
        "the four description meshes take the first four table entries, in order"
    );

    // The DAG's coarser levels follow level 0, so a cut that spans them
    // reads entries the flat meshes never occupied.
    let scene = scene::demo();
    let Geometry::Dag { dag, .. } = &scene.meshes[DEMO_DUNES].geometry else {
        panic!("the demo description's fourth mesh is the DAG");
    };
    let level_ids: Vec<u32> = (0..dag.levels.len())
        .map(|level| renderer.mesh_ids[DEMO_DUNES] + level as u32)
        .collect();
    assert!(
        level_ids
            .iter()
            .all(|&id| id > renderer.mesh_ids[DEMO_OPEN_BOX]),
        "every dunes level is past the flat residents: {level_ids:?}"
    );

    // **Level 0 is at the pool's own first vertex**, which is what makes
    // every `ClusterSelect::vertex_base` a non-negative offset from it — the
    // sum the mesh stage forms with the instance's own base.
    let entries: Vec<crcbl_shaders::mesh::GpuMesh> = level_ids
        .iter()
        .map(|&id| mesh_entry(&recorder, &renderer, id))
        .collect();
    let level_zero = entries[0].base_vertex;
    assert_eq!(
        level_zero,
        mesh_entry(&recorder, &renderer, renderer.mesh_ids[DEMO_OPEN_BOX]).base_vertex
            + crcbl_shaders::mesh::OPEN_BOX_VERTEX_COUNT as u32,
        "the DAG starts where the last flat resident ends"
    );
    let bases: Vec<u32> = entries
        .iter()
        .map(|entry| {
            entry
                .base_vertex
                .checked_sub(level_zero)
                .expect("a level below level 0 would wrap the offset a cluster carries")
        })
        .collect();
    assert_eq!(
        bases[0], 0,
        "level 0 is the base every other is measured from"
    );
    assert!(
        bases.windows(2).all(|pair| pair[0] < pair[1]),
        "each level starts past the one below it: {bases:?}"
    );

    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **A description that is not [`scene::demo`]: five meshes and two DAGs.**
///
/// [`ForwardRenderer::with_scene`] is written for any mesh count and any
/// number of DAGs, and until this nothing had put either through it — every
/// golden image and every end-to-end run is `scene::demo()`, whose four
/// meshes hold one DAG between them.
///
/// What only a second DAG exercises is the **concatenation**: `level_groups`
/// is every DAG's groups laid end to end and a DAG reaches its own run
/// through the `first_group` offset handed to `ClusterDag::selection_records`,
/// which is zero for the first one and therefore invisible while there is
/// only one. A second DAG whose records still named the first's groups would
/// descend a hierarchy belonging to another surface — a cut that is a
/// plausible picture and matches no assertion the CPU makes about the frame.
///
/// On the mesh path, because that is where the offset is *used*: an indirect
/// tail takes a uniform cut and builds no [`ClusterSelect`] records at all.
///
/// [`ClusterSelect`]: crcbl_shaders::cluster_select::ClusterSelect
#[test]
fn a_second_dag_reaches_its_own_groups_and_not_the_first_s() {
    use crcbl_shaders::cluster_select::{CLUSTER_SELECT_STRIDE, ClusterSelect};

    let recorder = Recorder::new();
    let (device, queue) = open_mesh_path(&recorder, Features::TASK_SHADER);

    // The engine has one DAG, so a second one is a second copy of it. That
    // is the whole point: two DAGs whose *groups* are alike is the case
    // where reaching the wrong run still produces a cut, and so the case a
    // frame comparison could never catch.
    let mut scene = scene::demo();
    let mut again = scene.meshes[DEMO_DUNES].clone();
    again.label = "dunes again".into();
    scene.meshes.push(again);
    // Room for the second copy. Doubling rather than measuring, because the
    // number that matters is that the description carries its own sizes at
    // all — see `Capacities`, which is the caller's to choose.
    scene.capacities.vertices *= 2;
    scene.capacities.indices *= 2;
    let second_dag = scene.meshes.len() - 1;

    let Geometry::Dag { dag, .. } = &scene.meshes[DEMO_DUNES].geometry else {
        panic!("the demo description's fourth mesh is the DAG");
    };
    let levels = dag.levels.len();
    let groups = dag.level_groups().len();
    assert!(groups > 0, "a DAG with no groups would select nothing");

    let mut renderer =
        ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
            .expect("a five-mesh description with two DAGs is one this can make resident");

    // Every level of both is its own table entry, laid down in description
    // order, so the second DAG's level 0 is a whole hierarchy past the
    // first's.
    assert_eq!(
        renderer.mesh_ids.len(),
        scene.meshes.len(),
        "one id per description mesh, whatever the count"
    );
    assert_eq!(
        renderer.mesh_ids[second_dag],
        renderer.mesh_ids[DEMO_DUNES] + levels as u32,
        "the second DAG's level 0 starts past every level of the first"
    );

    // **The hysteresis state is per instance per resident group**, and
    // `group_stride` is what says how many groups that is. One DAG made this
    // number a single hierarchy's; two is what tells a stride that sums from
    // one that took the first answer it found.
    assert_eq!(
        renderer.primary.draws.group_stride(),
        u32::try_from(groups * 2).expect("a few dozen groups per DAG"),
        "every resident DAG's groups are in the stride, not just the first's"
    );

    // The records themselves: which group each cluster produces and which
    // contains it, as the amplification stage reads them.
    let clusters = renderer
        .clusters
        .as_ref()
        .expect("the mesh path builds a cluster pool");
    let selection = recorder
        .buffer_bytes(clusters.selection())
        .expect("the selection records are live");
    // Entries are laid down in description order, a flat mesh taking one and
    // a DAG one per level — so the second DAG's start a hierarchy past the
    // first's, which start past the three flat residents.
    let first_entry = DEMO_DUNES;
    let record = |entry: usize| -> Vec<ClusterSelect> {
        let range = clusters.range(entry).expect("one range per entry");
        (range.base..range.base + range.count)
            .map(|cluster| {
                let at = cluster as usize * CLUSTER_SELECT_STRIDE;
                ClusterSelect::from_bytes(
                    selection[at..at + CLUSTER_SELECT_STRIDE]
                        .try_into()
                        .expect("one whole record"),
                )
            })
            .collect()
    };
    // The named group of every record that has one, per DAG — and the count,
    // because a comparison over an empty set is a check that cannot fail.
    let named = |base: usize| -> Vec<u32> {
        (base..base + levels)
            .flat_map(record)
            .flat_map(|select| {
                let producer = (select.flags & ClusterSelect::HAS_PRODUCER != 0)
                    .then_some(select.producer_group);
                let container = (select.flags & ClusterSelect::HAS_CONTAINER != 0)
                    .then_some(select.container_group);
                producer.into_iter().chain(container)
            })
            .collect()
    };
    let boundary = u32::try_from(groups).expect("a few dozen groups per DAG");
    let first = named(first_entry);
    let second = named(first_entry + levels);
    assert!(
        !first.is_empty() && first.len() == second.len(),
        "the two copies must name the same number of groups: {} against {}",
        first.len(),
        second.len()
    );
    assert!(
        first.iter().all(|&group| group < boundary),
        "the first DAG's records stay inside its own run: {first:?}"
    );
    assert!(
        second
            .iter()
            .all(|&group| (boundary..boundary * 2).contains(&group)),
        "the second DAG's records must name the groups past the first's, and \
         `first_group` is the only thing that puts them there: {second:?}"
    );

    // And both are placeable through the runtime API, which is what a
    // description of a shape no `set_*` method names is *for*.
    let place = |renderer: &mut ForwardRenderer, mesh: usize, x: f32| {
        renderer
            .add_instance(&InstanceDesc {
                mesh,
                material: DEMO_UNTINTED,
                transform: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            })
            .expect("the pool has room")
    };
    let near = place(&mut renderer, DEMO_DUNES, -64.0);
    let far = place(&mut renderer, second_dag, 64.0);
    let index = |handle| {
        renderer
            .instances
            .index(handle)
            .expect("a just-added instance is live")
    };
    assert_ne!(
        index(near),
        index(far),
        "two instances take two slots, and the index is the hysteresis key"
    );
    assert_eq!(
        renderer.instances.get(far).expect("live").mesh,
        renderer.mesh_ids[second_dag],
        "an InstanceDesc's mesh index resolves through the description, not through \
         a table id the caller cannot know"
    );

    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **A description the renderer cannot make resident is refused before the
/// first device object exists**, so a rejection leaks nothing.
///
/// `build` hands the geometry pool and the material table to the rollback
/// and then creates a dozen objects with `?` between them. A check that ran
/// part way down that list would be a new early exit on the wrong side of a
/// handover, and the pool would go with it — which is exactly the leak
/// `Rollback` exists to prevent and which
/// `the_forward_renderer_builds_and_leaks_nothing` cannot see, because it
/// only walks the happy path.
///
/// Each arm below is a *different* refusal, so a check that stopped running
/// would show up as one arm leaking rather than as all of them — and each
/// names a fragment of the message it must be refused *with*, or an arm
/// would pass on some other check's answer.
/// **A description with no meshes is refused by name**, before anything
/// is created, rather than reaching the mesh table's sizing with nothing
/// to size it from.
#[test]
fn a_scene_with_no_meshes_is_refused_by_name() {
    let (recorder, device, queue) = open();
    let before = recorder.total_live_objects();
    let mut scene = scene::demo();
    scene.meshes.clear();
    let error = ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
        .expect_err("a scene of no meshes must be refused");
    assert!(
        error.to_string().contains("at least one mesh"),
        "the refusal says what is missing: {error}"
    );
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "the refusal created something"
    );
}

#[test]
fn a_refused_description_creates_nothing_at_all() {
    /// One way of writing a description the renderer cannot build, and the
    /// words that say it was this refusal rather than another.
    type Break = (&'static str, fn(&mut SceneDesc<'static>), &'static str);

    let cases: [Break; 9] = [
        (
            "a row naming a layer the page has not got",
            |scene| {
                scene.materials[DEMO_TEXTURED].base_color_texture = 7;
            },
            "material row 2 samples base-colour page layer 7",
        ),
        // And the same on the two kinds rung 3 added, because `check_scene`
        // reads a different column of the row for each: a check written per
        // kind is only worth what its arms cover, and a column nobody broke
        // here could be read out of the wrong material field for ever.
        // `demo` names no layer of either, so any index at all is past the
        // end.
        (
            "a row naming a packed-page layer the page has not got",
            |scene| {
                scene.materials[DEMO_TEXTURED].metallic_roughness_occlusion_texture = 3;
            },
            "material row 2 samples metallic-roughness-occlusion page layer 3",
        ),
        (
            "a row naming an emissive layer the page has not got",
            |scene| {
                scene.materials[DEMO_TEXTURED].emissive_texture = 3;
            },
            "material row 2 samples emissive page layer 3",
        ),
        // The one page refusal a caller can actually spell: `push_layer`
        // takes bytes it cannot measure against the extent.
        (
            "a page layer of the wrong length",
            |scene| {
                scene.page = scene::PageDesc::empty();
                scene
                    .page
                    .set_extent(PageKind::BaseColor, scene::PAGE_EXTENT);
                scene.page.push_layer(PageKind::BaseColor, vec![0x00; 4]);
                scene.materials[DEMO_TEXTURED].base_color_texture = scene::CHECKER_LAYER;
            },
            "base-colour page layer 0 carries 4 bytes",
        ),
        (
            "a DAG level with no vertices",
            |scene| {
                let Geometry::Dag { levels, .. } = &mut scene.meshes[DEMO_DUNES].geometry else {
                    panic!("the demo description's fourth mesh is the DAG");
                };
                levels.pop();
            },
            "vertex array(s) for a DAG of",
        ),
        // The four capacities, each of which is a pool a caller sized and
        // a description outgrew. Written as a capacity the description is
        // too large for rather than as a description too large for the
        // default, because that is the shape of the mistake: the numbers on
        // `Capacities` are the ones an application picks.
        (
            "more vertices than the pool holds",
            |scene| {
                scene.capacities.vertices = 1;
            },
            "the vertex pool holds 1 and the description needs",
        ),
        (
            "more indices than the pool holds",
            |scene| {
                scene.capacities.indices = 1;
            },
            "the index pool holds 1 and the description needs",
        ),
        (
            "more meshes than the table holds",
            |scene| {
                scene.capacities.meshes = 1;
            },
            "the mesh table holds 1 and the description needs",
        ),
        (
            "more material rows than the table holds",
            |scene| {
                scene.capacities.materials = 2;
            },
            "the material table holds 2 and the description needs 3",
        ),
    ];

    for (what, break_it, says) in cases {
        let (recorder, device, queue) = open();
        let before = recorder.total_live_objects();
        let mut scene = scene::demo();
        break_it(&mut scene);
        let error =
            ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
                .expect_err(&format!("{what} must be refused"));
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what} must be refused as an invalid descriptor, not as {error:?}"
        );
        assert!(
            error.to_string().contains(says),
            "{what} must be refused with a message saying so, and this one says {error}"
        );
        assert_eq!(
            recorder.total_live_objects(),
            before,
            "{what} was refused after something had been created, and the rollback \
             is the only thing that could have released it"
        );
        recorder.assert_valid();
    }

    // **And the refusal that is not free**, which is the half of the
    // handover every arm above walks past: `check_scene` settles what the
    // whole description says, and what one mesh's *bytes* say is the pool's,
    // which only sees them one upload at a time. Vertex bytes that are not a
    // whole number of vertices reach `MeshPool::upload` — so the third of
    // the four meshes is refused with the pool created, two device-local
    // buffers in it and the first two meshes already staged into them.
    // `build_geometry` is what releases that, and it can only do so because
    // the pool is not the rollback's until it has returned.
    let (recorder, device, queue) = open();
    let before = recorder.total_live_objects();
    // So the count below is this build's and not `open`'s.
    recorder.clear();
    let mut scene = scene::demo();
    let Geometry::Flat { vertices, .. } = &mut scene.meshes[DEMO_OPEN_BOX].geometry else {
        panic!("the demo description's third mesh is flat");
    };
    vertices.to_mut().push(0);
    let error = ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
        .expect_err("a mesh of part of a vertex must be refused");
    assert!(
        error.to_string().contains("is not a whole number of"),
        "the pool's own refusal reaches the caller with its numbers, and this \
         one says {error}"
    );
    assert!(
        recorder
            .events()
            .iter()
            .any(|event| matches!(event, crcbl_hal::null::Event::Created { .. })),
        "this arm is evidence about the rollback only if the refusal came after \
         something had been created"
    );
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "a mesh refused part way through the list left the geometry pool behind, \
         which is exactly what `build_geometry` being self-cleaning is for"
    );
    recorder.assert_valid();
}

/// **The one capacity a description cannot be checked against, and the one
/// an application is expected to handle while it runs.**
///
/// Every other number on [`scene::Capacities`] sizes something the
/// description fills once, so `check_scene` refuses an over-large one before
/// a device object exists. Objects are placed at any point in a renderer's
/// life, so the only honest answer for that one is the error
/// [`ForwardRenderer::add_instance`] returns — and it returns
/// [`InstancePoolError`] rather than a [`HalError`], so the capacity and
/// what is in it survive to the caller that chose them.
///
/// It also gives [`Capacities::instances`](scene::Capacities::instances) a
/// value of its own rather than the default, which is what makes the pool
/// fillable at all: a renderer that ignored the number the description
/// carries and reserved the default would draw every frame in the tree
/// identically and refuse nothing here.
#[test]
fn a_full_instance_pool_reaches_the_application_that_sized_it() {
    let (recorder, device, queue) = open();
    let mut scene = scene::demo();
    scene.capacities.instances = 2;
    let mut renderer =
        ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
            .expect("a scene with room for two objects builds");
    let place = |renderer: &mut ForwardRenderer| {
        renderer.add_instance(&InstanceDesc {
            mesh: DEMO_CUBE,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
        })
    };
    place(&mut renderer).expect("the first of two");
    place(&mut renderer).expect("the second of two");
    let error = place(&mut renderer).expect_err("a third object has no slot to go in");
    assert!(
        matches!(
            error,
            InstancePoolError::PoolFull {
                capacity: 2,
                in_use: 2
            }
        ),
        "a full pool must reach the caller as a full pool, with the capacity it \
         chose; this arrived as {error}"
    );
    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **One mesh and one material row is a scene, and it draws.**
///
/// The floor is gone. `with_scene` used to refuse anything shorter than
/// [`scene::demo`] — four meshes and three rows — because the five `set_*`
/// demo wrappers named those entries by position, and the renderer's own
/// `dunes_clusters` and `dunes_level_buckets` indexed the description at
/// `DEMO_DUNES` besides. So an application's own description was not merely
/// refused: with the check removed it would have panicked out of `build`.
///
/// A frame is recorded rather than only a build, because that is where the
/// positional indexing was: the bucket table, the cluster ranges and the
/// draw-argument blocks are all one-per-description-mesh, and a renderer that
/// still assumed four would come apart here rather than at `with_scene`.
#[test]
fn a_description_smaller_than_the_demo_is_a_scene() {
    use std::borrow::Cow;

    let scene = SceneDesc {
        meshes: vec![scene::MeshDesc {
            label: Cow::Borrowed("the only mesh"),
            geometry: Geometry::Flat {
                vertices: Cow::Owned(crcbl_shaders::mesh::cube_vertex_bytes()),
                uv_range: crcbl_shaders::mesh::demo_uv_range(),
                indices: Cow::Owned(crcbl_shaders::mesh::cube_indices()),
                clusters: crcbl_shaders::meshlet::cube_clusters(),
                flags: 0,
            },
        }],
        materials: vec![mesh::GpuMaterial::UNTINTED],
        page: scene::PageDesc::empty(),
        probes: scene::ProbeGrid::default(),
        capacities: scene::Capacities::default(),
    };
    assert!(
        scene.meshes.len() < scene::demo().meshes.len()
            && scene.materials.len() < scene::demo().materials.len(),
        "this description must be smaller than the demo's in both, or it says nothing \
         about the floor"
    );

    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
            .expect("one mesh and one row is a description the renderer can hold");
    assert_eq!(
        renderer.mesh_ids,
        [0],
        "the one description mesh takes the one table entry"
    );
    assert_eq!(
        renderer.bucket_constants.len(),
        1,
        "one bucket per description mesh, and there is one"
    );
    renderer
        .add_instance(&InstanceDesc {
            mesh: 0,
            material: 0,
            transform: Mat4::IDENTITY,
        })
        .expect("an empty pool has room for the only object");
    let recorded = frame(device.as_ref(), &mut renderer, queue);
    assert_eq!(
        commands_in_pass(&recorder, "forward")
            .into_iter()
            .filter(|command| matches!(
                command,
                crcbl_hal::null::Command::DrawIndexedIndirectCount(_)
            ))
            .count(),
        1,
        "a one-mesh scene records the one bucket's indirect call"
    );
    recorded.finish(device.as_ref(), renderer);
}

/// **A description that exactly fills what it reserved is built, not
/// refused.**
///
/// The other side of the capacity check, and the side nothing else in the
/// tree can fail on: every other scene reserves far more than it holds, so a
/// comparison written `>=` instead of `>` would pass the whole suite and
/// refuse only the application that had sized its pools exactly right.
///
/// The two capacities asserted here are the two a caller can size without
/// re-deriving anything the renderer knows: one mesh table entry per
/// [`Geometry::levels`], which is what that method is documented to answer,
/// and one row per material. The four rows share one comparison, so they
/// stand or fall together.
#[test]
fn a_description_that_exactly_fits_its_capacities_is_built() {
    let (recorder, device, queue) = open();
    let mut scene = scene::demo();
    scene.capacities.meshes = scene
        .meshes
        .iter()
        .map(|desc| u32::try_from(desc.geometry.levels()).expect("a few levels"))
        .sum();
    scene.capacities.materials = u32::try_from(scene.materials.len()).expect("a few material rows");
    let renderer =
        ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
            .expect("a description that fits exactly is not too large for itself");
    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **The level tables cover every mesh-table slot an instance can name**,
/// not only the slots the description filled.
///
/// `draw_gen.slang`'s `mesh_levels_of` reads `gen.mesh_levels_at + mesh *
/// MESH_LEVELS_WORDS` with no bound, and says in its own doc comment that
/// "every entry an instance can name is filled". An instance's mesh id is a
/// bare table index, so a table sized to the description alone makes that
/// read land in whatever the packer put next for any slot the description
/// left empty.
///
/// Growing the capacity by a known number of slots grows the tables buffer
/// by exactly what those slots occupy: one `MeshLevels` record and one
/// `level_meshes` word each. The arithmetic is the assertion, so nothing
/// here is a number to keep in step by hand.
#[test]
fn the_level_tables_cover_every_slot_the_mesh_table_has() {
    const EXTRA: u32 = 4;

    let sized = |extra: u32| {
        let (recorder, device, queue) = open();
        let mut scene = scene::demo();
        scene.capacities.meshes += extra;
        let renderer =
            ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
                .expect("a description with room to spare");
        let size = recorder
            .buffer_bytes(renderer.primary.draws.tables())
            .expect("the table buffer is live")
            .len();
        renderer.destroy(device.as_ref());
        recorder.assert_valid();
        size
    };

    let grown = sized(EXTRA) - sized(0);
    let want = EXTRA as usize * (crcbl_shaders::level_select::MESH_LEVELS_STRIDE + 4);
    assert_eq!(
        grown, want,
        "{EXTRA} more table slots must add {EXTRA} more selection records and {EXTRA} more \
         level words, and added {grown} bytes"
    );
}

/// The property the whole arrangement exists for: the pool's second
/// resident is **not** at base vertex zero, so a frame containing it is a
/// frame that fails if the base is lost between the pool and the shader.
///
/// Read out of the **mesh table** rather than out of a renderer field,
/// because the table is where a generated draw's index range comes from:
/// `draw_gen.slang` builds every argument structure out of these bytes and
/// nothing on the CPU is consulted.
///
/// Without this the pass is back where it started — one mesh, base 0, and a
/// base-vertex bug that no picture can show.
#[test]
fn the_second_mesh_lands_past_the_first() {
    let (recorder, device, queue) = open();
    let renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let cube = mesh_entry(&recorder, &renderer, renderer.mesh_ids[DEMO_CUBE]);
    let pyramid = mesh_entry(&recorder, &renderer, renderer.mesh_ids[DEMO_PYRAMID]);

    assert_eq!(cube.base_vertex, 0, "the cube is first");
    assert_eq!(
        pyramid.base_vertex as usize,
        crcbl_shaders::mesh::CUBE_VERTEX_COUNT,
        "the pyramid must start where the cube ends, or the pools are not \
         suballocating at all"
    );
    assert_eq!(
        pyramid.index_count as usize,
        crcbl_shaders::mesh::PYRAMID_INDEX_COUNT,
        "and the entry carries the whole range, which is what the draw-argument \
         pass builds its arguments out of"
    );
    // And the two buckets read different constant blocks, or both would walk
    // the same run of instances.
    assert_ne!(
        renderer.bucket_constants[DEMO_CUBE], renderer.bucket_constants[DEMO_PYRAMID],
        "each bucket needs a block of its own"
    );
    renderer.destroy(device.as_ref());
}

/// **Each bucket's block points at that bucket's own run**, and the runs do
/// not overlap.
///
/// This is what replaced "the block names an instance": a draw covers
/// however many instances survived culling, so what it can say for itself is
/// only where to find its slice of the survivors. Two buckets naming one
/// start word would draw each other's objects — with the *right* geometry,
/// because the index range comes from the arguments, which is exactly the
/// kind of plausible wrong picture a golden image struggles with.
///
/// Read out of the bytes that reached the device rather than out of the
/// renderer's own fields, because the failure is a block written wrong and
/// the field would still be right.
#[test]
fn each_bucket_walks_its_own_run_of_survivors() {
    let (recorder, device, queue) = open();
    let renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let blocks = recorder
        .buffer_bytes(renderer.draw_constants)
        .expect("the blocks are live");
    let start_word_at = |offset: u32| {
        let at = offset as usize;
        u32::from_le_bytes(blocks[at..at + 4].try_into().expect("four bytes"))
    };

    let draws = &renderer.primary.draws;
    let cube = start_word_at(renderer.bucket_constants[DEMO_CUBE]);
    let pyramid = start_word_at(renderer.bucket_constants[DEMO_PYRAMID]);
    // **Behind the survivors, their routes and the runs**, which share the
    // buffer: a block naming a word inside the runs would have the draw read
    // an instance index as its start, and one inside the survivor list or
    // the routes a start that is the same instances in a different order, or
    // a bucket number — both of which draw a plausible picture.
    assert_eq!(
        cube,
        draws.runs_at() + draws.visible_capacity(),
        "the first bucket's start word is the first word past one capacity of runs"
    );
    assert_eq!(
        pyramid,
        cube + (DEMO_PYRAMID - DEMO_CUBE) as u32,
        "and the second's is a word later — a start per bucket, not a run per bucket"
    );
    assert_eq!(
        cube,
        draws.bucket_start_word(DEMO_CUBE as u32),
        "the block carries what `DrawGen::bucket_start_word` says, because a reader \
         copying a run back uses that accessor and the shader uses this block"
    );
    renderer.destroy(device.as_ref());
}

/// **An instance's record carries its material's mode**, in the bits
/// `draw_gen.slang` routes by.
///
/// The host half of the per-bucket split, and the half no picture and no
/// pipeline bind can show: the bucket table can be perfectly twinned and
/// every partition bound to the right pipeline while every instance still
/// answers mode zero, in which case the masked twins are empty, the cutout
/// partition draws nothing, and a cutout casts a solid shadow. The record is
/// where that is decided.
///
/// Both directions, so the check is shown to discriminate: the opaque
/// instance's mode bits have to be **clear**, or a writer that set them
/// unconditionally would satisfy a one-sided assertion. And the two records
/// are asserted to differ in `flags` and nothing else, so this is about the
/// mode rather than about two unrelated instances.
#[test]
fn an_instances_record_carries_its_materials_mode() {
    let masked_scene = {
        let mut scene = crate::scene::demo();
        scene.materials[DEMO_TINTED].flags = crcbl_shaders::mesh::GpuMaterial::ALPHA_MODE_MASK;
        scene
    };
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer =
        ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, &masked_scene)
            .expect("the null backend accepts the demo description");
    let at = Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0));
    let opaque = place_demo(&mut renderer, DEMO_PYRAMID, DEMO_UNTINTED, at);
    let masked = place_demo(&mut renderer, DEMO_PYRAMID, DEMO_TINTED, at);

    let record = |handle: InstanceHandle| {
        renderer
            .instances
            .get(handle)
            .expect("the instance was inserted and is live")
    };
    let opaque = record(opaque);
    let masked = record(masked);
    assert_eq!(
        opaque.material_mode(),
        0,
        "an opaque material's instance carries no mode bits, or every instance in the tree \
         routes to a cutout bucket"
    );
    assert_eq!(
        masked.material_mode(),
        crcbl_shaders::mesh::GpuMaterial::ALPHA_MODE_MASK,
        "and a masked material's instance carries its mode, or it scatters into the opaque \
         twin and the depth passes write its full silhouette"
    );
    assert_eq!(
        mesh::GpuInstance {
            flags: opaque.flags,
            material: opaque.material,
            ..masked
        },
        opaque,
        "the two records differ in the mode bits and the material id and in nothing else"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A scene whose materials are all opaque gets exactly the bucket table
/// it had before material modes existed** — one bucket per (mesh, level),
/// and no twin.
///
/// The zero-cost half of the per-bucket split, and the one a null device can
/// state exactly. A bucket is not free: every pass records one indirect call
/// per bucket per view, and every generator holds a run start per bucket. So
/// a table that twinned unconditionally would double the recorded draws of
/// every demo and every golden in this tree, none of which mask anything.
///
/// The oracle is [`level_buckets`](ForwardRenderer::level_buckets), which is
/// built from a mesh's own level count rather than from the table's length —
/// so a build that emitted a twin per mesh has more buckets than levels and
/// this says so. And the twinned scenes below are asserted to be exactly as
/// many times as long as they hold modes, or the comparison would pass on a
/// renderer that had stopped twinning at all.
///
/// # A twin per mode the scene **holds**, not per mode that exists
///
/// [`DEPTH_MODES`] has four entries and a bucket is not free — every pass
/// records one indirect call per bucket — so the rule that matters is which
/// values the description's own materials carry. Two rows of two modes are
/// two twins whichever two they are, and the pair below says so both ways:
/// three modes across three rows is three, and three rows collapsed onto two
/// *values* is two even though between them they set both mode bits.
#[test]
fn an_all_opaque_scene_keeps_one_bucket_per_mesh_level() {
    use crcbl_shaders::mesh::GpuMaterial;

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    // The uniform-cut path, where a DAG is one bucket per level. The mesh
    // path folds a DAG into one bucket and reports no level buckets at all,
    // which would leave the oracle below empty.
    assert!(
        !renderer.emit.is_mesh(),
        "this preset built a mesh-shader path, whose level buckets are empty"
    );
    let levels: usize = (0..crate::scene::demo().meshes.len())
        .map(|mesh| renderer.level_buckets(mesh).len())
        .sum();
    assert!(levels > 0, "the demo has meshes, so it has levels");
    assert_eq!(
        renderer.bucket_constants.len(),
        levels,
        "an all-opaque scene's bucket table is one bucket per (mesh, level) and no mode \
         twin: {levels} level(s) against {} bucket(s)",
        renderer.bucket_constants.len()
    );
    assert_eq!(
        renderer.bucket_modes,
        vec![0; levels],
        "and every one of them draws the OPAQUE mode"
    );
    let opaque_meshes = renderer.draw_tables.bucket_meshes.clone();
    let opaque_level_buckets: Vec<Vec<u32>> = (0..crate::scene::demo().meshes.len())
        .map(|mesh| renderer.level_buckets(mesh).to_vec())
        .collect();
    renderer.destroy(device);
    recorder.assert_valid();

    // Every arrangement worth stating, as the modes its material rows carry
    // and the number of twins that has to produce. The demo has three rows;
    // a fourth is appended where four distinct modes are wanted, which
    // nothing instances and which therefore changes nothing but the mode
    // set.
    for (rows, modes, what) in [
        (
            vec![GpuMaterial::ALPHA_MODE_MASK, 0, 0],
            2,
            "one masked row beside two opaque ones",
        ),
        (
            vec![GpuMaterial::DOUBLE_SIDED, 0, 0],
            2,
            "one double-sided row beside two opaque ones",
        ),
        (
            vec![GpuMaterial::ALPHA_MODE_MASK, GpuMaterial::DOUBLE_SIDED, 0],
            3,
            "a masked row, a double-sided one and an opaque one",
        ),
        (
            vec![
                GpuMaterial::ALPHA_MODE_MASK,
                GpuMaterial::DOUBLE_SIDED,
                GpuMaterial::ALPHA_MODE_MASK,
            ],
            2,
            "three rows carrying two mode values between them — both mode bits are set \
             somewhere and neither row is opaque, so a rule counting bits rather than \
             values would say three",
        ),
        (
            vec![
                0,
                GpuMaterial::ALPHA_MODE_MASK,
                GpuMaterial::DOUBLE_SIDED,
                GpuMaterial::MODE_MASK,
            ],
            4,
            "one row of each mode, which is the only arrangement that pays for four",
        ),
    ] {
        let scene = {
            let mut scene = crate::scene::demo();
            while scene.materials.len() < rows.len() {
                scene.materials.push(GpuMaterial::UNTINTED);
            }
            for (row, flags) in scene.materials.iter_mut().zip(&rows) {
                row.flags = *flags;
            }
            scene
        };
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let twinned = ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, &scene)
            .expect("the null backend accepts the demo description");
        assert_eq!(
            twinned.bucket_constants.len(),
            modes * levels,
            "{what}: {modes} mode(s) over {levels} level(s) is {} bucket(s), and the table \
             has {}",
            modes * levels,
            twinned.bucket_constants.len()
        );
        // The modes present, as a set — which is the claim, since the order
        // is `DEPTH_MODES`' and the count above already pins the length.
        let held: std::collections::BTreeSet<u32> = twinned.bucket_modes.iter().copied().collect();
        let want: std::collections::BTreeSet<u32> = rows.iter().copied().collect();
        assert_eq!(
            held, want,
            "{what}: the table twins the modes its materials carry and no others"
        );
        for mode in &held {
            assert_eq!(
                twinned
                    .bucket_modes
                    .iter()
                    .filter(|held| *held == mode)
                    .count(),
                levels,
                "{what}: every mode present gets every mesh's levels once"
            );
        }
        // **Mode-major**: each held mode is one contiguous run of the
        // all-opaque table, in `DEPTH_MODES` order, so a pipeline's
        // partition is one range of buckets.
        let held_in_order: Vec<u32> = DEPTH_MODES
            .into_iter()
            .filter(|mode| held.contains(mode))
            .collect();
        assert_eq!(
            twinned.bucket_modes,
            held_in_order
                .iter()
                .flat_map(|mode| std::iter::repeat_n(*mode, levels))
                .collect::<Vec<_>>(),
            "{what}: every bucket of one mode is contiguous, modes in DEPTH_MODES order"
        );
        assert_eq!(
            twinned.draw_tables.bucket_meshes,
            opaque_meshes.repeat(held_in_order.len()),
            "{what}: each mode's run is the all-opaque table, mesh by mesh"
        );
        for (mesh, opaque) in opaque_level_buckets.iter().enumerate() {
            assert_eq!(
                twinned.level_buckets(mesh),
                opaque.as_slice(),
                "{what}: mesh {mesh}'s level buckets are the first mode's run"
            );
        }
        // And the `(mesh, mode) → bucket` lookup the scatter routes through
        // sends every key to its mode's run, at the mesh's own offset.
        let lookup = crcbl_shaders::draw_gen::bucket_lookup(
            &twinned.draw_tables.bucket_meshes,
            &twinned.bucket_modes,
        )
        .expect("a small lookup");
        for (slot, mode) in held_in_order.iter().enumerate() {
            for (offset, mesh) in opaque_meshes.iter().enumerate() {
                let key = 1 + (*mesh * crcbl_shaders::draw_gen::MATERIAL_MODES + *mode);
                assert_eq!(
                    lookup[key as usize] as usize,
                    slot * levels + offset,
                    "{what}: mesh {mesh} in mode {mode}"
                );
            }
        }
        twinned.destroy(device);
        recorder.assert_valid();
    }
}

/// **The two pyramids differ in exactly one field, and it is the material
/// id — which names a row holding a different colour and a different
/// roughness.**
///
/// The whole of what §3.2's table buys, stated as the two things that have
/// to be true at once. Placed at the *same* transform, so "differ only in
/// material" is literal rather than nearly: same mesh id, same matrix, same
/// flags, and a `GpuInstance` comparison that would fail on any other
/// field. And the ids they carry name rows the device actually holds —
/// asserted on the bytes in the buffer, because a table the renderer agrees
/// with itself about is not a table a shader can read.
///
/// The two rows are asserted to differ, or the pair would be evidence of
/// nothing: two instances naming two rows of the same colour draw the same
/// picture whether or not either id was ever used.
#[test]
fn the_two_pyramids_differ_only_in_their_material() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let at = Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0));
    let plain_handle = place_demo(&mut renderer, DEMO_PYRAMID, DEMO_UNTINTED, at);
    let tinted_handle = place_demo(&mut renderer, DEMO_PYRAMID, DEMO_TINTED, at);

    let instance = |handle: InstanceHandle| {
        renderer
            .instances
            .get(handle)
            .expect("the instance was inserted and is live")
    };
    let plain = instance(plain_handle);
    let tinted = instance(tinted_handle);
    assert_ne!(
        plain.material, tinted.material,
        "the two pyramids must not share a material row"
    );
    assert_eq!(
        mesh::GpuInstance {
            material: tinted.material,
            ..plain
        },
        tinted,
        "the two instances must differ in the material id and in nothing else"
    );

    let bytes = recorder
        .buffer_bytes(renderer.materials.buffer())
        .expect("the table is live");
    let row = |index: u32| {
        let at = index as usize * crcbl_shaders::mesh::MATERIAL_STRIDE;
        mesh::GpuMaterial::from_bytes(
            bytes[at..at + crcbl_shaders::mesh::MATERIAL_STRIDE]
                .try_into()
                .expect("one row"),
        )
    };
    assert_eq!(
        row(plain.material),
        mesh::GpuMaterial::UNTINTED,
        "the plain pyramid's row must be the factor that changes nothing"
    );
    assert_eq!(
        row(tinted.material),
        mesh::GpuMaterial {
            base_color: scene::PYRAMID_TINT,
            roughness: scene::PYRAMID_ROUGHNESS,
            ..mesh::GpuMaterial::UNTINTED
        },
        "the tinted pyramid's row must be the tint and the tighter lobe"
    );
    // The shading half of that row, on its own: a roughness equal to the
    // neutral row's would leave `crcbl`'s render e2e comparing one lobe
    // against itself, and that test would go green on a shader that had
    // never read the column.
    assert_ne!(
        row(plain.material).roughness,
        row(tinted.material).roughness,
        "the two rows must differ in roughness, or the highlight the render e2e measures \
         is not attributable to the material"
    );
    assert_ne!(
        row(plain.material),
        row(tinted.material),
        "two rows holding the same colour would make the pair prove nothing"
    );
    // And the tint is the *only* thing that differs between them: a row that
    // also changed its page layer would make this pair evidence about two
    // columns at once, which is what the third pyramid exists to avoid.
    assert_eq!(
        row(plain.material).base_color_texture,
        row(tinted.material).base_color_texture,
        "the factor pair must sample the same page layer"
    );

    // And the second pyramid leaves the frame the way the first does: the
    // instance is removed, not a draw skipped.
    renderer.remove_instance(tinted_handle);
    assert!(
        renderer.instances.get(tinted_handle).is_none(),
        "the instance must be given back, or an object nobody asked for stays in the scene"
    );

    renderer.destroy(device.as_ref());
}

/// **The same claim one column along: the plain and textured pyramids
/// differ in exactly one field, and the rows it names differ in exactly one
/// column — the base-colour page layer.**
///
/// [`the_two_pyramids_differ_only_in_their_material`]'s argument for §3.2's
/// *texture indices* rather than its *factors*. The factors of the two rows
/// are asserted **equal** here, which is the half that makes the pair
/// evidence about the texture at all: a textured row that also carried a
/// tint would draw a different picture for a reason the frame could not
/// distinguish from the tinted pyramid's.
///
/// The layer numbers are asserted against the page the renderer actually
/// uploaded, so a row naming a layer that does not exist is caught here
/// rather than as an out-of-range sample on a device.
#[test]
fn the_textured_pyramid_differs_only_in_its_page_layer() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    let at = Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0));
    let plain_handle = place_demo(&mut renderer, DEMO_PYRAMID, DEMO_UNTINTED, at);
    let textured_handle = place_demo(&mut renderer, DEMO_PYRAMID, DEMO_TEXTURED, at);

    let instance = |handle: InstanceHandle| {
        renderer
            .instances
            .get(handle)
            .expect("the instance was inserted and is live")
    };
    let plain = instance(plain_handle);
    let textured = instance(textured_handle);
    assert_ne!(
        plain.material, textured.material,
        "the two pyramids must not share a material row"
    );
    assert_eq!(
        mesh::GpuInstance {
            material: textured.material,
            ..plain
        },
        textured,
        "the two instances must differ in the material id and in nothing else"
    );

    let bytes = recorder
        .buffer_bytes(renderer.materials.buffer())
        .expect("the table is live");
    let row = |index: u32| {
        let at = index as usize * crcbl_shaders::mesh::MATERIAL_STRIDE;
        mesh::GpuMaterial::from_bytes(
            bytes[at..at + crcbl_shaders::mesh::MATERIAL_STRIDE]
                .try_into()
                .expect("one row"),
        )
    };
    assert_eq!(
        row(plain.material).base_color,
        row(textured.material).base_color,
        "the texture pair must share a factor, or the pair is evidence about both columns"
    );
    assert_eq!(
        row(plain.material).base_color_texture,
        mesh::GpuMaterial::NO_PAGE
    );
    assert_eq!(
        row(textured.material).base_color_texture,
        scene::CHECKER_LAYER
    );
    assert_ne!(
        row(plain.material),
        row(textured.material),
        "two rows naming the same layer would make the pair prove nothing"
    );
    // The layer that number names is a layer the page has, and it is not
    // one flat colour — a checker of one repeated texel would pass every
    // assertion above and draw the picture the untextured row draws.
    let page = scene::demo().page;
    let layers = page.layers(PageKind::BaseColor);
    assert!(
        (scene::CHECKER_LAYER as usize) < layers.len(),
        "layer {} is past the end of a {}-layer page, which is an out-of-range sample \
         nothing below the seam would report",
        scene::CHECKER_LAYER,
        layers.len()
    );
    let checker = &layers[scene::CHECKER_LAYER as usize];
    assert!(
        checker
            .as_chunks::<4>()
            .0
            .iter()
            .any(|texel| texel != &checker[..4]),
        "a flat checker layer would shade the textured row exactly as the untextured \
         one shades, and the pair would prove nothing"
    );

    renderer.remove_instance(textured_handle);
    assert!(
        renderer.instances.get(textured_handle).is_none(),
        "the instance must be given back, or an object nobody asked for stays in the scene"
    );

    renderer.destroy(device.as_ref());
}

/// **A [`PageKind`] nothing names costs one texel**, not `extent² × 4` bytes
/// and a third again for its chain.
///
/// This is what row (d) bought, and it is the half of it no picture can
/// show: the frame a scene with no normal map draws is byte-identical either
/// way, because `mesh.slang` returns before it fetches. What changes is the
/// image the renderer created, and the copies into it are where that is
/// visible. `crcbl/tests/mesh_e2e/normal_map.rs`'s
/// `no_normal_map_returns_the_surface_normal_exactly_and_the_neutral_texel_does_not`
/// is the device-side half saying the frame did not move.
///
/// [`scene::demo`] is the scene: every one of its rows carries
/// [`NO_PAGE`](mesh::GpuMaterial::NO_PAGE) in the normal column, and it is
/// the description every golden in this tree is a variation of.
///
/// # Sabotage
///
/// The empty-kind arm of the upload loop uploading a full 64² neutral layer
/// and its chain instead of the placeholder — the shape this replaced. Red
/// on 2026-09-06 with `"a description with no normal map must upload the
/// one-texel placeholder, and this copied 7 level(s) at [Extent3d { width:
/// 64, height: 64, depth_or_layers: 1 }, … ] — a burned neutral layer costs
/// extent² × 4 bytes and a third again for its chain, on every scene in the
/// tree"`.
#[test]
fn a_page_kind_nothing_names_costs_one_texel() {
    use crcbl_hal::null::Command;

    let scene = scene::demo();
    assert!(
        scene
            .materials
            .iter()
            .all(|row| row.normal_texture == mesh::GpuMaterial::NO_PAGE),
        "a row naming a normal layer would make the description one that *does* name \
         the page, and this test would be about the other case"
    );
    assert!(
        scene.page.layers(PageKind::Normal).is_empty()
            && scene.page.extent(PageKind::BaseColor) > 1,
        "the description must name no normal layer while naming base-colour ones, or \
         a placeholder-sized copy says nothing about which page it landed in"
    );

    let (recorder, device, queue) = open();
    let renderer =
        ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
            .expect("a description naming no normal page is one this can make resident");

    let copies: Vec<crcbl_hal::BufferImageCopy> = recorder
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::CopyBufferToImage(copy) if copy.image == renderer.normal_page.image => {
                Some(copy)
            }
            _ => None,
        })
        .collect();
    let extents: Vec<crcbl_hal::Extent3d> = copies.iter().map(|copy| copy.image_extent).collect();
    assert_eq!(
        extents,
        vec![crcbl_hal::Extent3d::d2(1, 1)],
        "a description with no normal map must upload the one-texel placeholder, and \
         this copied {} level(s) at {extents:?} — a burned neutral layer costs \
         extent² × 4 bytes and a third again for its chain, on every scene in the tree",
        copies.len()
    );

    // The placeholder is one layer, and the graph declaration says so: a
    // caller importing this page to write a layer of its own would get
    // `ImportDeclarationConflict` against an extent that was not 1×1.
    assert_eq!(
        renderer.normal_page_import().extent,
        (1, 1),
        "the declaration names the placeholder's extent, not the base-colour page's"
    );
    renderer.destroy(device.as_ref());
}

/// **A page and a material table that are the caller's own, not
/// [`scene::demo`]'s**: a different extent per kind, more layers than the
/// demo page holds, a normal page the demo does not have at all, and rows
/// past the three the demo writes.
///
/// Every other scene in the tree is `scene::demo()` — with a mesh appended,
/// at most — so until this nothing had put an app-supplied *layer* or an
/// app-supplied *row* through [`ForwardRenderer::with_scene`] at all. A
/// build that uploaded the demo's two layers and stopped, or that inserted
/// its three rows and stopped, would leave every golden byte-identical and
/// pass every other assertion in this module: the demo scene cannot tell a
/// table filled from the description from one filled up to the description's
/// third row.
///
/// Read off the recorder rather than off the description, because the
/// description is the input. The copies are what reached the image and the
/// table buffer is what the shader indexes, and neither is a restatement of
/// what was handed in.
#[test]
fn an_app_page_and_table_reach_the_device_whole() {
    use crcbl_hal::null::Command;

    /// Not [`scene::PAGE_EXTENT`], so an extent that had been compiled in
    /// rather than read off the page shows up as a copy of the wrong size.
    const APP_EXTENT: u32 = 4;

    /// **Not [`APP_EXTENT`]**, which is the whole of what row (d)'s per-kind
    /// extent bought: a renderer that still sized the normal page from the
    /// base-colour page's number would copy this layer at 4² and the copy
    /// list below would say so.
    const APP_NORMAL_EXTENT: u32 = 2;
    let layer_bytes = APP_EXTENT as usize * APP_EXTENT as usize * 4;

    // Three base-colour layers, each flat and each a value of its own: a
    // build that uploaded one layer twice, or that stopped short, is a
    // different sequence of copies. Then one normal layer at the other
    // extent, which the demo scene has no page for at all.
    let mut page = scene::PageDesc::empty();
    page.set_extent(PageKind::BaseColor, APP_EXTENT);
    page.set_extent(PageKind::Normal, APP_NORMAL_EXTENT);
    let app_layers: Vec<u32> = [0x11_u8, 0x22, 0x33]
        .into_iter()
        .map(|value| page.push_layer(PageKind::BaseColor, vec![value; layer_bytes]))
        .collect();
    let app_normal = page.push_layer(
        PageKind::Normal,
        scene::PageDesc::NEUTRAL_NORMAL
            .repeat(APP_NORMAL_EXTENT as usize * APP_NORMAL_EXTENT as usize),
    );

    let mut scene = scene::demo();
    scene.page = page;
    // One row per appended layer, and each with a factor of its own as well,
    // so a row that landed at another row's id is not a row that happens to
    // look like it. The last of them names the normal layer too, so the
    // table carries a row through both pages.
    for (nth, &layer) in app_layers.iter().enumerate() {
        let shade = 0.25 * (nth as f32 + 1.0);
        let last = nth + 1 == app_layers.len();
        scene.materials.push(mesh::GpuMaterial {
            base_color: [shade, shade, shade, 1.0],
            base_color_texture: layer,
            normal_texture: if last {
                app_normal
            } else {
                mesh::GpuMaterial::NO_PAGE
            },
            ..mesh::GpuMaterial::UNTINTED
        });
    }
    assert!(
        scene.materials.len() > scene::demo().materials.len()
            && scene.page.layers(PageKind::BaseColor).len()
                > scene::demo().page.layers(PageKind::BaseColor).len(),
        "the description under test must exceed the demo's in both, or this is a \
         demo test wearing another name"
    );
    assert_eq!(
        scene::demo().page.extent(PageKind::Normal),
        0,
        "the demo scene must name no normal page, or the normal copies below are \
         evidence about the demo's page rather than the caller's"
    );

    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::with_scene(device.as_ref(), queue, Format::Rgba8UnormSrgb, &scene)
            .expect("a page and a table of the caller's own are ones this can make resident");

    // The page, layer by layer. Filtered by image because the build uploads
    // the ambient-occlusion placeholder through the same path.
    let copies: Vec<crcbl_hal::BufferImageCopy> = recorder
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::CopyBufferToImage(copy) if copy.image == renderer.base_color_page.image => {
                Some(copy)
            }
            _ => None,
        })
        .collect();
    // Every layer goes up with its chain — three levels for this extent —
    // so the copies are layer-major, level-minor, each at its level's own
    // extent.
    let levels =
        crcbl_hal::Extent3d::d2(APP_EXTENT, APP_EXTENT).full_mip_levels(crcbl_hal::ImageType::D2);
    assert_eq!(levels, 3, "a 4² page has three levels down to one texel");
    let layer_count = u32::try_from(scene.page.layers(PageKind::BaseColor).len())
        .expect("a page of a few layers");
    assert_eq!(
        copies
            .iter()
            .map(|copy| (
                copy.image_subresource.base_layer,
                copy.image_subresource.mip
            ))
            .collect::<Vec<(u32, u32)>>(),
        (0..layer_count)
            .flat_map(|layer| (0..levels).map(move |level| (layer, level)))
            .collect::<Vec<(u32, u32)>>(),
        "every level of every layer the description carries must be copied into the page, \
         in order"
    );
    assert!(
        copies.iter().all(|copy| {
            let side = crate::mip::level_extent(APP_EXTENT, copy.image_subresource.mip);
            copy.image_extent == crcbl_hal::Extent3d::d2(side, side)
        }),
        "the page is the extent the caller wrote, not the demo's, halved per level: \
         {copies:?}"
    );

    // The normal page, at **its own** extent. One layer, two levels for a
    // 2² image, and every copy sized from `APP_NORMAL_EXTENT` — a renderer
    // that carried one extent for both kinds would put this layer up at 4².
    let normal_copies: Vec<crcbl_hal::BufferImageCopy> = recorder
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::CopyBufferToImage(copy) if copy.image == renderer.normal_page.image => {
                Some(copy)
            }
            _ => None,
        })
        .collect();
    let normal_levels = crcbl_hal::Extent3d::d2(APP_NORMAL_EXTENT, APP_NORMAL_EXTENT)
        .full_mip_levels(crcbl_hal::ImageType::D2);
    assert_eq!(
        normal_copies
            .iter()
            .map(|copy| (
                copy.image_subresource.base_layer,
                copy.image_subresource.mip,
                copy.image_extent
            ))
            .collect::<Vec<(u32, u32, crcbl_hal::Extent3d)>>(),
        (0..normal_levels)
            .map(|level| {
                let side = crate::mip::level_extent(APP_NORMAL_EXTENT, level);
                (0, level, crcbl_hal::Extent3d::d2(side, side))
            })
            .collect::<Vec<(u32, u32, crcbl_hal::Extent3d)>>(),
        "the normal page is the extent the caller wrote for *that* kind, halved per \
         level: {normal_copies:?}"
    );
    assert_eq!(
        renderer.normal_page_import().extent,
        (APP_NORMAL_EXTENT, APP_NORMAL_EXTENT),
        "the graph declaration names the normal page's own extent, or a caller \
         importing it to write a layer gets ImportDeclarationConflict"
    );
    assert_eq!(
        renderer.base_color_page_import().extent,
        (APP_EXTENT, APP_EXTENT),
        "and the base-colour declaration names its own, which is a different number"
    );

    // The table, row by row, out of the buffer `mesh.slang` indexes.
    let bytes = recorder
        .buffer_bytes(renderer.materials.buffer())
        .expect("the table is live");
    let row = |id: u32| {
        let at = id as usize * crcbl_shaders::mesh::MATERIAL_STRIDE;
        mesh::GpuMaterial::from_bytes(
            bytes[at..at + crcbl_shaders::mesh::MATERIAL_STRIDE]
                .try_into()
                .expect("one row"),
        )
    };
    assert_eq!(
        renderer.material_ids.len(),
        scene.materials.len(),
        "one id per description row, whatever the count"
    );
    for (index, wrote) in scene.materials.iter().enumerate() {
        assert_eq!(
            &row(renderer.material_ids[index]),
            wrote,
            "description row {index} must be the row its id names"
        );
    }

    // And a caller can place an object through a row only its own
    // description has, which is the whole point of the rows being the
    // caller's.
    let last = scene.materials.len() - 1;
    let handle = renderer
        .add_instance(&InstanceDesc {
            mesh: DEMO_CUBE,
            material: last,
            transform: Mat4::IDENTITY,
        })
        .expect("an empty pool of thousands has room for one object");
    assert_eq!(
        renderer
            .instances
            .get(handle)
            .expect("a just-added instance is live")
            .material,
        renderer.material_ids[last],
        "an InstanceDesc's material index resolves through the description, not \
         through a table id the caller cannot know"
    );

    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **The frame records two compute dispatches and exactly one indirect draw
/// per bucket — whatever is in the scene.**
///
/// The property topic 03 opens with, checked on the recorded command stream:
/// adding the pyramid adds an instance and changes no command. A pass that
/// had kept a draw per object would record one command here and two there,
/// which is what this used to assert and what the indirect path replaced.
///
/// It also pins the arguments each call names: bucket `n` reads the `n`-th
/// argument structure and the `n`-th count, at the stride every API fixed.
/// Two calls pointing at one structure is a frame that draws one object
/// twice.
#[test]
fn the_frame_records_one_indirect_call_per_bucket_whatever_the_scene_holds() {
    use crcbl_hal::null::Command;

    for pyramid in [None, Some(Mat4::from_translation(Vec3::X))] {
        let (recorder, device, queue) = open();
        let mut renderer =
            ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
        // The cube in both scenes, so the difference between them is the
        // pyramid alone. It also keeps both frames non-empty, and an empty
        // one would be a weaker comparison than this claims: `cull`'s
        // dispatch covers no workgroups when the pool is empty, and the pass
        // records nothing rather than a dispatch of zero — see
        // [`DrawGen::add_passes`].
        place_cube(&mut renderer, Mat4::IDENTITY);
        if let Some(at) = pyramid {
            place_demo(&mut renderer, DEMO_PYRAMID, DEMO_UNTINTED, at);
        }
        let frame = frame(device.as_ref(), &mut renderer, queue);

        let stride = crcbl_shaders::draw_gen::DRAW_ARGS_SIZE as u32;
        let expected: Vec<(u32, u64, u64)> = (0..renderer.bucket_constants.len())
            .map(|bucket| {
                (
                    renderer.bucket_constants[bucket],
                    bucket as u64 * u64::from(stride),
                    bucket as u64 * 4,
                )
            })
            .collect();

        // The dynamic offset last bound before each draw, paired with the
        // offsets that draw read its arguments and its count from.
        let mut offset = None;
        let mut seen: Vec<(u32, u64, u64)> = Vec::new();
        let mut dispatches = 0;
        for command in recorder.commands() {
            if matches!(command, Command::Dispatch { .. }) {
                dispatches += 1;
            }
        }
        for command in commands_in_pass(&recorder, "forward") {
            match command {
                Command::BindGroup {
                    slot: 0,
                    dynamic_offsets,
                    ..
                } => offset = dynamic_offsets.first().copied(),
                Command::DrawIndexedIndirectCount(draw) => {
                    assert_eq!(draw.stride, stride, "sizeof(VkDrawIndexedIndirectCommand)");
                    assert_eq!(
                        draw.max_draw_count, 1,
                        "one argument structure per bucket, so one is the ceiling"
                    );
                    seen.push((
                        offset.expect("a draw is preceded by its constant block"),
                        draw.args_offset,
                        draw.count_offset,
                    ));
                }
                Command::DrawIndexed { .. } => {
                    panic!("the forward pass must not record a CPU-counted draw any more")
                }
                _ => {}
            }
        }
        assert_eq!(
            dispatches,
            DrawGen::DISPATCHES as usize * (1 + shadow::CASCADES) + 1 + RESOLVE_DISPATCHES,
            "the clearing pass, the cull pass and the draw-argument pass's three, in \
             front of the draws — once for the camera and once per shadow cascade — plus \
             topic 18's one clustering dispatch, which is the camera's alone because a \
             cascade shades nothing, plus the resolve's own"
        );
        assert_eq!(
            seen, expected,
            "with pyramid = {pyramid:?}, the pass must record one indirect call per \
             bucket, each pointing at its own arguments, its own count and its own \
             block"
        );

        frame.finish(device.as_ref(), renderer);
    }
}

/// **The two `GeometryPath` arms record different calls and nothing else
/// differs.**
///
/// A device with a GPU-side count takes it from GPU memory; one without —
/// Metal, whose API has multi-draw-indirect and no count buffer — reads each
/// bucket's one argument structure unconditionally. Same buckets, same
/// arguments, same block: the tail is the only thing that moves, which is
/// what topic 03 means by "the lesser path is
/// a constraint on data layout, not a separate renderer".
///
/// Both presets are run here rather than only the one this machine has,
/// because the arm a device never selects is the arm nothing tests.
#[test]
fn each_geometry_path_records_its_own_indirect_call() {
    use crcbl_hal::null::Command;

    for (preset, path, counted) in [
        (
            NullInstance::gpu_driven(),
            GeometryPath::IndirectCount,
            true,
        ),
        (
            NullInstance::portable(),
            GeometryPath::IndirectPerBatch,
            false,
        ),
    ] {
        let recorder = Recorder::new();
        let instance = preset.with_recorder(recorder.clone());
        let adapter = instance.adapters().remove(0);
        assert_eq!(
            instance
                .adapter_caps(adapter.id)
                .expect("the null backend describes its adapter")
                .geometry_path(),
            path,
            "the preset must select the path this arm is about"
        );
        // `DeviceDesc::for_adapter` requires a timeline semaphore, which the
        // portable preset does not have; the forward pass does not need one
        // either, so this asks for what it uses. The optional set matters:
        // a device is opened with the features it *asked* for, and the path
        // is derived from those rather than from the adapter's.
        let device = instance
            .create_device(&DeviceDesc {
                label: None,
                adapter: adapter.id,
                required_features: Features::COMPUTE,
                optional_features: Features::GPU_DRIVEN,
                compatible_surface: None,
            })
            .expect("the null backend always opens");
        assert_eq!(
            device.caps().geometry_path(),
            path,
            "and the opened device still selects it"
        );
        let queue = device.queue(QueueKind::Graphics).expect("always present");
        let mut renderer =
            ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
        let frame = frame(device.as_ref(), &mut renderer, queue);

        let mut counted_calls = 0;
        let mut per_batch_calls = 0;
        for command in commands_in_pass(&recorder, "forward") {
            match command {
                Command::DrawIndexedIndirectCount(_) => counted_calls += 1,
                Command::DrawIndexedIndirect(draw) => {
                    assert_eq!(
                        draw.draw_count, 1,
                        "one argument structure per bucket, read unconditionally"
                    );
                    per_batch_calls += 1;
                }
                _ => {}
            }
        }
        let buckets = renderer.bucket_constants.len();
        let (expected_counted, expected_per_batch) =
            if counted { (buckets, 0) } else { (0, buckets) };
        assert_eq!(
            (counted_calls, per_batch_calls),
            (expected_counted, expected_per_batch),
            "{path:?} must record one call of its own kind per bucket and none of the other"
        );

        frame.finish(device.as_ref(), renderer);
    }
}

/// Serialises the two checks that move
/// [`r_debug_draw`](crate::debug_draw::r_debug_draw), and puts it back
/// afterwards.
///
/// A [`ConVar`](crcbl_console::ConVar) is process-global by design, and
/// `cargo test` runs a crate's tests as threads of *one* process: two checks
/// that move the switch are then two writers to one cell, which shows up as
/// a flake rather than as a failure anybody can read.
/// `crcbl::debug_view::for_test` is the same shape one crate up and there
/// for the same reason; this one is smaller because nothing outside these
/// two tests ever writes the cell.
fn debug_draw_switch() -> DebugDrawSwitch {
    let guard = DEBUG_DRAW_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = DebugDrawSwitch { _guard: guard };
    switch.set(false);
    switch
}

/// What [`debug_draw_switch`] hands back: the switch is this thread's until
/// it drops, and it goes back off when it does.
struct DebugDrawSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl DebugDrawSwitch {
    /// Moves the switch.
    fn set(&self, on: bool) {
        crate::debug_draw::r_debug_draw
            .set(&crcbl_console::Value::Bool(on))
            .expect("`r_debug_draw` is a writable bool");
    }
}

impl Drop for DebugDrawSwitch {
    fn drop(&mut self) {
        // Off at both ends, so a check that panicked mid-way does not hand
        // the next holder a switched-on layer.
        self.set(false);
    }
}

/// [`debug_draw_switch`]'s lock.
///
/// **First of the two**, when a test takes this and [`ssao_blur_switch`]
/// both — see that function for what the opposite order cost.
static DEBUG_DRAW_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_ssao_blur_passes` for this thread and puts it back at its
/// default when the guard drops.
///
/// [`debug_draw_switch`]'s shape exactly, for its reason: a plain
/// `cargo test` run shares one process between tests, and a variable this
/// one left moved is a frame the next test did not ask for.
///
/// **Every test whose assertion depends on the shape of a frame takes this,
/// not only the one that moves the count.** The variable is a process
/// global and `cargo test` runs this module's tests on threads that share
/// it, so a frame built while
/// [`a_second_occlusion_blur_is_a_pass_the_frame_records`] holds two blurs
/// carries an `ssao-blur-2` pass, a full-screen triangle and a pipeline bind
/// that the test building it never asked for. Taking the guard both
/// serialises against that test and pins the count for the frames this one
/// builds.
///
/// Two shapes need it, and the second is easy to miss. A test comparing a
/// frame against a **literal pass list** breaks whenever the count is two.
/// A test comparing **two frames it built itself** — a difference in draws,
/// an equality between pass lists, a "one pass longer" claim — breaks only
/// when the count *moves between them*, which is a narrower window and why
/// this reproduced at roughly one run in eight rather than every run.
///
/// Both were established by experiment on 2026-09-01 rather than by
/// reading: pinning the count at two reddens the first shape, and making
/// `crate::ssao::blur_passes` alternate reddens the second.
///
/// **A test taking this and [`debug_draw_switch`] takes that one first.**
/// These are two plain mutexes with no ordering between them, so two tests
/// acquiring both in opposite orders deadlock — which is not a hazard this
/// comment is guessing at: adding the guard to the two debug-draw tests
/// above their existing one did exactly that on 2026-09-01, and turned a
/// 0.2 second suite into one that had not finished in ten minutes. It is
/// invisible in a single-threaded run, where the same suite passes in a
/// second, so `--test-threads=1` is not a check for it.
///
/// [`a_second_occlusion_blur_is_a_pass_the_frame_records`]: fn@a_second_occlusion_blur_is_a_pass_the_frame_records
pub(super) fn ssao_blur_switch() -> SsaoBlurSwitch {
    let guard = SSAO_BLUR_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = SsaoBlurSwitch { _guard: guard };
    switch.set(1);
    switch
}

/// What [`ssao_blur_switch`] hands back.
pub(super) struct SsaoBlurSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl SsaoBlurSwitch {
    /// Asks for `passes` of them.
    fn set(&self, passes: i64) {
        crate::ssao::r_ssao_blur_passes
            .set(&crcbl_console::Value::Int(passes))
            .expect("`r_ssao_blur_passes` is a writable int in range");
    }
}

impl Drop for SsaoBlurSwitch {
    fn drop(&mut self) {
        // Back to the shipping count at both ends, so a check that panicked
        // mid-way does not hand the next holder a three-pass frame.
        self.set(1);
    }
}

/// [`ssao_blur_switch`]'s lock.
static SSAO_BLUR_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_ssao_split` for this thread and puts it back when the guard
/// drops.
///
/// [`ssao_blur_switch`]'s shape exactly, for its reason. The seam is what
/// makes the occlusion chain record its second march, so a test about the
/// widest frame a renderer can produce has to hold this as well as the blur
/// count — see `crate::ssao`'s `r_ssao_split`.
///
/// **Every test comparing [`ForwardRenderer::counters`]' draws with
/// [`recorded_draws`] takes this too**, because that march is a draw the
/// counters leave out (`Ssao::passes` says why): a frame built while
/// another test holds a seam records one draw more than it counts. Found
/// on 2026-11-01 by the mesh-tail test reading 13 against 14 under a
/// threaded `cargo test`, and confirmed by a seam on by default reddening
/// every such test that did not hold this.
pub(super) fn ssao_split_switch() -> SsaoSplitSwitch {
    let guard = SSAO_SPLIT_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = SsaoSplitSwitch { _guard: guard };
    switch.set(0.0);
    switch
}

/// What [`ssao_split_switch`] hands back.
pub(super) struct SsaoSplitSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl SsaoSplitSwitch {
    /// Asks for a seam at `at`, or for none at zero.
    fn set(&self, at: f32) {
        crate::ssao::r_ssao_split
            .set(&crcbl_console::Value::Float(at))
            .expect("`r_ssao_split` is a writable float in range");
    }
}

impl Drop for SsaoSplitSwitch {
    fn drop(&mut self) {
        // Back to the default at both ends, so a check that panicked
        // mid-way does not hand the next holder a comparing frame.
        self.set(0.0);
    }
}

/// [`ssao_split_switch`]'s lock.
///
/// **Third in the lock order**: after [`DEBUG_DRAW_SWITCH`] and
/// [`SSAO_BLUR_SWITCH`], and before [`SSAO_SLICE_SWITCH`],
/// `crate::ssao::TECHNIQUE_SWITCH` and `crate::shadow::FILTER_SWITCH`.
static SSAO_SPLIT_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_shadow_filter` and `r_shadow_split` for this thread and puts
/// them both back at their defaults when the guard drops.
///
/// [`ssao_split_switch`]'s shape, with two variables under one lock because
/// they are read into one row of one block — `crate::shadow::FILTER_SWITCH`
/// is where that is argued, and why the lock lives there rather than beside
/// this function: `crate::shadow`'s own tests move the same two.
fn shadow_filter_switch() -> ShadowFilterSwitch {
    let guard = crate::shadow::FILTER_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = ShadowFilterSwitch { _guard: guard };
    switch.reset();
    switch
}

/// What [`shadow_filter_switch`] hands back.
struct ShadowFilterSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl ShadowFilterSwitch {
    /// Asks for `filter` on the near side of the seam.
    fn filter(&self, filter: shadow::Filter) {
        crate::shadow::r_shadow_filter
            .set(&crcbl_console::Value::Enum(filter.label()))
            .expect("`r_shadow_filter` is a writable enum in the set");
    }

    /// Asks for a seam at `at`, or for none at zero.
    fn seam(&self, at: f32) {
        crate::shadow::r_shadow_split
            .set(&crcbl_console::Value::Float(at))
            .expect("`r_shadow_split` is a writable float in range");
    }

    /// Asks for `texels` of constant bias.
    fn bias(&self, texels: f32) {
        crate::shadow::r_shadow_bias
            .set(&crcbl_console::Value::Float(texels))
            .expect("`r_shadow_bias` is a writable float in range");
    }

    /// Asks for `texels` of normal offset.
    fn offset(&self, texels: f32) {
        crate::shadow::r_shadow_normal_offset
            .set(&crcbl_console::Value::Float(texels))
            .expect("`r_shadow_normal_offset` is a writable float in range");
    }

    /// Back to the frame every golden was blessed as.
    fn reset(&self) {
        self.filter(shadow::shipped_filter());
        self.seam(0.0);
        self.bias(shipped_float(&crate::shadow::r_shadow_bias));
        self.offset(shipped_float(&crate::shadow::r_shadow_normal_offset));
    }
}

/// The float `var` declares as its default — what a frame nobody typed at
/// is drawn with, read off the variable rather than written down here.
fn shipped_float(var: &crcbl_console::ConVar) -> f32 {
    match var.default() {
        crcbl_console::Value::Float(shipped) => *shipped,
        other => panic!("`{}` defaults to {other:?}, not to a float", var.name()),
    }
}

impl Drop for ShadowFilterSwitch {
    fn drop(&mut self) {
        // Back to the defaults at both ends, so a check that panicked
        // mid-way does not hand the next holder a comparing frame.
        self.reset();
    }
}

/// Takes `r_ssao_slices` for this thread and puts it back at its default
/// when the guard drops.
///
/// [`ssao_blur_switch`]'s shape exactly, for its reason: a plain
/// `cargo test` run shares one process between tests, and a variable this
/// one left moved is a frame the next test did not ask for.
fn ssao_slice_switch() -> SsaoSliceSwitch {
    let guard = SSAO_SLICE_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = SsaoSliceSwitch { _guard: guard };
    switch.set(i64::from(ssao::SLICE_COUNT_DEFAULT));
    switch
}

/// What [`ssao_slice_switch`] hands back.
struct SsaoSliceSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl SsaoSliceSwitch {
    /// Asks each pixel for `slices` of them.
    fn set(&self, slices: i64) {
        crate::ssao::r_ssao_slices
            .set(&crcbl_console::Value::Int(slices))
            .expect("`r_ssao_slices` is a writable int in range");
    }
}

impl Drop for SsaoSliceSwitch {
    fn drop(&mut self) {
        // Back to the shipping count at both ends, so a check that panicked
        // mid-way does not hand the next holder a four-slice frame — which
        // is a frame every golden in this workspace was blessed without.
        self.set(i64::from(ssao::SLICE_COUNT_DEFAULT));
    }
}

/// [`ssao_slice_switch`]'s lock.
static SSAO_SLICE_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_ssao_technique` for this thread and puts it back at its default
/// when the guard drops.
///
/// [`ssao_blur_switch`]'s shape exactly, for its reason — and this one moves
/// a **pipeline** rather than a lane of a uniform block, so a frame that
/// picked it up from another thread's test gathers through a shader that
/// test never selected.
///
/// **Its lock lives in `crate::ssao`** rather than beside this function, and
/// it is the one switch here whose does: `ssao`'s own
/// `the_seams_other_side_is_the_technique_that_ships` moves the same
/// variable, and a second mutex would serialise neither against the other.
/// See `crate::ssao::TECHNIQUE_SWITCH` for where it sits in the order.
fn ssao_technique_switch() -> SsaoTechniqueSwitch {
    let guard = crate::ssao::TECHNIQUE_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = SsaoTechniqueSwitch { _guard: guard };
    switch.set(shipped_technique_name());
    switch
}

/// The technique name the chain ships, and the one
/// [`ssao_technique_switch`] restores.
///
/// **Read off the variable rather than written down**, which is
/// [`the_comparison_seam_marches_twice_over_columns_that_tile_the_gather`]'s
/// rule about the slice count and for its reason: which value ships is a
/// thing that moves, and a test naming the wrong one would be comparing the
/// shipped configuration against itself.
///
/// [`the_comparison_seam_marches_twice_over_columns_that_tile_the_gather`]: fn@the_comparison_seam_marches_twice_over_columns_that_tile_the_gather
fn shipped_technique_name() -> &'static str {
    match crate::ssao::r_ssao_technique.default() {
        crcbl_console::Value::Enum(name) => name,
        other => panic!("`r_ssao_technique` defaults to {other:?}, not to a technique name"),
    }
}

/// A name from the variable's own set that is **not** the one it ships.
///
/// [`shipped_technique_name`]'s clause from the other side: the tests below
/// need a technique to move the console to, and picking it out of the
/// declared set is what keeps them from naming one the variable does not
/// offer — or, if a third arrived, from silently going on comparing the
/// same two.
fn other_technique_name() -> &'static str {
    let crcbl_console::Kind::Enum(names) = crate::ssao::r_ssao_technique.kind() else {
        panic!("`r_ssao_technique` is an enum variable");
    };
    let ships = shipped_technique_name();
    names
        .iter()
        .copied()
        .find(|name| *name != ships)
        .expect("`r_ssao_technique` offers a technique other than the one it ships")
}

/// What [`ssao_technique_switch`] hands back.
struct SsaoTechniqueSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl SsaoTechniqueSwitch {
    /// Asks for the gather `name` selects.
    fn set(&self, name: &'static str) {
        crate::ssao::r_ssao_technique
            .set(&crcbl_console::Value::Enum(name))
            .expect("`r_ssao_technique` is a writable enum in the set");
    }
}

impl Drop for SsaoTechniqueSwitch {
    fn drop(&mut self) {
        // Back to what ships at both ends, so a check that panicked mid-way
        // does not hand the next holder a frame gathered through the cheap
        // tier — which is a frame no golden in this workspace was blessed
        // on.
        self.set(shipped_technique_name());
    }
}

/// Every draw the recorded stream holds, whichever call recorded it.
///
/// Not scoped to a pass, unlike [`commands_in_pass`]: what
/// [`ForwardRenderer::counters`] claims is a count over the *whole* frame, so
/// the thing to compare it against is the whole frame.
fn recorded_draws(recorder: &Recorder) -> usize {
    use crcbl_hal::null::Command;

    recorder
        .commands()
        .into_iter()
        .filter(|command| {
            matches!(
                command,
                Command::Draw { .. }
                    | Command::DrawIndexed { .. }
                    | Command::DrawIndirect(_)
                    | Command::DrawIndexedIndirect(_)
                    | Command::DrawIndirectCount(_)
                    | Command::DrawIndexedIndirectCount(_)
                    | Command::DrawMeshTasks { .. }
                    | Command::DrawMeshTasksIndirect(_)
            )
        })
        .count()
}

/// **The draw count is what the frame recorded, and the two GPU-side
/// counters are `None` rather than a guess.**
///
/// Both halves matter and both are checked here against something that
/// moves. The draws are compared with the recorded stream, so a count that
/// forgot the shadow pass's share or the tonemap's triangle fails. The
/// instances are read before and after a pyramid is put in the pool, so a
/// counter wired to a constant — or to the pool's *capacity*, which does not
/// move — fails too.
///
/// `drawn` and `triangles` are asserted [`None`] **on the frames this test
/// runs**, which are inside [`CULL_STATS_FLOOR`]: nothing has come
/// back off the GPU yet, and a `drawn` that was `Some` here would be a
/// number invented before any readback landed. That is the assertion that
/// catches the tempting version of this method: an instance count taken from
/// the pool and reported as "drawn" would read as a culling win of exactly
/// zero on every frame, which is the number the whole cull exists to change.
/// What happens once the ring *has* come round is the test below.
#[test]
fn the_forward_counters_are_the_recorded_draws_and_admit_what_they_cannot_know() {
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");

    // Before any frame: nothing recorded, and said as a known zero.
    assert_eq!(renderer.counters(), FrameCounters::default());

    let first = frame(device.as_ref(), &mut renderer, queue);
    let counters = renderer.counters();
    assert_eq!(
        counters.draws,
        recorded_draws(&recorder) as u64,
        "the counter and the frame's recorded draws disagree",
    );
    // Derived from what the frame resolved rather than from a constant, so
    // this is still the every-effect frame's count and would follow a frame
    // that switched one off.
    let fullscreen = fullscreen_passes(
        renderer.effects(),
        TEST_EXTENT,
        false,
        renderer.frame_ssao_blurs,
    ) * FULLSCREEN_DRAWS;
    assert!(
        counters.draws > fullscreen,
        "a frame that recorded only its full-screen passes drew no scene",
    );
    assert_eq!(
        counters.instances,
        renderer.instances.len() as u64 + fullscreen,
    );
    assert_eq!(
        counters.drawn, None,
        "the ring has not come round, so there is no survivor count yet",
    );
    assert_eq!(counters.cull_frame, None, "and no frame to stamp it with");
    assert_eq!(counters.triangles, None);
    first.release(device.as_ref());

    // A second scene: one more instance in the pool, and the counter moves
    // with it. The draws do not — one call per bucket whatever the scene
    // holds is what §3.3 is about, and this is where that shows.
    place_demo(&mut renderer, DEMO_PYRAMID, DEMO_UNTINTED, Mat4::IDENTITY);
    recorder.clear();
    let second = frame(device.as_ref(), &mut renderer, queue);
    let richer = renderer.counters();
    assert_eq!(
        richer.instances,
        counters.instances + 1,
        "an instance added to the pool must move the counter",
    );
    assert_eq!(
        richer.draws, counters.draws,
        "the recorded call count is independent of what the scene holds",
    );
    assert_eq!(richer.draws, recorded_draws(&recorder) as u64);

    second.finish(device.as_ref(), renderer);
}

/// **Once the ring has come round, `drawn` is a number and it says which
/// frame it is from.**
///
/// The other half of the test above: `indirect` while the readback is in
/// flight, a count afterwards, and a `cull_frame` naming a frame several
/// behind the one just recorded. The null backend executes no copy, so the
/// *value* here is the full-screen passes' own draws and nothing else — what the cull
/// really kept is asserted against a real GPU, in the umbrella crate's
/// `tests/draw_gen_e2e/`, where a scene is culled on purpose.
///
/// The frame number is the assertion with teeth here: a ring that read the
/// slot it had just written would report the frame it is on, and a
/// `cull_frame` left at `None` would put a latent number on the panel with
/// nothing to say how old it is.
#[test]
fn the_culling_counters_arrive_a_few_frames_late_and_say_which_frame() {
    let (_recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");

    let mut frames = Vec::new();
    for _ in 0..CULL_STATS_FLOOR {
        frames.push(frame(device.as_ref(), &mut renderer, queue));
        assert_eq!(
            renderer.counters().drawn,
            None,
            "no readback has even been polled yet, so there is nothing back",
        );
    }

    frames.push(frame(device.as_ref(), &mut renderer, queue));
    let counters = renderer.counters();
    assert_eq!(
        counters.drawn,
        Some(
            fullscreen_passes(
                renderer.effects(),
                TEST_EXTENT,
                false,
                renderer.frame_ssao_blurs,
            ) * FULLSCREEN_DRAWS,
        ),
        "the survivor count the null backend produced is zero, plus one instance per \
         full-screen pass — which is on both sides of the row",
    );
    assert_eq!(
        counters.cull_frame,
        Some(1),
        "the report is the frame whose copy answered, not the frame just recorded",
    );
    assert_eq!(renderer.cull_stats().expect("a readback answered").frame, 1,);

    for frame in frames {
        frame.release(device.as_ref());
    }
    renderer.destroy(device.as_ref());
}

/// The frames a culling counter cannot possibly have arrived in.
///
/// Two: the copy is recorded on one frame and the readback for it requested
/// on the next, so the earliest frame that can poll anything is the third.
/// A device that answers its first poll — the null backend, and every native
/// one — reports there; a browser answers later, which is why this is a
/// floor rather than a latency. See [`crate::cull_stats`].
const CULL_STATS_FLOOR: usize = 2;

/// **A light that takes a shadow tile moves the draw count**, because the
/// shadow pass records one call per bucket per occupied view.
///
/// The observable a `recorded_draws` comparison alone would miss: a
/// `counters` that counted only the colour pass and the tonemap agrees with
/// nothing here, and one that hard-coded the cascades agrees with the first
/// frame and not the second.
#[test]
fn a_light_that_takes_a_shadow_tile_moves_the_draw_count() {
    let _seam = ssao_split_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");

    let dark = frame(device.as_ref(), &mut renderer, queue);
    let without = renderer.counters().draws;
    assert_eq!(without, recorded_draws(&recorder) as u64);
    dark.release(device.as_ref());

    renderer.set_lights(&[shadowable_spot(0.0)]);
    recorder.clear();
    let lit = frame(device.as_ref(), &mut renderer, queue);
    let with = renderer.counters().draws;
    assert!(
        with > without,
        "a shadow-casting light adds a view and therefore draws: {with} against {without}",
    );
    assert_eq!(
        with,
        recorded_draws(&recorder) as u64,
        "and the counter still matches the stream",
    );
    lit.finish(device.as_ref(), renderer);
}

/// Opens a null device offering `optional` on top of the mesh path, and
/// asserts it really selected that path.
///
/// Asked for rather than merely reported, because a device grants what it
/// enabled: leaving mesh shaders out of the optional set opens a device on
/// an indirect tail and tests nothing.
///
/// The adapter has [`Features::DRAW_INDEX`] too, which a device is granted
/// only where `optional` asks for it — so a test that does not gets the
/// mesh tail's call per bucket.
fn open_mesh_path(recorder: &Recorder, optional: Features) -> (Box<dyn Device>, QueueHandle) {
    let caps = crcbl_hal::DeviceCaps {
        features: Features::GPU_DRIVEN
            | Features::MESH_SHADER
            | Features::TASK_SHADER
            | Features::DRAW_INDEX,
        limits: crcbl_hal::Limits::desktop(),
    };
    let instance = NullInstance::new(caps).with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    assert_eq!(
        instance
            .adapter_caps(adapter.id)
            .expect("the null backend describes its adapter")
            .geometry_path(),
        GeometryPath::MeshShader,
        "a device with mesh shaders selects them, which is the case this is about"
    );
    let device = instance
        .create_device(&DeviceDesc {
            label: None,
            adapter: adapter.id,
            required_features: Features::COMPUTE,
            optional_features: Features::GPU_DRIVEN | Features::MESH_SHADER | optional,
            compatible_surface: None,
        })
        .expect("the null backend always opens");
    assert_eq!(
        device.caps().geometry_path(),
        GeometryPath::MeshShader,
        "and the opened device still selects it"
    );
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    (device, queue)
}

/// **The four material pages are created with the format their contents
/// call for, and it is only a *colour* that is sRGB.**
///
/// Topic 44's rung 2 calls this the classic PBR bug and
/// says why it survives review: a base-colour texel and an emissive one are
/// sRGB-encoded *colours*, which is what glTF defines them as, and a normal
/// texel and a packed occlusion-roughness-metallic one are *numbers* — so
/// decoding either of those through the sRGB curve is wrong by a gamma and
/// looks merely like a surface bumpier or shinier than the author drew.
/// Nothing in a frame reports it, no golden comparison can name it, and the
/// four constants sit a few lines apart with the wrong one compiling.
///
/// So this is the whole guard, and it is three claims rather than one: that
/// each constant is the one it should be, that
/// [`PageKind::format`] — which is what the upload loop actually calls —
/// answers with it, and, the half that would otherwise be a check that
/// cannot fail, that the format each page is *created* with is the format
/// its `ImportedImage` declares. A declaration naming a format the image is
/// not in picks the wrong aspects in a barrier.
#[test]
fn the_page_formats_split_colour_from_number() {
    assert_eq!(BASE_COLOR_PAGE_FORMAT, Format::Rgba8UnormSrgb);
    assert_eq!(EMISSIVE_PAGE_FORMAT, Format::Rgba8UnormSrgb);
    assert_eq!(NORMAL_PAGE_FORMAT, Format::Rgba8Unorm);
    assert_eq!(MRO_PAGE_FORMAT, Format::Rgba8Unorm);
    // Through the dispatch the upload loop actually calls, rather than the
    // constants alone: one loop creates every image now, and a `format` arm
    // pointed at the wrong constant is the way that loop gets it wrong.
    assert_eq!(PageKind::BaseColor.format(), BASE_COLOR_PAGE_FORMAT);
    assert_eq!(PageKind::Normal.format(), NORMAL_PAGE_FORMAT);
    assert_eq!(
        PageKind::MetallicRoughnessOcclusion.format(),
        MRO_PAGE_FORMAT
    );
    assert_eq!(PageKind::Emissive.format(), EMISSIVE_PAGE_FORMAT);
    assert_ne!(
        BASE_COLOR_PAGE_FORMAT, NORMAL_PAGE_FORMAT,
        "a normal page created sRGB decodes every texel through a gamma it never had"
    );
    assert_ne!(
        EMISSIVE_PAGE_FORMAT, MRO_PAGE_FORMAT,
        "a packed roughness page created sRGB shades every surface smoother than authored"
    );

    let (recorder, device, queue) = open();
    let renderer = ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb)
        .expect("the forward renderer builds on the null backend");
    assert_eq!(
        renderer.base_color_page_import().format,
        BASE_COLOR_PAGE_FORMAT
    );
    assert_eq!(renderer.normal_page_import().format, NORMAL_PAGE_FORMAT);
    assert_eq!(renderer.mro_page_import().format, MRO_PAGE_FORMAT);
    assert_eq!(renderer.emissive_page_import().format, EMISSIVE_PAGE_FORMAT);
    // And they really are four images, not one bound four times — which is
    // the other way a page could be "linear" and still be sampled through
    // the sRGB one.
    let created = [
        renderer.base_color_page(),
        renderer.normal_page(),
        renderer.mro_page(),
        renderer.emissive_page(),
    ];
    for (at, page) in created.iter().enumerate() {
        for other in &created[at + 1..] {
            assert_ne!(page.image, other.image, "two page kinds share one image");
            assert_ne!(page.view, other.view, "two page kinds share one view");
        }
    }
    // The labels come off the recorder rather than off the handles, so this
    // is evidence about what the device was asked to create.
    let images: Vec<String> = recorder
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::Created {
                kind: ObjectKind::Image,
                label: Some(label),
            } => Some(label),
            _ => None,
        })
        .collect();
    for kind in PageKind::ALL {
        let page = kind.upload_label();
        assert!(
            images.iter().any(|label| label == page),
            "no image was created for the {page} page, and it is {images:?} that were"
        );
    }
    renderer.destroy(device.as_ref());
}

/// Compare native argument indices from the shipped entry points with the
/// actual renderer layout. A shared fragment buffer must have the same index
/// even when geometry introduces additional resources in another module.
#[test]
fn mesh_pipeline_buffers_match_native_shader_arguments() {
    for optional in [Features::TASK_SHADER, Features::empty()] {
        let recorder = Recorder::new();
        let (device, queue) = open_mesh_path(&recorder, optional);
        let renderer = ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb)
            .expect("the mesh renderer builds");
        let (_, entries) = recorder
            .bind_group_layouts_created()
            .into_iter()
            .find(|(label, _)| label.as_deref() == Some(MESH_LAYOUT_LABEL))
            .expect("the actual mesh layout");
        let mut buffers: Vec<_> = entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry.kind,
                    BindingKind::UniformBuffer { .. } | BindingKind::StorageBuffer { .. }
                )
            })
            .collect();
        buffers.sort_by_key(|entry| entry.binding);
        assert_eq!(buffers.len(), 20, "the native buffer budget is unchanged");
        for (source, shader, names) in [
            (
                include_str!("../../../crcbl-shaders/shaders/mesh.slang"),
                &MESH,
                &["fragmentMain"][..],
            ),
            (
                include_str!("../../../crcbl-shaders/shaders/mesh_cluster.slang"),
                &MESH_CLUSTER,
                &["meshMain", "taskMain", "amplifiedMeshMain"][..],
            ),
        ] {
            let declarations: Vec<_> = source.lines().collect();
            let bindings: Vec<_> = declarations
                .windows(2)
                .filter_map(|lines| {
                    let binding = lines[0]
                        .trim()
                        .strip_prefix("[[vk::binding(")?
                        .split(',')
                        .next()?
                        .parse::<u32>()
                        .ok()?;
                    // The name is the last word before the D3D12 register.
                    let name = lines[1]
                        .split(" D3D12_REGISTER(")
                        .next()?
                        .split_whitespace()
                        .last()?
                        .trim_end_matches(';');
                    Some((name, binding))
                })
                .collect();
            for name in names {
                let signature = shader
                    .msl()
                    .expect("committed native shader")
                    .lines()
                    .find(|line| line.starts_with("[[") && line.contains(&format!(" {name}(")))
                    .expect("native entry signature");
                let mut checked = 0;
                for argument in signature.split(", ") {
                    let Some((declaration, tail)) = argument.split_once(" [[buffer(") else {
                        continue;
                    };
                    let native: usize = tail.split(')').next().unwrap().parse().unwrap();
                    let variable = declaration.split_whitespace().last().unwrap();
                    let variable = variable.rsplit_once('_').map_or(variable, |(base, _)| base);
                    let binding = bindings
                        .iter()
                        .find(|(candidate, _)| *candidate == variable)
                        .unwrap_or_else(|| panic!("unknown {name} buffer {variable}"))
                        .1;
                    let expected = buffers
                        .iter()
                        .position(|entry| entry.binding == binding)
                        .expect("shader binding exists in the renderer layout");
                    assert_eq!(
                        native, expected,
                        "{name}: {variable}, logical binding {binding}, native shader vs global layout"
                    );
                    checked += 1;
                }
                assert!(
                    checked >= 10,
                    "entry parsing must cover the complete buffer interface"
                );
            }
        }
        renderer.destroy(device.as_ref());
    }
}

#[test]
fn the_mesh_layout_declares_the_same_bindings_with_and_without_a_task_stage() {
    let mut declared: Vec<Vec<(u32, BindingKind)>> = Vec::new();
    for optional in [Features::TASK_SHADER, Features::empty()] {
        let recorder = Recorder::new();
        let (device, queue) = open_mesh_path(&recorder, optional);
        let renderer = ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb)
            .expect("the forward renderer builds on both device shapes");
        assert_eq!(
            renderer.culls_clusters(),
            optional.contains(Features::TASK_SHADER),
            "the two arms must actually differ, or this compares a device with itself"
        );
        let (label, entries) = recorder
            .bind_group_layouts_created()
            .into_iter()
            .find(|(label, _)| label.as_deref() == Some(MESH_LAYOUT_LABEL))
            .expect("the mesh pass declares its layout by name");
        assert_eq!(label.as_deref(), Some(MESH_LAYOUT_LABEL));
        declared.push(
            entries
                .iter()
                .map(|entry| (entry.binding, entry.kind))
                .collect(),
        );
    }

    let [amplified, plain] = declared
        .try_into()
        .unwrap_or_else(|_| unreachable!("two arms were run"));
    assert_eq!(
        amplified, plain,
        "the mesh layout's bindings changed with the task stage, which moves every Metal \
         argument-table index above the difference"
    );
    // These mesh declarations remain present without a task stage.
    for binding in [
        CLUSTER_CULL_BINDING,
        CLUSTER_CULL_STATS_BINDING,
        CLUSTER_SELECT_BINDING,
        CLUSTER_SELECTION_BINDING,
        CLUSTER_GROUP_STATE_BINDING,
    ] {
        assert!(
            plain.iter().any(|(number, _)| *number == binding),
            "binding {binding} is declared by mesh_cluster.slang and must be in the layout"
        );
    }
    // Logical gaps consume no native slots. The complete shader union must
    // remain sorted, and every mesh-only buffer follows the fragment prefix.
    let numbers: Vec<u32> = plain.iter().map(|(binding, _)| *binding).collect();
    let expected: Vec<u32> = (0..=8).chain(15..=16).chain(20..=40).collect();
    assert_eq!(
        numbers, expected,
        "the complete sparse shader binding union"
    );
}

/// **`Features::TASK_SHADER` is what decides whether §3.5's per-cluster cull
/// is built, and a device without it still draws.**
///
/// The two capabilities are separate, and the adapter above offers both — so
/// asking for one and not the other is a device state a real driver has and
/// this can reach. Neither arm is a skip:
///
/// * With the task stage, the renderer builds the amplification stage and
///   [`ForwardRenderer::culls_clusters`] says so. The null backend refuses a
///   task stage on a device without the flag, so an arm that computed this
///   wrongly would fail to build rather than pass quietly. It records one
///   flat call per partition — [`flat_dispatch_calls`].
/// * Without it, the renderer builds `meshMain` — the un-amplified entry
///   point — and draws every cluster of every surviving instance, one
///   indirect dispatch per bucket reading its own extents.
#[test]
fn the_task_stage_is_built_only_where_the_device_has_one() {
    use crcbl_hal::null::Command;

    for (optional, expected) in [(Features::TASK_SHADER, true), (Features::empty(), false)] {
        let recorder = Recorder::new();
        let (device, queue) = open_mesh_path(&recorder, optional);
        let mut renderer = ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb)
            .expect("the forward renderer builds on both device shapes");
        assert_eq!(
            device.caps().supports(Features::TASK_SHADER),
            expected,
            "the device must actually differ between the arms, or both test the same thing"
        );
        assert_eq!(
            renderer.culls_clusters(),
            expected,
            "the amplification stage is built exactly where the device has one"
        );
        assert_eq!(
            renderer.geometry_path(),
            GeometryPath::MeshShader,
            "both arms are the mesh path; only the stage in front of it differs"
        );

        let frame = frame(device.as_ref(), &mut renderer, queue);
        // After the frame, because the buffer named is the slot the frame
        // rotated to — asking before it names the previous slot's ring
        // entry and the comparison is against a buffer nothing drew from.
        let expected = if expected {
            flat_dispatch_calls(&renderer, crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED).0
        } else {
            mesh_dispatch_calls(&renderer)
        };

        let dispatched: Vec<DrawIndirect> = commands_in_pass(&recorder, "forward")
            .into_iter()
            .filter_map(|command| match command {
                Command::DrawMeshTasksIndirect(draw) => Some(draw),
                _ => None,
            })
            .collect();
        assert_eq!(
            dispatched, expected,
            "a flat call per partition behind the stage, and a dispatch per bucket reading \
             its own extents without it"
        );

        frame.finish(device.as_ref(), renderer);
    }
}

/// The flat calls a pass splitting the bucket table by the material-mode
/// bits `key` records behind a task stage, in region 0, in partition order
/// — one per segment the table holds buckets of — and each segment's first
/// bucket, whose block the call binds.
///
/// The offsets from [`crcbl_shaders::draw_gen::flat_args_word`] over the
/// camera generator's own region count rather than from
/// `DrawGen::flat_args_offset`, for [`mesh_dispatch_calls`]' reason.
fn flat_dispatch_calls(renderer: &ForwardRenderer, key: u32) -> (Vec<DrawIndirect>, Vec<u32>) {
    let stride = crcbl_shaders::draw_gen::MESH_ARGS_SIZE as u32;
    let buckets = u32::try_from(renderer.bucket_constants.len()).expect("a few buckets");
    let regions = renderer.primary.draws.mode().regions();
    let segments = crcbl_shaders::draw_gen::flat_segments(&renderer.bucket_modes);
    let values: Vec<u32> = if key == crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED {
        vec![0, key]
    } else {
        DEPTH_MODES.to_vec()
    };
    values
        .into_iter()
        .filter(|value| {
            renderer
                .bucket_modes
                .iter()
                .any(|mode| mode & key == *value)
        })
        .map(|value| {
            let segment = crcbl_shaders::draw_gen::flat_segment(key, value)
                .expect("a split every pass makes");
            (
                DrawIndirect {
                    args: renderer.primary.draws.mesh_args(renderer.frame),
                    offset: u64::from(crcbl_shaders::draw_gen::flat_args_word(
                        buckets, regions, 0, segment, 0,
                    )) * 4,
                    draw_count: 1,
                    stride,
                },
                segments[segment as usize].0,
            )
        })
        .unzip()
}

/// The [`DrawIndirect`] the mesh path must record for each bucket, in bucket
/// order.
///
/// Built from the buffer the draw-argument pass writes and the stride the
/// APIs fixed, so a test comparing against it is asserting that the call
/// reads *this frame's* arguments at *this bucket's* offset — the two ways
/// an indirect dispatch goes wrong while still dispatching something.
///
/// **The offsets are multiplied out here rather than asked of
/// [`DrawGen::mesh_args_offset`]**, which is the difference between a
/// comparison and a tautology: an offset function that returned zero for
/// every bucket would agree with itself, and three calls onto one structure
/// is a frame that draws one bucket's geometry three times.
fn mesh_dispatch_calls(renderer: &ForwardRenderer) -> Vec<DrawIndirect> {
    let stride = crcbl_shaders::draw_gen::MESH_ARGS_SIZE as u32;
    // The extents share a buffer with the one draw count per bucket that
    // precedes them, so every offset is that far in. Written out from the
    // bucket count here rather than taken from `DrawGen::mesh_args_offset`,
    // for the reason above: a base of zero is exactly the mistake this
    // comparison exists to catch, and it would agree with itself.
    let counts_bytes = renderer.bucket_constants.len() as u64 * 4;
    (0..renderer.bucket_constants.len())
        .map(|bucket| DrawIndirect {
            args: renderer.primary.draws.mesh_args(renderer.frame),
            offset: counts_bytes + bucket as u64 * u64::from(stride),
            draw_count: 1,
            stride,
        })
        .collect()
}

/// **A device selecting [`GeometryPath::MeshShader`] draws through a mesh
/// pipeline, and records no indirect draw and no index-buffer bind at all.**
///
/// The three halves are one claim. That it dispatched says the path is
/// wired; that it recorded *no* `DrawIndexedIndirect` of either kind says it
/// did not quietly fall through to a tail that draws the same picture; and
/// that it bound no index buffer says the geometry really came out of the
/// cluster records rather than out of the index pool. Until 2026-08 this
/// device degraded and logged that it had, which is exactly the shape —
/// "not implemented" arriving as a passing frame — the three together rule
/// out.
///
/// **The extents are not here to be checked, and that is the point.** They
/// are three words the draw-argument pass writes, so what this can pin is
/// the call reading *this* bucket's structure out of *this* frame's buffer
/// — and the CPU-side half of the x extent, the per-bucket cluster table
/// the host uploaded, which the null backend keeps the bytes of. What the
/// GPU then makes of it needs a GPU: `crcbl-vk`'s
/// `the_mesh_dispatch_extent_is_the_culled_instance_count` reads the
/// arguments back.
#[test]
fn a_mesh_shader_device_draws_through_a_mesh_pipeline() {
    use crcbl_hal::null::Command;

    let recorder = Recorder::new();
    let caps = crcbl_hal::DeviceCaps {
        features: Features::GPU_DRIVEN | Features::MESH_SHADER,
        limits: crcbl_hal::Limits::desktop(),
    };
    let instance = NullInstance::new(caps).with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    assert_eq!(
        instance
            .adapter_caps(adapter.id)
            .expect("the null backend describes its adapter")
            .geometry_path(),
        GeometryPath::MeshShader,
        "a device with mesh shaders selects them, which is the case this is about"
    );
    let device = instance
        .create_device(&DeviceDesc {
            label: None,
            adapter: adapter.id,
            required_features: Features::COMPUTE,
            // Asked for, because a device reports what it enabled: leaving
            // mesh shaders out of the optional set would open a device that
            // selects an indirect path outright and test nothing.
            optional_features: Features::GPU_DRIVEN | Features::MESH_SHADER,
            compatible_surface: None,
        })
        .expect("the null backend always opens");
    assert_eq!(
        device.caps().geometry_path(),
        GeometryPath::MeshShader,
        "and the opened device still selects it"
    );
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    assert_eq!(
        renderer.geometry_path(),
        GeometryPath::MeshShader,
        "the renderer must have *built* the mesh path, not merely been offered it"
    );
    let frame = frame(device.as_ref(), &mut renderer, queue);
    let expected = mesh_dispatch_calls(&renderer);
    // The table is written once at build, into a host-visible buffer the
    // null backend keeps the bytes of — so it is readable whether or not a
    // shader ever ran. It shares that buffer with the four other tables the
    // draw-argument pass reads, so the region has to be cut out at the
    // offset the renderer told the shader about rather than at zero.
    let table_bytes = recorder
        .buffer_bytes(renderer.primary.draws.tables())
        .expect("the table buffer is one of this recorder's buffers");
    let clusters_at = renderer.primary.draws.table_offsets().bucket_clusters_at as usize * 4;
    let clusters: Vec<u32> = table_bytes[clusters_at..]
        .as_chunks::<4>()
        .0
        .iter()
        .take(renderer.bucket_constants.len())
        .map(|word| u32::from_le_bytes(*word))
        .collect();

    let mut dispatched = Vec::new();
    let mut index_binds = 0;
    for command in commands_in_pass(&recorder, "forward") {
        match command {
            Command::DrawMeshTasksIndirect(draw) => dispatched.push(draw),
            Command::DrawMeshTasks { .. } => panic!(
                "the mesh path recorded a CPU-sized dispatch, which is the extent \
                 the instance cull is supposed to have taken over"
            ),
            Command::DrawIndexedIndirectCount(_) | Command::DrawIndexedIndirect(_) => {
                panic!(
                    "the mesh path recorded an indirect draw, which is the silent \
                     fall-through this test exists to rule out"
                )
            }
            Command::BindIndexBuffer { .. } => index_binds += 1,
            _ => {}
        }
    }
    assert_eq!(
        dispatched, expected,
        "one indirect dispatch per bucket, each reading its own argument structure \
         out of this frame's buffer"
    );
    assert_eq!(
        clusters.len(),
        renderer.bucket_constants.len(),
        "one x extent per bucket: {clusters:?}"
    );
    assert!(
        clusters.iter().all(|&count| count > 0),
        "a bucket with no clusters dispatches nothing, whatever the arguments say: \
         {clusters:?}"
    );
    // **The x extents are not all the same number**, which is what makes
    // the table a statement about each bucket's own mesh. Two
    // single-cluster meshes would let a table hard-coded to one cluster
    // pass; the open box is five, one per face.
    assert_eq!(
        clusters[DEMO_OPEN_BOX] as usize,
        crcbl_shaders::mesh::OPEN_BOX_FACES.len(),
        "the open box dispatches one workgroup per face, and that is the only \
         resident whose cluster count is not one: {clusters:?}"
    );
    assert_eq!(
        index_binds, 0,
        "a mesh pipeline has no index buffer; binding one would mean the geometry \
         came from the index pool after all"
    );

    frame.finish(device.as_ref(), renderer);
}

/// **The cull pass is told the camera the frame is drawn with**, and how
/// many array elements to walk.
///
/// Both halves fail silently: a frustum from a different aspect ratio culls
/// geometry that is on screen, and an instance count short of the pool's
/// high-water mark stops testing the instances above a freed slot. Neither
/// is visible in a picture until something disappears from an edge.
#[test]
fn the_cull_pass_gets_this_frame_s_camera_and_every_occupied_slot() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    // The cube first and the pyramid above it, because the second half of
    // this test frees the lower slot and asks what the walk still covers.
    let cube = place_cube(&mut renderer, Mat4::IDENTITY);
    place_demo(
        &mut renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        Mat4::from_translation(Vec3::X),
    );

    let camera = Camera {
        eye: Vec3::new(1.6, 1.2, 2.2),
        ..Camera::default()
    };
    let extent = (256u32, 192u32);
    renderer
        .begin_frame(
            device.as_ref(),
            &camera,
            &DirectionalLight::default(),
            extent,
        )
        .expect("write");

    let aspect = extent.0 as f32 / extent.1 as f32;
    let expected = crate::cull::Frustum::from_view_projection(camera.view_projection(aspect));
    let written = recorder
        .buffer_bytes(renderer.primary.draws.cull_params(renderer.frame))
        .expect("this frame's cull parameters are live");
    assert_eq!(
        &written[..crcbl_shaders::cull::PARAMS_SIZE],
        &crcbl_shaders::cull::Params {
            planes: expected.planes.map(|plane| plane.to_array()),
            instance_count: 2,
            capacity: scene::Capacities::default().instances,
            hidden_view: ViewId::PRIMARY.hidden_bit(),
            ..crcbl_shaders::cull::Params::default()
        }
        .to_bytes()[..],
        "the cull block must carry this frame's own frustum, the pool's whole \
         occupied range, and the visible list's capacity"
    );

    // And the high-water mark is what is written, not the live count: remove
    // the cube and the pyramid above it still has to be tested.
    renderer.remove_instance(cube);
    renderer
        .begin_frame(
            device.as_ref(),
            &camera,
            &DirectionalLight::default(),
            extent,
        )
        .expect("write");
    let written = recorder
        .buffer_bytes(renderer.primary.draws.cull_params(renderer.frame))
        .expect("live");
    assert_eq!(
        u32::from_le_bytes(written[96..100].try_into().expect("four bytes")),
        2,
        "one live instance, two occupied slots — a walk of one would never \
         reach the pyramid"
    );

    renderer.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **Every counter both compute passes add to is zeroed by a pass of its
/// own, before either of them runs.**
///
/// The two shaders only ever increment, so a counter carrying the previous
/// frame's total makes a bucket's argument structure claim more instances
/// than its run holds — which draws whatever the run's stale tail happens to
/// name.
///
/// # This once read the bytes back, and no longer can
///
/// It used to poison every counter with `0xAB` and assert `begin_frame`
/// had written zeroes over them — the poison being the whole test, because
/// the null backend runs no shader and a counter nothing wrote reads as the
/// zero it was created with. The counters are device-local now, so nothing
/// on the host writes them and [`Recorder::buffer_bytes`] holds nothing for
/// them: the zero is a dispatch inside the frame, and a backend that runs no
/// shader cannot observe it at all.
///
/// So the poison moved to where a shader actually runs — `crcbl-vk`'s
/// `draw_gen` end-to-end fills them with a sentinel and reads back the
/// generated arguments — and what is checkable *here* is the schedule: that
/// the frame contains the clearing pass, that it writes exactly those
/// buffers, and that the graph orders the two accumulating passes after it.
/// Each of the counts below goes red if a buffer is dropped from the
/// clearing pass, and the pass list goes red if the pass leaves the frame.
#[test]
fn every_frame_starts_from_zeroed_counters() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    place_cube(&mut renderer, Mat4::IDENTITY);
    let imported = swapchain_image(device.as_ref());
    // Twice round the ring, because a slot cleared only on its first use is
    // exactly the failure this is about.
    for round in 0..FRAMES_IN_FLIGHT * 2 {
        renderer
            .begin_frame(
                device.as_ref(),
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        let pool = crate::TransientPool::new();
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");

        let clear = &compiled.passes()[0];
        assert_eq!(
            clear.label(),
            "clear-counters",
            "round {round}: the zero has to be written before anything adds to it"
        );
        let barriers = &clear.barriers().buffers;
        assert_eq!(
            barriers.len(),
            3,
            "round {round}: the survivor count, the draw arguments, and the buffer \
             holding both the draw counts and the mesh-dispatch arguments, and \
             nothing else: {barriers:?}"
        );
        assert!(
            barriers
                .iter()
                .all(|barrier| barrier.to == ResourceState::ShaderReadWrite),
            "round {round}: every one of them is written by this pass: {barriers:?}"
        );
        // The ones the frame leaves as indirect arguments are the two a
        // driver reads; the survivor count rests in a shader read. That
        // split is what names them without a handle to compare.
        assert_eq!(
            barriers
                .iter()
                .filter(|barrier| barrier.from == ResourceState::IndirectArgument)
                .count(),
            2,
            "round {round}: out of the state a draw read them in: {barriers:?}"
        );

        let after = |label: &str| {
            compiled
                .passes()
                .iter()
                .find(|pass| pass.label() == label)
                .unwrap_or_else(|| panic!("round {round}: no `{label}` pass"))
                .barriers()
                .buffers
                .iter()
                .filter(|barrier| {
                    barrier.from == ResourceState::ShaderReadWrite
                        && barrier.to == ResourceState::ShaderReadWrite
                })
                .count()
        };
        assert_eq!(
            after("cull"),
            1,
            "round {round}: the survivor count reaches the cull pass's atomic behind a \
             barrier on the write that zeroed it"
        );
        assert_eq!(
            after("draw-args"),
            4,
            "round {round}: and so do the draw arguments and the buffer holding the \
             draw counts beside the mesh-dispatch arguments — plus the survivor list, \
             which the cull pass has just written and this pass reads through the same \
             descriptor it scatters the runs into, and `docs/rendering.md`'s \
             hysteresis state, which the clearing pass does *not* zero and which is \
             behind the same kind of barrier for the opposite reason: it is the one \
             buffer here carrying a value out of the previous frame, so what it needs \
             ordering against is that frame rather than this one's clear"
        );
        // **And the prefix sum and the scatter behind barriers of their own**,
        // on every buffer the stage before them wrote. This is what orders
        // them on a device that runs undeclared commands in any order — see
        // `DrawGen::add_passes` — and what three dispatches in one pass
        // silently lacked.
        for label in ["draw-starts", "draw-scatter"] {
            assert_eq!(
                after(label),
                4,
                "round {round}: `{label}` reads what the pass before it wrote, so every \
                 buffer they share is ordered behind a barrier"
            );
        }

        // The compiled graph borrows the renderer's pass bodies, so it has
        // to go before the next frame borrows the renderer again.
        drop(compiled);
    }
    renderer.destroy(device.as_ref());
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A frame with no instances leaves out every generator's cull and
/// scatter passes**, and keeps the clear and the two stages that write each
/// bucket's arguments.
///
/// An empty pass is not a harmless no-op on Metal: the backend opens an
/// encoder for every graph pass and strict validation rejects ending one
/// with no work — see `DrawGen::add_passes`. Each count below goes red if
/// an empty pass comes back, or if a pass a zero-draw frame needs drops out.
#[test]
fn a_frame_with_no_instances_omits_the_empty_draw_generation_passes() {
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    renderer
        .begin_frame(
            device.as_ref(),
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("write");
    let imported = swapchain_image(device.as_ref());
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    let pool = crate::TransientPool::new();
    renderer.add_passes(&mut graph, &pool, target, (64, 48));
    let compiled = graph.compile(&pool).expect("a legal frame");

    let count = |label: &str| {
        compiled
            .passes()
            .iter()
            .filter(|pass| pass.label() == label)
            .count()
    };
    // The camera's generator and one per shadow cascade.
    let generators = 1 + shadow::CASCADES;
    for label in ["clear-counters", "draw-args", "draw-starts"] {
        assert_eq!(
            count(label),
            generators,
            "`{label}` still has work with nothing to draw: the clear erases the \
             previous frame's counts and the argument stages write zero draws"
        );
    }
    for label in ["cull", "draw-scatter"] {
        assert_eq!(
            count(label),
            0,
            "`{label}` has no workgroups to dispatch with no instances"
        );
    }

    drop(compiled);
    renderer.destroy(device.as_ref());
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The graph transitions the generated arguments into
/// [`ResourceState::IndirectArgument`] before the draws read them**, and the
/// runs into a shader read.
///
/// The seam calls this the single most important barrier in a GPU-driven
/// frame and says its absence produces "sometimes nothing draws" — which is
/// exactly the failure a golden image on one driver would not catch. It is
/// asserted on the compiled graph, which is pure and needs no device.
#[test]
fn the_graph_barriers_the_arguments_into_place_before_the_draws() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let mut renderer =
        ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb).expect("built");
    place_cube(&mut renderer, Mat4::IDENTITY);
    renderer
        .begin_frame(
            device.as_ref(),
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("write");

    let imported = swapchain_image(device.as_ref());
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    let pool = crate::TransientPool::new();
    renderer.add_passes(&mut graph, &pool, target, (64, 48));
    let compiled = graph.compile(&pool).expect("a legal frame");

    let passes: Vec<String> = compiled
        .passes()
        .iter()
        .map(|pass| pass.label().to_string())
        .collect();
    // The camera's five compute passes and topic 18's clustering dispatch,
    // then five per shadow cascade, then the depth-only pass they feed and
    // the colour pass that samples it.
    //
    // **The clustering pass is after the camera's clearing dispatch**, and
    // that is the ordering the overflow counter depends on: the clearing
    // pass zeroes the statistics word this one adds to, and both declare
    // the same buffer, so the graph is what puts the barrier between them.
    let mut expected: Vec<String> = Vec::new();
    for cascade in 0..=shadow::CASCADES {
        expected.extend(
            [
                "clear-counters",
                "cull",
                "draw-args",
                "draw-starts",
                "draw-scatter",
            ]
            .into_iter()
            .map(str::to_string),
        );
        if cascade == 0 {
            expected.push("light-cluster".to_string());
        }
    }
    // And the culling-statistics copy **last**, after every pass that adds
    // to the buffer it reads — the cull dispatch, the clustering pass and
    // the amplification stage inside the colour pass.
    expected.extend(
        [
            "shadow",
            "depth-prepass",
            "ssao",
            "ssao-blur",
            // The reconstruction that ends the occlusion chain, between the
            // blur it reads and the pass that binds what it wrote — see
            // [`crate::ssao`]'s header on why the first two run smaller than
            // the frame and this one does not.
            "ssao-upsample",
            "forward",
            // The pyramid the march climbs, between the pass that wrote
            // level 0 and the pass that reads the chain. Two levels at this
            // extent, written out for the reason `crate::bloom`'s chain is
            // in the toggle test below: a table generated from
            // `crate::hiz::levels_for` could not fail.
            "hiz-1",
            "hiz-2",
            "ssr",
            "ssr-blur",
            "tonemap",
            // The resolve `RenderEffects::DEFAULT_STACK` carries, which is
            // CMAA2's three rather than FXAA's one —
            // `each_effect_toggle_removes_exactly_the_passes_it_owns` is
            // where the swap between the two tiers is pinned.
            "cmaa2-edges",
            "cmaa2-shapes",
            "cmaa2-apply",
            "cull-stats-readback",
        ]
        .into_iter()
        .map(str::to_string),
    );
    assert_eq!(
        passes, expected,
        "each cull's five compute passes come first, and in that order"
    );

    // **The depth prepass, not the colour pass**, and that is what says the
    // prepass really is the first thing to draw from the camera's cull: it is
    // where the draw buffers leave the compute pass's writes. The colour pass
    // below then needs none of these, because they are already in the state it
    // wants — which is the assertion after it.
    let prepass = compiled
        .passes()
        .iter()
        .find(|pass| pass.label() == "depth-prepass")
        .expect("the pass list above");
    let into_indirect = prepass
        .barriers()
        .buffers
        .iter()
        .filter(|barrier| barrier.to == ResourceState::IndirectArgument)
        .count();
    assert_eq!(
        into_indirect,
        2,
        "the arguments and the count, out of the compute pass's writes and into \
         the state a draw reads them in: {:?}",
        prepass.barriers().buffers
    );
    assert!(
        prepass.barriers().buffers.iter().any(|barrier| {
            barrier.from == ResourceState::ShaderReadWrite
                && barrier.to == ResourceState::ShaderRead
        }),
        "and the runs, which the vertex stage reads: {:?}",
        prepass.barriers().buffers
    );

    let forward = compiled
        .passes()
        .iter()
        .find(|pass| pass.label() == "forward")
        .expect("the pass list above");
    assert!(
        forward
            .barriers()
            .buffers
            .iter()
            .all(|barrier| barrier.to != ResourceState::IndirectArgument),
        "the prepass draws from the same arguments, so the colour pass finds them \
         already in the state it wants — a barrier here would mean something between \
         the two put them back: {:?}",
        forward.barriers().buffers
    );
    // What the colour pass *does* still have to be given: the froxel grid,
    // which no earlier pass reads.
    assert!(
        forward.barriers().buffers.iter().any(|barrier| {
            barrier.from == ResourceState::ShaderReadWrite
                && barrier.to == ResourceState::ShaderRead
        }),
        "and the froxel grid, which its fragment stage reads: {:?}",
        forward.barriers().buffers
    );

    let draw_args = compiled
        .passes()
        .iter()
        .find(|pass| pass.label() == "draw-args")
        .expect("the pass list above");
    assert!(
        draw_args.barriers().buffers.iter().any(|barrier| {
            barrier.from == ResourceState::ShaderReadWrite
                && barrier.to == ResourceState::ShaderRead
        }),
        "and the visible list is ordered after the cull pass wrote it: {:?}",
        draw_args.barriers().buffers
    );

    // The compiled graph borrows the renderer's pass bodies, so it has to go
    // before the renderer does.
    drop(compiled);
    renderer.destroy(device.as_ref());
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// One more frame than the uniform ring is deep, so at least one lap both
/// reuses a slot and follows a lap that already sampled the atlas.
const SHADOW_LAPS: usize = FRAMES_IN_FLIGHT + 1;

/// **Every frame's first barrier on the shadow atlas names what the previous
/// frame left it in**, and the same for its placeholder.
///
/// # Why this cannot be read off one frame
///
/// The atlas is neither a transient nor a swapchain image. The pool never
/// hands one out and has no description to size it from, and no acquire
/// semaphore sits between one frame's use of it and the next — so
/// [`ForwardRenderer::add_passes`] *declares* it, and the declaration is what
/// makes the transition true.
///
/// What it declares is [`imported_state`], the pool's record of what the
/// last graph to *execute* left the image in, so [`InitialClaim::Tracked`]
/// can only ever find the two agreeing for this one import — deliberately,
/// because a declaration and an audit reading one value cannot drift apart
/// the way a renderer-held copy of it could. The audit still has teeth
/// elsewhere in this frame: `ssao-placeholder` and `probes` declare a
/// constant, and `the_guard_still_catches_an_engine_import_that_lies` is
/// what shows it fires on those.
///
/// So neither mechanism says anything about the barriers on either side of
/// the declaration — whether the frame that ran actually reached the state
/// the ledger now claims, and whether the next frame's first barrier comes
/// out of it — which is what the stream below is for.
///
/// Declaring [`ResourceState::Undefined`] on a frame after the first is the
/// failure this catches. It expands to `srcStageMask = NONE,
/// srcAccessMask = NONE` (`crcbl_vk::conv::state_masks`), so the transition
/// into the depth-only pass's attachment state orders against nothing — while
/// the previous frame's colour pass is still sampling the very same image.
/// Vulkan reports it as `SYNC-HAZARD-WRITE-AFTER-READ` with
/// `read_barriers: 0`; every other backend resolves it however the driver
/// likes.
///
/// # Why the command stream is the observable
///
/// Nothing above the seam can see a wrong declaration: the frame still
/// renders, the golden still matches, and no state is ever read back. So this
/// replays the recorded stream with a tracker, which is the same check a
/// validation layer performs and needs no GPU at all — the shape
/// `crcbl::screenshot`'s
/// `every_readback_barrier_declares_the_state_the_image_is_actually_in` uses.
/// One difference: `Undefined` is **not** waved through after the first
/// touch. It is true for a swapchain image because the acquire's semaphore
/// makes it true, and there is no such semaphore here.
#[test]
fn the_shadow_atlas_enters_each_frame_in_the_state_the_last_one_left_it() {
    use crcbl_hal::null::Command;

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let atlas = renderer.shadow_atlas();
    let placeholder = renderer.shadow_placeholder;
    let mut pool = crate::TransientPool::new();
    let imported = swapchain_image(device);
    let mut recorded = Vec::with_capacity(SHADOW_LAPS);

    for lap in 0..SHADOW_LAPS {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                // **A different sun each lap**, so every lap redraws the
                // atlas: this is a test about the barrier a frame that
                // writes the image declares, and a lap that cached would
                // record no pass and no transition at all. See
                // [`moving_sun`].
                &moving_sun(u32::try_from(lap).expect("a handful of laps")),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("shadow lap"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
        recorded.push(encoder.finish().expect("recording succeeded"));
    }

    // The two images the renderer owns across frames. A transient's state is
    // the pool's business and the fake swapchain image's is the acquire's, so
    // neither belongs in here.
    let mut tracked = [
        (atlas, ResourceState::Undefined),
        (placeholder, ResourceState::Undefined),
    ];
    let mut atlas_writes = 0usize;
    let mut named = 0usize;
    for command in recorder.commands() {
        let Command::Barrier { images, .. } = command else {
            continue;
        };
        for barrier in images {
            let Some((_, state)) = tracked
                .iter_mut()
                .find(|(handle, _)| *handle == barrier.image)
            else {
                continue;
            };
            assert_eq!(
                barrier.from, *state,
                "a barrier declared {:?} -> {:?} on an image the frame before it left in \
                 {:?}. `Undefined` carries no source scope, so a transition declaring it \
                 orders against nothing and the previous frame's sampled read is still in \
                 flight underneath it.",
                barrier.from, barrier.to, *state
            );
            if barrier.image == atlas && barrier.to == ResourceState::DepthStencilWrite {
                atlas_writes += 1;
            }
            *state = barrier.to;
            named += 1;
        }
    }

    // Both halves of the loop above are silent on an empty stream, so the
    // shape it walked is asserted rather than assumed: one transition into
    // the depth-only pass's attachment state per lap, the last one included.
    assert_eq!(
        atlas_writes, SHADOW_LAPS,
        "{named} barrier(s) named the atlas or its placeholder across {SHADOW_LAPS} laps, \
         {atlas_writes} of them taking the atlas into DepthStencilWrite — every lap moved \
         the sun, so every lap redraws the atlas, and anything else means the loop above \
         asserted on a stream that does not contain the transition it is about"
    );
    let (_, ended) = tracked[0];
    assert_eq!(
        ended,
        ResourceState::ShaderRead,
        "the import promises to hand the atlas back in the state the next frame declares"
    );

    renderer.destroy(device);
    for commands in recorded {
        device.destroy_command_buffer(commands);
    }
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// A renderer with a shadowed spot beside the sun's cascades and a caster
/// for both to draw, which is the smallest scene the atlas cache has
/// anything to say about: without a light tile the only maps are the
/// cascades, and without a caster every tile is a clear.
fn shadow_cache_scene(
    device: &dyn Device,
    queue: QueueHandle,
) -> (ForwardRenderer, InstanceHandle) {
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    // Pinned, on `set_shadow_cadence`'s own terms: the console's two limits
    // are process-global and `the_console_moves_both_limits` holds them at
    // a four-frame hold and three faces a frame for the length of its
    // check. A cache test reading the console inside that window reports
    // "did not settle" — seen in the wild on 2026-09-04, and reproduced by
    // holding both limits at those values inside the arm's own process,
    // which the pin makes harmless.
    renderer.set_shadow_cadence(Some(shadow::Cadence::EVERY_FRAME));
    let cube = place_cube(&mut renderer, Mat4::IDENTITY);
    renderer.set_lights(&[shadowable_spot(-1.0)]);
    (renderer, cube)
}

/// Draws one frame and answers whether it drew the shadow atlas, **read two
/// ways that have to agree**.
///
/// [`ForwardRenderer::shadow_atlas_cached`] is the renderer's own claim and
/// the recorded stream is what the device was actually told; either on its
/// own would be satisfied by a renderer that reported one thing and did the
/// other, which is precisely the failure a cache has. `seen` is the cursor
/// into the cumulative recorder, so each call reads its own frame.
fn drew_the_atlas(
    recorder: &Recorder,
    seen: &mut usize,
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
    camera: &Camera,
    sun: &DirectionalLight,
) -> bool {
    let drawn = frame_seen_from(device, renderer, queue, camera, sun);
    let claimed = renderer.shadow_atlas_cached();
    let commands = recorder.commands();
    let opened = commands[*seen..].iter().any(|command| {
        command
            .opens_pass()
            .is_some_and(|(_, label)| label == Some("shadow"))
    });
    *seen = commands.len();
    drawn.release(device);
    assert_eq!(
        opened,
        !claimed,
        "the renderer reports cached = {claimed} and its frame {} a pass labelled `shadow`",
        if opened { "opened" } else { "opened no" }
    );
    opened
}

#[test]
fn shadow_preparation_retains_empty_scratch_after_redraw_and_cached_frames() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let camera = Camera::default();
    let sun = DirectionalLight::default();
    let mut seen = 0;
    assert!(drew_the_atlas(
        &recorder,
        &mut seen,
        device,
        &mut renderer,
        queue,
        &camera,
        &sun
    ));
    let capacity = (
        renderer.shadow_prepare_views.capacity(),
        renderer.shadow_prepare_culls.capacity(),
    );
    assert!(capacity.0 >= SHADOW_VIEWS && capacity.1 >= SHADOW_CULLS);
    assert!(renderer.shadow_prepare_views.is_empty());
    assert!(renderer.shadow_prepare_culls.is_empty());
    for _ in 0..FRAMES_IN_FLIGHT {
        assert!(!drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ));
        assert!(renderer.shadow_prepare_views.is_empty());
        assert!(renderer.shadow_prepare_culls.is_empty());
        assert_eq!(
            (
                renderer.shadow_prepare_views.capacity(),
                renderer.shadow_prepare_culls.capacity()
            ),
            capacity
        );
    }
    for (step, view) in [0, 1, shadow_view(0, 0)].into_iter().enumerate() {
        // The spot moves for its own view and the camera for the cascades',
        // which are fitted to it: a moved spot alone is no input of theirs.
        renderer.set_lights(&[shadowable_spot(-2.0 - step as f32)]);
        let camera = Camera {
            eye: camera.eye + Vec3::X * 0.1 * (step + 1) as f32,
            ..camera
        };
        let slot = (renderer.frame + 1) % FRAMES_IN_FLIGHT;
        let short = device
            .create_buffer(&BufferDesc {
                label: Some("refused shadow scratch test upload"),
                size: std::mem::size_of::<f32>() as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            })
            .unwrap();
        let original = std::mem::replace(&mut renderer.shadow_uniforms[slot][view], short);
        let before = recorder.buffer_bytes(short).unwrap();
        let result = renderer.begin_frame(device, &camera, &sun, TEST_EXTENT);
        renderer.shadow_uniforms[slot][view] = original;
        assert!(
            matches!(result, Err(HalError::InvalidDescriptor(ref cause)) if cause.contains("exceeds")),
            "observe a refused shadow uniform: {result:?}"
        );
        assert_eq!(recorder.buffer_bytes(short).unwrap(), before);
        assert!(
            !recorder.events().iter().any(
                |event| matches!(event, Event::BufferWritten { buffer, .. } if *buffer == short)
            )
        );
        assert!(renderer.shadow_prepare_views.is_empty());
        assert!(renderer.shadow_prepare_culls.is_empty());
        assert_eq!(
            (
                renderer.shadow_prepare_views.capacity(),
                renderer.shadow_prepare_culls.capacity()
            ),
            capacity
        );
        let refused_inputs = renderer.shadow_group_inputs.clone();
        device.destroy_buffer(short);
        recorder.assert_valid();
        assert!(drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ));
        assert_eq!(renderer.shadow_group_inputs, refused_inputs);
        assert!(renderer.shadow_prepare_views.is_empty());
        assert!(renderer.shadow_prepare_culls.is_empty());
        assert_eq!(
            (
                renderer.shadow_prepare_views.capacity(),
                renderer.shadow_prepare_culls.capacity()
            ),
            capacity
        );
        assert!(!drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ));
    }
    renderer.destroy(device);
    recorder.assert_valid();
    assert_eq!(recorder.total_live_objects(), 0);
}

/// **A frame over a scene nothing moved in does not draw the shadow atlas
/// again**, and what it saves is the whole of the atlas's work.
///
/// Topic 45's static-caching rung, and the observable it
/// otherwise has none for: the map a cached frame samples is byte for byte
/// the map the frame before it sampled, so no golden image and no readback
/// can tell the two frames apart. The recorded command stream can — and the
/// dispatch count is the half that says the *culls* went with the pass,
/// rather than the frame still paying for the draws it decided not to
/// record.
#[test]
fn a_frame_over_a_still_scene_does_not_draw_the_shadow_atlas_again() {
    use crcbl_hal::null::Command;

    // The blur count is a process-global console variable, and the frame's
    // draw count below includes the full-screen triangle each blur records
    // — so a concurrent test holding `r_ssao_blur_passes` at two would move
    // it under this one. Held rather than merely read, which is the
    // convention that variable's own test set.
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let camera = Camera::default();
    let sun = DirectionalLight::default();

    let mut seen = 0usize;
    let dispatches = |recorder: &Recorder, from: usize| {
        recorder.commands()[from..]
            .iter()
            .filter(|command| matches!(command, Command::Dispatch { .. }))
            .count()
    };

    let at = seen;
    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "the first frame of all has to draw the atlas: nothing has put anything in it"
    );
    let first = dispatches(&recorder, at);
    let drawing_draws = renderer.counters().draws;
    let buckets = renderer.bucket_constants.len() as u64;
    assert!(
        renderer.shadow_lights().base_of(0).is_some(),
        "the spot must hold a run for the count below to include a light slot's cull"
    );
    // The camera's own draw generation and topic 18's clustering dispatch,
    // plus a generation per cascade and one for the spot's slot.
    assert_eq!(
        first,
        DrawGen::DISPATCHES as usize * (2 + shadow::CASCADES) + 1 + RESOLVE_DISPATCHES,
        "the drawing frame did not record the culls this test is about skipping"
    );

    for round in 0..3 {
        let at = seen;
        assert!(
            !drew_the_atlas(
                &recorder,
                &mut seen,
                device,
                &mut renderer,
                queue,
                &camera,
                &sun
            ),
            "round {round} redrew an atlas nothing had changed"
        );
        assert_eq!(
            dispatches(&recorder, at),
            DrawGen::DISPATCHES as usize + 1 + RESOLVE_DISPATCHES,
            "round {round} kept a shadow cull it had no pass to feed"
        );
        assert_eq!(
            drawing_draws - renderer.counters().draws,
            (shadow::CASCADES + 1) as u64 * buckets,
            "round {round}: the frame's own draw count did not lose exactly the atlas's \
             calls — one per bucket per cascade, and one per bucket for the spot's tile"
        );
    }

    renderer.destroy(device);
    recorder.assert_valid();
}

/// A cadence that holds every map one rung down for a frame, with the whole
/// atlas's worth of tiles to spend.
///
/// Pinned through [`ForwardRenderer::set_shadow_cadence`] rather than set on
/// the console: [`shadow::r_shadow_cadence`] is process-global and the
/// shadow pass is in every frame's pass list, so a test that moved it would
/// change the frame every other test in this module draws.
const HOLD_TWO: shadow::Cadence = shadow::Cadence {
    hold: 2,
    faces: shadow::TILES,
};

/// How the shadow pass loaded its depth attachment, over the commands from
/// `from` on, and [`None`] where the frame recorded no such pass.
///
/// **The observable the tile clear otherwise has none for.** A frame that
/// kept a tile and a frame that redrew every one of them sample maps that
/// may be identical, so nothing in the picture separates them; this is the
/// declaration that says which the device was told.
fn shadow_pass_depth_load(recorder: &Recorder, from: usize) -> Option<LoadOp> {
    use crcbl_hal::null::Command;

    recorder.commands()[from..].iter().find_map(|command| {
        let Command::BeginRenderPass {
            label,
            depth_stencil_attachment,
            ..
        } = command
        else {
            return None;
        };
        if label.as_deref() != Some("shadow") {
            return None;
        }
        depth_stencil_attachment
            .as_ref()
            .map(|attachment| attachment.depth_load)
    })
}

/// Direct draws recorded inside the shadow pass, over the commands from
/// `from` on — which is one per tile the pass reset itself, the atlas's
/// geometry being drawn indirectly.
fn tile_clears_in_the_shadow_pass(recorder: &Recorder, from: usize) -> usize {
    use crcbl_hal::null::Command;

    let mut inside = false;
    let mut clears = 0;
    for command in &recorder.commands()[from..] {
        if let Some((_, label)) = command.opens_pass() {
            inside = label == Some("shadow");
            continue;
        }
        if matches!(command, Command::EndRenderPass | Command::EndComputePass) {
            inside = false;
            continue;
        }
        if inside && matches!(command, Command::Draw { .. }) {
            clears += 1;
        }
    }
    clears
}

/// **The far cascade is redrawn every second frame and the near one every
/// frame**, on a scene where the eye moves and so every map is out of date.
///
/// Topic 45's cadence rung, and the observable it otherwise
/// has none for: a held map draws a shadow one frame behind its caster,
/// which is a plausible picture and one a golden accepts.
///
/// The eye moves by a fraction of a cascade's own reach, so no frame is a
/// reset — that is asserted rather than assumed, because a reset would make
/// every frame redraw everything and this test would pass by having
/// switched the cadence off.
#[test]
fn the_far_cascade_is_held_on_the_frames_between_its_turns() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let sun = DirectionalLight::default();
    renderer.set_shadow_cadence(Some(HOLD_TWO));

    const FRAMES: usize = 8;
    let mut near = 0;
    let mut far = 0;
    for step in 0..FRAMES {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of frames, and the step is what is wanted"
        )]
        let camera = Camera {
            eye: Camera::default().eye + Vec3::X * 0.05 * step as f32,
            ..Camera::default()
        };
        let drawn = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
        assert_eq!(
            renderer.shadow_cadence_reset(),
            step == 0,
            "frame {step}: only the first frame has an atlas to lay out, and a reset \
             after it would redraw everything and leave nothing for the cadence to hold"
        );
        near += usize::from(renderer.shadow_cascade_redrawn(0));
        far += usize::from(renderer.shadow_cascade_redrawn(1));
        drawn.release(device);
    }
    assert_eq!(
        near, FRAMES,
        "the near cascade is fitted to the eye and is on the top rung: every frame"
    );
    assert_eq!(
        far,
        FRAMES / 2,
        "the far cascade is one rung down, so every second frame"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A frame that keeps a tile loads the attachment and resets the tiles it
/// redraws itself**, and a frame that keeps none clears it — which is what
/// shipped.
///
/// The half of the cadence a redraw count cannot see: holding a tile is only
/// worth anything if the tile survives, and the one clear this seam has
/// covers the whole image. A frame that loaded and reset nothing would draw
/// into tiles still holding the last frame's depths, and under reversed-Z a
/// caster that moved away would go on occluding.
#[test]
fn a_frame_that_keeps_a_tile_loads_the_attachment_and_resets_the_rest() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let sun = DirectionalLight::default();

    // The first frame lays the atlas out, so it clears and redraws
    // everything whatever the console says.
    let first = frame_seen_from(device, &mut renderer, queue, &Camera::default(), &sun);
    first.release(device);
    assert_eq!(
        shadow_pass_depth_load(&recorder, 0),
        Some(LoadOp::Clear),
        "the frame that lays the atlas out has nothing to keep"
    );
    assert_eq!(
        tile_clears_in_the_shadow_pass(&recorder, 0),
        0,
        "and so resets no tile of its own"
    );

    renderer.set_shadow_cadence(Some(HOLD_TWO));
    let mut seen = recorder.commands().len();
    let mut loaded = 0;
    for step in 1..4 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of frames, and the step is what is wanted"
        )]
        let camera = Camera {
            eye: Camera::default().eye + Vec3::X * 0.05 * step as f32,
            ..Camera::default()
        };
        let drawn = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
        let load = shadow_pass_depth_load(&recorder, seen).expect("a shadow pass");
        let clears = tile_clears_in_the_shadow_pass(&recorder, seen);
        let faces = renderer.shadow_faces_redrawn() as usize;
        if load == LoadOp::Load {
            loaded += 1;
            assert_eq!(
                clears, faces,
                "frame {step} loaded the attachment and reset {clears} of the {faces} \
                 tiles it redrew"
            );
            assert!(
                faces < shadow::TILES,
                "frame {step} loaded an attachment while redrawing every tile"
            );
        } else {
            assert_eq!(
                clears, 0,
                "frame {step} cleared the attachment and reset {clears} tiles again"
            );
        }
        seen = recorder.commands().len();
        drawn.release(device);
    }
    assert!(
        loaded > 0,
        "no frame kept a tile, so nothing here is about the load path"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// A point light costs the budget every face it draws, not one.
///
/// **The half of the budget its name is about.** `shadow_faces_redrawn` is
/// a sum over the groups a frame redrew of the maps each of them owns, and
/// a point light owns [`shadow::POINT_FACES`] of them. Every other check
/// here is built on the sun and a spot, which own one map each — so a face
/// count that answered `1` for every group would satisfy all of them, and
/// did: collapsing it passed the whole of `crcbl-render` and the mesh e2e
/// suite. This is what binds on the difference.
#[test]
fn a_point_light_costs_the_budget_every_face_it_draws() {
    let _blurs = ssao_blur_switch();
    let (_recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let _cube = place_cube(&mut renderer, Mat4::IDENTITY);
    renderer.set_lights(&[shadowable_point(-1.0)]);
    let sun = DirectionalLight::default();

    // Every group is forced on the first frame — the image has held none of
    // them — so this counts what a full redraw actually costs.
    renderer.set_shadow_cadence(Some(shadow::Cadence::EVERY_FRAME));
    let first = frame_seen_from(device, &mut renderer, queue, &Camera::default(), &sun);
    first.release(device);
    let point_faces = u32::try_from(shadow::POINT_FACES).expect("a handful of faces");
    assert!(
        renderer.shadow_lights().base_of(0).is_some(),
        "the point must hold a run of tiles, or there is no multi-face group to count"
    );
    assert!(
        renderer.shadow_faces_redrawn() >= point_faces,
        "a frame that redrew a point light's whole cube reported {} faces, fewer than the \
         {point_faces} it owns — so the budget is counting groups rather than the maps they \
         draw, and a cube would slip past a budget of one",
        renderer.shadow_faces_redrawn()
    );
}

/// **A frame never redraws more tiles than the budget allows**, and every
/// map still gets its turn.
///
/// The starvation half is what makes this more than an inequality: a
/// schedule that spent the budget on the same maps every frame would satisfy
/// the bound and never draw the rest at all.
#[test]
fn the_face_budget_bounds_a_frame_and_starves_no_map() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let sun = DirectionalLight::default();

    let first = frame_seen_from(device, &mut renderer, queue, &Camera::default(), &sun);
    first.release(device);
    assert!(
        renderer.shadow_lights().base_of(0).is_some(),
        "the spot must hold a run, or the budget has only the cascades to bind on"
    );

    // One tile a frame: the two cascades and the spot's map cannot all fit,
    // so something is held on every frame of the run below.
    const BUDGET: u32 = 1;
    renderer.set_shadow_cadence(Some(shadow::Cadence {
        hold: 1,
        faces: BUDGET as usize,
    }));
    const FRAMES: usize = 12;
    let mut drew = [0usize; 3];
    for step in 1..=FRAMES {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of frames, and the step is what is wanted"
        )]
        let camera = Camera {
            eye: Camera::default().eye + Vec3::X * 0.02 * step as f32,
            ..Camera::default()
        };
        // The spot drifts too: its map is not fitted to the camera, so a
        // moving eye alone leaves it up to date and asking for nothing.
        #[expect(
            clippy::cast_precision_loss,
            reason = "a handful of frames, and the step is what is wanted"
        )]
        renderer.set_lights(&[shadowable_spot(-1.0 + 0.01 * step as f32)]);
        let drawn = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
        assert!(
            renderer.shadow_faces_redrawn() <= BUDGET,
            "frame {step} redrew {} tiles against a budget of {BUDGET}",
            renderer.shadow_faces_redrawn()
        );
        drew[0] += usize::from(renderer.shadow_cascade_redrawn(0));
        drew[1] += usize::from(renderer.shadow_cascade_redrawn(1));
        drew[2] += usize::from(renderer.shadow_slot_redrawn(0));
        drawn.release(device);
    }
    for (map, count) in drew.iter().enumerate() {
        assert!(
            *count > 0,
            "map {map} was never redrawn in {FRAMES} frames under a budget of \
             {BUDGET}: {drew:?}"
        );
    }

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A light that jumps further than its own radius resets the cadence**,
/// and one that drifts inside it does not.
///
/// Topic 45's "a moving light or camera cut resets it",
/// made precise: a map whose centre has moved past the map's own reach is
/// not a frame out of date, it is about somewhere else — so it is redrawn on
/// the frame that notices rather than when its turn comes round. Both arms,
/// because a reset that fired on every move would be the cadence switched
/// off.
#[test]
fn a_light_that_jumps_past_its_own_radius_resets_the_cadence() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let sun = DirectionalLight::default();
    let camera = Camera::default();
    // The coarsest hold there is, so a redraw of the spot's map on the
    // frames below is the reset and not its turn.
    renderer.set_shadow_cadence(Some(shadow::Cadence {
        hold: 8,
        faces: shadow::TILES,
    }));

    let mut settle = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    settle.release(device);
    for _ in 0..2 {
        settle = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
        settle.release(device);
    }
    assert!(
        !renderer.shadow_cadence_reset(),
        "the scene has settled, so nothing is about somewhere else"
    );

    // A drift well inside the light's own radius: out of date, not moved.
    renderer.set_lights(&[shadowable_spot(-1.0 + 0.5)]);
    let drifted = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    drifted.release(device);
    assert!(
        !renderer.shadow_cadence_reset(),
        "a light that moved a sixteenth of its radius is a map a frame out of date"
    );

    // And a jump past it. `shadowable_spot`'s radius is what the reach is
    // taken from, so this is a light standing where its own map says
    // nothing.
    renderer.set_lights(&[shadowable_spot(-1.0 + 40.0)]);
    let jumped = frame_seen_from(device, &mut renderer, queue, &camera, &sun);
    jumped.release(device);
    assert!(
        renderer.shadow_cadence_reset(),
        "a light that jumped five times its own radius must not hold its map"
    );
    assert!(
        renderer.shadow_slot_redrawn(0),
        "and the reset is only a reset if the map is actually redrawn"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A console knob about *sampling* the atlas does not redraw it.**
///
/// `r_shadow_filter` and `r_shadow_split` decide how the colour pass reads
/// a map, and `r_shadow_bias` and `r_shadow_normal_offset` how far from a
/// receiver it reads — and not one byte of what the depth pass writes into
/// it is any of theirs. Yet the
/// shadow views' blocks are the frame's block spread, and the cache record
/// is those blocks' bytes — so until the views zeroed the row, a person
/// typing `r_shadow_filter box` redrew every map in the atlas for nothing,
/// and in this crate's own test process the filter tests moving that cell
/// redrew the atlas under `each_thing_the_atlas_is_drawn_from_redraws_it`
/// once in every five or six workspace runs on 2026-09-04. Holding the lock
/// here is what makes the move below the only one in flight.
#[test]
fn a_moved_shadow_filter_leaves_a_still_atlas_alone() {
    let switch = shadow_filter_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, _) = shadow_cache_scene(device, queue);
    let camera = Camera::default();
    let sun = DirectionalLight::default();
    let mut seen = 0usize;
    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "the first frame of all draws the atlas"
    );
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "a still second frame has to hold it, or the move below proves nothing"
    );

    switch.filter(shadow::Filter::Box);
    switch.seam(0.5);
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "`r_shadow_filter` and `r_shadow_split` moved and the atlas was drawn again: a \
         sampling knob reached the record of what the maps were drawn from"
    );

    // The bias pair sits in a different row of the same block, and the
    // second row it reaches is `Cascades::params`, which is rebuilt every
    // frame — so this is the arm that says the *whole* row is kept out of
    // the record rather than the one lane the filter is in.
    switch.bias(8.0);
    switch.offset(8.0);
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "`r_shadow_bias` and `r_shadow_normal_offset` moved and the atlas was drawn again: \
         the bias row reached the record of what the maps were drawn from"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **Every input the atlas is drawn from redraws it**, one at a time.
///
/// The half that stops "cached everything, for ever" from passing every
/// assertion above. Each arm moves exactly one thing and asserts the next
/// frame draws again — and then holds still and asserts it stops, so an arm
/// cannot pass by having broken the cache outright.
///
/// The camera is in here because it is not obvious: a shadow map is drawn
/// from a light, not from the eye. But a cascade is fitted to the camera's
/// own frustum, and every shadow cull selects a DAG's detail at the camera's
/// pixels — `SHADOW_LOD_BIAS` — so a moved eye is a different cascade, and a
/// different light map wherever a DAG is in the light's cull.
/// `shadow_reach`'s tests are the other half: what a moved eye or a moved
/// caster must *not* redraw.
///
/// `settles` is how many still frames it takes to go quiet again, and it is
/// two for exactly one arm: `InstancePool`'s carry-forward puts a moved
/// instance's `previous_transform` back at rest on the frame *after* the
/// move, and that is a write, which is a change this record cannot tell
/// from any other. See `InstancePool::take_written`, which says so.
#[test]
fn each_thing_the_atlas_is_drawn_from_redraws_it() {
    let camera = Camera::default();
    let sun = DirectionalLight::default();
    let moved_camera = Camera {
        eye: camera.eye + Vec3::X * 4.0,
        ..camera
    };
    type Change = fn(&mut ForwardRenderer, InstanceHandle);
    let arms: [(&str, Change, &Camera, &DirectionalLight, usize); 4] = [
        (
            "a caster moved",
            |renderer, cube| {
                renderer.set_instance(
                    cube,
                    &InstanceDesc {
                        mesh: DEMO_CUBE,
                        material: DEMO_UNTINTED,
                        transform: Mat4::from_translation(Vec3::X),
                    },
                );
            },
            &camera,
            &sun,
            2,
        ),
        (
            "a caster removed",
            |renderer, cube| renderer.remove_instance(cube),
            &camera,
            &sun,
            1,
        ),
        (
            "the light moved",
            |renderer, _| renderer.set_lights(&[shadowable_spot(1.5)]),
            &camera,
            &sun,
            1,
        ),
        ("the camera moved", |_, _| {}, &moved_camera, &sun, 1),
    ];

    for (what, change, camera, sun, settles) in arms {
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let (mut renderer, cube) = shadow_cache_scene(device, queue);
        let mut seen = 0usize;
        // Two frames, so the atlas is drawn and then held: the arm's own
        // assertion is about a frame that would otherwise have cached.
        for round in 0..2 {
            let drew = drew_the_atlas(
                &recorder,
                &mut seen,
                device,
                &mut renderer,
                queue,
                &Camera::default(),
                &DirectionalLight::default(),
            );
            assert_eq!(
                drew,
                round == 0,
                "{what}: the still frames before the change did not settle"
            );
        }

        change(&mut renderer, cube);
        assert!(
            drew_the_atlas(
                &recorder,
                &mut seen,
                device,
                &mut renderer,
                queue,
                camera,
                sun
            ),
            "{what} and the atlas was not drawn again"
        );
        // And it goes quiet again in exactly `settles` frames, so the arm
        // cannot pass by having broken the cache rather than by having
        // invalidated it — and a change that started redrawing for ever
        // fails here rather than going unnoticed.
        for round in 0..settles {
            assert_eq!(
                drew_the_atlas(
                    &recorder,
                    &mut seen,
                    device,
                    &mut renderer,
                    queue,
                    camera,
                    sun
                ),
                round + 1 < settles,
                "{what}: the still frames after the change did not settle in {settles}"
            );
        }

        renderer.destroy(device);
        recorder.assert_valid();
    }
}

/// **A frame skinning an object with no box always redraws the atlas**,
/// and that is a limit written down rather than a gap.
///
/// A skinned caster's vertices are produced by a compute dispatch into the
/// pool, so there is nothing on the host to compare: the palette a caller
/// hands over is not the geometry, and the geometry is never read back. The
/// honest answer is to redraw, and the dishonest one is a map of a pose the
/// character has left. Without [`SkinnedInstanceDesc::bounds`] nothing says
/// which maps the pose is in, so it is every one — see `shadow_reach`'s
/// skinned tests for an object that has a box.
#[test]
fn a_frame_skinning_an_unboxed_object_never_caches_the_atlas() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    // Pinned, on `shadow_cache_scene`'s terms: a console hold would make a
    // lap cache for a reason that is not the one asked about.
    fixture
        .renderer
        .set_shadow_cadence(Some(shadow::Cadence::EVERY_FRAME));
    fixture.renderer.set_lights(&[shadowable_spot(-1.0)]);
    fixture
        .renderer
        .add_skinned_instance(&SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
            bounds: None,
        })
        .expect("room for one object");
    let imported = swapchain_image_at(device, TEST_EXTENT);
    let mut pool = crate::TransientPool::new();

    // The same palette and the same plan every lap, so nothing a host-side
    // comparison could see has moved.
    for lap in 0..3 {
        fixture.begin(device);
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        fixture.renderer.add_skinned_passes(
            &mut graph,
            &pool,
            target,
            TEST_EXTENT,
            &fixture.skinning,
        );
        let compiled = graph.compile(&pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("skinned lap"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
        device.destroy_command_buffer(encoder.finish().expect("recording succeeded"));
        assert!(
            !fixture.renderer.shadow_atlas_cached(),
            "lap {lap} held a shadow map of a pose no host-side comparison can vouch for"
        );
        assert!(
            fixture.renderer.shadow_lights().base_of(0).is_some(),
            "the spot must hold a slot for its group to be asked about"
        );
        assert_eq!(
            [
                fixture.renderer.shadow_cascade_redrawn(0),
                fixture.renderer.shadow_cascade_redrawn(1),
                fixture.renderer.shadow_slot_redrawn(0),
            ],
            [true; 3],
            "lap {lap}: an object with no box held a group its pose could be in"
        );
    }

    fixture.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **Switching the shadows off clears the atlas once, and then holds the
/// clear**, which is the same cache answering a frame that draws nothing.
///
/// The switched-off frame is not itself a cached frame: the pass has to run
/// to write the reversed-Z clear that makes every comparison come back lit,
/// and the image holds the last drawn maps until it does. What *is* cached
/// is every frame after it, and the record for a switched-off frame is
/// deliberately blind to the camera and the casters, because nothing about
/// them reaches an atlas nothing draws into.
#[test]
fn switching_the_shadows_off_clears_the_atlas_once_and_then_holds_it() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let (mut renderer, cube) = shadow_cache_scene(device, queue);
    let camera = Camera::default();
    let sun = DirectionalLight::default();
    let mut seen = 0usize;

    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "the first frame draws the maps"
    );
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(RenderEffects::SHADOWS, Some(false)),
        ..EffectRequest::default()
    });
    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "the frame that switched the shadows off has to run the pass that clears the maps \
         out of the image"
    );
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "a second switched-off frame cleared an atlas that was already clear"
    );
    // And nothing about the scene reaches a frame that draws no map: the
    // caster moves and the atlas is still the clear it was.
    renderer.set_instance(
        cube,
        &InstanceDesc {
            mesh: DEMO_CUBE,
            material: DEMO_UNTINTED,
            transform: Mat4::from_translation(Vec3::X),
        },
    );
    assert!(
        !drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "a caster moved with the shadows off, and the frame cleared the atlas over again"
    );

    renderer.set_effect_request(EffectRequest::default());
    assert!(
        drew_the_atlas(
            &recorder,
            &mut seen,
            device,
            &mut renderer,
            queue,
            &camera,
            &sun
        ),
        "switching the shadows back on has to draw the maps the clear replaced"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A frame the graph refuses leaves the shadow atlas where it was.**
///
/// [`RenderGraph::compile`] returns a [`Result`], so a frame can be
/// described in full and then thrown away, and
/// [`CompiledGraph::execute`](crate::CompiledGraph::execute) — the only
/// thing that writes the pool's ledger — never runs. That is the case a
/// renderer-held `ResourceState`, stepped forward while the passes were
/// declared, gets wrong: it would already say [`ResourceState::ShaderRead`]
/// for an image no barrier has touched, and [`InitialClaim::Tracked`] cannot
/// object, because with nothing recorded there is nothing to contradict. The
/// guard would be silent on precisely the drift it exists to find, which is
/// why [`imported_state`] reads the ledger instead of a second copy of it.
///
/// The observable is the first barrier the *next* frame records on the
/// atlas. `Undefined -> DepthStencilWrite` is the transition an image
/// nothing has written needs; `ShaderRead -> DepthStencilWrite` names an old
/// layout the image was never in, which is a layout mismatch on every
/// backend and a discarded image on some.
#[test]
fn a_refused_frame_leaves_the_shadow_atlas_where_it_was() {
    use crcbl_hal::null::Command;

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let atlas = renderer.shadow_atlas();
    let placeholder = renderer.shadow_placeholder;
    let mut pool = crate::TransientPool::new();
    let imported = swapchain_image(device);

    // The refused frame: every pass a real frame declares, and beside them
    // one transient nothing reads or writes. `compile` answers
    // `UnusedTransient` and the whole description — the shadow atlas's
    // import included — is dropped without a command being recorded.
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("write");
    {
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        graph.create_image("orphan", crate::targets::scene_color((64, 48)));
        let refused = graph
            .compile(&pool)
            .expect_err("a transient no pass declares");
        assert!(
            matches!(refused, crate::GraphError::UnusedTransient { .. }),
            "the frame has to be refused for the reason this test is about — a graph that \
             compiled would go on to execute and the ledger would be written after all: \
             {refused:?}"
        );
    }
    assert_eq!(
        pool.imported_image_use(atlas),
        None,
        "nothing executed, so the ledger has nothing to say about the atlas — this is the \
         emptiness `InitialClaim::Tracked` cannot check against"
    );

    // And the frame after it, which does run.
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("write");
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    renderer.add_passes(&mut graph, &pool, target, (64, 48));
    let compiled = graph.compile(&pool).expect("a legal frame");
    let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
        label: Some("frame after a refusal"),
        queue,
    });
    compiled
        .execute(device, &mut pool, encoder.as_mut(), None)
        .expect("the graph executed");
    let commands = encoder.finish().expect("recording succeeded");

    // The first barrier each of the two images gets. Only the refused frame
    // ran before this one and it recorded nothing, so these are the frame's
    // opening transitions.
    let mut opened: Vec<(crcbl_hal::ImageHandle, ResourceState, ResourceState)> = Vec::new();
    for command in recorder.commands() {
        let Command::Barrier { images, .. } = command else {
            continue;
        };
        for barrier in images {
            if barrier.image != atlas && barrier.image != placeholder {
                continue;
            }
            if opened.iter().any(|(image, _, _)| *image == barrier.image) {
                continue;
            }
            opened.push((barrier.image, barrier.from, barrier.to));
        }
    }
    for (image, from, to) in &opened {
        assert_eq!(
            *from,
            ResourceState::Undefined,
            "a barrier declared {from:?} -> {to:?} on an image the refused frame never gave a \
             layout to. The declaration is what makes the transition true, so one that has \
             moved on without an executed frame behind it names a source scope and an old \
             layout the image was never in — and the ledger is empty, so nothing refuses it \
             either. Image {image:?}"
        );
    }
    // The loop above is silent on an empty list and on a short one, and a
    // wrong declaration shortens it: an image declared in the state it is
    // wanted in needs no transition, so it drops out of the stream
    // altogether rather than appearing with the wrong source.
    assert_eq!(
        opened.len(),
        2,
        "the atlas and its placeholder are both imported every frame and both are wanted in a \
         state they are not in, so both have to be barriered: {opened:?}"
    );
    assert!(
        opened
            .iter()
            .any(|(image, _, to)| *image == atlas && *to == ResourceState::DepthStencilWrite),
        "and the atlas's is the shadow pass taking it as a depth attachment: {opened:?}"
    );

    renderer.destroy(device);
    device.destroy_command_buffer(commands);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The import audit still refuses an engine site whose declaration is
/// wrong**, now that the shadow atlas's is read out of the same ledger it is
/// checked against.
///
/// That pair is deliberately circular and this test is what keeps it from
/// swallowing the guard whole: `shadow-atlas` and `shadow-placeholder` say
/// what [`imported_state`] just read, so [`InitialClaim::Tracked`] can only
/// ever find them agreeing — their safety comes from there being one answer
/// rather than from the check. Every *other* import in the frame declares a
/// constant, and `ssao-placeholder` is the one this drives a ledger entry
/// away from: uploaded into [`ResourceState::ShaderRead`] at build and
/// declared so on every frame, so a graph that leaves it somewhere else is a
/// declaration the next `compile` has to refuse.
#[test]
fn the_guard_still_catches_an_engine_import_that_lies() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let mut pool = crate::TransientPool::new();
    let imported = swapchain_image(device);
    let occlusion = renderer.ambient_occlusion_placeholder.image;

    // A graph of this test's own, which moves the renderer's occlusion
    // placeholder somewhere `add_passes` does not expect. Same image handle,
    // so the entry it leaves in the ledger is the one the next `compile`
    // reads for `ssao-placeholder`.
    let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
        label: Some("move the placeholder"),
        queue,
    });
    {
        let mut graph = crate::RenderGraph::new(queue);
        let moved = graph.import_image(
            "moved-placeholder",
            ImportedImage {
                image: occlusion,
                view: renderer.ambient_occlusion_placeholder.view,
                format: Format::Rgba8Unorm,
                extent: (1, 1),
                initial: ResourceState::ShaderRead,
                claim: InitialClaim::Tracked,
                final_state: ResourceState::TransferSrc,
            },
        );
        graph
            .add_copy_pass("read the placeholder")
            .use_image(moved, ResourceState::TransferSrc)
            .execute(|_| {});
        graph
            .compile(&pool)
            .expect("a legal frame")
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
    }
    let commands = encoder.finish().expect("recording succeeded");
    assert_eq!(
        pool.imported_image_use(occlusion),
        Some(ResourceState::TransferSrc),
        "the ledger has to have moved for the frame below to have anything to disagree with"
    );

    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("write");
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    renderer.add_passes(&mut graph, &pool, target, (64, 48));
    let refused = graph
        .compile(&pool)
        .expect_err("`ssao-placeholder` declares a constant the ledger no longer agrees with");
    let crate::GraphError::ImportStateMismatch {
        resource,
        declared,
        left,
    } = &refused
    else {
        panic!("the audit has to name the import it refused, not merely fail: {refused:?}");
    };
    assert_eq!(resource, "ssao-placeholder");
    assert_eq!(*declared, ResourceState::ShaderRead);
    assert_eq!(*left, ResourceState::TransferSrc);

    renderer.destroy(device);
    device.destroy_command_buffer(commands);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// Compiles one frame and names the passes it turned out to be, in order.
///
/// Compiled and not executed: what a pass costs is not the question here,
/// only which of them the frame declared. Names rather than a count since
/// the toggles landed — a count says a frame lost two passes and a list says
/// *which* two, which is the difference between "the switch did something"
/// and "the switch did the thing it is for".
fn passes_in_a_frame(
    device: &dyn Device,
    queue: QueueHandle,
    renderer: &mut ForwardRenderer,
    imported: ImportedImage,
    pool: &crate::TransientPool,
    extent: (u32, u32),
) -> Vec<String> {
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            extent,
        )
        .expect("write");
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    renderer.add_passes(&mut graph, pool, target, extent);
    graph
        .compile(pool)
        .expect("a legal frame")
        .passes()
        .iter()
        .map(|pass| pass.label().to_string())
        .collect()
}

/// A spot at `x` that [`shadow::Selection`] will give a tile: finite, a
/// radius, a direction and a cone well inside the widest one allowed.
/// A shadowed point light, which is [`shadow::POINT_FACES`] maps rather
/// than one.
///
/// The spot beside it is one tile and one face, so a scene built only from
/// spots cannot tell a budget counting **faces** from one counting groups —
/// which is what this exists to give a check something to bind on.
fn shadowable_point(x: f32) -> Light {
    Light::Point(crate::light::PointLight {
        position: Vec3::new(x, 2.0, 0.0),
        radius: 8.0,
        color: Vec3::ONE,
        fill: false,
    })
}

fn shadowable_spot(x: f32) -> Light {
    Light::Spot(crate::light::SpotLight {
        position: Vec3::new(x, 2.0, 0.0),
        radius: 8.0,
        color: Vec3::ONE,
        direction: -Vec3::Y,
        inner_angle: 0.3,
        outer_angle: 0.6,
        fill: false,
    })
}

/// The page's anisotropy is the default clamped to the device, and
/// one on a device that was not granted the feature — whatever its limit
/// says.
///
/// The last arm is the one worth having: `gate_limits_on_features` narrows
/// a declined feature's limit on `crcbl-vk`, but a backend that did not
/// would report sixteen beside an absent feature, and a clamp that read the
/// limit alone would ask for a sampler the device refuses.
#[test]
fn the_anisotropy_is_the_default_clamped_to_what_the_device_granted() {
    let caps = |features: Features, max_sampler_anisotropy: f32| DeviceCaps {
        features,
        limits: crcbl_hal::Limits {
            max_sampler_anisotropy,
            ..crcbl_hal::Limits::desktop()
        },
    };
    let granted = Features::SAMPLER_ANISOTROPY;
    assert!(
        (ForwardRenderer::anisotropy_for(&caps(granted, 16.0)) - DEFAULT_ANISOTROPY).abs()
            < f32::EPSILON,
        "a device above the default gets the default"
    );
    assert!(
        (ForwardRenderer::anisotropy_for(&caps(granted, 4.0)) - 4.0).abs() < f32::EPSILON,
        "a device below the default gets its own limit"
    );
    assert!(
        (ForwardRenderer::anisotropy_for(&caps(Features::empty(), 16.0)) - 1.0).abs()
            < f32::EPSILON,
        "a device that was not granted the feature gets one, whatever its limit says"
    );
}

/// A new anisotropy is a new sampler, and every slot moves onto it at its
/// own frame — the old one living until the last slot has left it.
///
/// Counted on the null recorder rather than looked at: the sampler count
/// rises by one at the call, holds through every slot's frame but the
/// last, and falls back there, while the live group count never moves at
/// all — every rebuilt group replaced one. A rebuild that leaked, one that
/// destroyed a group a slot in flight still held, and one that never
/// happened each move one of those counts; a second lap of the ring
/// creating any group at all would be a rebuild that did not know it was
/// done.
#[test]
fn a_new_anisotropy_moves_each_slot_at_its_own_frame_and_retires_the_old() {
    let (recorder, device, queue) =
        open_with(Features::GPU_DRIVEN.union(Features::SAMPLER_ANISOTROPY));
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    assert!(
        (renderer.anisotropy() - DEFAULT_ANISOTROPY).abs() < f32::EPSILON,
        "a renderer nobody has called the setter on samples at the default"
    );
    let samplers = recorder.live_objects(ObjectKind::Sampler);
    let groups = recorder.live_objects(ObjectKind::BindGroup);
    let groups_created = || {
        recorder
            .events()
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    Event::Created {
                        kind: ObjectKind::BindGroup,
                        ..
                    }
                )
            })
            .count()
    };

    renderer
        .set_anisotropy(device, DEFAULT_ANISOTROPY)
        .expect("the device allows it");
    assert_eq!(
        recorder.live_objects(ObjectKind::Sampler),
        samplers,
        "the value in force creates nothing"
    );

    renderer
        .set_anisotropy(device, 4.0)
        .expect("the device allows it");
    assert!((renderer.anisotropy() - 4.0).abs() < f32::EPSILON);
    assert_eq!(
        recorder.live_objects(ObjectKind::Sampler),
        samplers + 1,
        "the new sampler stands beside the one every slot still names"
    );
    assert_eq!(
        recorder.live_objects(ObjectKind::BindGroup),
        groups,
        "no group moves until its slot's frame"
    );

    for round in 0..FRAMES_IN_FLIGHT {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let expected = if round + 1 < FRAMES_IN_FLIGHT {
            samplers + 1
        } else {
            samplers
        };
        assert_eq!(
            recorder.live_objects(ObjectKind::Sampler),
            expected,
            "round {round}: the replaced sampler lives until the last slot has left it"
        );
        assert_eq!(
            recorder.live_objects(ObjectKind::BindGroup),
            groups,
            "round {round}: every rebuilt group replaced one"
        );
    }
    let created = groups_created();
    for _ in 0..FRAMES_IN_FLIGHT {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
    }
    assert_eq!(
        groups_created(),
        created,
        "a slot already on the sampler in force rebuilds nothing"
    );

    // The clamp: the device's ceiling above it, off below one, the default
    // for a value that is not a number.
    let ceiling = device.caps().limits.max_sampler_anisotropy;
    renderer
        .set_anisotropy(device, ceiling * 4.0)
        .expect("clamped to what the device allows");
    assert!((renderer.anisotropy() - ceiling).abs() < f32::EPSILON);
    renderer
        .set_anisotropy(device, 0.0)
        .expect("one is the value that turns it off");
    assert!((renderer.anisotropy() - 1.0).abs() < f32::EPSILON);
    renderer
        .set_anisotropy(device, f32::NAN)
        .expect("the default is a sampler the device allows");
    assert!((renderer.anisotropy() - DEFAULT_ANISOTROPY).abs() < f32::EPSILON);

    recorder.assert_valid();
    renderer.destroy(device);
    assert_eq!(
        recorder.live_objects(ObjectKind::Sampler),
        0,
        "the samplers no slot ever adopted went with the renderer"
    );
}

/// A device without the feature samples isotropically whatever is asked:
/// the ceiling is one, so the clamp lands on the value already in force and
/// no sampler is created that `create_sampler` would refuse.
#[test]
fn a_device_without_the_feature_keeps_the_page_isotropic_whatever_is_asked() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    assert!(
        !device
            .caps()
            .features
            .contains(Features::SAMPLER_ANISOTROPY),
        "the default request does not name the feature"
    );
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    assert!((renderer.anisotropy() - 1.0).abs() < f32::EPSILON);
    let samplers = recorder.live_objects(ObjectKind::Sampler);

    renderer
        .set_anisotropy(device, DEFAULT_ANISOTROPY)
        .expect("asks for nothing the device lacks");
    assert!((renderer.anisotropy() - 1.0).abs() < f32::EPSILON);
    assert_eq!(recorder.live_objects(ObjectKind::Sampler), samplers);
    renderer.destroy(device);
}

/// The knob clamps to the range it documents, in both directions and on a
/// value that is neither.
///
/// **The `NaN` arm is the one worth having.** A slider that divided by a
/// zero, or a settings file that carried a nonsense string, reaches this
/// with a value that fails every comparison it is put through — so a naive
/// `clamp` would keep it, `internal_extent` would multiply by it, and the
/// `as u32` below would produce a zero extent and a device error a long way
/// from here.
#[test]
fn the_render_scale_is_clamped_to_the_range_it_documents() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    assert!(
        (renderer.render_scale() - 1.0).abs() < f32::EPSILON,
        "a renderer nobody has called the setter on draws at full scale"
    );

    renderer.set_render_scale(0.5);
    assert!((renderer.render_scale() - 0.5).abs() < f32::EPSILON);

    // Above one is supersampling, which this filter is the wrong one for.
    renderer.set_render_scale(2.0);
    assert!((renderer.render_scale() - 1.0).abs() < f32::EPSILON);

    renderer.set_render_scale(0.01);
    assert!((renderer.render_scale() - MIN_RENDER_SCALE).abs() < f32::EPSILON);

    renderer.set_render_scale(f32::NAN);
    assert!((renderer.render_scale() - 1.0).abs() < f32::EPSILON);
    renderer.set_render_scale(f32::INFINITY);
    assert!((renderer.render_scale() - 1.0).abs() < f32::EPSILON);

    renderer.destroy(device);
    recorder.assert_valid();
}

/// The internal extent is the target rounded, never zero, and is the target
/// itself at full scale.
///
/// **The floor is not decoration.** A transient image of zero extent is a
/// device error rather than a small frame, and a 4×3 target at the minimum
/// scale is exactly the arithmetic that would produce one.
#[test]
fn the_internal_extent_rounds_and_never_reaches_zero() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    assert_eq!(
        renderer.internal_extent((1920, 1080)),
        (1920, 1080),
        "full scale is the absence of the feature, not a resize by one"
    );

    renderer.set_render_scale(0.5);
    assert_eq!(renderer.internal_extent((1920, 1080)), (960, 540));

    // Rounds rather than truncating: 1920 * 0.7 is 1344, and 1080 * 0.7 is
    // 756 — both exact — so a target that does *not* divide evenly is what
    // shows the rounding. 1281 * 0.7 = 896.7.
    renderer.set_render_scale(0.7);
    assert_eq!(renderer.internal_extent((1281, 1080)), (897, 756));

    renderer.set_render_scale(MIN_RENDER_SCALE);
    assert_eq!(renderer.internal_extent((4, 3)), (1, 1));
    assert_eq!(
        renderer.internal_extent((0, 0)),
        (1, 1),
        "a minimised window is the caller's zero extent, and this may not \
         pass it through as one"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **The upscale is a pass below full scale and is not there above it**, and
/// the frame is otherwise the same list.
///
/// This is the observable the knob is: everything else about it — the
/// clamps, the rounding — is arithmetic that could be right while the frame
/// went on being drawn at the caller's extent. What says the feature works
/// is that the pass appears, that it appears **last**, and that switching it
/// off leaves the frame that was there before it existed.
#[test]
fn the_upscale_is_the_last_pass_and_only_below_full_scale() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image_at(device, TEST_EXTENT);
    let pool = crate::TransientPool::new();

    let full = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        !full.contains(&"upscale".to_string()),
        "a frame at full scale has no upscale in it: {full:?}"
    );

    renderer.set_render_scale(0.5);
    let scaled = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert_eq!(
        scaled.iter().filter(|label| *label == "upscale").count(),
        1,
        "a scaled frame records exactly one upscale: {scaled:?}"
    );
    // Last of the passes that draw. The statistics copy is genuinely after
    // it and says so — see the comment on `add_copy_pass`'s placement.
    let upscale = scaled
        .iter()
        .position(|label| label == "upscale")
        .expect("the assertion above");
    let tonemap = scaled
        .iter()
        .position(|label| label == "tonemap")
        .expect("every frame tonemaps");
    assert!(
        upscale > tonemap,
        "the upscale carries what the post chain ended with: {scaled:?}"
    );

    // **The pyramid gets shorter, and that is the evidence the rest of the
    // frame really is smaller.** Everything above this is about the last
    // pass; a knob that added an upscale while going on rendering at the
    // caller's extent would pass every one of those assertions and save
    // nothing. `crate::hiz`'s chain is as long as the extent allows, so the
    // level count is a number read out of the frame that can only be the
    // internal extent's.
    let levels = |passes: &[String]| {
        passes
            .iter()
            .filter(|label| label.starts_with("hiz-"))
            .count()
    };
    let internal = renderer.internal_extent(TEST_EXTENT);
    assert_eq!(levels(&full), crate::hiz::levels_for(TEST_EXTENT) as usize);
    assert_eq!(levels(&scaled), crate::hiz::levels_for(internal) as usize);
    assert!(
        levels(&scaled) < levels(&full),
        "at this extent the halved frame has to lose a level, or this \
         assertion is not looking at anything: {scaled:?}"
    );

    // And nothing else moved: an upscale is a pass added to the frame, not a
    // frame rebuilt around one. The pyramid is the one part that is a
    // function of the extent, so it is compared by the count above and
    // dropped from the list here.
    let without_hiz = |passes: &[String]| -> Vec<String> {
        passes
            .iter()
            .filter(|label| !label.starts_with("hiz-") && *label != "upscale")
            .cloned()
            .collect()
    };
    assert_eq!(
        without_hiz(&scaled),
        without_hiz(&full),
        "the scaled frame is the full-scale frame, one pass longer and one \
         pyramid shorter"
    );

    renderer.set_render_scale(1.0);
    let back = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert_eq!(
        back, full,
        "the knob goes back, which is what a settings slider does"
    );

    renderer.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A skinned-frame overlay receives the display and depth images at the
/// internal extent, before either resolve reconstructs the target.**
///
/// The callback's own pass attaches the display and depth it received. That
/// makes matching dimensions a graph invariant rather than a comparison of
/// numbers the callback could have been handed without ever using the
/// images; changing either id to a target-sized image makes compilation
/// refuse the mismatched attachments.
#[test]
fn an_overlay_uses_the_internal_display_and_depth_before_the_resolves() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    fixture.renderer.set_render_scale(0.5);
    fixture.renderer.set_effect_request(EffectRequest {
        antialiasing: Some(Antialiasing::Fxaa),
        ..EffectRequest::default()
    });
    fixture.begin(device);
    let internal_extent = fixture.renderer.internal_extent(TEST_EXTENT);

    let imported = swapchain_image_at(device, TEST_EXTENT);
    let mut pool = crate::TransientPool::new();
    {
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        let mut received = None;
        fixture.renderer.add_skinned_passes_with_overlay(
            &mut graph,
            &pool,
            target,
            TEST_EXTENT,
            &fixture.skinning,
            |graph, targets| {
                received = Some(targets);
                graph
                    .add_render_pass("overlay-probe")
                    .color(
                        targets.display,
                        LoadOp::Load,
                        StoreOp::Store,
                        crcbl_hal::ClearValue::default(),
                    )
                    .depth_read(targets.depth)
                    .execute(|_| {});
            },
        );
        let received = received.expect("the overlay callback runs while the frame is built");
        assert_eq!(
            received.internal_extent, internal_extent,
            "the overlay receives the extent its display and depth attachments have"
        );

        let compiled = graph.compile(&pool).expect("the shared attachments match");
        let labels: Vec<&str> = compiled.passes().iter().map(|pass| pass.label()).collect();
        let overlay = labels
            .iter()
            .position(|label| *label == "overlay-probe")
            .expect("the callback's pass is part of the frame");
        let fxaa = labels
            .iter()
            .position(|label| *label == "fxaa")
            .expect("the requested resolve is part of the frame");
        let upscale = labels
            .iter()
            .position(|label| *label == "upscale")
            .expect("the half-scale frame reconstructs its target");
        assert!(
            overlay < fxaa && overlay < upscale,
            "the overlay must write display before its resolve and upscale: {labels:?}"
        );
    }

    fixture.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **[`ForwardRenderer::MAX_PASSES`] bounds the frame, and lands on it.**
///
/// It is what a caller sizes [`PassTimers`](crate::PassTimers) with, so both
/// halves matter: a bound under the widest frame times part of it and drops
/// the rest, and a bound well over it buys query sets nothing ever writes.
/// A shadowable spot per light slot fills every one of them, which is the
/// most culls a frame can run and so the widest frame there is — it must land
/// exactly on the constant, and the frame with no shadowed light at all must
/// be short of it by exactly the culls those slots would have added.
///
/// The ground grid is switched on for **both** frames, because the widest
/// frame is the one that has it: it is off by default and not a
/// [`RenderEffects`] bit, so nothing else here would put its pass in. The
/// debug draw layer is on for both frames for the same reason, and it needs
/// a segment appended before each rather than one switch, because
/// [`begin_frame`](ForwardRenderer::begin_frame) clears its buffer.
///
/// **And the frames are drawn at [`WIDEST_EXTENT`] rather than at
/// [`TEST_EXTENT`], with every effect forced on and the render scale off
/// full.** The bloom chain's length is a function of the extent the frame is
/// drawn at — see [`crate::bloom`] — so the widest frame this renderer
/// records is a *large* one, and a bound checked against a 64×48 frame would
/// sit six passes above what that frame runs and this assertion would have
/// to be a `<=`. It is an `==` on purpose: a bound well over the widest
/// frame buys query sets nothing writes, and only an exact comparison
/// notices.
///
/// **The render scale is what makes those two requirements compose.** The
/// upscale is a pass only below full scale, and below full scale the chain
/// runs at the *internal* extent — so a frame with both is one whose
/// internal extent is the longest chain's, and whose target is larger than
/// that. Halving a target of 2048×1024 is what arranges it, and the two
/// assertions below check the arrangement rather than trusting it.
///
/// [`WIDEST_EXTENT`]: fn@the_pass_bound_is_the_widest_frame_the_renderer_records
#[test]
fn the_pass_bound_is_the_widest_frame_the_renderer_records() {
    /// The extent whose bloom chain is the longest [`crate::bloom`] will
    /// build: six halvings of 512 leave sixteen by eight, which is still at
    /// or above that module's floor. The widest frame is drawn at this,
    /// which is why it is the internal one and not the target.
    const WIDEST_INTERNAL: (u32, u32) = (1024, 512);
    /// Half, so the frame records an upscale and draws at
    /// [`WIDEST_INTERNAL`].
    const WIDEST_SCALE: f32 = 0.5;
    /// The caller's extent: twice [`WIDEST_INTERNAL`] in each dimension.
    const WIDEST_EXTENT: (u32, u32) = (WIDEST_INTERNAL.0 * 2, WIDEST_INTERNAL.1 * 2);

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    // **A scene whose probes ask to be updated**, because the widest frame
    // is the one with every pass in it and
    // the irradiance probes' two are recorded by a volume
    // rather than by an effect bit — the ground grid's argument exactly. A
    // renderer built on the demo's empty grid records neither, and the bound
    // would then be checked against a frame that could not reach it.
    let mut scene = scene::demo();
    scene.capacities.probes = 1;
    scene.probes = scene::ProbeGrid {
        volume: crcbl_shaders::probe::ProbeVolume {
            origin: [0.0; 3],
            inv_spacing: [1.0; 3],
            counts: [1, 1, 1],
            levels: 1,
            steps: crcbl_shaders::probe::ProbeSteps::default(),
        },
        probes: vec![crcbl_shaders::probe::GpuProbe::ZERO],
        update: ProbeUpdate::EveryFrame,
    };
    let mut renderer =
        ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, &scene).expect("built");
    // A maximum-width graph must include actual instances to cull.
    place_cube(&mut renderer, Mat4::IDENTITY);
    renderer
        .set_ground_grid(device, Some(GridStyle::default()))
        .expect("the null backend builds every pipeline");
    // **And the occlusion cull**, whose late prepass, farthest pyramid and
    // three late compute passes are the ground grid's kind of pass: off
    // unless a caller asks, and in the widest frame when one does.
    renderer.set_occlusion_culling(OcclusionCulling {
        occlusion: true,
        small_feature_pixels: None,
    });
    // **A body of water**, on the ground grid's terms: content rather than
    // an effect bit, so the widest frame is one a caller gave water to, and
    // `Water::PASSES` is in the bound for it.
    renderer
        .set_water(&[crcbl_water::WaterBody {
            outline: vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
            level: 0.0,
            medium: crcbl_water::Medium {
                absorption: [0.4, 0.1, 0.05],
                scattering: [0.01, 0.01, 0.01],
            },
        }])
        .expect("a square meshes");
    // **A field of grass**, on the water body's terms exactly: content
    // rather than an effect bit, so the widest frame is one a caller gave a
    // field to and `Grass::PASSES` is in the bound for it.
    renderer
        .set_grass(
            device,
            queue,
            Some(
                &crate::grass::GrassField::new(
                    [1, 1],
                    4.0,
                    [-2.0, -2.0],
                    50.0,
                    crate::grass::Heightfield {
                        texels: [4, 4],
                        metres_per_texel: 1.0,
                        origin: [-2.0, -2.0],
                        heights: vec![0.0; 16],
                    },
                    crate::grass::CoverMap {
                        texels: [4, 4],
                        metres_per_texel: 1.0,
                        origin: [-2.0, -2.0],
                        cover: vec![[255, 0]; 16],
                    },
                    // A shell row and a mesh blade row, so the widest
                    // frame records every look's draw the grass pass has.
                    [
                        crate::grass::BladeLook::Shells,
                        crate::grass::BladeLook::Blades,
                    ]
                    .map(|look| crate::grass::BladeType {
                        root_color: [0.05, 0.1, 0.02],
                        tip_color: [0.3, 0.5, 0.1],
                        height: 0.3,
                        half_width: 0.03,
                        height_spread: 0.3,
                        width_spread: 0.2,
                        look,
                        style: crate::grass::BladeStyle::PLAIN,
                        shape: crate::grass::BladeShape::STRAIGHT,
                        clumping: crate::grass::Clumping::NONE,
                    })
                    .to_vec(),
                )
                .expect("a real field"),
            ),
        )
        .expect("the null backend uploads every map");
    renderer.set_render_scale(WIDEST_SCALE);
    assert_eq!(
        renderer.internal_extent(WIDEST_EXTENT),
        WIDEST_INTERNAL,
        "the scale has to take the target to the extent whose chain is the \
         longest one, or the bound below is checked against a frame that \
         could not reach it"
    );
    // **Both post effects forced on.** Neither is in the default camera
    // stack — see [`RenderEffects::DEFAULT_STACK`], which leaves the lens out
    // for one reason and the resolve out for another — and the widest frame
    // is the one that has every effect in it, the ground grid's argument
    // exactly.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(OUTSIDE_THE_DEFAULT, Some(true)),
        ..EffectRequest::default()
    });
    let imported = swapchain_image_at(device, WIDEST_EXTENT);
    let mut pool = crate::TransientPool::new();

    // The debug draw layer on for both frames below, because it is a pass
    // the bound counts and no effect bit switches on — the ground grid's
    // argument again. A segment before each, since `begin_frame` clears the
    // buffer: the layer is immediate mode.
    let switch = debug_draw_switch();
    switch.set(true);
    // And the occlusion pair's second blur, for exactly that reason: it is a
    // pass [`Ssao::MAX_PASSES`] counts and no effect bit switches on, so a
    // frame at the shipping count comes one short of the bound and this test
    // would be asserting the bound against a frame that could not reach it.
    let blurs = ssao_blur_switch();
    blurs.set(i64::from(Ssao::MAX_BLUR_PASSES));
    // And the comparison seam, which is the occlusion chain's other
    // conditional pass — see `crate::ssao`'s `r_ssao_split`. Held for the
    // same reason the blur count is: the bound counts a frame that compares,
    // so a frame that does not could never reach it.
    let split = ssao_split_switch();
    split.set(0.5);
    renderer
        .debug_draw()
        .line(Vec3::ZERO, Vec3::X, [1.0, 1.0, 1.0, 1.0]);
    let bare =
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, WIDEST_EXTENT).len();
    assert_eq!(
        crate::bloom::mips_for(WIDEST_INTERNAL),
        crate::bloom::MAX_MIPS,
        "the widest frame has to be one whose chain is the longest one there \
         is, or the bound below is checked against a frame that could not \
         reach it"
    );
    assert!(
        bare < ForwardRenderer::MAX_PASSES as usize,
        "a frame with no shadowed light runs {bare} passes, which is already the \
         bound of {} — then the bound does not cover the slots this scene left free",
        ForwardRenderer::MAX_PASSES
    );

    // One spot per slot, spaced so no two of them share an influence — the
    // list has to fill every slot or the bound below is checked against a
    // frame that could not reach it.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a handful of slots, and the value is only a position"
    )]
    let spots: Vec<Light> = (0..shadow::LIGHT_SLOTS)
        .map(|slot| shadowable_spot(1.0 + slot as f32))
        .collect();
    renderer.set_lights(&spots);
    renderer
        .debug_draw()
        .line(Vec3::ZERO, Vec3::X, [1.0, 1.0, 1.0, 1.0]);
    let widest =
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, WIDEST_EXTENT).len();
    assert_eq!(
        renderer.shadow_lights.slots().iter().flatten().count(),
        shadow::LIGHT_SLOTS,
        "the spots must actually hold every slot, or this is the bare frame again \
         under another name"
    );
    assert_eq!(
        widest,
        ForwardRenderer::MAX_PASSES as usize,
        "the widest frame is what the bound is for"
    );
    assert_eq!(
        widest - bare,
        DrawGen::MAX_PASSES as usize * shadow::LIGHT_SLOTS,
        "a filled slot costs a cull's passes and nothing else"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A toggle reaches the recorded frame, and takes exactly its own passes
/// with it.**
///
/// The observable is the compiled pass list, because the thing that could
/// otherwise be true is that the switch is stored and read by nothing: a
/// renderer holding `SHADOWS` clear and recording every shadow cull anyway
/// draws a frame that looks right, reports the right effect set, and has not
/// switched anything off.
///
/// So each arm compares the whole list rather than its length. Two passes
/// fewer is satisfied by removing the wrong two, and it is satisfied by a
/// frame that lost its tonemap.
///
/// The shadow arm is the one that cannot be written by name — a cascade's
/// cull passes are labelled exactly as the camera's are — so it is written as
/// its two halves instead: the count moves by a cull's worth per cascade and
/// per filled light slot, and everything from the `shadow` pass onwards is
/// unchanged. The `shadow` pass itself **stays**, because it is what writes
/// the clear that reads as "fully lit".
#[test]
fn each_effect_toggle_removes_exactly_the_passes_it_owns() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    place_cube(&mut renderer, Mat4::IDENTITY);
    // One shadowed light beside the cascades, so the shadow arm below covers
    // a light slot's cull as well as a cascade's.
    renderer.set_lights(&[shadowable_spot(-1.0)]);
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    // [`OUTSIDE_THE_DEFAULT`] forced on and then `off` forced off, on
    // [`frame_switching_off`]'s terms exactly: the default camera stack
    // leaves both of them out — see [`RenderEffects::DEFAULT_STACK`] — so a
    // control built on the default alone would have nothing for their arms
    // to remove. `force` clears the other side, so an arm whose `off` is one
    // of them still resolves to off.
    //
    // [`frame_switching_off`]: fn@frame_switching_off
    let without = |renderer: &mut ForwardRenderer, off: RenderEffects| {
        renderer.set_effect_request(EffectRequest {
            programmatic: EffectOverride::none()
                .force(OUTSIDE_THE_DEFAULT, Some(true))
                .force(off, Some(false)),
            ..EffectRequest::default()
        });
        passes_in_a_frame(device, queue, renderer, imported, &pool, TEST_EXTENT)
    };

    let all_on = without(&mut renderer, RenderEffects::empty());
    assert_eq!(
        renderer.effects(),
        RenderEffects::all(),
        "the control frame has to be the every-effect one"
    );
    assert_eq!(
        renderer.shadow_lights.slots().iter().flatten().count(),
        1,
        "the spot must actually hold a slot, or the shadow arm below is only about cascades"
    );

    // **None of the three leaves anything behind it**, and for the same
    // reason: nothing reads what it would have written. The occlusion pair's
    // reader binds the 1×1 white placeholder instead — `mesh.slang` clamps
    // its `Load` into it — and the reflection pair's and the chain's readers
    // both tonemap whatever image they would have read anyway.
    //
    // The chain's labels are written out rather than built from
    // `crate::bloom`'s arithmetic, because a table generated from the code
    // under test cannot fail: it is `TEST_EXTENT`'s two levels — two
    // downsamples, the one upsample between them, and the composite — and if
    // that extent moves this is the assertion that says so.
    for (off, gone) in [
        (
            RenderEffects::AMBIENT_OCCLUSION,
            ["ssao", "ssao-blur", "ssao-upsample"].as_slice(),
        ),
        (
            RenderEffects::CONTACT_SHADOWS,
            // One pass and no blur — `crate::contact_shadows`'s header says
            // why the occlusion pair's second pass has no counterpart here.
            ["contact-shadows"].as_slice(),
        ),
        (
            RenderEffects::REFLECTIONS,
            // **The pyramid goes with the march**, which is the whole of
            // what makes it an optimisation rather than a resource: it is
            // recorded on the frames that reflect and on no others. Two
            // levels at `TEST_EXTENT`, written out on the chain's terms
            // above.
            ["hiz-1", "hiz-2", "ssr", "ssr-blur"].as_slice(),
        ),
        (
            RenderEffects::BLOOM,
            [
                "bloom-down-1",
                "bloom-down-2",
                "bloom-up-1",
                "bloom-composite",
            ]
            .as_slice(),
        ),
        (
            RenderEffects::AUTO_EXPOSURE,
            // All three go together and the tonemap stays: the pass reads
            // the measurement only when the block says to, and the block
            // says so on exactly the frames these three ran on.
            ["exposure-clear", "exposure-histogram", "exposure-reduce"].as_slice(),
        ),
    ] {
        let labels = without(&mut renderer, off);
        assert_eq!(
            renderer.effects(),
            RenderEffects::all().difference(off),
            "{off:?}: the frame must have resolved to the set the request asked for"
        );
        // **The control frame has to contain what this arm removes**, and
        // that is not a restatement of the comparison below: the comparison
        // builds `expected` by filtering `gone` out of `all_on`, so an arm
        // naming a pass the control never recorded filters nothing, matches,
        // and passes whether the effect draws anything or not. Removing the
        // resolve pass entirely left this loop green until this assertion
        // existed.
        for label in gone {
            assert!(
                all_on.iter().any(|recorded| recorded == label),
                "{off:?}: the every-effect frame does not record `{label}`, so removing it \
                 below proves nothing: {all_on:#?}"
            );
        }
        let expected: Vec<String> = all_on
            .iter()
            .filter(|label| !gone.contains(&label.as_str()))
            .cloned()
            .collect();
        assert_eq!(
            labels, expected,
            "{off:?}: the frame must lose {gone:?}, gain nothing in their place, and keep \
             every other pass"
        );
    }

    // **The two antialiasing tiers share one resolve slot**, so neither is
    // a plain removal and neither belongs in the loop above: switching
    // CMAA2 off while FXAA stays on swaps three passes for one rather than
    // losing three, and the loop's "gain nothing in their place" comparison
    // is exactly what that violates. Three frames say it instead.
    let both = all_on.clone();
    let cheap = without(&mut renderer, RenderEffects::CMAA2);
    let neither = without(
        &mut renderer,
        RenderEffects::CMAA2.union(RenderEffects::ANTIALIASING),
    );
    const CMAA2_PASSES: [&str; 3] = ["cmaa2-edges", "cmaa2-shapes", "cmaa2-apply"];
    let resolve_of = |labels: &[String]| -> Vec<String> {
        labels
            .iter()
            .filter(|label| *label == "fxaa" || CMAA2_PASSES.contains(&label.as_str()))
            .cloned()
            .collect()
    };
    let without_resolve = |labels: &[String]| -> Vec<String> {
        labels
            .iter()
            .filter(|label| *label != "fxaa" && !CMAA2_PASSES.contains(&label.as_str()))
            .cloned()
            .collect()
    };
    assert_eq!(
        resolve_of(&both),
        CMAA2_PASSES.map(str::to_string).to_vec(),
        "with both bits set the higher tier takes the slot and the cheap one \
         records nothing"
    );
    assert_eq!(
        resolve_of(&cheap),
        vec!["fxaa".to_string()],
        "with only the cheap bit set the slot is FXAA's"
    );
    assert!(
        resolve_of(&neither).is_empty(),
        "with neither bit set the frame has no resolve at all: {neither:#?}"
    );
    // And nothing else moved: the tiers swap in one slot rather than
    // rebuilding the frame around themselves.
    assert_eq!(without_resolve(&both), without_resolve(&cheap));
    assert_eq!(without_resolve(&both), without_resolve(&neither));
    // The slot is where the ordering argument puts it — directly after the
    // last pass that writes the display image, which at this extent is the
    // tonemap.
    for labels in [&both, &cheap] {
        let at = labels
            .iter()
            .position(|label| label == "tonemap")
            .expect("a frame has to reach the swapchain");
        assert_eq!(
            &labels[at + 1..=at + resolve_of(labels).len()],
            resolve_of(labels).as_slice(),
            "the resolve must follow the tonemap: {labels:#?}"
        );
    }

    let no_shadows = without(&mut renderer, RenderEffects::SHADOWS);
    assert_eq!(
        renderer.effects(),
        RenderEffects::all().difference(RenderEffects::SHADOWS),
    );
    assert_eq!(
        all_on.len() - no_shadows.len(),
        DrawGen::MAX_PASSES as usize * (shadow::CASCADES + 1),
        "shadows off must drop a cull's passes per cascade and per filled slot"
    );
    let from_the_atlas = |labels: &[String]| {
        let at = labels
            .iter()
            .position(|label| label == "shadow")
            .expect("the atlas pass is recorded whether or not anything draws into it");
        labels[at..].to_vec()
    };
    assert_eq!(
        from_the_atlas(&no_shadows),
        from_the_atlas(&all_on),
        "only the culls go: the atlas pass and everything after it are unchanged"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The contact march is a pass a frame records only when it was asked
/// for, and the mask it writes is what the forward pass then reads.**
///
/// Two observables, because either alone is satisfied by a mistake the other
/// one catches:
///
/// * **The compiled pass list.** `contact-shadows` appears between the
///   prepass whose depth it marches and the forward pass that binds it, and
///   appears at all only on the frame that asked. The toggle test above
///   already says a frame loses this pass and nothing else; what is added
///   here is *where* it sits, which is the half a set comparison cannot see
///   — a march recorded after the pass that reads it compiles and draws a
///   mask nothing ever looks at.
/// * **The forward pass's own barriers.** On the frame that marched, one
///   more image is transitioned into [`ResourceState::ShaderRead`] before
///   the forward pass opens than on the frame that did not — which is the
///   mask leaving the colour attachment it was written as. That is what says
///   the pass's output reaches the shading, rather than being written into a
///   transient and dropped while the shader goes on reading the 1×1
///   placeholder. The placeholder is imported in `ShaderRead` already and
///   needs no transition, so it contributes nothing to this count and the
///   difference is exactly the mask.
///
/// [`RenderEffects::CONTACT_SHADOWS`] is out of the default camera stack
/// while its re-bless is pending — see that constant — so the `on` frame has
/// to force it and the `off` frame is what a view saying nothing draws.
#[test]
fn the_contact_march_is_recorded_only_when_asked_and_its_mask_reaches_the_forward_pass() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    let frame = |renderer: &mut ForwardRenderer, on: bool| -> (Vec<String>, usize) {
        renderer.set_effect_request(EffectRequest {
            programmatic: EffectOverride::none().force(RenderEffects::CONTACT_SHADOWS, Some(on)),
            ..EffectRequest::default()
        });
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, TEST_EXTENT);
        let compiled = graph.compile(&pool).expect("a legal frame");
        let labels: Vec<String> = compiled
            .passes()
            .iter()
            .map(|pass| pass.label().to_string())
            .collect();
        let readable = compiled
            .passes()
            .iter()
            .find(|pass| pass.label() == "forward")
            .expect("every frame draws its geometry")
            .barriers()
            .images
            .iter()
            .filter(|barrier| barrier.to == ResourceState::ShaderRead)
            .count();
        (labels, readable)
    };

    let (marched, marched_reads) = frame(&mut renderer, true);
    assert!(
        renderer.effects().contains(RenderEffects::CONTACT_SHADOWS),
        "the forced frame has to have resolved with the bit set"
    );
    let (bare, bare_reads) = frame(&mut renderer, false);
    assert!(
        !renderer.effects().contains(RenderEffects::CONTACT_SHADOWS),
        "and the control frame without it"
    );

    assert!(
        !bare.iter().any(|label| label == "contact-shadows"),
        "a frame that did not ask must record no march at all: {bare:#?}"
    );
    let at = |labels: &[String], wanted: &str| {
        labels
            .iter()
            .position(|label| label == wanted)
            .unwrap_or_else(|| panic!("no `{wanted}` pass in {labels:#?}"))
    };
    let march = at(&marched, "contact-shadows");
    assert!(
        march > at(&marched, "depth-prepass"),
        "the march reads the prepass's depth, so it cannot precede it: {marched:#?}"
    );
    assert!(
        march < at(&marched, "forward"),
        "and the forward pass binds what it wrote, so it cannot follow it: {marched:#?}"
    );

    assert_eq!(
        marched_reads,
        bare_reads + 1,
        "the forward pass has to take one more image into `ShaderRead` on the frame that \
         marched — the mask. Equal counts mean the pass wrote a transient the shading \
         never reads."
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The ground grid is off until a caller asks, and then it is the last
/// pass of the frame — after the tonemap.**
///
/// Three claims and each is a separate way to get this wrong. Off by default
/// is what keeps every sample and every golden image where they were. *After
/// the tonemap* is the placement decision: added a line earlier it would
/// draw into the HDR scene colour and be tonemapped like geometry, which
/// compiles, draws a grid, and gives it a colour that moves with the
/// exposure. And switching it off again has to remove the pass, not merely
/// stop reporting it.
///
/// The whole list is compared rather than its length, for the reason the
/// effect-toggle test gives: one more pass is satisfied by gaining the wrong
/// one.
#[test]
fn the_ground_grid_is_opt_in_and_lands_after_the_tonemap() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    let off = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        renderer.ground_grid().is_none(),
        "a renderer nobody asked has no grid"
    );
    assert!(
        !off.contains(&"grid".to_string()),
        "the grid must not be in a frame nobody asked for it in: {off:#?}"
    );

    renderer
        .set_ground_grid(device, Some(GridStyle::default()))
        .expect("the null backend builds every pipeline");
    assert_eq!(renderer.ground_grid(), Some(&GridStyle::default()));
    let on = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);

    let mut expected = off.clone();
    // The statistics copy is added after every render pass and stays last —
    // see `add_passes`. So the grid goes in front of it, which is directly
    // after the tonemap.
    let tonemap = expected
        .iter()
        .position(|label| label == "tonemap")
        .expect("a frame has to reach the swapchain");
    expected.insert(tonemap + 1, "grid".to_string());
    assert_eq!(
        on, expected,
        "the grid must be the one pass gained, and it must sit after the tonemap"
    );

    renderer
        .set_ground_grid(device, None)
        .expect("switching off builds nothing");
    assert!(renderer.ground_grid().is_none());
    assert_eq!(
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT),
        off,
        "switching the grid off has to remove its pass, not just stop reporting it"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A second occlusion blur is a pass the frame records, an image it takes
/// out of the pool, and a triangle its counter reports** — or it is a switch
/// that does nothing.
///
/// `crcbl`'s `forward_e2e::occlusion` measures what the second blur is worth
/// by driving the pipelines itself, so nothing there would notice that a
/// real frame never records it. The three things below are what a frame has
/// to do differently, and each of them fails silently on its own: a missing
/// pass draws a slightly rougher picture, a missing image is a bind of the
/// wrong one, and a counter short by one is a number nobody reads until it
/// is quoted.
///
/// **This test owns `r_ssao_blur_passes` for its duration**, through
/// [`ssao_blur_switch`] and for [`debug_draw_switch`]'s reason.
/// The id [`Ssao::add_passes`] hands back is the reconstruction's target,
/// whichever blur ran into it.
///
/// **The one thing about that chain no other check can see.** The pass list
/// is identical either way, the graph accepts a written-and-never-read
/// transient without complaint, and every golden is at one blur where the
/// two blur answers coincide — so a frame bound to the wrong image draws
/// something nobody would question, which is exactly what the function's
/// own doc warns about. Verified 2026-08-31 by returning `blurred` from the
/// two-blur arm: `crcbl-render`'s unit tests, the forward and mesh e2e
/// suites and lantern's golden all stayed green.
///
/// **Since the halving it is a second silent failure and a louder one.**
/// Every working image is [`crate::ssao::half_extent`] of the frame, so a
/// returned working id is not merely a rougher channel — it is an image a
/// quarter of the size bound where `mesh.slang` reads at `SV_Position`,
/// which its clamp turns into occlusion smeared over the top-left quarter of
/// the frame rather than into an error.
#[test]
fn the_occlusion_id_handed_back_is_the_reconstruction_target() {
    let (_recorder, device, queue) = open();
    let device = device.as_ref();
    let mut ssao = Ssao::new(device, 1, ForwardRenderer::build_fullscreen).expect("built");
    let gathered = crate::ssao::half_extent(TEST_EXTENT);

    let one = {
        let mut graph = crate::RenderGraph::new(queue);
        let depth = graph.create_image("scene-depth", crate::targets::scene_depth(TEST_EXTENT));
        let raw = graph.create_image("ssao", crate::targets::ambient_occlusion(gathered));
        let blurred =
            graph.create_image("ssao-blurred", crate::targets::ambient_occlusion(gathered));
        let upsampled = graph.create_image(
            "ssao-upsampled",
            crate::targets::ambient_occlusion(TEST_EXTENT),
        );
        let got = ssao.add_passes(
            &mut graph,
            0,
            TEST_EXTENT,
            depth,
            crate::ssao::OcclusionImages {
                raw,
                blurred,
                again: None,
                upsampled,
            },
        );
        (got == upsampled, got == blurred || got == raw)
    };
    assert!(one.0, "one blur finishes in the reconstruction's image");
    assert!(
        !one.1,
        "and never in one of the half-extent images the chain worked in"
    );

    let two = {
        let mut graph = crate::RenderGraph::new(queue);
        let depth = graph.create_image("scene-depth", crate::targets::scene_depth(TEST_EXTENT));
        let raw = graph.create_image("ssao", crate::targets::ambient_occlusion(gathered));
        let blurred =
            graph.create_image("ssao-blurred", crate::targets::ambient_occlusion(gathered));
        let again = graph.create_image(
            "ssao-blurred-2",
            crate::targets::ambient_occlusion(gathered),
        );
        let upsampled = graph.create_image(
            "ssao-upsampled",
            crate::targets::ambient_occlusion(TEST_EXTENT),
        );
        let got = ssao.add_passes(
            &mut graph,
            0,
            TEST_EXTENT,
            depth,
            crate::ssao::OcclusionImages {
                raw,
                blurred,
                again: Some(again),
                upsampled,
            },
        );
        (got == upsampled, got == again || got == blurred)
    };
    assert!(
        two.0,
        "two blurs finish in the reconstruction's image as well, which is the id the forward \
         pass binds"
    );
    assert!(
        !two.1,
        "and not in a blur's own image -- a frame bound to one of those is a frame nobody \
         would question"
    );
}

/// **The gather runs at half the frame and the reconstruction runs at all
/// of it** — or the halving is a description nobody rendered into.
///
/// The pass list cannot see this: three passes with the right labels in the
/// right order is exactly what a chain that halved nothing would record. The
/// **render area** is where the halving is observable, and the graph derives
/// it from each pass's colour attachment — so this is the check that the
/// transients [`ForwardRenderer::add_passes`] created are the ones
/// [`crate::ssao::half_extent`] sized, and that the reconstruction was given
/// the frame-sized one.
///
/// Neither mistake is an error anywhere else. Working images at the frame's
/// extent are four times the march and a reconstruction reading the corner
/// of its input; a frame-sized image handed to the march and a half-sized
/// one to the forward pass is occlusion smeared over a quarter of the
/// picture by `mesh.slang`'s clamp. Both are pictures.
///
/// **This test owns `r_ssao_blur_passes` for its duration**, through
/// [`ssao_blur_switch`] and for that function's second reason: it looks the
/// occlusion chain's passes up by name, and a second blur arriving from
/// another thread's switch is a pass this frame did not ask for.
#[test]
fn the_occlusion_chain_gathers_at_half_the_frame_and_reconstructs_at_all_of_it() {
    let _switch = ssao_blur_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            TEST_EXTENT,
        )
        .expect("write");
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    renderer.add_passes(&mut graph, &pool, target, TEST_EXTENT);
    let compiled = graph.compile(&pool).expect("a legal frame");
    let area_of = |label: &str| {
        let pass = compiled
            .passes()
            .iter()
            .find(|pass| pass.label() == label)
            .unwrap_or_else(|| panic!("the frame records no `{label}` pass at all"));
        let area = pass.render_area();
        (area.width, area.height)
    };

    let gathered = crate::ssao::half_extent(TEST_EXTENT);
    assert_ne!(
        gathered, TEST_EXTENT,
        "the fixture extent has to halve to something else, or every assertion below holds \
         of a chain that halved nothing"
    );
    assert_eq!(
        area_of("ssao"),
        gathered,
        "the march has to run over the gather extent"
    );
    assert_eq!(
        area_of("ssao-blur"),
        gathered,
        "and so does the blur over what the march wrote"
    );
    assert_eq!(
        area_of("ssao-upsample"),
        TEST_EXTENT,
        "the reconstruction writes the channel `mesh.slang` reads at `SV_Position`, so it \
         runs at the frame's own extent"
    );

    drop(compiled);
    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// [`ssr_resolution_switch`]'s lock.
static SSR_RESOLUTION_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_ssr_resolution` for this thread and puts full resolution back
/// when the guard drops, on [`ssao_blur_switch`]'s terms.
fn ssr_resolution_switch() -> std::sync::MutexGuard<'static, ()> {
    SSR_RESOLUTION_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// **The reflection march runs at its share of the frame and the composite
/// at all of it**, at every share a quality tier writes.
///
/// On the occlusion chain's terms just above: the pass list is the same at
/// every share, so the **render area** is where the scale is observable. A
/// march image left at the frame's extent would be a march that saved
/// nothing, and a composite at the march's extent would tonemap a truncated
/// frame.
#[test]
fn the_reflection_march_runs_at_its_share_and_composites_at_the_frame() {
    let _switch = ssr_resolution_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();
    for share in [1.0, 0.75, 0.5, 0.25] {
        crate::ssr::r_ssr_resolution
            .set(&crcbl_console::Value::Float(share))
            .expect("every tier's share is in the variable's range");
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, TEST_EXTENT);
        let compiled = graph.compile(&pool).expect("a legal frame");
        let area_of = |label: &str| {
            let pass = compiled
                .passes()
                .iter()
                .find(|pass| pass.label() == label)
                .unwrap_or_else(|| panic!("the frame records no `{label}` pass at all"));
            let area = pass.render_area();
            (area.width, area.height)
        };
        let marched = crate::ssr::march_extent(TEST_EXTENT, share);
        assert_eq!(
            area_of("ssr"),
            marched,
            "at {share} the march has to run over its own share of the frame"
        );
        assert_eq!(
            area_of("ssr-blur"),
            TEST_EXTENT,
            "at {share} the composite replaces the scene colour, so it runs at the frame's \
             own extent"
        );
        drop(compiled);
    }
    crate::ssr::r_ssr_resolution
        .set(&crcbl_console::Value::Float(1.0))
        .expect("full resolution is in range");

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The comparison seam records a second march, scissored to the columns
/// the first one was kept off.**
///
/// `crate::split`'s geometry, read off the encoder rather than off the code
/// that drove it: two passes, and two `SetScissor` rectangles that tile the
/// gather extent between them.
///
/// **What this cannot see is which block each march bound.** The reference
/// backend records a bind group as a handle and a layout, not as the
/// resources behind it, so pointing both marches at one buffer leaves this
/// test green — measured, by doing exactly that. The group inequality below
/// is kept because it is free and would catch the two marches sharing a
/// cache, which is a different fault; what covers the blocks is
/// `crate::ssao`'s `the_seams_other_side_is_what_the_chain_ships`, and what
/// is not covered at all is the wiring between them.
/// `docs/backlog/rendering-ao-test-gaps.md` carries that gap.
///
/// **The control is the same frame without a seam**, and it is what makes
/// the assertions mean anything: a chain that scissored unconditionally
/// would satisfy every claim below and change every golden in the workspace,
/// so the frame nobody asked to compare has to record one march and set no
/// rectangle at all.
///
/// Holds [`ssao_split_switch`] for [`ssao_blur_switch`]'s reason: the seam
/// is process-wide state and a frame that picked one up from another
/// thread's test is a frame with a pass this one did not ask for.
#[test]
fn the_comparison_seam_marches_twice_over_columns_that_tile_the_gather() {
    use crcbl_hal::null::Command;

    let _blurs = ssao_blur_switch();
    let split = ssao_split_switch();
    // Third, after the two above: the only other test that takes this one
    // takes it alone, so this is the whole order and there is no cycle in
    // it. Moved below, because two blocks holding the same scalars are
    // equal whatever the seam did.
    let slices = ssao_slice_switch();
    // The count the seam's far side reads, and one that is not it. Read off
    // the variable rather than written down: which end of the range ships
    // has changed once already, and a test naming the wrong end would be
    // comparing the shipped configuration against itself.
    let ships = match crate::ssao::r_ssao_slices.default() {
        crcbl_console::Value::Int(count) => *count,
        other => panic!("`r_ssao_slices` defaults to {other:?}, which is not a count"),
    };
    let moved = if ships == i64::from(ssao::SLICE_COUNT_MAX) {
        i64::from(ssao::SLICE_COUNT_DEFAULT)
    } else {
        i64::from(ssao::SLICE_COUNT_MAX)
    };
    assert_ne!(
        ships, moved,
        "the two slice counts this compares are one count, so the blocks below would differ \
         by nothing whatever the seam did"
    );
    slices.set(ships);

    let gathered = crate::ssao::half_extent(TEST_EXTENT);
    // One entry per march the frame recorded: the last rectangle that pass
    // left the scissor at, and the group it bound.
    //
    // **The last and not the only one.** The graph opens every pass with a
    // scissor over the whole render area, so a march that sets none of its
    // own still records one — which is why "did it scissor at all" is not
    // the question and "what did it end up cropped to" is.
    let marches = |recorder: &Recorder, from: usize| {
        let mut inside = false;
        let mut found: Vec<(crcbl_hal::Rect2d, crcbl_hal::BindGroupHandle)> = Vec::new();
        let mut rect = None;
        let mut group = None;
        for command in &recorder.commands()[from..] {
            if let Some((_, label)) = command.opens_pass() {
                inside = matches!(label, Some("ssao" | "ssao-shipped"));
                (rect, group) = (None, None);
                continue;
            }
            if matches!(command, Command::EndRenderPass | Command::EndComputePass) {
                if let (true, Some(rect), Some(group)) = (inside, rect, group) {
                    found.push((rect, group));
                }
                inside = false;
                continue;
            }
            if !inside {
                continue;
            }
            match command {
                Command::SetScissor(at) => rect = Some(*at),
                Command::BindGroup { group: bound, .. } => group = Some(*bound),
                _ => {}
            }
        }
        found
    };

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    split.set(0.0);
    let alone = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let plain = marches(&recorder, 0);
    let after = recorder.commands().len();
    let (console, shipped) = renderer
        .primary
        .ssao
        .as_ref()
        .expect("the default stack builds the occlusion pair")
        .blocks(renderer.frame);
    let (uncompared_console, uncompared_shipped) = (
        recorder.buffer_bytes(console).expect("the console's block"),
        recorder.buffer_bytes(shipped).expect("the seam's block"),
    );
    alone.release(device);

    split.set(0.5);
    slices.set(moved);
    let frame = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let compared = marches(&recorder, after);
    let (console, shipped) = renderer
        .primary
        .ssao
        .as_ref()
        .expect("the default stack builds the occlusion pair")
        .blocks(renderer.frame);
    let (compared_console, compared_shipped) = (
        recorder.buffer_bytes(console).expect("the console's block"),
        recorder.buffer_bytes(shipped).expect("the seam's block"),
    );
    frame.finish(device, renderer);

    assert_eq!(
        plain.len(),
        1,
        "a frame comparing nothing recorded {} march(es); the seam is off, so there is one",
        plain.len()
    );
    assert_eq!(
        (
            plain[0].0.x,
            plain[0].0.y,
            plain[0].0.width,
            plain[0].0.height
        ),
        (0, 0, gathered.0, gathered.1),
        "a frame comparing nothing left its march cropped to something other than the whole \
         gather extent {gathered:?} — so the chain crops whether or not anybody asked it to, \
         and every golden in this workspace was blessed on a frame that does not"
    );

    assert_eq!(
        compared.len(),
        2,
        "a frame comparing two configurations recorded {} march(es)",
        compared.len()
    );
    let (left, right) = (compared[0].0, compared[1].0);
    assert_eq!(
        (left.x, left.y, right.y),
        (0, 0, 0),
        "both halves start at the top and the left one at the edge"
    );
    assert_eq!(
        i64::from(right.x),
        i64::from(left.width),
        "the second march starts where the first one ended, or a column is drawn twice"
    );
    assert_eq!(
        (left.width + right.width, left.height, right.height),
        (gathered.0, gathered.1, gathered.1),
        "the two rectangles have to cover the gather extent {gathered:?} exactly"
    );
    assert!(
        left.width < gathered.0 && right.width < gathered.0,
        "one half covers the whole extent, so the other draws over it and the seam is a \
         rectangle that crops nothing"
    );
    assert_ne!(
        compared[0].1, compared[1].1,
        "the two marches bound one group, so they cannot be reading two blocks"
    );

    // How far the reference backend can follow the far side. It will say
    // what bytes a buffer holds and it will not say which buffer a group
    // names, so the two together are "there are two blocks, and they differ
    // by the knob that was moved" — not "the right march read the right
    // one". Pointing both marches at one buffer still passes; see
    // `docs/backlog/rendering-ao-test-gaps.md`.
    assert_eq!(
        uncompared_console, uncompared_shipped,
        "the console sat at its defaults and the two blocks still differ, so the seam's far \
         side is not this frame with the shipped scalars — it is another frame"
    );
    assert_ne!(
        compared_console, compared_shipped,
        "one slice count was moved off the shipped one and both blocks still hold the same \
         bytes, so a comparison shows the same picture twice"
    );

    recorder.assert_valid();
}

/// Every gather pipeline the frame bound, in the order the marches ran.
///
/// [`the_comparison_seam_marches_twice_over_columns_that_tile_the_gather`]'s
/// `marches` closure asking the other question of the same stream: that one
/// reads the scissor and the group, and this one reads the pipeline. Only
/// the `ssao` and `ssao-shipped` passes are looked at, because every other
/// pass in the chain binds a pipeline too and a filter over the whole stream
/// would be counting blurs.
///
/// [`the_comparison_seam_marches_twice_over_columns_that_tile_the_gather`]: fn@the_comparison_seam_marches_twice_over_columns_that_tile_the_gather
fn gathers_bound(recorder: &Recorder, from: usize) -> Vec<crcbl_hal::GraphicsPipelineHandle> {
    use crcbl_hal::null::Command;

    let mut inside = false;
    let mut found = Vec::new();
    for command in &recorder.commands()[from..] {
        if let Some((_, label)) = command.opens_pass() {
            inside = matches!(label, Some("ssao" | "ssao-shipped"));
            continue;
        }
        if matches!(command, Command::EndRenderPass | Command::EndComputePass) {
            inside = false;
            continue;
        }
        if let (true, Command::BindGraphicsPipeline(pipeline)) = (inside, command) {
            found.push(*pipeline);
        }
    }
    found
}

/// **`r_ssao_technique` decides which shader the gather runs**, read off the
/// pipeline the `ssao` pass bound.
///
/// The observable the uniform block cannot give. The reference backend
/// records a bind group as a handle and a layout rather than as the
/// resources behind it, so nothing can ask which *block* a march read — but
/// a pipeline is recorded as itself, so which *technique* a march ran is a
/// question this backend answers. `Ssao::gathers` is what names the two, so
/// this is an equality against the pipeline built from each shader rather
/// than an inequality that any two handles would satisfy.
///
/// **The default arm is the load-bearing half.** A selector that read the
/// wrong variable, or a `pipeline_for` whose arms were swapped, would still
/// change the frame when the console moved; what would go with it is every
/// golden in this workspace, which is blessed on the technique that ships.
///
/// Holds [`ssao_blur_switch`] for its own reason and
/// [`ssao_technique_switch`] third, after it and [`ssao_split_switch`] —
/// see `crate::ssao::TECHNIQUE_SWITCH` on the order.
#[test]
fn the_occlusion_technique_picks_the_gathers_pipeline() {
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();
    let technique = ssao_technique_switch();
    // The name to move to, taken out of the variable's own set — see
    // `other_technique_name`.
    let other = other_technique_name();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let (ships, cheap) = renderer
        .primary
        .ssao
        .as_ref()
        .expect("the default stack builds the occlusion pair")
        .gathers();
    assert_ne!(
        ships, cheap,
        "the renderer built one gather pipeline for both techniques, so nothing below can \
         tell them apart"
    );

    let shipped = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let by_default = gathers_bound(&recorder, 0);
    let after = recorder.commands().len();
    shipped.release(device);

    technique.set(other);
    let moved_frame = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let moved = gathers_bound(&recorder, after);
    moved_frame.finish(device, renderer);

    assert_eq!(
        by_default,
        vec![ships],
        "a frame nobody has touched the console on gathered through something other than \
         `ssao.slang`'s pipeline, which is what every golden in this workspace was blessed on"
    );
    assert_eq!(
        moved,
        vec![cheap],
        "`r_ssao_technique {other}` left the frame gathering through the pipeline \
         it gathered through before, so the selector reaches nothing"
    );
    recorder.assert_valid();
}

/// **The comparison seam's two marches run two techniques**, which is what
/// the seam was built for.
///
/// Alcove's second milestone is SSAO and GTAO in
/// one frame, and this is that claim as a pair of pipeline handles: with the
/// technique moved the near side runs the cheap tier and the far side the
/// one that ships, and with it at its default both marches run the same
/// shader and the seam separates nothing.
///
/// **The control is the frame at the default**, and it is what makes the
/// first half mean anything: a far side that always ran `ssao.slang` would
/// satisfy the inequality below whatever `shipped_technique` did, and a
/// chain that had simply forgotten to pass the far side a pipeline of its
/// own would too.
#[test]
fn the_comparison_seam_marches_through_two_techniques() {
    let _blurs = ssao_blur_switch();
    let seam = ssao_split_switch();
    let technique = ssao_technique_switch();
    let other = other_technique_name();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let (ships, cheap) = renderer
        .primary
        .ssao
        .as_ref()
        .expect("the default stack builds the occlusion pair")
        .gathers();

    seam.set(0.5);
    let compared = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let one_technique = gathers_bound(&recorder, 0);
    let after = recorder.commands().len();
    compared.release(device);

    technique.set(other);
    let frame = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let two_techniques = gathers_bound(&recorder, after);
    frame.finish(device, renderer);

    assert_eq!(
        one_technique,
        vec![ships, ships],
        "a seam with the technique at its default has to march the shipped gather twice — \
         both sides read `shipped`'s configuration, and the picture is one technique either \
         side of a line"
    );
    assert_eq!(
        two_techniques,
        vec![cheap, ships],
        "with `r_ssao_technique {other}` the near side has to run the cheap tier \
         and the far side what ships; the far side follows the variable's *default*, exactly \
         as the four scalars do"
    );
    recorder.assert_valid();
}

/// **The frame block carries the console's shadow filter on the near side
/// of the seam, the shipped one on the far side, and the column
/// [`crate::split::halves`] counted.**
///
/// [`the_comparison_seam_marches_through_two_techniques`]'s claim for the
/// other seam, and it has to be a claim about *bytes* rather than about
/// pass handles: the occlusion chain compares two pipelines and this
/// compares two arms of one, so there is nothing in the pass list to look
/// at. What a person sees is decided entirely by the row this asserts.
///
/// **The frame at the default is the control**, and it is what makes the
/// rest mean anything: a block that always wrote the shipped filter into
/// both lanes would satisfy the third case's far side whatever
/// `shipped_filter` did, and one that copied the near lane into the far one
/// would satisfy the first two.
///
/// The column is compared against `halves`' own answer rather than against
/// a number written here, which is the seam module's whole point: a test
/// that multiplied the fraction by the width itself would be a second
/// opinion about the rounding, and the floor is exactly what that module's
/// `the_seam_takes_the_floor_of_the_column_it_asks_for` exists to pin.
///
/// [`the_comparison_seam_marches_through_two_techniques`]: fn@the_comparison_seam_marches_through_two_techniques
#[test]
fn the_frame_block_carries_a_shadow_filter_for_each_side_of_the_seam() {
    let switch = shadow_filter_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    // The seam is counted over the extent the scene is *drawn* at, which is
    // what `SV_Position.x` is denominated in — not the caller's window.
    let internal = renderer.internal_extent(TEST_EXTENT);
    let (left, _) = crate::split::halves(internal, 0.5).expect("a seam down the middle");
    assert!(
        left.width > 0,
        "a seam with no columns on one side would make every assertion below hold of a \
         frame that compares nothing"
    );

    let ships = shadow::shipped_filter();
    let other = shadow::Filter::Box;
    assert_ne!(
        other.mode(),
        ships.mode(),
        "the filter this test moves the console to is the one that ships, so the seam it \
         asks for compares one kernel against itself"
    );

    let draw = |renderer: &mut ForwardRenderer| {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("write");
        let bytes = recorder
            .buffer_bytes(renderer.primary.uniforms[renderer.frame])
            .expect("this frame's uniform block is live");
        let at = mesh::FRAME_UNIFORMS_SIZE - 16;
        core::array::from_fn(|lane| {
            u32::from_le_bytes(
                bytes[at + lane * 4..at + lane * 4 + 4]
                    .try_into()
                    .expect("four bytes"),
            )
        })
    };

    let shipped: [u32; 4] = draw(&mut renderer);
    assert_eq!(
        shipped,
        [ships.mode(), ships.mode(), 0, 0],
        "a frame nobody has touched the console on must carry the shipped filter in both \
         lanes and no column, which is the row every golden in this workspace was blessed \
         under"
    );

    switch.filter(other);
    let unsplit: [u32; 4] = draw(&mut renderer);
    assert_eq!(
        unsplit,
        [other.mode(), other.mode(), 0, 0],
        "`r_shadow_filter {}` with no seam has to reach every pixel, so both lanes carry it",
        other.label()
    );

    switch.seam(0.5);
    let compared: [u32; 4] = draw(&mut renderer);
    assert_eq!(
        compared,
        [other.mode(), ships.mode(), left.width, 0],
        "a seam at 0.5 has to put the console's filter left of `halves`' column and the \
         shipped one right of it; the far side follows the variable's *default*, exactly \
         as the occlusion chain's does"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

#[test]
fn a_second_occlusion_blur_is_a_pass_the_frame_records() {
    let switch = ssao_blur_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let pool = crate::TransientPool::new();

    let once = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let counted_once = renderer.counters().instances;
    assert!(
        once.contains(&"ssao-blur".to_string()),
        "the shipping frame has to blur once, or the arm below is about a frame with no \
         occlusion in it at all: {once:#?}"
    );
    assert!(
        !once.contains(&"ssao-blur-2".to_string()),
        "a frame nobody moved the switch for must record one blur: {once:#?}"
    );

    switch.set(2);
    let twice = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let counted_twice = renderer.counters().instances;
    assert!(
        twice.contains(&"ssao-blur-2".to_string()),
        "`r_ssao_blur_passes 2` must put a second blur in the frame: {twice:#?}"
    );
    assert_eq!(
        twice.len(),
        once.len() + 1,
        "the second blur is the only pass that may join the frame: {twice:#?}"
    );
    assert_eq!(
        counted_twice,
        counted_once + FULLSCREEN_DRAWS,
        "the frame recorded a full-screen triangle its counter did not report"
    );

    // The pass has to write somewhere the forward pass then reads, and the
    // graph is what would refuse a frame that bound an image nothing wrote.
    // `passes_in_a_frame` compiles rather than executes, so this is the
    // check that the third transient was requested at all.
    assert!(
        twice.iter().any(|pass| pass == "forward"),
        "the frame still has to reach its forward pass: {twice:#?}"
    );
    recorder.assert_valid();
}

/// Every host-written buffer at the end of a whole ring of frames, keyed by
/// the handle written and holding what that handle last held.
///
/// A whole ring rather than one frame, because the blocks a frame writes are
/// themselves rings — a buffer per frame in flight, [`Ssao`]'s among them —
/// so one frame touches one slot of each and two single-frame batches would
/// be comparing different buffers. A ring writes every slot, so two batches'
/// keys line up and a difference between them is a difference in *bytes*.
///
/// Only the events this call appends are read, so a caller can take one
/// batch after another off the same recorder.
fn host_buffers_over_a_ring(
    recorder: &Recorder,
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
) -> std::collections::BTreeMap<u64, Vec<u8>> {
    let from = recorder.events().len();
    for _ in 0..FRAMES_IN_FLIGHT {
        frame(device, renderer, queue).release(device);
    }
    recorder.events()[from..]
        .iter()
        .filter_map(|event| match event {
            Event::BufferWritten { buffer, .. } => Some(*buffer),
            _ => None,
        })
        .map(|buffer| {
            let bytes = recorder
                .buffer_bytes(buffer)
                .expect("the stream only names buffers this recorder created");
            (buffer.to_bits(), bytes)
        })
        .collect()
}

/// **`r_ssao_slices` reaches the block `ssao.slang` reads, on every frame of
/// the ring, and moves nothing else in the frame.**
///
/// The device test drives the two occlusion pipelines directly and
/// [`a_second_occlusion_blur_is_a_pass_the_frame_records`] moves the *blur*
/// count, so until this the slice count was a variable with a `get_i64` and
/// no evidence that a rendered frame ever carried it: `slice_count` could
/// have returned its default unconditionally and every check in this
/// workspace would still be green.
///
/// So the observable is the bytes, taken off the null recorder's write log
/// after a whole ring of frames at each setting and compared **by handle**.
/// Two claims come out of that comparison and both are load-bearing:
///
/// * **Some block moved** — every ring slot, in fact, which is what says the
///   count reaches the frame at all rather than only the slot the last frame
///   happened to land in.
/// * **Every block that moved, moved only there.** A frame is a few dozen
///   host writes and the slice count has business with exactly one word of
///   one of them; a setting that perturbed a matrix, an instance or a shadow
///   view would be drawing a different frame for a reason nobody asked for,
///   and the "at least one differs" half alone would pass on it happily.
///
/// **Holds every switch whose row is in a block it compares**, in the lock
/// order: the two batches are compared byte for byte over every host
/// buffer the frame writes, so any console row another test moves between
/// them — the blur count, the seam, the technique, the shadow filter, or
/// `crate::ssao`'s own mover of the params block — reads here as "some
/// other write moving". [`ssao_technique_switch`] is the one that
/// serialises against that mover.
#[test]
fn four_slices_reach_the_frame_the_shader_reads() {
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();
    let switch = ssao_slice_switch();
    let _technique = ssao_technique_switch();
    let _filter = shadow_filter_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    // A ring rendered before either batch is taken, because the two below
    // are compared by handle and the renderer's opening frame writes blocks
    // no later frame writes again: it fills a cold shadow atlas, so the
    // shadow views' uniform blocks and the draw-generation blocks of the
    // cascades that were drawn are written once and never again while the
    // cache holds. Those would be in the first batch and missing from the
    // second, and a key that is only in one of them is a difference this
    // test cannot say anything about.
    for _ in 0..FRAMES_IN_FLIGHT {
        frame(device, &mut renderer, queue).release(device);
    }
    let shipping = host_buffers_over_a_ring(&recorder, device, &mut renderer, queue);
    switch.set(i64::from(ssao::SLICE_COUNT_MAX));
    let asked = host_buffers_over_a_ring(&recorder, device, &mut renderer, queue);
    assert_eq!(
        shipping.keys().collect::<Vec<_>>(),
        asked.keys().collect::<Vec<_>>(),
        "the two batches must write the same buffers, or they are not comparable",
    );

    // Which bytes moving the count alone is allowed to move, asked of
    // `SsaoParams::to_bytes` rather than written here as an offset: the
    // block's layout is `crcbl_shaders::ssao`'s, and a field inserted ahead
    // of the count would leave a number spelled here pointing at the radius.
    let block_of = |slices| {
        ssao::SsaoParams {
            inv_proj: [0.0; 16],
            proj: [0.0; 16],
            inv_view: [0.0; 16],
            radius: 0.0,
            slices,
            intensity: ssao::INTENSITY_DEFAULT,
            bent_normals: crate::ssao::bent_normals(),
        }
        .to_bytes()
    };
    let at_shipping = block_of(ssao::SLICE_COUNT_DEFAULT);
    let at_max = block_of(ssao::SLICE_COUNT_MAX);
    let count_word: Vec<usize> = (0..ssao::PARAMS_SIZE)
        .filter(|at| at_shipping[*at] != at_max[*at])
        .collect();

    let mut moved = 0;
    for (handle, before) in &shipping {
        let after = &asked[handle];
        if before == after {
            continue;
        }
        moved += 1;
        let mut only_the_count = before.clone();
        for at in &count_word {
            assert_eq!(
                before[*at], at_shipping[*at],
                "buffer {handle} differs between the batches but did not go in holding the \
                 shipping slice count, so this is some other write moving",
            );
            only_the_count[*at] = at_max[*at];
        }
        assert_eq!(
            after, &only_the_count,
            "buffer {handle} moved somewhere other than the slice count's word: the setting \
             is perturbing a block it has no business in",
        );
    }
    assert_eq!(
        moved, FRAMES_IN_FLIGHT,
        "`r_ssao_slices 4` must reach every slot of the occlusion ring; a count that moved \
         none of them is a console variable no rendered frame reads",
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **The debug draw layer costs a frame nothing until something is appended
/// *and* the console switch is on, and then it is the pass immediately
/// before the tonemap.**
///
/// Four claims, and each is a separate way to get this wrong.
///
/// * **Off by default** is what keeps every golden image in the workspace
///   where it was blessed.
/// * **A segment appended while the switch is off records nothing**, so a
///   system may append unconditionally.
/// * **The switch on with an empty buffer records nothing either** — this is
///   the "costs nothing when empty" claim as a check rather than a sentence:
///   the compiled pass list is compared whole against the frame drawn before
///   the layer was switched on, so a pass that clears, blits or barriers
///   anything would show up here.
/// * **Before the tonemap**, which is the overlay rule of
///   `docs/rendering.md` and the opposite of the ground grid above.
///   Recorded a line later it would draw into the display-space target and
///   be free of the exposure, which compiles and draws lines and is the
///   wrong picture.
///
/// And the fifth, which is what "immediate mode" means: the frame *after*
/// the one that appended records nothing again, because
/// [`ForwardRenderer::begin_frame`] cleared the buffer.
///
/// The whole list is compared rather than its length, for the ground grid
/// test's reason: one more pass is satisfied by gaining the wrong one.
///
/// **This test owns `r_debug_draw` for its duration**, through
/// [`debug_draw_switch`]: a plain `cargo test` run shares one process
/// between tests, so the two checks here that move it have to take turns.
/// `cargo nextest`, which CI runs, gives each a process of its own and needs
/// none of it.
#[test]
fn the_debug_draw_layer_is_off_by_default_and_lands_before_the_tonemap() {
    let switch = debug_draw_switch();
    let _blurs = ssao_blur_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    assert!(
        !crate::DebugDraw::enabled(),
        "the layer must be off before anything switches it on, or every claim below is \
         about a different default"
    );
    let off = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        !off.contains(&"debug-draw".to_string()),
        "the layer must not be in a frame nobody switched it on for: {off:#?}"
    );

    renderer
        .debug_draw()
        .line(Vec3::ZERO, Vec3::X, [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT),
        off,
        "a segment appended while the switch is off must record no pass"
    );

    switch.set(true);
    assert_eq!(
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT),
        off,
        "the switch on with an empty buffer must record the frame the layer's absence would"
    );

    renderer
        .debug_draw()
        .aabb(-Vec3::ONE, Vec3::ONE, [0.0, 1.0, 0.0, 1.0]);
    let on = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let mut expected = off.clone();
    let tonemap = expected
        .iter()
        .position(|label| label == "tonemap")
        .expect("a frame has to reach the swapchain");
    expected.insert(tonemap, "debug-draw".to_string());
    assert_eq!(
        on, expected,
        "the layer must be the one pass gained, and it must sit before the tonemap"
    );

    assert_eq!(
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT),
        off,
        "the buffer is immediate mode: the frame after the one that appended must record \
         nothing"
    );

    switch.set(false);
    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The debug draw layer's own call is counted in the frame's draws.**
///
/// [`ForwardRenderer::counters`]' draw count is compared against the
/// commands the null backend actually recorded, which is the same instrument
/// `the_forward_counters_are_the_recorded_draws_and_admit_what_they_cannot_know`
/// uses — so a layer whose line list was recorded and not counted fails here
/// rather than quietly making every panel's draw row one short.
///
/// Both directions are asserted: the frame that drew a segment records one
/// more draw than the frame before it, *and* the counter moved by the same
/// one. A count wired to a constant satisfies neither.
///
/// It owns `r_debug_draw` for its duration, on
/// `the_debug_draw_layer_is_off_by_default_and_lands_before_the_tonemap`'s
/// terms.
#[test]
fn the_debug_draw_layers_call_is_counted_in_the_frames_draws() {
    let switch = debug_draw_switch();
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    // A different sun in each of the two frames, so both of them redraw the
    // shadow atlas: the claim below is that the layer's own call is the one
    // draw the second frame gained, and a second frame that cached its
    // atlas would have lost the atlas's draws at the same time. See
    // [`moving_sun`].
    let quiet = frame_moving_the_sun(device, &mut renderer, queue, 0);
    let without = renderer.counters().draws;
    assert_eq!(
        without,
        recorded_draws(&recorder) as u64,
        "the counter and the frame's recorded draws disagree before the layer draws at all"
    );
    quiet.release(device);

    switch.set(true);
    renderer
        .debug_draw()
        .line(Vec3::ZERO, Vec3::X, [1.0, 1.0, 1.0, 1.0]);
    let drawn = frame_moving_the_sun(device, &mut renderer, queue, 1);
    let with = renderer.counters().draws;
    assert_eq!(
        with,
        without + 1,
        "the layer records one draw, so the count has to move by one"
    );
    assert_eq!(
        recorded_draws(&recorder) as u64,
        without + with,
        "the two frames' recorded draws and the two counts disagree, so the layer's call is \
         counted somewhere it was not recorded or recorded somewhere it was not counted"
    );

    switch.set(false);
    drawn.finish(device, renderer);
    recorder.assert_valid();
}

/// **The depth-only passes run the depth-only entry point, and the colour
/// pass does not.**
///
/// Topic 43 §2 split the vertex pool so a pass
/// that wants a clip position and no more could fetch stream 0 alone, and
/// [`MeshModules::depth_pipeline`] naming `mesh.slang`'s `depthVertexMain`
/// is the whole of how that split is spent. **Nothing else in the tree sees
/// it.** `crcbl_shaders::mesh`'s
/// `the_depth_entry_point_fetches_the_position_stream_alone` reads the
/// compiled artifact and would pass with the entry point built and unused;
/// no golden moves, because the two stages compute the same clip position on
/// purpose; the render graph records a legal frame either way; and the
/// measured price says nothing — pointing this pipeline back at `vertexMain`
/// cost the depth prepass about a tenth more on lavapipe and nothing to
/// three figures on an RX 7900 XTX, measured 2026-08-31. So the wiring is
/// asserted here, against the reference backend, which records the entry
/// point a pipeline names precisely so this question has an answer.
///
/// **Both halves, so the check is shown to discriminate.** A lookup that
/// answered `depthVertexMain` for every pipeline would satisfy the first
/// assertion alone, and the colour pipeline is the one that must *not* have
/// moved. The labels are the descriptors' own and are what the two are told
/// apart by, so a renamed pipeline fails at the `expect` rather than
/// silently matching nothing.
#[test]
fn the_depth_pipeline_names_the_depth_only_vertex_stage_and_the_colour_one_does_not() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    // A masked row, so the build compiles the cutout shape the third
    // assertion reads — a scene that masks nothing gets none.
    let mut scene = scene::demo();
    scene.materials[DEMO_UNTINTED].flags = mesh::GpuMaterial::ALPHA_MODE_MASK;
    let renderer =
        ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, &scene).expect("built");
    // A mesh stage has no vertex entry point to name, and this whole rung is
    // about the raster arm — see [`MeshModules::depth_pipeline`]. The null
    // preset reports no `Features::MESH_SHADER`, so this is what it built;
    // asserted rather than assumed, because a preset that grew the feature
    // would leave every assertion below looking for pipelines that do not
    // exist.
    assert_ne!(
        renderer.geometry_path(),
        crcbl_hal::GeometryPath::MeshShader,
        "this device built a mesh-shader path, whose geometry stage names no vertex \
         entry point at all"
    );

    let pipelines = recorder.graphics_pipeline_vertex_entries();
    let entry_of = |label: &str| -> String {
        let found: Vec<&str> = pipelines
            .iter()
            .filter(|(name, _)| name.as_deref() == Some(label))
            .map(|(_, entry)| entry.as_str())
            .collect();
        assert_eq!(
            found.len(),
            1,
            "the renderer built {} pipeline(s) labelled `{label}`, out of {pipelines:?}",
            found.len()
        );
        found[0].to_owned()
    };

    assert_eq!(
        entry_of("shadow cascade"),
        "depthVertexMain",
        "the shadow atlas and the depth prepass share this pipeline, and it is the one \
         that reads the position stream alone"
    );
    assert_eq!(
        entry_of("forward mesh"),
        "vertexMain",
        "the colour pass needs every attribute the depth pass skips, so it is the entry \
         point that reads a whole vertex"
    );
    assert_eq!(
        entry_of("shadow cascade masked"),
        "vertexMain",
        "the cutout twin has to read a whole vertex: the UV it samples the mask from lives \
         in the attribute region `depthVertexMain` exists not to read"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **A masked material moves that mesh's depth draws onto the cutout
/// pipeline, and moves nothing else.**
///
/// The mechanism is which pipeline handle the recorded stream binds and
/// which buckets' indirect calls follow each bind — the wireframe test's
/// observable, for the same reason: a field saying a mode was read would
/// prove the flag was read, not that the frame changed.
///
/// Four claims, and each rules out a different way of passing wrongly:
///
/// * a scene with nothing masked binds the vertex-only pipeline and
///   **never** the cutout one, which is the "an opaque frame costs what it
///   always did" claim at the level a null device can see it;
/// * a scene with one masked row binds **both** in the depth prepass and
///   both in the shadow atlas — a per-frame choice binds one or the other,
///   never the pair;
/// * the calls following each bind are exactly that mode's buckets, in
///   bucket order, read off the argument offsets the draws name. A split
///   that bound both pipelines and drew every bucket under each would
///   satisfy the claim above and double the frame's draws;
/// * and folding the two handles together — then collapsing the runs of
///   equal binds the fold creates — leaves the two frames' bind streams
///   **equal**, so the colour pass, the tile clears and the reflective
///   shadow map are all where they were. A change that had also moved the
///   colour pass would satisfy the first three and fail this.
///
/// The two scenes differ in one flags word and nothing else.
#[test]
fn a_masked_material_moves_its_own_meshs_depth_draws_onto_the_cutout_pipeline() {
    use crcbl_hal::null::Command;

    // The occlusion blur count is a process-global console variable and a
    // frame binds one pipeline per blur, so a concurrent test moving it
    // would put a bind in one of these frames and not the other — the
    // wireframe test's hazard exactly.
    let _blurs = ssao_blur_switch();

    let masked_scene = {
        let mut scene = crate::scene::demo();
        scene.materials[DEMO_UNTINTED].flags = crcbl_shaders::mesh::GpuMaterial::ALPHA_MODE_MASK;
        scene
    };

    /// What one scene's frame reveals: the bucket count and each bucket's
    /// mode, how often each depth pipeline was bound, the (pipeline, bucket)
    /// pairs the depth prepass and the shadow atlas recorded, and the whole
    /// bind stream with the two depth handles folded into one.
    struct Recorded {
        modes: Vec<u32>,
        cutouts: usize,
        plains: usize,
        prepass: Vec<(bool, u32)>,
        atlas: Vec<(bool, u32)>,
        folded: Vec<String>,
    }

    // One frame each, from two renderers rather than two frames from one:
    // a bucket table is fixed at build, and two builds keep the frames'
    // shadow-atlas state identical — both are a first frame.
    let bound = |scene: &crate::scene::SceneDesc<'_>| -> Recorded {
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let mut renderer =
            ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, scene)
                .expect("the null backend accepts the demo description");
        place_cube(&mut renderer, Mat4::IDENTITY);
        let imported = swapchain_image(device);
        let mut pool = crate::TransientPool::new();
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("alpha mask lap"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
        encoder.finish().expect("recording succeeded");
        let plain = renderer.shadow_pipeline.single;
        // `None` for the opaque scene, which builds no cutout shape at all
        // and so can bind none — the comparisons below read it as such.
        let cutout = renderer.depth_masked_pipeline.map(|masked| masked.single);
        assert_ne!(
            Some(plain),
            cutout,
            "the two depth pipelines have to be two objects, or nothing below discriminates"
        );
        // Which bucket a draw is, recovered from the argument offset it
        // names — the offsets are the renderer's own accessor, so a call
        // pointing at the wrong bucket has no entry here at all.
        let bucket_of = |args_offset: u64| -> u32 {
            (0..u32::try_from(renderer.bucket_constants.len()).expect("a few buckets"))
                .find(|bucket| renderer.primary.draws.args_offset(*bucket) == args_offset)
                .unwrap_or_else(|| {
                    panic!("a draw read its arguments at {args_offset}, which is no bucket's")
                })
        };
        // Per depth pass: the pipeline in force at each indirect call and
        // the bucket that call drew, in the order they were recorded.
        let pass_calls = |label: &str| -> Vec<(bool, u32)> {
            let mut current = None;
            let mut out = Vec::new();
            for command in commands_in_pass(&recorder, label) {
                match command {
                    Command::BindGraphicsPipeline(handle) => current = Some(handle),
                    Command::DrawIndexedIndirectCount(draw) => {
                        let handle = current.expect("a draw follows a pipeline bind");
                        assert!(
                            handle == plain || Some(handle) == cutout,
                            "a depth pass drew under a pipeline that is neither depth one"
                        );
                        out.push((Some(handle) == cutout, bucket_of(draw.args_offset)));
                    }
                    _ => {}
                }
            }
            out
        };
        let prepass = pass_calls("depth-prepass");
        let atlas = pass_calls("shadow");
        let binds: Vec<GraphicsPipelineHandle> = recorder
            .commands()
            .iter()
            .filter_map(|command| match command {
                Command::BindGraphicsPipeline(handle) => Some(*handle),
                _ => None,
            })
            .collect();
        let cutouts = binds
            .iter()
            .filter(|handle| Some(**handle) == cutout)
            .count();
        let plains = binds.iter().filter(|handle| **handle == plain).count();
        let labels = graphics_pipeline_labels(&recorder);
        let mut folded: Vec<String> = Vec::with_capacity(binds.len());
        for handle in binds {
            let handle = if Some(handle) == cutout {
                plain
            } else {
                handle
            };
            let handle = labels[handle.index() as usize].clone();
            // The fold turns the masked frame's `plain, cutout` pair into
            // `plain, plain`; collapsing a run of equal binds is what makes
            // the two streams comparable without hiding a bind of anything
            // else, since no pass in either frame binds two *different*
            // pipelines that the fold could bring together.
            if folded.last() != Some(&handle) {
                folded.push(handle);
            }
        }
        let modes = renderer.bucket_modes.clone();
        renderer.destroy(device);
        recorder.assert_valid();
        Recorded {
            modes,
            cutouts,
            plains,
            prepass,
            atlas,
            folded,
        }
    };

    let opaque = bound(&crate::scene::demo());
    let masked = bound(&masked_scene);

    assert_eq!(
        opaque.cutouts, 0,
        "a scene with nothing masked must never bind the cutout pipeline"
    );
    assert!(
        opaque.plains > 0,
        "a scene with nothing masked must bind the vertex-only pipeline, or the assertion \
         above is about a frame with no depth pass in it"
    );
    assert!(
        opaque.modes.iter().all(|mode| *mode == 0),
        "and every one of its buckets is opaque: {:?}",
        opaque.modes
    );
    assert_eq!(
        opaque.prepass.iter().filter(|(cutout, _)| *cutout).count(),
        0,
        "so no opaque draw is recorded under the cutout pipeline"
    );

    assert!(
        masked.cutouts > 0 && masked.plains > 0,
        "a masked scene must bind **both** depth pipelines — {} cutout and {} plain — or \
         the choice is still per frame",
        masked.cutouts,
        masked.plains
    );
    // What each depth pass should have recorded: every opaque bucket under
    // the plain pipeline in bucket order, then every masked one under the
    // cutout, which is the partition order `depth_partitions` lays down.
    let want: Vec<(bool, u32)> = [false, true]
        .into_iter()
        .flat_map(|cutout| {
            masked
                .modes
                .iter()
                .enumerate()
                .filter(move |(_, mode)| {
                    (**mode == crcbl_shaders::mesh::GpuMaterial::ALPHA_MODE_MASK) == cutout
                })
                .map(move |(bucket, _)| (cutout, u32::try_from(bucket).expect("a few buckets")))
        })
        .collect();
    assert!(
        want.iter().any(|(cutout, _)| *cutout) && want.iter().any(|(cutout, _)| !*cutout),
        "the masked demo has to hold buckets of both modes, or this compares one partition \
         against itself: {:?}",
        masked.modes
    );
    assert_eq!(
        masked.prepass, want,
        "the depth prepass must record each bucket once, under the pipeline its own mode \
         asked for"
    );
    // The atlas draws every bucket once per occupied view, and the
    // partition is **outside** the view loop — one pipeline bind covers
    // every view of that mode — so its stream is each partition's bucket
    // list repeated once per view.
    let views = masked.atlas.len() / want.len();
    assert!(
        views > 0 && masked.atlas.len() % want.len() == 0,
        "the shadow atlas recorded {} calls over {} buckets, which is not a whole number \
         of views",
        masked.atlas.len(),
        want.len()
    );
    let mut atlas_want: Vec<(bool, u32)> = Vec::with_capacity(masked.atlas.len());
    for cutout in [false, true] {
        let partition: Vec<(bool, u32)> = want
            .iter()
            .copied()
            .filter(|(mode, _)| *mode == cutout)
            .collect();
        for _ in 0..views {
            atlas_want.extend_from_slice(&partition);
        }
    }
    assert_eq!(
        masked.atlas, atlas_want,
        "and every shadow view draws both partitions, each under its own pipeline"
    );

    assert_eq!(
        masked.folded, opaque.folded,
        "the frame gained or lost a pipeline bind beyond the cutout twin beside a plain one"
    );
}

/// **A double-sided material moves every pass's draws for its own buckets
/// onto the `CullMode::None` twins, and moves nothing else.**
///
/// [`a_masked_material_moves_its_own_meshs_depth_draws_onto_the_cutout_pipeline`]'s
/// claim for glTF's other mode, and it is wider by construction: an alpha
/// mask is cut inside a fragment stage, so only the two depth-only passes
/// route around it, while a cull mode is a pipeline state and **every** pass
/// that draws the surface has to route around it — the colour pass, both
/// depth passes and the two reflective shadow maps.
///
/// So this walks the whole recorded stream rather than two named passes:
/// every render pass that recorded an indirect draw is read back as the
/// (side, bucket) pairs it recorded, and each of the four claims below is
/// about all of them at once.
///
/// * a scene with nothing double-sided binds **no** cull-none twin
///   anywhere, which is the "an all-single-sided frame costs what it always
///   did" claim at the level a null device can see it;
/// * a scene with one double-sided row binds a twin in every pass that
///   draws — a frame that had only routed the colour pass would satisfy
///   nothing below, and one that had only routed the depth passes would
///   draw a surface the prepass wrote no depth for;
/// * the calls following each bind are exactly that side's buckets, in
///   bucket order. A split that bound both pipelines and drew every bucket
///   under each would satisfy the claim above and double the frame's draws;
/// * and folding each twin onto the pipeline it is a twin of — then
///   collapsing the runs of equal binds the fold creates — leaves the two
///   frames' bind streams **equal**, so nothing else in the frame moved.
///
/// The two scenes differ in one flags word and nothing else.
///
/// [`a_masked_material_moves_its_own_meshs_depth_draws_onto_the_cutout_pipeline`]: fn@a_masked_material_moves_its_own_meshs_depth_draws_onto_the_cutout_pipeline
#[test]
fn a_double_sided_material_moves_every_passs_draws_onto_the_cull_none_twins() {
    use crcbl_hal::null::Command;

    // The occlusion blur count is a process-global console variable and a
    // frame binds one pipeline per blur — the masked test's hazard exactly.
    let _blurs = ssao_blur_switch();

    // **A scene whose probes ask to be updated**, because the reflective
    // shadow maps are recorded by a volume rather than by an effect bit —
    // and they are two of the five passes this claim is about. The demo's
    // empty grid records neither, which would leave the widest half of the
    // routing unchecked.
    let scene_with_probes = || {
        let mut scene = crate::scene::demo();
        scene.capacities.probes = 1;
        scene.probes = crate::scene::ProbeGrid {
            volume: crcbl_shaders::probe::ProbeVolume {
                origin: [0.0; 3],
                inv_spacing: [1.0; 3],
                counts: [1, 1, 1],
                levels: 1,
                steps: crcbl_shaders::probe::ProbeSteps::default(),
            },
            probes: vec![crcbl_shaders::probe::GpuProbe::ZERO],
            update: ProbeUpdate::EveryFrame,
        };
        scene
    };
    let single_scene = scene_with_probes();
    let double_scene = {
        let mut scene = scene_with_probes();
        scene.materials[DEMO_UNTINTED].flags = crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED;
        scene
    };

    /// What one scene's frame reveals: each bucket's mode, how often a
    /// cull-none twin was bound at all, every drawing pass's (side, bucket)
    /// pairs in record order, and the whole bind stream with each twin
    /// folded onto the pipeline it twins.
    struct Recorded {
        modes: Vec<u32>,
        twins_bound: usize,
        passes: Vec<(String, Vec<(bool, u32)>)>,
        folded: Vec<String>,
    }

    // One frame each, from two renderers rather than two frames from one, on
    // the masked test's terms: a bucket table is fixed at build, and two
    // builds keep both frames a first frame.
    let bound = |scene: &crate::scene::SceneDesc<'_>| -> Recorded {
        let (recorder, device, queue) = open();
        let device = device.as_ref();
        let mut renderer =
            ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, scene)
                .expect("the null backend accepts the demo description");
        assert!(
            !renderer.emit.is_mesh(),
            "this preset built a mesh-shader path, whose draws carry no argument offset to \
             recover a bucket from"
        );
        place_cube(&mut renderer, Mat4::IDENTITY);
        // **One shadowed spot**, so the punctual reflective shadow map has a
        // face to draw into: the pass is recorded on every frame but its
        // view loop is empty without one, and an empty loop records no draw
        // for the claim below to be about.
        renderer.set_lights(&[crate::Light::Spot(crate::SpotLight {
            position: Vec3::new(0.0, 2.0, 0.0),
            radius: 8.0,
            color: Vec3::splat(4.0),
            direction: Vec3::NEG_Y,
            inner_angle: 0.3,
            outer_angle: 0.6,
            fill: false,
        })]);
        let imported = swapchain_image(device);
        let mut pool = crate::TransientPool::new();
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("double sided lap"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), None)
            .expect("the graph executed");
        encoder.finish().expect("recording succeeded");

        // Every twin and the pipeline it twins, so a bind can be reported as
        // a side and folded back. Asserted distinct, or nothing here
        // discriminates.
        // The scene masks nothing, so it built no cutout shape to twin.
        assert_eq!(renderer.depth_masked_pipeline, None);
        let sided: Vec<SidedPipelines> = [
            Some(renderer.mesh_pipeline),
            Some(renderer.shadow_pipeline),
            renderer.rsm_pipeline,
        ]
        .into_iter()
        .flatten()
        .collect();
        for pair in &sided {
            assert_ne!(
                Some(pair.single),
                pair.double,
                "a pipeline and its cull-none twin have to be two objects"
            );
        }
        let twin_of = |handle: GraphicsPipelineHandle| -> Option<GraphicsPipelineHandle> {
            sided
                .iter()
                .find(|pair| pair.double == Some(handle))
                .map(|pair| pair.single)
        };
        let bucket_of = |args_offset: u64| -> u32 {
            (0..u32::try_from(renderer.bucket_constants.len()).expect("a few buckets"))
                .find(|bucket| renderer.primary.draws.args_offset(*bucket) == args_offset)
                .unwrap_or_else(|| {
                    panic!("a draw read its arguments at {args_offset}, which is no bucket's")
                })
        };

        let mut passes: Vec<(String, Vec<(bool, u32)>)> = Vec::new();
        let labels = graphics_pipeline_labels(&recorder);
        let mut folded: Vec<String> = Vec::new();
        let mut twins_bound = 0usize;
        let mut current: Option<GraphicsPipelineHandle> = None;
        let mut label: Option<String> = None;
        let mut calls: Vec<(bool, u32)> = Vec::new();
        let commands = recorder.commands();
        for command in &commands {
            match command {
                Command::BeginRenderPass { label: name, .. } => {
                    label = name.clone();
                    calls = Vec::new();
                }
                Command::EndRenderPass => {
                    if !calls.is_empty() {
                        passes.push((
                            label.clone().expect("every pass here is labelled"),
                            std::mem::take(&mut calls),
                        ));
                    }
                }
                Command::BindGraphicsPipeline(handle) => {
                    current = Some(*handle);
                    if twin_of(*handle).is_some() {
                        twins_bound += 1;
                    }
                    // The fold turns a `single, double` pair into
                    // `single, single`; collapsing a run of equal binds is
                    // what makes the two streams comparable without hiding
                    // a bind of anything else.
                    let folded_handle = twin_of(*handle).unwrap_or(*handle);
                    let folded_label = &labels[folded_handle.index() as usize];
                    if folded.last() != Some(folded_label) {
                        folded.push(folded_label.clone());
                    }
                }
                Command::DrawIndexedIndirectCount(draw) => {
                    let handle = current.expect("a draw follows a pipeline bind");
                    calls.push((twin_of(handle).is_some(), bucket_of(draw.args_offset)));
                }
                Command::DrawIndexedIndirect(draw) => {
                    let handle = current.expect("a draw follows a pipeline bind");
                    calls.push((twin_of(handle).is_some(), bucket_of(draw.offset)));
                }
                _ => {}
            }
        }
        let modes = renderer.bucket_modes.clone();
        renderer.destroy(device);
        pool.destroy(device);
        device.destroy_image_view(imported.view);
        device.destroy_image(imported.image);
        recorder.assert_valid();
        Recorded {
            modes,
            twins_bound,
            passes,
            folded,
        }
    };

    let single = bound(&single_scene);
    let double = bound(&double_scene);

    assert_eq!(
        single.twins_bound, 0,
        "a scene with nothing double-sided must never bind a cull-none twin"
    );
    // Named rather than counted, because the claim is that **every** pass
    // that draws the surface routes: a frame that had quietly stopped
    // recording one of them would satisfy a count and leave that pass's
    // routing unchecked for ever.
    let drawing: Vec<&str> = single
        .passes
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    for pass in ["shadow", "depth-prepass", "forward", "rsm", "rsm-punctual"] {
        assert!(
            drawing.contains(&pass),
            "`{pass}` drew nothing in this frame, so its routing is unchecked: {drawing:?}"
        );
    }
    assert!(
        double.twins_bound > 0,
        "a double-sided scene must bind the cull-none twins"
    );
    assert_eq!(
        double
            .passes
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        single
            .passes
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        "the two frames must draw in the same passes, or they are not comparable"
    );

    // What each drawing pass should have recorded: every single-sided bucket
    // under the plain pipeline in bucket order, then every double-sided one
    // under the twin — the partition order `sided_partitions` lays down —
    // repeated once per view for a pass that draws several.
    let want: Vec<(bool, u32)> = [false, true]
        .into_iter()
        .flat_map(|twin| {
            double
                .modes
                .iter()
                .enumerate()
                .filter(move |(_, mode)| {
                    (**mode & crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED != 0) == twin
                })
                .map(move |(bucket, _)| (twin, u32::try_from(bucket).expect("a few buckets")))
        })
        .collect();
    assert!(
        want.iter().any(|(twin, _)| *twin) && want.iter().any(|(twin, _)| !*twin),
        "the double-sided demo has to hold buckets of both sides, or this compares one \
         partition against itself: {:?}",
        double.modes
    );
    for (name, calls) in &double.passes {
        let views = calls.len() / want.len();
        assert!(
            views > 0 && calls.len() % want.len() == 0,
            "`{name}` recorded {} call(s) over {} bucket(s), which is not a whole number of \
             views",
            calls.len(),
            want.len()
        );
        // The partition is **outside** any view loop — one pipeline bind
        // covers every view of that side — so the stream is each partition's
        // bucket list repeated once per view.
        let mut expected: Vec<(bool, u32)> = Vec::with_capacity(calls.len());
        for twin in [false, true] {
            let partition: Vec<(bool, u32)> = want
                .iter()
                .copied()
                .filter(|(side, _)| *side == twin)
                .collect();
            for _ in 0..views {
                expected.extend_from_slice(&partition);
            }
        }
        assert_eq!(
            *calls, expected,
            "`{name}` must record each bucket once per view, under the pipeline its own \
             side asked for"
        );
    }

    assert_eq!(
        double.folded, single.folded,
        "the frame gained or lost a pipeline bind beyond a cull-none twin beside the \
         pipeline it twins"
    );
}

/// **The wireframe view swaps the colour pass's pipeline and nothing else.**
///
/// The mechanism, at the level a null device can observe it: which pipeline
/// handle each pass of the recorded stream binds. A field on the renderer
/// would say only that a flag moved — this says the *frame* moved, and says
/// which part of it did.
///
/// Four claims, and each rules out a different way of passing wrongly:
///
/// * the filled pipeline is bound on a frame nobody asked, and the wireframe
///   one does not exist;
/// * switching on **removes** the filled pipeline from the stream — a second
///   pipeline that was built and never bound would still leave it there;
/// * every other pipeline the frame binds is unchanged, so the depth prepass
///   and the shadow cascades are still filling triangles;
/// * and switching off puts the stream back exactly, so the view is a toggle
///   rather than a one-way door.
#[test]
fn the_wireframe_view_swaps_the_colour_passs_pipeline_and_no_other() {
    use crcbl_hal::null::Command;

    // The pipelines a frame binds include one per occlusion blur, and the
    // blur count is a process-global console variable — so a concurrent
    // test holding `r_ssao_blur_passes` at two adds a bind to one of the
    // frames below and not to the others. It reddened this assertion on
    // 2026-08-31 under a workspace `cargo test`.
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open_with(Features::GPU_DRIVEN | Features::POLYGON_MODE_LINE);
    let device = device.as_ref();
    assert!(
        ForwardRenderer::supports_wireframe(device),
        "this test needs the line fill mode, and asked the device for it",
    );
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    place_demo(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, Mat4::IDENTITY);
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    // The pipelines one frame binds, in record order. Cumulative recorder,
    // so each call takes the tail its own frame added.
    let mut seen = 0usize;
    // A different sun each lap, so the shadow atlas is redrawn in every one
    // of them: the comparison below is "which pipelines did this frame
    // bind", and a lap that cached its atlas would bind the depth-only
    // pipeline one fewer time for a reason that has nothing to do with the
    // wireframe. See [`moving_sun`].
    let mut lap = 0u32;
    let mut pipelines_in_a_frame = |renderer: &mut ForwardRenderer, pool: &mut _| {
        lap += 1;
        renderer
            .begin_frame(device, &Camera::default(), &moving_sun(lap), (64, 48))
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, pool, target, (64, 48));
        let compiled = graph.compile(pool).expect("a legal frame");
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("wireframe lap"),
            queue,
        });
        compiled
            .execute(device, pool, encoder.as_mut(), None)
            .expect("the graph executed");
        encoder.finish().expect("recording succeeded");
        let commands = recorder.commands();
        let bound: Vec<GraphicsPipelineHandle> = commands[seen..]
            .iter()
            .filter_map(|command| match command {
                Command::BindGraphicsPipeline(handle) => Some(*handle),
                _ => None,
            })
            .collect();
        seen = commands.len();
        bound
    };

    let filled = renderer.mesh_pipeline.single;
    let off = pipelines_in_a_frame(&mut renderer, &mut pool);
    assert!(
        off.contains(&filled),
        "a frame nobody asked has to bind the filled pipeline: {off:?}",
    );
    assert!(!renderer.wireframe());
    assert!(
        renderer.wireframe_pipeline.is_none(),
        "the wireframe pipeline must not be built until it is asked for",
    );

    renderer
        .set_wireframe(device, true)
        .expect("a device with the line fill mode builds it");
    assert!(renderer.wireframe());
    let lines = renderer
        .wireframe_pipeline
        .expect("switching on is what builds it")
        .single;
    let on = pipelines_in_a_frame(&mut renderer, &mut pool);
    assert!(
        !on.contains(&filled),
        "the colour pass still bound the filled pipeline: {on:?}",
    );
    assert_eq!(
        on.iter().filter(|handle| **handle == lines).count(),
        1,
        "the wireframe pipeline has to be bound exactly once — by the colour pass: {on:?}",
    );
    let substituted: Vec<GraphicsPipelineHandle> = on
        .iter()
        .map(|handle| if *handle == lines { filled } else { *handle })
        .collect();
    assert_eq!(
        substituted, off,
        "the frame gained or lost a pipeline bind beyond the colour pass's: {on:?} against \
         {off:?}",
    );

    renderer
        .set_wireframe(device, false)
        .expect("switching off builds nothing");
    assert!(!renderer.wireframe());
    assert_eq!(
        pipelines_in_a_frame(&mut renderer, &mut pool),
        off,
        "switching the view off has to put the filled pipeline back, not just stop reporting \
         it",
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The colour pass tests against the prepass's depth instead of clearing
/// and rewriting it, so each pixel is shaded once** — and a wireframe frame
/// does the opposite, because lines do not reproduce a filled prepass.
///
/// Both halves have to hold together or the frame is wrong in one of two
/// ways, so both are asserted here. The attachment alone read-only while the
/// pipeline still wrote would be a pipeline writing to a read-only
/// attachment; the pipeline alone on `GreaterOrEqual` against an attachment
/// this pass had just *cleared* would reject every fragment and draw a black
/// frame. Neither shows up as an error — the first is a validation message
/// on one backend and undefined behaviour on the rest, the second is a
/// picture — which is why the observable is read off the compiled graph and
/// off the pipeline state rather than off a screenshot.
#[test]
fn the_colour_pass_shades_once_per_pixel_against_the_prepasss_depth() {
    let (recorder, device, queue) = open_with(Features::GPU_DRIVEN | Features::POLYGON_MODE_LINE);
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    place_demo(&mut renderer, DEMO_CUBE, DEMO_UNTINTED, Mat4::IDENTITY);
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    // Each pass's depth attachment, off the graph's own dump: the label it
    // was declared under, and the `load`/`store`/`write` triple the backend
    // is handed. A pass with no depth attachment contributes nothing, which
    // is what makes the lookup below a search rather than an index.
    let depth_of = |renderer: &mut ForwardRenderer, pool: &mut _, label: &str| {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, pool, target, (64, 48));
        let dump = graph.compile(pool).expect("a legal frame").dump();
        let mut pass = String::new();
        let mut found = None;
        for line in dump.lines() {
            if let Some(rest) = line.split(" pass \"").nth(1) {
                pass = rest.trim_end_matches('"').to_string();
                if let Some((name, _)) = pass.split_once('"') {
                    pass = name.to_string();
                }
            }
            if pass == label
                && let Some(at) = line.find("depth load=")
            {
                // Without the slot note the dump appends: which physical
                // image the transient landed on is aliasing's business, not
                // this assertion's.
                let role = &line[at..];
                let role = role.split_once(" [").map_or(role, |(head, _)| head);
                found = Some(role.trim().to_string());
            }
        }
        found.unwrap_or_else(|| panic!("no depth attachment on `{label}`:\n{dump}"))
    };

    assert_eq!(
        depth_of(&mut renderer, &mut pool, "depth-prepass"),
        "depth load=Clear store=Store write=yes",
        "the prepass is what puts the depth there, so it clears, writes and keeps it",
    );
    assert_eq!(
        depth_of(&mut renderer, &mut pool, "forward"),
        "depth load=Load store=Store write=no",
        "and the colour pass reads it: a clear here would throw away the prepass and \
         pay for the overdraw again, and a write would be a second pass writing the \
         same values",
    );
    assert_eq!(
        MeshModules::color_depth_stencil(PolygonMode::Fill),
        Some(DepthStencilState {
            format: Format::D32Float,
            depth_write: false,
            depth_compare: CompareOp::GreaterOrEqual,
            stencil: None,
            bias: DepthBias::default(),
        }),
        "and the pipeline agrees with the attachment: equality against the prepass, \
         reachable only through the `OrEqual` under reversed-Z",
    );

    renderer
        .set_wireframe(device, true)
        .expect("this device was asked for the line fill mode");
    assert_eq!(
        depth_of(&mut renderer, &mut pool, "forward"),
        "depth load=Clear store=Store write=yes",
        "a wireframe frame keeps the old shape: `PolygonMode::Line` interpolates depth \
         along the edge rather than across the face, so testing it against a filled \
         prepass rejects most of the wireframe — and *loading* that depth under the \
         writing default's `Greater` would reject all of it",
    );
    assert_eq!(
        MeshModules::color_depth_stencil(PolygonMode::Line),
        MeshModules::depth_stencil(),
        "which is the writing default, the same state the depth-only twin uses",
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A device with no line fill mode is refused, not quietly filled.**
///
/// The failure this rules out is the silent one: a caller who binds a key to
/// this, presses it, and gets the solid frame back with nothing anywhere
/// saying why — which on a model whose silhouette hides its interior is
/// indistinguishable from a wireframe that worked. WebGPU is the real device
/// this happens on; `open`'s null device stands in for it, because
/// [`DeviceDesc::for_adapter`] asks for
/// [`Features::GPU_DRIVEN`] and nothing else.
#[test]
fn a_device_without_the_line_fill_mode_refuses_the_wireframe_rather_than_filling_it() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    assert!(
        !ForwardRenderer::supports_wireframe(device),
        "this device was not asked for the line fill mode, so it must not report it",
    );
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    let refused = renderer
        .set_wireframe(device, true)
        .expect_err("a device without the feature has to say so");
    assert!(
        matches!(
            refused,
            HalError::UnsupportedFeatures { missing } if missing == Features::POLYGON_MODE_LINE
        ),
        "the refusal has to name the feature to go and look up, and is {refused:?}",
    );
    assert!(
        !renderer.wireframe(),
        "a refused request must leave the view off rather than half on",
    );
    assert!(
        renderer.wireframe_pipeline.is_none(),
        "nothing may be left behind by a refusal",
    );
    // And switching *off* is still fine on such a device: it builds nothing.
    renderer
        .set_wireframe(device, false)
        .expect("switching off asks the device for nothing");

    renderer.destroy(device);
    recorder.assert_valid();
}

/// The grid's own full-screen triangle is counted as submitted, and only
/// while it is on.
///
/// [`FrameCounters::instances`] is the "submitted" half of the debug panel's
/// row, and every full-screen pass in the frame contributes one — so a grid
/// that drew and was not counted makes that row disagree with the frame by
/// exactly one triangle, silently.
#[test]
fn the_grids_triangle_is_counted_only_while_it_is_on() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let off = renderer.counters();

    renderer
        .set_ground_grid(device, Some(GridStyle::default()))
        .expect("the null backend builds every pipeline");
    passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let on = renderer.counters();

    assert_eq!(
        on.draws - off.draws,
        FULLSCREEN_DRAWS,
        "the grid records exactly one draw"
    );
    assert_eq!(
        on.instances - off.instances,
        FULLSCREEN_DRAWS,
        "and exactly one submitted instance"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// One frame on a device of its own, under an override switching `off`.
///
/// **A device of its own per arm**, because a [`Recorder`] accumulates for a
/// device's whole life: asking "did the atlas pass draw" of a recorder that
/// has seen two frames answers about both of them, and the arm that matters
/// most here is the one whose answer must be zero.
///
/// Returns what the frame reported and what its atlas pass actually drew.
fn frame_switching_off(off: RenderEffects) -> (FrameCounters, u64, usize) {
    use crcbl_hal::null::Command;

    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let opened = instance
        .create_device(&DeviceDesc::for_adapter(adapter.id))
        .expect("the null backend always opens");
    let device = opened.as_ref();
    let queue = opened.queue(QueueKind::Graphics).expect("always present");
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    // A shadowed light beside the cascades, so the atlas pass has draws to
    // lose rather than being empty either way.
    renderer.set_lights(&[shadowable_spot(-1.0)]);
    // **[`OUTSIDE_THE_DEFAULT`] forced on, then `off` forced off.** The default
    // camera stack leaves both of them out — see
    // [`RenderEffects::DEFAULT_STACK`] — so a control frame built on the
    // default alone would be measuring three effects and calling it five,
    // and their arms below would be switching off something already off.
    // `force` clears the other side, so an arm whose `off` is one of them
    // still resolves to off.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(OUTSIDE_THE_DEFAULT, Some(true))
            .force(off, Some(false)),
        ..EffectRequest::default()
    });

    let recorded = frame(device, &mut renderer, queue);
    assert_eq!(
        renderer.effects(),
        RenderEffects::all().difference(off),
        "the frame must have resolved to the set the request asked for"
    );
    let counters = renderer.counters();
    let instances = renderer.instances.len() as u64;
    let atlas_draws = commands_in_pass(&recorder, "shadow")
        .into_iter()
        .filter(|command| {
            matches!(
                command,
                Command::DrawIndexedIndirect(_)
                    | Command::DrawIndexedIndirectCount(_)
                    | Command::DrawMeshTasksIndirect(_)
            )
        })
        .count();
    assert_eq!(
        counters.draws,
        recorded_draws(&recorder) as u64,
        "the counter and the frame's own recorded stream must agree, whatever is switched off"
    );
    recorded.finish(device, renderer);
    recorder.assert_valid();
    (counters, instances, atlas_draws)
}

/// **A switched-off effect is work the frame did not record**, and a frame
/// that still executes with the placeholder bound in place of what it lost.
///
/// The other half of the pass-list test above, and the half a pass list
/// cannot make: the `shadow` pass is still *there* with shadows off, so the
/// question is whether it drew. That answer comes off the recorded command
/// stream, which is a different instrument from `recorded_draws` — the number
/// under test.
///
/// Executed rather than only compiled, because the occlusion switch changes
/// which image the forward pass has bound. A frame that declared a read of a
/// transient it never created, or bound a view the graph never realised,
/// fails here and compiles perfectly.
#[test]
fn a_switched_off_effect_is_work_the_frame_did_not_record() {
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();
    let (control, instances, atlas_draws) = frame_switching_off(RenderEffects::empty());
    assert!(
        atlas_draws > 0,
        "with shadows on the atlas pass has to draw something, or turning it off means \
         nothing"
    );
    assert_eq!(
        control.instances,
        instances
            + fullscreen_passes(
                RenderEffects::all(),
                TEST_EXTENT,
                false,
                crate::ssao::blur_passes(),
            ) * FULLSCREEN_DRAWS,
        "the control frame submits one triangle per full-screen pass"
    );

    // Each pair is one full-screen triangle per pass, and the atlas is
    // untouched by either.
    for (off, fewer) in [
        (
            RenderEffects::AMBIENT_OCCLUSION,
            u64::from(Ssao::passes(crate::ssao::blur_passes())),
        ),
        // The contact march's one pass, and a constant rather than a
        // function of anything: it has no blur behind it and no chain.
        (
            RenderEffects::CONTACT_SHADOWS,
            u64::from(ContactShadows::PASSES),
        ),
        // The march's two passes and the reductions that feed them, which
        // is what makes this arm's number a function of the extent the way
        // the chain's below is.
        (
            RenderEffects::REFLECTIONS,
            u64::from(Ssr::PASSES) + u64::from(crate::hiz::levels_for(TEST_EXTENT)),
        ),
        // Not a constant, unlike the occlusion pair above: the chain's
        // length is a function of the extent, and this is what it is at
        // `TEST_EXTENT`.
        (
            RenderEffects::BLOOM,
            u64::from(Bloom::passes_for(TEST_EXTENT)),
        ),
    ] {
        let (counters, instances, atlas) = frame_switching_off(off);
        assert_eq!(
            counters.draws,
            control.draws - fewer * FULLSCREEN_DRAWS,
            "{off:?}: the frame must record one draw fewer per pass it did not add"
        );
        assert_eq!(
            counters.instances,
            instances
                + fullscreen_passes(
                    RenderEffects::all().difference(off),
                    TEST_EXTENT,
                    false,
                    crate::ssao::blur_passes(),
                ) * FULLSCREEN_DRAWS,
            "{off:?}: and must not report as submitted a triangle it never submitted"
        );
        assert_eq!(
            atlas, atlas_draws,
            "{off:?}: a screen-space effect must not touch the shadow atlas"
        );
    }

    // Shadows: the atlas pass survives and draws nothing at all, which is
    // the mechanism — a cleared reversed-Z atlas reads as fully lit.
    let (counters, _, atlas) = frame_switching_off(RenderEffects::SHADOWS);
    assert_eq!(
        atlas, 0,
        "with shadows off the atlas pass must record its clear and no draw"
    );
    assert_eq!(
        counters.draws,
        control.draws - atlas_draws as u64,
        "and the frame must record exactly the atlas pass's draws fewer"
    );
}

/// **Every pass the frame records gets a row in the report, except the ones
/// that open no scope.**
///
/// The observable the bound exists for: the samples' hand-picked capacity
/// timed the first eight passes of a fourteen-pass frame and reported eight
/// rows, which reads exactly like a frame that has eight passes. Sized from
/// [`MAX_TIMED_PASSES`](crate::MAX_TIMED_PASSES), the report names every
/// pass the graph compiled, in order — so a bound one short of the frame
/// makes this list short too.
///
/// A [`PassKind::Copy`](crate::graph::PassKind::Copy) is filtered out of the
/// expectation rather than expected to be missing by accident. The seam
/// takes a timestamp only where a pass opens and closes and a copy opens
/// nothing, so `PassTimers` gives it no query pair and no row — a row
/// reading 0.000 ms would be a measurement nobody made.
#[test]
fn every_pass_of_the_frame_gets_a_timing_row() {
    let _blurs = ssao_blur_switch();
    // And the comparison seam, so the frame this checks carries the
    // occlusion chain's second march: `docs/samples.md` asks the
    // comparison fixtures for a *per-technique* cost, and what makes that
    // true is this test's own claim — every pass that opens a scope gets a
    // row — applied to a frame that compares. See `crate::ssao`'s
    // `r_ssao_split`.
    let split = ssao_split_switch();
    split.set(0.5);
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    // `TIMESTAMP_QUERY` is not part of `GPU_DRIVEN` — topic 10's browsers
    // may lack it — so a device that wants timers has to ask for it, and
    // `open` above, which uses `DeviceDesc::for_adapter`, does not.
    let opened = instance
        .create_device(&DeviceDesc {
            label: Some("timed frame"),
            adapter: adapter.id,
            required_features: Features::GPU_DRIVEN,
            optional_features: Features::TIMESTAMP_QUERY,
            compatible_surface: None,
        })
        .expect("the null backend always opens");
    let queue = opened.queue(QueueKind::Graphics).expect("always present");
    let device = opened.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    renderer.set_lights(&[shadowable_spot(-1.0), shadowable_spot(1.0)]);
    let mut timers = crate::PassTimers::new(device, FRAMES_IN_FLIGHT, crate::MAX_TIMED_PASSES)
        .expect("the tier A null adapter has timestamp queries");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();
    let mut recorded = Vec::new();
    let mut compiled_labels = Vec::new();

    // The ring is one slot longer than the frames in flight and resolves a
    // slot only when it comes round again, so the first frame's report is
    // that many frames behind it — see the [`timing`](crate::timing) docs.
    for _ in 0..FRAMES_IN_FLIGHT + 2 {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                (64, 48),
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, (64, 48));
        let compiled = graph.compile(&pool).expect("a legal frame");
        if compiled_labels.is_empty() {
            compiled_labels = compiled
                .passes()
                .iter()
                .filter(|pass| pass.kind() != crate::graph::PassKind::Copy)
                .map(|pass| pass.label().to_string())
                .collect();
        }
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("timed frame"),
            queue,
        });
        compiled
            .execute(device, &mut pool, encoder.as_mut(), Some(&mut timers))
            .expect("the graph executed");
        recorded.push(encoder.finish().expect("recording succeeded"));
    }

    let reported: Vec<&str> = timers
        .latest()
        .passes
        .iter()
        .map(|timing| timing.label.as_str())
        .collect();
    // Anti-vacuity for the seam held above: a frame that did not compare
    // would satisfy the equality below and say nothing about a
    // per-technique cost, because there would be one technique in it.
    for label in ["ssao", "ssao-shipped"] {
        assert!(
            compiled_labels.iter().any(|pass| pass == label),
            "the frame compiled no `{label}` pass, so the seam did not reach it and this \
             test says nothing about a comparison having a cost per side. Its passes: \
             {compiled_labels:?}"
        );
    }
    assert_eq!(
        reported,
        compiled_labels,
        "the report must name every pass the frame compiled that opens a scope, in order \
         — {} of {} timed with a capacity of {}",
        reported.len(),
        compiled_labels.len(),
        timers.capacity()
    );

    timers.destroy(device);
    renderer.destroy(device);
    for commands in recorded {
        device.destroy_command_buffer(commands);
    }
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// One mesh-table entry, decoded from the bytes that reached the device.
fn mesh_entry(
    recorder: &Recorder,
    renderer: &ForwardRenderer,
    id: u32,
) -> crcbl_shaders::mesh::GpuMesh {
    let table = recorder
        .buffer_bytes(renderer.pool.table_buffer())
        .expect("the table is live");
    let at = id as usize * crcbl_shaders::mesh::MESH_ENTRY_STRIDE;
    crcbl_shaders::mesh::GpuMesh::from_bytes(
        table[at..at + crcbl_shaders::mesh::MESH_ENTRY_STRIDE]
            .try_into()
            .expect("one whole entry"),
    )
}

// --- skinning: the seam a caller draws a skinned mesh through -----------

/// A renderer with [`scene::demo`]'s cube reserved for skinning, and a
/// [`Skinning`] built against that renderer's own vertex pool.
struct SkinnedFixture {
    renderer: ForwardRenderer,
    skinning: Skinning,
    skinned: SkinnedMesh,
    palette: Vec<Mat4>,
    bindings: Vec<crcbl_shaders::skinning::SkinBinding>,
}

impl SkinnedFixture {
    fn build(device: &dyn Device, queue: QueueHandle) -> Self {
        Self::build_with_scene(device, queue, &scene::demo())
    }

    /// [`SkinnedFixture::build`] over `scene` in place of
    /// [`scene::demo`], which must hold [`DEMO_CUBE`].
    fn build_with_scene(device: &dyn Device, queue: QueueHandle, scene: &SceneDesc<'_>) -> Self {
        let mut renderer =
            ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, scene)
                .expect("the null backend accepts every descriptor");
        let skinned = renderer
            .reserve_skinned(DEMO_CUBE)
            .expect("a default pool has room for two halves of a cube");
        let skinning = Skinning::new(
            device,
            &crate::skinning::SkinningDesc {
                label: Some("skinned fixture"),
                frames: FRAMES_IN_FLIGHT,
                ranges: 1,
                joints: 1,
                bindings: skinned.vertex_count(),
                // The renderer's own pool, which is the whole of what makes
                // the dispatch's output reachable by its draws.
                vertices: renderer.vertex_buffer(),
                attribute_base: renderer.attribute_base(),
            },
        )
        .expect("the null backend accepts every descriptor");
        let bindings = vec![
            crcbl_shaders::skinning::SkinBinding {
                joints: [0; crcbl_shaders::skinning::JOINTS_PER_VERTEX],
                weights: [1.0, 0.0, 0.0, 0.0],
            };
            skinned.vertex_count() as usize
        ];
        Self {
            renderer,
            skinning,
            skinned,
            palette: vec![Mat4::IDENTITY],
            bindings,
        }
    }

    /// One skinned frame's `begin_skinned_frame`, with this fixture's single
    /// range.
    fn begin(&mut self, device: &dyn Device) {
        let range = self.skinned.skin_range(&self.palette, &self.bindings);
        self.renderer
            .begin_skinned_frame(
                device,
                &mut self.skinning,
                &[range],
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("a legal skinning plan");
    }

    fn destroy(mut self, device: &dyn Device) {
        self.renderer.release_skinned(self.skinned);
        self.skinning.destroy(device);
        self.renderer.destroy(device);
    }
}

/// How many times the host wrote the mesh-table entry `id` names.
fn table_writes(recorder: &Recorder, renderer: &ForwardRenderer, id: u32) -> usize {
    let table = renderer.pool.table_buffer();
    let at = u64::from(id) * crcbl_shaders::mesh::MESH_ENTRY_STRIDE as u64;
    recorder
        .events()
        .into_iter()
        .filter(|event| {
            matches!(
                event,
                crcbl_hal::null::Event::BufferWritten { buffer, offset, .. }
                    if *buffer == table && *offset == at
            )
        })
        .count()
}

/// The record `handle` names, out of the ring buffer **this frame draws
/// from** rather than out of the pool's host mirror.
///
/// A mirror and a buffer that disagree is exactly the defect a re-pointing
/// design can have, so every claim about a skinned instance's bases is read
/// off the bytes a shader would.
fn instance_record(
    recorder: &Recorder,
    renderer: &ForwardRenderer,
    handle: InstanceHandle,
) -> mesh::GpuInstance {
    let buffer = renderer.instances.buffers()[renderer.frame()];
    let bytes = recorder.buffer_bytes(buffer).expect("the ring is live");
    let index = renderer
        .instances
        .index(handle)
        .expect("the object is live") as usize;
    let at = index * mesh::INSTANCE_STRIDE;
    mesh::GpuInstance::from_bytes(
        bytes[at..at + mesh::INSTANCE_STRIDE]
            .try_into()
            .expect("one whole instance"),
    )
}

/// **A skinned primitive takes no mesh-table entry of its own, and nothing
/// rewrites the one it draws through.**
///
/// [`crate::mesh_pool`]'s table is one host-visible buffer rather than a ring
/// precisely because nothing rewrites an entry between frames, so a design
/// that re-pointed an entry at the half a frame writes would be wrong only
/// on the frames that overlap — which is to say invisibly. What alternates
/// instead is a field of the *instance*, and instances go through a ring.
///
/// So a skinned object draws through the source mesh's own entry: the same
/// id [`add_instance`](ForwardRenderer::add_instance) would give it, still
/// carrying the bind pose's base vertex, still written exactly once after
/// four skinned frames. That shared entry is also what lets one mesh be
/// drawn skinned and unskinned in the same frame.
#[test]
fn a_skinned_mesh_takes_no_table_entry_and_rewrites_none() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);

    let bind_pose_id = fixture.renderer.mesh_ids[DEMO_CUBE];
    assert_eq!(
        fixture.skinned.mesh_id(),
        bind_pose_id,
        "a skinned instance names the mesh it was deformed from, so the bucket, the level \
         tables and the bounding box all resolve as the bind pose's"
    );

    let bind_pose = mesh_entry(&recorder, &fixture.renderer, bind_pose_id);
    assert_eq!(
        bind_pose.base_vertex,
        fixture.skinned.input_base(),
        "the entry goes on naming the bind pose the dispatch reads, not either half it \
         writes"
    );
    for parity in 0..2 {
        assert_ne!(
            fixture.skinned.region().base(parity),
            bind_pose.base_vertex,
            "half {parity} must not be the bind pose, which the kernel reads while it \
             writes them"
        );
    }
    assert_ne!(
        fixture.skinned.region().base(0),
        fixture.skinned.region().base(1),
        "the two halves are separate reservations, or the ping-pong is one buffer"
    );

    // Counted before the frames rather than compared against a literal:
    // `MeshPool::new` clears the whole table with one write at offset zero,
    // which lands on this entry too, so the number here is the pool's
    // start-up and not this test's business. What the loop below has to
    // leave alone is whatever it is.
    let writes_before = table_writes(&recorder, &fixture.renderer, bind_pose_id);
    assert!(
        writes_before > 0,
        "the entry was written at least once before any frame ran, or the counter below \
         is counting nothing and the comparison after the frames is vacuous"
    );

    // Four frames, which is two of each parity: enough that a design
    // rewriting an entry per frame would have written four more times.
    let imported = swapchain_image_at(device, TEST_EXTENT);
    let mut pool = crate::TransientPool::new();
    for _ in 0..4 {
        fixture.begin(device);
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        fixture.renderer.add_skinned_passes(
            &mut graph,
            &pool,
            target,
            TEST_EXTENT,
            &fixture.skinning,
        );
        graph.compile(&pool).expect("a legal frame");
    }

    assert_eq!(
        table_writes(&recorder, &fixture.renderer, bind_pose_id),
        writes_before,
        "entry {bind_pose_id} was written again by a skinned frame; the whole reason this \
         table is one buffer rather than a ring is that nothing rewrites an entry between \
         frames"
    );

    fixture.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A skinned object's recorded base vertex follows the parity of the frame
/// it is drawn in**, and it carries the bit that makes a shader read it.
///
/// The other half of the design: the table entry never moves, so what has to
/// alternate is a field of the *instance* — and it has to alternate in the
/// buffer the frame actually draws from, which is why this reads the
/// instance ring's bytes rather than the host's mirror.
///
/// Three claims, and the last two are what stop the first being vacuous. The
/// base must be the one this frame's parity names; the record must carry
/// [`GpuInstance::BASE_VERTEX_OVERRIDE`](mesh::GpuInstance::BASE_VERTEX_OVERRIDE),
/// without which the raster stages read the mesh entry and the field is
/// decoration; and two consecutive frames must have named **different**
/// halves, without which a renderer ignoring the parity entirely would pass.
#[test]
fn a_skinned_draw_carries_the_base_the_frames_dispatch_filled() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    let handle = fixture
        .renderer
        .add_skinned_instance(&SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
            bounds: None,
        })
        .expect("a pool of thousands has room for one object");

    let mut carried = Vec::new();
    for _ in 0..2 {
        fixture.begin(device);
        let parity = fixture.skinning.parity();
        let instance = instance_record(&recorder, &fixture.renderer, handle);
        assert_eq!(
            instance.base_vertex,
            fixture.skinned.region().base(parity),
            "the buffer this frame draws from must carry the base parity {parity} writes"
        );
        assert_eq!(
            instance.flags & mesh::GpuInstance::BASE_VERTEX_OVERRIDE,
            mesh::GpuInstance::BASE_VERTEX_OVERRIDE,
            "without the bit the raster stages resolve the mesh entry's base and this \
             field is never read"
        );
        assert_eq!(
            instance.mesh, fixture.renderer.mesh_ids[DEMO_CUBE],
            "and the record still names the source mesh, which is what its bucket, its \
             levels and its bounding box resolve through"
        );
        carried.push(instance.base_vertex);
    }
    assert_ne!(
        carried[0], carried[1],
        "two consecutive frames must have drawn different halves, or a renderer that \
         ignored the parity entirely would pass this"
    );

    fixture.destroy(device);
    recorder.assert_valid();
}

/// **A skinned object's own box reaches the buffer a frame draws from, and
/// [`ForwardRenderer::set_skinned_bounds`] moves it without moving the
/// object.**
///
/// Read out of the instance ring rather than the host mirror, and put to
/// [`crate::cull::visible_instances`] — the CPU reference the device's cull
/// is held to — so what is asserted is that reference's decision on the
/// bytes a frame uploads: kept while the box is around the origin the
/// camera looks at, culled once the setter moves it thirty metres away,
/// and kept again — in every cull, as a boxless skinned object always is —
/// once the setter takes the box away.
///
/// **And the box is not a move.** The object is moved a metre first, and
/// the box set after the move and before the frame: the record must still
/// say it travelled from where it was, which a box written through
/// [`InstancePool::set`] would overwrite with the transform it already
/// carries.
#[test]
fn a_skinned_box_is_carried_and_moved_without_a_move() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    let near = Aabb {
        min: Vec3::splat(-0.5),
        max: Vec3::splat(0.5),
    };
    let handle = fixture
        .renderer
        .add_skinned_instance(&SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
            bounds: Some(near),
        })
        .expect("a pool of thousands has room for one object");
    let frustum = Frustum::from_view_projection(Camera::default().view_projection(1.0));
    let meshes = fixture.renderer.pool.table_entries();
    let kept = |record: mesh::GpuInstance| {
        !crate::cull::visible_instances(&frustum, &[record], &meshes, 0).is_empty()
    };

    fixture.begin(device);
    let first = instance_record(&recorder, &fixture.renderer, handle);
    assert_ne!(first.flags & mesh::GpuInstance::OWNS_BOUNDS, 0);
    assert_eq!(
        (first.bounds_min, first.bounds_max),
        (near.min.to_array(), near.max.to_array())
    );
    assert!(kept(first), "a box around the origin is in view");

    let stepped = Mat4::from_translation(Vec3::X);
    fixture.renderer.set_skinned_instance(
        handle,
        &SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: stepped,
            bounds: Some(near),
        },
    );
    let far = Aabb {
        min: Vec3::new(29.5, -0.5, -0.5),
        max: Vec3::new(30.5, 0.5, 0.5),
    };
    fixture
        .renderer
        .set_skinned_bounds(handle, Some(far))
        .expect("a finite, ordered box");
    fixture.begin(device);
    let moved = instance_record(&recorder, &fixture.renderer, handle);
    assert_eq!(
        (moved.bounds_min, moved.bounds_max),
        (far.min.to_array(), far.max.to_array())
    );
    assert!(
        !kept(moved),
        "the moved box is off screen, so the object is culled"
    );
    assert_eq!(moved.transform, stepped.to_cols_array());
    assert_eq!(
        moved.previous_transform, first.transform,
        "the box was set after the move, and the record must still say where the \
         object moved from"
    );
    assert_ne!(
        moved.base_vertex, first.base_vertex,
        "the frame still re-pointed the object, and the box survived it"
    );

    fixture
        .renderer
        .set_skinned_bounds(handle, None)
        .expect("no box is always accepted");
    fixture.begin(device);
    let cleared = instance_record(&recorder, &fixture.renderer, handle);
    assert_eq!(cleared.flags & mesh::GpuInstance::OWNS_BOUNDS, 0);
    assert!(
        kept(cleared),
        "without a box the object is in every cull again"
    );

    fixture.destroy(device);
    recorder.assert_valid();
}

/// **A replace takes its description's box**: a box
/// [`ForwardRenderer::set_skinned_bounds`] wrote is gone after a
/// [`ForwardRenderer::set_skinned_instance`] whose description says
/// `None`, and replaced by the description's when it says `Some`. The
/// description is authoritative, which is what a caller placing an object
/// every frame has to know — see `set_skinned_instance`'s docs.
#[test]
fn a_skinned_replace_takes_its_descriptions_box() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    let desc = |bounds| SkinnedInstanceDesc {
        mesh: &fixture.skinned,
        material: DEMO_UNTINTED,
        transform: Mat4::IDENTITY,
        bounds,
    };
    let handle = fixture
        .renderer
        .add_skinned_instance(&desc(None))
        .expect("a pool of thousands has room for one object");
    let set = Aabb {
        min: Vec3::splat(-2.0),
        max: Vec3::splat(2.0),
    };
    let given = Aabb {
        min: Vec3::splat(-1.0),
        max: Vec3::splat(1.0),
    };
    let record =
        |renderer: &ForwardRenderer| renderer.instances.get(handle).expect("the object is live");

    fixture
        .renderer
        .set_skinned_bounds(handle, Some(set))
        .expect("a finite, ordered box");
    assert_ne!(
        record(&fixture.renderer).flags & mesh::GpuInstance::OWNS_BOUNDS,
        0
    );
    fixture.renderer.set_skinned_instance(handle, &desc(None));
    assert_eq!(
        record(&fixture.renderer).flags & mesh::GpuInstance::OWNS_BOUNDS,
        0,
        "a description with no box takes the set box away"
    );

    fixture
        .renderer
        .set_skinned_bounds(handle, Some(set))
        .expect("a finite, ordered box");
    fixture
        .renderer
        .set_skinned_instance(handle, &desc(Some(given)));
    let replaced = record(&fixture.renderer);
    assert_ne!(replaced.flags & mesh::GpuInstance::OWNS_BOUNDS, 0);
    assert_eq!(
        (replaced.bounds_min, replaced.bounds_max),
        (given.min.to_array(), given.max.to_array()),
        "a description with a box replaces the set one with its own"
    );

    fixture.begin(device);
    fixture.destroy(device);
    recorder.assert_valid();
}

/// **A box the culls could not read is refused at the boundary**: an
/// inverted one and one with a `NaN` or an infinite corner are
/// [`InstancePoolError::InvalidBounds`] from
/// [`ForwardRenderer::add_skinned_instance`] and from
/// [`ForwardRenderer::set_skinned_bounds`], neither of which writes
/// anything, and a panic naming the box from
/// [`ForwardRenderer::set_skinned_instance`], which has no `Result` — while
/// a degenerate box, a single point, is a box and is accepted.
#[test]
fn an_unusable_skinned_box_is_refused() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    let desc = |bounds| SkinnedInstanceDesc {
        mesh: &fixture.skinned,
        material: DEMO_UNTINTED,
        transform: Mat4::IDENTITY,
        bounds: Some(bounds),
    };
    let unusable = [
        Aabb {
            min: Vec3::new(1.0, -1.0, -1.0),
            max: Vec3::new(-1.0, 1.0, 1.0),
        },
        Aabb {
            min: Vec3::new(-1.0, f32::NAN, -1.0),
            max: Vec3::ONE,
        },
        Aabb {
            min: Vec3::splat(-1.0),
            max: Vec3::new(1.0, 1.0, f32::INFINITY),
        },
    ];
    let live = fixture.renderer.instances.live().len();
    for bounds in unusable {
        let refused = fixture.renderer.add_skinned_instance(&desc(bounds));
        assert!(
            matches!(refused, Err(InstancePoolError::InvalidBounds { .. })),
            "{bounds:?} was not refused by name: {refused:?}"
        );
    }
    assert_eq!(
        fixture.renderer.instances.live().len(),
        live,
        "a refused object takes no slot"
    );

    let point = Aabb {
        min: Vec3::ONE,
        max: Vec3::ONE,
    };
    let handle = fixture
        .renderer
        .add_skinned_instance(&desc(point))
        .expect("a single point is a box");
    for bounds in unusable {
        let refused = fixture.renderer.set_skinned_bounds(handle, Some(bounds));
        assert!(
            matches!(refused, Err(InstancePoolError::InvalidBounds { .. })),
            "set_skinned_bounds did not refuse {bounds:?} by name: {refused:?}"
        );
        let skinned = &fixture.skinned;
        let renderer = &mut fixture.renderer;
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            renderer.set_skinned_instance(
                handle,
                &SkinnedInstanceDesc {
                    mesh: skinned,
                    material: DEMO_UNTINTED,
                    transform: Mat4::IDENTITY,
                    bounds: Some(bounds),
                },
            );
        }));
        assert!(panicked.is_err(), "set_skinned_instance wrote {bounds:?}");
    }
    let kept = fixture
        .renderer
        .instances
        .get(handle)
        .expect("the object is live");
    assert_eq!(
        (kept.bounds_min, kept.bounds_max),
        (point.min.to_array(), point.max.to_array()),
        "a refused box leaves the one before it in place"
    );

    fixture.begin(device);
    fixture.destroy(device);
    recorder.assert_valid();
}

/// **A skinned object's record names the half the frame before it filled**,
/// and it starts at rest.
///
/// The other half of a skinned motion vector. The base above is where a
/// fragment *is*; this is where it *was*, and without it the geometry stages
/// put the previous transform through this frame's deformed vertex — so a
/// limb that swung reports the motion of the body it hangs off. See
/// [`GpuInstance::previous_base_vertex`](mesh::GpuInstance::previous_base_vertex).
///
/// Four claims, and the first and last are what stop the middle two being a
/// restatement of the parity:
///
/// * the **first** frame of a fresh object writes the base it draws out of,
///   because the other half holds whatever its reservation came with and a
///   motion vector against undefined vertices is worse than no motion;
/// * the frames after it write
///   [`SkinnedRegion::previous_base`](crate::skinning::SkinnedRegion::previous_base),
///   which must also **differ** from the base they draw out of — a renderer
///   that wrote the current base into both lanes would satisfy every "it is
///   a legal base" reading of this and leave every skinned instance at rest;
/// * and moving the object onto a **different region** puts it back at rest
///   for one frame, because the halves it now names are two runs it has
///   never been drawn out of.
#[test]
fn a_skinned_draw_carries_the_previous_half_and_starts_at_rest() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    let handle = fixture
        .renderer
        .add_skinned_instance(&SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
            bounds: None,
        })
        .expect("a pool of thousands has room for one object");

    for frame in 1..=3u32 {
        fixture.begin(device);
        let parity = fixture.skinning.parity();
        let instance = instance_record(&recorder, &fixture.renderer, handle);
        assert_eq!(
            instance.base_vertex,
            fixture.skinned.region().base(parity),
            "frame {frame} must draw out of the half parity {parity} fills"
        );
        if frame == 1 {
            assert_eq!(
                instance.previous_base_vertex, instance.base_vertex,
                "a fresh object has no previous deformation, so its first frame owes rest \
                 rather than a half no dispatch has written"
            );
        } else {
            assert_eq!(
                instance.previous_base_vertex,
                fixture.skinned.region().previous_base(parity),
                "frame {frame} must subtract against the half the frame before it filled"
            );
            assert_ne!(
                instance.previous_base_vertex, instance.base_vertex,
                "frame {frame} named one half twice, which is every skinned fragment at \
                 rest however far its surface moved"
            );
        }
    }

    // The same object, moved onto a region it has never been drawn out of:
    // both halves are runs no dispatch of this object's has filled, so the
    // rule that put the first frame at rest applies again.
    let second = fixture
        .renderer
        .reserve_skinned(DEMO_CUBE)
        .expect("a default pool has room for two more halves of a cube");
    assert_ne!(
        second.region().base(0),
        fixture.skinned.region().base(0),
        "the second reservation is the same two runs as the first, so nothing below is \
         about a change of region at all"
    );
    fixture.renderer.set_skinned_instance(
        handle,
        &SkinnedInstanceDesc {
            mesh: &second,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
            bounds: None,
        },
    );

    for frame in 1..=2u32 {
        fixture.begin(device);
        let parity = fixture.skinning.parity();
        let instance = instance_record(&recorder, &fixture.renderer, handle);
        assert_eq!(
            instance.base_vertex,
            second.region().base(parity),
            "frame {frame} after the move must draw out of the new region"
        );
        if frame == 1 {
            assert_eq!(
                instance.previous_base_vertex, instance.base_vertex,
                "the first frame on a new region owes rest, exactly as a fresh object does"
            );
        } else {
            assert_eq!(
                instance.previous_base_vertex,
                second.region().previous_base(parity),
                "and the frame after it is subtracting against the new region's other half"
            );
        }
    }

    fixture.renderer.release_skinned(second);
    fixture.destroy(device);
    recorder.assert_valid();
}

/// **A skinned object that moves carries the transform it moved from**, and
/// the frame after it is back at rest.
///
/// The transform half of a skinned motion vector, and the half the
/// per-frame re-point used to erase: it rewrote the record through
/// [`InstancePool::set`], which fills the previous transform out of the
/// record it overwrites — and that record already held this frame's
/// transform, because
/// [`set_skinned_instance`](ForwardRenderer::set_skinned_instance) had put
/// it there. Every skinned instance then read `previous_transform ==
/// transform` on every frame, so a character that walked contributed
/// nothing to the motion target from the walk, only from its deformation.
/// [`InstancePool::set_bases`] is what the re-point goes through instead.
///
/// Both frames are the claim. Without the second, a re-point that wrote
/// some *other* stale transform into the field would pass; and the second
/// is the pool's own rest rule reaching a skinned object at all, which a
/// re-point that kept enrolling the element every frame would suppress
/// for ever.
///
/// Read out of the ring buffer the frame draws from, on
/// [`instance_record`]'s terms.
#[test]
fn a_skinned_instance_that_moves_carries_the_transform_it_moved_from() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    let handle = fixture
        .renderer
        .add_skinned_instance(&SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
            bounds: None,
        })
        .expect("a pool of thousands has room for one object");

    // Two frames standing still, so the history the move is measured
    // against is a settled record rather than a fresh one.
    fixture.begin(device);
    fixture.begin(device);

    let moved = Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0));
    fixture.renderer.set_skinned_instance(
        handle,
        &SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: moved,
            bounds: None,
        },
    );
    fixture.begin(device);
    let instance = instance_record(&recorder, &fixture.renderer, handle);
    assert_eq!(
        instance.transform,
        moved.to_cols_array(),
        "the frame that moved the object must draw it where it arrived"
    );
    assert_eq!(
        instance.previous_transform,
        Mat4::IDENTITY.to_cols_array(),
        "and it must say where from — a previous transform equal to the current one is \
         the re-point having overwritten the move"
    );

    fixture.begin(device);
    let settled = instance_record(&recorder, &fixture.renderer, handle);
    assert_eq!(
        settled.transform,
        moved.to_cols_array(),
        "nothing moved it again"
    );
    assert_eq!(
        settled.previous_transform, settled.transform,
        "so the frame after the move owes rest; a re-point that enrolled the element \
         every frame would keep it reporting the move for ever"
    );

    fixture.destroy(device);
    recorder.assert_valid();
}

/// **The graph barriers the skinning dispatch's write before every pass that
/// pulls vertices**, and it does so because `add_skinned_passes` added the
/// dispatch itself rather than trusting a caller to.
///
/// Pass order alone would not settle it — a dispatch that ran first and was
/// never barriered is the exact defect, and it produces a correct-looking
/// frame on a desktop driver. So the transition out of
/// [`ResourceState::ShaderReadWrite`] is named: there must be exactly one,
/// it must sit after the dispatch, and it must sit at or before the first of
/// the three passes that draw.
#[test]
fn the_skinning_dispatch_is_barriered_before_every_pass_that_draws() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    place_cube(&mut fixture.renderer, Mat4::IDENTITY);
    fixture
        .renderer
        .add_skinned_instance(&SkinnedInstanceDesc {
            mesh: &fixture.skinned,
            material: DEMO_UNTINTED,
            transform: Mat4::IDENTITY,
            bounds: None,
        })
        .expect("room for one object");
    fixture.begin(device);

    let imported = swapchain_image_at(device, TEST_EXTENT);
    let mut pool = crate::TransientPool::new();
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    // The same node `Skinning::add_pass` imports — one handle is one node —
    // so the barriers below can be named rather than guessed at.
    let vertices = graph.import_buffer(
        "vertex-pool",
        ImportedBuffer {
            buffer: fixture.renderer.vertex_buffer(),
            initial: ResourceState::ShaderRead,
            final_state: ResourceState::ShaderRead,
        },
    );
    fixture
        .renderer
        .add_skinned_passes(&mut graph, &pool, target, TEST_EXTENT, &fixture.skinning);
    let compiled = graph.compile(&pool).expect("a legal frame");
    let labels: Vec<&str> = compiled
        .passes()
        .iter()
        .map(crate::graph::CompiledPass::label)
        .collect();

    let dispatch = labels
        .iter()
        .position(|label| *label == "skinning")
        .expect("add_skinned_passes adds the dispatch itself");
    let drawing: Vec<usize> = ["shadow", "depth-prepass", "forward"]
        .into_iter()
        .map(|wanted| {
            labels
                .iter()
                .position(|label| *label == wanted)
                .unwrap_or_else(|| panic!("the frame draws through {wanted}: {labels:?}"))
        })
        .collect();
    for (label, at) in ["shadow", "depth-prepass", "forward"]
        .into_iter()
        .zip(&drawing)
    {
        assert!(
            dispatch < *at,
            "the dispatch is at {dispatch} and {label} at {at}: {labels:?}"
        );
    }

    // Each drawing pass declares the read for itself, and this is asserted
    // per pass rather than left to the single barrier below. The graph
    // transitions the region once, before the first reader, and a later
    // pass that never declared the read finds it already in the state it
    // wanted — so dropping the declaration from `forward` alone changes no
    // barrier and moves no label, and every assertion in this test still
    // passes. What it does drop is that pass's *dependency* on the
    // dispatch, which is the only thing keeping the two in this order.
    for (label, at) in ["shadow", "depth-prepass", "forward"]
        .into_iter()
        .zip(&drawing)
    {
        assert!(
            compiled.passes()[*at].reads_buffer(vertices),
            "{label} draws skinned vertices and must declare that it reads them, or \
             nothing but declaration order keeps it after the dispatch"
        );
    }

    let released: Vec<usize> = compiled
        .passes()
        .iter()
        .enumerate()
        .filter(|(_, pass)| {
            pass.barriers().buffers.iter().any(|barrier| {
                barrier.buffer == vertices
                    && barrier.from == ResourceState::ShaderReadWrite
                    && barrier.to == ResourceState::ShaderRead
            })
        })
        .map(|(at, _)| at)
        .collect();
    assert_eq!(
        released.len(),
        1,
        "exactly one transition out of the dispatch's write: {released:?} in {labels:?}"
    );
    let barrier = released[0];
    let first_draw = *drawing.iter().min().expect("three passes");
    assert!(
        dispatch < barrier && barrier <= first_draw,
        "the barrier is at {barrier}, the dispatch at {dispatch} and the first pass that \
         draws at {first_draw} — a draw that reads the region before the write is made \
         visible is the whole defect this seam exists to prevent"
    );

    drop(compiled);
    fixture.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// A frame with nothing to skin adds no dispatch and declares no read, and
/// is the frame [`ForwardRenderer::add_passes`] would have built.
#[test]
fn a_frame_with_no_skinned_range_is_the_frame_add_passes_builds() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut fixture = SkinnedFixture::build(device, queue);
    place_cube(&mut fixture.renderer, Mat4::IDENTITY);

    let imported = swapchain_image_at(device, TEST_EXTENT);
    let pool = crate::TransientPool::new();
    let mut skinned_labels = Vec::new();
    for _ in 0..1 {
        fixture
            .renderer
            .begin_skinned_frame(
                device,
                &mut fixture.skinning,
                &[],
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("an empty plan is a legal one");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        fixture.renderer.add_skinned_passes(
            &mut graph,
            &pool,
            target,
            TEST_EXTENT,
            &fixture.skinning,
        );
        skinned_labels = graph
            .compile(&pool)
            .expect("a legal frame")
            .passes()
            .iter()
            .map(|pass| pass.label().to_string())
            .collect();
    }
    let plain = passes_in_a_frame(
        device,
        queue,
        &mut fixture.renderer,
        imported,
        &pool,
        TEST_EXTENT,
    );
    assert_eq!(
        skinned_labels, plain,
        "a frame with nothing to skin must cost the vertex pool no barrier at all"
    );

    fixture.destroy(device);
    let mut pool = pool;
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// One frame recorded end to end: `begin_frame`, the graph, and an encoder
/// the commands land in.
///
/// Returned rather than cleaned up here because the caller reads the
/// recorder afterwards, and everything below must outlive that.
struct Frame {
    imported: ImportedImage,
    pool: crate::TransientPool,
    commands: crcbl_hal::CommandBufferHandle,
}

impl Frame {
    /// Releases the frame and the image it drew into, leaving the renderer
    /// alive for another one.
    fn release(self, device: &dyn Device) {
        device.destroy_command_buffer(self.commands);
        let mut pool = self.pool;
        pool.destroy(device);
        device.destroy_image_view(self.imported.view);
        device.destroy_image(self.imported.image);
    }

    /// Releases the frame, the renderer and the image it drew into.
    fn finish(self, device: &dyn Device, renderer: ForwardRenderer) {
        self.release(device);
        renderer.destroy(device);
    }
}

/// Everything one labelled pass recorded, and nothing any other pass did.
///
/// **Every draw assertion below is scoped through this**, and the reason is
/// topic 18: the frame now records the same indirect call the colour pass
/// records once per shadow cascade as well, out of that cascade's own
/// arguments. A test filtering the whole stream for `DrawIndexedIndirect`
/// would see one per cascade as well as the colour pass's, and could not
/// say which pass any of them belonged to — so "the forward pass records one
/// call per bucket" would become a claim about a total, which a shadow pass
/// recording the wrong thing could satisfy.
/// The compute dispatches a default frame's **resolve** records, which
/// every dispatch count in this module sees and none of them is about.
///
/// `RenderEffects::DEFAULT_STACK` carries `CMAA2`, whose edge detect and
/// shape classification are dispatches; its apply is a draw and does not
/// count here. `each_effect_toggle_removes_exactly_the_passes_it_owns` is
/// what pins the resolve's pass list itself, so a tier that grew a dispatch
/// fails there first and arrives here as a second red rather than as a
/// silent skew.
const RESOLVE_DISPATCHES: usize = 2;

fn commands_in_pass(
    recorder: &crcbl_hal::null::Recorder,
    label: &str,
) -> Vec<crcbl_hal::null::Command> {
    use crcbl_hal::null::Command;

    let mut inside = false;
    let mut out = Vec::new();
    for command in recorder.commands() {
        if let Some((_, recorded)) = command.opens_pass() {
            inside = recorded == Some(label);
            continue;
        }
        if matches!(command, Command::EndRenderPass | Command::EndComputePass) {
            inside = false;
            continue;
        }
        if inside {
            out.push(command);
        }
    }
    assert!(!out.is_empty(), "no pass labelled `{label}` recorded work");
    out
}

/// The extent every helper frame in this module is drawn at.
///
/// Named since the bloom chain, whose length is a function of it — see
/// [`crate::bloom`] — so a test comparing a pass count against
/// [`fullscreen_passes`] has to ask about the same size the frame was drawn
/// at. Small on purpose: two chain levels is enough for every arm here, and
/// [`the_pass_bound_is_the_widest_frame_the_renderer_records`] is the one
/// test that needs a frame large enough for six.
///
/// [`the_pass_bound_is_the_widest_frame_the_renderer_records`]: fn@the_pass_bound_is_the_widest_frame_the_renderer_records
const TEST_EXTENT: (u32, u32) = (64, 48);

/// The effects a caller has to ask for, because the default stack leaves
/// them out — see [`RenderEffects::DEFAULT_STACK`].
///
/// Named rather than written out at each of the three sites that force them
/// on, because the point of those sites is "every effect there is" and the
/// bug they exist to catch is a new effect joining the set and one site
/// still measuring the old one while calling it the whole stack. They are
/// held out of the default for different reasons — [`crate::effects`] gives
/// each, and [`RenderEffects::CONTACT_SHADOWS`]'s is the only one that is a
/// pending re-bless rather than a decision — and share only that a test
/// wanting the widest frame must ask.
///
/// **Named for what it is rather than for what most of it is**: the set held
/// four post passes and a resolve when it was `POST_EFFECTS`, and the contact
/// march is neither.
const OUTSIDE_THE_DEFAULT: RenderEffects = RenderEffects::BLOOM
    .union(RenderEffects::ANTIALIASING)
    .union(RenderEffects::VOLUMETRIC_FOG)
    .union(RenderEffects::AUTO_EXPOSURE)
    .union(RenderEffects::CMAA2)
    .union(RenderEffects::CONTACT_SHADOWS);

/// Every effect this renderer draws is either in the default stack or in
/// [`OUTSIDE_THE_DEFAULT`].
///
/// The guard on the three sites above: they force [`OUTSIDE_THE_DEFAULT`] on and
/// call the result "every effect", which is only true while nothing else is
/// held out. An effect added outside the default stack and not added
/// here makes this red before it makes a pass-list assertion red — which is
/// the useful order, since a pass list going red says a label moved and this
/// says what actually happened.
#[test]
fn forcing_the_post_effects_on_reaches_every_effect_there_is() {
    assert_eq!(
        RenderEffects::DEFAULT_STACK.union(OUTSIDE_THE_DEFAULT),
        RenderEffects::all(),
        "an effect outside the default stack that no test forces on is an effect \
         the every-effect frames below have never drawn"
    );
}

/// The default sun, turned a little further round for each `lap`.
///
/// Topic 45's static-caching rung means a second frame over
/// a scene nothing moved in records **no shadow pass at all** — see
/// [`ForwardRenderer::shadow_atlas_cached`]. That is the feature, and it is
/// a difference that every A/B drawing two frames from one renderer would
/// otherwise be measuring on top of the one it is about. Turning the sun is
/// the smallest input the atlas depends on: the cascades are refitted, so
/// the atlas is redrawn, and no pass, pipeline or draw of the frame moves
/// with it.
///
/// Lap zero is [`DirectionalLight::default`] exactly, so a test whose first
/// frame is the ordinary one keeps the frame every other test draws.
fn moving_sun(lap: u32) -> DirectionalLight {
    let sun = DirectionalLight::default();
    // A degree a lap, about the axis the default direction is not parallel
    // to. Small enough that every cascade still sees the scene, and large
    // enough that the snapped cascade origin actually moves.
    let turn = Mat4::from_rotation_y(
        f32::from(u16::try_from(lap).expect("a handful of laps")) * std::f32::consts::PI / 180.0,
    );
    DirectionalLight {
        direction: turn.transform_vector3(sun.direction).normalize(),
        ..sun
    }
}

/// [`frame`] drawn under [`moving_sun`], so this frame's shadow atlas is
/// not the one the lap before it left in the image.
fn frame_moving_the_sun(
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
    lap: u32,
) -> Frame {
    frame_lit_by(device, renderer, queue, &moving_sun(lap))
}

fn frame(device: &dyn Device, renderer: &mut ForwardRenderer, queue: QueueHandle) -> Frame {
    frame_lit_by(device, renderer, queue, &DirectionalLight::default())
}

fn frame_lit_by(
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
    sun: &DirectionalLight,
) -> Frame {
    frame_seen_from(device, renderer, queue, &Camera::default(), sun)
}

fn frame_seen_from(
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
    camera: &Camera,
    sun: &DirectionalLight,
) -> Frame {
    renderer
        .begin_frame(device, camera, sun, TEST_EXTENT)
        .expect("write");
    let imported = swapchain_image(device);
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    let mut pool = crate::TransientPool::new();
    renderer.add_passes(&mut graph, &pool, target, TEST_EXTENT);
    let compiled = graph.compile(&pool).expect("a legal frame");
    let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
        label: Some("forward frame"),
        queue,
    });
    compiled
        .execute(device, &mut pool, encoder.as_mut(), None)
        .expect("the graph executed");
    let commands = encoder.finish().expect("recording succeeded");
    Frame {
        imported,
        pool,
        commands,
    }
}

/// A stand-in for the acquired swapchain image the frame normally ends in,
/// at [`TEST_EXTENT`].
fn swapchain_image(device: &dyn Device) -> ImportedImage {
    swapchain_image_at(device, TEST_EXTENT)
}

/// The same, at an extent of the caller's choosing.
///
/// A frame's attachments must all be one size — the graph refuses a pass
/// whose colour target and depth disagree — so a test drawing at anything
/// but [`TEST_EXTENT`] has to import a target of that size too.
pub(super) fn swapchain_image_at(device: &dyn Device, extent: (u32, u32)) -> ImportedImage {
    let format = Format::Rgba8UnormSrgb;
    let image = device
        .create_image(&crcbl_hal::ImageDesc {
            label: Some("fake swapchain image"),
            image_type: crcbl_hal::ImageType::D2,
            extent: crcbl_hal::Extent3d::d2(extent.0, extent.1),
            format,
            mip_levels: 1,
            samples: 1,
            usage: crcbl_hal::ImageUsage::COLOR_ATTACHMENT | crcbl_hal::ImageUsage::PRESENT,
        })
        .expect("an image");
    let view = device
        .create_image_view(&crcbl_hal::ImageViewDesc {
            label: Some("fake swapchain view"),
            image,
            view_type: crcbl_hal::ImageViewType::D2,
            format,
            range: crcbl_hal::ImageSubresourceRange::all(format),
        })
        .expect("a view");
    ForwardRenderer::present_target(image, view, format, extent)
}

/// The spin is a rotation: no scale, no shear, so the cube neither grows
/// nor mirrors as it turns, and every mesh golden blessed at a `spin` is a
/// picture of one cube.
///
/// That is also what keeps those goldens insensitive to `mesh.slang`'s
/// `normal_basis`. A matrix with orthonormal rows and a positive
/// determinant is its own cofactor matrix, to within a rounding step, so
/// the vertex stage writes the normals it wrote when it multiplied by the
/// bare 3×3 — see [`crcbl_shaders::mesh::GpuInstance::transform`], which no
/// longer requires a caller to be rigid at all.
#[test]
fn the_spin_matrix_stays_rigid() {
    for seconds in [0.0f32, 0.5, 3.25, 100.0] {
        let model = ForwardRenderer::spin(seconds);
        let basis = glam::Mat3::from_mat4(model);
        let product = basis * basis.transpose();
        for (row, expected) in [
            (product.x_axis, Vec3::X),
            (product.y_axis, Vec3::Y),
            (product.z_axis, Vec3::Z),
        ] {
            assert!(
                (row - expected).length() < 1e-5,
                "the spin at {seconds}s is not orthonormal: {product:?}"
            );
        }
        assert!((model.determinant() - 1.0).abs() < 1e-5, "at {seconds}s");
    }
    // And it actually moves.
    assert_ne!(ForwardRenderer::spin(0.0), ForwardRenderer::spin(1.0));
}

/// The swapchain import says what a swapchain image actually needs, which is
/// the knowledge the hand-written barriers used to carry.
#[test]
fn the_present_target_starts_undefined_and_ends_presentable() {
    let mut pool: crcbl_core::Pool<u8> = crcbl_core::Pool::new();
    let image = pool.insert(0).cast();
    let view = pool.insert(0).cast();
    let imported =
        ForwardRenderer::present_target(image, view, Format::Bgra8UnormSrgb, (1280, 720));
    assert_eq!(imported.initial, ResourceState::Undefined);
    assert_eq!(imported.final_state, ResourceState::Present);
    assert_eq!(imported.extent, (1280, 720));
}

/// The scene target is `Rgba16Float`, and the depth target is the
/// reversed-Z format. Both are locked decisions and both are cheap to pin.
#[test]
fn the_scene_targets_are_hdr_and_reversed_z() {
    let color = crate::targets::scene_color((64, 48));
    assert_eq!(color.format, Format::Rgba16Float);
    assert!(color.format.is_hdr_capable());
    assert!(color.usage.contains(crcbl_hal::ImageUsage::SAMPLED));

    let depth = crate::targets::scene_depth((64, 48));
    assert_eq!(depth.format, Format::D32Float);
    assert_eq!(
        DepthStencilState::default().depth_compare,
        crcbl_hal::CompareOp::Greater
    );
}

/// A sun ten degrees or so above the horizon, and one further round: two
/// atmospheres whose LUTs are nowhere near each other, so a comparison
/// between them cannot pass by the two skies being alike.
///
/// Spelled as directions rather than as angles for
/// `crcbl_shaders::atmosphere`'s reason — nothing here takes a `sin` of its
/// own — and normalised by `Atmosphere::parameters` on the way in.
const MOVED_SUN: Atmosphere = Atmosphere {
    sun_direction: Vec3::new(1.0, 0.2, 0.0),
    ..Atmosphere::NOON
};

/// [`MOVED_SUN`] again, further round and lower.
const MOVED_AGAIN: Atmosphere = Atmosphere {
    sun_direction: Vec3::new(1.0, 0.05, 0.5),
    ..Atmosphere::NOON
};

/// Frames the striped march takes to cross the LUT.
const MARCH_FRAMES: usize = crcbl_shaders::atmosphere::SKY_VIEW_HEIGHT / SKY_VIEW_BUILD_ROWS;

/// The bytes the most recent sky-view LUT upload put on the device.
///
/// `crate::sky_pass` writes the whole buffer at offset zero on every frame
/// that has an atmosphere, into the slot that frame is using — so the last
/// write to any of the ring's buffers is the LUT the frame just recorded
/// would draw. That is the only place the presented LUT is observable: the
/// renderer's own copy is what a test could assert about instead, and it
/// would then be asserting about the thing rather than about what reached
/// the device.
fn presented_lut(recorder: &Recorder, luts: &[BufferHandle]) -> Vec<u8> {
    recorder
        .events()
        .into_iter()
        .rev()
        .find_map(|event| match event {
            crcbl_hal::null::Event::BufferWritten { buffer, .. } if luts.contains(&buffer) => {
                recorder.buffer_bytes(buffer)
            }
            _ => None,
        })
        .expect("a frame with an atmosphere uploads a sky-view LUT")
}

/// A renderer with an atmosphere set and its first LUT marched, and the
/// buffers that LUT reaches the device through.
///
/// The three tests below all start here: the first march is synchronous, so
/// one frame is what it takes to have a sky to be stale about.
fn with_marched_atmosphere(
    device: &dyn Device,
    queue: QueueHandle,
    atmosphere: Atmosphere,
) -> (ForwardRenderer, Vec<BufferHandle>) {
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb)
        .expect("the null backend builds a renderer");
    let luts = renderer.primary.sky_pass.luts().to_vec();
    renderer.set_atmosphere(Some(atmosphere));
    atmosphere_frame(&mut renderer, device);
    (renderer, luts)
}

/// One frame of the atmosphere tests: nothing is drawn, and `begin_frame`
/// is what writes the blocks and steps the march.
fn atmosphere_frame(renderer: &mut ForwardRenderer, device: &dyn Device) {
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("the frame's blocks are written");
}

/// A sun that moved is marched a stripe per frame, and every frame until it
/// is finished still uploads the LUT of the sun before it.
///
/// **The amortisation, from the device's side.** Before this, one
/// `begin_frame` marched the whole LUT, so a scene that swept its sun paid
/// tens of milliseconds of CPU in every frame. The claim now is three
/// things at once, and only the middle one is about performance: the march
/// advances by `SKY_VIEW_BUILD_ROWS` per frame, the bytes reaching the
/// device meanwhile are the *previous* sun's rather than a half-marched
/// sky, and the new sun's LUT arrives whole on the frame the march ends.
///
/// **And the aerial-perspective LUT keeps the same pace**: it rides the
/// same stripes, so it too uploads the previous sun's air on every frame
/// of the march and the new sun's on the frame that ends it — the lag
/// behind a moving sun is [`MARCH_FRAMES`] for both, and the two never
/// reach the device a sun apart.
#[test]
fn a_moving_sun_is_marched_a_stripe_per_frame() {
    let (recorder, device, queue) = open();
    let (mut renderer, luts) = with_marched_atmosphere(device.as_ref(), queue, Atmosphere::NOON);
    let aerials = renderer.primary.sky_pass.aerials().to_vec();

    let before_view = SkyView::build(&Atmosphere::NOON.parameters());
    let after_view = SkyView::build(&MOVED_SUN.parameters());
    let before = before_view.rows();
    let after = after_view.rows();
    let (air_before, air_after) = (before_view.aerial().rows(), after_view.aerial().rows());
    assert_ne!(
        before, after,
        "the two suns march to the same LUT, so nothing below distinguishes them"
    );
    assert_ne!(
        air_before, air_after,
        "the two suns march to the same air, so nothing below distinguishes them"
    );
    assert!(
        renderer.sky_view_build.is_none(),
        "the first march is synchronous, so no build is left in flight"
    );
    assert_eq!(
        presented_lut(&recorder, &luts),
        before,
        "the frame after `set_atmosphere` did not upload that sun's LUT"
    );
    assert_eq!(
        presented_lut(&recorder, &aerials),
        air_before,
        "the frame after `set_atmosphere` did not upload that sun's air"
    );

    renderer.set_atmosphere(Some(MOVED_SUN));
    for step in 1..MARCH_FRAMES {
        atmosphere_frame(&mut renderer, device.as_ref());
        assert_eq!(
            renderer
                .sky_view_build
                .as_ref()
                .map(SkyViewBuild::rows_done),
            Some(step * SKY_VIEW_BUILD_ROWS),
            "frame {step} of the march is not a stripe further along than frame {} was",
            step - 1
        );
        assert_eq!(
            presented_lut(&recorder, &luts),
            before,
            "frame {step} of the march uploaded something other than the sky it is still \
             drawing"
        );
        assert_eq!(
            presented_lut(&recorder, &aerials),
            air_before,
            "frame {step} of the march uploaded air other than the sky it is still drawing's"
        );
    }

    atmosphere_frame(&mut renderer, device.as_ref());
    assert!(
        renderer.sky_view_build.is_none(),
        "the march did not finish in the frames its own stripe says it takes"
    );
    assert_eq!(
        presented_lut(&recorder, &luts),
        after,
        "the frame that finished the march did not upload the new sun's LUT"
    );
    assert_eq!(
        presented_lut(&recorder, &aerials),
        air_after,
        "the frame that finished the march did not upload the new sun's air"
    );
}

/// An atmosphere adds the composite for its air whether or not the fog
/// effect is on, and the block tells the composite which halves to read.
///
/// **The seam between the two volumes, on the renderer's side.** Three
/// frames of one renderer: no atmosphere and the default stack, which has
/// no fog effect in it — no composite at all, the frame drawn before the
/// air existed; an atmosphere and the same stack — the composite and
/// nothing of the column, and a block saying so; and an atmosphere with
/// the fog effect forced on — all three passes, and a block saying both.
/// The counters are held to the frame on the second: the composite is a
/// full-screen triangle, and a frame that drew it and did not count it
/// makes the debug panel's row disagree with the frame by one.
#[test]
fn an_atmosphere_composites_its_air_with_or_without_the_fog_effect() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let blocks: Vec<BufferHandle> = (0..FRAMES_IN_FLIGHT)
        .map(|frame| renderer.primary.volumetric.buffers(frame).params)
        .collect();
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();
    let block = |recorder: &Recorder| {
        let bytes: [u8; crcbl_shaders::volumetric::PARAMS_SIZE] = presented_lut(recorder, &blocks)
            .try_into()
            .expect("the block is its own size");
        crcbl_shaders::volumetric::VolumetricParams::from_bytes(&bytes)
    };
    let column = ["volumetric-scatter", "volumetric-integrate"];

    let bare = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let before = renderer.counters();
    assert!(
        !bare.iter().any(|pass| pass.starts_with("volumetric")),
        "a frame with neither fog nor an atmosphere records {bare:?}"
    );
    let off = block(&recorder);
    assert_eq!(
        off.aerial_params,
        [0.0, 0.0, 0.0, crcbl_shaders::sky::ATMOSPHERE_OFF],
        "a frame with no atmosphere writes something into the aerial row"
    );

    renderer.set_atmosphere(Some(Atmosphere::NOON));
    let air = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        air.iter().any(|pass| pass == "volumetric-composite")
            && !air.iter().any(|pass| column.contains(&pass.as_str())),
        "an atmosphere with the fog effect off records {air:?}, where it should composite its \
         air and run nothing of the column"
    );
    let after = renderer.counters();
    assert_eq!(
        after.draws - before.draws,
        (SkyPass::PASSES + u64::from(Volumetric::COMPOSITE_PASSES)) * FULLSCREEN_DRAWS,
        "the atmosphere's two full-screen passes — the sky and the air — are not both counted"
    );
    let aerial_only = block(&recorder);
    let sun = Atmosphere::NOON.parameters().sun_direction;
    assert_eq!(
        aerial_only.aerial_params,
        [sun[0], sun[1], sun[2], crcbl_shaders::sky::ATMOSPHERE_ON],
        "the aerial row does not carry the atmosphere's sun and its switch"
    );
    assert_eq!(
        aerial_only.fog_params[3],
        crcbl_shaders::volumetric::LOCAL_COLUMN_OFF,
        "the block tells the composite to read a column no pass filled"
    );

    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(RenderEffects::VOLUMETRIC_FOG, Some(true)),
        ..EffectRequest::default()
    });
    let both = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        column
            .iter()
            .chain(&["volumetric-composite"])
            .all(|name| both.iter().any(|pass| pass == name)),
        "an atmosphere with the fog effect on records {both:?}"
    );
    assert_eq!(
        block(&recorder).fog_params[3],
        crcbl_shaders::volumetric::LOCAL_COLUMN_ON,
        "the block tells the composite to skip a column the frame filled"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// A sun that moves while a march is in flight restarts it from row zero.
///
/// **The decision `refresh_sky_view` writes down**, and the reason a sun
/// that moves every frame shows a frozen sky rather than a stuttering one:
/// finishing a march for a sun that has already moved would swap in a LUT
/// that is wrong on arrival. What is observable is the progress counter —
/// a build that kept its rows would be two stripes along here rather than
/// one — and the sun the build in flight names.
#[test]
fn a_sun_that_moves_mid_march_restarts_it() {
    let (recorder, device, queue) = open();
    let (mut renderer, luts) = with_marched_atmosphere(device.as_ref(), queue, Atmosphere::NOON);
    let before = SkyView::build(&Atmosphere::NOON.parameters()).rows();

    renderer.set_atmosphere(Some(MOVED_SUN));
    atmosphere_frame(&mut renderer, device.as_ref());
    atmosphere_frame(&mut renderer, device.as_ref());
    assert_eq!(
        renderer
            .sky_view_build
            .as_ref()
            .map(SkyViewBuild::rows_done),
        Some(2 * SKY_VIEW_BUILD_ROWS),
        "two frames of marching did not leave two stripes marched"
    );

    renderer.set_atmosphere(Some(MOVED_AGAIN));
    atmosphere_frame(&mut renderer, device.as_ref());
    assert_eq!(
        renderer
            .sky_view_build
            .as_ref()
            .map(SkyViewBuild::rows_done),
        Some(SKY_VIEW_BUILD_ROWS),
        "the march kept the rows it had marched for a sun that has since moved"
    );
    assert_eq!(
        renderer
            .sky_view_build
            .as_ref()
            .map(SkyViewBuild::atmosphere),
        Some(MOVED_AGAIN.parameters()),
        "the build in flight is marching a sun the caller has moved away from"
    );
    assert_eq!(
        presented_lut(&recorder, &luts),
        before,
        "a restart uploaded something other than the last LUT that finished"
    );
}

/// A frame whose sun has not moved marches nothing and re-takes neither
/// projection.
///
/// **What `PresentedSky` is for.** `gradient_fit` and `irradiance` used to
/// be taken from the LUT in every `begin_frame`, which is host work a still
/// sun has no reason to pay. Both are now taken once, where the march
/// finishes — so a sentinel written over the cached gradient survives a
/// frame if and only if that frame took neither the march nor the
/// projection again, and the same sentinel's bytes turn up in what the
/// frame wrote, which is what says the cache is the thing being read.
#[test]
fn a_still_sun_marches_nothing_and_reprojects_nothing() {
    let (recorder, device, queue) = open();
    let (mut renderer, _luts) = with_marched_atmosphere(device.as_ref(), queue, Atmosphere::NOON);

    let sentinel = crcbl_shaders::sky::SkyGradient {
        zenith: [0.125, 0.25, 0.375],
        horizon: [0.5, 0.625, 0.75],
        ground: [0.875, 1.125, 1.375],
    };
    let presented = renderer
        .sky_view
        .as_mut()
        .expect("the first frame marched a LUT");
    assert_ne!(
        presented.gradient, sentinel,
        "the sentinel is what the real projection already returns, so it proves nothing"
    );
    presented.gradient = sentinel;

    let before = recorder.events().len();
    atmosphere_frame(&mut renderer, device.as_ref());
    assert_eq!(
        renderer
            .sky_view
            .as_ref()
            .map(|presented| presented.gradient),
        Some(sentinel),
        "a frame under a sun that has not moved re-took the projections"
    );
    assert!(
        renderer.sky_view_build.is_none(),
        "a frame under a sun that has not moved started a march"
    );

    let wanted: Vec<u8> = sentinel
        .rows()
        .iter()
        .flatten()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let used = recorder
        .events()
        .into_iter()
        .skip(before)
        .filter_map(|event| match event {
            crcbl_hal::null::Event::BufferWritten { buffer, .. } => recorder.buffer_bytes(buffer),
            _ => None,
        })
        .any(|bytes| {
            bytes
                .windows(wanted.len())
                .any(|window| window == wanted.as_slice())
        });
    assert!(
        used,
        "the cached gradient reached no block this frame wrote, so the frame is not reading \
         the cache at all"
    );
}

/// **The frame block's ambient rows carry the marched LUT's own L1
/// projection**, and not the three-band fit's.
///
/// `begin_frame` writes [`PresentedSky::irradiance`] into
/// [`FrameUniforms::sky_sh_r`] and the two rows beside it, and until this
/// test nothing read them back. The only reader of those rows is arithmetic
/// in `mesh.slang`'s fragment stage, and no frame in the tree draws a
/// surface under an atmosphere — `crcbl`'s
/// `an_atmosphere_frame_is_the_host_lut` puts no geometry in its scene at
/// all — so `PresentedSky::new` handed `view.gradient_fit().irradiance()`
/// instead, the three-band fit's projection rather than the LUT's, was a
/// swap that passed every suite in the tree on 2026-09-06.
///
/// **Both halves are needed and the second is the sabotage's.** The rows
/// equalling the LUT's projection is the wiring; the rows *differing* from
/// the fit's is what makes the equality a claim about which projection
/// arrived rather than about two numbers that happen to agree. The
/// `assert_ne` above them is the anti-vacuity: a sun for which the two
/// projections coincide would make this test pass under the swap.
///
/// [`FrameUniforms::sky_sh_r`]: crcbl_shaders::mesh::FrameUniforms::sky_sh_r
#[test]
fn an_atmosphere_writes_the_luts_own_ambient_term() {
    /// The three rows, as the little-endian bytes `FrameUniforms::to_bytes`
    /// puts in the block.
    fn rows(probe: &crcbl_shaders::probe::GpuProbe) -> Vec<u8> {
        [probe.sh_r, probe.sh_g, probe.sh_b]
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    let (recorder, device, queue) = open();
    let (renderer, _luts) = with_marched_atmosphere(device.as_ref(), queue, MOVED_SUN);

    let view = SkyView::build(&MOVED_SUN.parameters());
    let marched = rows(&view.irradiance());
    let fitted = rows(&view.gradient_fit().irradiance());
    assert_ne!(
        marched, fitted,
        "this sun's LUT and its three-band fit project to the same rows, so a block \
         carrying either would satisfy the check below and the swap it exists for would \
         pass"
    );

    let block = recorder
        .buffer_bytes(renderer.primary.uniforms[renderer.frame])
        .expect("a frame with an atmosphere writes its uniform block");
    let at = mesh::SKY_SH_R_OFFSET;
    assert_eq!(
        &block[at..at + marched.len()],
        marched.as_slice(),
        "the frame block's sky rows are not `SkyView::irradiance` of the LUT this frame \
         marched, so the ambient term the fragment stage evaluates comes from somewhere \
         else"
    );
    assert_ne!(
        &block[at..at + fitted.len()],
        fitted.as_slice(),
        "the frame block's sky rows are the gradient fit's projection — the LUT was \
         marched and then thrown away for the three-band approximation of it"
    );

    renderer.destroy(device.as_ref());
}
