//! Building a view's resources, its setting-driven passes and the content
//! passes, and releasing everything the view owns.

use super::*;

/// What building a view's draw generator and light grid left for the passes
/// and groups that follow it.
struct ViewGenerator {
    frames: usize,
    runs: Vec<BufferHandle>,
    args: Vec<BufferHandle>,
    cull_params: Vec<BufferHandle>,
    cull_stats: Vec<BufferHandle>,
    cluster_selection: Vec<BufferHandle>,
    fixed_probes: Option<BufferHandle>,
}

/// The per-frame buffers and bind groups a view owns.
struct ViewGroups {
    uniforms: Vec<BufferHandle>,
    mesh_groups: Vec<BindGroupHandle>,
    mesh_group_entries: Vec<Vec<BindGroupEntry>>,
    prepass_groups: Vec<BindGroupHandle>,
    prepass_stats: Vec<BufferHandle>,
    prepass_group_entries: Vec<Vec<BindGroupEntry>>,
    tonemap_uniforms: Vec<BufferHandle>,
}

impl View {
    /// Creates one camera's resources against the scene `inputs` describes.
    ///
    /// **All or nothing**: a failure part-way releases what this call had
    /// created, so the caller has nothing of the view to clean up, and a success
    /// hands every handle to the returned [`View`] — none of them is left in a
    /// rollback the caller might run later.
    ///
    /// Its start-up uploads and fills are recorded into `uploads` rather than
    /// submitted one by one, so **the view draws nothing until the caller has
    /// submitted that batch** — with
    /// [`UploadBatch::submit_deferred`], to the queue its frames go to; a failure
    /// [abandons](UploadBatch::abandon) the batch, because the rollback has
    /// destroyed what it recorded into.
    ///
    /// `pipelines` are the froxel volume's and the reflection march's, which
    /// the view owns from here — released with the rest on a failure.
    ///
    /// `service` is called after each subsystem is built — see
    /// [`ForwardRenderer::with_scene_serviced`], which is where the reason and
    /// the measurement are.
    ///
    /// # Errors
    ///
    /// [`HalError`] if any buffer, group or pipeline could not be created.
    pub(in crate::forward) fn build(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        inputs: &ViewInputs<'_>,
        pipelines: ViewPipelines,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        let mut rollback = Rollback {
            volumetric_pipelines: Some(pipelines.volumetric),
            ssr_pipelines: Some(pipelines.ssr),
            ..Rollback::default()
        };
        let built = Self::build_into(device, uploads, inputs, &mut rollback, service);
        if built.is_err() {
            uploads.abandon();
            rollback.run(device);
        }
        built
    }

    /// [`View::build`]'s body, with every handle it creates placed in
    /// `rollback` until the view is whole.
    fn build_into(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        inputs: &ViewInputs<'_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        let generator = Self::build_view_generator(device, uploads, inputs, rollback, service)?;
        let groups = Self::build_view_bind_groups(device, inputs, rollback, &generator)?;
        Self::build_view_screen_passes(device, uploads, inputs, rollback, service)?;
        Self::finish_view(device, inputs, rollback, generator, groups, service)
    }

    /// Builds the view's draw generator, cluster-selection ring, light grid
    /// and fixed-probe row, keeping each in the rollback as it is made.
    fn build_view_generator(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        inputs: &ViewInputs<'_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<ViewGenerator, HalError> {
        let frames = inputs.instances.len();
        let draws = DrawGen::new(
            device,
            uploads,
            inputs.draw_pipelines,
            &DrawGenDesc {
                label: Some("forward"),
                instances: inputs.instances,
                mesh_table: inputs.mesh_table,
                bucket_meshes: inputs.bucket_meshes,
                bucket_modes: inputs.bucket_modes,
                bucket_clusters: inputs.bucket_clusters,
                bucket_cluster_bases: inputs.bucket_cluster_bases,
                mesh_levels: inputs.mesh_levels,
                level_groups: inputs.level_groups,
                level_meshes: inputs.level_meshes,
                instance_capacity: inputs.instance_capacity,
                hidden_view: inputs.id.hidden_bit(),
                // Every camera can cull by occlusion: the regions it adds are a
                // few words a bucket, and the switch is per frame.
                mode: crcbl_shaders::draw_gen::DrawMode::Occlusion,
                task_lanes: inputs.task_lanes,
            },
        )?;
        let runs: Vec<BufferHandle> = (0..frames).map(|frame| draws.runs(frame)).collect();
        let args: Vec<BufferHandle> = (0..frames).map(|frame| draws.args(frame)).collect();
        // What the amplification stage reads and writes, and nothing else does:
        // this frame's frustum, and the culling statistics its surviving
        // clusters are counted into.
        let cull_params: Vec<BufferHandle> =
            (0..frames).map(|frame| draws.cull_params(frame)).collect();
        let cull_stats: Vec<BufferHandle> = (0..frames)
            .map(|frame| draws.visible_count(frame))
            .collect();
        rollback.draws = Some(draws);
        service();

        // Topic 25's observable: one word per resident cluster,
        // holding the cut the descent chose. Empty where there is no
        // amplification stage, which is the same condition CLUSTER_SELECTION_BINDING exists
        // under — and the two cannot disagree, because this vector is what
        // decides whether the entry is written.
        //
        // **One buffer per frame in flight**, on `cull_stats`' terms exactly: a
        // frame still in flight is a frame still writing, and one buffer shared
        // across the ring would have the next frame's dispatch overwriting what
        // this one recorded. `TRANSFER_SRC` because reading it is the point.
        //
        // Allocated on the whole mesh path rather than only where there is an
        // amplification stage to write them, because the layout declares
        // CLUSTER_SELECTION_BINDING there — see the layout, which is where that is argued. On
        // a device with no task stage nothing writes them and
        // `ForwardRenderer::cluster_selection` still answers `None`, so the
        // cost is the allocation and nothing else.
        let mut cluster_selection: Vec<BufferHandle> = Vec::new();
        if inputs.emit.is_mesh() {
            let count = inputs
                .clusters
                .unwrap_or_else(|| unreachable!("the mesh path implies a cluster pool"))
                .count();
            for frame in 0..frames {
                let buffer = device.create_buffer(&BufferDesc {
                    label: Some(&format!("cluster selection {frame}")),
                    size: u64::from(count) * 4,
                    usage: BufferUsage::STORAGE.union(BufferUsage::TRANSFER_SRC),
                    memory: MemoryLocation::DeviceLocal,
                })?;
                rollback.buffers.push(buffer);
                cluster_selection.push(buffer);
            }
        }

        // Topic 18's light list and the froxel grid its compute pass fills.
        //
        // Built after the cull because it needs the culling-statistics ring:
        // its overflow counter is a word of that buffer, which is what keeps
        // topic 03 §3.6's readback at one.
        rollback.lights = Some(LightGrid::new(
            device,
            &LightGridDesc {
                label: Some("lights"),
                frames,
                lights: inputs.light_capacity,
                froxels: FROXEL_CAPACITY,
                stats: &cull_stats,
            },
        )?);
        service();

        // **A fixed view's probe table is one zeroed row**, bound in place of
        // the scene's. Its frame block carries the empty probe header, and
        // `mesh.slang` evaluates that header as row 0 of whatever table is
        // bound — which is zero for a scene with no probes only because that
        // scene's table is. Host-uploaded and read-only, on the light list's
        // terms, and written once: nothing ever changes a zero.
        //
        // **Zero even when the view has an environment**, which reaches the
        // reflection march as its sky rows instead. A probe row is weighed by
        // the frame's per-probe visibility map before it is divided back out,
        // and `(a * w) / w` is not always `a` in floating point — so a lit row
        // here could come back rounded differently from one level to the next.
        // A zero comes back zero whatever it is weighed by.
        let fixed_probes = match inputs.lighting {
            ViewLighting::Scene => None,
            ViewLighting::Fixed { .. } => {
                let buffer = device.create_buffer(&BufferDesc {
                    label: Some("fixed view probes"),
                    size: crcbl_shaders::probe::PROBE_STRIDE as u64,
                    usage: BufferUsage::STORAGE,
                    memory: MemoryLocation::HostUpload,
                })?;
                rollback.buffers.push(buffer);
                device.write_buffer(buffer, 0, &crcbl_shaders::probe::GpuProbe::ZERO.to_bytes())?;
                Some(buffer)
            }
        };
        Ok(ViewGenerator {
            frames,
            runs,
            args,
            cull_params,
            cull_stats,
            cluster_selection,
            fixed_probes,
        })
    }

    /// Creates the per-frame uniforms, mesh groups and prepass groups.
    fn build_view_bind_groups(
        device: &dyn Device,
        inputs: &ViewInputs<'_>,
        rollback: &mut Rollback,
        generator: &ViewGenerator,
    ) -> Result<ViewGroups, HalError> {
        let frames = generator.frames;
        let draws = rollback.draws.as_ref().expect("stored above");
        let lights = rollback.lights.as_ref().expect("just stored");
        let runs = &generator.runs;
        let args = &generator.args;
        let cull_params = &generator.cull_params;
        let cull_stats = &generator.cull_stats;
        let cluster_selection = &generator.cluster_selection;
        let fixed_probes = generator.fixed_probes;
        let mut uniforms = Vec::with_capacity(frames);
        let mut mesh_groups = Vec::with_capacity(frames);
        let mut mesh_group_entries = Vec::with_capacity(frames);
        let mut prepass_groups = Vec::with_capacity(frames);
        let mut prepass_stats = Vec::with_capacity(frames);
        let mut prepass_group_entries = Vec::with_capacity(frames);
        for (frame, &slot_instances) in inputs.instances.iter().enumerate() {
            // Everything a group of this layout names that is the same in all of
            // this frame's. The per-group half is what `MeshGroup` below varies,
            // and the two exist so the colour pass's group and the shadow pass's
            // are one description rather than two that agree today.
            let shared = SharedBindings {
                vertices: inputs.vertices,
                draw_constants: inputs.draw_constants,
                mesh_table: inputs.mesh_table,
                materials: inputs.materials,
                pages: inputs.pages[frame],
                clusters: inputs.clusters,
                shadow_sampler: inputs.shadow_sampler,
                lights: lights.lights(frame),
                light_grid: lights.grid(frame),
                probes: fixed_probes.unwrap_or(inputs.probes[frame]),
                tables: draws.tables(),
                specular_dfg: inputs.specular_dfg,
                ltc_table: inputs.ltc_table,
            };
            let buffer = device.create_buffer(&BufferDesc {
                label: Some("mesh frame uniforms"),
                size: mesh::FRAME_UNIFORMS_SIZE as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            })?;
            rollback.buffers.push(buffer);
            let entries = MeshGroup {
                uniforms: buffer,
                instances: slot_instances,
                runs: runs[frame],
                args: args[frame],
                cull_params: cull_params[frame],
                cull_stats: cull_stats[frame],
                cluster_selection: cluster_selection.get(frame).copied(),
                group_state: inputs.emit.is_mesh().then(|| draws.group_state()),
                // The colour pass reads the finished atlas. Its own pass writes
                // nothing to it, so there is no conflict to avoid here.
                shadow_map: inputs.shadow_map,
                // The placeholder even for the camera's group: the occlusion
                // image is a graph transient and its view does not exist until
                // execute time. `add_passes` rebuilds this group against the real
                // one and caches it, and *this* group is what the depth prepass
                // binds — which runs before there is any occlusion to name.
                ambient_occlusion: inputs.ambient_occlusion,
                // The same, one binding along, and for the same reason.
                contact_shadow: inputs.contact_shadow,
                probe_visibility: inputs.probe_visibility,
            }
            .entries(&shared);
            let group = device.create_bind_group(&BindGroupDesc {
                label: Some("mesh frame"),
                layout: inputs.mesh_layout,
                entries: &entries,
                variable_count: None,
            })?;
            rollback.bind_groups.push(group);
            uniforms.push(buffer);
            mesh_groups.push(group);
            // Kept so the forward pass can rebuild this group against the
            // occlusion image the graph realised, without re-deriving twenty
            // bindings out of fields that no longer exist by then. Only the
            // screen-space channels and the probe visibility maps differ — see
            // [`View::screen_channel_groups`].
            mesh_group_entries.push(entries);

            // The depth prepass's group: this one again, counting its clusters
            // somewhere the camera's counter cannot see. See
            // [`View::prepass_groups`] for why that matters, and note that only
            // the amplification stage writes this binding, although both mesh
            // layouts retain it to preserve native argument indices.
            //
            // `DeviceLocal`, because a shader writes it: D3D12 has no unordered
            // access view of a host-visible resource, and `create_bind_group`
            // enforces it.
            let stats = device.create_buffer(&BufferDesc {
                label: Some("depth prepass cluster survivors"),
                size: u64::from(crcbl_shaders::cull::STATS_WORDS) * 4,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::DeviceLocal,
            })?;
            rollback.buffers.push(stats);
            let entries = MeshGroup {
                uniforms: buffer,
                instances: slot_instances,
                runs: runs[frame],
                args: args[frame],
                cull_params: cull_params[frame],
                cull_stats: stats,
                cluster_selection: cluster_selection.get(frame).copied(),
                group_state: inputs.emit.is_mesh().then(|| draws.group_state()),
                shadow_map: inputs.shadow_map,
                ambient_occlusion: inputs.ambient_occlusion,
                contact_shadow: inputs.contact_shadow,
                probe_visibility: inputs.probe_visibility,
            }
            .entries(&shared);
            let group = device.create_bind_group(&BindGroupDesc {
                label: Some("depth prepass"),
                layout: inputs.mesh_layout,
                entries: &entries,
                variable_count: None,
            })?;
            rollback.bind_groups.push(group);
            prepass_groups.push(group);
            prepass_stats.push(stats);
            // For the page sampler's rebuild — see [`View::prepass_group_entries`].
            prepass_group_entries.push(entries);
        }

        // The exposure block, one per frame in flight for the frame uniforms'
        // reason exactly — the previous frame may still be reading last frame's
        // while this one is written. See the forward module docs on the ring.
        let mut tonemap_uniforms = Vec::with_capacity(frames);
        for _ in 0..frames {
            let buffer = device.create_buffer(&BufferDesc {
                label: Some("tonemap params"),
                size: tonemap::PARAMS_BYTES as u64,
                usage: BufferUsage::UNIFORM,
                memory: MemoryLocation::HostUpload,
            })?;
            rollback.buffers.push(buffer);
            tonemap_uniforms.push(buffer);
        }
        Ok(ViewGroups {
            uniforms,
            mesh_groups,
            mesh_group_entries,
            prepass_groups,
            prepass_stats,
            prepass_group_entries,
            tonemap_uniforms,
        })
    }

    /// Builds the view's screen-space passes in construction order, keeping
    /// each in the rollback as it is made.
    fn build_view_screen_passes(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        inputs: &ViewInputs<'_>,
        rollback: &mut Rollback,
        service: &mut dyn FnMut(),
    ) -> Result<(), HalError> {
        let frames = inputs.instances.len();
        let lights = rollback.lights.as_ref().expect("just stored");
        // --- the screen-space reflection march ---
        //
        // Stored in the rollback whole, like the light grid: it owns a
        // pipeline and a ring of buffers, and `Ssr::destroy` is the one place
        // their release order lives.
        //
        // **Built here whatever the effects say**, unlike the occlusion pair:
        // the water surface binds this pass's block on every frame it draws —
        // see [`crate::water`]. Its pipelines were
        // compiled before this — see [`ViewPipelines`].
        //
        // The Hi-Z pyramid the march climbs is not: nothing else reads it, so
        // it is built with the passes the effects ask for — see
        // [`View::build_passes`].
        rollback.ssr = Some(Ssr::new(
            device,
            rollback
                .ssr_pipelines
                .take()
                .unwrap_or_else(|| unreachable!("`View::build` placed the march's set above")),
            inputs.sky_prefilter,
            inputs.specular_dfg,
            frames,
        )?);
        service();
        // The occlusion cull's farthest pyramid, built from the Hi-Z pyramid's
        // reduction. Its images wait for a frame's extent.
        rollback.occlusion_pyramid = Some(OcclusionPyramid::new(
            device,
            frames,
            ForwardRenderer::build_depth_fullscreen,
        )?);
        service();

        // --- the froxel volume ---
        //
        // Stored whole for the reason the march is, and after it because
        // `Rollback::run` releases in the reverse order of construction. It sits
        // between the march and the chain in the frame as well: the medium is
        // scene content and the chain is a lens. Its volume holds the same
        // [`FROXEL_CAPACITY`] the clustering pass's grid does, because it is
        // subdivided by the same [`Grid`] — see [`crate::volumetric`].
        //
        // **Built whatever the effects say**: its composite also puts an
        // atmosphere's air in front of the scene with the fog bit off, and the
        // water surface binds its buffers on every frame it draws.
        rollback.volumetric = Some(Volumetric::new(
            device,
            rollback
                .volumetric_pipelines
                .take()
                .unwrap_or_else(|| unreachable!("`View::build` placed the volume's set above")),
            frames,
            FROXEL_CAPACITY,
            inputs.shadow_map,
            inputs.shadow_sampler,
            lights,
        )?);
        service();

        // --- auto-exposure ---
        //
        // Stored whole for the volume's reason, and after it because
        // `Rollback::run` releases in the reverse order of construction. It runs
        // between the chain and the tonemap in the frame as well: it bins the
        // picture the tonemap is about to read, which is the one with the lens
        // already on it — see [`crate::exposure`].
        //
        // **Built whatever the effects say**: the tonemap binds its measured
        // exposure on every frame, measuring or not.
        rollback.exposure = Some(Exposure::new(device, uploads, frames)?);
        service();

        // --- the background ---
        //
        // Built last, so `Rollback::run` releases it first. It writes the scene
        // target rather than the caller's — it is scene content, drawn before
        // the operator, unlike the ground grid — and takes the depth format as
        // well, because it is the one full-screen pass in this frame that tests
        // against an attachment. See [`crate::sky_pass`].
        rollback.sky_pass = Some(SkyPass::new(
            device,
            frames,
            Format::Rgba16Float,
            Format::D32Float,
            ForwardRenderer::build_tested_fullscreen,
        )?);
        service();
        Ok(())
    }

    /// Moves every built handle into the [`View`], clears the rollback of what
    /// it now owns and builds the setting-driven passes.
    fn finish_view(
        device: &dyn Device,
        inputs: &ViewInputs<'_>,
        rollback: &mut Rollback,
        generator: ViewGenerator,
        groups: ViewGroups,
        service: &mut dyn FnMut(),
    ) -> Result<Self, HalError> {
        let ViewGenerator {
            frames,
            cluster_selection,
            fixed_probes,
            ..
        } = generator;
        let ViewGroups {
            uniforms,
            mesh_groups,
            mesh_group_entries,
            prepass_groups,
            prepass_stats,
            prepass_group_entries,
            tonemap_uniforms,
        } = groups;
        // The water surface and the grass field are not built here: no body or
        // field exists until a caller sets one, which only a frame can see —
        // see [`View::build_content`].

        // Whole, so the rollback lets go of every handle: the view owns them
        // from here, and a rollback still naming one would release it twice.
        let mut view =
            Self {
                effects: inputs.effects,
                background: inputs.background,
                lighting: inputs.lighting,
                target_format: inputs.target_format,
                // Replaced by every `begin_frame`, on `lod_params`' terms —
                // and the effects whose passes are built below, so a frame
                // recorded before one began asks for none that is missing.
                frame_effects: inputs.expected,
                // Replaced by every `begin_frame`, on `frame_effects`' terms.
                frame_aerial: false,
                // Replaced by every `begin_frame`, on `frame_effects`' terms.
                frame_ssr_extent: (1, 1),
                // Replaced by every `begin_frame`; no frame has a target yet.
                frame_extent: (0, 0),
                frame_target_extent: (0, 0),
                // No frame has begun it.
                begun: 0,
                draws: rollback.draws.take().unwrap_or_else(|| {
                    unreachable!("draw generation was placed in the rollback above")
                }),
                cluster_selection,
                fixed_probes,
                // Overwritten by the first `begin_frame`, which is the only thing
                // that can know the viewport. A zero scale with a budget of zero
                // selects nothing at all, and there is no frame yet to select for.
                lod_params: [0.0, 0.0, 0.0],
                lights: rollback.lights.take().unwrap_or_else(|| {
                    unreachable!("the light grid was placed in the rollback above")
                }),
                // Overwritten by the first `begin_frame` on `lod_params`' terms: a
                // one-froxel grid is the smallest legal one, and there is no
                // viewport yet to size a real one against.
                grid: Grid {
                    x: 1,
                    y: 1,
                    slices: 1,
                    tile_pixels: 1,
                },
                uniforms,
                mesh_groups,
                tonemap_uniforms,
                tonemap_groups: vec![None; frames],
                mesh_group_entries,
                prepass_group_entries,
                screen_channel_groups: vec![None; frames],
                prepass_groups,
                prepass_stats,
                // Replaced by every `begin_frame`, which `add_passes` documents as
                // having to run first.
                camera_view_proj: Mat4::IDENTITY,
                // No frame has been drawn, so there is no previous camera — see the
                // field, which says why that is not the identity.
                previous_view_projection: None,
                // Built below, for the effects the first frame is expected to
                // draw — see [`View::build_passes`].
                ssao: None,
                contact_shadows: None,
                hiz: None,
                occlusion_pyramid: rollback.occlusion_pyramid.take().unwrap_or_else(|| {
                    unreachable!("the occlusion pyramid was placed in the rollback above")
                }),
                ssr: rollback.ssr.take().unwrap_or_else(|| {
                    unreachable!("the reflection march was placed in the rollback above")
                }),
                volumetric: rollback.volumetric.take().unwrap_or_else(|| {
                    unreachable!("the froxel volume was placed in the rollback above")
                }),
                auto_exposure: rollback.exposure.take().unwrap_or_else(|| {
                    unreachable!("the histogram was placed in the rollback above")
                }),
                bloom: None,
                fxaa: None,
                cmaa2: None,
                upscale: None,
                sky_pass: rollback
                    .sky_pass
                    .take()
                    .unwrap_or_else(|| unreachable!("the sky was placed in the rollback above")),
                // Built by the first frame with a body or a field — see
                // [`View::build_content`].
                water: None,
                grass: None,
                shadow_sampler: inputs.shadow_sampler,
            };
        rollback.buffers.clear();
        rollback.bind_groups.clear();
        // The view owns every handle from here, so a failure releases the
        // view whole rather than through the rollback.
        if let Err(error) =
            view.build_passes(device, inputs.expected, inputs.expected_upscale, service)
        {
            view.destroy(device);
            return Err(error);
        }
        Ok(view)
    }

    /// What a frame that resolved `frame` draws in a view that asked for
    /// `asked` and is lit by `lighting`.
    ///
    /// The shadow bit is the frame's whatever the view asked for — see
    /// [`ViewDesc::effects`] — and the effects that bring the frame's light in
    /// are the view's lighting's to take away — see
    /// [`ViewLighting::SCENE_EFFECTS`].
    pub(in crate::forward) fn drawn_effects(
        frame: RenderEffects,
        asked: RenderEffects,
        lighting: ViewLighting,
    ) -> RenderEffects {
        frame
            .intersection(asked.union(RenderEffects::SHADOWS))
            .difference(lighting.dropped_effects())
    }

    /// Builds every settings-driven pass a frame drawing `effects` records and
    /// this view does not hold yet, and the upscale where `upscaling` — and
    /// keeps them: a pass a later frame switches off stays built for the frame
    /// that switches it back on.
    ///
    /// **Between frames, never inside one**: [`View::begin_frame`] calls this
    /// before it writes a block, so a pass built here has its block written by
    /// the same call and is whole before [`View::add_passes`] records it. None
    /// of these passes uploads anything at creation — each constructor takes
    /// no [`UploadBatch`], which is what lets this run without one — and every
    /// per-frame resource each owns is a ring of `frames` blocks and groups;
    /// nothing is sized by the extent, which the graph's transients and the
    /// per-frame blocks carry instead, so a pass built late is the pass an
    /// early build would have made.
    ///
    /// The first frame that asks for a pass pays its pipeline creation —
    /// a hitch, cold, on the frame a setting switches it on.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the pass's constructor. The passes already held stay
    /// held; one that failed part-way has released what it had created — see
    /// [`crate::partial`].
    pub(in crate::forward) fn build_passes(
        &mut self,
        device: &dyn Device,
        effects: RenderEffects,
        upscaling: bool,
        service: &mut dyn FnMut(),
    ) -> Result<(), HalError> {
        let frames = self.uniforms.len();
        let fullscreen = ForwardRenderer::build_fullscreen;
        if effects.contains(RenderEffects::AMBIENT_OCCLUSION) && self.ssao.is_none() {
            self.ssao = Some(Ssao::new(device, frames, fullscreen)?);
            service();
        }
        if effects.contains(RenderEffects::CONTACT_SHADOWS) && self.contact_shadows.is_none() {
            self.contact_shadows = Some(ContactShadows::new(device, frames, fullscreen)?);
            service();
        }
        // Its pipeline is the only one here with a depth attachment and no
        // colour one — see [`ForwardRenderer::build_depth_fullscreen`].
        if effects.contains(RenderEffects::REFLECTIONS) && self.hiz.is_none() {
            self.hiz = Some(Hiz::new(
                device,
                frames,
                ForwardRenderer::build_depth_fullscreen,
            )?);
            service();
        }
        if effects.contains(RenderEffects::BLOOM) && self.bloom.is_none() {
            self.bloom = Some(Bloom::new(device, frames, fullscreen)?);
            service();
        }
        // **One tier, never both** — the one `add_passes` resolves through.
        if effects.contains(RenderEffects::CMAA2) {
            if self.cmaa2.is_none() {
                self.cmaa2 = Some(Cmaa2::new(device, frames, self.target_format, fullscreen)?);
                service();
            }
        } else if effects.contains(RenderEffects::ANTIALIASING) && self.fxaa.is_none() {
            self.fxaa = Some(Fxaa::new(device, frames, self.target_format, fullscreen)?);
            service();
        }
        if upscaling && self.upscale.is_none() {
            self.upscale = Some(Upscale::new(
                device,
                frames,
                self.target_format,
                fullscreen,
            )?);
            service();
        }
        Ok(())
    }

    /// Builds the water passes where `water` and the grass passes where
    /// `grass`, unless this view holds them already — and keeps them: a frame
    /// whose bodies or field were removed leaves them built for the frame a
    /// caller sets some again.
    ///
    /// Content rather than a setting, so no build can know it: bodies and a
    /// field exist only once [`ForwardRenderer::set_water`] and
    /// [`ForwardRenderer::set_grass`] are called, which is after the renderer
    /// is built. **Between frames, never inside one**, on
    /// [`View::build_passes`]' terms exactly: [`View::begin_frame`] calls this
    /// before it writes either block, neither constructor uploads anything,
    /// and everything each owns per frame is a ring of `frames` blocks and
    /// groups.
    ///
    /// The first frame with water pays the surface's pipelines, and the first
    /// frame with grass its dispatches and the draw batch — a hitch, cold, on
    /// the frame a body or a field first appears. A call that builds both
    /// compiles them in one batch — see [`ContentPasses`] — and a caller that
    /// knows its content early can pay it under a loading screen instead — see
    /// [`ForwardRenderer::prepare_content`].
    ///
    /// `service` runs between the batch's rounds — see [`ContentPasses::new`].
    ///
    /// # Errors
    ///
    /// [`HalError`] from a constructor, and then this view holds what it held
    /// before the call: [`ContentPasses::new`] releases whatever it had
    /// created — see [`crate::partial`].
    pub(in crate::forward) fn build_content(
        &mut self,
        device: &dyn Device,
        water: bool,
        grass: bool,
        service: &mut dyn FnMut(),
    ) -> Result<(), HalError> {
        let water = water && self.water.is_none();
        let grass = grass && self.grass.is_none();
        if !water && !grass {
            return Ok(());
        }
        // The atlas's comparison sampler, which both passes bind.
        let built = ContentPasses::new(
            device,
            self.uniforms.len(),
            self.shadow_sampler,
            water,
            grass,
            service,
        )?;
        if let Some(pass) = built.water {
            self.water = Some(pass);
        }
        if let Some(pass) = built.grass {
            self.grass = Some(pass);
        }
        Ok(())
    }

    /// Releases every resource this view owns.
    ///
    /// The caller's to call once no frame in flight still names them — the
    /// same contract [`ForwardRenderer::destroy`] has, because these are the
    /// handles that frame's passes and groups bind.
    pub(in crate::forward) fn destroy(self, device: &dyn Device) {
        for (_, group) in self.tonemap_groups.into_iter().flatten() {
            device.destroy_bind_group(group);
        }
        for buffer in self.tonemap_uniforms {
            device.destroy_buffer(buffer);
        }
        // The water and grass passes a frame built — see
        // [`View::build_content`].
        if let Some(grass) = self.grass {
            grass.destroy(device);
        }
        if let Some(water) = self.water {
            water.destroy(device);
        }
        self.sky_pass.destroy(device);
        // The settings-driven passes a frame built, and none that no frame
        // asked for — see [`View::build_passes`].
        if let Some(pass) = self.upscale {
            pass.destroy(device);
        }
        if let Some(pass) = self.cmaa2 {
            pass.destroy(device);
        }
        if let Some(pass) = self.fxaa {
            pass.destroy(device);
        }
        if let Some(pass) = self.bloom {
            pass.destroy(device);
        }
        self.auto_exposure.destroy(device);
        self.volumetric.destroy(device);
        self.ssr.destroy(device);
        if let Some(pass) = self.hiz {
            pass.destroy(device);
        }
        self.occlusion_pyramid.destroy(device);
        if let Some(pass) = self.contact_shadows {
            pass.destroy(device);
        }
        if let Some(pass) = self.ssao {
            pass.destroy(device);
        }
        for group in self
            .mesh_groups
            .into_iter()
            .chain(self.prepass_groups)
            .chain(
                self.screen_channel_groups
                    .into_iter()
                    .flatten()
                    .map(|(_, group)| group),
            )
        {
            device.destroy_bind_group(group);
        }
        for buffer in self.prepass_stats {
            device.destroy_buffer(buffer);
        }
        for buffer in self.uniforms {
            device.destroy_buffer(buffer);
        }
        for buffer in self.cluster_selection {
            device.destroy_buffer(buffer);
        }
        if let Some(buffer) = self.fixed_probes {
            device.destroy_buffer(buffer);
        }
        self.lights.destroy(device);
        self.draws.destroy(device);
    }
}
