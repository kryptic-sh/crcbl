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

    /// Brings the description's meshes resident and reads out the handles later
    /// stages name.
    fn build_scene_geometry(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<SceneGeometry, HalError> {
        let device = env.device;
        let queue = env.queue;
        let scene = env.scene;

        let (pool, residents) = Self::build_geometry(device, queue, scene, service)?;
        // What an `InstanceDesc::mesh` index resolves through: one id per
        // description mesh, in description order, and each of them that mesh's
        // **level 0** whatever the path — because it is the entry the cull pass
        // reads a bounding box out of, and a DAG's coarser levels approximate
        // the same surface inside the same box.
        let mesh_ids: Vec<u32> = residents.iter().map(ResidentMesh::id).collect();
        // The scene's own triangles, kept for the probe-visibility capture and
        // for nothing else — and kept at all only when the description reserves
        // a probe, so a scene without one pays no memory for this rung. Taken
        // here because `scene` is the caller's and is read once.
        let probe_occluders = crate::probe_visibility::Occluders::from_scene(scene, &mesh_ids);
        // The same list one level down: what a caller reserving a skinned region
        // names its mesh with. Read here beside the ids rather than from
        // `residents` later, because the descriptions this came from are the
        // caller's and are read once.
        let skinnable_meshes: Vec<Option<MeshHandle>> =
            residents.iter().map(|mesh| mesh.skinnable).collect();
        // The handles are `Copy`, so they can be read out before the pool
        // becomes the rollback's — which it must be before the first `?` below,
        // or a failed pipeline would leak two device-local buffers. The index
        // pool is not named here at all: it is bound at draw time rather than
        // descriptor-written, so only the vertex pool and the mesh table reach a
        // bind group.
        let vertices = pool.vertex_buffer();
        let mesh_table = pool.table_buffer();
        rollback.pool = Some(pool);

        Ok(SceneGeometry {
            residents,
            mesh_ids,
            probe_occluders,
            skinnable_meshes,
            vertices,
            mesh_table,
        })
    }

    /// Uploads the material pages and creates the page sampler both name.
    fn build_scene_pages(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<ScenePages, HalError> {
        let device = env.device;
        let queue = env.queue;
        let scene = env.scene;

        // §3.2's texture side, before the table that indexes it: a material row
        // is written with a layer number, so the layer has to exist to be named.
        //
        // **One loop over [`PageKind::ALL`]**, because the kinds differ only in
        // three answers the kind itself owns — its format, its mip filter and
        // its device label — and everything else about creating a page is the
        // same code. Two hand-written copies were what let the normal page be
        // created through the colour page's filter for as long as nobody
        // compared the two, and rung 3 adds two more kinds to get wrong.
        //
        // **`Rgba8UnormSrgb` on the base-colour page, `Rgba8Unorm` on the
        // normal page, and that is the colour-space decision.** A base-colour
        // description's texels are sRGB-encoded, which is what glTF defines a
        // base-colour texture to be, so the format is what makes the sampler
        // decode them — and `mesh.slang` then multiplies a linear texel by a
        // linear `base_color` and lights in linear, exactly as it did before
        // there was a texture. A normal texel is a *number* and nothing decodes
        // it. See `PageKind::format`, and topic 44's rung 2.
        //
        // Every layer's length against its kind's extent was settled by
        // `check_scene` above, before this device object existed.
        //
        // **Every layer goes up with its mip chain**, built here on the host by
        // [`crate::mip`] — topic 43's filtering rung.
        // The chain is what a trilinear sampler needs to stop shimmering on a
        // minified surface, and it is built at upload rather than by a compute
        // pass because the page's format is what decodes it and a host chain is
        // the same bytes on every backend.
        //
        // **A kind with no layers takes one texel.** `upload_texture_mip_layers`
        // refuses a zero-layer image and every bind group has to fill both page
        // bindings, so a page nothing names is created 1×1 in its own format
        // holding [`PAGE_PLACEHOLDER_TEXEL`] — which the shader never reads,
        // and which is magenta so that a frame says so if it ever does.
        //
        // The upload itself is [`upload_page`], shared with
        // [`ForwardRenderer::replace_page`] so a page reloaded under a running
        // renderer is built exactly as this one was. A layer's chain is host
        // work proportional to its texels, so a page of many large layers is
        // serviced one layer at a time.
        let mut pages: [Option<UploadedTexture>; PageKind::ALL.len()] = [None; PageKind::ALL.len()];
        let mut page_extents = [(1, 1); PageKind::ALL.len()];
        let mut page_layers = [0; PageKind::ALL.len()];
        for kind in PageKind::ALL {
            let layers = scene.page.layers(kind);
            let (page, extent) = upload_page(
                device,
                queue,
                kind,
                scene.page.extent(kind),
                layers,
                service,
            )?;
            rollback.textures.push(page);
            page_extents[kind.index()] = (extent, extent);
            page_layers[kind.index()] = layers.len();
            pages[kind.index()] = Some(page);
            service();
        }
        let [
            Some(base_color_page),
            Some(normal_page),
            Some(mro_page),
            Some(emissive_page),
        ] = pages
        else {
            unreachable!("the loop above fills a slot for every PageKind::ALL entry");
        };

        // The page's sampler at the device's default — see `create_page_sampler`
        // for what it filters, and `set_anisotropy` for how a caller moves it.
        let anisotropy = Self::anisotropy_for(&device.caps());
        let base_color_sampler = Self::create_page_sampler(device, anisotropy)?;
        rollback.samplers.push(base_color_sampler);
        // What every slot's groups are built naming, and what each moves off
        // only at its own frame — see `ForwardRenderer::adopt_pages`.
        let page_bindings = PageBindings {
            sampler: base_color_sampler,
            views: [
                base_color_page.view,
                normal_page.view,
                mro_page.view,
                emissive_page.view,
            ],
        };

        Ok(ScenePages {
            base_color: base_color_page,
            normal: normal_page,
            mro: mro_page,
            emissive: emissive_page,
            extents: page_extents,
            layers: page_layers,
            anisotropy,
            sampler: base_color_sampler,
            bindings: page_bindings,
        })
    }

    /// Creates the probe table, fills it from the description and builds its
    /// updater where the volume asks for one.
    fn build_probe_table(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<Vec<BufferHandle>, HalError> {
        let device = env.device;
        let queue = env.queue;
        let scene = env.scene;

        // Topic 50's irradiance grid: the table is created here once, and
        // `crate::probe_gather`'s compute pass rewrites its rows every frame —
        // see [`crate::probe`]. **Created even for a description with no probes**, because
        // every group of this layout has to fill [`PROBE_TABLE_BINDING`] and the
        // honest filler for "no probes were authored" is the zeroed row the
        // shader's clamp lands on.
        let probe_table = ProbeTable::new(
            device,
            queue,
            &ProbeTableDesc {
                label: Some("forward"),
                capacity: scene.capacities.probes,
                frames: FRAMES_IN_FLIGHT,
            },
        )?;
        // Into the rollback before it is filled, so a copy that fails releases
        // the buffers rather than leaking them.
        rollback.probes = Some(probe_table);
        let probe_table = rollback.probes.as_ref().expect("just stored");
        probe_table.fill(device, queue, &scene.probes.probes)?;
        // Read out here, like the instance ring's below and for the same
        // reason: the handles are `Copy`, and the loop that builds the bind
        // groups mutates the rollback the table now lives in.
        let probe_buffers: Vec<BufferHandle> = (0..FRAMES_IN_FLIGHT)
            .map(|frame| probe_table.buffer(frame))
            .collect();
        // The irradiance probes' updater, built **only** for a
        // description that asked for it. A volume left at
        // [`ProbeUpdate::Authored`] gets no pipeline, no buffers and no pass, so
        // the default really is the frame every scene drew before this landed.
        let probe_gather = match scene.probes.update {
            ProbeUpdate::Authored => None,
            ProbeUpdate::EveryFrame => Some(ProbeGather::new(
                device,
                &ProbeGatherDesc {
                    label: Some("forward probes"),
                    volume: scene.probes.volume,
                    probes: &probe_buffers,
                },
            )?),
        };
        rollback.probe_gather = probe_gather;
        service();

        Ok(probe_buffers)
    }

    /// Creates the instance ring every generator and pass culls from.
    fn build_instances(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
    ) -> Result<Vec<BufferHandle>, HalError> {
        let device = env.device;
        let scene = env.scene;

        // **Empty.** Every object in the scene arrives through
        // [`ForwardRenderer::add_instance`], including the demo scene's cube: a
        // renderer that inserted one of its description's meshes here would put
        // an object in a caller's frame that the caller never asked for.
        let instances = InstancePool::new(
            device,
            &InstancePoolDesc {
                label: Some("forward instances"),
                capacity: scene.capacities.instances,
                frames_in_flight: FRAMES_IN_FLIGHT,
            },
        )?;
        // Same handle-then-hand-over dance as the geometry pool above: the
        // buffers are `Copy` and are read out before the pool becomes the
        // rollback's, which it must be before the first `?` below — after which
        // nothing needs the pool again until `begin_frame`.
        let instance_buffers: Vec<BufferHandle> = instances.buffers().to_vec();
        rollback.instances = Some(instances);

        Ok(instance_buffers)
    }

    /// Creates the scene tables that depend on the description's order and rows.
    fn build_scene_tables(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<SceneTables, HalError> {
        let device = env.device;
        let scene = env.scene;
        let geometry = Self::build_scene_geometry(env, rollback, service)?;
        let pages = Self::build_scene_pages(env, rollback, service)?;

        // The material table, before the instances: an instance is written with
        // the material id it carries, so the row has to exist to be named.
        let (materials, material_ids) = Self::build_materials(device, scene)?;
        let material_buffer = materials.buffer();
        rollback.materials = Some(materials);

        let probe_buffers = Self::build_probe_table(env, rollback, service)?;
        let instance_buffers = Self::build_instances(env, rollback)?;
        Ok(SceneTables {
            residents: geometry.residents,
            mesh_ids: geometry.mesh_ids,
            skinnable_meshes: geometry.skinnable_meshes,
            probe_occluders: geometry.probe_occluders,
            vertices: geometry.vertices,
            mesh_table: geometry.mesh_table,
            pages,
            material_ids,
            material_buffer,
            probe_buffers,
            instance_buffers,
        })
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
        // chose — see `ForwardRenderer::shadow_selection` for why a view cannot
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

    /// Creates the mesh bind group layout the scene and every view build against.
    fn build_mesh_layout(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        let device = env.device;
        let emit = env.emit;
        let culls_clusters = env.culls_clusters;

        // --- the mesh pass ---
        //
        // No `BindingFlags` anywhere: this layout is legal on **both** tiers,
        // because a lit mesh is not a Tier A feature. The bindless shape — a
        // trailing `VARIABLE_COUNT | PARTIALLY_BOUND | UPDATE_AFTER_BIND`
        // texture array — is topic 03's, at P3.
        // **Which stage pulls the geometry**, and the only thing the two shapes
        // of this layout disagree about for bindings 0 to 8. `ShaderStages::MESH`
        // is outside `GRAPHICS` and `ALL`, so it is named rather than implied,
        // and every backend refuses a layout carrying it on a device without
        // `Features::MESH_SHADER` — which is exactly the device that never
        // reaches this arm.
        //
        // **`TASK` joins it when there is an amplification stage**, and the
        // union is deliberately over every binding rather than the eight
        // `taskMain` actually reads. Slang's Metal backend materialises every
        // global in every entry point of a module — the argument bindings 6 to
        // 8 already carry — so a layout that named only the task stage's own
        // reads would be a layout `msl/mesh_cluster.metal` disagrees with, on a
        // runner this team cannot debug on.
        let geometry = match (emit.is_mesh(), culls_clusters) {
            (true, true) => ShaderStages::MESH.union(ShaderStages::TASK),
            (true, false) => ShaderStages::MESH,
            (false, _) => ShaderStages::VERTEX,
        };

        let mesh_entries = Self::mesh_layout_entries(geometry, emit);

        let mesh_desc = BindGroupLayoutDesc {
            label: Some(MESH_LAYOUT_LABEL),
            entries: &mesh_entries,
        };
        // **This layout is at the guaranteed limit with no headroom on the
        // raster path, in both raster stages**: the vertex stage takes every
        // storage buffer a WebGPU device promises, and since bindings 1 to 5
        // gained FRAGMENT visibility for Metal's debug layer the fragment stage
        // takes the same number. A ninth in either is a renderer that cannot be
        // built in a browser or on SwiftShader, so it fails here rather than at
        // somebody else's `createPipelineLayout` — see
        // [`crcbl_hal::check_portable_storage_buffers`], which also says why the
        // mesh path's extra reads are outside the count.
        // `Some("mesh")`, which is the *pipeline* layout's label, not
        // `mesh_desc.label` — the error text reads "pipeline layout {label}
        // binds …", so naming the bind group layout there sends the reader to
        // the wrong object.
        check_portable_storage_buffers(Some("mesh"), &[&mesh_desc])?;
        let mesh_layout = device.create_bind_group_layout(&mesh_desc)?;
        rollback.bind_group_layouts.push(mesh_layout);

        Ok(mesh_layout)
    }

    /// Every entry of the mesh layout, in binding order.
    fn mesh_layout_entries(geometry: ShaderStages, emit: EmitTail) -> Vec<BindGroupLayoutEntry> {
        let mut mesh_entries = Self::mesh_common_layout_entries(geometry);
        mesh_entries.extend(Self::mesh_page_layout_entries(geometry));
        mesh_entries.extend(Self::mesh_cluster_buffer_layout_entries(geometry, emit));
        mesh_entries.extend(Self::mesh_shadow_layout_entries(geometry));
        mesh_entries.extend(Self::mesh_cluster_state_layout_entries(geometry, emit));
        mesh_entries.extend(Self::mesh_scene_layout_entries(geometry));
        mesh_entries.extend(Self::mesh_level_group_layout_entries(geometry, emit));
        mesh_entries.extend(Self::mesh_material_layout_entries(geometry));
        mesh_entries.sort_by_key(|entry| entry.binding);
        mesh_entries
    }

    /// Bindings every geometry path reads: the frame block, instance ring and
    /// shared tables through the material table.
    fn mesh_common_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        vec![
            BindGroupLayoutEntry {
                binding: 0,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 1,
                // **Both stages, and here it is the FRAGMENT half that needs
                // saying** — binding 6 and 7 are the mirror image, where the
                // fragment stage plainly reads the row and the vertex half is
                // the one Slang forces. Slang's Metal backend materialises
                // every module global into every entry point, so
                // `msl/mesh.metal`'s `fragmentMain` takes this buffer whether
                // its body dereferences it or not — and Metal's debug layer
                // answers a declared-but-unbound fragment argument with
                // `missing Buffer binding at index N`, once per draw. Vulkan,
                // D3D12 and WebGPU all accept a visibility wider than the
                // shader's reads, so naming FRAGMENT costs them nothing but the
                // entry itself.
                //
                // **It does not cost a redundant bind on Metal either**, and
                // that is what makes it safe rather than a trade: `crcbl-mtl`
                // consults `MTLPipelineOption::BindingInfo` reflection and
                // issues the fragment-stage bind only where `MTLBinding::isUsed`
                // says the compiled function kept the argument. This entry is
                // the permission; the reflection is the decision.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The shader says `StructuredBuffer`, not
                    // `RWStructuredBuffer`, so this is the truth rather than a
                    // hint — and it is what lets the graph merge read-after-read.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 2,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // `StructuredBuffer` again: the vertex stage reads its
                    // instance and writes nothing. The *host* writes this one
                    // every frame, which is a mapped write rather than a shader
                    // one and does not make it read-write here.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::INSTANCE_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 3,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                // `dynamic: true`, and it is the whole mechanism: it is what
                // lets a draw say where its run of instances starts without
                // `draw_indexed`'s own base instance, which the module docs and
                // `mesh.slang`'s header explain the targets disagree about.
                // Same shape, for the same reason, as `crate::sprite_pass`'s.
                kind: BindingKind::UniformBuffer { dynamic: true },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 4,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The mesh table. `StructuredBuffer` again — the vertex
                    // stage looks its mesh up and writes nothing — and one
                    // buffer shared by every frame's group, because unlike the
                    // instance array nothing rewrites it between frames.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::MESH_ENTRY_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 5,
                // Both stages, for binding 1's reason exactly.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The per-bucket runs of surviving instances. Read-only
                    // here and written by the draw-argument pass, which is a
                    // different bind group and a different pass — the graph is
                    // what orders the two.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 6,
                // **Both stages, and the union is not belt-and-braces.** The
                // fragment stage is where `mesh.slang` now reads the table, so
                // it plainly needs it — a pipeline layout that leaves it out is
                // refused outright by wgpu and reported as
                // `VUID-VkGraphicsPipelineCreateInfo-layout-07988` by Vulkan.
                // The vertex half has to stay because Slang's Metal backend
                // materialises every global in every entry point: `vertexMain`
                // in `msl/mesh.metal` still takes `materials [[buffer(6)]]`
                // whether it reads it or not, so dropping VERTEX would break
                // Metal alone, on a runner this team cannot debug on.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // The material table. One buffer in every frame's group,
                    // like the mesh table above and unlike the instance ring:
                    // a material is written when it is created, not per frame.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::mesh::MATERIAL_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ]
    }

    /// The base-colour page and the sampler that reads it.
    fn mesh_page_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        vec![
            BindGroupLayoutEntry {
                binding: BASE_COLOR_PAGE_BINDING,
                // Both stages, for binding 6's reason exactly: the fragment
                // stage samples it, and Slang's Metal backend materialises
                // every global in every entry point — `vertexMain` in
                // `msl/mesh.metal` takes the texture whether it reads it or
                // not, so a layout without VERTEX would break Metal alone.
                visibility: geometry.union(ShaderStages::FRAGMENT),
                // **`D2Array`, and the layout is where wgpu wants to hear it.**
                // The other three backends read the dimension off the bound
                // view and never consult this; WebGPU compares the two at
                // pipeline creation and refuses the pair, which is what a
                // layout claiming `D2` over an array view got — "expects
                // dimension = D2, but given a view with dimension = D2Array".
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Float,
                },
                // **`count: 1`, and this is the binding-model decision.** One
                // `D2Array` image whose *layers* the material rows index is
                // `BindingModel::ArrayPages`; an array of `count` descriptors
                // indexed per fragment would be `Bindless` and would need
                // `Features::DESCRIPTOR_INDEXING`, which `crcbl-mtl` withdraws.
                // So this layout is legal on every device, exactly as the six
                // buffers above are, and no `BindingFlags` appear anywhere in
                // this file yet.
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: PAGE_SAMPLER_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::Sampler { comparison: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ]
    }

    /// The mesh-only cluster buffers and the cluster-cull pair.
    fn mesh_cluster_buffer_layout_entries(
        geometry: ShaderStages,
        emit: EmitTail,
    ) -> Vec<BindGroupLayoutEntry> {
        let mut mesh_entries = Vec::with_capacity(6);

        if emit.is_mesh() {
            // §3.5's four extra reads, and only on the path that has them.
            // Adding them unconditionally would make every device declare four
            // buffers `mesh.slang` does not name — and WebGPU, which checks a
            // bind group against its layout entry for entry, would then need
            // four buffers created for a path that never reads them.
            //
            // `read_only: true` on all four, which is the truth rather than a
            // hint: the mesh stage indexes them and writes nothing, and it is
            // what lets the graph merge read-after-read.
            //
            // Four different element types, so four strides, in binding order:
            // the clusters (`Meshlet`), the cluster vertex and corner pools
            // (`uint` each), and the per-cluster draw arguments
            // (`DrawIndexedArgs`, the indirect layout every API agrees on).
            let cluster_strides = [
                crcbl_shaders::meshlet::MESHLET_STRIDE as u32,
                size_of::<u32>() as u32,
                size_of::<u32>() as u32,
                crcbl_hal::indirect::DRAW_INDEXED_ARGS_BYTES as u32,
            ];
            mesh_entries.extend(
                (CLUSTERS_BINDING..=CLUSTER_DRAW_ARGS_BINDING)
                    .zip(cluster_strides)
                    .map(|(binding, stride)| {
                        BindGroupLayoutEntry {
                            binding,
                            // **Not the fragment stage.** These four are the geometry
                            // stage's alone, and `mesh_cluster.slang` has no fragment entry
                            // point of its own to materialise them into — its fragment
                            // stage is `mesh.slang`'s, which does not declare mesh-only
                            // buffers.
                            visibility: geometry,
                            kind: BindingKind::StorageBuffer {
                                read_only: true,
                                dynamic: false,
                                stride,
                            },
                            count: 1,
                            flags: BindingFlags::empty(),
                        }
                    }),
            );
        }
        // Both mesh entry points retain these declarations. Omitting unused
        // task buffers would shift later native buffer indices on the plain
        // mesh path, so the layout includes them on both paths.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_CULL_BINDING,
                visibility: geometry,
                // **The same block the instance cull reads**, not a copy: one
                // camera, one frustum, and no way for the two rejections to
                // disagree about which. `dynamic: false` because there is one
                // block per frame rather than one per bucket.
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: BindingFlags::empty(),
            });
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_CULL_STATS_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // **The one writable binding this pass has.** The stage adds
                    // to a counter, so `read_only: false` is the truth rather
                    // than a hint, and it is what makes the graph order this
                    // write after the draw-argument pass's read of the same
                    // buffer.
                    read_only: false,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        mesh_entries
    }

    /// The shadow atlas and its comparison sampler.
    fn mesh_shadow_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        // Topic 18's cascades, read by the fragment stage and declared last —
        // above `mesh_cluster.slang`'s range rather than inside it, for the
        // reason `SHADOW_ATLAS_BINDING` gives.
        //
        // Both carry `geometry` in their visibility beside `FRAGMENT`, for
        // binding 7's reason exactly: Slang's Metal backend materialises every
        // global into every entry point, and `msl/mesh.metal`'s `vertexMain`
        // takes `shadow_atlas [[texture(1)]]` and `shadow_sampler
        // [[sampler(1)]]` whether it reads them or not.
        vec![
            BindGroupLayoutEntry {
                binding: SHADOW_ATLAS_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    // **`Depth`, and this is the field the seam grew for this
                    // pass.** WebGPU will only bind a `D32Float` view through a
                    // depth sample type, and its shader side agrees — the WGSL
                    // artifact declares `texture_depth_2d`. The other three
                    // backends take the interpretation off the view's format and
                    // never read this.
                    sample_type: SampleType::Depth,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: SHADOW_SAMPLER_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                // The sampler-side twin of the line above: `sampler_comparison` in
                // the WGSL, `SamplerComparisonState` in the HLSL, and a
                // `compareEnable` on the Vulkan sampler object. The layout has to
                // say so on WebGPU and cannot on the other three.
                kind: BindingKind::Sampler { comparison: true },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ]
    }

    /// The mesh-only DAG selection state buffers.
    fn mesh_cluster_state_layout_entries(
        geometry: ShaderStages,
        emit: EmitTail,
    ) -> Vec<BindGroupLayoutEntry> {
        let mut mesh_entries = Vec::with_capacity(3);

        // DAG geometry and selection state, in the mesh-only binding range.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_SELECT_BINDING,
                visibility: geometry,
                // Read-only and read by **both** mesh entry points, unlike the
                // pair below: a cluster's `vertex_base` is which level of a DAG
                // its geometry lives in, which an un-amplified stage needs just
                // as much as an amplified one.
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::cluster_select::CLUSTER_SELECT_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }
        // Both on the whole mesh path, for the two above's reason exactly: the
        // amplification stage is the only writer and the only reader, and the
        // Metal argument table counts entries rather than reading binding
        // numbers.
        if emit.is_mesh() {
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_SELECTION_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // The second writable binding: the amplification stage
                    // records the cut it chose, one word per resident cluster.
                    read_only: false,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
            mesh_entries.push(BindGroupLayoutEntry {
                binding: CLUSTER_GROUP_STATE_BINDING,
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // Topic 25's hysteresis state, and read-only
                    // here: the draw-argument pass is its only writer, which is
                    // what lets a stage with one workgroup per cluster use a
                    // decision that has to survive a frame.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        mesh_entries
    }

    /// The fragment-stage scene tables every geometry path reads.
    fn mesh_scene_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        // The shared fragment light list and froxel grid are bound on every
        // path and in every group, unlike the four
        // conditional ranges above: `mesh.slang`'s fragment stage reads them
        // whatever geometry produced the primitive, so there is no configuration
        // in which the layout can omit them.
        //
        // `geometry` joins `FRAGMENT` in the visibility for binding 7's reason
        // exactly: Slang's Metal backend materialises every global into every
        // entry point, so the vertex and mesh stages take these buffers whether
        // they read them or not.
        vec![
            BindGroupLayoutEntry {
                binding: LIGHT_LIST_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::light::LIGHT_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: LIGHT_GRID_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // **Read-only here**, and written by the clustering pass through
                    // a layout of its own. The graph is what orders the two.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // Topic 46's occlusion channel, last of the set
            // — see [`AMBIENT_OCCLUSION_BINDING`] on why last is structural rather
            // than tidy.
            //
            // `geometry` beside `FRAGMENT` for binding 7's reason exactly, and
            // `msl/mesh.metal` is the proof rather than the theory: its `vertexMain`
            // takes `ambient_occlusion [[texture(2)]]` whether it reads it or not.
            BindGroupLayoutEntry {
                binding: AMBIENT_OCCLUSION_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    // **`Float`, unlike the shadow atlas above.** This one is an
                    // ordinary `R8Unorm` colour image and the WGSL artifact declares
                    // `texture_2d<f32>` for it; `Depth` here would be a layout
                    // claiming a depth format the view does not have.
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The irradiance grid, past the occlusion channel — see
            // [`PROBE_TABLE_BINDING`] on why the list only ever grows at its top.
            //
            // `geometry` beside `FRAGMENT` for binding 7's reason exactly, and
            // `msl/mesh.metal` is again the proof rather than the theory: its
            // `vertexMain` takes `probes [[buffer(9)]]` whether it reads it or not.
            BindGroupLayoutEntry {
                binding: PROBE_TABLE_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::StorageBuffer {
                    // **Read-only, and it stays read-only when the updater lands.**
                    // The rows are device-local now — see [`crate::probe`], which is
                    // where that is argued — so the seam no longer forces this;
                    // what forces it is that the shading path does not write a
                    // probe and this layout has no headroom to pretend otherwise.
                    // The raster path is at the WebGPU per-stage storage-buffer
                    // ceiling already, which the check at the end of the layout
                    // holds it to, so `read_only: false` here would buy a write
                    // nothing performs at the price of a binding budget there is
                    // none of. The irradiance probes' gather is a
                    // compute pass with a layout of its own, and that is where the
                    // writable binding of these rows belongs.
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::probe::PROBE_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ]
    }

    /// The mesh-only DAG group-record table.
    fn mesh_level_group_layout_entries(
        geometry: ShaderStages,
        emit: EmitTail,
    ) -> Vec<BindGroupLayoutEntry> {
        let mut mesh_entries = Vec::with_capacity(1);

        if emit.is_mesh() {
            // DAG group records follow the common buffer prefix; the
            // remaining mesh-only buffers are sorted after them below.
            //
            // **Conditional like the mesh-only bindings**, and not for tidiness:
            // the raster path's layout is at the WebGPU storage-buffer ceiling
            // already, so a row bound unconditionally would be a renderer that
            // cannot be built in a browser. The mesh path's own reads sit outside
            // that count because `ShaderStages::MESH` is not one of the three
            // stages it sums.
            mesh_entries.push(BindGroupLayoutEntry {
                binding: LEVEL_GROUP_TABLE_BINDING,
                // Only the geometry stage reads this table: the
                // heatmap's colour is chosen where the cluster is known, and
                // `mesh.slang`'s fragment stage — which is this pipeline's —
                // does not declare this buffer.
                visibility: geometry,
                kind: BindingKind::StorageBuffer {
                    // Read-only and read by **both** mesh entry points, like
                    // CLUSTER_SELECT_BINDING: an un-amplified stage draws through the same
                    // `emit_cluster`, so a row present for one and absent for the
                    // other is a descriptor read out of an empty slot.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        mesh_entries
    }

    /// The lookup tables and channels the fragment stage samples.
    fn mesh_material_layout_entries(geometry: ShaderStages) -> Vec<BindGroupLayoutEntry> {
        // The `DFG` table, above everything — see [`SPECULAR_DFG_BINDING`].
        //
        // `geometry` beside `FRAGMENT` for binding 7's reason exactly: Slang's
        // Metal backend materialises every global into every entry point, so
        // `msl/mesh.metal`'s `vertexMain` takes `specular_dfg [[texture(3)]]`
        // whether it reads it or not.
        let mut mesh_entries = vec![
            BindGroupLayoutEntry {
                binding: SPECULAR_DFG_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    // `Float`, as the occlusion channel above: an `Rgba8Unorm`
                    // colour image, declared `texture_2d<f32>` by the WGSL artifact.
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // §2's normal page, above everything — see [`NORMAL_PAGE_BINDING`].
            //
            // `geometry` beside `FRAGMENT` for binding 7's reason exactly: Slang's
            // Metal backend materialises every global into every entry point, so
            // `msl/mesh.metal`'s `vertexMain` takes the page whether it samples it
            // or not. **A sampled image and not a storage buffer**, which costs this
            // layout nothing at the WebGPU ceiling checked below — that limit counts
            // storage buffers, and this row is a texture.
            BindGroupLayoutEntry {
                binding: NORMAL_PAGE_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    // `Float`: an `Rgba8Unorm` image, declared
                    // `texture_2d_array<f32>` by the WGSL artifact — the same
                    // sample type the sRGB base-colour page reports, since both
                    // decode to floats.
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The area lights' table, above the page — see [`LTC_TABLE_BINDING`].
            //
            // `geometry` beside `FRAGMENT` for the two rows above it's reason.
            // `Float` because `Rgba16Float` is a filterable sampled format on every
            // target this engine opens, and the WGSL artifact declares it
            // `texture_2d<f32>` — the shader only ever `Load`s it, but the layout
            // has to say what the module declared.
            BindGroupLayoutEntry {
                binding: LTC_TABLE_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // Topic 45's contact-shadow channel, last of the set —
            // see [`CONTACT_SHADOW_BINDING`] on why last is structural rather than
            // tidy.
            //
            // `geometry` beside `FRAGMENT` and `Float` for the occlusion channel's
            // reasons exactly: it is the same `R8Unorm` shape, and Slang's Metal
            // backend materialises every global into every entry point whether that
            // stage reads it or not.
            BindGroupLayoutEntry {
                binding: CONTACT_SHADOW_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The irradiance probes' per-probe visibility maps, last
            // of the set — see [`PROBE_VISIBILITY_BINDING`] on why last is
            // structural.
            //
            // `D2Array` has to be *declared*, not merely bound: WebGPU compares the
            // dimension a layout entry claims against the view handed to it at
            // pipeline creation, which is the normal page's own note.
            // `UnfilterableFloat` for the same reason and measured the same way: the
            // image is `Rg32Float`, which is unfilterable without WebGPU's
            // `float32-filterable`, and this slot declared `Float` made Chromium
            // refuse the whole mesh bind group — "None of the supported sample types
            // (UnfilterableFloat) ... match the expected sample types (Float)" —
            // which took every 3D demo's frame to black. Reading it only with `Load`
            // does not lift that: the check is on the layout against the view's
            // format, not on how the shader gets at it.
            BindGroupLayoutEntry {
                binding: PROBE_VISIBILITY_BINDING,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::UnfilterableFloat,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ];
        // §2's other two pages, last of the set — see [`MRO_PAGE_BINDING`] and
        // [`EMISSIVE_PAGE_BINDING`] on why last is structural rather than tidy.
        //
        // `geometry` beside `FRAGMENT`, `D2Array` and `Float` are the normal
        // page's three answers exactly, and for its reasons: Slang's Metal
        // backend materialises every global into every entry point, WebGPU
        // compares the declared dimension against the bound view, and both
        // images are `Rgba8Unorm`-family formats that decode to filterable
        // floats.
        for binding in [MRO_PAGE_BINDING, EMISSIVE_PAGE_BINDING] {
            mesh_entries.push(BindGroupLayoutEntry {
                binding,
                visibility: geometry.union(ShaderStages::FRAGMENT),
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2Array,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            });
        }

        mesh_entries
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
        // [`DRAW_CONSTANTS_BLOCK`]. Which of the two a bucket's block holds is
        // decided below.
        let alignment = device.caps().limits.min_uniform_buffer_offset_alignment;
        let draw_stride =
            u32::try_from(DRAW_CONSTANTS_BLOCK.next_multiple_of(alignment)).map_err(|_| {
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

    /// Creates the shadow atlas, its placeholder and both views.
    fn build_shadow_atlas_images(
        device: &dyn Device,
        rollback: &mut Rollback,
    ) -> Result<ShadowAtlasImages, HalError> {
        // --- the shadow map's own resources ---
        //
        // Before the bind groups, because every one of them names the atlas or
        // the placeholder standing in for it.
        let (atlas_width, atlas_height) = shadow::atlas_extent();
        let shadow_atlas = device.create_image(&ImageDesc {
            label: Some("shadow atlas"),
            image_type: ImageType::D2,
            format: Format::D32Float,
            extent: crcbl_hal::Extent3d::d2(atlas_width, atlas_height),
            mip_levels: 1,
            samples: 1,
            // `TRANSFER_SRC` so a test can copy the cascades back and check
            // that something was written into them. A shadow map that stayed at
            // its clear value produces a frame that looks entirely plausible —
            // everything is lit — so the readback is the only thing that can
            // tell a working pass from one that drew nothing.
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT
                .union(ImageUsage::SAMPLED)
                .union(ImageUsage::TRANSFER_SRC),
        })?;
        rollback.images.push(shadow_atlas);
        let shadow_atlas_view = device.create_image_view(&ImageViewDesc {
            label: Some("shadow atlas"),
            image: shadow_atlas,
            view_type: ImageViewType::D2,
            format: Format::D32Float,
            range: ImageSubresourceRange::all(Format::D32Float),
        })?;
        rollback.image_views.push(shadow_atlas_view);

        let shadow_placeholder = device.create_image(&ImageDesc {
            label: Some("shadow placeholder"),
            image_type: ImageType::D2,
            format: Format::D32Float,
            extent: crcbl_hal::Extent3d::d2(1, 1),
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT.union(ImageUsage::SAMPLED),
        })?;
        rollback.images.push(shadow_placeholder);
        let shadow_placeholder_view = device.create_image_view(&ImageViewDesc {
            label: Some("shadow placeholder"),
            image: shadow_placeholder,
            view_type: ImageViewType::D2,
            format: Format::D32Float,
            range: ImageSubresourceRange::all(Format::D32Float),
        })?;
        rollback.image_views.push(shadow_placeholder_view);

        Ok(ShadowAtlasImages {
            atlas: shadow_atlas,
            atlas_view: shadow_atlas_view,
            placeholder: shadow_placeholder,
            placeholder_view: shadow_placeholder_view,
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

    /// Creates the shared draw-generation pipelines, the mesh pipeline layout
    /// and the mesh pass's pipeline shapes.
    fn build_mesh_pipelines(
        env: &BuildEnv<'_, '_, '_>,
        buckets: &BucketTables,
        mesh_layout: BindGroupLayoutHandle,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<MeshPipelines, HalError> {
        let device = env.device;

        // The pipelines every generator dispatches, the camera's and each
        // shadow cull's, compiled once here and shared — with the occlusion
        // phases, because every camera's generator is built for them.
        rollback.draw_pipelines = Some(DrawGenPipelines::new(device, true, service)?);
        let mesh_pipeline_layout =
            Self::create_mesh_pipeline_layout(device, mesh_layout, rollback)?;
        Self::create_mesh_pipelines(env, buckets, mesh_pipeline_layout, rollback, service)
    }

    /// The pipeline layout every mesh-pass pipeline binds.
    fn create_mesh_pipeline_layout(
        device: &dyn Device,
        mesh_layout: BindGroupLayoutHandle,
        rollback: &mut Rollback,
    ) -> Result<PipelineLayoutHandle, HalError> {
        let mesh_set_layouts = [mesh_layout];
        let mesh_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("mesh"),
            bind_group_layouts: &mesh_set_layouts,
            // The camera goes in the uniform buffer above rather than here:
            // `Features::PUSH_CONSTANTS` is absent on Tier B and the seam is
            // explicit that the substitute is a data-layout decision. So this
            // file needs no tier branch at all — it has been on Tier B's shape
            // since P1, and `crate::ui_pass` is where the split actually bites.
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(mesh_pipeline_layout);

        Ok(mesh_pipeline_layout)
    }

    /// Compiles the mesh pass's pipelines in the one shared batch.
    fn create_mesh_pipelines(
        env: &BuildEnv<'_, '_, '_>,
        buckets: &BucketTables,
        mesh_pipeline_layout: PipelineLayoutHandle,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<MeshPipelines, HalError> {
        let device = env.device;
        let scene = env.scene;
        let emit = env.emit;
        let culls_clusters = env.culls_clusters;
        let scene_modes = &buckets.scene_modes;

        // The colour pass's pipeline and its depth-only twin, out of one set of
        // modules — see [`MeshModules`], which is where the two shapes and the
        // reasons for them live. Both are created before either is unwrapped and
        // the modules are released between, so a failing creation leaks nothing.
        //
        // **Each shape has a twin per material side** — see
        // [`SidedPipelines`], which is where the cull modes and the reason for a
        // pipeline rather than a per-draw state live. The shadow tile clear is
        // the one exception: its triangle comes out of `SV_VertexID` and it
        // already culls nothing.
        //
        // Beside them: the cutout twin of the depth shape, which a frame whose
        // material table masks alpha is recorded with instead (see
        // [`MeshModules::depth_masked_pipeline`]); the one that resets a tile,
        // which the cadence rung needs and the attachment's load operation
        // cannot express ([`MeshModules::depth_clear_pipeline`]); and the
        // irradiance probes' reflective shadow map ([`MeshModules::rsm_pipeline`]).
        //
        // **Only what this scene can draw with is compiled.** The bucket table
        // above is final — nothing adds a material or changes a probe volume's
        // update after `build` — so `scene_modes` and the volume are the whole
        // of what any frame of this renderer will ask for. The single-sided
        // colour and depth shapes and the tile clear are built for every
        // scene; each `CullMode::None` twin only where a bucket is
        // double-sided, the cutout shape only where one masks, and the
        // reflective shadow map only where the probes are updated. An opaque,
        // single-sided scene without an updated volume, such as the demo
        // scene, compiles only those.
        //
        // **They are one [`pipeline_batch`], compiled side by side** where
        // the device allows it: on a cold driver cache each is a shader
        // compilation, and this is the build's longest run of them. `service`
        // runs before each round of the batch, or before each pipeline where the
        // batch is serial — see [`ForwardRenderer::with_scene_serviced`].
        //
        // **The camera's froxel volume and reflection march are members too**,
        // which is why this batch runs before the camera is built rather than
        // after it: each has one costly compile — the scatter pass and the
        // march — that `View::build` would otherwise make one after the other
        // beside nothing. Their layouts are created first and held by `pending`
        // until the batch has made every pipeline against them; the passes
        // themselves stay in the view, built eagerly — see
        // [`VolumetricPipelines`] and [`SsrPipelines`].
        let holds = |mode: u32| scene_modes.contains(&mode);
        // The single-sided shapes are built even where `DEPTH_MODES[0]` is not
        // held: they are the template the frame's draw lists are partitioned
        // from, and the rare scene with no opaque single-sided material pays a
        // compile each for them.
        let [_, masked, double, masked_double] = DEPTH_MODES;
        let any_double = holds(double) || holds(masked_double);
        let any_masked = holds(masked) || holds(masked_double);
        let updates_probes = scene.probes.update == ProbeUpdate::EveryFrame;
        let mut pending = Partial::new(device);
        let view_layouts = ViewPipelineLayouts::new(device, &mut pending)?;
        let modules = MeshModules::new(device, emit, culls_clusters)?;
        let layout = mesh_pipeline_layout;
        let [back, none] = MeshModules::SIDES;
        let raster = |made: Result<GraphicsPipelineHandle, HalError>| made.map(Pipeline::Graphics);
        let color = |cull| {
            raster(modules.color_pipeline(device, layout, PolygonMode::Fill, cull, "forward"))
        };
        let depth = |cull| raster(modules.depth_pipeline(device, layout, cull));
        let depth_masked = |cull| raster(modules.depth_masked_pipeline(device, layout, cull));
        let rsm = |cull| raster(modules.rsm_pipeline(device, layout, cull));
        // Each member beside whether this scene needs it, in one fixed order the
        // results are read back out of below.
        let members: [(bool, &pipeline_batch::Job<'_, _>); 9] = [
            (true, &|| color(back)),
            (any_double, &|| color(none)),
            (true, &|| depth(back)),
            (holds(double), &|| depth(none)),
            (any_masked, &|| depth_masked(back)),
            (holds(masked_double), &|| depth_masked(none)),
            (true, &|| {
                raster(modules.depth_clear_pipeline(device, layout))
            }),
            (updates_probes, &|| rsm(back)),
            (updates_probes && any_double, &|| rsm(none)),
        ];
        // The view passes' costly pair leads the batch, so it is in the first
        // round whatever a round's size, and the mesh pass's members follow it
        // into the earliest rounds left. Their other members, never timed alone
        // and taken to be cheap, trail every mesh member. A view made later
        // lists the same members alone — see [`ViewPipelineLayouts`].
        let leading = view_layouts.leading(device);
        let trailing = view_layouts.trailing(device);
        let jobs: Vec<&pipeline_batch::Job<'_, _>> = leading
            .iter()
            .map(|job| job as &pipeline_batch::Job<'_, _>)
            .chain(
                members
                    .iter()
                    .filter_map(|(needed, job)| needed.then_some(*job)),
            )
            .chain(
                trailing
                    .iter()
                    .map(|job| job as &pipeline_batch::Job<'_, _>),
            )
            .collect();
        let mut made = pipeline_batch::create_listed(device, service, &jobs).into_iter();
        let mut next = || {
            made.next()
                .unwrap_or_else(|| unreachable!("one result per job"))
        };
        let leading = leading.each_ref().map(|_| next());
        let results: [Option<Result<Pipeline, HalError>>; 9] =
            members.map(|(needed, _)| needed.then(&mut next));
        let trailing = trailing.each_ref().map(|_| next());
        modules.destroy(device);
        // Register every successful creation before propagating any error.
        // Results later in this batch may own pipelines even when the first
        // result failed; dropping an unvisited Result does not release a HAL
        // handle. The outer rollback owns the mesh pass's until build
        // succeeds, and `pending` the view passes' until each set is whole.
        for pipeline in results.iter().flatten().flatten() {
            rollback.pipelines.push(pipeline.graphics());
        }
        let ViewPipelines { volumetric, ssr } = view_layouts.finish(pending, leading, trailing)?;
        rollback.volumetric_pipelines = Some(volumetric);
        rollback.ssr_pipelines = Some(ssr);
        let [
            mesh_single,
            mesh_double,
            shadow_single,
            shadow_double,
            depth_masked_single,
            depth_masked_double,
            shadow_clear_pipeline,
            rsm_single,
            rsm_double,
        ] = results.map(|result| result.map(|made| made.map(Pipeline::graphics)).transpose());
        let built = |single: Option<GraphicsPipelineHandle>, double| {
            single.map(|single| SidedPipelines { single, double })
        };
        let mesh_pipeline = built(mesh_single?, mesh_double?).unwrap_or_else(|| {
            unreachable!("the colour pass's single-sided shape is always built")
        });
        let shadow_pipeline = built(shadow_single?, shadow_double?)
            .unwrap_or_else(|| unreachable!("the depth pass's single-sided shape is always built"));
        let depth_masked_pipeline = built(depth_masked_single?, depth_masked_double?);
        let shadow_clear_pipeline = shadow_clear_pipeline?
            .unwrap_or_else(|| unreachable!("the tile clear is always built"));
        let rsm_pipeline = built(rsm_single?, rsm_double?);

        Ok(MeshPipelines {
            mesh_pipeline_layout,
            mesh_pipeline,
            shadow_pipeline,
            depth_masked_pipeline,
            shadow_clear_pipeline,
            rsm_pipeline,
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

    /// Creates the shadow cull generators and extracts their per-frame handles.
    fn create_shadow_draws(
        env: &BuildEnv<'_, '_, '_>,
        uploads: &mut UploadBatch<'_>,
        built: &BuiltScene,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<Vec<TileBuffers>, HalError> {
        let device = env.device;
        let culls_clusters = env.culls_clusters;
        let scene = env.scene;
        let tables = &built.tables;
        let buckets = &built.buckets;
        let clusters = &built.clusters;
        let instance_buffers: &[BufferHandle] = &tables.instance_buffers;
        let mesh_table = tables.mesh_table;
        let bucket_meshes: &[u32] = &buckets.bucket_meshes;
        let bucket_modes: &[u32] = &buckets.bucket_modes;
        let bucket_clusters: &[u32] = &clusters.bucket_clusters;
        let bucket_cluster_bases: &[u32] = &clusters.bucket_cluster_bases;
        let mesh_levels: &[level_select::MeshLevels] = &buckets.mesh_levels;
        let level_groups: &[level_select::LevelGroup] = &buckets.level_groups;
        let level_meshes: &[u32] = &buckets.level_meshes;

        // §3.3's cull, once per cascade and once per shadowed light. Each gets
        // its own `DrawGen` and therefore its own frustum, survivor list and
        // indirect arguments — which is what "one cull dispatch per cascade
        // against the same instance/geometry pools" means, and why the instance
        // ring and the mesh table below are the same handles the camera's cull
        // was given.
        //
        // **One per light rather than one per tile**, which is topic 18's fourth
        // decision and what `SHADOW_CULLS` is: a point light's six faces cull
        // against the light's sphere once and draw that one visible set through
        // six matrices.
        //
        // **Built for every slot, including the ones no light may ever hold.** A
        // generator's buffers are sized by the instance capacity rather than by
        // the scene, so building one on demand would mean allocating device
        // memory inside `begin_frame` — and a frame that cannot allocate is a
        // frame that cannot draw. The unused ones cost memory and no dispatch:
        // `add_shadow_pass` records passes for the occupied slots alone.
        for cull in 0..SHADOW_CULLS {
            // Into the rollback as each is built, on the same terms as the
            // camera's: a failure two culls in has to release the first one,
            // and the rollback is the only thing that knows about it.
            let label = if cull < shadow::CASCADES {
                format!("shadow cascade {cull}")
            } else {
                format!("shadow light {}", cull - shadow::CASCADES)
            };
            let draws = DrawGen::new(
                device,
                uploads,
                rollback
                    .draw_pipelines
                    .as_ref()
                    .unwrap_or_else(|| unreachable!("built ahead of the camera")),
                &DrawGenDesc {
                    label: Some(&label),
                    instances: instance_buffers,
                    mesh_table,
                    bucket_meshes,
                    bucket_modes,
                    bucket_clusters,
                    bucket_cluster_bases,
                    mesh_levels,
                    level_groups,
                    level_meshes,
                    instance_capacity: scene.capacities.instances,
                    // No view's: a shadow map is drawn from everything resident
                    // that casts, so an instance a camera hides still casts its
                    // shadow and one `set_instance_casts_shadow` turned off does
                    // not — on every geometry path, since this is the cull they
                    // all draw from. The reflective shadow maps draw these same
                    // survivors, so such an instance bounces no light either.
                    hidden_view: mesh::GpuInstance::CASTS_NO_SHADOW,
                    // A light slot may hold a point light, whose six faces cull
                    // separately into six regions of the one generator; a
                    // cascade never does.
                    mode: if cull < shadow::CASCADES {
                        crcbl_shaders::draw_gen::DrawMode::Plain
                    } else {
                        crcbl_shaders::draw_gen::DrawMode::Faces
                    },
                    task_lanes: view::task_lanes(culls_clusters),
                },
            )?;
            rollback.shadow_draws.push(draws);
            service();
        }
        // The handles are `Copy` and are read out here for the same reason the
        // camera's are above: the pool they came from is the rollback's now.
        let tile_buffers: Vec<TileBuffers> = rollback
            .shadow_draws
            .iter()
            .map(|draws| TileBuffers {
                runs: (0..instance_buffers.len())
                    .map(|frame| draws.runs(frame))
                    .collect(),
                args: (0..instance_buffers.len())
                    .map(|frame| draws.args(frame))
                    .collect(),
                cull_params: (0..instance_buffers.len())
                    .map(|frame| draws.cull_params(frame))
                    .collect(),
                cull_stats: (0..instance_buffers.len())
                    .map(|frame| draws.visible_count(frame))
                    .collect(),
                group_state: draws.group_state(),
            })
            .collect();

        Ok(tile_buffers)
    }

    /// Builds every shadow view's uniform block and bind group.
    fn create_shadow_groups(
        env: &BuildEnv<'_, '_, '_>,
        built: &BuiltScene,
        tile_buffers: &[TileBuffers],
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<ShadowViews, HalError> {
        let device = env.device;
        let emit = env.emit;
        let tables = &built.tables;
        let clusters = &built.clusters;
        let images = &built.images;
        let instance_buffers: &[BufferHandle] = &tables.instance_buffers;
        let vertices = tables.vertices;
        let draw_constants = built.draw_constants.buffer;
        let mesh_table = tables.mesh_table;
        let material_buffer = tables.material_buffer;
        let page_bindings = tables.pages.bindings;
        let probe_buffers: &[BufferHandle] = &tables.probe_buffers;
        let mesh_layout = built.mesh_layout;
        let shadow_sampler = images.shadow_sampler;
        let tile_selection = &clusters.tile_selection;
        let specular_dfg = images.specular_dfg;
        let ltc_table = images.ltc_table;
        let shadow_placeholder_view = images.shadow_placeholder_view;
        let ambient_occlusion_placeholder = images.ambient_occlusion_placeholder;
        let contact_shadow_placeholder = images.contact_shadow_placeholder;
        let probe_visibility_placeholder = images.probe_visibility_placeholder;
        let primary = rollback.primary.as_ref().expect("just stored");

        let mut shadow_uniforms = Vec::with_capacity(FRAMES_IN_FLIGHT);
        let mut shadow_groups = Vec::with_capacity(FRAMES_IN_FLIGHT);
        let mut shadow_selection = Vec::with_capacity(FRAMES_IN_FLIGHT);
        let mut shadow_group_entries = Vec::with_capacity(FRAMES_IN_FLIGHT);
        for (frame, &slot_instances) in instance_buffers.iter().enumerate() {
            // Everything a group of this layout names that is the same in all of
            // this frame's — the camera's list and table buffers included, which
            // a shadow view binds because the layout declares them and reads
            // nothing of. The per-group half is what `MeshGroup` below varies,
            // and the two exist so the colour pass's group and the shadow pass's
            // are one description rather than two that agree today.
            let shared = SharedBindings {
                vertices,
                draw_constants,
                mesh_table,
                materials: material_buffer,
                pages: page_bindings,
                clusters: rollback.clusters.as_ref(),
                shadow_sampler,
                lights: primary.lights.lights(frame),
                light_grid: primary.lights.grid(frame),
                probes: probe_buffers[frame],
                tables: primary.draws.tables(),
                specular_dfg: specular_dfg.view,
                ltc_table: ltc_table.view,
            };

            // The same layout again, once per shadow view, differing in exactly
            // the things a view is: which matrix, and which cull's survivors.
            //
            // **The view's own uniforms and the cull's shared buffers**, which
            // is the whole of what a point light's six faces are: one visible
            // set, six matrices. `shadow_cull` is the map from a view to the
            // generator behind it, and it is a compile-time one because a bind
            // group names its buffers when it is created — where a face's *tile*
            // is decided per frame and reaches the device as a viewport.
            let mut frame_shadow_uniforms = Vec::with_capacity(SHADOW_VIEWS);
            let mut frame_shadow_groups = Vec::with_capacity(SHADOW_VIEWS);
            let mut frame_shadow_selection = Vec::with_capacity(SHADOW_VIEWS);
            let mut frame_shadow_entries = Vec::with_capacity(SHADOW_VIEWS);
            for view in 0..SHADOW_VIEWS {
                let buffers = &tile_buffers[if view < shadow::CASCADES {
                    view
                } else {
                    shadow_cull((view - shadow::CASCADES) / shadow::POINT_FACES)
                }];
                let tile_uniforms = device.create_buffer(&BufferDesc {
                    label: Some("shadow view uniforms"),
                    size: mesh::FRAME_UNIFORMS_SIZE as u64,
                    usage: BufferUsage::UNIFORM,
                    memory: MemoryLocation::HostUpload,
                })?;
                rollback.buffers.push(tile_uniforms);
                let entries = MeshGroup {
                    uniforms: tile_uniforms,
                    instances: slot_instances,
                    runs: buffers.runs[frame],
                    args: buffers.args[frame],
                    // The amplification stage culls clusters against whatever
                    // frustum is in this block, and against
                    // `frame.camera_position` — which in a view's copy is the
                    // *light*. So the per-cluster cull rejects what faces away
                    // from the light, which is the right question for a shadow
                    // map and the wrong one to have asked with the camera's
                    // frustum.
                    cull_params: buffers.cull_params[frame],
                    cull_stats: buffers.cull_stats[frame],
                    // **This view's own**, and not the colour pass's: that pass
                    // is recorded last and would write over it. See
                    // `ForwardRenderer::shadow_selection`.
                    cluster_selection: tile_selection.get(view).map(|ring| ring[frame]),
                    // Its cull's — see `TileBuffers::group_state`, which is
                    // where that budget is argued.
                    group_state: emit.is_mesh().then_some(buffers.group_state),
                    shadow_map: shadow_placeholder_view,
                    // A cascade shades nothing — the pipeline has no fragment
                    // stage — so this slot exists only because Metal
                    // materialises every global into every entry point.
                    ambient_occlusion: ambient_occlusion_placeholder.view,
                    contact_shadow: contact_shadow_placeholder.view,
                    probe_visibility: probe_visibility_placeholder.view,
                }
                .entries(&shared);
                let group = device.create_bind_group(&BindGroupDesc {
                    label: Some("shadow view"),
                    layout: mesh_layout,
                    entries: &entries,
                    variable_count: None,
                })?;
                rollback.bind_groups.push(group);
                frame_shadow_uniforms.push(tile_uniforms);
                frame_shadow_groups.push(group);
                frame_shadow_entries.push(entries);
                frame_shadow_selection.extend(tile_selection.get(view).map(|ring| ring[frame]));
            }
            shadow_uniforms.push(frame_shadow_uniforms);
            shadow_groups.push(frame_shadow_groups);
            shadow_group_entries.push(frame_shadow_entries);
            shadow_selection.push(frame_shadow_selection);
            service();
        }

        Ok(ShadowViews {
            uniforms: shadow_uniforms,
            groups: shadow_groups,
            selection: shadow_selection,
            group_entries: shadow_group_entries,
        })
    }

    /// Creates each shadow cull and then the shadow views' bind groups.
    fn build_shadow_views(
        env: &BuildEnv<'_, '_, '_>,
        uploads: &mut UploadBatch<'_>,
        built: &BuiltScene,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<ShadowViews, HalError> {
        let tile_buffers = Self::create_shadow_draws(env, uploads, built, rollback, service)?;
        Self::create_shadow_groups(env, built, &tile_buffers, rollback, service)
    }

    /// Creates the tonemap layout, pipeline and sampler.
    fn build_tonemap(
        env: &BuildEnv<'_, '_, '_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<Tonemap, HalError> {
        let device = env.device;
        let target_format = env.target_format;

        // --- the tonemap pass ---
        let tonemap_entries = [
            BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
            BindGroupLayoutEntry {
                binding: 1,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::Sampler { comparison: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The exposure — see [`set_exposure`](Self::set_exposure). A uniform
            // buffer rather than a push constant, which is [`crate::ui_pass`]'s
            // decision restated: WebGPU has no push constants at all, so a range
            // here would split this pass into a tier A and a tier B form —
            // two layouts, two buffers and, because one Slang entry point reads
            // either a `[[vk::push_constant]]` block or a `[[vk::binding]]`ed
            // one and never both, a second copy of `tonemap.slang`. Four bytes
            // once a frame do not buy that.
            //
            // `FRAGMENT` alone, and the artifact agrees: `spirv/tonemap.spv`
            // lists `%params` in the fragment `OpEntryPoint`'s interface and not
            // in the vertex one, because the vertex stage generates three
            // corners out of `SV_VertexID` and reads nothing.
            BindGroupLayoutEntry {
                binding: 2,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::UniformBuffer { dynamic: false },
                count: 1,
                flags: BindingFlags::empty(),
            },
            // The measured exposure — see [`crate::exposure`]. **Bound on every
            // frame, whether or not anything measured**, because a binding that
            // comes and goes is a second pipeline layout and a second group
            // cache keyed on which one is live, to save four bytes. The block
            // above carries the switch that decides whether the shader reads it.
            BindGroupLayoutEntry {
                binding: 3,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::StorageBuffer {
                    // Written by `exposure.slang`'s reduce and read here —
                    // `StructuredBuffer` in this shader, which is the truth
                    // rather than a hint.
                    read_only: true,
                    dynamic: false,
                    stride: size_of::<u32>() as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            },
        ];
        let tonemap_desc = BindGroupLayoutDesc {
            label: Some("tonemap scene"),
            entries: &tonemap_entries,
        };
        check_portable_storage_buffers(Some("tonemap"), &[&tonemap_desc])?;
        let tonemap_layout = device.create_bind_group_layout(&tonemap_desc)?;
        rollback.bind_group_layouts.push(tonemap_layout);
        let tonemap_set_layouts = [tonemap_layout];
        let tonemap_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("tonemap"),
            bind_group_layouts: &tonemap_set_layouts,
            push_constants: None,
        })?;
        rollback.pipeline_layouts.push(tonemap_pipeline_layout);
        let tonemap_vertex = entry(&TONEMAP, Stage::Vertex)?;
        let tonemap_fragment = entry(&TONEMAP, Stage::Fragment)?;
        let tonemap_module = device.create_shader_module(&ShaderModuleDesc {
            label: Some("tonemap.slang"),
            spirv: TONEMAP.spirv(),
            wgsl: TONEMAP.wgsl(),
            msl: TONEMAP.msl(),
            // A container per entry point, for the reason the mesh module above
            // gives.
            dxil: &TONEMAP.dxil_containers(),
        })?;
        let tonemap_targets = [ColorTargetState::opaque(target_format)];
        let tonemap_pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("tonemap"),
            layout: tonemap_pipeline_layout,
            vertex: ShaderEntry {
                module: tonemap_module,
                entry_point: tonemap_vertex,
            },
            fragment: Some(ShaderEntry {
                module: tonemap_module,
                entry_point: tonemap_fragment,
            }),
            // The full-screen triangle is deliberately oversized, so two of its
            // vertices are outside the viewport and its winding is not worth
            // reasoning about. `CullMode::None` is the honest setting.
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &tonemap_targets,
        });
        device.destroy_shader_module(tonemap_module);
        let tonemap_pipeline = tonemap_pipeline?;
        rollback.pipelines.push(tonemap_pipeline);
        service();

        // Nearest, not linear: see `tonemap.slang` on why a 1:1 blit must not
        // leave a golden image depending on two rasterisers agreeing about
        // texel-centre arithmetic.
        let sampler = device.create_sampler(&SamplerDesc {
            label: Some("tonemap scene"),
            mag_filter: FilterMode::Nearest,
            min_filter: FilterMode::Nearest,
            mip_filter: FilterMode::Nearest,
            address_mode: [SamplerAddressMode::ClampToEdge; 3],
            ..SamplerDesc::default()
        })?;
        rollback.samplers.push(sampler);

        Ok(Tonemap {
            layout: tonemap_layout,
            pipeline_layout: tonemap_pipeline_layout,
            pipeline: tonemap_pipeline,
            sampler,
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
            // Overwritten by the first `begin_frame`, which is the only thing
            // that can know the viewport.
            shadow_lod_params: [0.0, 0.0, 0.0],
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
            point_face_culls: true,
            skinning_culls: true,
            skin_shadow_reach: Vec::new(),
            skin_cull: skin_cull::SkinCull::default(),
            skinned_skipped: 0,
            shadow_view_tamper: None,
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
            shadow_atlas,
            shadow_atlas_view,
            shadow_placeholder,
            shadow_placeholder_view,
            shadow_sampler,
            shadow_pipeline,
            depth_masked_pipeline,
            shadow_clear_pipeline,
            rsm_pipeline,
            probe_gather: rollback.probe_gather.take(),
            probe_update: scene.probes.update,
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
            shadow_group_entries,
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
struct BuildEnv<'d, 's, 't> {
    device: &'d dyn Device,
    queue: QueueHandle,
    scene: &'s SceneDesc<'t>,
    target_format: Format,
    emit: EmitTail,
    culls_clusters: bool,
    range_limit: Option<u32>,
}

/// The geometry pool's handles and the description's resident-mesh mapping.
struct SceneGeometry {
    residents: Vec<ResidentMesh>,
    mesh_ids: Vec<u32>,
    probe_occluders: crate::probe_visibility::Occluders,
    skinnable_meshes: Vec<Option<MeshHandle>>,
    vertices: BufferHandle,
    mesh_table: BufferHandle,
}

/// The four material pages, their sampler and the bindings that name them.
struct ScenePages {
    base_color: UploadedTexture,
    normal: UploadedTexture,
    mro: UploadedTexture,
    emissive: UploadedTexture,
    extents: [(u32, u32); PageKind::ALL.len()],
    layers: [usize; PageKind::ALL.len()],
    anisotropy: f32,
    sampler: SamplerHandle,
    bindings: PageBindings,
}

/// Every scene table the renderer owns, built before the first pipeline.
struct SceneTables {
    residents: Vec<ResidentMesh>,
    mesh_ids: Vec<u32>,
    skinnable_meshes: Vec<Option<MeshHandle>>,
    probe_occluders: crate::probe_visibility::Occluders,
    vertices: BufferHandle,
    mesh_table: BufferHandle,
    pages: ScenePages,
    material_ids: Vec<u32>,
    material_buffer: BufferHandle,
    probe_buffers: Vec<BufferHandle>,
    instance_buffers: Vec<BufferHandle>,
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
struct BucketTables {
    scene_modes: Vec<u32>,
    mode_run: Vec<u32>,
    bucket_bases: Vec<usize>,
    bucket_meshes: Vec<u32>,
    bucket_modes: Vec<u32>,
    bucket_count: u32,
    mesh_levels: Vec<level_select::MeshLevels>,
    level_groups: Vec<level_select::LevelGroup>,
    level_meshes: Vec<u32>,
    first_groups: Vec<u32>,
}

/// The mesh-path cluster pool's per-bucket arrays and shadow selection rings.
struct ClusterTables {
    bucket_clusters: Vec<u32>,
    bucket_cluster_bases: Vec<u32>,
    mesh_clusters: Vec<ClusterRange>,
    tile_selection: Vec<Vec<BufferHandle>>,
}

/// The per-bucket draw-constants buffer and its dynamic offset stride.
struct DrawConstants {
    buffer: BufferHandle,
    stride: u32,
}

/// The shadow atlas, its one-texel stand-in and both views.
struct ShadowAtlasImages {
    atlas: ImageHandle,
    atlas_view: ImageViewHandle,
    placeholder: ImageHandle,
    placeholder_view: ImageViewHandle,
}

/// The shadow atlas, placeholders, lookup tables and shadow sampler.
struct SceneImages {
    shadow_atlas: ImageHandle,
    shadow_atlas_view: ImageViewHandle,
    shadow_placeholder: ImageHandle,
    shadow_placeholder_view: ImageViewHandle,
    shadow_sampler: SamplerHandle,
    ambient_occlusion_placeholder: UploadedTexture,
    contact_shadow_placeholder: UploadedTexture,
    probe_visibility_placeholder: UploadedTexture,
    specular_dfg: UploadedTexture,
    ltc_table: UploadedTexture,
    sky_prefilter: UploadedTexture,
}

/// The mesh pass's pipeline layout and every pipeline it binds.
struct MeshPipelines {
    mesh_pipeline_layout: PipelineLayoutHandle,
    mesh_pipeline: SidedPipelines,
    shadow_pipeline: SidedPipelines,
    depth_masked_pipeline: Option<SidedPipelines>,
    shadow_clear_pipeline: GraphicsPipelineHandle,
    rsm_pipeline: Option<SidedPipelines>,
}

/// The draw-constants offsets and per-region step the renderer records.
struct DrawConstantWrites {
    bucket_constants: Vec<u32>,
    region_step: RegionStep,
}

/// Every shadow view's uniform buffers, bind groups and entries.
struct ShadowViews {
    uniforms: Vec<Vec<BufferHandle>>,
    groups: Vec<Vec<BindGroupHandle>>,
    selection: Vec<Vec<BufferHandle>>,
    group_entries: Vec<Vec<Vec<BindGroupEntry>>>,
}

/// The tonemap pass's layout, pipeline and sampler.
struct Tonemap {
    layout: BindGroupLayoutHandle,
    pipeline_layout: PipelineLayoutHandle,
    pipeline: GraphicsPipelineHandle,
    sampler: SamplerHandle,
}

/// Everything the scene stages built, before the primary view and after it.
struct BuiltScene {
    tables: SceneTables,
    buckets: BucketTables,
    clusters: ClusterTables,
    mesh_layout: BindGroupLayoutHandle,
    draw_constants: DrawConstants,
    images: SceneImages,
    pipelines: MeshPipelines,
}
