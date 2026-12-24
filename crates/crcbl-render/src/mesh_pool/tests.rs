use core::ops::Range;

use super::*;
use crcbl_hal::null::{Command, Event, NullInstance, Recorder};
use crcbl_hal::{DeviceDesc, Instance, QueueKind};
use crcbl_shaders::mesh;

fn open() -> (Recorder, Box<dyn Device>, QueueHandle) {
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let device = instance
        .create_device(&DeviceDesc::for_adapter(adapter.id))
        .expect("the null backend always opens");
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    (recorder, device, queue)
}

/// How many meshes the pools below can hold. More than any test uploads,
/// so a table that is full is a case a test asks for rather than one it
/// stumbles into.
const TEST_MESHES: u32 = 8;

fn pool(device: &dyn Device, vertices: u32, indices: u32) -> MeshPool {
    MeshPool::new(
        device,
        &MeshPoolDesc {
            label: Some("test"),
            vertex_capacity: vertices,
            index_capacity: indices,
            mesh_capacity: TEST_MESHES,
        },
    )
    .expect("the null backend accepts every descriptor")
}

/// `n` vertices' worth of bytes, distinct per vertex so a copy landing at
/// the wrong offset could not compare equal by accident.
fn vertex_bytes(n: u32) -> Vec<u8> {
    (0..n as usize * VERTEX_STRIDE)
        .map(|byte| (byte % 251) as u8)
        .collect()
}

/// The mesh table as the GPU would read it: every entry decoded out of the
/// bytes that actually reached the buffer, with the same layout
/// `mesh.slang` indexes it by.
///
/// Read back rather than mirrored, so this is evidence about the upload and
/// not about the pool's own bookkeeping repeating itself.
fn table(recorder: &Recorder, pool: &MeshPool) -> Vec<GpuMesh> {
    let bytes = recorder
        .buffer_bytes(pool.table_buffer())
        .expect("the table is live");
    assert_eq!(
        bytes.len(),
        pool.mesh_capacity() as usize * MESH_ENTRY_STRIDE,
        "the table must be one entry per mesh the pool can hold"
    );
    bytes
        .as_chunks::<MESH_ENTRY_STRIDE>()
        .0
        .iter()
        .map(GpuMesh::from_bytes)
        .collect()
}

/// `range` as the entry the table holds for it.
fn entry(range: MeshRange) -> GpuMesh {
    GpuMesh {
        base_vertex: range.base_vertex,
        base_index: range.base_index,
        index_count: range.index_count,
        bounds_min: range.bounds.min.to_array(),
        bounds_max: range.bounds.max.to_array(),
        uv_range: range.uv_range,
        flags: range.flags,
    }
}

// --- the allocator, which is pure logic ---

/// Every allocation is inside the pool and disjoint from every other one.
/// A first-fit list that forgot to advance a block's start would hand the
/// same address out twice, and every mesh after the first would be drawn
/// with another's vertices.
#[test]
fn every_allocation_is_inside_the_pool_and_disjoint_from_the_others() {
    let mut list = FreeList::new(64);
    let mut taken: Vec<Range<u32>> = Vec::new();
    for len in [8u32, 1, 16, 3, 8, 20] {
        let start = list.alloc(len).expect("64 elements is enough for these");
        let block = start..start + len;
        assert!(block.end <= 64, "{block:?} runs past the pool");
        for other in &taken {
            assert!(
                block.end <= other.start || other.end <= block.start,
                "{block:?} overlaps {other:?}"
            );
        }
        taken.push(block);
    }
    let handed_out: u32 = taken.iter().map(|block| block.end - block.start).sum();
    assert_eq!(
        list.total_free(),
        64 - handed_out,
        "what is free and what is handed out must add up to the capacity"
    );
}

/// Free, and the space comes back — at the same address, because the list
/// is first-fit and the hole is the first thing that fits.
#[test]
fn a_freed_block_is_reused() {
    let mut list = FreeList::new(32);
    let first = list.alloc(8).expect("empty pool");
    let middle = list.alloc(8).expect("still room");
    let last = list.alloc(8).expect("still room");
    assert_eq!((first, middle, last), (0, 8, 16));

    list.free(middle, 8);
    assert_eq!(list.total_free(), 16, "the hole plus the tail");
    assert_eq!(
        list.alloc(8),
        Some(middle),
        "the hole is reused, not the tail"
    );
    assert_eq!(list.total_free(), 8);
}

/// The case a naive free list gets wrong: enough space in total, no single
/// block large enough, and **no compaction to fix it** — see the module
/// docs. The error names both numbers so the two can be told apart.
#[test]
fn a_request_larger_than_every_block_fails_even_with_the_space_free() {
    let mut list = FreeList::new(10);
    let first = list.alloc(4).expect("empty");
    let fence = list.alloc(2).expect("room");
    let third = list.alloc(4).expect("room");
    assert_eq!((first, fence, third), (0, 4, 6));

    // Two holes of four, kept apart by a live allocation of two.
    list.free(first, 4);
    list.free(third, 4);
    assert_eq!(list.total_free(), 8);
    assert_eq!(list.largest_free(), 4);

    assert_eq!(list.alloc(5), None, "8 free, and not 5 of them in a row");
    let error = list.exhausted("vertex", 5);
    let message = error.to_string();
    assert!(
        message.contains("largest free block holds 4") && message.contains("8 are free"),
        "the error must name both numbers, got: {message}"
    );
    // And what does fit is still handed out, so the failure above is the
    // block size and not the list having given up.
    assert_eq!(list.alloc(4), Some(0));
}

/// The other half of the same case: freeing the allocation between two
/// holes merges all three, and the request that just failed now fits. A
/// list that appended freed blocks without coalescing would still report
/// three blocks of four, two and four, and still refuse.
#[test]
fn freeing_between_two_holes_coalesces_all_three() {
    let mut list = FreeList::new(10);
    let first = list.alloc(4).expect("empty");
    let fence = list.alloc(2).expect("room");
    let third = list.alloc(4).expect("room");
    list.free(first, 4);
    list.free(third, 4);
    assert_eq!(list.largest_free(), 4);

    list.free(fence, 2);
    assert_eq!(list.total_free(), 10);
    assert_eq!(
        list.largest_free(),
        10,
        "three touching holes are one block, not three"
    );
    assert_eq!(list.alloc(10), Some(0), "and the whole pool is allocatable");
}

/// Coalescing works from either side, not just when the freed block happens
/// to sit after its neighbour.
#[test]
fn coalescing_merges_the_neighbour_on_either_side() {
    for order in [[0u32, 4], [4, 0]] {
        let mut list = FreeList::new(8);
        assert_eq!(list.alloc(4), Some(0));
        assert_eq!(list.alloc(4), Some(4));
        for start in order {
            list.free(start, 4);
        }
        assert_eq!(
            list.largest_free(),
            8,
            "freeing in the order {order:?} left the list fragmented"
        );
    }
}

// --- the pool ---

/// A vertex capacity a draw's signed base vertex could not address is
/// refused at creation, before any device object exists.
///
/// This is the guard the draw call's conversion is allowed to call
/// unreachable on, so it has to be shown to actually reject something —
/// a capacity check that never fires would make that `unreachable!` a
/// claim about nothing.
#[test]
fn a_vertex_capacity_a_draw_could_not_address_is_refused() {
    let (recorder, device, _) = open();
    let error = MeshPool::new(
        device.as_ref(),
        &MeshPoolDesc {
            label: Some("far too large"),
            vertex_capacity: u32::MAX,
            index_capacity: 8,
            mesh_capacity: TEST_MESHES,
        },
    )
    .expect_err("a draw cannot address that many vertices");
    assert!(
        matches!(error, MeshPoolError::VertexCapacityTooLarge { .. }),
        "got: {error:?}"
    );
    assert_eq!(
        recorder.total_live_objects(),
        0,
        "a refused pool creates nothing"
    );
    // And the largest capacity a draw *can* address is accepted, so the
    // check above is a boundary rather than a blanket refusal. The buffer is
    // never allocated by the null backend, which is what makes asking for
    // one this size a test rather than an out-of-memory.
    let pool = MeshPool::new(
        device.as_ref(),
        &MeshPoolDesc {
            label: Some("at the boundary"),
            vertex_capacity: i32::MAX as u32,
            index_capacity: 8,
            mesh_capacity: TEST_MESHES,
        },
    )
    .expect("the largest addressable capacity is not too large");
    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// A device without timeline semaphores drains with `wait_idle` and its
/// meshes still become resident — the same fallback
/// `crcbl::GpuContext::retire_to` takes, and a whole branch that no other
/// test enters.
#[test]
fn a_device_without_timeline_semaphores_drains_with_wait_idle() {
    let recorder = Recorder::new();
    let instance = NullInstance::portable().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    // Not `for_adapter`: its required features include the timeline
    // semaphore this test exists to do without.
    let device = instance
        .create_device(&DeviceDesc {
            label: None,
            adapter: adapter.id,
            required_features: Features::COMPUTE,
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("the portable null adapter opens");
    assert!(
        !device
            .caps()
            .features
            .contains(Features::TIMELINE_SEMAPHORE),
        "this test is only meaningful on a device that has none"
    );
    let queue = device.queue(QueueKind::Graphics).expect("always present");

    let mut pool = pool(device.as_ref(), 64, 64);
    let handle = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "cube",
                vertices: &vertex_bytes(4),
                indices: &[0, 1, 2],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("it fits");
    let signals: Vec<_> = recorder
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::Submitted { signals, .. } => Some(signals),
            _ => None,
        })
        .collect();
    assert_eq!(
        signals,
        vec![Vec::new()],
        "there is no timeline to signal, so the submit names none"
    );
    assert_eq!(pool.mesh(handle), None, "and it is still not resident");

    pool.flush(device.as_ref()).expect("wait_idle always works");
    assert!(
        recorder
            .events()
            .iter()
            .any(|event| matches!(event, Event::WaitedIdle)),
        "the fallback is `wait_idle`; nothing else can drain this device"
    );
    assert!(
        pool.mesh(handle).is_some(),
        "and the mesh is resident afterwards, or this device could never draw"
    );

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// A pool that cannot fit a mesh says so by name, and takes nothing: the
/// vertex range the failed upload had already reserved is given back, or a
/// pool would leak space every time an index pool filled first.
#[test]
fn an_upload_that_does_not_fit_fails_by_name_and_reserves_nothing() {
    let (recorder, device, queue) = open();
    // Room for the vertices, not for the indices.
    let mut pool = pool(device.as_ref(), 64, 8);
    let before = pool.vertex_space();

    let error = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "too many indices",
                vertices: &vertex_bytes(4),
                indices: &[0; 16],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect_err("16 indices do not fit in 8");
    assert!(
        matches!(
            error,
            MeshPoolError::PoolExhausted {
                pool: "index",
                requested: 16,
                capacity: 8,
                ..
            }
        ),
        "got: {error:?}"
    );
    assert_eq!(
        pool.vertex_space(),
        before,
        "the vertex range reserved before the index pool refused must come back"
    );
    assert!(
        !recorder
            .events()
            .iter()
            .any(|event| matches!(event, Event::Submitted { .. })),
        "a refused upload submits nothing"
    );
    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **The bug this design exists to prevent.** The mesh has been uploaded —
/// the copy is recorded and submitted — and it is still not something a
/// caller can draw, because the timeline value it was uploaded under has
/// not been observed to pass. Only [`MeshPool::flush`] makes it resident.
///
/// What this cannot show is a *real* GPU still executing the copy: the null
/// backend records commands rather than running them, and satisfies every
/// wait immediately. So this pins the gate's existence, not its timing —
/// the timing is `crcbl-vk`'s e2e suite, where the cube either has vertices
/// or does not.
#[test]
fn a_mesh_is_not_resident_until_its_upload_is_flushed() {
    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 64, 64);
    let handle = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "cube",
                vertices: &vertex_bytes(4),
                indices: &[0, 1, 2, 0, 2, 3],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("it fits");

    assert!(
        recorder
            .events()
            .iter()
            .any(|event| matches!(event, Event::Submitted { .. })),
        "the copy really was submitted; residency is not just 'nothing happened yet'"
    );
    assert_eq!(
        pool.mesh(handle),
        None,
        "an unflushed mesh must not hand out a range"
    );

    pool.flush(device.as_ref()).expect("the null device drains");
    assert_eq!(
        pool.mesh(handle),
        Some(MeshRange {
            uv_range: UvRange::default(),
            base_vertex: 0,
            base_index: 0,
            index_count: 6,
            bounds: local_bounds(&vertex_bytes(4)),
            flags: 0,
        }),
        "and once the timeline has passed, it must"
    );

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// The upload signals the pool's timeline, which is what residency is
/// waiting on. A submit with no signal would make `flush` wait for a value
/// nothing ever reaches.
#[test]
fn an_upload_signals_the_pools_timeline() {
    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 64, 64);
    pool.upload(
        device.as_ref(),
        queue,
        &MeshUpload {
            label: "cube",
            vertices: &vertex_bytes(4),
            indices: &[0, 1, 2],
            uv_range: UvRange::default(),
            flags: 0,
        },
    )
    .expect("it fits");

    let signals: Vec<_> = recorder
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::Submitted { signals, .. } => Some(signals),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "one upload, one submit");
    assert_eq!(
        signals[0].len(),
        1,
        "the submit must signal something, or nothing can wait for it"
    );
    assert_eq!(
        signals[0][0].value, 1,
        "the first upload is timeline value 1"
    );
    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// Two meshes land at different bases, and the second's copies are offset
/// by the first's size in **bytes** — the one place the element/byte
/// conversion could go wrong without any test noticing.
///
/// And by the *right* stride in each of the two vertex regions, which is
/// what says the pool really de-interleaved rather than writing one array
/// twice.
#[test]
fn a_second_mesh_lands_after_the_first_in_both_pools() {
    /// Where the attribute region of a 64-vertex pool begins, in bytes.
    ///
    /// Written out rather than taken from `MeshPool::attribute_base`: this
    /// is the assertion that the boundary is the capacity, and a test that
    /// asked the pool where it put things would agree with any answer.
    const ATTRIBUTES_AT: u64 = 64 * POSITION_STRIDE as u64;

    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 64, 64);
    for (label, vertices, indices) in [
        ("first", 4u32, vec![0u32, 1, 2, 0, 2, 3]),
        ("second", 3, vec![0u32, 1, 2]),
    ] {
        pool.upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label,
                vertices: &vertex_bytes(vertices),
                indices: &indices,
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("both fit");
    }
    pool.flush(device.as_ref()).expect("drains");

    let copies: Vec<BufferCopy> = recorder
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::CopyBufferToBuffer(copy) => Some(copy),
            _ => None,
        })
        .collect();
    assert_eq!(
        copies.len(),
        6,
        "two meshes, and three copies each: the two vertex streams and the indices"
    );
    // First mesh: every region at the start of its own.
    assert_eq!(copies[0].dst_offset, 0, "the first mesh's positions");
    assert_eq!(
        copies[1].dst_offset, ATTRIBUTES_AT,
        "and its attributes, past every position the pool can hold"
    );
    assert_eq!(copies[2].dst_offset, 0, "and its indices");
    // Second mesh: four vertices and six indices further in — and the two
    // vertex regions step by *different* strides, which is the whole of
    // what the split is and the one thing an interleaved pool could not do.
    assert_eq!(
        copies[3].dst_offset,
        4 * POSITION_STRIDE as u64,
        "the second mesh's positions"
    );
    assert_eq!(
        copies[4].dst_offset,
        ATTRIBUTES_AT + 4 * ATTRIBUTE_STRIDE as u64,
        "and its attributes, at its own base inside the attribute region"
    );
    assert_eq!(copies[5].dst_offset, 6 * INDEX_STRIDE);
    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// Freeing a mesh returns its space and stops its handle resolving, so a
/// stale handle cannot draw whatever moved in.
#[test]
fn freeing_a_mesh_returns_its_space_and_retires_its_handle() {
    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 64, 64);
    let handle = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "cube",
                vertices: &vertex_bytes(8),
                indices: &[0; 12],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("it fits");
    pool.flush(device.as_ref()).expect("drains");
    assert_eq!(pool.vertex_space(), (64 - 8, 64 - 8));

    assert!(
        pool.free(device.as_ref(), handle).expect("the write lands"),
        "the handle names a live mesh"
    );
    assert_eq!(pool.vertex_space(), (64, 64), "and its space comes back");
    assert_eq!(pool.index_space(), (64, 64));
    assert_eq!(pool.mesh(handle), None, "the handle stops resolving");
    assert_eq!(pool.table_index(handle), None, "and names no table entry");
    assert!(
        !pool
            .free(device.as_ref(), handle)
            .expect("nothing to write"),
        "and a second free is refused"
    );
    assert_eq!(
        pool.vertex_space(),
        (64, 64),
        "a refused free must not double-count the space"
    );

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

// --- the mesh table ---

/// **The table is what the pool says it is, after a sequence of allocations
/// and frees.** Decoded out of the buffer's own bytes, entry by entry,
/// against what [`MeshPool::mesh`] hands the CPU for the same handle.
///
/// The sequence is chosen so that no single mistake passes: three meshes,
/// so an entry landing at the wrong stride is visible; a free in the
/// *middle*, so the surviving neighbours must be untouched; and a fourth
/// upload afterwards, which takes the freed slot and must replace that
/// entry rather than append past it.
#[test]
fn the_table_matches_the_pool_through_allocations_and_frees() {
    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 64, 64);

    // Distinct sizes, so no two meshes have interchangeable entries — and
    // distinct flags, because the flag word is the one column a row could
    // drop and still light every mesh in this tree correctly: a flat quad's
    // derivative frame is its authored frame, so no frame read off a device
    // can tell a pool that wrote the bit from one that wrote zero. Only the
    // bytes can.
    let handles: Vec<MeshHandle> = [
        (4u32, 6usize, GpuMesh::MESH_AUTHORED_TANGENTS),
        (3, 3, 0),
        (5, 9, GpuMesh::MESH_AUTHORED_TANGENTS),
    ]
    .into_iter()
    .map(|(vertices, indices, flags)| {
        pool.upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "mesh",
                vertices: &vertex_bytes(vertices),
                indices: &vec![0u32; indices],
                uv_range: UvRange::default(),
                flags,
            },
        )
        .expect("they fit")
    })
    .collect();
    pool.flush(device.as_ref()).expect("drains");

    let live = |pool: &MeshPool, recorder: &Recorder, handles: &[MeshHandle]| {
        let table = table(recorder, pool);
        for handle in handles {
            let range = pool.mesh(*handle).expect("resident");
            let index = pool.table_index(*handle).expect("resident") as usize;
            assert_eq!(
                table[index],
                entry(range),
                "entry {index} does not hold {handle:?}'s range"
            );
        }
    };
    live(&pool, &recorder, &handles);
    // The ranges really are different, or the comparison above would hold
    // for a table that wrote the same entry three times.
    let ranges: Vec<MeshRange> = handles
        .iter()
        .map(|handle| pool.mesh(*handle).expect("resident"))
        .collect();
    assert_eq!(
        ranges[1].base_vertex, 4,
        "the second starts after the first"
    );
    assert_eq!(ranges[2].base_vertex, 7, "and the third after the second");
    // And the flags reached the CPU side as uploaded, or the comparison
    // above is two zeroes agreeing.
    assert_eq!(
        ranges.iter().map(|range| range.flags).collect::<Vec<u32>>(),
        [
            GpuMesh::MESH_AUTHORED_TANGENTS,
            0,
            GpuMesh::MESH_AUTHORED_TANGENTS
        ],
        "the pool must keep each mesh's flags, not the first's or none"
    );

    // Free the middle one. Its entry is cleared and its neighbours' are not.
    let freed = pool.table_index(handles[1]).expect("resident");
    assert!(
        pool.free(device.as_ref(), handles[1])
            .expect("the write lands")
    );
    let after = table(&recorder, &pool);
    assert_eq!(
        after[freed as usize],
        GpuMesh::default(),
        "a freed mesh's entry must be cleared"
    );
    live(&pool, &recorder, &[handles[0], handles[2]]);

    // And a fourth mesh takes the freed slot, replacing that entry rather
    // than landing past the ones already there.
    let reused = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "fourth",
                vertices: &vertex_bytes(2),
                indices: &[0; 3],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("the freed space fits it");
    pool.flush(device.as_ref()).expect("drains");
    assert_eq!(
        pool.table_index(reused),
        Some(freed),
        "the freed table slot is the one handed out again"
    );
    live(&pool, &recorder, &[handles[0], handles[2], reused]);
    assert_ne!(
        table(&recorder, &pool)[freed as usize],
        GpuMesh::default(),
        "and the slot is no longer the empty range"
    );

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// **What an instance naming a freed mesh resolves to**, which is the
/// contract the module docs state: the empty range, and specifically *not*
/// the range of whatever mesh moved into the space.
///
/// A table left stale is the obvious defect and this is what fails on it —
/// the freed mesh's entry would still name vertices that are now the
/// second mesh's, so an instance pointing at it would draw geometry it has
/// no relationship with rather than nothing at all.
#[test]
fn an_instance_naming_a_freed_mesh_resolves_to_the_empty_range() {
    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 64, 64);
    let first = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "first",
                vertices: &vertex_bytes(4),
                indices: &[0; 6],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("it fits");
    pool.flush(device.as_ref()).expect("drains");
    let mesh_id = pool.table_index(first).expect("resident");
    let freed_range = pool.mesh(first).expect("resident");

    assert!(
        pool.free(device.as_ref(), first).expect("the write lands"),
        "the mesh was live"
    );

    // The successor lands in the space the freed mesh had, which is what
    // makes a stale entry actively wrong rather than merely out of date.
    let second = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "second",
                vertices: &vertex_bytes(4),
                indices: &[0; 6],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("the freed space fits it");
    pool.flush(device.as_ref()).expect("drains");
    assert_eq!(
        pool.mesh(second).expect("resident"),
        freed_range,
        "this test is only meaningful while the successor takes the same space"
    );

    // The mesh id the instance still carries. The successor took the same
    // *slot* too, so the entry is the successor's — see the module docs on
    // the case a `u32` id cannot tell apart, which is why this is asserted
    // against the successor rather than against the empty range here.
    assert_eq!(pool.table_index(second), Some(mesh_id));

    // With the successor gone the entry is empty again, and that is what an
    // instance holding `mesh_id` reads: `index_count == 0`, no geometry —
    // rather than a range naming somebody else's vertices.
    assert!(pool.free(device.as_ref(), second).expect("the write lands"));
    assert_eq!(
        table(&recorder, &pool)[mesh_id as usize],
        GpuMesh::default(),
        "an id whose mesh was freed must resolve to the empty range"
    );

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// Every entry is the empty range before anything is uploaded, so an
/// instance naming a slot no mesh has ever occupied reads no geometry
/// rather than whatever the driver left in the buffer.
///
/// Asserted on the *write* rather than only on the contents: the null
/// backend hands out a zeroed buffer, so reading zeroes back says nothing
/// about whether anything cleared it — and a real driver's host-visible
/// allocation is not zeroed. The two halves together are the claim: the
/// whole table was written, and what it holds is empty ranges.
#[test]
fn a_fresh_table_is_empty_ranges() {
    let (recorder, device, _) = open();
    let pool = pool(device.as_ref(), 64, 64);
    assert_eq!(pool.mesh_capacity(), TEST_MESHES);

    let table_writes: Vec<(u64, usize)> = recorder
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::BufferWritten {
                buffer,
                offset,
                len,
            } if buffer == pool.table_buffer() => Some((offset, len)),
            _ => None,
        })
        .collect();
    assert_eq!(
        table_writes,
        [(0, TEST_MESHES as usize * MESH_ENTRY_STRIDE)],
        "creating a pool must clear the whole table, once"
    );
    assert_eq!(
        table(&recorder, &pool),
        vec![GpuMesh::default(); TEST_MESHES as usize],
        "and what it cleared it to is empty ranges"
    );

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// A table with no entry left refuses by name, and takes nothing: the
/// refused upload must not consume pool space, or a caller that retried
/// after making room would find less of it than before.
#[test]
fn a_full_mesh_table_fails_by_name_and_reserves_nothing() {
    let (recorder, device, queue) = open();
    let mut pool = MeshPool::new(
        device.as_ref(),
        &MeshPoolDesc {
            label: Some("two meshes"),
            vertex_capacity: 64,
            index_capacity: 64,
            mesh_capacity: 2,
        },
    )
    .expect("the null backend accepts every descriptor");
    let upload = |pool: &mut MeshPool| {
        pool.upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "mesh",
                vertices: &vertex_bytes(2),
                indices: &[0; 3],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
    };
    let first = upload(&mut pool).expect("room");
    upload(&mut pool).expect("room");
    let before = pool.vertex_space();

    let error = upload(&mut pool).expect_err("two meshes fill a table of two");
    assert!(
        matches!(
            error,
            MeshPoolError::MeshTableFull {
                capacity: 2,
                in_use: 2
            }
        ),
        "got: {error:?}"
    );
    assert_eq!(
        pool.vertex_space(),
        before,
        "a refused upload must reserve nothing, however much room the pools have"
    );

    // And a freed entry is handed out again, so the refusal is the table's
    // size rather than the pool having given up.
    pool.flush(device.as_ref()).expect("drains");
    assert!(pool.free(device.as_ref(), first).expect("the write lands"));
    upload(&mut pool).expect("the freed entry");

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// A cube's worth of real geometry goes in and comes back out as the three
/// integers a draw takes.
#[test]
fn the_cube_becomes_three_integers() {
    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 1024, 1024);
    let handle = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "cube",
                vertices: &mesh::cube_vertex_bytes(),
                indices: &mesh::cube_indices(),
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("a cube is small");
    pool.flush(device.as_ref()).expect("drains");
    let range = pool.mesh(handle).expect("flushed");
    assert_eq!(range.base_vertex, 0);
    assert_eq!(range.base_index, 0);
    assert_eq!(range.index_count as usize, mesh::CUBE_INDEX_COUNT);
    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// The bounds the table carries are the box the uploaded vertices actually
/// fit in, per mesh.
///
/// Checked against positions decoded out of
/// [`mesh::cube_vertices`](crcbl_shaders::mesh::cube_vertices) — the struct
/// form — where the pool reads the packed bytes, so the two paths agree only
/// if both are right. And checked against the *table*, not against the
/// range, because the range is the pool repeating itself: a
/// [`MeshRange`] and the entry derived from it cannot disagree.
///
/// The pyramid is here because it is the case a pool that wrote one
/// constant box for every mesh would pass without: it is not the cube's
/// size and it is not centred where the cube is.
#[test]
fn each_mesh_gets_the_bounds_of_its_own_vertices() {
    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 1024, 1024);
    let cube = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "cube",
                vertices: &mesh::cube_vertex_bytes(),
                indices: &mesh::cube_indices(),
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("a cube is small");
    let pyramid = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "pyramid",
                vertices: &mesh::pyramid_vertex_bytes(),
                indices: &mesh::pyramid_indices(),
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect("a pyramid is small");
    pool.flush(device.as_ref()).expect("drains");

    // The oracle: the same positions, through the decoded vertex structs.
    let expected =
        |vertices: &[mesh::MeshVertex]| {
            Aabb::from_points(vertices.iter().map(|vertex| {
                Vec3::new(vertex.position[0], vertex.position[1], vertex.position[2])
            }))
            .expect("both meshes have vertices")
        };
    let cube_bounds = expected(&mesh::cube_vertices());
    let pyramid_bounds = expected(&mesh::pyramid_vertices());
    assert_ne!(
        cube_bounds, pyramid_bounds,
        "the two meshes must have different boxes, or this test cannot tell \
         per-mesh bounds from one constant"
    );

    let entries = table(&recorder, &pool);
    for (handle, bounds) in [(cube, cube_bounds), (pyramid, pyramid_bounds)] {
        let entry = entries[pool.table_index(handle).expect("resident") as usize];
        assert_eq!(entry.bounds_min, bounds.min.to_array());
        assert_eq!(entry.bounds_max, bounds.max.to_array());
        assert_eq!(
            pool.mesh(handle).expect("resident").bounds,
            bounds,
            "and the range agrees with the table"
        );
    }

    // A freed mesh's entry goes back to all zeroes, bounds included —
    // otherwise the cull pass would keep testing a box for geometry that is
    // no longer there.
    pool.free(device.as_ref(), cube).expect("the entry clears");
    let after_free = table(&recorder, &pool);
    let cleared = after_free[pool.mesh_capacity() as usize - 1];
    assert_eq!(cleared, GpuMesh::default(), "an unused slot is still empty");
    let freed = after_free[0];
    assert_eq!(freed, GpuMesh::default(), "and so is the freed one");

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// Vertex data that is not a whole number of vertices is refused before
/// anything is allocated: the pool holds one vertex format, and bytes that
/// are not it would silently shift every following mesh.
#[test]
fn vertex_data_of_the_wrong_stride_is_refused() {
    let (recorder, device, queue) = open();
    let mut pool = pool(device.as_ref(), 64, 64);
    let error = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "ragged",
                vertices: &[0u8; VERTEX_STRIDE + 1],
                indices: &[0, 1, 2],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect_err("49 bytes is not a whole number of vertices");
    assert!(
        matches!(error, MeshPoolError::VertexStrideMismatch { .. }),
        "got: {error:?}"
    );
    assert_eq!(pool.vertex_space(), (64, 64), "and nothing was reserved");

    let error = pool
        .upload(
            device.as_ref(),
            queue,
            &MeshUpload {
                label: "empty",
                vertices: &[],
                indices: &[],
                uv_range: UvRange::default(),
                flags: 0,
            },
        )
        .expect_err("a mesh needs both halves");
    assert!(
        matches!(error, MeshPoolError::EmptyMesh { .. }),
        "got: {error:?}"
    );

    pool.destroy(device.as_ref());
    recorder.assert_valid();
}

/// Everything created is destroyed, staging buffers included — and a pool
/// destroyed with an upload still in flight releases that too.
#[test]
fn a_pool_leaks_nothing() {
    let (recorder, device, queue) = open();
    let before = recorder.total_live_objects();
    let mut pool = pool(device.as_ref(), 64, 64);
    pool.upload(
        device.as_ref(),
        queue,
        &MeshUpload {
            label: "flushed",
            vertices: &vertex_bytes(4),
            indices: &[0, 1, 2],
            uv_range: UvRange::default(),
            flags: 0,
        },
    )
    .expect("fits");
    pool.flush(device.as_ref()).expect("drains");
    pool.upload(
        device.as_ref(),
        queue,
        &MeshUpload {
            label: "still staged",
            vertices: &vertex_bytes(4),
            indices: &[0, 1, 2],
            uv_range: UvRange::default(),
            flags: 0,
        },
    )
    .expect("fits");
    assert!(recorder.total_live_objects() > before);

    pool.destroy(device.as_ref());
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "every object created must be destroyed, staged or not"
    );
    recorder.assert_valid();
}

/// A pool error that has to travel as a [`HalError`] keeps its message
/// rather than becoming a generic failure — which is the whole reason the
/// exhaustion error names its numbers.
#[test]
fn a_pool_error_flattens_into_the_seams_without_losing_its_message() {
    let exhausted = MeshPoolError::PoolExhausted {
        pool: "vertex",
        requested: 5,
        largest_free: 4,
        total_free: 8,
        capacity: 10,
    };
    let message = exhausted.to_string();
    let flattened = HalError::from(exhausted);
    assert_eq!(flattened.to_string(), message);

    // And a seam error stays itself rather than being wrapped in a string.
    let hal = MeshPoolError::Hal(HalError::OutOfDeviceMemory);
    assert!(
        matches!(HalError::from(hal), HalError::OutOfDeviceMemory),
        "a HalError must not be stringified on the way through"
    );
}
