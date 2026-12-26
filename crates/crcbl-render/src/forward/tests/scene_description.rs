//! Scene descriptions, instance slots, DAGs, buckets, materials, and pages.

use super::*;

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
/// slot carries the LOD hysteresis state — the reuse below is exactly what
/// [`ForwardRenderer::add_instance`] documents as inheriting a previous
/// occupant's expanded groups.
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
        // And the same on the packed and emissive kinds, because `check_scene`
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
/// The whole of what the material table buys, stated as the two things that
/// have to be true at once. Placed at the *same* transform, so "differ only in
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
/// [`the_two_pyramids_differ_only_in_their_material`]'s argument for the
/// material table's *texture indices* rather than its *factors*. The factors of
/// the two rows are asserted **equal** here, which is the half that makes the
/// pair evidence about the texture at all: a textured row that also carried a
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
/// This is what the one-texel page bought, and it is the half of it no picture
/// can show: the frame a scene with no normal map draws is byte-identical
/// either way, because `mesh.slang` returns before it fetches. What changes is
/// the image the renderer created, and the copies into it are where that is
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

    /// **Not [`APP_EXTENT`]**, which is the whole of what a per-kind extent
    /// bought: a renderer that still sized the normal page from the base-colour
    /// page's number would copy this layer at 4² and the copy list below would
    /// say so.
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

/// **The four material pages are created with the format their contents
/// call for, and it is only a *colour* that is sRGB.**
///
/// The lighting plan's rung 2 (`docs/rendering.md`) calls this the classic PBR
/// bug and says why it survives review: a base-colour texel and an emissive one
/// are sRGB-encoded *colours*, which is what glTF defines them as, and a normal
/// texel and a packed occlusion-roughness-metallic one are *numbers* — so
/// decoding either of those through the sRGB curve is wrong by a gamma and
/// looks merely like a surface bumpier or shinier than the author drew. Nothing
/// in a frame reports it, no golden comparison can name it, and the four
/// constants sit a few lines apart with the wrong one compiling.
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
