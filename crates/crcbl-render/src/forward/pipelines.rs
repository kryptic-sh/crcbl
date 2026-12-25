//! The shader modules, pipeline shapes and entry points a mesh frame builds.

use super::*;

/// A pipeline and its [`CullMode::None`] twin: the two objects a pass binds to
/// draw single-sided and double-sided buckets of one frame.
///
/// **A pipeline rather than a per-draw state, because no backend seam exposes
/// dynamic cull mode** — and `crcbl_hal::CommandEncoder::set_stencil_reference`
/// is the precedent for why one would not be added: a raster state a recorded
/// stream carried per draw is a state every backend has to be able to change
/// between two indirect calls, and the portable answer to "this draw rasterises
/// differently" is a second pipeline. Which draws take which is
/// [`ForwardRenderer::sided_partitions`].
///
/// Four passes need the pair — the colour pass, the two depth-only ones and the
/// reflective shadow map — so it is a type rather than eight fields.
///
/// **The twin exists only where the scene can draw with it.** A bucket table is
/// fixed at build, from the modes the description's materials carry (see
/// [`ForwardRenderer::bucket_modes`]), and nothing adds a material afterwards;
/// so `build` knows then whether any bucket will ever be double-sided, and
/// compiles the twin for that scene alone. Each twin is a cold compile as long
/// as the pipeline it twins.
///
/// [`ForwardRenderer::partitions`] is what makes an unbuilt twin unbindable:
/// it takes each pipeline as an [`Option`], so there is no handle to record
/// for one that was never compiled, and a partition with draws in it and no
/// pipeline is a panic rather than a bind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SidedPipelines {
    /// [`CullMode::Back`]: every bucket whose material is single-sided, which is
    /// every bucket of every scene that does not use `doubleSided`.
    pub(super) single: GraphicsPipelineHandle,
    /// [`CullMode::None`]: the buckets whose material carries
    /// [`GpuMaterial::DOUBLE_SIDED`](mesh::GpuMaterial::DOUBLE_SIDED), and
    /// [`None`] for a scene with no such bucket.
    pub(super) double: Option<GraphicsPipelineHandle>,
}

impl SidedPipelines {
    /// Both halves, single-sided first, for a pass to hand
    /// [`ForwardRenderer::partitions`] — keyed by the
    /// [`DOUBLE_SIDED`](mesh::GpuMaterial::DOUBLE_SIDED) bit.
    pub(super) fn by_side(self) -> [(u32, Option<GraphicsPipelineHandle>); 2] {
        [
            (0, Some(self.single)),
            (mesh::GpuMaterial::DOUBLE_SIDED, self.double),
        ]
    }

    /// Every pipeline this holds, for a release.
    pub(super) fn handles(self) -> impl Iterator<Item = GraphicsPipelineHandle> {
        std::iter::once(self.single).chain(self.double)
    }
}

impl ForwardRenderer {
    /// Builds a full-screen-triangle pipeline out of `shader`'s vertex and
    /// fragment entry points.
    ///
    /// One helper because every post pass in this crate wants the same
    /// pipeline — the tonemap's, `ssao`'s, `ssao-blur`'s, `ssr`'s and the rest —
    /// differing in the module, the layout and the target format alone. The
    /// tonemap's stays written out where it is: it is the one that carries the
    /// *why* of the shape, and this is the shape repeated.
    ///
    /// The module is destroyed before the pipeline result is unwrapped, so a
    /// failing creation leaks nothing.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the manifest lookup, the module or the pipeline.
    pub(super) fn build_fullscreen(
        device: &dyn Device,
        label: &str,
        shader: &crcbl_shaders::Shader,
        layout: PipelineLayoutHandle,
        color_targets: &[ColorTargetState],
    ) -> Result<GraphicsPipelineHandle, HalError> {
        Self::build_fullscreen_with(device, label, shader, layout, color_targets, None)
    }

    /// [`Self::build_fullscreen`] for a pass that **depth-tests** what it draws
    /// against an attachment it does not write.
    ///
    /// The state is [`DepthStencilState::equal_depth_read_only`], whose
    /// [`CompareOp::GreaterOrEqual`] is the reversed-Z pair for "the fragment's
    /// depth must equal what is already there". One caller, [`crate::sky_pass`],
    /// which emits its triangle at the far plane so that the test selects
    /// exactly the pixels no geometry covered — see that module.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the manifest lookup, the module or the pipeline.
    pub(super) fn build_tested_fullscreen(
        device: &dyn Device,
        label: &str,
        shader: &crcbl_shaders::Shader,
        layout: PipelineLayoutHandle,
        color_targets: &[ColorTargetState],
        depth_format: Format,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        Self::build_fullscreen_with(
            device,
            label,
            shader,
            layout,
            color_targets,
            Some(DepthStencilState::equal_depth_read_only(depth_format)),
        )
    }

    /// The body of the two above, which differ in their depth state and in
    /// nothing else.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the manifest lookup, the module or the pipeline.
    pub(super) fn build_fullscreen_with(
        device: &dyn Device,
        label: &str,
        shader: &crcbl_shaders::Shader,
        layout: PipelineLayoutHandle,
        color_targets: &[ColorTargetState],
        depth_stencil: Option<DepthStencilState>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let vertex = entry(shader, Stage::Vertex)?;
        let fragment = entry(shader, Stage::Fragment)?;
        let module = device.create_shader_module(&ShaderModuleDesc {
            label: Some(shader.source()),
            spirv: shader.spirv(),
            wgsl: shader.wgsl(),
            msl: shader.msl(),
            // A container per entry point, for the reason the mesh module gives.
            dxil: &shader.dxil_containers(),
        })?;
        let pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some(label),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: vertex,
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: fragment,
            }),
            // The triangle is deliberately oversized, so two of its vertices are
            // outside the viewport and its winding is not worth reasoning about.
            primitive: PrimitiveState::default(),
            depth_stencil,
            multisample: MultisampleState::default(),
            color_targets,
        });
        device.destroy_shader_module(module);
        pipeline
    }

    /// Builds a full-screen-triangle pipeline that writes a **depth**
    /// attachment and no colour one.
    ///
    /// [`Self::build_fullscreen`]'s shape with the two halves of that swapped:
    /// no colour target at all, and a depth state whose comparison always
    /// passes so every texel of the destination takes the value the fragment
    /// computed. The reversed-Z [`CompareOp::Greater`] every geometry pipeline
    /// in this file uses would be wrong here — this pass is not depth-testing
    /// anything, it is writing a reduction, and a test against the target's
    /// undefined contents would drop texels at random.
    ///
    /// Two callers, [`crate::hiz`] and [`crate::occlusion_cull`], and it stays
    /// a method rather than moving there because the module and the
    /// destroy-before-unwrap above are this file's, and both take it in exactly
    /// as `crate::ssao` takes the sibling.
    ///
    /// **The entry points are named**, unlike the sibling's: `hiz.slang` has a
    /// fragment stage per pyramid, and a stage looked up by kind would be
    /// ambiguous.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the module or the pipeline.
    pub(super) fn build_depth_fullscreen(
        device: &dyn Device,
        label: &str,
        shader: &crcbl_shaders::Shader,
        vertex: &str,
        fragment: &str,
        layout: PipelineLayoutHandle,
        format: Format,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let module = device.create_shader_module(&ShaderModuleDesc {
            label: Some(shader.source()),
            spirv: shader.spirv(),
            wgsl: shader.wgsl(),
            msl: shader.msl(),
            dxil: &shader.dxil_containers(),
        })?;
        let pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some(label),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: vertex,
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: fragment,
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format,
                depth_write: true,
                depth_compare: CompareOp::Always,
                stencil: None,
                bias: DepthBias::default(),
            }),
            multisample: MultisampleState::default(),
            color_targets: &[],
        });
        device.destroy_shader_module(module);
        pipeline
    }

    /// Creates the shared draw-generation pipelines, the mesh pipeline layout
    /// and the mesh pass's pipeline shapes.
    pub(super) fn build_mesh_pipelines(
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
            // The camera goes in the mesh layout's frame block rather than here:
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
        // is final — nothing adds a material or changes a probe volume's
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

    /// Creates the tonemap layout, pipeline and sampler.
    pub(super) fn build_tonemap(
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
            // A container per entry point, for the reason the mesh module below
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
}

/// The shader modules a mesh pipeline is built from, with its entry points
/// already resolved.
///
/// **A type rather than a run of locals in `build`** because there are now two
/// callers: `build`, which makes the colour pipeline and its depth-only twin,
/// and [`ForwardRenderer::set_wireframe`], which makes the colour pipeline again
/// in [`PolygonMode::Line`] long after `build` released its modules. The
/// alternative was a second copy of a descriptor that names two modules, their
/// entry points, the colour targets and a depth state — the pair that drifts.
///
/// Short-lived: created, used to build pipelines, and [`MeshModules::destroy`]ed
/// in the same function. A module is not needed once the pipeline exists.
pub(super) struct MeshModules {
    /// `mesh.slang`'s module — the vertex stage on the indirect path, and the
    /// fragment stage on both.
    mesh: ShaderModuleHandle,
    /// `vertexMain`, unused on the mesh-shader path.
    vertex: &'static str,
    /// `depthVertexMain`, which [`MeshModules::depth_pipeline`] takes in
    /// [`MeshModules::vertex`]'s place: the same transform off stream 0 of the
    /// vertex pool and no attribute region at all. Unused on the mesh-shader
    /// path, where the geometry stage is `mesh_cluster.slang`'s either way.
    depth_vertex: &'static str,
    /// `depthClearVertexMain`, which [`MeshModules::depth_clear_pipeline`]
    /// builds the tile clear from: three corners off `SV_VertexID` and no input
    /// at all, so it resets one tile of the atlas without reading a vertex.
    ///
    /// **The same stage on every path**, unlike the two above: a device with a
    /// mesh stage still has a vertex stage, and a clear that produced no
    /// geometry is a primitive, not a cluster.
    depth_clear_vertex: &'static str,
    fragment: &'static str,
    /// `depthMaskedFragmentMain`, which [`MeshModules::depth_masked_pipeline`]
    /// puts *behind* [`MeshModules::vertex`] — the alpha mask and no target at
    /// all.
    ///
    /// **The same stage on both paths**, unlike the two vertex entry points
    /// above: it reads `mesh.slang`'s own `VertexOutput`, which is what
    /// `vertexMain` writes on the raster path and what `mesh_cluster.slang`'s
    /// mesh stage writes on the mesh one. So the cutout is one comparison in one
    /// place rather than one per geometry path.
    depth_masked_fragment: &'static str,
    /// `rsmFragmentMain`, which [`MeshModules::rsm_pipeline`] takes in
    /// [`MeshModules::fragment`]'s place: the same geometry stage, three targets
    /// describing the surface rather than shading it.
    ///
    /// **The reason the shaded stage above is looked up by name.** A module with
    /// two fragment entry points has no unambiguous one, which is what `entry`
    /// answers `None` for.
    rsm_fragment: &'static str,
    /// `mesh_cluster.slang`'s, on the mesh-shader path alone.
    cluster: Option<ClusterStages>,
}

/// The geometry half of a mesh-shader pipeline: `mesh_cluster.slang`'s module
/// and the stages taken out of it.
struct ClusterStages {
    /// The module the mesh stage is built from, and the one the task stage is,
    /// which are **two modules rather than one**.
    ///
    /// `mesh_cluster.slang` compiles to a combined module carrying every entry
    /// point and to one module per stage, and these are the per-stage ones. A
    /// module holding a task entry point and its mesh partner carries two
    /// `TaskPayloadWorkgroupEXT` variables — the task writes one, the mesh stage
    /// reads the other — and an NVIDIA driver then delivers a payload of zeroes,
    /// which draws cluster 0 of instance slot 0 of every bucket and nothing
    /// else. See `crcbl_shaders::EntryPoint`.
    mesh_module: ShaderModuleHandle,
    /// The task stage's own module, on the same terms. [`None`] exactly when
    /// [`task`](Self::task) is.
    task_module: Option<ShaderModuleHandle>,
    /// Which of the module's two mesh entry points this path builds — the
    /// amplified one where the device has a task stage to feed it.
    mesh: &'static str,
    /// §3.5's per-cluster cull, where the device has the stage to run it in.
    /// [`None`] is not a degradation: `meshMain` draws the same picture out of
    /// the same clusters, having rejected none of them, which is what a device
    /// with [`Features::MESH_SHADER`](crcbl_hal::Features::MESH_SHADER) and no
    /// [`Features::TASK_SHADER`](crcbl_hal::Features::TASK_SHADER) gets.
    task: Option<&'static str>,
}

impl MeshModules {
    /// **Three targets, one fragment stage.** `mesh.slang`'s `FragmentOutput`
    /// writes the shaded colour, then topic 47's
    /// reflectivity channel, then topic 43 §9's motion
    /// vector — and both pipeline shapes name that same entry point, so each
    /// target is one more element of this array and not a second pipeline, a
    /// second entry point or a new interpolant. The refusal the AO section
    /// records was about the depth prepass, which has no fragment stage and no
    /// colour target at all; it does not reach this array.
    ///
    /// Element order is `SV_Target` order, and each format is the one the
    /// matching `TransientImageDesc` creates: a pipeline built for a format the
    /// attachment is not in is a validation error on WebGPU and a silent
    /// reinterpretation elsewhere.
    pub(super) const COLOR_TARGETS: [ColorTargetState; 3] = [
        ColorTargetState::opaque(Format::Rgba16Float),
        ColorTargetState::opaque(Format::Rgba8Unorm),
        ColorTargetState::opaque(MOTION_FORMAT),
    ];

    /// **Three targets again, and a different three.** `mesh.slang`'s
    /// `RsmOutput` writes the surface's diffuse albedo, its world normal encoded
    /// `n * 0.5 + 0.5`, and its world position with a coverage flag in `w` —
    /// which is what the irradiance probes' gather needs of a
    /// texel and nothing more.
    ///
    /// Element order is `SV_Target` order and each format is the one the
    /// matching description in [`crate::rsm`] creates: a pipeline built for a
    /// format the attachment is not in is a validation error on WebGPU and a
    /// silent reinterpretation elsewhere. `the_targets_carry_the_formats_the_shader_writes`
    /// in that module is the other half of the pair.
    pub(super) const RSM_TARGETS: [ColorTargetState; 3] = [
        ColorTargetState::opaque(Format::Rgba16Float),
        ColorTargetState::opaque(Format::Rgba8Unorm),
        ColorTargetState::opaque(Format::Rgba32Float),
    ];

    /// Invocations per mesh workgroup, which is `mesh_cluster.slang`'s
    /// `[numthreads(THREADS, 1, 1)]` — and `THREADS` is
    /// `MAX_CLUSTER_VERTICES`, one lane per vertex a cluster can hold.
    ///
    /// Taken from the crate that owns the shader source rather than written
    /// out, as
    /// [`MeshPipelineDesc::mesh_workgroup_size`](crcbl_hal::MeshPipelineDesc::mesh_workgroup_size)
    /// requires: only Metal reads this field, so a literal that disagreed with
    /// the shader would launch the wrong number of threads on one backend and
    /// nowhere else.
    pub(super) const MESH_WORKGROUP_SIZE: [u32; 3] =
        [crcbl_shaders::meshlet::MAX_CLUSTER_VERTICES as u32, 1, 1];

    /// Invocations per task workgroup: `taskMain` is
    /// `[numthreads(TASK_LANES, 1, 1)]`, one lane per (cluster, instance slot)
    /// pair of its chunk. Taken from the crate that owns the shader, on
    /// [`MESH_WORKGROUP_SIZE`](Self::MESH_WORKGROUP_SIZE)'s terms.
    pub(super) const TASK_WORKGROUP_SIZE: [u32; 3] = [crcbl_shaders::meshlet::TASK_LANES, 1, 1];

    /// The two cull modes a sided shape is built with, in
    /// [`SidedPipelines`]' order: [`single`](SidedPipelines::single) culls
    /// back faces, [`double`](SidedPipelines::double) culls nothing.
    pub(super) const SIDES: [CullMode; 2] = [CullMode::Back, CullMode::None];

    /// Loads whichever modules `emit` needs and resolves their entry points.
    ///
    /// # Errors
    ///
    /// [`HalError::ShaderCompilation`] if the committed manifest names no such
    /// entry point, and [`HalError`] from either module. A failure after the
    /// first module was created releases it rather than leaking it.
    pub(super) fn new(
        device: &dyn Device,
        emit: EmitTail,
        culls_clusters: bool,
    ) -> Result<Self, HalError> {
        // Entry points resolved before the module exists: a manifest that
        // disagreed with the SPIR-V would otherwise fail inside the descriptor
        // literal, with the module already created and nothing holding it.
        //
        // **The vertex stage is named rather than looked up by stage**, for
        // `mesh_cluster.slang`'s reason below: since the depth-only stage landed
        // this module has two vertex entry points, and a stage lookup answers
        // `None` for two matches. Which of the two a pipeline names is the whole
        // of what the split-stream vertex pool bought.
        let vertex = named_entry(&MESH, "vertexMain", Stage::Vertex)?;
        let depth_vertex = named_entry(&MESH, "depthVertexMain", Stage::Vertex)?;
        let depth_clear_vertex = named_entry(&MESH, "depthClearVertexMain", Stage::Vertex)?;
        // **Named rather than looked up by stage, on the vertex entry points'
        // terms exactly.** Since the irradiance probes' updater
        // landed, this module has *two* fragment entry points — the shaded one
        // and `rsmFragmentMain` — and `entry` answers `None` for two matches, so
        // a stage lookup here refuses the build outright with "exposes no
        // unambiguous Fragment entry point".
        let fragment = named_entry(&MESH, "fragmentMain", Stage::Fragment)?;
        let depth_masked_fragment = named_entry(&MESH, "depthMaskedFragmentMain", Stage::Fragment)?;
        let rsm_fragment = named_entry(&MESH, "rsmFragmentMain", Stage::Fragment)?;
        // **Named rather than looked up by stage**, because the module has two
        // mesh entry points and a stage lookup would refuse an ambiguous one —
        // see `named_entry`. Which of the two this names is the whole of the
        // amplification decision.
        let cluster_stages = emit
            .is_mesh()
            .then(|| {
                let mesh = named_entry(
                    &MESH_CLUSTER,
                    if culls_clusters {
                        "amplifiedMeshMain"
                    } else {
                        "meshMain"
                    },
                    Stage::Mesh,
                )?;
                let task = culls_clusters
                    .then(|| named_entry(&MESH_CLUSTER, "taskMain", Stage::Task))
                    .transpose()?;
                Ok::<_, HalError>((mesh, task))
            })
            .transpose()?;

        let mesh = device.create_shader_module(&ShaderModuleDesc {
            label: Some("mesh.slang"),
            spirv: MESH.spirv(),
            wgsl: MESH.wgsl(),
            msl: MESH.msl(),
            // **Both containers, and still one module.** A DXIL container holds
            // exactly one entry point, so this is a list where its three
            // neighbours are single artifacts; the backend that consumes it
            // picks the container named by the stage it is building. Nothing
            // here branches on a backend, and the three that ignore DXIL see
            // the same module they always did.
            dxil: &MESH.dxil_containers(),
        })?;
        let cluster = match cluster_stages {
            None => None,
            Some((cluster_mesh, task)) => {
                // **The mesh stage's module is `mesh_cluster.slang`; the
                // fragment stage's is still `mesh.slang`'s.** A pipeline takes a
                // module per stage, so the shading — Lambert, the GGX lobe, the
                // material row, the page sample — is the same code both paths
                // run rather than a copy that agrees today.
                // `mesh_cluster.slang`'s header carries the argument, and its
                // `VertexOutput` is what the two agree through.
                // **One module per stage, each carrying that stage's own
                // SPIR-V.** Only the SPIR-V differs between them: MSL is one
                // artifact per source whatever the stage, and a DXIL container
                // is already per entry point, so both are handed over unchanged
                // and the backends that read them see what they always did.
                let stage_module = |entry_point: &str| {
                    device.create_shader_module(&ShaderModuleDesc {
                        label: Some("mesh_cluster.slang"),
                        // The combined module where this stage has none of its
                        // own, which is every stage of every other shader.
                        spirv: MESH_CLUSTER
                            .spirv_for(entry_point)
                            .unwrap_or_else(|| MESH_CLUSTER.spirv()),
                        // `None`, and it is the whole reason this is a second
                        // file: WGSL cannot express a mesh stage at all.
                        wgsl: MESH_CLUSTER.wgsl(),
                        msl: MESH_CLUSTER.msl(),
                        dxil: &MESH_CLUSTER.dxil_containers(),
                    })
                };
                let mesh_module = match stage_module(cluster_mesh) {
                    Ok(module) => module,
                    Err(error) => {
                        device.destroy_shader_module(mesh);
                        return Err(error);
                    }
                };
                let task_module = match task.map(stage_module).transpose() {
                    Ok(module) => module,
                    Err(error) => {
                        device.destroy_shader_module(mesh);
                        device.destroy_shader_module(mesh_module);
                        return Err(error);
                    }
                };
                Some(ClusterStages {
                    mesh_module,
                    task_module,
                    mesh: cluster_mesh,
                    task,
                })
            }
        };
        Ok(Self {
            mesh,
            vertex,
            depth_vertex,
            depth_clear_vertex,
            fragment,
            depth_masked_fragment,
            rsm_fragment,
            cluster,
        })
    }

    /// The rasteriser state every pipeline shape here shares, because the only
    /// things that differ between them are which stage produces the geometry and
    /// which side of it survives.
    ///
    /// [`CullMode::Back`] is what a single-sided bucket asks for, and it has
    /// been on from the first mesh. The cube's winding is asserted by
    /// `crcbl-shaders`' own tests, so a face that vanished would be a *test*
    /// failure rather than a debugging session — and a mesh drawn without
    /// culling would let a winding mistake survive into P7's geometry pool. The
    /// mesh stage emits its corner triples in the index buffer's own order, so
    /// the winding it produces is the same one.
    ///
    /// [`CullMode::None`] is what a double-sided bucket asks for — glTF 2.0
    /// §3.9.6's first half — and the twin built with it is the only way a back
    /// face reaches `mesh.slang` at all. See [`SidedPipelines`].
    pub(super) fn primitive(polygon_mode: PolygonMode, cull_mode: CullMode) -> PrimitiveState {
        PrimitiveState {
            cull_mode,
            polygon_mode,
            ..PrimitiveState::default()
        }
    }

    /// What a pipeline built with `cull` adds to its label, so a capture and
    /// `crcbl_hal::null`'s recorder tell a [`SidedPipelines::double`] twin from
    /// the [`SidedPipelines::single`] it was built beside.
    ///
    /// Empty for the culling modes, because those pipelines' labels are the ones
    /// every existing capture and every test lookup already names.
    pub(super) fn side_label(cull: CullMode) -> &'static str {
        match cull {
            CullMode::None => " double-sided",
            CullMode::Front | CullMode::Back => "",
        }
    }

    /// The depth test, and the seam's default is already reversed-Z:
    /// `Greater` against `D32Float`, writes on. The clear value that agrees with
    /// it comes from the graph (`PassBuilder::clear_depth`), and the projection
    /// matrix that agrees with **both** comes from [`crate::camera`].
    pub(super) fn depth_stencil() -> Option<DepthStencilState> {
        Some(DepthStencilState::default())
    }

    /// The colour pass's depth state, which is not the same shape as
    /// [`MeshModules::depth_stencil`] because the depth prepass has already
    /// drawn this geometry.
    ///
    /// **Filled: [`DepthStencilState::equal_depth_read_only`], so the shading is
    /// paid for once per pixel.** The prepass runs the same draws through
    /// `depthVertexMain` — or, on the mesh path, through the very same geometry
    /// stage — so the depth already in the attachment is this pass's own answer,
    /// and a `GreaterOrEqual` test with writes off keeps exactly the fragments
    /// that would have won the write. What it removes is the clustered-forward
    /// shading of every fragment a nearer one goes on to cover.
    ///
    /// **Lines: the writing default, because a wireframe is not the geometry the
    /// prepass drew.** [`PolygonMode::Line`] rasterises the triangle's edges,
    /// and an edge pixel's depth is interpolated along the line rather than
    /// across the face, so testing it for equality against a filled prepass
    /// rejects most of the wireframe. That frame keeps the pass shape this pass
    /// had before the prepass existed — see the colour pass's depth attachment,
    /// which branches on the same condition.
    pub(super) fn color_depth_stencil(polygon_mode: PolygonMode) -> Option<DepthStencilState> {
        match polygon_mode {
            PolygonMode::Fill => Some(DepthStencilState::equal_depth_read_only(Format::D32Float)),
            _ => Self::depth_stencil(),
        }
    }

    /// The colour pass's pipeline, filled or wireframe, culling back faces or
    /// nothing.
    ///
    /// `label` names the caller — `"forward"` for the frame's own, `"wireframe"`
    /// for [`ForwardRenderer::set_wireframe`]'s — and [`MeshModules::side_label`]
    /// names the side, so a capture tells all four apart.
    pub(super) fn color_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
        polygon_mode: PolygonMode,
        cull: CullMode,
        label: &str,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let primitive = Self::primitive(polygon_mode, cull);
        let depth_stencil = Self::color_depth_stencil(polygon_mode);
        let side = Self::side_label(cull);
        let fragment = Some(ShaderEntry {
            module: self.mesh,
            entry_point: self.fragment,
        });
        match self.cluster.as_ref() {
            Some(cluster) => device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some(&format!("{label}{side} mesh cluster")),
                layout,
                task: cluster
                    .task
                    .zip(cluster.task_module)
                    .map(|(entry_point, module)| ShaderEntry {
                        module,
                        entry_point,
                    }),
                task_workgroup_size: Self::TASK_WORKGROUP_SIZE,
                mesh: ShaderEntry {
                    module: cluster.mesh_module,
                    entry_point: cluster.mesh,
                },
                mesh_workgroup_size: Self::MESH_WORKGROUP_SIZE,
                fragment,
                primitive,
                depth_stencil,
                multisample: MultisampleState::default(),
                color_targets: &Self::COLOR_TARGETS,
            }),
            None => device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(&format!("{label}{side} mesh")),
                layout,
                vertex: ShaderEntry {
                    module: self.mesh,
                    entry_point: self.vertex,
                },
                fragment,
                primitive,
                depth_stencil,
                multisample: MultisampleState::default(),
                color_targets: &Self::COLOR_TARGETS,
            }),
        }
    }

    /// The depth-only twin of [`MeshModules::color_pipeline`], built out of the
    /// same modules and the same layout: no fragment stage, no colour target,
    /// and a vertex stage that fetches stream 0 of the vertex pool alone.
    ///
    /// **The transform is identical and the fetch is not, which is the point.**
    /// Topic 18 asks for a shadow pass "identical on every `GeometryPath` —
    /// depth pass plus whatever emit tail the device selected", and what makes
    /// that work is a frame block whose `view_proj` is the cascade's matrix
    /// rather than a second transform path: a cascade that disagreed with the
    /// colour pass about where a vertex is would produce shadows that do not
    /// line up with their casters, which is indistinguishable from a bias
    /// problem. `depthVertexMain` is that same clip position written the same
    /// way, with everything the discarded varyings needed — the attribute
    /// region and the previous frame's position — left unread;
    /// topic 43 §2 split the pool for exactly this
    /// pass, and this is where it is spent.
    ///
    /// **The mesh-shader path still runs the colour pipeline's geometry
    /// stage.** `mesh_cluster.slang` emits one `VertexOutput`, so a depth-only
    /// mesh stage is a second entry point in that module and its own rung; a
    /// device with a mesh stage goes on reading whole vertices here.
    ///
    /// Always [`PolygonMode::Fill`]: it fills the shadow atlas and the depth
    /// prepass, and depth drawn as lines is depth with holes in it — which the
    /// occlusion pair would read as geometry that is not there.
    pub(super) fn depth_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
        cull: CullMode,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let primitive = Self::primitive(PolygonMode::Fill, cull);
        let side = Self::side_label(cull);
        match self.cluster.as_ref() {
            Some(cluster) => device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some(&format!("shadow cascade{side} mesh cluster")),
                layout,
                task: cluster
                    .task
                    .zip(cluster.task_module)
                    .map(|(entry_point, module)| ShaderEntry {
                        module,
                        entry_point,
                    }),
                task_workgroup_size: Self::TASK_WORKGROUP_SIZE,
                mesh: ShaderEntry {
                    module: cluster.mesh_module,
                    entry_point: cluster.mesh,
                },
                mesh_workgroup_size: Self::MESH_WORKGROUP_SIZE,
                fragment: None,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &[],
            }),
            None => device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(&format!("shadow cascade{side}")),
                layout,
                vertex: ShaderEntry {
                    module: self.mesh,
                    entry_point: self.depth_vertex,
                },
                fragment: None,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &[],
            }),
        }
    }

    /// [`MeshModules::depth_pipeline`] with an alpha mask in it: the same depth
    /// state and the same absent colour targets, `depthMaskedFragmentMain`
    /// behind the geometry stage, and [`MeshModules::vertex`] in
    /// [`MeshModules::depth_vertex`]'s place.
    ///
    /// Topic 43 §3's cutout, in the two passes that
    /// write depth without shading. A masked instance drawn through the pipeline
    /// above writes its full silhouette: it occludes itself through the hole it
    /// can see through, and it casts the shadow of a leaf that has none.
    ///
    /// **The vertex stage is the colour pass's, and it has to be.** A cutout
    /// needs the UV, which lives in the attribute region `depthVertexMain`
    /// exists not to read — so this stage reads a whole vertex, exactly as
    /// [`MeshModules::rsm_pipeline`] does beside it and for the same reason.
    /// What that buys is one fragment entry point for both geometry paths: the
    /// mesh path already emits `mesh.slang`'s `VertexOutput`, so the mask is
    /// compared in one place rather than once per path.
    ///
    /// **Which draws are recorded with it is the bucket's own material mode**,
    /// not the frame's — see [`ForwardRenderer::depth_partitions`]. A scene that
    /// masks nothing has no bucket in this partition, records through the
    /// pipeline above with no fragment stage anywhere, and is never compiled
    /// this pipeline at all; a scene that masks one mesh pays the fragment stage
    /// for that mesh's draws alone.
    pub(super) fn depth_masked_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
        cull: CullMode,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let primitive = Self::primitive(PolygonMode::Fill, cull);
        let side = Self::side_label(cull);
        let fragment = Some(ShaderEntry {
            module: self.mesh,
            entry_point: self.depth_masked_fragment,
        });
        match self.cluster.as_ref() {
            Some(cluster) => device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some(&format!("shadow cascade masked{side} mesh cluster")),
                layout,
                task: cluster
                    .task
                    .zip(cluster.task_module)
                    .map(|(entry_point, module)| ShaderEntry {
                        module,
                        entry_point,
                    }),
                task_workgroup_size: Self::TASK_WORKGROUP_SIZE,
                mesh: ShaderEntry {
                    module: cluster.mesh_module,
                    entry_point: cluster.mesh,
                },
                mesh_workgroup_size: Self::MESH_WORKGROUP_SIZE,
                fragment,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &[],
            }),
            None => device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(&format!("shadow cascade masked{side}")),
                layout,
                vertex: ShaderEntry {
                    module: self.mesh,
                    entry_point: self.vertex,
                },
                fragment,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &[],
            }),
        }
    }

    /// The reflective shadow map's pipeline: the colour pipeline's geometry
    /// stage, `rsmFragmentMain` in the shaded stage's place, and
    /// [`MeshModules::RSM_TARGETS`] in [`MeshModules::COLOR_TARGETS`]'s.
    ///
    /// The irradiance probes' updater draws the sun's near
    /// cascade a second time through this — see [`crate::rsm`], which owns the
    /// attachments, and `ForwardRenderer::add_shadow_pass`, which records the
    /// pass out of that cascade's own bind group and its own already-generated
    /// draws.
    ///
    /// **[`MeshModules::vertex`] and not [`MeshModules::depth_vertex`]**, unlike
    /// the cascade this rides beside: a fragment stage that writes a world
    /// position, a normal and an albedo needs the varyings `depthVertexMain`
    /// exists to leave unread. On the mesh path it is the very same geometry
    /// stage the colour pass runs, for the reason `depth_pipeline` gives.
    ///
    /// **Its own depth, written**, rather than the colour pass's read-only
    /// equality test: nothing has drawn this view's depth before it, and the
    /// pass is what decides which surface a texel of the map holds.
    pub(super) fn rsm_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
        cull: CullMode,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        let primitive = Self::primitive(PolygonMode::Fill, cull);
        let side = Self::side_label(cull);
        let fragment = Some(ShaderEntry {
            module: self.mesh,
            entry_point: self.rsm_fragment,
        });
        match self.cluster.as_ref() {
            Some(cluster) => device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some(&format!("rsm{side} mesh cluster")),
                layout,
                task: cluster
                    .task
                    .zip(cluster.task_module)
                    .map(|(entry_point, module)| ShaderEntry {
                        module,
                        entry_point,
                    }),
                task_workgroup_size: Self::TASK_WORKGROUP_SIZE,
                mesh: ShaderEntry {
                    module: cluster.mesh_module,
                    entry_point: cluster.mesh,
                },
                mesh_workgroup_size: Self::MESH_WORKGROUP_SIZE,
                fragment,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &Self::RSM_TARGETS,
            }),
            None => device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(&format!("rsm{side}")),
                layout,
                vertex: ShaderEntry {
                    module: self.mesh,
                    entry_point: self.vertex,
                },
                fragment,
                primitive,
                depth_stencil: Self::depth_stencil(),
                multisample: MultisampleState::default(),
                color_targets: &Self::RSM_TARGETS,
            }),
        }
    }

    /// The pipeline that resets one tile of the shadow atlas, so a pass can keep
    /// some tiles and redraw others.
    ///
    /// Topic 45's cadence rung needs a tile cleared on its own,
    /// and the attachment's [`LoadOp`] cannot do it — a clear there covers the
    /// whole image, and the region-bounded forms are not portable. This is the
    /// portable statement of the same thing: `mesh.slang`'s
    /// `depthClearVertexMain` covers the viewport the shadow pass has already
    /// set over the tile, and the depth state below writes
    /// [`depth::CLEAR`](crcbl_hal::depth) over whatever was there.
    ///
    /// **[`CompareOp::Always`] and writes on**, which is the pair that makes it a
    /// clear rather than a draw: the tile holds the previous frame's depths, and
    /// under the engine's [`CompareOp::Greater`] a clear value of zero would
    /// fail against every one of them and leave the tile exactly as it was.
    ///
    /// **[`CullMode::None`]**, unlike [`MeshModules::primitive`]: the triangle
    /// is generated from `SV_VertexID` rather than wound by an artist, so a
    /// culling rule meant for scene geometry would decide whether the clear
    /// happens at all.
    ///
    /// **A vertex pipeline on every path**, including the mesh-shader one: a
    /// device with a mesh stage still has a vertex stage, and the clear has no
    /// clusters to descend.
    pub(super) fn depth_clear_pipeline(
        &self,
        device: &dyn Device,
        layout: PipelineLayoutHandle,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("shadow tile clear"),
            // The mesh layout, so binding this pipeline in the middle of the
            // shadow pass does not disturb the bind group the draws around it
            // are recorded with. The stage reads none of it.
            layout,
            vertex: ShaderEntry {
                module: self.mesh,
                entry_point: self.depth_clear_vertex,
            },
            fragment: None,
            primitive: PrimitiveState {
                cull_mode: CullMode::None,
                polygon_mode: PolygonMode::Fill,
                ..PrimitiveState::default()
            },
            depth_stencil: Some(DepthStencilState {
                depth_compare: CompareOp::Always,
                ..DepthStencilState::default()
            }),
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
    }

    /// Releases every module. The pipelines built from them stay valid.
    pub(super) fn destroy(self, device: &dyn Device) {
        device.destroy_shader_module(self.mesh);
        if let Some(cluster) = self.cluster {
            device.destroy_shader_module(cluster.mesh_module);
            if let Some(task) = cluster.task_module {
                device.destroy_shader_module(task);
            }
        }
    }
}

/// The entry point for `stage`, or an error naming the shader.
///
/// Unreachable in practice — `crcbl-shaders`' own tests assert both modules
/// expose both stages — but the alternative is an `expect` in engine code.
pub(super) fn entry(
    shader: &crcbl_shaders::Shader,
    stage: Stage,
) -> Result<&'static str, HalError> {
    shader.entry_point(stage).ok_or_else(|| {
        HalError::ShaderCompilation(format!(
            "{}.slang exposes no unambiguous {stage:?} entry point; the committed SPIR-V and its \
             manifest disagree, which crates/crcbl-shaders/tools/compile-shaders.sh would fix",
            shader.name()
        ))
    })
}

/// The entry point called `name`, checked to be `stage`'s.
///
/// [`entry`] cannot serve `mesh_cluster.slang`: it has **two** mesh entry
/// points — one behind the amplification stage and one without it — and a
/// lookup by stage answers `None` for two matches rather than picking one, for
/// the good reason that picking one would draw the wrong geometry.
///
/// The stage is still checked rather than taken on trust: a name that resolved
/// to the wrong stage would be a pipeline built with an amplification stage in
/// its mesh slot, and the failure would arrive as a driver error rather than as
/// this sentence.
pub fn named_entry(
    shader: &crcbl_shaders::Shader,
    name: &'static str,
    stage: Stage,
) -> Result<&'static str, HalError> {
    let found = shader
        .entry_points()
        .iter()
        .find(|entry| entry.name() == name && entry.stage() == stage);
    found.map(crcbl_shaders::EntryPoint::name).ok_or_else(|| {
        HalError::ShaderCompilation(format!(
            "{}.slang exposes no {stage:?} entry point called `{name}`; the committed SPIR-V and \
             its manifest disagree, which crates/crcbl-shaders/tools/compile-shaders.sh would fix",
            shader.name()
        ))
    })
}

/// The mesh pass's pipeline layout and every pipeline it binds.
pub(super) struct MeshPipelines {
    pub(super) mesh_pipeline_layout: PipelineLayoutHandle,
    pub(super) mesh_pipeline: SidedPipelines,
    pub(super) shadow_pipeline: SidedPipelines,
    pub(super) depth_masked_pipeline: Option<SidedPipelines>,
    pub(super) shadow_clear_pipeline: GraphicsPipelineHandle,
    pub(super) rsm_pipeline: Option<SidedPipelines>,
}

/// The tonemap pass's layout, pipeline and sampler.
pub(super) struct Tonemap {
    pub(super) layout: BindGroupLayoutHandle,
    pub(super) pipeline_layout: PipelineLayoutHandle,
    pub(super) pipeline: GraphicsPipelineHandle,
    pub(super) sampler: SamplerHandle,
}
