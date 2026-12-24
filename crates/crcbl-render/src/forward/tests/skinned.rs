//! Skinned mesh reservations, bounds, transforms, and skinning barriers.

use super::*;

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
