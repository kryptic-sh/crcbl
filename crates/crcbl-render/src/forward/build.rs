//! Building the renderer from a scene description and retiring its start-up
//! uploads.

use super::*;

impl ForwardRenderer {
    /// Builds both pipelines and makes [`scene::demo`] resident.
    ///
    /// [`ForwardRenderer::with_scene`] with the engine's own description, and
    /// nothing else — so the frame this draws is the one the golden suite has
    /// always compared, and every existing caller is untouched.
    ///
    /// `target_format` must be the format the tonemap pass will render into —
    /// dynamic rendering checks pipeline and attachment formats against each
    /// other at pass-begin time, not at creation.
    ///
    /// # Errors
    ///
    /// [`HalError`], on [`ForwardRenderer::with_scene`]'s terms.
    pub fn new(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
    ) -> Result<Self, HalError> {
        Self::with_scene(device, queue, target_format, &scene::demo())
    }

    /// Builds both pipelines and makes `scene` resident.
    ///
    /// Everything in the description is created here and never grows: the
    /// geometry pools, the cluster pool, the material table, the page, the
    /// instance array and the bucket table are all sized and filled once. See
    /// [`crate::scene`] for why that split is where the seam is, and for the
    /// four places a description's *order* decides what the frame looks like.
    ///
    /// `target_format` must be the format the tonemap pass will render into —
    /// dynamic rendering checks pipeline and attachment formats against each
    /// other at pass-begin time, not at creation.
    ///
    /// # No description is too small
    ///
    /// One mesh and one material row is a scene, and so is
    /// [`scene::demo`]'s four and three. Nothing on this type names a
    /// description entry by position any more — the five `set_*` demo wrappers
    /// that did are gone, and [`ForwardRenderer::add_instance`] takes the mesh
    /// and the row a caller wrote its **own** description in.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] if the description cannot be made
    /// resident as written: a page layer that is not its kind's extent's worth of
    /// RGBA8, a page kind holding layers at no extent, a material row naming a
    /// layer that kind's page has not got, a DAG carrying a vertex array for anything but each of its
    /// levels, a cluster array with a read outside itself in it (see
    /// [`MeshClusters::check`]), or more vertices, indices, mesh table entries or
    /// material rows than [`SceneDesc::capacities`] reserves — that last naming the pool, the
    /// capacity and what the description needs, because the answer to it is to
    /// raise the number. Every one of those is settled **before the first device
    /// object exists**, so a refusal leaks nothing.
    ///
    /// [`HalError`] otherwise, from any seam call — including the geometry a
    /// pool refuses for itself, such as vertex bytes that are not a whole number
    /// of vertices. A backend that cannot build a pipeline says so here rather
    /// than drawing nothing later, and a failure part-way through releases
    /// everything already created, so a caller that retries or exits leaves
    /// nothing behind.
    pub fn with_scene(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        scene: &SceneDesc<'_>,
    ) -> Result<Self, HalError> {
        Self::with_scene_serviced(device, queue, target_format, scene, &mut || {})
    }

    /// [`ForwardRenderer::with_scene`], calling `service` between the steps of
    /// the build so the thread running it can keep its window alive.
    ///
    /// # What it is for: a build on the thread that owns the window
    ///
    /// The build needs the device, so it runs on whichever thread holds it —
    /// for a game that is the loop thread, which also owns the window, and a
    /// desktop marks a window hung when its thread takes no message for a few
    /// seconds (see `crcbl_shell::Shell::keep_alive`). A game passes
    /// `&mut || shell.keep_alive()` here and the window keeps answering for the
    /// whole build.
    ///
    /// # Where it is called
    ///
    /// Where the time is, which was measured rather than guessed. With a cold
    /// driver shader cache — a player's first launch, or the first after a
    /// driver update — **pipeline creation is most of the build**. Measured in
    /// 2026-09 on an RX 7900 XTX, release, building one glTF scene: 2.2 to 2.4 s
    /// on Vulkan and 1.9 to 2.2 s on D3D12 cold against 0.25 s warm, while the
    /// mesh and page uploads took about 0.1 s either way. So `service` runs
    /// after every mesh upload (each level of a DAG), after every page layer's
    /// mip chain and each page's upload, after each of the camera's
    /// post-processing subsystems, before every round of the mesh-pass
    /// pipelines, and between the build's other phases. The water and grass
    /// passes are not built here: the first frame with a body or a field
    /// builds them, unless the caller builds them first under the same kind of
    /// `service` with [`prepare_content`](Self::prepare_content).
    ///
    /// **The longest gap left is about one pipeline**, and a pipeline cannot be
    /// split: on that scene, cold, it was the forward pass's colour pipeline
    /// at 0.31 s on Vulkan and 0.36 s on D3D12, where the build without calls
    /// had been one gap of 2 s. Warm, the longest was about 0.04 s. A machine
    /// eight times slower under contention still calls back inside the five
    /// seconds Windows allows.
    ///
    /// **One condition on that bound.** The mesh-pass pipelines are compiled
    /// as one batch on a device that can take them from several
    /// threads, in rounds of a small fixed number of pipelines with `service`
    /// on this thread before each — see `crate::pipeline_batch`. A driver that
    /// compiles side by side finishes a round in about its slowest compile, so
    /// the bound holds. One that serialises its compiles internally takes a
    /// whole round's worth between two calls, which is still bounded — the
    /// round is capped — but leaves about a quarter of the headroom above: a
    /// machine twice as slow rather than eight times. On a device that cannot take
    /// pipelines from several threads, `service` runs before each pipeline as
    /// it always did.
    ///
    /// `service` sees nothing of the build and cannot touch the renderer or the
    /// scene. Whatever reaches the window meanwhile — input, a resize, a close
    /// request — is the caller's to keep for later, as
    /// `crcbl_shell::Shell::keep_alive` does.
    ///
    /// # Errors
    ///
    /// [`ForwardRenderer::with_scene`]'s, on its terms: a failure part-way
    /// through releases everything already created.
    pub fn with_scene_serviced(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        scene: &SceneDesc<'_>,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        Self::build_on_path(
            device,
            queue,
            target_format,
            scene,
            device.preferred_geometry_path(),
            service,
        )
    }

    /// Builds exactly the requested geometry tail, independently of the device's
    /// performance preference. Capabilities remain available to other callers.
    ///
    /// # Errors
    ///
    /// Returns [`HalError::UnsupportedFeatures`] before creating device objects
    /// when the requested tail lacks its required feature. Other failures follow
    /// [`Self::with_scene`]'s rollback contract.
    pub fn with_scene_on_path(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        scene: &SceneDesc<'_>,
        geometry_path: GeometryPath,
    ) -> Result<Self, HalError> {
        Self::build_on_path(
            device,
            queue,
            target_format,
            scene,
            geometry_path,
            &mut || {},
        )
    }

    /// The body of [`Self::with_scene_on_path`] and
    /// [`Self::with_scene_serviced`], calling `service` where the latter
    /// documents.
    fn build_on_path(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        scene: &SceneDesc<'_>,
        geometry_path: GeometryPath,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        let required = match geometry_path {
            GeometryPath::MeshShader => crcbl_hal::Features::MESH_SHADER,
            GeometryPath::IndirectCount => crcbl_hal::Features::DRAW_INDIRECT_COUNT,
            GeometryPath::IndirectPerBatch => crcbl_hal::Features::empty(),
        };
        let missing = required.difference(device.caps().features);
        if !missing.is_empty() {
            return Err(HalError::UnsupportedFeatures { missing });
        }
        crcbl_frame::require_frame_queue(device, queue, "a forward renderer")?;
        let mut rollback = Rollback::default();
        // **One submission and no wait for the build's small uploads**: the
        // placeholders, the split-sum and area-light tables, and every view's
        // and shadow cull's start-up fills are recorded into this batch as they
        // are created, and submitted once the renderer is whole. Each used to
        // be its own submit and `wait_idle`, and on Mesa's ANV the first submit
        // on a fresh device costs several milliseconds and every later round
        // trip about half of one. The geometry pools, the pages and the probe
        // table still submit for themselves, all of them before this batch's
        // submission, and none of them reads anything it writes.
        //
        // The batch is submitted without a wait: every reader of what it
        // writes is a frame on this same queue, after it, which is all the
        // ordering the copies need — see `PendingUpload`. Its staging is
        // retired by the first `begin_frame` that finds its semaphore
        // signalled, or waited for by `destroy`.
        let mut uploads = UploadBatch::new(device, queue, "forward");
        match Self::build(
            device,
            &mut uploads,
            target_format,
            scene,
            geometry_path,
            &mut rollback,
            service,
        ) {
            // The submit is the build's last fallible step, so nothing can
            // fail between it and the renderer owning the upload: a failed
            // submit leaves nothing pending, and `destroy` finds an empty list.
            Ok(mut renderer) => match uploads.submit_deferred() {
                Ok(pending) => {
                    renderer.uploads_in_flight.push(pending);
                    Ok(renderer)
                }
                Err(error) => {
                    renderer.destroy(device);
                    Err(error)
                }
            },
            Err(error) => {
                // The batch first, so nothing it recorded is still pending when
                // the rollback destroys what it recorded into.
                drop(uploads);
                rollback.run(device);
                Err(error)
            }
        }
    }

    /// Releases every start-up upload the GPU is known to be past, without
    /// blocking — the first thing each `begin_frame` does.
    ///
    /// # Errors
    ///
    /// [`HalError`] from reading a semaphore — a lost device. What was not
    /// released stays in the list.
    pub(super) fn retire_uploads(&mut self, device: &dyn Device) -> Result<(), HalError> {
        let mut index = 0;
        while index < self.uploads_in_flight.len() {
            if self.uploads_in_flight[index].poll(device)? {
                // Retired, so dropping it releases nothing and logs nothing.
                drop(self.uploads_in_flight.swap_remove(index));
            } else {
                index += 1;
            }
        }
        Ok(())
    }

    /// Blocks until every start-up upload has landed and releases them, before
    /// `caller` destroys anything their copies write.
    ///
    /// A failed wait is a lost device. What it would have released is leaked
    /// rather than freed under the GPU, and said so in the log; the caller goes
    /// on, as a destroy has nothing to hand an error to.
    pub(super) fn wait_for_uploads(&mut self, device: &dyn Device, caller: &str) {
        for mut pending in self.uploads_in_flight.drain(..) {
            if let Err(error) = pending.wait(device) {
                crcbl_core::log::warn!(
                    "ForwardRenderer::{caller}: a start-up upload's wait failed ({error}); its \
                     staging buffers are leaked rather than freed under the GPU"
                );
                // Dropping it is the leak, and it logs one of its own.
            }
        }
    }

    /// The body of [`ForwardRenderer::with_scene`], recording what it has
    /// created into `rollback` as it goes and calling `service` where
    /// [`ForwardRenderer::with_scene_serviced`] documents.
    ///
    /// The small start-up uploads go into `uploads`, which the caller submits
    /// once this has returned the renderer — nothing here may read them on the
    /// GPU first. What still submits for itself takes the batch's queue.
    fn build(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        target_format: Format,
        scene: &SceneDesc<'_>,
        geometry_path: GeometryPath,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        // Before anything exists, so a refused description leaks nothing — see
        // `check_scene`, which is where that placement is argued.
        Self::check_scene(scene)?;
        let queue = uploads.queue();

        // Resolved before anything is created, because it decides the *shape*
        // of what is created — the bind group layout, which pipeline kind the
        // pass builds, and what a bucket's constant block says. A device on the
        // mesh path never builds the raster pipeline and a device on either
        // indirect tail never builds the mesh one, which is what makes "the
        // frame came out of the mesh stage" a fact about the object graph
        // rather than a claim about a branch.
        let emit = EmitTail::from_path(geometry_path);
        // And whether that tail draws a range of buckets per call, which only
        // changes what the passes record — the constant blocks carry the words
        // both shapes read — so it decides nothing about what is created.
        let range_limit = emit.range_limit(&device.caps());
        // **A second capability, asked separately.** `Features::TASK_SHADER` is
        // not implied by `MESH_SHADER`, so §3.5's per-cluster cull is an
        // amplification stage this renderer builds where the device has one and
        // leaves out where it does not — and a device without it keeps drawing
        // through `mesh_cluster.slang`'s un-amplified `meshMain`, which culls
        // nothing and emits every cluster. Same picture, more work.
        let culls_clusters = emit.is_mesh()
            && device
                .caps()
                .features
                .contains(crcbl_hal::Features::TASK_SHADER);

        let env = BuildEnv {
            device,
            queue,
            scene,
            target_format,
            emit,
            culls_clusters,
            range_limit,
        };

        let tables = Self::build_scene_tables(&env, rollback, service)?;
        let buckets = Self::build_bucket_tables(&env, &tables);
        let clusters = Self::build_clusters(&env, &tables, &buckets, rollback, service)?;
        let mesh_layout = Self::build_mesh_layout(&env, rollback)?;
        let draw_constants = Self::build_draw_constants_buffer(&env, &buckets, rollback)?;
        let images = Self::build_scene_images(&env, uploads, rollback, service)?;
        let pipelines = Self::build_mesh_pipelines(&env, &buckets, mesh_layout, rollback, service)?;
        let built = BuiltScene {
            tables,
            buckets,
            clusters,
            mesh_layout,
            draw_constants,
            images,
            pipelines,
        };

        Self::build_primary_view(&env, uploads, &built, rollback, service)?;
        let writes = {
            let primary = rollback.primary.as_ref().expect("just stored");
            Self::write_draw_constants(&env, &built, primary)?
        };
        let shadow_views = Self::build_shadow_views(&env, uploads, &built, rollback, service)?;
        let tonemap = Self::build_tonemap(&env, rollback, service)?;

        // No field, so no pass: the frame every caller of this type drew
        // before grass existed. The two calm wind layers are one texel each
        // and are what makes a field with no weather set still.
        //
        // **Before the literal that builds the renderer, not inside it**: the
        // literal moves the camera, the shared draw pipelines and the pools out
        // of the rollback, so a failure inside it would leak them.
        // `GrassScene::new` releases its own half on failure, and the literal
        // then has nothing that can fail.
        let grass = GrassScene::new(device, uploads, FRAMES_IN_FLIGHT)?;

        Ok(Self::assemble(
            &env,
            built,
            writes,
            shadow_views,
            tonemap,
            rollback,
            grass,
        ))
    }

    /// The bucket table, one run per material mode the description holds.
    fn bucket_lists(env: &BuildEnv<'_, '_, '_>, tables: &SceneTables) -> BucketLists {
        let scene = env.scene;
        let emit = env.emit;
        let residents = &tables.residents;

        // The two compute passes, and the buffers the draws come out of. Built
        // here rather than beside the pipelines below because the mesh bind
        // group names one of its buffers, so it has to exist first.
        //
        // The bucket table, and the one place its order is decided.
        //
        // **Built by walking the description**, which is what makes a duplicate
        // structurally impossible rather than refused: every bucket's mesh id is
        // the id of the description mesh it came from, and two description
        // meshes are two uploads with two table entries however alike their
        // geometry is. That matters because `draw_gen.slang`'s scatter takes the
        // *first* bucket whose mesh id matches, so a second bucket naming one
        // mesh would never draw anything at all.
        //
        // One bucket per mesh, except for two things. A DAG is one bucket where
        // an amplification stage picks its cut per cluster and one per level
        // where the cull pass picks a uniform one — see [`buckets_for`]. And the
        // whole run is repeated once per **material mode** the scene holds, so
        // an instance's mode picks a bucket exactly as its mesh does; see
        // [`ForwardRenderer::bucket_modes`].
        //
        // **Mode-major: every mesh's run for one mode, then the next mode's.**
        // A mode picks the pipeline a pass binds, so this makes each pipeline's
        // partition — [`ForwardRenderer::depth_partitions`] and
        // [`ForwardRenderer::sided_partitions`] — one contiguous run of
        // buckets, which a device with a draw index records as one ranged call
        // rather than a call per bucket — and which the mesh tail behind a
        // task stage must have, because it draws each partition as one flat
        // call of its run. `DEPTH_MODES` order makes a sided partition one run
        // too: opaque sits beside masked, and double-sided beside both.
        //
        // **Once per mode the scene holds, not once per mode that exists.** A
        // scene whose materials are all opaque gets exactly the table it always
        // had — same length, same order, same bytes — so the twin costs nothing
        // where nothing is masked, which is every demo and every golden here. A
        // bucket is not free: every pass records one indirect call per bucket
        // per view, and every generator holds its run start.
        let scene_modes: Vec<u32> = {
            let held: Vec<u32> = DEPTH_MODES
                .into_iter()
                .filter(|mode| {
                    scene
                        .materials
                        .iter()
                        .any(|material| material.mode() == *mode)
                })
                .collect();
            // A description with no materials at all still needs a bucket per
            // mesh, or nothing it holds can be drawn.
            if held.is_empty() {
                vec![DEPTH_MODES[0]]
            } else {
                held
            }
        };
        // One mode's run: every description mesh's levels, in description
        // order. `bucket_bases` is where each mesh starts within it, so the
        // tables below can be filled in mesh by mesh rather than by re-deriving
        // the arithmetic; mode slot `s` of the mesh is `s` runs further on.
        let mut mode_run: Vec<u32> = Vec::new();
        let mut bucket_bases: Vec<usize> = Vec::with_capacity(residents.len());
        for resident in residents {
            bucket_bases.push(mode_run.len());
            mode_run
                .extend_from_slice(&resident.levels[..buckets_for(resident.levels.len(), emit)]);
        }
        let mut bucket_meshes: Vec<u32> = Vec::with_capacity(mode_run.len() * scene_modes.len());
        // The mode each of those buckets draws, in step with it.
        let mut bucket_modes: Vec<u32> = Vec::with_capacity(bucket_meshes.capacity());
        for mode in &scene_modes {
            bucket_meshes.extend_from_slice(&mode_run);
            bucket_modes.extend(std::iter::repeat_n(*mode, mode_run.len()));
        }
        let bucket_count = u32::try_from(bucket_meshes.len())
            .unwrap_or_else(|_| unreachable!("a table of a few buckets"));

        BucketLists {
            scene_modes,
            mode_run,
            bucket_bases,
            bucket_meshes,
            bucket_modes,
            bucket_count,
        }
    }

    /// The mesh-level and cluster-DAG tables every generator indexes.
    fn level_tables(env: &BuildEnv<'_, '_, '_>, tables: &SceneTables) -> LevelTables {
        let scene = env.scene;
        let emit = env.emit;
        let residents = &tables.residents;

        // Topic 25's selection tables, and the one thing that
        // decides whether `draw_gen.slang` takes a uniform cut at all.
        //
        // Every mesh id gets an entry, because the shader indexes this with
        // `GpuInstance::mesh` and an instance can name any of them; the default
        // is `MeshLevels::FLAT` pointing at a level run that is the mesh itself,
        // so a mesh with no hierarchy resolves back to itself with no branch.
        // **A DAG keeps that default on the mesh path**, which is how a device
        // already descending it per cluster avoids a second, coarser cut on top
        // of it — the suppression is data rather than a branch in the shader.
        //
        // **Sized by the mesh table's capacity, not by the meshes resident in
        // it**, because that is the invariant `draw_gen.slang`'s
        // `mesh_levels_of` states and indexes on: "every entry an instance can
        // name is filled". The read is unbounded and an instance's mesh id is a
        // bare table index, so a table sized to the description alone is an
        // out-of-range read of whatever the packer laid down next for any id the
        // description did not fill. What it finds there decides the frame: zeros
        // resolve to mesh 0 and draw another mesh's geometry, and a live
        // `group_count` sends `select_level`'s loop over a count no allocation
        // backs, which on radv is a hard GPU recovery rather than a wrong
        // picture. That is not a hypothetical: it is what a skinned instance
        // naming an alias entry did until 2026-08, before it learned to name its
        // source mesh instead.
        let table_len = usize::try_from(scene.capacities.meshes)
            .unwrap_or(usize::MAX)
            .max(
                usize::try_from(
                    residents
                        .iter()
                        .flat_map(|resident| resident.levels.iter().copied())
                        .max()
                        .unwrap_or_else(|| {
                            unreachable!("check_scene refused an empty description")
                        })
                        + 1,
                )
                .unwrap_or_else(|_| unreachable!("a table of a few meshes")),
            );
        let mut level_meshes: Vec<u32> = (0..table_len)
            .map(|id| u32::try_from(id).unwrap_or_else(|_| unreachable!("bounded by table_len")))
            .collect();
        let mut mesh_levels: Vec<level_select::MeshLevels> = level_meshes
            .iter()
            .map(|&id| level_select::MeshLevels {
                first_level: id,
                ..level_select::MeshLevels::FLAT
            })
            .collect();
        // Every DAG's groups end to end, in description order, and where each
        // one's run starts. `ClusterSelect` records name a group by its index in
        // *this* array — see `ClusterDag::selection_records`' `first_group` — so
        // several DAGs concatenate without `crcbl-shaders` knowing they did.
        let mut level_groups: Vec<level_select::LevelGroup> = Vec::new();
        let mut first_groups: Vec<u32> = Vec::with_capacity(residents.len());
        for (index, desc) in scene.meshes.iter().enumerate() {
            first_groups.push(
                u32::try_from(level_groups.len())
                    .unwrap_or_else(|_| unreachable!("a few dozen groups per DAG")),
            );
            let Geometry::Dag { dag, .. } = &desc.geometry else {
                continue;
            };
            let groups = dag.level_groups();
            let id = residents[index].id();
            mesh_levels[id as usize] = level_select::MeshLevels {
                first_group: first_groups[index],
                group_count: u32::try_from(groups.len())
                    .unwrap_or_else(|_| unreachable!("a DAG of a few dozen groups")),
                // **The mesh path suppresses the uniform cut with a top level of
                // zero, not with a group count of zero**, and the difference is
                // the hysteresis state: `draw_gen.slang` judges every group it is
                // given whatever level it answers, and the amplification stage
                // reads those answers. A record naming no groups would leave the
                // state untouched and every cluster of the patch collapsed. A
                // top level of zero makes the level loop's minimum unreachable,
                // so the instance routes to the mesh it already names — which is
                // level 0.
                first_level: if emit.is_mesh() {
                    id
                } else {
                    u32::try_from(level_meshes.len())
                        .unwrap_or_else(|_| unreachable!("a table of a few meshes"))
                },
                top_level: if emit.is_mesh() {
                    0
                } else {
                    u32::try_from(residents[index].levels.len() - 1)
                        .unwrap_or_else(|_| unreachable!("a DAG of a few levels"))
                },
            };
            level_groups.extend(groups);
            if !emit.is_mesh() {
                level_meshes.extend_from_slice(&residents[index].levels);
            }
        }

        LevelTables {
            mesh_levels,
            level_groups,
            level_meshes,
            first_groups,
        }
    }

    /// The bucket and level tables, built once in description order.
    fn build_bucket_tables(env: &BuildEnv<'_, '_, '_>, tables: &SceneTables) -> BucketTables {
        let lists = Self::bucket_lists(env, tables);
        let levels = Self::level_tables(env, tables);
        BucketTables {
            scene_modes: lists.scene_modes,
            mode_run: lists.mode_run,
            bucket_bases: lists.bucket_bases,
            bucket_meshes: lists.bucket_meshes,
            bucket_modes: lists.bucket_modes,
            bucket_count: lists.bucket_count,
            mesh_levels: levels.mesh_levels,
            level_groups: levels.level_groups,
            level_meshes: levels.level_meshes,
            first_groups: levels.first_groups,
        }
    }

    /// Builds the mesh-path cluster pool and the shadow selection rings.
    fn build_clusters(
        env: &BuildEnv<'_, '_, '_>,
        tables: &SceneTables,
        buckets: &BucketTables,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<ClusterTables, HalError> {
        let device = env.device;
        let emit = env.emit;
        let scene = env.scene;
        let residents = &tables.residents;
        let instance_buffers: &[BufferHandle] = &tables.instance_buffers;
        let scene_modes = &buckets.scene_modes;
        let mode_run = &buckets.mode_run;
        let bucket_bases = &buckets.bucket_bases;
        let bucket_meshes = &buckets.bucket_meshes;
        let first_groups = &buckets.first_groups;

        // §3.5's clusters, on the path that reads them and on no other. The
        // records are `crcbl-shaders`' — cooked, because the builder is
        // `crcbl-scene`'s and the renderer must not depend on that crate — and
        // they arrive in bucket-mesh order so a bucket's range is its own
        // index. See `crate::cluster_pool`.
        //
        // Before the draw generation below rather than after it, because the
        // per-bucket cluster counts are the x extent of each bucket's mesh
        // dispatch and that pass writes the argument structure carrying them.
        let mut bucket_clusters = vec![0u32; bucket_meshes.len()];
        let mut bucket_cluster_bases = vec![0u32; bucket_meshes.len()];
        let mut mesh_clusters: Vec<ClusterRange> = Vec::new();
        if emit.is_mesh() {
            // A flat mesh is one pool entry and its clusters carry
            // `ClusterSelect::ALWAYS`, so the descent draws them from every
            // camera; a DAG is **one entry per level**, laid end to end.
            let mut cooked: Vec<PooledMesh> = Vec::with_capacity(residents.len());
            // Where each description mesh's entries start, on `bucket_bases`'
            // terms — the two differ exactly where a DAG's levels are one bucket
            // and several entries.
            let mut entry_bases: Vec<usize> = Vec::with_capacity(residents.len());
            for (index, desc) in scene.meshes.iter().enumerate() {
                entry_bases.push(cooked.len());
                match &desc.geometry {
                    Geometry::Flat { clusters, .. } => {
                        cooked.push(PooledMesh::without_lod(clusters.clone()));
                    }
                    Geometry::Dag { dag, .. } => {
                        let selection = dag
                            .selection_records(&residents[index].vertex_bases, first_groups[index]);
                        for (level, records) in dag.levels.iter().zip(selection) {
                            cooked.push(PooledMesh {
                                clusters: level.clusters.clone(),
                                selection: records,
                            });
                        }
                    }
                }
            }

            let clusters = ClusterPool::new(device, "forward", &cooked)?;
            let range = |entry: usize| {
                clusters
                    .range(entry)
                    .unwrap_or_else(|| unreachable!("one range per entry, in order"))
            };
            // **A DAG's levels are one run, not one per bucket.** `concatenate`
            // lays the entries down in the order it was given them, so the
            // levels are contiguous: the bucket starts where level 0 does and
            // reaches to the end of the last level. That is what lets one
            // dispatch cover a cut spanning several of them — and it is why a
            // flat mesh, whose one entry is the whole sum, needs no second case.
            mesh_clusters.reserve(residents.len());
            for (index, resident) in residents.iter().enumerate() {
                let entry = entry_bases[index];
                let base = range(entry).base;
                let count: u32 = (entry..entry + resident.levels.len())
                    .map(|entry| range(entry).count)
                    .sum();
                // **Every one of this mesh's buckets, not only the first.** A
                // mode twin draws the same geometry, so it dispatches over the
                // same clusters; a twin left at zero launches no workgroup and
                // its instances vanish from the frame. One bucket per mode here,
                // because the mesh path takes `buckets_for` of one, each a whole
                // mode's run past the one before.
                for slot in 0..scene_modes.len() {
                    let bucket = slot * mode_run.len() + bucket_bases[index];
                    bucket_cluster_bases[bucket] = base;
                    bucket_clusters[bucket] = count;
                }
                mesh_clusters.push(ClusterRange { base, count });
            }

            rollback.clusters = Some(clusters);
            service();
        }

        // One ring per shadow view, indexed `[view][frame]`: topic 25's
        // observable, one word per resident cluster holding the cut the descent
        // chose — see `ShadowState::shadow_selection` for why a view cannot
        // share the camera's, which [`View::build`] allocates beside its cull.
        //
        // Allocated on the whole mesh path rather than only where there is an
        // amplification stage to write them, because the layout declares
        // CLUSTER_SELECTION_BINDING there — see the layout, which is where that is argued.
        let mut tile_selection: Vec<Vec<BufferHandle>> = Vec::new();
        if emit.is_mesh() {
            let count = rollback
                .clusters
                .as_ref()
                .unwrap_or_else(|| unreachable!("the mesh path implies a cluster pool"))
                .count();
            let mut ring = |label: &str| -> Result<Vec<BufferHandle>, HalError> {
                let mut buffers = Vec::with_capacity(instance_buffers.len());
                for frame in 0..instance_buffers.len() {
                    let buffer = device.create_buffer(&BufferDesc {
                        label: Some(&format!("{label} {frame}")),
                        size: u64::from(count) * 4,
                        usage: BufferUsage::STORAGE.union(BufferUsage::TRANSFER_SRC),
                        memory: MemoryLocation::DeviceLocal,
                    })?;
                    rollback.buffers.push(buffer);
                    buffers.push(buffer);
                }
                Ok(buffers)
            };
            for view in 0..SHADOW_VIEWS {
                tile_selection.push(ring(&format!("shadow selection {view}"))?);
            }
        }

        Ok(ClusterTables {
            bucket_clusters,
            bucket_cluster_bases,
            mesh_clusters,
            tile_selection,
        })
    }

    /// Creates the per-bucket draw-constants buffer and its dynamic offset stride.
    fn build_draw_constants_buffer(
        env: &BuildEnv<'_, '_, '_>,
        buckets: &BucketTables,
        rollback: &mut Rollback,
    ) -> Result<DrawConstants, HalError> {
        let device = env.device;
        let bucket_count = buckets.bucket_count;

        // A dynamic offset must be a multiple of the device's alignment, and one
        // block has to fit inside one stride. Read from the device rather than
        // assumed, exactly as `crate::sprite_pass` does: 256 on WebGPU, 64 on a
        // typical desktop Vulkan driver.
        //
        // One stride for both blocks, sized for the larger — see
        // [`DRAW_CONSTANTS_BLOCK_BYTES`]. Which of the two a bucket's block holds is
        // decided below.
        let alignment = device.caps().limits.min_uniform_buffer_offset_alignment;
        let draw_stride = u32::try_from(DRAW_CONSTANTS_BLOCK_BYTES.next_multiple_of(alignment))
            .map_err(|_| {
                HalError::InvalidDescriptor(format!(
                    "min_uniform_buffer_offset_alignment is {alignment}, which no dynamic \
                         offset can express"
                ))
            })?;
        let draw_constants = device.create_buffer(&BufferDesc {
            label: Some("mesh draw constants"),
            // A block per bucket per draw region: a region's draws name their
            // own run starts, and the mesh path's block names the region's
            // argument structure. See `crcbl_shaders::draw_gen::DRAW_REGIONS`.
            size: u64::from(draw_stride)
                * u64::from(bucket_count)
                * u64::from(crcbl_shaders::draw_gen::DRAW_REGIONS),
            usage: BufferUsage::UNIFORM,
            memory: MemoryLocation::HostUpload,
        })?;
        rollback.buffers.push(draw_constants);

        Ok(DrawConstants {
            buffer: draw_constants,
            stride: draw_stride,
        })
    }

    /// Creates the shadow atlas and every scene-owned image and sampler.
    fn build_scene_images(
        env: &BuildEnv<'_, '_, '_>,
        uploads: &mut UploadBatch<'_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<SceneImages, HalError> {
        let device = env.device;
        let atlas = Self::build_shadow_atlas_images(device, rollback)?;

        // The occlusion placeholder, beside the shadow one and for the same
        // reason: every group of this layout has to fill
        // [`AMBIENT_OCCLUSION_BINDING`], and most of them are built before the
        // graph has an occlusion image to name.
        //
        // **Uploaded rather than cleared**, unlike the depth placeholder above,
        // and the four bytes are the whole point — see
        // [`AMBIENT_OCCLUSION_NONE`], which is where each of them is argued.
        // Left undefined this would be a random ambient scale *and* a random
        // direction to steer it along, on any frame that fell back to it.
        let ambient_occlusion_placeholder = uploads.texture(
            "ssao placeholder",
            Format::Rgba8Unorm,
            (1, 1),
            &[&[&AMBIENT_OCCLUSION_NONE]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(ambient_occlusion_placeholder);

        // The contact-shadow placeholder, beside the occlusion one and on its
        // terms exactly: every group of this layout has to fill
        // [`CONTACT_SHADOW_BINDING`], and most of them are built before the graph
        // has a contact-shadow image to name. `0xFF` is `1.0` through `R8Unorm`,
        // so a fragment that reads this one is a fragment the sun reaches
        // unobstructed.
        let contact_shadow_placeholder = uploads.texture(
            "contact shadow placeholder",
            Format::R8Unorm,
            (1, 1),
            &[&[&[CONTACT_SHADOW_NONE]]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(contact_shadow_placeholder);

        // The probe-visibility placeholder, on the two above it's terms: every
        // group of this layout has to fill [`PROBE_VISIBILITY_BINDING`], and
        // nothing has been captured when they are built. One texel of
        // [`probe_visibility_none`], which no surface is further away than, so a
        // probe read through it keeps all of its weight.
        let probe_visibility_placeholder = uploads.texture(
            "probe visibility placeholder",
            Format::Rg32Float,
            (1, 1),
            &[&[&probe_visibility_none()]],
            ImageViewType::D2Array,
        )?;
        rollback.textures.push(probe_visibility_placeholder);

        // The split-sum `DFG` table, uploaded once and read by every frame this
        // renderer will draw — `crcbl_shaders::dfg` is where it is integrated,
        // committed and encoded, and `SPECULAR_ALBEDO_BINDING` is where it lands.
        //
        // **Cooked bytes rather than a computed image**: the integrator
        // importance-samples a lobe, which is `sin`, `cos` and a `powf`, and this
        // engine's goldens are compared across four backends with no tolerance.
        // Baking here would be four slightly different tables.
        //
        // **Every view's reflection march reads this same image** for its own
        // split-sum scale and bias — see `Ssr::dfg` — rather than uploading a
        // second copy of the same bytes per view.
        let specular_dfg = uploads.texture(
            "dfg table",
            // Two bytes of fixed point per channel, high byte first — see
            // `crcbl_shaders::dfg::PAIR_TEXEL_BYTES`, which argues why this is
            // not the `Rg16Float` the format's own doc anticipated.
            Format::Rgba8Unorm,
            (DFG_SIZE_U32, DFG_SIZE_U32),
            &[&[&dfg::pair_texels()]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(specular_dfg);

        // The area lights' fit, beside it and on its terms — cooked bytes for
        // the same reason, and `Rgba16Float` rather than fixed point because
        // these are matrix entries rather than shares of arriving light.
        // `crcbl_shaders::ltc::LTC_TEXEL_BYTES` argues the format.
        let ltc_table = uploads.texture(
            "ltc table",
            Format::Rgba16Float,
            (LTC_SIZE_U32, LTC_SIZE_U32),
            &[&[&ltc::texels()]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(ltc_table);

        // The sky's prefiltered table, which only the views' reflection
        // marches and the water surface read — uploaded here rather than per
        // view, for the DFG table's reason above. Fixed point: see
        // `crcbl_shaders::sky_prefilter::PREFILTER_TEXEL_BYTES`.
        let sky_prefilter = uploads.texture(
            "sky prefilter table",
            Format::Rgba8Unorm,
            (SKY_PREFILTER_SIZE_U32, SKY_PREFILTER_SIZE_U32),
            &[&[&sky_prefilter::texels()]],
            ImageViewType::D2,
        )?;
        rollback.textures.push(sky_prefilter);
        service();

        // **A comparison sampler, and that is the PCF.** Each
        // `SampleCmpLevelZero` returns the filtered fraction of four texels that
        // passed the test, so the shader's 3×3 kernel is nine hardware-bilinear
        // comparisons rather than nine raw fetches it averages itself.
        //
        // `Greater` for the engine's reversed-Z, exactly as the depth *test*
        // is: the receiver survives when it is nearer the light than whatever
        // the map stored. `SamplerDesc::compare` carries the same warning.
        //
        // Clamped on every axis so a receiver just outside a cascade's box
        // reads the edge rather than wrapping into the opposite corner — the
        // shader's own bounds check is what actually handles that case, and this
        // is the second line of defence one texel wide.
        let shadow_sampler = device.create_sampler(&SamplerDesc {
            label: Some("shadow comparison"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Nearest,
            address_mode: [SamplerAddressMode::ClampToEdge; 3],
            compare: Some(crcbl_hal::CompareOp::Greater),
            ..SamplerDesc::default()
        })?;
        rollback.samplers.push(shadow_sampler);

        Ok(SceneImages {
            shadow_atlas: atlas.atlas,
            shadow_atlas_view: atlas.atlas_view,
            shadow_placeholder: atlas.placeholder,
            shadow_placeholder_view: atlas.placeholder_view,
            shadow_sampler,
            ambient_occlusion_placeholder,
            contact_shadow_placeholder,
            probe_visibility_placeholder,
            specular_dfg,
            ltc_table,
            sky_prefilter,
        })
    }

    /// Builds the primary view from the scene and pipeline stage outputs.
    fn build_primary_view(
        env: &BuildEnv<'_, '_, '_>,
        uploads: &mut UploadBatch<'_>,
        built: &BuiltScene,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<(), HalError> {
        let device = env.device;
        let target_format = env.target_format;
        let emit = env.emit;
        let culls_clusters = env.culls_clusters;
        let scene = env.scene;
        let tables = &built.tables;
        let buckets = &built.buckets;
        let clusters = &built.clusters;
        let images = &built.images;
        let instance_buffers: &[BufferHandle] = &tables.instance_buffers;
        let mesh_table = tables.mesh_table;
        let material_buffer = tables.material_buffer;
        let page_bindings = tables.pages.bindings;
        let probe_buffers: &[BufferHandle] = &tables.probe_buffers;
        let bucket_meshes: &[u32] = &buckets.bucket_meshes;
        let bucket_modes: &[u32] = &buckets.bucket_modes;
        let bucket_clusters: &[u32] = &clusters.bucket_clusters;
        let bucket_cluster_bases: &[u32] = &clusters.bucket_cluster_bases;
        let mesh_levels: &[level_select::MeshLevels] = &buckets.mesh_levels;
        let level_groups: &[level_select::LevelGroup] = &buckets.level_groups;
        let level_meshes: &[u32] = &buckets.level_meshes;
        let vertices = tables.vertices;
        let draw_constants = built.draw_constants.buffer;
        let mesh_layout = built.mesh_layout;
        let draw_pipelines = rollback
            .draw_pipelines
            .as_ref()
            .unwrap_or_else(|| unreachable!("built ahead of the camera"));
        let specular_dfg = images.specular_dfg;
        let ltc_table = images.ltc_table;
        let sky_prefilter = images.sky_prefilter;
        let shadow_atlas_view = images.shadow_atlas_view;
        let shadow_sampler = images.shadow_sampler;
        let ambient_occlusion_placeholder = images.ambient_occlusion_placeholder;
        let contact_shadow_placeholder = images.contact_shadow_placeholder;
        let probe_visibility_placeholder = images.probe_visibility_placeholder;

        // --- the camera ---
        //
        // Everything the camera's picture needs of its own, built against the
        // scene resources above — see [`view`], which is where the line between
        // the two is drawn. Into the rollback whole as soon as it exists, so a
        // failure further down releases it with everything else.
        let slot_pages = vec![page_bindings; instance_buffers.len()];
        rollback.primary = Some(View::build(
            device,
            uploads,
            &ViewInputs {
                id: ViewId::PRIMARY,
                effects: RenderEffects::all(),
                // What the first frame resolves to unless a caller moves the
                // request before it: the default request against the device
                // effects this build hands the renderer below.
                expected: EffectRequest::default().resolve(RenderEffects::all()),
                // A renderer is built at full render scale; a caller that lowers
                // it before the first frame — a saved setting — has that
                // frame build the upscale.
                expected_upscale: false,
                background: ViewBackground::Scene,
                lighting: ViewLighting::Scene,
                target_format,
                emit,
                instances: instance_buffers,
                mesh_table,
                draw_pipelines,
                bucket_meshes,
                bucket_modes,
                bucket_clusters,
                bucket_cluster_bases,
                mesh_levels,
                level_groups,
                level_meshes,
                instance_capacity: scene.capacities.instances,
                light_capacity: scene.capacities.lights,
                clusters: rollback.clusters.as_ref(),
                task_lanes: view::task_lanes(culls_clusters),
                mesh_layout,
                vertices,
                draw_constants,
                materials: material_buffer,
                pages: &slot_pages,
                probes: probe_buffers,
                specular_dfg: specular_dfg.view,
                ltc_table: ltc_table.view,
                sky_prefilter: sky_prefilter.view,
                shadow_map: shadow_atlas_view,
                shadow_sampler,
                ambient_occlusion: ambient_occlusion_placeholder.view,
                contact_shadow: contact_shadow_placeholder.view,
                probe_visibility: probe_visibility_placeholder.view,
            },
            // Compiled in the mesh pass's batch above, and the view's from here.
            ViewPipelines {
                volumetric: rollback
                    .volumetric_pipelines
                    .take()
                    .unwrap_or_else(|| unreachable!("the mesh batch made the volume's set")),
                ssr: rollback
                    .ssr_pipelines
                    .take()
                    .unwrap_or_else(|| unreachable!("the mesh batch made the march's set")),
            },
            service,
        )?);

        Ok(())
    }

    /// Writes every bucket's constant block for every draw region.
    fn write_draw_constants(
        env: &BuildEnv<'_, '_, '_>,
        built: &BuiltScene,
        primary: &View,
    ) -> Result<DrawConstantWrites, HalError> {
        let device = env.device;
        let emit = env.emit;
        let bucket_count = built.buckets.bucket_count;
        let draw_stride = built.draw_constants.stride;
        let draw_constants = built.draw_constants.buffer;
        let bucket_meshes: &[u32] = &built.buckets.bucket_meshes;
        let bucket_cluster_bases: &[u32] = &built.clusters.bucket_cluster_bases;
        let bucket_clusters: &[u32] = &built.clusters.bucket_clusters;

        // Written here and never again: **which word holds** a bucket's run
        // start is fixed by the bucket table and the capacity, and both are
        // fixed at build. What varies per frame is where the run starts and how
        // much of it is filled, and the GPU writes both — the start into that
        // word, the count into the bucket's indirect arguments. See
        // `mesh.slang`'s header for why the block names a word rather than
        // carrying the start.
        //
        // Taken from the camera's generator and bound for every generator's
        // draws: the shadow culls and every secondary view are built from the
        // same table and the same capacity, so `bucket_start_word` answers the
        // same for all of them.
        let draws = &primary.draws;
        let mut bucket_constants = vec![0u32; bucket_meshes.len()];
        // **Every draw region's copy**, region 0's at the offsets
        // `bucket_constants` records and each further region a bucket count of
        // strides behind the one before: a region's draw reads its own run
        // start and — on the mesh path — its own argument structure, and the
        // two are the only words a region changes. See
        // `crcbl_shaders::draw_gen::DRAW_REGIONS`.
        for (region, (bucket, index)) in
            (0..crcbl_shaders::draw_gen::DRAW_REGIONS).flat_map(|region| {
                (0..bucket_count).map(move |bucket| (region, (bucket, bucket as usize)))
            })
        {
            let offset = (region * bucket_count + bucket) * draw_stride;
            if region == 0 {
                bucket_constants[index] = offset;
            }
            let start_at = draws.region_start_word(region, bucket);
            // The mesh path's block says three more things — where this
            // bucket's mesh's clusters are, how many it has, and which element
            // of the indirect arguments holds its instance count — because a
            // dispatch carries none of them and a `draw_indexed_indirect` does
            // not need them. All three are fixed when the bucket table is,
            // exactly like `start_at`.
            let block = if emit.is_mesh() {
                crcbl_shaders::meshlet::ClusterDrawConstants {
                    start_at,
                    cluster_base: bucket_cluster_bases[index],
                    cluster_count: bucket_clusters[index],
                    // The region's argument structure, which is where this
                    // region's instance count is.
                    bucket: region * bucket_count + bucket,
                    // The same number the draw-argument pass indexes the state
                    // with, taken from the object that owns the buffer rather
                    // than recomputed from the group table — the two indexing it
                    // differently is a cluster reading another instance's
                    // decision.
                    group_stride: draws.group_stride(),
                    // Where the group records are in the table buffer, from the
                    // object that packed it — the screen-error heatmap's one
                    // input that is not already in the frame block. Taken from
                    // `DrawGen` rather than recomputed here for `group_stride`'s
                    // reason: two spellings of one offset is an overlay reading
                    // another region's words as a group.
                    level_groups_at: draws.table_offsets().level_groups_at,
                    // The same two numbers again as words of that buffer,
                    // which is where a draw that is not the first of a ranged
                    // call reads them — `mesh_cluster.slang`'s "One call for
                    // a range of buckets". This bucket's, not the region's
                    // argument structure's: the tables hold one word a bucket.
                    cluster_base_at: draws.table_offsets().bucket_cluster_bases_at + bucket,
                    cluster_count_at: draws.table_offsets().bucket_clusters_at + bucket,
                    // Where this bucket's task chunks start in this region,
                    // and where the region's end: what a flat call binding
                    // this block searches between — `mesh_cluster.slang`'s
                    // `taskMain`.
                    chunk_starts_at: draws.chunk_start_word(region, bucket),
                    chunk_starts_end: draws.chunk_start_word(region, bucket_count),
                }
                .to_bytes()
                .to_vec()
            } else {
                // **The bucket's mesh, which is not always the drawn instance's.**
                // A uniform cut selects one of a DAG's levels and each level is
                // a mesh table entry of its own, so this is what says which
                // geometry the draw's index range belongs to; the instance goes
                // on naming level 0. See `mesh::DrawConstants::mesh`.
                mesh::DrawConstants {
                    start_at,
                    mesh: bucket_meshes[index],
                    mesh_at: draws.bucket_mesh_word(bucket),
                }
                .to_bytes()
                .to_vec()
            };
            device.write_buffer(draw_constants, u64::from(offset), &block)?;
        }

        let region_step = RegionStep {
            constants: bucket_count * draw_stride,
            args: draws.args_region_offset(1),
            counts: draws.counts_region_offset(1),
        };

        Ok(DrawConstantWrites {
            bucket_constants,
            region_step,
        })
    }

    /// Places every stage's output into the whole renderer.
    fn assemble(
        env: &BuildEnv<'_, '_, '_>,
        built: BuiltScene,
        writes: DrawConstantWrites,
        shadow_views: ShadowViews,
        tonemap: Tonemap,
        rollback: &mut Rollback,
        grass: GrassScene,
    ) -> Self {
        let device = env.device;
        let scene = env.scene;
        let target_format = env.target_format;
        let emit = env.emit;
        let culls_clusters = env.culls_clusters;
        let range_limit = env.range_limit;
        let BuiltScene {
            tables,
            buckets,
            clusters,
            mesh_layout,
            draw_constants: draw_constants_resources,
            images,
            pipelines,
        } = built;
        let DrawConstants {
            buffer: draw_constants,
            stride: _,
        } = draw_constants_resources;
        let SceneTables {
            residents,
            mesh_ids,
            skinnable_meshes,
            probe_occluders,
            vertices: _,
            mesh_table: _,
            pages,
            material_ids,
            material_buffer: _,
            probe_buffers: _,
            instance_buffers: _,
        } = tables;
        let ScenePages {
            base_color: base_color_page,
            normal: normal_page,
            mro: mro_page,
            emissive: emissive_page,
            extents: page_extents,
            layers: page_layers,
            anisotropy,
            sampler: base_color_sampler,
            bindings: page_bindings,
        } = pages;
        let BucketTables {
            scene_modes: _,
            mode_run: _,
            bucket_bases,
            bucket_meshes,
            bucket_modes,
            bucket_count: _,
            mesh_levels,
            level_groups,
            level_meshes,
            first_groups: _,
        } = buckets;
        let ClusterTables {
            bucket_clusters,
            bucket_cluster_bases,
            mesh_clusters,
            tile_selection: _,
        } = clusters;
        let SceneImages {
            shadow_atlas,
            shadow_atlas_view,
            shadow_placeholder,
            shadow_placeholder_view,
            shadow_sampler,
            ambient_occlusion_placeholder,
            contact_shadow_placeholder,
            probe_visibility_placeholder,
            specular_dfg,
            ltc_table,
            sky_prefilter,
        } = images;
        let MeshPipelines {
            mesh_pipeline_layout,
            mesh_pipeline,
            shadow_pipeline,
            depth_masked_pipeline,
            shadow_clear_pipeline,
            rsm_pipeline,
        } = pipelines;
        let DrawConstantWrites {
            bucket_constants,
            region_step,
        } = writes;
        let ShadowViews {
            uniforms: shadow_uniforms,
            groups: shadow_groups,
            selection: shadow_selection,
            group_entries: shadow_group_entries,
        } = shadow_views;
        let Tonemap {
            layout: tonemap_layout,
            pipeline_layout: tonemap_pipeline_layout,
            pipeline: tonemap_pipeline,
            sampler,
        } = tonemap;

        Self {
            pool: rollback
                .pool
                .take()
                .unwrap_or_else(|| unreachable!("the pool was placed in the rollback above")),
            bucket_constants,
            region_step,
            bucket_modes,
            instances: rollback
                .instances
                .take()
                .unwrap_or_else(|| unreachable!("the pool was placed in the rollback above")),
            mesh_ids,
            skinnable_meshes,
            skinned_instances: Vec::new(),
            materials: rollback
                .materials
                .take()
                .unwrap_or_else(|| unreachable!("the table was placed in the rollback above")),
            material_ids,
            probes: rollback
                .probes
                .take()
                .unwrap_or_else(|| unreachable!("the table was placed in the rollback above")),
            probe_volume: scene.probes.volume,
            base_color_page,
            normal_page,
            mro_page,
            emissive_page,
            page_extents,
            page_layers,
            base_color_sampler,
            anisotropy,
            // Every slot's groups were just built naming these.
            slot_pages: vec![page_bindings; FRAMES_IN_FLIGHT],
            retired_pages: Vec::new(),
            // No frame has been recorded yet, and the counters say so rather
            // than reporting the count a frame *would* have.
            recorded_draws: 0,
            emit,
            range_limit,
            clusters: rollback.clusters.take(),
            culls_clusters,
            draw_constants,
            mesh_clusters,
            // One entry per description mesh, each holding one bucket per level,
            // where the cull pass takes a uniform cut — and nothing at all where
            // the amplification stage takes a per-cluster one. Read off the
            // bucket table that was actually built rather than re-derived from
            // the path.
            mesh_level_buckets: if emit.is_mesh() {
                Vec::new()
            } else {
                residents
                    .iter()
                    .enumerate()
                    .map(|(index, resident)| {
                        let base = bucket_bases[index];
                        (base..base + resident.levels.len())
                            .map(|bucket| {
                                u32::try_from(bucket)
                                    .unwrap_or_else(|_| unreachable!("a table of a few buckets"))
                            })
                            .collect()
                    })
                    .collect()
            },
            lod_error_budget: LOD_ERROR_BUDGET,
            lod_hold_ratio: LOD_HOLD_RATIO,
            extra_lights: Vec::new(),
            primary: rollback
                .primary
                .take()
                .unwrap_or_else(|| unreachable!("the camera was placed in the rollback above")),
            draw_pipelines: rollback
                .draw_pipelines
                .take()
                .unwrap_or_else(|| unreachable!("built ahead of the camera")),
            views: Vec::new(),
            draw_tables: DrawTables {
                bucket_meshes,
                bucket_clusters,
                bucket_cluster_bases,
                mesh_levels,
                level_groups,
                level_meshes,
                instance_capacity: scene.capacities.instances,
                light_capacity: scene.capacities.lights,
            },
            frame_serial: 0,
            frame_scene: None,
            frame: 0,
            mesh_layout,
            mesh_pipeline_layout,
            mesh_pipeline,
            // Off, and unbuilt, on the ground grid's terms below: the wireframe
            // view is opt-in, so a caller that never asks for one draws the
            // frame it drew before `set_wireframe` existed.
            wireframe_pipeline: None,
            wireframe_on: false,
            occlusion_culling: OcclusionCulling::OFF,
            skinning_culls: true,
            skin_cull: skin_cull::SkinCull::default(),
            skinned_skipped: 0,
            // Off, on the line above's terms: the normals view is opt-in, so a
            // caller that never asks for one draws the frame it drew before
            // `set_normals_view` existed. It builds nothing, so there is no
            // second field here.
            normals_view: false,
            // Off on the same terms, and "off" here is a density of zero: the
            // shader's composite is exactly the identity there, so a caller who
            // never calls `set_fog` gets the frame byte for byte.
            fog: Fog::NONE,
            sky: Sky::NONE,
            atmosphere: None,
            sky_view: None,
            sky_view_build: None,
            lod_view: false,
            heatmap: false,
            occlusion_view: false,
            motion_view: false,
            bent_normal_view: false,
            cascade_view: false,
            atlas_view: false,
            // Following the camera, on the line above's terms: the selection eye
            // is the camera's until a caller pins it, so a renderer nobody calls
            // `set_frozen_selection_eye` on hands `begin_frame` exactly what it
            // handed before this field existed.
            frozen_selection_eye: None,
            shadow: ShadowState {
                // Overwritten by the first `begin_frame`, which is the only thing
                // that can know the viewport.
                shadow_lod_params: [0.0, 0.0, 0.0],
                skin_shadow_reach: Vec::new(),
                point_face_culls: true,
                shadow_view_tamper: None,
                shadow_atlas,
                shadow_atlas_view,
                shadow_placeholder,
                shadow_placeholder_view,
                shadow_sampler,
                shadow_pipeline,
                shadow_clear_pipeline,
                rsm_pipeline,
                // Overwritten by the first `begin_frame`, which is the only reader's
                // only source. Zero is the honest placeholder: no cascade has been
                // fitted yet, and a gather recorded against it would scale by zero
                // rather than by a number nobody chose.
                cascade_reach: 0.0,
                // Nothing has been fitted before the first `begin_frame`.
                rsm_cull_ready: false,
                sun_color: Vec3::ZERO,
                shadow_draws: std::mem::take(&mut rollback.shadow_draws),
                shadow_uniforms,
                shadow_prepare_views: Vec::new(),
                shadow_prepare_culls: Vec::new(),
                shadow_groups,
                shadow_selection,
                shadow_lights: shadow::Selection::default(),
                // Nothing has drawn the atlas, so the first frame draws every group
                // whatever it is asked for — which is also what gives the image a
                // defined content before anything samples it. A record is never
                // empty, so the first frame's is a change and takes every id past
                // the zero below it.
                shadow_group_inputs: vec![Vec::new(); SHADOW_CULLS],
                shadow_group_id: vec![0; SHADOW_CULLS],
                shadow_group_writes: vec![0; SHADOW_CULLS],
                shadow_footprints: Vec::new(),
                shadow_dag_elements: std::collections::BTreeSet::new(),
                shadow_written: Vec::new(),
                shadow_moved: Vec::new(),
                shadow_pass_id: 0,
                shadow_pass_ran: Arc::new(AtomicU64::new(0)),
                shadow_pending: None,
                // A reach of zero, so every centre on the first frame is further
                // from what the image holds than the nothing it holds reaches —
                // which is the reset that frame should be.
                shadow_group_held: vec![(0, Vec3::ZERO, 0.0); SHADOW_CULLS],
                shadow_group_redrawn: vec![false; SHADOW_CULLS],
                shadow_atlas_layout: None,
                shadow_atlas_cached: false,
                shadow_cadence_reset: false,
                shadow_faces_redrawn: 0,
                shadow_cadence_request: None,
                shadow_atlas_clears: true,
                shadow_frame: 0,
                shadow_group_entries,
            },
            depth_masked_pipeline,
            probe_gather: rollback.probe_gather.take(),
            probe_update: scene.probes.update,
            // [`FRAMES_IN_FLIGHT`], the number every other ring here is sized
            // by, so a slot has been through the whole loop before it is read.
            // `culls_clusters` rather than the device's feature bits: what
            // decides whether the cluster word is a count is whether *this
            // renderer* built an amplification stage.
            cull_stats: CullStatsRing::new(device, FRAMES_IN_FLIGHT, culls_clusters),
            tonemap_layout,
            tonemap_pipeline_layout,
            tonemap_pipeline,
            sampler,
            // The value `tonemap.slang`'s `EXPOSURE` constant held, so a
            // renderer nobody has called `set_exposure` on writes the frame it
            // wrote before the block existed.
            exposure: tonemap::DEFAULT_EXPOSURE,
            exposure_adaptation: None,
            // And the filmic roll-off over it: this renderer shades in linear
            // HDR, so a view that has asked for nothing gets the operator that
            // range was shaded for.
            tonemap_curve: tonemap::TonemapCurve::Aces,
            target_format,
            ambient_occlusion_placeholder,
            contact_shadow_placeholder,
            probe_visibility_placeholder,
            // Nothing has been captured, so every frame drawn before
            // `capture_probe_visibility` reads the placeholder and weighs every
            // probe at one — which is the frame this renderer drew before the
            // maps existed.
            probe_visibility: None,
            probe_occluders,
            specular_dfg,
            ltc_table,
            sky_prefilter,
            // Off, and unbuilt: the grid is opt-in, so a caller that never asks
            // for one draws the frame it drew before this module existed.
            ground_grid: None,
            ground_grid_on: false,
            // Empty, and unbuilt: nothing has appended a segment, so this
            // renderer records the frame it recorded before the layer existed.
            debug_draw: DebugDraw::default(),
            // Unbuilt: no frame has shown the atlas — see the field.
            atlas_viewer: None,
            frame_atlas_view: false,
            // Full resolution, which is the frame every caller of this type drew
            // before there was a knob — see [`Self::set_render_scale`].
            render_scale: 1.0,
            frame_render_scale: 1.0,
            // The default stack the view wants, no quality clamp and no
            // override, which resolves to every effect this device permits but
            // the lens one — the frame every caller of this type drew before
            // there were toggles. See [`RenderEffects::DEFAULT_STACK`].
            effect_request: EffectRequest::default(),
            device_effects: RenderEffects::all(),
            frame_effects: RenderEffects::DEFAULT_STACK,
            // What the switch says today, so a renderer built and never opened
            // still describes the frame it would draw. `begin_frame` reads it
            // again for the frame it opens.
            frame_ssao_blurs: crate::ssao::blur_passes(),
            // No frame has been recorded yet, on `recorded_draws`' terms.
            recorded_fullscreen: 0,
            // No frame has been recorded yet, on `recorded_fullscreen`'s terms.
            recorded_debug_draw: 0,
            recorded_tile_clears: 0,
            // No bodies, so no pass: the frame every caller of this type drew
            // before water existed. Nothing is allocated until a body is set.
            water: WaterBodies::new(FRAMES_IN_FLIGHT),
            recorded_water_draws: 0,
            grass,
            // No frame has begun.
            frame_grass: None,
            wind: crcbl_shaders::wind::WindParams::default(),
            recorded_grass_draws: 0,
            // The build's own batch joins once it is submitted, which is after
            // this returns — see `build_on_path`.
            uploads_in_flight: Vec::new(),
        }
    }
}

/// The build's immutable inputs, shared by every stage.
pub(super) struct BuildEnv<'d, 's, 't> {
    pub(super) device: &'d dyn Device,
    pub(super) queue: QueueHandle,
    pub(super) scene: &'s SceneDesc<'t>,
    pub(super) target_format: Format,
    pub(super) emit: EmitTail,
    pub(super) culls_clusters: bool,
    pub(super) range_limit: Option<u32>,
}

/// One material mode's bucket run, before the level tables join it.
struct BucketLists {
    scene_modes: Vec<u32>,
    mode_run: Vec<u32>,
    bucket_bases: Vec<usize>,
    bucket_meshes: Vec<u32>,
    bucket_modes: Vec<u32>,
    bucket_count: u32,
}

/// The mesh-level and cluster-DAG tables buckets index.
struct LevelTables {
    mesh_levels: Vec<level_select::MeshLevels>,
    level_groups: Vec<level_select::LevelGroup>,
    level_meshes: Vec<u32>,
    first_groups: Vec<u32>,
}

/// The bucket and level tables a mesh frame draws from.
pub(super) struct BucketTables {
    pub(super) scene_modes: Vec<u32>,
    pub(super) mode_run: Vec<u32>,
    pub(super) bucket_bases: Vec<usize>,
    pub(super) bucket_meshes: Vec<u32>,
    pub(super) bucket_modes: Vec<u32>,
    pub(super) bucket_count: u32,
    pub(super) mesh_levels: Vec<level_select::MeshLevels>,
    pub(super) level_groups: Vec<level_select::LevelGroup>,
    pub(super) level_meshes: Vec<u32>,
    pub(super) first_groups: Vec<u32>,
}

/// The mesh-path cluster pool's per-bucket arrays and shadow selection rings.
pub(super) struct ClusterTables {
    pub(super) bucket_clusters: Vec<u32>,
    pub(super) bucket_cluster_bases: Vec<u32>,
    pub(super) mesh_clusters: Vec<ClusterRange>,
    pub(super) tile_selection: Vec<Vec<BufferHandle>>,
}

/// The per-bucket draw-constants buffer and its dynamic offset stride.
pub(super) struct DrawConstants {
    pub(super) buffer: BufferHandle,
    pub(super) stride: u32,
}

/// The shadow atlas, placeholders, lookup tables and shadow sampler.
pub(super) struct SceneImages {
    pub(super) shadow_atlas: ImageHandle,
    pub(super) shadow_atlas_view: ImageViewHandle,
    pub(super) shadow_placeholder: ImageHandle,
    pub(super) shadow_placeholder_view: ImageViewHandle,
    pub(super) shadow_sampler: SamplerHandle,
    pub(super) ambient_occlusion_placeholder: UploadedTexture,
    pub(super) contact_shadow_placeholder: UploadedTexture,
    pub(super) probe_visibility_placeholder: UploadedTexture,
    pub(super) specular_dfg: UploadedTexture,
    pub(super) ltc_table: UploadedTexture,
    pub(super) sky_prefilter: UploadedTexture,
}

/// The draw-constants offsets and per-region step the renderer records.
struct DrawConstantWrites {
    bucket_constants: Vec<u32>,
    region_step: RegionStep,
}

/// Everything the scene stages built, before the primary view and after it.
pub(super) struct BuiltScene {
    pub(super) tables: SceneTables,
    pub(super) buckets: BucketTables,
    pub(super) clusters: ClusterTables,
    pub(super) mesh_layout: BindGroupLayoutHandle,
    pub(super) draw_constants: DrawConstants,
    pub(super) images: SceneImages,
    pub(super) pipelines: MeshPipelines,
}
