//! Draws, clears and load operations, read back and asserted.

use super::*;

const OTHER: [f32; 4] = [204.0 / 255.0, 187.0 / 255.0, 170.0 / 255.0, 1.0];
const OTHER_TEXEL: [u8; 4] = [0xCC, 0xBB, 0xAA, 0xFF];

/// Asserts that a [`SQUARE`] readback holds `crcbl_shaders::triangle`'s
/// triangle and nothing else.
///
/// Shared by every draw entry point this crate implements, because the
/// picture is the *same* one whichever call produced it — that is the whole
/// claim an indexed or indirect draw makes, so asserting it twice from two
/// copies would let the copies drift into two different claims.
///
/// # What makes each assertion able to fail
///
/// * **A corner is still the clear colour.** The clear already worked before
///   any of these slices, so a draw that covered the whole target — the
///   shape a full-screen fallback or an ignored viewport produces — fails
///   here.
/// * **The centre is not the clear colour.** A draw that recorded nothing,
///   or a pipeline bound but never used, leaves the clear behind. For the
///   indexed and indirect calls this is also what a dropped index buffer or
///   an ignored argument offset produces, because both leave a degenerate
///   triangle that rasterises nothing.
/// * **The three probes are red, green and blue dominant, in that
///   arrangement.** `crcbl_shaders::triangle` puts one saturated primary at
///   each corner precisely so a Y flip, an X mirror or a vertex-order
///   mistake produces a *different* picture rather than a plausible one. A
///   flat fill fails all three at once; a Y flip swaps the apex probe with
///   the two base probes; an X mirror swaps green and blue.
/// * **Every probe's channels sum to about full scale.** Barycentric weights
///   sum to one and each vertex contributes full intensity in exactly one
///   channel, so this holds for any point inside the triangle — and fails if
///   the vertex stage read the wrong offsets in the storage buffer, which is
///   what an index buffer read at the wrong stride or offset makes it do.
///   That is the failure a picture "looking about right" hides.
fn assert_triangle_drawn(bytes: &[u8], what: &str) {
    assert_eq!(
        texel(bytes, 0, 0),
        CLEAR_TEXEL,
        "{what}: the top-left corner is outside the triangle, so the draw covered more than \
         it should"
    );
    assert_eq!(
        texel(bytes, 63, 63),
        CLEAR_TEXEL,
        "{what}: the bottom-right corner is outside the triangle too"
    );
    let centre = texel(bytes, 32, 32);
    assert_ne!(
        centre, CLEAR_TEXEL,
        "{what}: the centre is inside the triangle and still holds the clear colour, so \
         nothing drew"
    );
    assert_eq!(
        centre[3], 0xFF,
        "{what}: every vertex has alpha 1: {centre:?}"
    );

    // `(column, row, which channel must dominate, what that corner is)`.
    // Each row and column is inside the triangle — see the sum assertion
    // below for the check that says so — and near exactly one of its
    // corners.
    let probes = [
        (32usize, 12usize, 0usize, "the red apex, near the top"),
        (16, 48, 2, "the blue corner, bottom left"),
        (48, 48, 1, "the green corner, bottom right"),
    ];
    for (x, y, channel, corner) in probes {
        let texel = texel(bytes, x, y);
        assert_ne!(
            texel, CLEAR_TEXEL,
            "{what}: ({x}, {y}) is inside the triangle and holds the clear colour: {corner}"
        );
        for other in 0..3 {
            if other == channel {
                continue;
            }
            assert!(
                texel[channel] > texel[other],
                "{what}: ({x}, {y}) is {texel:?}, which is not dominated by channel \
                 {channel} — expected {corner}"
            );
        }
        // Barycentric weights sum to one and each vertex is saturated in
        // exactly one channel, so any interior point sums to full scale.
        let sum = u32::from(texel[0]) + u32::from(texel[1]) + u32::from(texel[2]);
        assert!(
            (250..=260).contains(&sum),
            "{what}: ({x}, {y}) is {texel:?}, summing to {sum} rather than full scale — the \
             vertex stage is not reading the colours the storage buffer holds"
        );
    }
}

/// Asserts that a [`SQUARE`] readback holds the clear colour and nothing
/// else — the frame a draw of zero instances or zero commands leaves.
///
/// The inverse of [`assert_triangle_drawn`], and it is what makes each of
/// those assertions mean something: a backend that drew unconditionally
/// would pass every one of them and fail here.
fn assert_nothing_drawn(bytes: &[u8], what: &str) {
    if let Some((at, found)) = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .find(|(_, texel)| **texel != CLEAR_TEXEL)
    {
        panic!(
            "{what}: texel ({}, {}) is {found:?} rather than the clear colour, so something \
             drew when nothing should have",
            at % 64,
            at / 64
        );
    }
}

/// **The deliverable of DX4: a triangle WARP actually drew, read back and
/// asserted texel by texel.**
///
/// Everything in the chain is real and none of it is this crate's own
/// bookkeeping: two DXIL containers from `crcbl-shaders`, a root signature
/// serialised from a bind group layout, a shader-visible descriptor heap, an
/// SRV over the vertex buffer the vertex stage *pulls* from, a
/// `D3D12_GRAPHICS_PIPELINE_STATE_DESC`, `SetGraphicsRootDescriptorTable`
/// and `DrawInstanced`.
///
/// # What makes each assertion able to fail
///
/// * **A corner is still the clear colour.** The clear already worked before
///   this slice, so a draw that covered the whole target — the shape a
///   full-screen fallback or an ignored viewport produces — fails here.
/// * **The centre is not the clear colour.** A draw that recorded nothing,
///   or a pipeline bound but never used, leaves the clear behind.
/// * **The three probes are red, green and blue dominant, in that
///   arrangement.** `crcbl_shaders::triangle` puts one saturated primary at
///   each corner precisely so a Y flip, an X mirror or a vertex-order
///   mistake produces a *different* picture rather than a plausible one. A
///   flat fill fails all three at once; a Y flip swaps the apex probe with
///   the two base probes; an X mirror swaps green and blue.
/// * **Every probe's channels sum to about full scale.** Barycentric weights
///   sum to one and each vertex contributes full intensity in exactly one
///   channel, so this holds for any point inside the triangle — and fails if
///   the vertex stage read the wrong offsets in the storage buffer, which is
///   what it would do if the SRV's element stride or first element were
///   wrong. That is the failure a picture "looking about right" hides.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux, so nothing here has ever executed outside a CI runner. The
/// panics name the stage they reached — see [`run`] — because a WARP that
/// cannot execute a *shader* must fail legibly rather than as a timeout: it
/// has already been shown to execute a clear and a readback, so a failure
/// here is about shaders specifically.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_pulled_triangle_is_drawn_by_d3d12_and_read_back_texel_by_texel() {
    use crcbl_shaders::{
        TRIANGLE,
        triangle,
    };

    let (_instance, device) = open_device();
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
    let readback = readback_buffer(&device, SQUARE_BYTES);

    // The geometry the vertex stage pulls, on the upload heap so it needs no
    // copy: D3D12 leaves an upload-heap buffer in `GENERIC_READ` for its
    // whole life, which already admits a shader read.
    let geometry = triangle::vertex_bytes();
    let vertices = device
        .create_buffer(&BufferDesc {
            label: Some("triangle vertices"),
            size: geometry.len() as u64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a vertex storage buffer");
    device
        .write_buffer(vertices, 0, &geometry)
        .expect("an upload-heap buffer is host-visible");

    let set_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("triangle geometry"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                // The vertex stage alone reads it, which is what
                // `triangle.slang` declares and what makes the root
                // parameter's visibility a real value rather than `ALL`.
                visibility: ShaderStages::VERTEX,
                kind: BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: crcbl_shaders::triangle::VERTEX_STRIDE as u32,
                },
                count: 1,
                flags: BindingFlags::empty(),
            }],
        })
        .expect("one read-only storage buffer");
    let pipeline_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("triangle"),
            bind_group_layouts: &[set_layout],
            push_constants: None,
        })
        .expect("a root signature with one descriptor table");
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("triangle geometry"),
            layout: set_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::whole_buffer(vertices),
            }],
            variable_count: None,
        })
        .expect("a bind group over the vertex buffer");

    // **One module for both stages**, exactly as every other backend
    // creates: `dxc` compiles a single entry point per container, and the
    // seam carries a container per entry point so that shape stops at
    // `crate::pipeline`'s lookup rather than reaching the call site.
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("triangle.slang"),
            spirv: TRIANGLE.spirv(),
            wgsl: TRIANGLE.wgsl(),
            msl: TRIANGLE.msl(),
            dxil: &TRIANGLE.dxil_containers(),
        })
        .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));

    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("triangle"),
            layout: pipeline_layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vertexMain",
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: "fragmentMain",
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &targets,
        })
        .unwrap_or_else(|error| panic!("stage=create_graphics_pipeline: {error:?}"));

    let pass = clear_pass(
        view,
        CLEAR,
        LoadOp::Clear,
        Rect2d::from_size(SQUARE.width, SQUARE.height),
    );
    // The pass is counted as well as drawn, so the counts are checked
    // against a picture that shows what was drawn.
    let statistics = device
        .create_query_set(&QuerySetDesc {
            label: Some("crcbl-dx12 triangle statistics"),
            kind: QueryKind::PipelineStatistics,
            count: 1,
        })
        .expect("a statistics set");
    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                ImageSubresourceRange::all(Format::Rgba8Unorm),
                ResourceState::Undefined,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
        encoder.begin_render_pass(&RenderPassDesc {
            statistics_writes: Some(crcbl_hal::PassStatisticsWrites {
                set: statistics,
                query: 0,
            }),
            ..pass.desc()
        });
        // Pipeline before group: setting a root signature resets every root
        // argument, so the reverse order would bind a table the next call
        // discards.
        encoder.bind_graphics_pipeline(pipeline);
        encoder.bind_group(0, group, &[], pipeline_layout);
        encoder.draw(0..3, 0..1);
        encoder.end_render_pass();
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                ImageSubresourceRange::all(Format::Rgba8Unorm),
                ResourceState::ColorAttachment,
                ResourceState::TransferSrc,
            )],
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
    });

    let request = device
        .request_readback(&ReadbackDesc {
            label: Some("crcbl-dx12 triangle readback"),
            buffer: readback,
            offset: 0,
            size: SQUARE_BYTES as u64,
            after: None,
        })
        .expect("a readback of a HostReadback buffer");
    let bytes = drain(&device, request, SQUARE_BYTES);
    assert_triangle_drawn(&bytes, "a direct draw of three vertices");

    // **What the pass counted.** The input assembler's counts are pinned:
    // one draw of three vertices is one triangle. The vertex and clipper
    // counts are bounded below, since an implementation may run the vertex
    // stage more than once per vertex and clip one primitive into several,
    // and the fragments are bounded by the target, whose corners the
    // picture above shows were not drawn.
    let mut read = [crcbl_hal::PipelineStatistics::default()];
    device
        .pipeline_statistics(statistics, 0, &mut read)
        .expect("the statistics read back");
    let [counted] = read;
    eprintln!("crcbl-dx12: triangle pass statistics {counted:?}");
    assert_eq!(counted.input_vertices, Some(3), "{counted:?}");
    assert_eq!(counted.input_primitives, Some(1), "{counted:?}");
    assert!(counted.vertex_invocations >= Some(3), "{counted:?}");
    assert!(counted.clipper_invocations >= Some(1), "{counted:?}");
    assert!(counted.clipper_primitives >= Some(1), "{counted:?}");
    let texels = u64::from(SQUARE.width) * u64::from(SQUARE.height);
    assert!(
        counted.fragment_invocations > Some(0) && counted.fragment_invocations < Some(texels),
        "{counted:?}"
    );
    assert_eq!(counted.compute_invocations, Some(0), "{counted:?}");
    // A device that counts the mesh stages counts none here; one that
    // cannot says so.
    let no_mesh_work = device.inner.mesh_statistics.then_some(0);
    assert_eq!(counted.task_invocations, no_mesh_work, "{counted:?}");
    assert_eq!(counted.mesh_invocations, no_mesh_work, "{counted:?}");
    device.destroy_query_set(statistics);

    device.destroy_readback(request);
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_shader_module(module);
    device.destroy_bind_group(group);
    device.destroy_pipeline_layout(pipeline_layout);
    device.destroy_bind_group_layout(set_layout);
    device.destroy_buffer(vertices);
    device.destroy_buffer(readback);
    device.destroy_image_view(view);
    device.destroy_image(target);
}

/// **A `D32Float` attachment cleared and copied back with no pipeline at
/// all — the depth machinery on its own, with no mesh shading anywhere near
/// it.**
///
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
/// removes the WARP device, and it changes several things at once against
/// the colour-target probes that pass: `fragment: None`, an empty
/// `color_targets`, a `D32Float` attachment, and a copy through
/// [`ImageAspect::DEPTH`]. This test is the first of three that take those
/// apart, and it is the one that owes nothing to mesh shading: no pipeline
/// is created, nothing is bound, and no draw or dispatch is recorded. The
/// render pass clears the attachment and ends.
///
/// So what runs is `crate::conv::copy_footprint_format` on a depth format,
/// `crate::command::copies`'s `plan_copy` on a depth aspect, the `DSV` this
/// backend creates for the attachment, and `ClearDepthStencilView`.
///
/// # What each outcome says
///
/// * **The device goes away.** None of this investigation is about mesh
///   shading. The defect is the depth image, its view or its copy, and the
///   bisect moves out of pipeline construction entirely.
/// * **It reads back as the clear.** The depth attachment and its readback
///   are sound on their own, and the two sibling probes decide whether the
///   trigger is `fragment: None`, the mesh pipeline, or the pair.
///
/// # What makes it able to fail
///
/// [`DepthProbe`]'s readback is created by [`readback_buffer`], which fills
/// it with [`POISON`] first. "Every texel is the clear" is therefore a claim
/// about a copy that *happened*: a frame whose copy was dropped comes back
/// as poison, not as zeros. The first assertion below is that check spelled
/// out — it fails if [`POISON`] ever becomes a byte pattern that reads as
/// [`crcbl_hal::depth::CLEAR`], which would make the whole-surface assertion
/// vacuous — and it runs before the device does any work.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
///
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]: super::mesh::a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_cleared_depth_attachment_copies_back_as_the_clear_with_no_pipeline() {
    // The value a texel holds if the copy never wrote it. Asserted rather
    // than assumed, because it is the whole reason the assertion below can
    // fail.
    let primed = f32::from_le_bytes([POISON; size_of::<f32>()]);
    assert_ne!(
        primed,
        crcbl_hal::depth::CLEAR,
        "the readback is primed with POISON, and a primed word that already read as the \
         clear would make every assertion below pass on a copy that never happened"
    );

    let (_instance, device) = open_device();
    let depth = DepthProbe::new(&device);
    let pass = depth.pass("depth clear only");

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[depth.acquire()],
            ..Barriers::default()
        });
        // Opened and closed with nothing between them: the clear is the
        // whole frame, and no pipeline is ever created or bound.
        encoder.begin_render_pass(&pass);
        encoder.end_render_pass();
        encoder.pipeline_barrier(&Barriers {
            images: &[depth.release()],
            ..Barriers::default()
        });
        depth.resolve(encoder);
    });

    // Between the submit and the `Map`, for the reason [`MeshProbe::frame`]
    // gives: `DXGI_ERROR_DEVICE_REMOVED` is reported at the *next* call.
    still_alive(&device, "depth clear only");

    let depths = depth.read(&device);
    assert_eq!(
        depths.len(),
        SQUARE_BYTES / size_of::<f32>(),
        "the readback is not the whole depth attachment"
    );
    if let Some((at, found)) = depths
        .iter()
        .enumerate()
        .find(|(_, texel)| **texel != crcbl_hal::depth::CLEAR)
    {
        panic!(
            "texel ({}, {}) is {found} rather than the clear, and the readback was primed \
             with {primed}",
            at % SQUARE.width as usize,
            at / SQUARE.width as usize
        );
    }

    depth.destroy(&device);
}

/// The index pool every indexed draw below reads, and the decoy in front of
/// it.
///
/// Six `u32`s: three zeros, then the triangle's own `0, 1, 2`. Every draw
/// reads indices `3..6`, so a backend that ignored the index buffer, dropped
/// the first index, or read from the start of the buffer draws vertex zero
/// three times — a degenerate triangle that rasterises nothing and leaves
/// the clear behind, which [`assert_triangle_drawn`] fails on.
const INDICES: [u32; 6] = [0, 0, 0, 0, 1, 2];

/// The first index every draw below starts at, which is the decoy's length.
const FIRST_INDEX: u32 = 3;

/// Everything an indexed draw of `crcbl_shaders::triangle` needs, built
/// once and drawn through several times.
///
/// The same geometry, pipeline and bind group
/// `a_pulled_triangle_is_drawn_by_d3d12_and_read_back_texel_by_texel` builds, plus an
/// index buffer — so what the tests below vary is the *draw call* and
/// nothing else, which is the only way the picture can be evidence about
/// which call produced it.
struct IndexedTriangle {
    target: ImageHandle,
    view: ImageViewHandle,
    readback: BufferHandle,
    vertices: BufferHandle,
    indices: BufferHandle,
    set_layout: BindGroupLayoutHandle,
    pipeline_layout: PipelineLayoutHandle,
    group: BindGroupHandle,
    module: ShaderModuleHandle,
    pipeline: GraphicsPipelineHandle,
    /// The state [`Self::run`] last left [`Self::target`] in, so the barrier
    /// that opens the next run declares where the image really is.
    ///
    /// **A barrier is a claim about the state its image is already in, and
    /// D3D12 validates the claim.** Every run ends with the copy, so the
    /// second and later ones start from [`ResourceState::TransferSrc`] —
    /// declaring [`ResourceState::Undefined`] again would say `COMMON` of an
    /// image sitting in `COPY_SOURCE`, which is
    /// `ID3D12CommandQueue::ExecuteCommandLists`' "before state … does not
    /// match with the state specified in preceding ResourceBarrier".
    left_in: core::cell::Cell<ResourceState>,
}

impl IndexedTriangle {
    fn new(device: &Dx12Device) -> Self {
        use crcbl_shaders::{
            TRIANGLE,
            triangle,
        };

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

        // Both on the upload heap, which D3D12 leaves in `GENERIC_READ` for
        // the resource's whole life — a state that already admits a shader
        // read *and* an index-buffer read, so neither needs a copy or a
        // barrier. The indirect arguments below are a different story and
        // get both.
        let geometry = triangle::vertex_bytes();
        let vertices = device
            .create_buffer(&BufferDesc {
                label: Some("triangle vertices"),
                size: geometry.len() as u64,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a vertex storage buffer");
        device
            .write_buffer(vertices, 0, &geometry)
            .expect("an upload-heap buffer is host-visible");

        let index_bytes: Vec<u8> = INDICES.iter().flat_map(|i| i.to_le_bytes()).collect();
        let indices = device
            .create_buffer(&BufferDesc {
                label: Some("triangle indices"),
                size: index_bytes.len() as u64,
                usage: BufferUsage::INDEX,
                memory: MemoryLocation::HostUpload,
            })
            .expect("an index buffer");
        device
            .write_buffer(indices, 0, &index_bytes)
            .expect("an upload-heap buffer is host-visible");

        let set_layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("triangle geometry"),
                entries: &[BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX,
                    kind: BindingKind::StorageBuffer {
                        read_only: true,
                        dynamic: false,
                        stride: crcbl_shaders::triangle::VERTEX_STRIDE as u32,
                    },
                    count: 1,
                    flags: BindingFlags::empty(),
                }],
            })
            .expect("one read-only storage buffer");
        let pipeline_layout = device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("triangle"),
                bind_group_layouts: &[set_layout],
                push_constants: None,
            })
            .expect("a root signature with one descriptor table");
        let group = device
            .create_bind_group(&BindGroupDesc {
                label: Some("triangle geometry"),
                layout: set_layout,
                entries: &[BindGroupEntry {
                    binding: 0,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(vertices),
                }],
                variable_count: None,
            })
            .expect("a bind group over the vertex buffer");
        let module = device
            .create_shader_module(&ShaderModuleDesc {
                label: Some("triangle.slang"),
                dxil: &TRIANGLE.dxil_containers(),
                ..ShaderModuleDesc::default()
            })
            .unwrap_or_else(|error| panic!("stage=create_shader_module: {error:?}"));
        let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
        let pipeline = device
            .create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some("triangle"),
                layout: pipeline_layout,
                vertex: ShaderEntry {
                    module,
                    entry_point: "vertexMain",
                },
                fragment: Some(ShaderEntry {
                    module,
                    entry_point: "fragmentMain",
                }),
                primitive: PrimitiveState::default(),
                depth_stencil: None,
                multisample: MultisampleState::default(),
                color_targets: &targets,
            })
            .unwrap_or_else(|error| panic!("stage=create_graphics_pipeline: {error:?}"));

        Self {
            target,
            view,
            readback,
            vertices,
            indices,
            set_layout,
            pipeline_layout,
            group,
            module,
            pipeline,
            left_in: core::cell::Cell::new(ResourceState::Undefined),
        }
    }

    /// Clears the target, records `record` inside the pass with the
    /// pipeline, group and index buffer already bound, and reads the frame
    /// back.
    ///
    /// The readback is re-poisoned first, so a run that copied nothing is a
    /// frame of [`POISON`] rather than the previous run's picture — which is
    /// what stops one green draw making every later assertion vacuous.
    ///
    /// The opening barrier comes from [`Self::left_in`] rather than from
    /// [`ResourceState::Undefined`] every time, which is what makes a second
    /// run's transition true; see that field.
    fn run(&self, device: &Dx12Device, record: impl FnOnce(&mut dyn CommandEncoder)) -> Vec<u8> {
        prime(device, self.readback, &vec![POISON; SQUARE_BYTES]);
        let pass = clear_pass(
            self.view,
            CLEAR,
            LoadOp::Clear,
            Rect2d::from_size(SQUARE.width, SQUARE.height),
        );
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                images: &[ImageBarrier::new(
                    self.target,
                    ImageSubresourceRange::all(Format::Rgba8Unorm),
                    self.left_in.get(),
                    ResourceState::ColorAttachment,
                )],
                ..Barriers::default()
            });
            encoder.begin_render_pass(&pass.desc());
            // Pipeline before group: setting a root signature resets every
            // root argument, so the reverse order would bind a table the
            // next call discards.
            encoder.bind_graphics_pipeline(self.pipeline);
            encoder.bind_group(0, self.group, &[], self.pipeline_layout);
            encoder.bind_index_buffer(self.indices, 0, IndexFormat::Uint32);
            record(encoder);
            encoder.end_render_pass();
            encoder.pipeline_barrier(&Barriers {
                images: &[ImageBarrier::new(
                    self.target,
                    ImageSubresourceRange::all(Format::Rgba8Unorm),
                    ResourceState::ColorAttachment,
                    ResourceState::TransferSrc,
                )],
                ..Barriers::default()
            });
            encoder.copy_image_to_buffer(&BufferImageCopy {
                buffer: self.readback,
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image: self.target,
                image_subresource: ImageSubresourceLayers {
                    aspect: ImageAspect::COLOR,
                    mip: 0,
                    base_layer: 0,
                    layer_count: 1,
                },
                image_offset: Offset3d::default(),
                image_extent: SQUARE,
            });
        });
        self.left_in.set(ResourceState::TransferSrc);

        let request = device
            .request_readback(&ReadbackDesc {
                label: Some("crcbl-dx12 indexed triangle readback"),
                buffer: self.readback,
                offset: 0,
                size: SQUARE_BYTES as u64,
                after: None,
            })
            .expect("a readback of a HostReadback buffer");
        let bytes = drain(device, request, SQUARE_BYTES);
        device.destroy_readback(request);
        bytes
    }

    /// [`Self::run`]'s **depth-only** twin, and the raster half of
    /// [`MeshProbe::depth_frame`]: the same geometry, root signature, bind
    /// group, module and index buffer through a pipeline with
    /// `fragment: None` and no colour targets, rasterising into a
    /// [`DepthProbe`].
    ///
    /// Drives
    /// [`a_depth_only_raster_pipeline_draws_the_triangle_into_depth`] and
    /// nothing else, but it is a method here rather than a body in that test
    /// so the *only* difference from the frame [`Self::run`] draws is the
    /// pipeline shape — which is the whole claim the probe makes.
    ///
    /// [`Self::target`] and [`Self::left_in`] are untouched: this frame
    /// writes a depth image the probe owns, so a [`Self::run`] before or
    /// after it still sees the colour target in the state it left it.
    ///
    /// Returns the attachment's texels, one `f32` each, in row order.
    ///
    /// [`MeshProbe::depth_frame`]: super::mesh::MeshProbe::depth_frame
    fn depth_run(
        &self,
        device: &Dx12Device,
        label: &'static str,
        record: impl FnOnce(&mut dyn CommandEncoder),
    ) -> Vec<f32> {
        let depth = DepthProbe::new(device);
        let pipeline = device
            .create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some(label),
                layout: self.pipeline_layout,
                vertex: ShaderEntry {
                    module: self.module,
                    entry_point: "vertexMain",
                },
                // The whole point of this method. `triangle.slang`'s
                // `fragmentMain` exists and is deliberately not named: what
                // is under test is the pipeline D3D12 builds without one.
                fragment: None,
                primitive: PrimitiveState::default(),
                depth_stencil: Some(crcbl_hal::DepthStencilState::default()),
                multisample: MultisampleState::default(),
                color_targets: &[],
            })
            .unwrap_or_else(|error| panic!("stage=create_graphics_pipeline {label}: {error:?}"));

        let pass = depth.pass(label);
        run(device, |encoder| {
            encoder.pipeline_barrier(&Barriers {
                images: &[depth.acquire()],
                ..Barriers::default()
            });
            encoder.begin_render_pass(&pass);
            // Pipeline before group, for the reason [`Self::run`] gives:
            // setting a root signature resets every root argument.
            encoder.bind_graphics_pipeline(pipeline);
            encoder.bind_group(0, self.group, &[], self.pipeline_layout);
            encoder.bind_index_buffer(self.indices, 0, IndexFormat::Uint32);
            record(encoder);
            encoder.end_render_pass();
            encoder.pipeline_barrier(&Barriers {
                images: &[depth.release()],
                ..Barriers::default()
            });
            depth.resolve(encoder);
        });

        // Between the submit and the `Map`, for the reason
        // [`MeshProbe::frame`] gives: `DXGI_ERROR_DEVICE_REMOVED` is
        // reported at the *next* call.
        still_alive(device, label);

        let depths = depth.read(device);
        device.destroy_graphics_pipeline(pipeline);
        depth.destroy(device);
        depths
    }

    fn destroy(self, device: &Dx12Device) {
        device.destroy_graphics_pipeline(self.pipeline);
        device.destroy_shader_module(self.module);
        device.destroy_bind_group(self.group);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group_layout(self.set_layout);
        device.destroy_buffer(self.indices);
        device.destroy_buffer(self.vertices);
        device.destroy_buffer(self.readback);
        device.destroy_image_view(self.view);
        device.destroy_image(self.target);
    }
}

/// One `D3D12_DRAW_INDEXED_ARGUMENTS` as the bytes an argument buffer holds.
///
/// Written through `crcbl_shaders::draw_gen::DrawIndexedArgs` rather than by
/// hand, because that is the struct `draw_gen.slang` writes and the whole
/// claim of the indirect path is that D3D12 reads the *same* five words the
/// GPU wrote for every other backend. A private copy here would be a second
/// layout that agreed by coincidence.
fn indexed_args(index_count: u32, instance_count: u32) -> [u8; ARGS_BYTES] {
    crcbl_shaders::draw_gen::DrawIndexedArgs {
        index_count,
        instance_count,
        first_index: FIRST_INDEX,
        // Both bases zero, which is the rule `mesh.slang`'s header sets and
        // the only value the four shader targets agree on. D3D12 would read
        // either field happily; the shaders would not agree about what it
        // meant.
        vertex_offset: 0,
        first_instance: 0,
    }
    .to_bytes()
}

/// Bytes of one indexed indirect argument structure.
const ARGS_BYTES: usize = crcbl_shaders::draw_gen::DRAW_INDEXED_ARGS_BYTES;

/// **`DrawIndexedInstanced` reads the indices it was bound, at the first
/// index it was given.**
///
/// The index buffer carries a **decoy**: three zeros in front of the
/// triangle's own `0, 1, 2`, and the draw reads `3..6`. So three different
/// failures are distinguishable rather than confusable — a backend that
/// never set the view, one that set it at the wrong offset, and one that
/// dropped `StartIndexLocation` all draw vertex zero three times, which
/// rasterises nothing and leaves the clear the second assertion rejects.
///
/// The base vertex and the base instance are **zero**, and that is the
/// engine's rule rather than D3D12's: `crates/crcbl-shaders/shaders/mesh.slang`'s
/// header measured `slangc` lowering `SV_VertexID` and `SV_InstanceID` four
/// different ways, of which D3D12's excludes both bases and WGSL's and MSL's
/// include them, so zero is the only value all four agree on. D3D12 would
/// read a non-zero one; the shader would mean something else by it.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux, so nothing here has ever executed outside a CI runner.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_indexed_draw_reads_the_index_buffer_it_was_bound() {
    let (_instance, device) = open_device();
    let triangle = IndexedTriangle::new(&device);

    let drawn = triangle.run(&device, |encoder| {
        encoder.draw_indexed(FIRST_INDEX..FIRST_INDEX + 3, 0, 0..1);
    });
    assert_triangle_drawn(&drawn, "an indexed draw of indices 3..6");

    // The decoy's own three indices are all vertex zero, so drawing them is
    // a degenerate triangle and nothing rasterises. That is what makes the
    // assertion above about the *range* rather than about the draw.
    let decoy = triangle.run(&device, |encoder| {
        encoder.draw_indexed(0..FIRST_INDEX, 0, 0..1);
    });
    assert_nothing_drawn(&decoy, "an indexed draw of the decoy's three zeros");

    triangle.destroy(&device);
}

/// **The depth-only pipeline shape on an ordinary *vertex* pipeline — which
/// separates the shape from mesh shading.**
///
/// The third of the three probes that take
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]
/// apart, and the one that holds the depth-only shape fixed while changing
/// the pipeline kind. `fragment: None`, an empty `color_targets`, a
/// `D32Float` attachment and the same [`DepthProbe`] copy — over
/// `triangle.slang`'s `vertexMain` and the indexed draw
/// [`a_d3d12_indexed_draw_reads_the_index_buffer_it_was_bound`] above
/// already draws to a colour target on this device.
///
/// # What each outcome says
///
/// * **It draws.** A depth-only *raster* pipeline is fine, so the defect is
///   the combination of a mesh pipeline with a depth-only pass rather than
///   either alone — the null pixel shader on a mesh state stream, or the
///   `DSVFormat` subobject `crate::stream` packs for one.
/// * **The device goes away.** The defect has nothing to do with mesh
///   shading at all: any depth-only pipeline this backend builds removes the
///   device, and the bisect moves to
///   [`crate::pipeline`]'s handling of `fragment: None` and an empty
///   `color_targets`.
///
/// # What it asserts
///
/// The same three texels every depth probe in these tests asserts, at the
/// depth [`flat_triangle_depth`] derives from `crcbl_shaders::triangle`'s own
/// vertices. The raster triangle is apex-**up** where the mesh one is
/// apex-down, and both cover the centre with both sampled corners outside
/// them, which is what lets one assertion serve both.
///
/// The centre is what makes a pass mean something: a device that survived
/// the draw and rasterised nothing leaves [`crcbl_hal::depth::CLEAR`] there,
/// and the readback was primed with [`POISON`] before that.
///
/// # What only CI can settle
///
/// All of it. This crate compiles on Windows alone and the development box
/// is Linux.
///
/// [`a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device`]: super::mesh::a_depth_only_mesh_pipeline_draws_the_toy_triangle_on_this_device
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_depth_only_raster_pipeline_draws_the_triangle_into_depth() {
    // The guards that make this test able to fail are in
    // `flat_triangle_depth`, and run before the device does any work.
    let emitted = flat_triangle_depth(
        crcbl_shaders::triangle::VERTICES.map(|vertex| vertex.position),
        "the raster triangle",
    );

    let (_instance, device) = open_device();
    let triangle = IndexedTriangle::new(&device);

    // The same range the colour probe above draws, decoy and all, so the
    // draw call is what does *not* vary between the two frames.
    let depths = triangle.depth_run(&device, "triangle depth", |encoder| {
        encoder.draw_indexed(FIRST_INDEX..FIRST_INDEX + 3, 0, 0..1);
    });

    assert_depth_triangle(&depths, emitted, "a vertex pipeline with no fragment stage");

    triangle.destroy(&device);
}

/// **`ExecuteIndirect` reads a `DRAW_INDEXED` argument structure out of GPU
/// memory, at the offset it was given, as many times as it was told.**
///
/// The argument buffer holds two structures: a first that draws **zero**
/// instances and a second that draws one. So the picture says which
/// structures were read:
///
/// * One command at offset zero — the first structure — draws nothing.
/// * One command at offset [`ARGS_BYTES`] — the second — draws the triangle,
///   which is a backend that honoured `ArgumentBufferOffset`.
/// * Two commands from offset zero draw the triangle too, and *only* if
///   `MaxCommandCount` and the signature's `ByteStride` both landed: a
///   backend that executed one command, or strode by the wrong number, reads
///   the zero-instance structure and nothing else.
///
/// That last case is the whole of
/// [`Features::MULTI_DRAW_INDIRECT`] on this backend — `ExecuteIndirect`
/// emits `MaxCommandCount` draws natively, where `crcbl-mtl` has to loop.
///
/// # What only CI can settle
///
/// All of it, for the reason
/// [`a_d3d12_indexed_draw_reads_the_index_buffer_it_was_bound`] gives.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_indexed_indirect_draw_reads_its_arguments_at_the_offset_and_count_it_was_given() {
    let (_instance, device) = open_device();
    assert!(
        device
            .caps()
            .features
            .contains(Features::MULTI_DRAW_INDIRECT),
        "ExecuteIndirect takes a MaxCommandCount on every D3D12 device; adapter caps report \
         {:?}",
        device.caps().features
    );

    let triangle = IndexedTriangle::new(&device);
    let mut bytes = Vec::with_capacity(ARGS_BYTES * 2);
    bytes.extend_from_slice(&indexed_args(3, 0));
    bytes.extend_from_slice(&indexed_args(3, 1));
    let args = indirect_buffer(&device, "indexed draw arguments", &bytes);
    let stride = ARGS_BYTES as u32;

    let first = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect(&DrawIndirect {
            args,
            offset: 0,
            draw_count: 1,
            stride,
        });
    });
    assert_nothing_drawn(&first, "one command reading the zero-instance structure");

    let second = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect(&DrawIndirect {
            args,
            offset: ARGS_BYTES as u64,
            draw_count: 1,
            stride,
        });
    });
    assert_triangle_drawn(&second, "one command at the second structure's offset");

    let both = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect(&DrawIndirect {
            args,
            offset: 0,
            draw_count: 2,
            stride,
        });
    });
    assert_triangle_drawn(&both, "two commands strided over both structures");

    device.destroy_buffer(args);
    triangle.destroy(&device);
}

/// **`ExecuteIndirect` reads its draw count out of GPU memory, and that is
/// the evidence behind [`Features::DRAW_INDIRECT_COUNT`].**
///
/// One argument structure that draws the triangle, and two count buffers:
/// one holding `1` and one holding `0`. Nothing else differs between the two
/// runs, so the picture is a readout of the `u32` the GPU held — a backend
/// that passed no count buffer draws the triangle both times, and one that
/// read the wrong offset draws it neither.
///
/// The flag assertion and the picture are in the same test on purpose: this
/// is the flag that selects
/// [`GeometryPath::IndirectCount`](crcbl_hal::GeometryPath::IndirectCount)
/// for every adapter, so a flag reported over a call that does nothing is
/// the "unsupported arriving as passed" shape the crate docs name, and
/// neither half passes without the other.
///
/// # What only CI can settle
///
/// All of it, for the reason
/// [`a_d3d12_indexed_draw_reads_the_index_buffer_it_was_bound`] gives.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn an_indexed_indirect_count_draw_reads_its_count_from_gpu_memory() {
    /// Where the count sits in its buffer. Non-zero, and a `0` sits at zero,
    /// so a backend that ignored `CountBufferOffset` reads a count of no
    /// draws and the assertion below fails on the run that must draw.
    const COUNT_OFFSET: u64 = 4;

    let (_instance, device) = open_device();
    let caps = device.caps();
    assert!(
        caps.features.contains(Features::DRAW_INDIRECT_COUNT),
        "ExecuteIndirect takes a count buffer on every D3D12 device; adapter caps report {:?}",
        caps.features
    );
    // Mesh stages outrank it; without them `DRAW_INDIRECT_COUNT` is what
    // selects the path. The draw below is the indirect-count call either way.
    let expected = if caps.features.contains(Features::MESH_SHADER) {
        crcbl_hal::GeometryPath::MeshShader
    } else {
        crcbl_hal::GeometryPath::IndirectCount
    };
    assert_eq!(caps.geometry_path(), expected, "{:?}", caps.features);
    assert!(
        caps.limits.max_draw_indirect_count > 1,
        "a reported DRAW_INDIRECT_COUNT with a ceiling of one draw is not the feature"
    );

    let triangle = IndexedTriangle::new(&device);
    let args = indirect_buffer(&device, "counted draw arguments", &indexed_args(3, 1));

    // Two `u32`s, `[0, 1]`: the decoy at offset zero and the real count at
    // `COUNT_OFFSET`.
    let counts = |value: u32| {
        let mut bytes = [0u8; 8];
        bytes[COUNT_OFFSET as usize..].copy_from_slice(&value.to_le_bytes());
        bytes
    };
    let draw = |count_buffer| DrawIndirectCount {
        args,
        args_offset: 0,
        count_buffer,
        count_offset: COUNT_OFFSET,
        max_draw_count: 1,
        stride: ARGS_BYTES as u32,
    };

    let one = indirect_buffer(&device, "a count of one", &counts(1));
    let drawn = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect_count(&draw(one));
    });
    assert_triangle_drawn(&drawn, "a GPU-side count of one");

    let zero = indirect_buffer(&device, "a count of zero", &counts(0));
    let blank = triangle.run(&device, |encoder| {
        encoder.draw_indexed_indirect_count(&draw(zero));
    });
    assert_nothing_drawn(&blank, "a GPU-side count of zero");

    device.destroy_buffer(zero);
    device.destroy_buffer(one);
    device.destroy_buffer(args);
    triangle.destroy(&device);
}

/// Every draw this backend refuses at record time, and one it accepts.
///
/// The refusals are the ones `ExecuteIndirect` and `DrawIndexedInstanced`
/// would not report: D3D12 bounds-checks no argument span, reports no
/// missing index-buffer view, and takes an unaligned offset as a fault
/// rather than an error. Each is asserted by the text it names, so a backend
/// that refused everything for one reason would fail on the wrong message
/// rather than pass.
///
/// The accepted draw at the end is what makes the six above about their own
/// descriptors rather than about an encoder that refuses draws.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn the_draws_d3d12_cannot_express_are_refused_by_name() {
    let (_instance, device) = open_device();
    let triangle = IndexedTriangle::new(&device);
    let args = indirect_buffer(&device, "one structure", &indexed_args(3, 1));
    let stride = ARGS_BYTES as u32;
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    // `(what the error must say, what this is, whether to bind the index
    // buffer, the call)`.
    type Refused = (
        &'static str,
        &'static str,
        bool,
        Box<dyn Fn(&mut dyn CommandEncoder)>,
    );
    let cases: Vec<Refused> = vec![
        (
            "no index buffer bound",
            "an indexed draw with no view set",
            false,
            Box::new(|encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed(0..3, 0, 0..1);
            }),
        ),
        (
            "no index buffer bound",
            "an indexed indirect draw with no view set",
            false,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect(&DrawIndirect {
                    args,
                    offset: 0,
                    draw_count: 1,
                    stride,
                });
            }),
        ),
        (
            "runs past a",
            "two structures in a buffer holding one",
            true,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect(&DrawIndirect {
                    args,
                    offset: 0,
                    draw_count: 2,
                    stride,
                });
            }),
        ),
        (
            "ArgumentBufferOffset",
            "an unaligned argument offset",
            true,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect(&DrawIndirect {
                    args,
                    offset: 2,
                    draw_count: 1,
                    stride,
                });
            }),
        ),
        (
            "CountBufferOffset",
            "an unaligned count offset",
            true,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect_count(&DrawIndirectCount {
                    args,
                    args_offset: 0,
                    count_buffer: args,
                    count_offset: 2,
                    max_draw_count: 1,
                    stride,
                });
            }),
        ),
        (
            "byte count at offset",
            "a count read past the end of its buffer",
            true,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed_indirect_count(&DrawIndirectCount {
                    args,
                    args_offset: 0,
                    count_buffer: args,
                    count_offset: ARGS_BYTES as u64,
                    max_draw_count: 1,
                    stride,
                });
            }),
        ),
        (
            "not a multiple of the",
            "an index buffer bound at an offset the width forbids",
            false,
            Box::new(move |encoder: &mut dyn CommandEncoder| {
                encoder.bind_index_buffer(triangle.indices, 2, IndexFormat::Uint32);
            }),
        ),
    ];
    assert!(!cases.is_empty(), "nothing to check");

    for (expected, what, bind, record) in &cases {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.bind_graphics_pipeline(triangle.pipeline);
        if *bind {
            encoder.bind_index_buffer(triangle.indices, 0, IndexFormat::Uint32);
        }
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully, so the encoder reported a lie");
        };
        let HalError::InvalidDescriptor(text) = &error else {
            panic!("{what}: a descriptor D3D12 cannot express is not {error:?}");
        };
        assert!(text.contains(expected), "{what}: {text}");
    }

    // And the draw every refusal above is a variation on still records, so
    // none of them is this encoder refusing draws.
    let mut good = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("a well-formed indexed indirect draw"),
        queue,
    });
    good.bind_graphics_pipeline(triangle.pipeline);
    good.bind_index_buffer(triangle.indices, 0, IndexFormat::Uint32);
    good.draw_indexed_indirect(&DrawIndirect {
        args,
        offset: 0,
        draw_count: 1,
        stride,
    });
    let commands = good.finish().expect("a well-formed indirect draw records");
    device.destroy_command_buffer(commands);

    device.destroy_buffer(args);
    triangle.destroy(&device);
}

/// [`LoadOp::Load`] keeps what is there and [`LoadOp::Clear`] replaces it,
/// in one command buffer so the two answers cannot come from two different
/// images.
///
/// The three readbacks share one buffer at three offsets, each a multiple of
/// [`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`] because a placed footprint's
/// offset must be — which is the rule `plan_copy` enforces and this exercises
/// from the outside.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_d3d12_load_op_preserves_what_clear_replaces() {
    let (_instance, device) = open_device();
    let (target, view) = color_target(&device);
    let readback = readback_buffer(&device, TARGET_BYTES * 3);
    let whole = Rect2d::from_size(TARGET.width, TARGET.height);
    let first = clear_pass(view, CLEAR, LoadOp::Clear, whole);
    let second = clear_pass(view, OTHER, LoadOp::Load, whole);
    let third = clear_pass(view, OTHER, LoadOp::Clear, whole);
    let range = ImageSubresourceRange::all(Format::Rgba8Unorm);
    let to_source = |encoder: &mut dyn CommandEncoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::ColorAttachment,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
    };
    let to_attachment = |encoder: &mut dyn CommandEncoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::TransferSrc,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
    };

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::Undefined,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
        for (index, pass) in [&first, &second, &third].into_iter().enumerate() {
            if index > 0 {
                to_attachment(encoder);
            }
            encoder.begin_render_pass(&pass.desc());
            encoder.end_render_pass();
            to_source(encoder);
            encoder.copy_image_to_buffer(&whole_image_copy(
                readback,
                (index * TARGET_BYTES) as u64,
                target,
            ));
        }
    });

    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: (TARGET_BYTES * 3) as u64,
            after: None,
        })
        .expect("a readback of the whole buffer");
    let bytes = drain(&device, request, TARGET_BYTES * 3);
    assert_eq!(
        &bytes[..TARGET_BYTES],
        expected(CLEAR_TEXEL),
        "pass 1 cleared"
    );
    assert_eq!(
        &bytes[TARGET_BYTES..TARGET_BYTES * 2],
        expected(CLEAR_TEXEL),
        "LoadOp::Load overwrote the attachment with its own clear value"
    );
    assert_eq!(
        &bytes[TARGET_BYTES * 2..],
        expected(OTHER_TEXEL),
        "LoadOp::Clear did not replace what LoadOp::Load preserved"
    );

    device.destroy_readback(request);
    device.destroy_buffer(readback);
    device.destroy_image_view(view);
    device.destroy_image(target);
}

/// **A clear honours the render area, which is Vulkan's semantic and not
/// Metal's.**
///
/// `crcbl-mtl` documents the opposite: a Metal `loadAction` clears the whole
/// attachment whatever the pass's area. D3D12's clears take a rectangle
/// list, so this backend passes the area through — and that is a claim worth
/// an assertion rather than a sentence, because a backend that dropped the
/// rectangle would clear everything and pass all the rest of these tests.
///
/// The falsifying value is the right-hand half: it must still hold the
/// colour the *first* pass wrote.
#[test]
#[ignore = "needs a real D3D12 device; run tests/run-dx12-e2e.sh"]
fn a_clear_covers_the_render_area_and_leaves_the_rest_alone() {
    let (_instance, device) = open_device();
    let (target, view) = color_target(&device);
    let readback = readback_buffer(&device, TARGET_BYTES);
    let half = TARGET.width / 2;
    let whole = clear_pass(
        view,
        OTHER,
        LoadOp::Clear,
        Rect2d::from_size(TARGET.width, TARGET.height),
    );
    // `LoadOp::Clear` over half the attachment. D3D12 has no load op — the
    // clear *is* a `ClearRenderTargetView` with a rectangle list — so this
    // is the call whose rectangle the assertion below is about.
    let left = clear_pass(
        view,
        CLEAR,
        LoadOp::Clear,
        Rect2d::from_size(half, TARGET.height),
    );
    let range = ImageSubresourceRange::all(Format::Rgba8Unorm);

    run(&device, |encoder| {
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::Undefined,
                ResourceState::ColorAttachment,
            )],
            ..Barriers::default()
        });
        encoder.begin_render_pass(&whole.desc());
        encoder.end_render_pass();
        encoder.begin_render_pass(&left.desc());
        encoder.end_render_pass();
        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                target,
                range,
                ResourceState::ColorAttachment,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
        encoder.copy_image_to_buffer(&whole_image_copy(readback, 0, target));
    });

    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: TARGET_BYTES as u64,
            after: None,
        })
        .expect("a readback");
    let bytes = drain(&device, request, TARGET_BYTES);
    let row = TARGET.width as usize * 4;
    let split = half as usize * 4;
    for y in 0..TARGET.height as usize {
        let start = y * row;
        assert_eq!(
            &bytes[start..start + 4],
            &CLEAR_TEXEL,
            "row {y}: the second pass did not clear inside its render area"
        );
        assert_eq!(
            &bytes[start + split..start + split + 4],
            &OTHER_TEXEL,
            "row {y}: the second pass cleared outside its render area, so the rectangle was \
             dropped"
        );
    }

    device.destroy_readback(request);
    device.destroy_buffer(readback);
    device.destroy_image_view(view);
    device.destroy_image(target);
}
