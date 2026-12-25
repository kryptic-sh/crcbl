//! Construction and teardown of [`DrawGen`].

use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use crcbl_hal::{
    BindGroupDesc, BindGroupHandle, BufferDesc, BufferHandle, BufferUsage, Device, HalError,
    MemoryLocation, ResourceState,
};
use crcbl_shaders::draw_gen::DrawMode;
use crcbl_shaders::{clear_counters, cull as cull_shader, draw_gen};

use crate::compute::bound;
use crate::texture::UploadBatch;

use super::{DrawGen, DrawGenDesc, DrawGenPipelines, Rollback};

impl DrawGen {
    /// Builds every bind group per frame and every buffer between the passes,
    /// against `pipelines` — the layouts and pipelines it dispatches, which it
    /// keeps a reference to and does not build. One [`DrawGenPipelines`] serves
    /// every generator a renderer makes.
    ///
    /// `uploads` carries the one start-up copy this makes: the one that zeroes
    /// the hysteresis state, described on [`group_state`](Self::group_state).
    /// It is recorded, not submitted, so **no frame may run these passes until
    /// the caller has submitted that batch** — waiting, with
    /// [`UploadBatch::submit`], or, with [`UploadBatch::submit_deferred`], to
    /// the queue the frames go to. A renderer building several of these
    /// submits all of their copies in one submission.
    ///
    /// # Errors
    ///
    /// [`HalError`] from any seam call. A failure part-way through releases
    /// everything already created, so a caller that gives up leaves nothing
    /// behind — and [abandons](UploadBatch::abandon) `uploads`, which by then
    /// may hold a copy into a buffer that release destroyed.
    ///
    /// # Panics
    ///
    /// If `instances` is empty or `bucket_meshes` is: a ring with no buffers has
    /// nothing to bind, and a table with no buckets generates no draws at all.
    /// Also if `desc` asks for [`DrawMode::Occlusion`] and `pipelines` was built
    /// without the occlusion phases.
    pub fn new(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        pipelines: &Arc<DrawGenPipelines>,
        desc: &DrawGenDesc<'_>,
    ) -> Result<Self, HalError> {
        assert!(
            desc.mode != DrawMode::Occlusion || pipelines.has_occlusion(),
            "an occlusion generator dispatches the occlusion phases, and these pipelines were \
             built without them"
        );
        assert!(
            !desc.instances.is_empty(),
            "draw generation needs at least one instance buffer to cull"
        );
        assert!(
            !desc.bucket_meshes.is_empty(),
            "draw generation with no buckets would generate no draws"
        );
        assert_eq!(
            desc.bucket_modes.len(),
            desc.bucket_meshes.len(),
            "one material mode per bucket: a shorter table would key a bucket on a mode that \
             belongs to another bucket, or to nothing, and the instances meant for it would \
             scatter nowhere and never be drawn"
        );
        assert_eq!(
            desc.bucket_clusters.len(),
            desc.bucket_meshes.len(),
            "one cluster count per bucket: a shorter table would leave a bucket's mesh dispatch \
             reading a cluster count that belongs to another bucket, or to nothing"
        );
        assert_eq!(
            desc.bucket_cluster_bases.len(),
            desc.bucket_meshes.len(),
            "one cluster base per bucket: a shorter table would leave a range of buckets drawn \
             in one call reading a cluster base that belongs to another bucket, or to nothing"
        );
        let mut rollback = Rollback::default();
        match Self::build(device, uploads, pipelines, desc, &mut rollback) {
            Ok(built) => Ok(built),
            Err(error) => {
                uploads.abandon();
                rollback.run(device);
                Err(error)
            }
        }
    }

    fn build(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        pipelines: &Arc<DrawGenPipelines>,
        desc: &DrawGenDesc<'_>,
        rollback: &mut Rollback,
    ) -> Result<Self, HalError> {
        let stem = desc.label.unwrap_or("draw generation");
        let bucket_count = u32::try_from(desc.bucket_meshes.len())
            .map_err(|_| HalError::InvalidDescriptor("more buckets than a u32".to_string()))?;
        let capacity = desc.instance_capacity;
        // **The survivor list carries tags above the index**, so a capacity
        // reaching them would be instance indices read back as faces or as an
        // occlusion verdict.
        if capacity > cull_shader::ENTRY_INDEX_MASK + 1 {
            return Err(HalError::InvalidDescriptor(format!(
                "{capacity} instances do not fit the {} a survivor entry indexes below its tags",
                cull_shader::ENTRY_INDEX_MASK + 1
            )));
        }
        let draw_regions = desc.mode.regions();
        // Checked here, once, because the shader indexes the whole buffer with a
        // `uint` and every accessor below does the same arithmetic unchecked.
        let runs_words = draw_gen::runs_words(capacity, bucket_count, desc.mode == DrawMode::Faces)
            .ok_or_else(|| {
                HalError::InvalidDescriptor(format!(
                    "{capacity} instances and {bucket_count} buckets lay out more survivor and run \
                 words than a u32 addresses"
                ))
            })?;
        let spec = BuildSpec {
            stem,
            capacity,
            bucket_count,
            draw_regions,
            runs_words,
        };

        let tables = build_tables(&spec, device, uploads, desc, rollback)?;
        let frames = desc.instances.len();
        let buffers = build_frame_buffers(&spec, device, desc, rollback, &tables)?;
        let groups = build_bind_groups(device, desc, pipelines, &buffers, &tables, rollback)?;

        rollback.disarm();
        Ok(Self {
            tables: tables.tables,
            table_offsets: tables.table_offsets,
            clear_params: tables.clear_params,
            group_state: tables.group_state,
            group_stride: tables.group_stride,
            gen_params: buffers.gen_params,
            cull_params: buffers.cull_params,
            visible_count: buffers.visible_count,
            runs: buffers.runs,
            args: buffers.args,
            counts: buffers.counts,
            clear_groups: groups.clear_groups,
            cull_groups: groups.cull_groups,
            gen_groups: groups.gen_groups,
            pipelines: Arc::clone(pipelines),
            bucket_count,
            capacity,
            runs_words,
            hidden_view: desc.hidden_view,
            task_lanes: desc.task_lanes,
            mode: desc.mode,
            frame_modes: (0..frames).map(|_| AtomicU32::new(0)).collect(),
        })
    }

    /// Releases everything it owns, in dependency order, and gives back its
    /// reference to the shared [`DrawGenPipelines`] — which this destroys only
    /// if it was the last. The device must be idle.
    pub fn destroy(self, device: &dyn Device) {
        for group in self
            .gen_groups
            .into_iter()
            .chain(self.cull_groups)
            .chain(self.clear_groups)
        {
            device.destroy_bind_group(group);
        }
        DrawGenPipelines::release(self.pipelines, device);
        for buffer in [self.tables, self.clear_params, self.group_state]
            .into_iter()
            .chain(self.gen_params)
            .chain(self.cull_params)
            .chain(self.visible_count)
            .chain(self.runs)
            .chain(self.args)
            .chain(self.counts)
        {
            device.destroy_buffer(buffer);
        }
    }
}

/// What each build step sizes and labels its resources from.
struct BuildSpec<'a> {
    stem: &'a str,
    capacity: u32,
    bucket_count: u32,
    draw_regions: u32,
    runs_words: u32,
}

/// The host-written tables buffer, the hysteresis state buffer and the
/// clear-params block, with the values later steps read back from them.
struct TableSetup {
    tables: BufferHandle,
    table_offsets: draw_gen::TableOffsets,
    clear_params: BufferHandle,
    group_state: BufferHandle,
    group_stride: u32,
    counts_words: u32,
}

/// One frame in flight's slice of every ring the generator owns.
struct FrameBuffers {
    gen_params: Vec<BufferHandle>,
    cull_params: Vec<BufferHandle>,
    visible_count: Vec<BufferHandle>,
    runs: Vec<BufferHandle>,
    args: Vec<BufferHandle>,
    counts: Vec<BufferHandle>,
}

/// One bind group of every kind, per frame in flight.
struct FrameGroups {
    clear_groups: Vec<BindGroupHandle>,
    cull_groups: Vec<BindGroupHandle>,
    gen_groups: Vec<BindGroupHandle>,
}

/// Creates a buffer and records it for rollback.
fn create_buffer(
    device: &dyn Device,
    rollback: &mut Rollback,
    desc: &BufferDesc<'_>,
) -> Result<BufferHandle, HalError> {
    let handle = device.create_buffer(desc)?;
    rollback.buffers.push(handle);
    Ok(handle)
}

/// Packs and uploads the host-written tables, the hysteresis state's zeroing
/// fill and the clear-params block.
fn build_tables(
    spec: &BuildSpec<'_>,
    device: &dyn Device,
    uploads: &mut UploadBatch<'_>,
    desc: &DrawGenDesc<'_>,
    rollback: &mut Rollback,
) -> Result<TableSetup, HalError> {
    let stem = spec.stem;
    let capacity = spec.capacity;
    let bucket_count = spec.bucket_count;
    let draw_regions = spec.draw_regions;

    // **Every host-written table in one buffer**, because the draw-argument
    // pass has eight storage bindings to spend and a WebGPU device
    // guarantees no more — see the module docs. They are packed together
    // rather than any other set because they are the ones written at build
    // and never per frame: the bucket table, its material modes, its cluster
    // counts, and topic 25's three selection tables all follow
    // residency and nothing else.
    //
    // `pack_tables` is what pads an empty selection region out to one zeroed
    // record, which is the ordinary case for a renderer whose meshes have no
    // hierarchy — a mesh's `first_level` names element zero of the level
    // region whether it has a DAG or not.
    let packed = draw_gen::pack_tables(
        desc.bucket_meshes,
        desc.bucket_modes,
        desc.bucket_clusters,
        desc.bucket_cluster_bases,
        desc.mesh_levels,
        desc.level_groups,
        desc.level_meshes,
    )
    .ok_or_else(|| {
        HalError::InvalidDescriptor("more table words than a u32 addresses".to_string())
    })?;
    let tables = create_buffer(
        device,
        rollback,
        &BufferDesc {
            label: Some(&format!("{stem} tables")),
            size: packed.bytes.len() as u64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        },
    )?;
    device.write_buffer(tables, 0, &packed.bytes)?;
    let table_offsets = packed.offsets;

    // Topic 25's hysteresis state. **Zeroed here and by
    // nothing else ever again**: `draw_gen.slang` reads an element before it
    // writes it, so what the buffer holds on the very first frame is a real
    // input, and freshly allocated device memory holds whatever it holds. A
    // state that is not monotone up a DAG is a cut with a hole in it, so
    // this is the one write that keeps every later frame's induction
    // standing.
    //
    // Device-local like every other buffer a shader writes here, for the
    // reason the module docs give: D3D12 has no unordered-access view of an
    // upload-heap resource. So the zero arrives by a **start-up staging
    // copy** rather than a `write_buffer` — and not by the clearing
    // dispatch, which runs inside every frame. Running it twice would erase
    // exactly the history this buffer exists to carry, and once is what a
    // copy submitted before the first frame is. It joins the caller's
    // batch, whose `submit` is that before; `UploadBatch::fill` is where
    // the copy and its barriers are.
    //
    // At least one word per instance even when nothing resident has a
    // hierarchy, because a zero-length buffer is not a descriptor any
    // backend binds and both shaders index it unconditionally.
    let group_stride = u32::try_from(desc.level_groups.len())
        .map_err(|_| HalError::InvalidDescriptor("more groups than a u32".to_string()))?
        .max(1);
    let group_state_bytes = u64::from(capacity) * u64::from(group_stride) * 4;
    let group_state = create_buffer(
        device,
        rollback,
        &BufferDesc {
            label: Some(&format!("{stem} lod group state")),
            size: group_state_bytes,
            usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        },
    )?;
    uploads.fill(
        &format!("{stem} lod group state"),
        group_state,
        &vec![
            0u8;
            usize::try_from(group_state_bytes).map_err(|_| HalError::InvalidDescriptor(
                format!(
                    "the lod group state is {group_state_bytes} bytes, which does not \
                         fit this host's address space"
                )
            ))?
        ],
        ResourceState::ShaderReadWrite,
    )?;

    let clear_params = create_buffer(
        device,
        rollback,
        &BufferDesc {
            label: Some(&format!("{stem} clear params")),
            size: clear_counters::PARAMS_BYTES as u64,
            usage: BufferUsage::UNIFORM,
            memory: MemoryLocation::HostUpload,
        },
    )?;
    // The argument buffer's length in words, from the crate that owns the
    // argument layout — so the clearing shader never re-declares it. Every
    // region's structures, end to end.
    let args_words = draw_regions * bucket_count * draw_gen::DRAW_ARGS_WORDS as u32;
    // The counts-and-extents buffer's: every region's counts and extents,
    // then every region's flat task dispatches.
    let counts_words = draw_gen::flat_args_word(bucket_count, draw_regions, draw_regions, 0, 0);
    device.write_buffer(
        clear_params,
        0,
        &clear_counters::Params {
            args_words,
            counts_words: bucket_count,
            stats_words: cull_shader::STATS_WORDS,
            // Everything behind region 0's counts: its extents, then every
            // further region's counts and extents, which alternate, and
            // the flat task dispatches behind them all.
            mesh_args_words: counts_words - bucket_count,
        }
        .to_bytes(),
    )?;

    Ok(TableSetup {
        tables,
        table_offsets,
        clear_params,
        group_state,
        group_stride,
        counts_words,
    })
}

/// Creates one buffer of every per-frame ring.
fn build_frame_buffers(
    spec: &BuildSpec<'_>,
    device: &dyn Device,
    desc: &DrawGenDesc<'_>,
    rollback: &mut Rollback,
    tables: &TableSetup,
) -> Result<FrameBuffers, HalError> {
    let stem = spec.stem;
    let capacity = spec.capacity;
    let bucket_count = spec.bucket_count;
    let draw_regions = spec.draw_regions;
    let runs_words = spec.runs_words;
    let table_offsets = tables.table_offsets;
    let counts_words = tables.counts_words;

    let frames = desc.instances.len();
    let mut gen_params = Vec::with_capacity(frames);
    let mut cull_params = Vec::with_capacity(frames);
    let mut visible_count = Vec::with_capacity(frames);
    let mut runs = Vec::with_capacity(frames);
    let mut args = Vec::with_capacity(frames);
    let mut counts = Vec::with_capacity(frames);
    for frame in 0..frames {
        // The static half is written here and the camera half in
        // `begin_frame`, so a frame that never called it still names the
        // right bucket count rather than reading a zeroed block.
        let params = create_buffer(
            device,
            rollback,
            &BufferDesc {
                label: Some(&format!("{stem} params {frame}")),
                size: draw_gen::PARAMS_BYTES as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            },
        )?;
        device.write_buffer(
            params,
            0,
            &draw_gen::Params {
                bucket_count,
                visible_capacity: capacity,
                group_stride: tables.group_stride,
                bucket_modes_at: table_offsets.bucket_modes_at,
                bucket_clusters_at: table_offsets.bucket_clusters_at,
                mesh_levels_at: table_offsets.mesh_levels_at,
                level_groups_at: table_offsets.level_groups_at,
                level_meshes_at: table_offsets.level_meshes_at,
                bucket_lookup_at: table_offsets.bucket_lookup_at,
                task_lanes: desc.task_lanes,
                flat_segments_at: table_offsets.flat_segments_at,
                ..draw_gen::Params::default()
            }
            .to_bytes(),
        )?;
        gen_params.push(params);
        cull_params.push(create_buffer(
            device,
            rollback,
            &BufferDesc {
                label: Some(&format!("{stem} cull params {frame}")),
                size: cull_shader::PARAMS_BYTES as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            },
        )?);
        // `TRANSFER_SRC` on all four, and it is not there for tidiness:
        // everything these passes produce is written by a shader and read by
        // another, so a copy out is the *only* way anything can check that
        // what they produced is what a CPU would have recorded. `crcbl-vk`'s
        // `draw_gen` end-to-end does exactly that, and topic 03 §3.6's
        // culling-stats ring — the one readback the frame loop is allowed —
        // is the counter below.
        //
        // `TRANSFER_DST` on the three the clearing dispatch owns, so a test
        // can poison them — see the module docs. They are device-local like
        // everything else here: nothing writes them from the host any more.
        //
        // **Two words, not one**, and they belong to different passes: the
        // cull dispatch counts surviving instances into the first and
        // `mesh_cluster.slang`'s amplification stage counts surviving
        // clusters into the second. One buffer keeps §3.6's ring at one
        // readback — see [`crcbl_shaders::cull::STATS_WORDS`].
        visible_count.push(create_buffer(
            device,
            rollback,
            &BufferDesc {
                label: Some(&format!("{stem} cull stats {frame}")),
                size: u64::from(cull_shader::STATS_WORDS) * 4,
                usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_SRC | BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::DeviceLocal,
            },
        )?);
        // The survivor list, its routes, the per-bucket runs and their
        // starts, in that order, in one buffer — see the module docs.
        // `cull.slang` writes the first `capacity` words and
        // `draw_gen.slang` the rest; nothing reads a word of one region
        // through another, and the shader is bound the whole buffer once
        // because a read-only view of part of it beside a writable view of
        // the rest is a usage conflict on WebGPU.
        //
        // **One capacity of runs however many buckets there are**: a word
        // per bucket is all the bucket count still costs here.
        runs.push(create_buffer(
            device,
            rollback,
            &BufferDesc {
                label: Some(&format!("{stem} visible and bucket runs {frame}")),
                size: u64::from(runs_words) * 4,
                usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::DeviceLocal,
            },
        )?);
        args.push(create_buffer(
            device,
            rollback,
            &BufferDesc {
                label: Some(&format!("{stem} draw args {frame}")),
                size: u64::from(draw_regions)
                    * u64::from(bucket_count)
                    * draw_gen::DRAW_INDEXED_ARGS_BYTES as u64,
                usage: BufferUsage::STORAGE
                    | BufferUsage::INDIRECT
                    | BufferUsage::TRANSFER_SRC
                    | BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::DeviceLocal,
            },
        )?);
        // The per-bucket draw counts, then the mesh path's dispatch extents
        // — one buffer, on the argument buffer's terms exactly: written by
        // the same pass, zeroed by the same one, and read by a driver rather
        // than by a shader, so `INDIRECT`, and `TRANSFER_SRC` so a test can
        // read back what the GPU decided.
        //
        // Merged because no pass reads both, so the buffer is never in two
        // resource states at once — see [`GeneratedDraws::counts`], and the
        // module docs on why a binding had to go.
        counts.push(create_buffer(
            device,
            rollback,
            &BufferDesc {
                label: Some(&format!(
                    "{stem} draw counts and mesh dispatch args {frame}"
                )),
                size: u64::from(counts_words) * 4,
                usage: BufferUsage::STORAGE
                    | BufferUsage::INDIRECT
                    | BufferUsage::TRANSFER_SRC
                    | BufferUsage::TRANSFER_DST,
                memory: MemoryLocation::DeviceLocal,
            },
        )?);
    }

    Ok(FrameBuffers {
        gen_params,
        cull_params,
        visible_count,
        runs,
        args,
        counts,
    })
}

/// Creates the clear, cull and draw-generation bind groups, one of each per
/// frame in flight.
fn build_bind_groups(
    device: &dyn Device,
    desc: &DrawGenDesc<'_>,
    pipelines: &Arc<DrawGenPipelines>,
    buffers: &FrameBuffers,
    tables: &TableSetup,
    rollback: &mut Rollback,
) -> Result<FrameGroups, HalError> {
    let frames = desc.instances.len();
    let mut clear_groups = Vec::with_capacity(frames);
    let mut cull_groups = Vec::with_capacity(frames);
    let mut gen_groups = Vec::with_capacity(frames);
    for frame in 0..frames {
        let group = device.create_bind_group(&BindGroupDesc {
            label: Some("clear counters"),
            layout: pipelines.clear_layout,
            entries: &[
                bound(0, tables.clear_params),
                bound(1, buffers.visible_count[frame]),
                bound(2, buffers.args[frame]),
                bound(3, buffers.counts[frame]),
            ],
            variable_count: None,
        })?;
        rollback.bind_groups.push(group);
        clear_groups.push(group);

        // **This frame's slot of every ring, not a shared buffer.** Binding
        // one buffer here for every group would undo the ring and put a
        // frame's writes where the previous frame is still reading.
        let group = device.create_bind_group(&BindGroupDesc {
            label: Some("cull"),
            layout: pipelines.cull_layout,
            entries: &[
                bound(0, buffers.cull_params[frame]),
                bound(1, desc.instances[frame]),
                bound(2, desc.mesh_table),
                // The survivor list is the front of the buffer whose later
                // regions hold the routes, the runs and their starts; this
                // pass writes only the front and `CullParams::capacity` is
                // what bounds it there.
                bound(3, buffers.runs[frame]),
                bound(4, buffers.visible_count[frame]),
            ],
            variable_count: None,
        })?;
        rollback.bind_groups.push(group);
        cull_groups.push(group);

        let group = device.create_bind_group(&BindGroupDesc {
            label: Some("draw args"),
            layout: pipelines.gen_layout,
            entries: &[
                bound(0, buffers.gen_params[frame]),
                bound(1, desc.instances[frame]),
                bound(2, desc.mesh_table),
                bound(3, buffers.visible_count[frame]),
                bound(4, tables.tables),
                bound(5, buffers.runs[frame]),
                bound(6, buffers.args[frame]),
                bound(7, buffers.counts[frame]),
                bound(8, tables.group_state),
            ],
            variable_count: None,
        })?;
        rollback.bind_groups.push(group);
        gen_groups.push(group);
    }

    Ok(FrameGroups {
        clear_groups,
        cull_groups,
        gen_groups,
    })
}
