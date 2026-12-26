//! Mesh and amplification pipelines, dispatched directly and indirectly.

use super::*;

/// Everything the mesh probes below share: `mesh_shader.slang`'s geometry,
/// the root signature and bind group that reach it, and the one module all
/// four entry points come out of.
///
/// The same shape [`IndexedTriangle`] has, and for the same reason — what
/// the tests vary is the *dispatch* and nothing else, so a picture is
/// evidence about which call produced it. The attachment, readback and
/// pipeline are per-frame rather than shared: see [`Self::frame`].
///
/// # The bind group is `ShaderStages::ALL`, not `MESH`
///
/// `mesh_shader.slang` declares its geometry buffer mesh-visible, and this
/// backend reports no
/// [`Features::MESH_SHADER`](crcbl_hal::Features::MESH_SHADER) yet — so
/// [`ShaderStages::check_supported`](crcbl_hal::ShaderStages::check_supported)
/// refuses a layout naming that bit, and rightly. `ALL` is
/// `D3D12_SHADER_VISIBILITY_ALL`, which does reach the amplification and
/// mesh stages; the slice that reports the flag is what lets this say `MESH`
/// and get `D3D12_SHADER_VISIBILITY_MESH` instead.
///
/// [`IndexedTriangle`]: super::raster::IndexedTriangle
struct MeshProbe {
    vertices: BufferHandle,
    set_layout: BindGroupLayoutHandle,
    pipeline_layout: PipelineLayoutHandle,
    group: BindGroupHandle,
    module: ShaderModuleHandle,
}

impl MeshProbe {
    /// `writes` is the **writable** storage buffers this probe's set binds
    /// after the geometry, at bindings 1 and up in the order given.
    ///
    /// Every probe whose shaders write nothing passes `&[]`, which builds
    /// the one-binding layout and bind group this type has always built —
    /// the same root signature, the same descriptor table, the same
    /// registers. Only
    /// [`storage_writes_from_the_amplification_stage_do_not_remove_the_device`]
    /// passes anything, because its amplification stage is the first here
    /// that writes.
    fn new(device: &Dx12Device, writes: &[BufferHandle]) -> Self {
        use crcbl_shaders::{MESH_SHADER, mesh_shader};

        let geometry = mesh_shader::vertex_bytes();
        let vertices = device
            .create_buffer(&BufferDesc {
                label: Some("mesh_shader vertices"),
                size: geometry.len() as u64,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a vertex storage buffer");
        device
            .write_buffer(vertices, 0, &geometry)
            .expect("an upload-heap buffer is host-visible");

        // The geometry, then one writable binding per buffer the caller
        // named. `task_write_probe.slang` declares its two at bindings 1
        // and 2, which is what puts them on the registers this layout
        // assigns: a register is the binding number, so the geometry is
        // `t0` and these are `u1` and `u2`.
        let mut layout_entries = vec![BindGroupLayoutEntry {
            binding: 0,
            // See the doc comment on why this is not `MESH`.
            visibility: ShaderStages::ALL,
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: crcbl_shaders::mesh_shader::VERTEX_STRIDE as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        }];
        layout_entries.extend((0..writes.len()).map(|index| BindGroupLayoutEntry {
            binding: 1 + index as u32,
            visibility: ShaderStages::ALL,
            kind: BindingKind::StorageBuffer {
                read_only: false,
                dynamic: false,
                stride: size_of::<u32>() as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        }));
        let set_layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("mesh_shader geometry"),
                entries: &layout_entries,
            })
            .expect("a read-only storage buffer and the caller's writable ones");
        let pipeline_layout = device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("mesh_shader"),
                bind_group_layouts: &[set_layout],
                push_constants: None,
            })
            .expect("a root signature with one descriptor table");
        let mut bound = vec![BindGroupEntry {
            binding: 0,
            array_index: 0,
            resource: BindingResource::whole_buffer(vertices),
        }];
        bound.extend(
            writes
                .iter()
                .enumerate()
                .map(|(index, buffer)| BindGroupEntry {
                    binding: 1 + index as u32,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(*buffer),
                }),
        );
        let group = device
            .create_bind_group(&BindGroupDesc {
                label: Some("mesh_shader geometry"),
                layout: set_layout,
                entries: &bound,
                variable_count: None,
            })
            .expect("a bind group over the vertex buffer and the caller's writable ones");

        // One module for all four entry points, as everywhere else in this
        // backend. `mesh_shader.slang` declares no WGSL target, so the
        // descriptor carries DXIL alone.
        let module = device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("mesh_shader.slang"),
                dxil: &MESH_SHADER.dxil_containers(),
                ..ShaderModuleDesc::default()
            })
            .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));

        Self {
            vertices,
            set_layout,
            pipeline_layout,
            group,
            module,
        }
    }

    /// One stage of a pipeline, named in this probe's own module.
    fn entry(&self, entry_point: &'static str) -> ShaderEntry<'static> {
        ShaderEntry {
            module: self.module,
            entry_point,
        }
    }

    /// Draws one frame through a mesh pipeline over `entry` — with `task` as
    /// its amplification stage when there is one — and reads it back.
    ///
    /// `dispatch` is the *only* thing a caller varies. It is recorded with the
    /// pipeline and the bind group already bound, inside the render pass, where
    /// [`a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible`]
    /// records a direct `DispatchMesh` and
    /// [`an_indirect_mesh_dispatch_of_the_same_extents_draws_the_same_triangle`]
    /// records an `ExecuteIndirect` of the same three extents.
    ///
    /// `task` is a whole [`ShaderEntry`] rather than an entry-point name
    /// because the amplification stage is the one stage a caller here may
    /// take from a *different* module: D3D12 resolves each stage's DXIL
    /// container on its own, and
    /// [`a_zero_group_dispatch_mesh_does_not_remove_the_device`] uses that to
    /// pair `zero_dispatch_probe.slang`'s stage with this module's mesh and
    /// fragment containers unchanged. [`Self::entry`] spells the ordinary
    /// case.
    ///
    /// `depth` adds a [`DepthProbe`]'s attachment *beside* the colour
    /// target — the pipeline gains a
    /// [`crcbl_hal::DepthStencilState`], the pass gains the attachment, and
    /// the frame gains its barriers and its copy. Every caller but
    /// [`a_mesh_pipeline_with_a_fragment_stage_and_a_depth_attachment_draws_both`]
    /// passes `None` and gets the colour-only frame it always got.
    ///
    /// A parameter here rather than a third method, unlike
    /// [`Self::depth_frame`]: adding depth to a colour frame is purely
    /// *additive*, where removing the colour target changes the pipeline,
    /// the pass, both barriers and the copy at once. The depth texels come
    /// back through the caller's own [`DepthProbe::read`], so the return
    /// type is the colour readback either way.
    ///
    /// `statistics` counts the pass into a statistics query, which the
    /// caller reads once this returns: the frame has been waited for by
    /// then.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one thing a caller varies; a struct of them would be built \
                  field by field at every call"
    )]
    fn frame(
        &self,
        device: &Dx12Device,
        label: &'static str,
        task: Option<ShaderEntry<'static>>,
        entry: &'static str,
        depth: Option<&DepthProbe>,
        statistics: Option<crcbl_hal::PassStatisticsWrites>,
        dispatch: impl FnOnce(&mut dyn CommandEncoder),
    ) -> Vec<u8> {
        // Off `self` and into locals, so the body below is the closure it was
        // and the encoder closure captures three `Copy` handles rather than
        // borrowing the probe.
        let Self {
            pipeline_layout,
            group,
            module,
            ..
        } = *self;
        let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
        // One frame: its own attachment and readback, so the two runs never
        // share an image whose state the second barrier would have to guess.
        let target = device
            .create_image(&image(
                Format::Rgba8Unorm,
                ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
                SQUARE,
            ))
            .expect("a colour target");
        let view = device
            .create_image_view(&whole(target, Format::Rgba8Unorm))
            .expect("a render target view");
        let readback = readback_buffer(device, SQUARE_BYTES);
        let pipeline = device
            .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
                label: Some(label),
                layout: pipeline_layout,
                task,
                // `mesh_shader.slang`'s own numbers. D3D12 reads them out
                // of the DXIL and ignores these; they are here because
                // Metal cannot.
                task_workgroup_size: [1, 1, 1],
                mesh: ShaderEntry {
                    module,
                    entry_point: entry,
                },
                mesh_workgroup_size: [3, 1, 1],
                fragment: Some(ShaderEntry {
                    module,
                    entry_point: "fragmentMain",
                }),
                // `topology` is ignored here — the mesh shader's own
                // `[outputtopology("triangle")]` decides it — and the
                // default's winding and cull mode are what the three
                // vertices were authored for.
                primitive: PrimitiveState::default(),
                // Reversed-Z, depth writes on, `GREATER` — the same state
                // `depth_frame` builds, so the two differ in the colour
                // target and not in how depth is tested.
                depth_stencil: depth.map(|_| crcbl_hal::DepthStencilState::default()),
                multisample: MultisampleState::default(),
                color_targets: &targets,
            })
            .unwrap_or_else(|error| panic!("stage=create_mesh_pipeline {label}: {error:?}"));

        // The pass descriptor is built here rather than through
        // [`clear_pass`], which has no depth attachment to offer. The colour
        // half is the same clear it always was.
        let colour = ColorAttachment {
            view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color(CLEAR),
        };
        let pass = RenderPassDesc {
            label: Some(label),
            color_attachments: core::slice::from_ref(&colour),
            depth_stencil_attachment: depth.map(DepthProbe::attachment),
            render_area: Rect2d::from_size(SQUARE.width, SQUARE.height),
            timestamp_writes: None,
            statistics_writes: statistics,
        };
        // The colour target's transition, and the depth attachment's beside
        // it when there is one — which is why `DepthProbe::acquire` hands a
        // barrier back rather than recording it.
        let mut acquire = vec![ImageBarrier::new(
            target,
            ImageSubresourceRange::all(Format::Rgba8Unorm),
            ResourceState::Undefined,
            ResourceState::ColorAttachment,
        )];
        acquire.extend(depth.map(DepthProbe::acquire));
        let mut release = vec![ImageBarrier::new(
            target,
            ImageSubresourceRange::all(Format::Rgba8Unorm),
            ResourceState::ColorAttachment,
            ResourceState::TransferSrc,
        )];
        release.extend(depth.map(DepthProbe::release));
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                images: &acquire,
                ..Barriers::default()
            });
            encoder.begin_render_pass(&pass);
            encoder.bind_graphics_pipeline(pipeline);
            encoder.bind_group(0, group, &[], pipeline_layout);
            dispatch(encoder);
            encoder.end_render_pass();
            encoder.pipeline_barrier(&Barriers {
                images: &release,
                ..Barriers::default()
            });
            encoder.copy_image_to_buffer(&BufferImageCopy {
                buffer: readback,
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image: target,
                image_subresource: ImageSubresourceLayers {
                    aspect: ImageAspect::COLOR,
                    mip: 0,
                    base_layer: 0,
                    layer_count: 1,
                },
                image_offset: Offset3d::default(),
                image_extent: SQUARE,
            });
            if let Some(depth) = depth {
                depth.resolve(encoder);
            }
        });

        // Between the submit and the `Map`, because `DXGI_ERROR_DEVICE_REMOVED`
        // is reported at the *next* call: a frame that took the device down
        // otherwise arrives as `ID3D12Resource::Map failed` and a code, where
        // `still_alive` names `GetDeviceRemovedReason` and DRED's breadcrumbs.
        still_alive(device, label);

        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("crcbl-dx12 mesh readback"),
                buffer: readback,
                offset: 0,
                size: SQUARE_BYTES as u64,
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let bytes = drain(device, request, SQUARE_BYTES);

        device.destroy_readback(request);
        device.destroy_graphics_pipeline(pipeline);
        device.destroy_buffer(readback);
        device.destroy_image_view(view);
        device.destroy_image(target);
        bytes
    }

    /// [`Self::frame`]'s **depth-only** twin: the same stages and the same
    /// bind group through a pipeline with `fragment: None` and no colour
    /// target, rasterising into a [`DepthProbe`] instead.
    ///
    /// A separate method rather than a flag on `frame`, because almost
    /// nothing survives the change: the pipeline, the pass, both barriers
    /// and the copy all differ, and the two would share a body that was a
    /// `match` on the flag. What they do share — the depth attachment, its
    /// readback and the three texels asserted on it — is in [`DepthProbe`]
    /// and [`assert_depth_triangle`], which is also what
    /// [`the_cluster_shaders_dag_descent_draws_the_cut_it_chose`] uses.
    ///
    /// Returns the attachment's texels, one `f32` each, in row order.
    ///
    /// [`the_cluster_shaders_dag_descent_draws_the_cut_it_chose`]: super::cluster::the_cluster_shaders_dag_descent_draws_the_cut_it_chose
    fn depth_frame(
        &self,
        device: &Dx12Device,
        label: &'static str,
        task: Option<ShaderEntry<'static>>,
        entry: &'static str,
        dispatch: impl FnOnce(&mut dyn CommandEncoder),
    ) -> Vec<f32> {
        let Self {
            pipeline_layout,
            group,
            module,
            ..
        } = *self;
        let depth = DepthProbe::new(device);
        let pipeline = device
            .create_mesh_pipeline(&crcbl_hal::MeshPipelineDesc {
                label: Some(label),
                layout: pipeline_layout,
                task,
                // `mesh_shader.slang`'s own numbers, as in `frame` — D3D12
                // reads them out of the DXIL and ignores these.
                task_workgroup_size: [1, 1, 1],
                mesh: ShaderEntry {
                    module,
                    entry_point: entry,
                },
                mesh_workgroup_size: [3, 1, 1],
                // The whole point of this method. `mesh_shader.slang`'s
                // `fragmentMain` exists and is deliberately not named: what
                // is under test is the pipeline D3D12 builds without one.
                fragment: None,
                primitive: PrimitiveState::default(),
                depth_stencil: Some(crcbl_hal::DepthStencilState::default()),
                multisample: MultisampleState::default(),
                color_targets: &[],
            })
            .unwrap_or_else(|error| panic!("stage=create_mesh_pipeline {label}: {error:?}"));

        let pass = depth.pass(label);
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                images: &[depth.acquire()],
                ..Barriers::default()
            });
            encoder.begin_render_pass(&pass);
            encoder.bind_graphics_pipeline(pipeline);
            encoder.bind_group(0, group, &[], pipeline_layout);
            dispatch(encoder);
            encoder.end_render_pass();
            encoder.pipeline_barrier(&Barriers {
                images: &[depth.release()],
                ..Barriers::default()
            });
            depth.resolve(encoder);
        });

        // Between the submit and the `Map`, for the reason [`Self::frame`]
        // gives: `DXGI_ERROR_DEVICE_REMOVED` is reported at the *next* call.
        still_alive(device, label);

        let depths = depth.read(device);
        device.destroy_graphics_pipeline(pipeline);
        depth.destroy(device);
        depths
    }

    fn destroy(self, device: &Dx12Device) {
        device.destroy_shader_module(self.module);
        device.destroy_bind_group(self.group);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group_layout(self.set_layout);
        device.destroy_buffer(self.vertices);
    }
}

/// **The mesh path, end to end: a packed subobject stream, `DispatchMesh`,
/// and a triangle read back — twice, so the amplification stage is a
/// difference rather than an assumption.**
///
/// This is what proves [`crate::stream`]'s arithmetic against a real
/// runtime. Every other check on it is arithmetic checked against
/// arithmetic; a subobject packed at the wrong offset still adds up, and
/// what disagrees is `CreatePipelineState` — which on this job runs with the
/// debug layer on, so a malformed stream arrives as a named message in the
/// info queue `open_device`'s `Validated` asserts is clean on drop, rather
/// than as a wrong picture.
///
/// # Why it is run twice
///
/// `taskMain` tints every colour by `(0, 1, 1, 1)`, so a frame drawn through
/// the amplification stage has the **red channel killed** and nothing else
/// changed. Drawing without it and with it and comparing the same texel is
/// what makes the `AS` subobject observable: a stream that dropped it, or
/// packed it where the runtime did not look, draws the identical picture the
/// mesh-only pipeline does — which is exactly the failure a single
/// "something was drawn" assertion cannot see. `crcbl-shaders`'
/// `mesh_shader.slang` says the same thing about its own payload.
///
/// # The pipeline is [`MeshProbe`]'s
///
/// Geometry, root signature, bind group and module all come from there, and
/// so does the frame; the line this test owns is the `draw_mesh_tasks` below.
/// That is what lets
/// [`an_indirect_mesh_dispatch_of_the_same_extents_draws_the_same_triangle`]
/// differ from it in one call and nothing else.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    // One workgroup: `meshMain` and `amplifiedMeshMain` are
    // `[numthreads(3, 1, 1)]`, one thread per vertex, and `taskMain`
    // is `[numthreads(1, 1, 1)]` and dispatches one mesh group.
    let dispatch = |encoder: &mut dyn CommandEncoder| encoder.draw_mesh_tasks(1, 1, 1);
    let plain = probe.frame(
        &device,
        "mesh_shader",
        None,
        "meshMain",
        None,
        None,
        dispatch,
    );
    let amplified = probe.frame(
        &device,
        "mesh_shader amplified",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        None,
        None,
        dispatch,
    );

    // The triangle is apex-*down* and covers the centre of the target; both
    // corners are outside it whichever way the rasteriser reads Y, which is
    // what makes this assertion independent of the winding question the
    // golden images settle elsewhere.
    for (what, bytes) in [("mesh only", &plain), ("amplified", &amplified)] {
        assert_eq!(texel(bytes, 0, 0), CLEAR_TEXEL, "{what}: top-left corner");
        assert_eq!(
            texel(bytes, SQUARE.width as usize - 1, SQUARE.height as usize - 1),
            CLEAR_TEXEL,
            "{what}: bottom-right corner"
        );
        assert_ne!(
            texel(bytes, 32, 32),
            CLEAR_TEXEL,
            "{what}: the mesh stage emitted nothing over the centre of the target"
        );
    }

    // **The amplification stage, as a difference.** `taskMain`'s tint is
    // exactly `(0, 1, 1, 1)`, so the red channel goes to zero and the other
    // three are multiplied by one — bit-identical inputs to the same
    // interpolation, so this is an equality rather than a tolerance.
    let centre = texel(&plain, 32, 32);
    let tinted = texel(&amplified, 32, 32);
    assert!(
        centre[0] > 0,
        "the mesh-only frame must have red to lose: {centre:?}"
    );
    assert_eq!(
        tinted,
        [0, centre[1], centre[2], centre[3]],
        "the amplification stage's payload did not reach the mesh stage: {centre:?} became \
         {tinted:?}"
    );

    probe.destroy(&device);
}

/// **A mesh pass counts its mesh and amplification stages** on a device
/// that reports `MeshShaderPipelineStatsSupported`, and reports them as
/// `None` on one that does not.
///
/// One query counts the whole pass, mesh draw included: D3D12 has no rule
/// like Vulkan's against counting the vertex stage beside a mesh draw, so
/// the vertex-pipeline counts are present, and zero, because nothing went
/// through the input assembler. The stage counts are what the mesh path's
/// profiling reads, so they are pinned exactly.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_mesh_pass_counts_its_mesh_and_amplification_stages() {
    /// Invocations per workgroup, from `mesh_shader.slang`'s `numthreads`.
    const MESH_INVOCATIONS: u64 = 3;
    const TASK_INVOCATIONS: u64 = 1;

    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);
    let set = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 mesh statistics"),
            kind: QueryKind::PipelineStatistics,
            count: 2,
        })
        .expect("a statistics set");
    let count = |label: &'static str,
                 task: Option<ShaderEntry<'static>>,
                 entry: &'static str,
                 query: u32| {
        probe.frame(
            &device,
            label,
            task,
            entry,
            None,
            Some(crcbl_hal::PassStatisticsWrites { set, query }),
            |encoder| encoder.draw_mesh_tasks(1, 1, 1),
        );
        let mut read = [crcbl_hal::PipelineStatistics::default()];
        device
            .pipeline_statistics(set, query, &mut read)
            .expect("the statistics read back");
        read[0]
    };
    let direct = count("mesh_shader counted", None, "meshMain", 0);
    let amplified = count(
        "mesh_shader amplified counted",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        1,
    );
    eprintln!("crcbl-dx12: mesh pass statistics {direct:?}");
    eprintln!("crcbl-dx12: amplified mesh pass statistics {amplified:?}");

    let mesh = device.inner.mesh_statistics;
    for (what, counted) in [("direct", direct), ("amplified", amplified)] {
        assert_eq!(counted.input_vertices, Some(0), "{what}: {counted:?}");
        assert_eq!(counted.vertex_invocations, Some(0), "{what}: {counted:?}");
        assert_eq!(counted.compute_invocations, Some(0), "{what}: {counted:?}");
        assert!(
            counted.fragment_invocations > Some(0),
            "{what}: {counted:?}"
        );
        if !mesh {
            assert_eq!(counted.task_invocations, None, "{what}: {counted:?}");
            assert_eq!(counted.mesh_invocations, None, "{what}: {counted:?}");
        }
    }
    if mesh {
        assert_eq!(direct.task_invocations, Some(0), "{direct:?}");
        assert_eq!(
            direct.mesh_invocations,
            Some(MESH_INVOCATIONS),
            "{direct:?}"
        );
        assert_eq!(direct.mesh_primitives, Some(1), "{direct:?}");
        assert_eq!(
            amplified.task_invocations,
            Some(TASK_INVOCATIONS),
            "{amplified:?}"
        );
        assert_eq!(
            amplified.mesh_invocations,
            Some(MESH_INVOCATIONS),
            "{amplified:?}"
        );
        assert_eq!(amplified.mesh_primitives, Some(1), "{amplified:?}");
    } else {
        eprintln!(
            "crcbl-dx12: no MeshShaderPipelineStatsSupported on this device; the stage \
             counts cannot run"
        );
    }

    probe.destroy(&device);
    device.destroy_query_set(set);
}

/// **A pass counted after a draw through an amplification stage is void
/// on AMD hardware, and counted everywhere else.**
///
/// Two counted mesh passes in one command list, the second opened after
/// the first's draw, by a direct `DispatchMesh` and by an `ExecuteIndirect`
/// of the same extents, with and without the amplification stage. AMD's
/// driver resolves the second count of the amplified pair as zeros (see
/// `crate::command::CountedQuery`); this reads it as every stage `None`
/// there, and as the same count as the first pass on every other pairing
/// and on WARP. Red if the void is dropped (zeros on AMD), applied without
/// an amplification stage, or applied off AMD hardware.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_pass_counted_after_a_mesh_draw_in_the_same_list() {
    // Which adapter this is, asked of the instance rather than of the
    // device's own flag, so a flag set wrongly disagrees with this.
    let amd_hardware = {
        let instance = open_instance();
        let pinned = pinned_adapter(&instance);
        let info = instance
            .adapters()
            .into_iter()
            .find(|adapter| adapter.id == pinned)
            .expect("the pinned adapter is enumerated");
        info.vendor_id == 0x1002 && info.device_type != DeviceType::Cpu
    };
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);
    let extents: Vec<u8> = [1u32, 1, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
    let args = indirect_buffer(&device, "mesh dispatch extents", &extents);
    let direct = |encoder: &mut dyn CommandEncoder| encoder.draw_mesh_tasks(1, 1, 1);
    let indirect = |encoder: &mut dyn CommandEncoder| {
        encoder.draw_mesh_tasks_indirect(&DrawIndirect {
            args,
            offset: 0,
            draw_count: 1,
            stride: 0,
        });
    };
    type Dispatch<'a> = &'a dyn Fn(&mut dyn CommandEncoder);
    let dispatches: [(&str, Dispatch<'_>); 2] = [("direct", &direct), ("indirect", &indirect)];
    let stages = [
        ("mesh only", None, "meshMain"),
        (
            "amplified",
            Some(probe.entry("taskMain")),
            "amplifiedMeshMain",
        ),
    ];
    for ((how, dispatch), (stage, task, entry)) in dispatches
        .into_iter()
        .flat_map(|dispatch| stages.into_iter().map(move |stage| (dispatch, stage)))
    {
        let set = device
            .create_query_set(&QuerySetDesc {
                label: Some("crcbl-dx12 two mesh passes"),
                kind: QueryKind::PipelineStatistics,
                count: 2,
            })
            .expect("a statistics set");
        // The second pass's own target, in the probe's format and size, so
        // the pipeline the first pass bound still matches it.
        let second = device
            .create_image(&image(
                Format::Rgba8Unorm,
                ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
                SQUARE,
            ))
            .expect("a second colour target");
        let second_view = device
            .create_image_view(&whole(second, Format::Rgba8Unorm))
            .expect("a render target view");
        let second_colour = ColorAttachment {
            view: second_view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color(CLEAR),
        };
        probe.frame(
            &device,
            "mesh_shader twice",
            task,
            entry,
            None,
            Some(crcbl_hal::PassStatisticsWrites { set, query: 0 }),
            |encoder| {
                dispatch(encoder);
                encoder.end_render_pass();
                encoder.pipeline_barrier(&Barriers {
                    images: &[ImageBarrier::new(
                        second,
                        ImageSubresourceRange::all(Format::Rgba8Unorm),
                        ResourceState::Undefined,
                        ResourceState::ColorAttachment,
                    )],
                    ..Barriers::default()
                });
                encoder.begin_render_pass(&RenderPassDesc {
                    label: Some("the second mesh pass"),
                    color_attachments: core::slice::from_ref(&second_colour),
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(SQUARE.width, SQUARE.height),
                    timestamp_writes: None,
                    statistics_writes: Some(crcbl_hal::PassStatisticsWrites { set, query: 1 }),
                });
                dispatch(encoder);
            },
        );
        let mut read = [crcbl_hal::PipelineStatistics::default(); 2];
        device
            .pipeline_statistics(set, 0, &mut read)
            .expect("the statistics read back");
        let [first, after] = read;
        eprintln!("crcbl-dx12: {how} {stage}: first {first:?}");
        eprintln!("crcbl-dx12: {how} {stage}: after {after:?}");
        assert!(
            first.fragment_invocations > Some(0),
            "{how} {stage}: {first:?}"
        );
        if task.is_some() && amd_hardware {
            assert_eq!(
                after,
                crcbl_hal::PipelineStatistics::default(),
                "{how} {stage}: a count after an amplified draw is void here"
            );
        } else {
            assert_eq!(after, first, "{how} {stage}: the same draw counts the same");
        }
        device.destroy_image_view(second_view);
        device.destroy_image(second);
        device.destroy_query_set(set);
    }
    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **`ExecuteIndirect` of a `DISPATCH_MESH` signature, drawing the triangle
/// the direct `DispatchMesh` above already draws — the one call the D3D12
/// mesh failure is narrowed to.**
///
/// # What it distinguishes
///
/// `docs/backends.md` records a WARP that reports `MeshShaderTier =
/// TIER_1`, passes every mesh test this crate has, and then loses the
/// device inside `crcbl-render`'s frame — `DXGI_ERROR_DEVICE_REMOVED` out
/// of `ID3D12Resource::Map`, no debug-layer error, no DRED breadcrumb. The
/// two paths differ in exactly one call:
///
/// * [`a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible`]
///   — the probe that passes — records `draw_mesh_tasks`, a **direct**
///   `DispatchMesh` of three CPU scalars.
/// * `crcbl_render::forward`'s mesh arm — the frame that dies — records
///   `draw_mesh_tasks_indirect`, an **`ExecuteIndirect`** through a
///   `D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH` signature whose extents a
///   compute pass wrote.
///
/// Nothing had ever *executed* the second one on this backend. Where
/// `draw_mesh_tasks_indirect` appears elsewhere in this suite it is
/// [`the_entry_points_that_landed_never_answer_unsupported_again`], whose
/// subject is that recording it with a dead handle refuses — nothing is ever
/// submitted. So this is the first indirect mesh dispatch the crate has run.
///
/// # What each outcome says
///
/// * **It draws.** `ExecuteIndirect` of `DISPATCH_MESH` is fine on this
///   device, and the blocker is something larger in the renderer's frame —
///   the amplification stage descending the cluster DAG, the bind groups it
///   reads, or the extents the culling pass wrote — not the call itself.
/// * **The device goes away.** The blocker narrows from "our renderer" to one
///   call with a minimal repro: the same module, layout, bind group, target
///   and workgroup count as the passing probe, differing only in how the
///   three extents reach the mesh stage. That is a bug report someone else
///   can run, and it is why this test carries no skip and no tolerance — a
///   removal is the measurement, so it must be a red test and not a quiet
///   one. [`MeshProbe::frame`]'s `still_alive` names the removal reason and
///   DRED's breadcrumbs, so the log says more than `Map` failed.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux, so nothing here has ever executed outside a CI runner.
///
/// [`the_entry_points_that_landed_never_answer_unsupported_again`]: super::refusals::the_entry_points_that_landed_never_answer_unsupported_again
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_indirect_mesh_dispatch_of_the_same_extents_draws_the_same_triangle() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    // One `D3D12_DISPATCH_MESH_ARGUMENTS`: the three `u32`s the direct probe
    // passes to `DispatchMesh` as scalars, in GPU memory instead. Written
    // through `indirect_buffer`, so they arrive device-local and in
    // `ResourceState::IndirectArgument` by the transition a GPU-driven frame
    // makes — which is the state `ExecuteIndirect` requires and the one the
    // renderer's culling pass leaves behind.
    let extents: Vec<u8> = [1u32, 1, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
    let args = indirect_buffer(&device, "mesh dispatch extents", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader indirect",
        None,
        "meshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                // A single structure is read at the offset and never strided
                // over, so this is what a one-command caller passes;
                // `crate::draw::plan_indirect` fills the signature's
                // `ByteStride` in from the structure's own width.
                stride: 0,
            });
        },
    );

    // The three texels the direct probe asserts on its mesh-only frame, in the
    // same order. Surviving the dispatch is not the claim — a device that
    // executed nothing survives too — so the centre is what makes a pass mean
    // the indirect path drew.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the indirect mesh dispatch emitted nothing over the centre of the target"
    );

    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **The combination the renderer actually uses: an indirect dispatch
/// *through the amplification stage*.**
///
/// The sibling above eliminated one suspect and this narrows what is left.
/// The four combinations of {direct, indirect} x {mesh only, amplified} are
/// now all driven here, and until this test three of them were:
/// `the_mesh_shader_pipeline_draws_through_both_entry_points` covers direct
/// with and without `taskMain`, the sibling above covers indirect without
/// it, and `crcbl-render`'s frame is the only thing that has ever run
/// indirect **with** it — which is the frame that removes the device.
///
/// So this is the smallest step from a frame WARP survives to the frame it
/// does not. A failure here puts the fault in
/// `ExecuteIndirect(DISPATCH_MESH)` reaching an amplification stage, which
/// is one call and one stage rather than a renderer; a pass eliminates the
/// pipeline shape entirely and leaves scale, the cluster shader's own size,
/// and the bindless heap as what differs.
///
/// One workgroup and the same three texels as every mesh frame here, for the
/// reason its sibling gives: surviving is not the claim.
///
/// # What only CI can settle
///
/// All of it — this crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_indirect_dispatch_through_the_amplification_stage_draws_the_same_triangle() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    // The same one `D3D12_DISPATCH_MESH_ARGUMENTS` the sibling writes.
    // `taskMain` is `[numthreads(1, 1, 1)]` and dispatches one mesh group,
    // so `1, 1, 1` is one amplification group exactly as it is one mesh
    // group there.
    let extents: Vec<u8> = [1u32, 1, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
    let args = indirect_buffer(&device, "amplified mesh dispatch extents", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader amplified indirect",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the amplified indirect dispatch emitted nothing over the centre of the target"
    );

    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **Scale, which is what is left once the pipeline shape is eliminated.**
///
/// The three siblings above drive every combination of {direct, indirect} x
/// {mesh only, amplified} and WARP survives all four — but each dispatches
/// **one** group, and `crcbl-render`'s frame dispatches one per (cluster,
/// surviving instance). So "the shape is fine and the size is not" is the
/// next thing worth ruling in or out, and it is one number.
///
/// [`MANY_GROUPS`] amplification groups, each running the same `taskMain`
/// that emits one mesh group, through the same indirect path. Every group
/// draws the same triangle over the same pixels, so the assertions do not
/// change: what changes is how much work one `ExecuteIndirect` asks for.
///
/// A failure here says the renderer's mesh frame dies of *size* — which
/// would make the fix a dispatch bound rather than a call to avoid. A pass
/// leaves `mesh_cluster.slang` itself: its groupshared use, its payload, and
/// the bindless heap the toy shader here does not touch.
///
/// # What only CI can settle
///
/// All of it — this crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn many_indirect_amplification_groups_do_not_remove_the_device() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    let extents: Vec<u8> = [MANY_GROUPS, 1, 1]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let args = indirect_buffer(&device, "many amplified groups", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader amplified indirect at scale",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    // Identical to the one-group case: every group draws the same triangle,
    // so more of them changes the work and not the picture.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "{MANY_GROUPS} amplification groups emitted nothing over the centre"
    );

    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **A zero-group `DispatchMesh`: the first difference in shader *content*
/// between the toy amplification stage WARP survives and the one
/// `crcbl-render` runs.**
///
/// The four probes above drive every combination of {direct, indirect} x
/// {mesh only, amplified}, at one group and at [`MANY_GROUPS`], and WARP
/// survives all of them — so pipeline shape and dispatch scale are both
/// eliminated and what is left is what the shaders *do*. This is the first
/// feature taken off that list, and it is one line: `mesh_shader.slang`'s
/// `taskMain` ends with `DispatchMesh(1, 1, 1, payload)`, while
/// `mesh_cluster.slang`'s ends with `DispatchMesh(keep, 1, 1, payload)`
/// where `keep` is `0` on a culled cluster. Every frame the renderer culls
/// anything, it asks D3D12 for a zero-group `DispatchMesh` — and no probe
/// here had ever asked for one on its own.
///
/// # What differs from its sibling
///
/// The amplification entry point, and nothing else. The extents, the
/// `ExecuteIndirect`, the layout, the bind group, the target and the mesh
/// and fragment DXIL containers are
/// [`many_indirect_amplification_groups_do_not_remove_the_device`]'s —
/// `zero_dispatch_probe.slang`'s `culledTaskMain` dispatches one mesh group
/// for odd `SV_GroupID` and **zero** for even, so with [`MANY_GROUPS`]
/// groups both arms run in the one dispatch and half of them ask for
/// nothing.
///
/// It is a second module because Slang 2026.14's Metal backend miscompiles
/// any module holding two amplification entry points — the shader source
/// says what it emits — and D3D12 takes one DXIL container per stage, so
/// the mesh and fragment stages here are the same *bytes* the passing
/// sibling runs.
///
/// # What each outcome says
///
/// * **It draws.** A zero-group `DispatchMesh` is not what removes the
///   device, and the bisect moves to the next difference in content: the
///   cluster shader's groupshared use, its payload, and the bindless heap
///   this shader does not touch.
/// * **The device goes away.** The removal has a four-line repro with no
///   renderer in it, and the fix is a shape the amplification stage must
///   avoid rather than a call.
///
/// The three texels are its siblings', for the reason they give: surviving
/// is not the claim, so the centre is what makes a pass mean the groups that
/// *did* dispatch drew.
///
/// # What only CI can settle
///
/// All of it — this crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_zero_group_dispatch_mesh_does_not_remove_the_device() {
    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);
    let culled = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("zero_dispatch_probe.slang"),
            dxil: &crcbl_shaders::ZERO_DISPATCH_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));

    let extents: Vec<u8> = [MANY_GROUPS, 1, 1]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let args = indirect_buffer(&device, "zero-count amplification groups", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader zero-count dispatch",
        Some(ShaderEntry {
            module: culled,
            entry_point: "culledTaskMain",
        }),
        "amplifiedMeshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    // The groups that dispatch draw the triangle every other mesh frame here
    // draws, over the same pixels, so the picture is the sibling's.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the amplification groups that dispatched a mesh group emitted nothing over the centre"
    );

    device.destroy_shader_module(culled);
    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **Two storage-buffer writes from the amplification stage — an atomic
/// and a plain indexed store — read back and asserted, rather than merely
/// survived.**
///
/// The probes above eliminate pipeline shape, dispatch scale and a
/// zero-group `DispatchMesh`: WARP survives every one of them. What is left
/// is what the amplification stage *does*, and the next difference in
/// content is that `mesh_cluster.slang`'s `taskMain` writes to two storage
/// buffers before it dispatches while every shader those probes run writes
/// nothing at all from that stage. A UAV write from an amplification stage
/// — an atomic one above all — is a far less travelled path than the
/// dispatch it precedes.
///
/// # What differs from [`a_zero_group_dispatch_mesh_does_not_remove_the_device`]
///
/// The amplification stage writes, and the set it is bound through carries
/// two writable buffers for it to write to.
/// `task_write_probe.slang`'s `writingTaskMain` adds one to a single
/// contended counter on the odd groups and stores its own index plus one
/// into its own slot on the even ones — one atomic and one plain store,
/// each under its own branch, which is the shape `mesh_cluster.slang` has.
/// Its `DispatchMesh` is `mesh_shader.slang`'s unbranched one, because the
/// zero-group form is the probe above and the bisect takes one feature at a
/// time.
///
/// It is a module of its own for the reason its source gives: Slang
/// 2026.14's Metal backend miscompiles any module holding two amplification
/// entry points. The mesh and fragment stages are still the passing
/// siblings' containers, byte for byte.
///
/// # It asserts the writes, not only the picture
///
/// That is what this says and its siblings cannot. Both buffers are primed
/// before the frame — the counter at zero, because an atomic add
/// accumulates onto whatever is there, and every slot at [`PROBE_SENTINEL`]
/// — and both are copied back after it. What they must hold follows from
/// the dispatch extent alone: half of [`MANY_GROUPS`] groups are odd, so
/// the counter holds exactly that many, and each even slot holds its own
/// index plus one while every odd slot still holds the sentinel. A device
/// that ran the stage with its writes dropped, or that sent them somewhere
/// else, therefore fails here rather than drawing the sibling's triangle
/// and passing.
///
/// # What each outcome says
///
/// * **It draws and both buffers read back.** Storage writes from an
///   amplification stage are not what removes the device, and the bisect
///   moves to what is left of `mesh_cluster.slang`: its payload, its
///   `groupshared` use, and the bindless heap none of these probes touch.
/// * **The device goes away.** The removal has a repro with no renderer in
///   it, and the fix is a write the amplification stage must not perform —
///   the cull statistics would have to be counted by a later pass.
/// * **It draws and a buffer disagrees.** The stage ran and its writes did
///   not land where the root signature says they should, which is a binding
///   defect rather than a mesh-shading one — and one nothing else here
///   would have caught, because the picture is the same either way.
///
/// The three texels are its siblings', for the reason they give: surviving
/// is not the claim.
///
/// # What only CI can settle
///
/// All of it — this crate compiles on Windows alone and the development box
/// is Linux.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn storage_writes_from_the_amplification_stage_do_not_remove_the_device() {
    let (_instance, device) = open_device();

    // One word for the atomic and one per group for the store, primed from
    // a single upload buffer: the counter at zero because an add
    // accumulates, every slot at the sentinel because a slot the shader
    // skipped has to be distinguishable from one it wrote.
    const COUNTER_BYTES: u64 = size_of::<u32>() as u64;
    let slot_bytes = u64::from(MANY_GROUPS) * size_of::<u32>() as u64;
    let mut primer = 0u32.to_le_bytes().to_vec();
    primer.extend(
        core::iter::repeat_n(PROBE_SENTINEL, MANY_GROUPS as usize).flat_map(u32::to_le_bytes),
    );
    let staged = device
        .create_buffer(&BufferDesc {
            label: Some("amplification writes primer"),
            size: primer.len() as u64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an upload buffer");
    device
        .write_buffer(staged, 0, &primer)
        .expect("an upload-heap buffer is host-visible");

    // `DeviceLocal` because D3D12 admits an unordered access view on no
    // other heap — `crcbl_dx12::buffer::check_unordered_access` refuses the
    // rest by name — so a written buffer is reached by a copy at both ends.
    let written = |label, size| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size,
                usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::DeviceLocal,
            })
            .unwrap_or_else(|error| panic!("stage=create_buffer({label}): {error:?}"))
    };
    let counter = written("amplification write counter", COUNTER_BYTES);
    let slots = written("amplification write slots", slot_bytes);
    let counter_staging = readback_buffer(&device, COUNTER_BYTES as usize);
    let slot_staging = readback_buffer(&device, slot_bytes as usize);

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    counter,
                    ResourceState::Undefined,
                    ResourceState::TransferDst,
                ),
                buffer_barrier(slots, ResourceState::Undefined, ResourceState::TransferDst),
            ],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged,
            src_offset: 0,
            dst: counter,
            dst_offset: 0,
            size: COUNTER_BYTES,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: staged,
            src_offset: COUNTER_BYTES,
            dst: slots,
            dst_offset: 0,
            size: slot_bytes,
        });
        // `ShaderReadWrite`, not `ShaderWrite`: a barrier names the access
        // the *descriptor* permits rather than the one the source performs,
        // and an unordered-access view is both.
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    counter,
                    ResourceState::TransferDst,
                    ResourceState::ShaderReadWrite,
                ),
                buffer_barrier(
                    slots,
                    ResourceState::TransferDst,
                    ResourceState::ShaderReadWrite,
                ),
            ],
            ..Barriers::default()
        });
    });

    let probe = MeshProbe::new(&device, &[counter, slots]);
    let writing = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("task_write_probe.slang"),
            dxil: &crcbl_shaders::TASK_WRITE_PROBE.dxil_containers(),
            ..ShaderModuleDesc::default()
        })
        .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));

    let extents: Vec<u8> = [MANY_GROUPS, 1, 1]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect();
    let args = indirect_buffer(&device, "writing amplification groups", &extents);

    let drawn = probe.frame(
        &device,
        "mesh_shader amplification writes",
        Some(ShaderEntry {
            module: writing,
            entry_point: "writingTaskMain",
        }),
        "amplifiedMeshMain",
        None,
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    // Every group dispatches one mesh group, so the picture is the one
    // `many_indirect_amplification_groups_do_not_remove_the_device` draws.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the amplification groups that wrote a storage buffer emitted nothing over the centre"
    );

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            buffers: &[
                buffer_barrier(
                    counter,
                    ResourceState::ShaderReadWrite,
                    ResourceState::TransferSrc,
                ),
                buffer_barrier(
                    slots,
                    ResourceState::ShaderReadWrite,
                    ResourceState::TransferSrc,
                ),
            ],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: counter,
            src_offset: 0,
            dst: counter_staging,
            dst_offset: 0,
            size: COUNTER_BYTES,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: slots,
            src_offset: 0,
            dst: slot_staging,
            dst_offset: 0,
            size: slot_bytes,
        });
    });

    let words = |buffer, bytes: u64| -> Vec<u32> {
        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("amplification writes readback"),
                buffer,
                offset: 0,
                size: bytes,
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let read = drain(&device, request, bytes as usize);
        device.destroy_readback(request);
        read.as_chunks::<{ size_of::<u32>() }>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    };

    // The odd groups added one each and nothing else touched the word.
    assert_eq!(
        words(counter_staging, COUNTER_BYTES),
        vec![MANY_GROUPS / 2],
        "the atomic add from the amplification stage did not land the expected total"
    );

    let stored = words(slot_staging, slot_bytes);
    assert_eq!(
        stored.len(),
        MANY_GROUPS as usize,
        "the readback is not the whole slot buffer"
    );
    let expected: Vec<u32> = (0..MANY_GROUPS)
        .map(|group| {
            if group.is_multiple_of(2) {
                group + 1
            } else {
                PROBE_SENTINEL
            }
        })
        .collect();
    if let Some((index, (got, want))) = stored
        .iter()
        .zip(&expected)
        .enumerate()
        .find(|(_, (got, want))| got != want)
    {
        panic!(
            "slot {index} holds {got} ({got:#x}) and the amplification stage should have left \
             {want} ({want:#x}) there"
        );
    }

    device.destroy_shader_module(writing);
    device.destroy_buffer(args);
    probe.destroy(&device);
    device.destroy_buffer(slot_staging);
    device.destroy_buffer(counter_staging);
    device.destroy_buffer(slots);
    device.destroy_buffer(counter);
    device.destroy_buffer(staged);
}

/// **The depth-only pipeline shape, driven by the toy shader every passing
/// mesh probe above already runs — the discriminator for what removes the
/// WARP device.**
///
/// [`the_cluster_shaders_dag_descent_draws_the_cut_it_chose`] runs
/// `mesh_cluster.slang`'s own containers and **reproduces the removal**, and
/// that is the first repro in this investigation with no renderer in it. But
/// it changes two things at once, and only one of them is the shader.
///
/// `mesh_cluster.slang` has no fragment entry point, so that probe takes
/// `ForwardRenderer::depth_pipeline`'s shape: `fragment: None`, no colour
/// targets, and the depth attachment as the observable. **`crcbl-dx12` had
/// never built a mesh pipeline without a pixel shader, and had never copied
/// a `D32Float` image back.** That machinery is exactly as untried as the
/// cluster shader is, so the removal is one or the other and nothing so far
/// separates them.
///
/// This drives the untried half alone. Same [`DepthProbe`], same
/// `fragment: None` pipeline, same `ExecuteIndirect` of a `DISPATCH_MESH`
/// through an amplification stage, same three texels — and
/// `mesh_shader.slang`'s `taskMain` and `amplifiedMeshMain`, the stages
/// [`an_indirect_dispatch_through_the_amplification_stage_draws_the_same_triangle`]
/// already runs to a triangle on this device. The only difference between
/// the two probes is the shader stages and the bindings that reach them.
///
/// # What each outcome says
///
/// * **The toy dies too.** The depth-only mesh pipeline, or the `D32Float`
///   readback, is the defect. `mesh_cluster.slang` is then **unjudged** —
///   the cluster probe proves nothing about it — and the bisect moves into
///   `crcbl-dx12`'s own pipeline construction: the null pixel shader, the
///   `DSVFormat` on a mesh state stream, and `plan_copy`'s depth aspect.
/// * **The toy draws.** The depth-only shape is sound, and
///   `mesh_cluster.slang` is what removes the device — the first *positive*
///   identification in an investigation whose every result so far has been a
///   negative one, and the point at which the bisect moves inside one
///   `.slang` file.
///
/// **The toy died, and the bisect finished in the pipeline**: measured
/// 2026-09-22 on the OS WARP, the null pixel shader is the trigger. One
/// colour target nothing writes beside `fragment: None` still removes the
/// device; `mesh_shader.slang`'s `fragmentMain` with zero render targets
/// draws. `docs/backends.md` has the rest.
///
/// # What it asserts, and why the centre texel
///
/// The mesh stage writes `SV_Position` and nothing else reaches the
/// attachment, so depth is what rasterising the triangle produces. The
/// triangle is apex-down over the centre of the target with both corners
/// outside it — the property
/// [`a_mesh_pipeline_draws_through_d3d12_and_its_amplification_stage_is_visible`]
/// already samples at the same texel on the colour path — so
/// [`assert_depth_triangle`] reads the centre and both corners.
///
/// The expected depth comes from [`flat_triangle_depth`], which derives it
/// from `crcbl_shaders::mesh_shader`'s own positions and carries the two
/// assertions that keep the derivation honest.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
///
/// [`the_cluster_shaders_dag_descent_draws_the_cut_it_chose`]: super::cluster::the_cluster_shaders_dag_descent_draws_the_cut_it_chose
#[test]
#[ignore = "known-red: a mesh pipeline with no pixel shader removes the WARP device (docs/backlog.md)"]
fn a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device() {
    // What the rasteriser must leave at the centre, taken from the toy
    // shader's own vertices rather than written here. The guards that make
    // this test able to fail are in `flat_triangle_depth`, and run before
    // the device does any work.
    let emitted = flat_triangle_depth(
        crcbl_shaders::mesh_shader::POSITIONS,
        "the toy mesh triangle",
    );

    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);

    // The one `D3D12_DISPATCH_MESH_ARGUMENTS` every amplified probe here
    // writes: `taskMain` is `[numthreads(1, 1, 1)]` and dispatches one mesh
    // group. Indirect rather than direct because the probe this
    // discriminates for is indirect, and the dispatch has to be the thing
    // that does *not* vary between them.
    let args = indirect_buffer(
        &device,
        "depth-only mesh dispatch extents",
        &pack_words(&[1, 1, 1]),
    );

    let depths = probe.depth_frame(
        &device,
        "mesh_shader depth",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    assert_depth_triangle(&depths, emitted, "the toy shader with no fragment stage");

    device.destroy_buffer(args);
    probe.destroy(&device);
}

/// **The same mesh stages keeping their fragment stage and their colour
/// target, and gaining a depth attachment — which separates
/// `fragment: None` from depth.**
///
/// The second of the three probes that take
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
/// apart. That one changes two things at once against
/// [`an_indirect_dispatch_through_the_amplification_stage_draws_the_same_triangle`],
/// which passes: it drops the fragment stage and the colour target, *and* it
/// adds a `D32Float` attachment. This adds the attachment and keeps
/// everything else — `taskMain`, `amplifiedMeshMain`, `fragmentMain`, the
/// colour target, the same `ExecuteIndirect` of one amplification group.
///
/// # What each outcome says
///
/// * **It draws both.** A mesh pipeline with a depth attachment is fine, so
///   the trigger is `fragment: None` and the empty `color_targets` — the
///   null pixel shader and the `DSVFormat`-without-`RTVFormats` state stream
///   this backend builds for it — rather than depth.
/// * **The device goes away.** The depth attachment is the trigger on a mesh
///   pipeline, whatever the fragment stage does. Paired with
///   [`a_cleared_depth_attachment_copies_back_as_the_clear_with_no_pipeline`]
///   passing, that is depth-plus-mesh rather than depth alone.
///
/// # What it asserts
///
/// Both halves of the frame, because either alone would be satisfied by a
/// device that half-worked:
///
/// * **The three colour texels every mesh probe here asserts** — both
///   corners the clear, the centre not — so the fragment stage still reached
///   the colour target.
/// * **The three depth texels [`assert_depth_triangle`] asserts**, at
///   [`flat_triangle_depth`], so the rasteriser wrote depth too. The centre is
///   what makes this mean something: a device that survived and drew nothing
///   leaves [`crcbl_hal::depth::CLEAR`] there, and the readback was primed
///   with [`POISON`] before that.
///
/// Depth writes are on and the compare is `GREATER` against a clear of
/// [`crcbl_hal::depth::CLEAR`], so nothing the triangle emits is rejected —
/// see [`crcbl_hal::DepthStencilState::default`].
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
///
/// [`a_cleared_depth_attachment_copies_back_as_the_clear_with_no_pipeline`]: super::raster::a_cleared_depth_attachment_copies_back_as_the_clear_with_no_pipeline
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_mesh_pipeline_with_a_fragment_stage_and_a_depth_attachment_draws_both() {
    let emitted = flat_triangle_depth(
        crcbl_shaders::mesh_shader::POSITIONS,
        "the toy mesh triangle",
    );

    let (_instance, device) = open_device();
    let probe = MeshProbe::new(&device, &[]);
    let depth = DepthProbe::new(&device);

    // The one `D3D12_DISPATCH_MESH_ARGUMENTS` every amplified probe here
    // writes, so the dispatch is what does *not* vary between this and the
    // depth-only probe above.
    let args = indirect_buffer(
        &device,
        "colour and depth mesh dispatch extents",
        &pack_words(&[1, 1, 1]),
    );

    let drawn = probe.frame(
        &device,
        "mesh_shader colour and depth",
        Some(probe.entry("taskMain")),
        "amplifiedMeshMain",
        Some(&depth),
        None,
        |encoder| {
            encoder.draw_mesh_tasks_indirect(&DrawIndirect {
                args,
                offset: 0,
                draw_count: 1,
                stride: 0,
            });
        },
    );

    // The colour half: the same three texels the passing amplified indirect
    // probe asserts, in the same order.
    assert_eq!(texel(&drawn, 0, 0), CLEAR_TEXEL, "top-left corner");
    assert_eq!(
        texel(
            &drawn,
            SQUARE.width as usize - 1,
            SQUARE.height as usize - 1
        ),
        CLEAR_TEXEL,
        "bottom-right corner"
    );
    assert_ne!(
        texel(&drawn, 32, 32),
        CLEAR_TEXEL,
        "the fragment stage emitted nothing over the centre of the colour target"
    );

    // The depth half: the same three texels the depth-only probes assert.
    assert_depth_triangle(
        &depth.read(&device),
        emitted,
        "the toy shader with a fragment stage and a depth attachment",
    );

    device.destroy_buffer(args);
    depth.destroy(&device);
    probe.destroy(&device);
}

/// Amplification groups [`many_indirect_amplification_groups_do_not_remove_the_device`]
/// and [`a_zero_group_dispatch_mesh_does_not_remove_the_device`] each ask one
/// `ExecuteIndirect` for.
///
/// Well inside D3D12's `DispatchMesh` bound — each of X, Y and Z is capped
/// at 65535 and their product at 2^22 — so this is a size a conforming
/// device must serve, not a limit being probed. It is chosen to be far more
/// than the one group the siblings dispatch and comparable to the cluster
/// counts `crcbl-render` reaches on a real scene.
const MANY_GROUPS: u32 = 1024;
