//! Geometry-path selection, ranged indirect draws, and mesh-shader pipelines.

use super::*;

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
                        .all(|call| call.stride == crcbl_shaders::draw_gen::MESH_ARGS_BYTES as u32),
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

/// **The two `GeometryPath` arms record different calls and nothing else
/// differs.**
///
/// A device with a GPU-side count takes it from GPU memory; one without —
/// Metal, whose API has multi-draw-indirect and no count buffer — reads each
/// bucket's one argument structure unconditionally. Same buckets, same
/// arguments, same block: the tail is the only thing that moves, which is
/// what `docs/rendering.md` means by "the lesser path is a constraint on data
/// layout, not a separate renderer".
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
                include_str!("../../../../crcbl-shaders/shaders/mesh.slang"),
                &MESH,
                &["fragmentMain"][..],
            ),
            (
                include_str!("../../../../crcbl-shaders/shaders/mesh_cluster.slang"),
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

/// **`Features::TASK_SHADER` is what decides whether the per-cluster cull is
/// built, and a device without it still draws.**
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
    let stride = crcbl_shaders::draw_gen::MESH_ARGS_BYTES as u32;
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
    let stride = crcbl_shaders::draw_gen::MESH_ARGS_BYTES as u32;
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
