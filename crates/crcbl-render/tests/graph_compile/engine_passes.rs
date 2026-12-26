//! Engine pass shader artifacts, write-target memory and page declarations.

use super::{EXTENT, Harness};
use crcbl_hal::null::NullInstance;
use crcbl_hal::{DeviceDesc, Format, Instance, QueueKind, ResourceState};
use crcbl_render::graph::RenderGraph;
use crcbl_render::texture::UploadBatch;
use crcbl_render::transient::TransientPool;

/// Every shader module the engine's own passes create is offered every
/// artifact format that module *has*.
///
/// `crcbl_hal::shader`'s contract is that a caller supplies every format it
/// holds and the backend picks. Nothing about a Vulkan run can check that: a
/// call site that quietly stopped passing its WGSL renders exactly the same on
/// `crcbl-vk`, and only a backend that reads the WGSL — which needs a GPU, or a
/// browser — would notice. That is precisely how the WGSL artifacts sat unused
/// until `ShaderModuleDesc` had somewhere to carry them. This runs with no ICD,
/// no driver and no GPU.
///
/// # DXIL is a list, so a two-stage module offers it like any other format
///
/// A DXIL container holds exactly one entry point — `dxc` compiles a single
/// `-E`, and a D3D12 pipeline takes one blob per stage — so
/// `ShaderModuleDesc::dxil` carries a container *per entry point* and a
/// graphics module offers both of its own. Every module here therefore offers
/// all four formats, and a `sources` short of that is a call site that dropped
/// one.
///
/// What this cannot see is whether those containers *cover the stages the
/// pipeline names*: the recorder keeps which formats were offered, not which
/// entry points. That half is checked where it can be — the null backend
/// refuses a stage whose entry point has no container, so each `new` below
/// returning at all is the assertion.
#[test]
fn the_engine_passes_offer_every_shader_artifact_they_have() {
    use crcbl_hal::ShaderSources;

    let harness = Harness::open();
    let renderer = crcbl_render::ForwardRenderer::new(
        harness.device.as_ref(),
        harness.queue,
        Format::Rgba8UnormSrgb,
    )
    .expect("the null backend accepts every descriptor");
    renderer.destroy(harness.device.as_ref());
    // The sprite and UI passes are built by a caller rather than by the forward
    // renderer, and they create the other two graphics modules — so they are
    // built here too, or half the engine's call sites would go unchecked.
    let sprites = crcbl_render::SpriteRenderer::new(
        harness.device.as_ref(),
        harness.queue,
        Format::Rgba8UnormSrgb,
    )
    .expect("the null backend accepts every descriptor");
    sprites.destroy(harness.device.as_ref());
    let ui = crcbl_render::UiRenderer::new(
        harness.device.as_ref(),
        harness.queue,
        Format::Rgba8UnormSrgb,
    )
    .expect("the null backend accepts every descriptor");
    ui.destroy(harness.device.as_ref());

    let created = harness.recorder.shader_modules_created();
    assert!(
        !created.is_empty(),
        "the engine's passes created no shader modules at all"
    );
    for (label, sources) in &created {
        let name = label.as_deref().unwrap_or("<unlabelled>");
        assert_eq!(
            *sources,
            ShaderSources::all(),
            "{name}: offered only {sources}"
        );
    }
    // Every shader the engine draws or dispatches with, by the label its
    // creator gives it, so a pass that stopped creating its module at all is a
    // failure rather than a shorter list nothing looks at.
    for expected in [
        "mesh.slang",
        "tonemap.slang",
        "sprite.slang",
        "ui.slang",
        "cull",
        "draw_gen",
        "clear_counters",
    ] {
        assert!(
            created
                .iter()
                .any(|(label, _)| label.as_deref() == Some(expected)),
            "no module labelled `{expected}` was created; got {created:?}"
        );
    }
}

/// **No buffer the draw generation lets a shader write is host-visible.**
///
/// D3D12 has no unordered-access view of an upload-heap resource at all: the
/// heap refuses `ALLOW_UNORDERED_ACCESS` at creation and pins the resource to
/// `GENERIC_READ` for its lifetime, so a writable binding onto one is a
/// descriptor `crcbl-dx12` refuses — and refusing it is the good outcome, since
/// the alternative is a lost device. It has cost the WARP leg twice: the
/// draw-generation counters, which were host-visible so the CPU could zero them
/// before the frame, and then the LOD hysteresis state, which was host-visible
/// so the CPU could zero it once at build.
///
/// # What this still adds now the seam refuses the class
///
/// [`MemoryLocation`](crcbl_hal::MemoryLocation) states the rule and
/// [`create_bind_group`](crcbl_hal::Device::create_bind_group) enforces it, so
/// every buffer below would also fail `DrawGen::new` on any backend — the null
/// one included. That covers the two devices this cost, and it covers them from
/// a `read_only: false` in a **layout**.
///
/// This asserts the other end: that the *buffer* is device-local, whoever binds
/// it and however the binding is declared. `read_only` is an assertion about
/// what the shader does, not something anything checks against the shader, so a
/// slot mislabelled `read_only: true` over a `RWStructuredBuffer` is a layout
/// the seam believes and D3D12 still dies on. That is the gap this covers, and
/// it is why the list below is the buffers a shader writes rather than the
/// bindings a layout calls writable.
///
/// # What the assertion actually reads
///
/// The null backend materialises bytes for a mappable buffer and none for a
/// device-local one, so a **non-empty** `buffer_bytes` is host visibility
/// itself rather than a proxy for it. `Some` is asserted too: a handle the
/// recorder never saw would otherwise pass by naming nothing.
///
/// The list is every buffer [`DrawGen`] hands out that a shader writes into,
/// and it is written out one call at a time on purpose — a loop over an
/// accessor that gained a buffer would silently not cover it, which is the
/// failure that produced this test.
#[test]
fn nothing_the_draw_generation_lets_a_shader_write_is_host_visible() {
    use crcbl_hal::{BufferDesc, BufferHandle, BufferUsage, MemoryLocation};
    use crcbl_render::{DrawGen, DrawGenDesc, DrawGenPipelines};

    let harness = Harness::open();
    let device = harness.device.as_ref();
    let input = |label: &str| {
        device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size: 1024,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::HostUpload,
            })
            .expect("the null backend always allocates")
    };
    // The pools a real renderer would hand over. Host-visible, and legitimately
    // so — every one is read-only where a shader names it, which is the half of
    // the rule this test must not be read as forbidding.
    let instances = [input("instances 0"), input("instances 1")];
    let mesh_table = input("mesh table");

    let mut uploads = UploadBatch::new(device, harness.queue, "writable buffers");
    let pipelines = DrawGenPipelines::new(device, false, &mut || {})
        .expect("the null backend builds the pipelines");
    let draws = DrawGen::new(
        device,
        &mut uploads,
        &pipelines,
        &DrawGenDesc {
            label: Some("writable buffers"),
            instances: &instances,
            mesh_table,
            bucket_meshes: &[0],
            bucket_modes: &[0],
            bucket_clusters: &[4],
            bucket_cluster_bases: &[0],
            // One mesh, no hierarchy: what the hysteresis state is *sized* by is
            // not what this asserts about it, and a flat record keeps the
            // fixture to the one thing under test.
            mesh_levels: &[crcbl_shaders::level_select::MeshLevels::FLAT],
            level_groups: &[],
            level_meshes: &[0],
            instance_capacity: 64,
            hidden_view: 0,
            mode: crcbl_shaders::draw_gen::DrawMode::Plain,
            task_lanes: 0,
        },
    )
    .expect("the null backend accepts every descriptor");
    uploads.submit().expect("the hysteresis state fills");

    let device_local = |label: &str, buffer: BufferHandle| {
        let bytes = harness
            .recorder
            .buffer_bytes(buffer)
            .unwrap_or_else(|| panic!("{label} names no buffer this recorder created"));
        assert!(
            bytes.is_empty(),
            "{label} is host-visible ({} mappable bytes), and a shader writes it: D3D12 has no \
             unordered-access view of an upload-heap resource, so this is a lost device on WARP",
            bytes.len()
        );
    };
    // Six accessors, four buffers: `visible`/`runs` are one and
    // `counts`/`mesh_args` are one, since the draw-argument pass came down to the
    // eight storage bindings WebGPU guarantees. Every one is still asked, because
    // what this checks is a property of the *accessor*'s buffer — and a later
    // split back into six would then be covered without an edit here.
    for frame in 0..instances.len() {
        device_local(&format!("visible {frame}"), draws.visible(frame));
        device_local(&format!("cull stats {frame}"), draws.visible_count(frame));
        device_local(&format!("bucket runs {frame}"), draws.runs(frame));
        device_local(&format!("draw args {frame}"), draws.args(frame));
        device_local(&format!("draw counts {frame}"), draws.counts(frame));
        device_local(
            &format!("mesh dispatch args {frame}"),
            draws.mesh_args(frame),
        );
    }
    // Not per frame, and the one that took the device down: it carries a
    // decision from one frame into the next, so there is one of it.
    device_local("lod group state", draws.group_state());

    draws.destroy(device);
    DrawGenPipelines::release(pipelines, device);
    for buffer in instances {
        device.destroy_buffer(buffer);
    }
    device.destroy_buffer(mesh_table);
}

/// **Nor is any buffer the forward renderer's own mesh stages write**, which is
/// the other half of the same rule and a different owner.
///
/// [`nothing_the_draw_generation_lets_a_shader_write_is_host_visible`] covers
/// what [`DrawGen`](crcbl_render::DrawGen) hands out. The cut-recording buffers
/// are `ForwardRenderer`'s, written by `mesh_cluster.slang`'s amplification
/// stage rather than by a compute pass, and there is one per frame for the
/// colour pass plus one per (cascade, frame) for the shadow LOD bias — a set
/// that grew with that slice and that the D3D12 refusal would meet as a lost
/// device on WARP.
///
/// The renderer only creates them where it has an amplification stage, so this
/// asks the null backend for one: `NullInstance::gpu_driven` reports no mesh
/// stage at all, and on that preset there would be nothing here to check and the
/// test would pass by finding nothing.
#[test]
fn nothing_the_forward_renderer_lets_a_mesh_stage_write_is_host_visible() {
    use crcbl_hal::{AdapterId, Features};

    let mut caps = NullInstance::gpu_driven()
        .adapter_caps(crcbl_hal::AdapterId(0))
        .expect("the adapter describes itself");
    caps.features |= Features::MESH_SHADER | Features::TASK_SHADER;
    let instance = NullInstance::new(caps);
    let recorder = instance.recorder();
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("forward selection buffers"),
            optional_features: caps.features,
            ..DeviceDesc::for_adapter(AdapterId(0))
        })
        .expect("the null backend always opens");
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    let renderer =
        crcbl_render::ForwardRenderer::new(device.as_ref(), queue, Format::Rgba8UnormSrgb)
            .expect("the null backend accepts every descriptor");
    assert!(
        renderer.culls_clusters(),
        "this device reports no amplification stage, so there are no cut buffers here and \
         this test checks nothing"
    );

    let mut checked = 0usize;
    let mut device_local = |label: String, buffer: crcbl_hal::BufferHandle| {
        let bytes = recorder
            .buffer_bytes(buffer)
            .unwrap_or_else(|| panic!("{label} names no buffer this recorder created"));
        assert!(
            bytes.is_empty(),
            "{label} is host-visible ({} mappable bytes), and a mesh stage writes it: D3D12 \
             has no unordered-access view of an upload-heap resource, so this is a lost \
             device on WARP",
            bytes.len()
        );
        checked += 1;
    };
    // The whole ring, walked until it ends rather than up to a length taken from
    // somewhere else — and every cascade of every slot in it, because the
    // cascades are where this slice added buffers.
    let mut frames = 0usize;
    while let Some(selection) = renderer.cluster_selection(frames) {
        device_local(format!("cluster selection {frames}"), selection);
        for cascade in 0..crcbl_render::shadow::CASCADES {
            device_local(
                format!("shadow selection {cascade} {frames}"),
                renderer
                    .shadow_selection(frames, cascade)
                    .unwrap_or_else(|| {
                        panic!("cascade {cascade} records no cut on frame {frames}")
                    }),
            );
        }
        frames += 1;
    }
    assert!(
        frames > 1,
        "the renderer handed out {frames} frame(s) of cut buffers, which is not a ring — \
         and a ring of none would have made every assertion above vacuous"
    );
    assert_eq!(
        checked,
        frames * (1 + crcbl_render::shadow::CASCADES),
        "one cut buffer per frame for the colour pass and one per cascade beside it"
    );

    renderer.destroy(device.as_ref());
}

/// **The forward renderer declares the base-colour page it samples**, so a
/// caller that writes a page layer gets the graph to order its write against the
/// draws that read it.
///
/// `ForwardRenderer::add_passes` used to bind the page through a descriptor
/// built at start-up and never mention it to the graph. Everything still drew,
/// because a page nothing writes never leaves `ShaderRead` — and that is exactly
/// what made the gap invisible. A caller copying a render-to-texture view into
/// one of its layers had **no declared ordering at all** between its copy and
/// the passes sampling the page: the graph had never heard of the image the
/// draws read, so there was nothing for it to put a barrier between.
/// `apps/lantern` only escaped it by scheduling its copy at the very tail of the
/// frame, which its own comments called the reason it worked.
///
/// The observable is the writing pass placed *first*, which is the arrangement
/// that has no accidental answer. Against the old behaviour the copy still
/// reaches its own layout — the import's `initial` alone produces that — and
/// then **nothing else in the frame touches the page**: every geometry pass
/// samples an image the graph left in `TransferDst`, and the only transition
/// back to `ShaderRead` is the trailing one, after every draw has already run.
/// With the declaration there is a second barrier in front of the first pass
/// that binds the page, and no trailing one, because the frame now ends where
/// the import says it must.
#[test]
fn the_forward_renderer_declares_the_page_its_materials_sample() {
    let harness = Harness::open();
    let mut pool = TransientPool::new();
    let format = Format::Rgba8UnormSrgb;
    let mut renderer =
        crcbl_render::ForwardRenderer::new(harness.device.as_ref(), harness.queue, format)
            .expect("the null backend accepts every descriptor");
    renderer
        .begin_frame(
            harness.device.as_ref(),
            &crcbl_render::Camera::default(),
            &crcbl_render::DirectionalLight::default(),
            EXTENT,
        )
        .expect("the frame's uniforms are written");

    let mut graph = RenderGraph::new(harness.queue);
    let target = graph.import_image("swapchain", harness.target(format));
    // The page as the renderer declares it — the whole point of handing that
    // declaration out, and what makes this one node rather than two.
    let page = graph.import_image(
        crcbl_render::ForwardRenderer::BASE_COLOR_PAGE_LABEL,
        renderer.base_color_page_import(),
    );
    // **Before the draws**, which is the arrangement the tail-of-the-frame copy
    // in `apps/lantern` is not: nothing but a declared read can order this
    // against the passes below.
    graph
        .add_copy_pass("feed-the-page")
        .use_image(page, ResourceState::TransferDst)
        .execute(|_| {});
    renderer.add_passes(&mut graph, &pool, target, EXTENT);

    let compiled = graph.compile(&pool).expect("a legal frame");

    // Every barrier in the frame that names the page, with the pass it sits in
    // front of. Collected rather than indexed, so this says "one, here" instead
    // of asserting a pass number that moves whenever a pass is added.
    let page_barriers: Vec<(&str, ResourceState, ResourceState)> = compiled
        .passes()
        .iter()
        .flat_map(|pass| {
            pass.barriers()
                .images
                .iter()
                .filter(|barrier| barrier.image == page)
                .map(|barrier| (pass.label(), barrier.from, barrier.to))
        })
        .collect();
    assert_eq!(
        page_barriers,
        vec![
            (
                "feed-the-page",
                ResourceState::ShaderRead,
                ResourceState::TransferDst
            ),
            (
                "shadow",
                ResourceState::TransferDst,
                ResourceState::ShaderRead
            ),
        ],
        "the first is the copy reaching its own layout, which the import\'s \
         `initial` alone produces and which the old behaviour had too. **The \
         second is the change**: the copy left the page in `TransferDst`, so the \
         first pass that binds it is where the graph has to bring it back — and \
         one barrier serves all three, because the two after it find the page \
         already readable"
    );
    assert!(
        compiled
            .final_barriers()
            .images
            .iter()
            .all(|barrier| barrier.image != page),
        "the frame's last access left the page in `ShaderRead`, which is what the \
         import declared it must end in: {:?}",
        compiled.final_barriers()
    );

    // Which passes actually declared the read — the barrier above can only show
    // the first of them, and a declaration dropped from either of the other two
    // is a bound descriptor the graph does not know about. The dump is the only
    // place a compiled pass's access list is legible.
    let dump = compiled.dump();
    let mut declaring: Vec<&str> = Vec::new();
    let mut current = "";
    for line in dump.lines() {
        if let Some(rest) = line.split(" pass \"").nth(1) {
            current = rest.split('"').next().unwrap_or_default();
        } else if line.trim_start().starts_with("image ")
            // A barrier line names the resource too, and is the transition
            // rather than the declaration that caused it.
            && !line.contains("->")
            && line.contains(crcbl_render::ForwardRenderer::BASE_COLOR_PAGE_LABEL)
        {
            declaring.push(current);
        }
    }
    assert_eq!(
        declaring,
        vec!["feed-the-page", "shadow", "depth-prepass", "forward"],
        "every pass whose bind group names the page declares it — the two \
         depth-only ones because a bound descriptor in the wrong layout is a \
         validation error whatever samples it, and the colour pass because it \
         genuinely reads it: {dump}"
    );

    let expected = compiled.barrier_batches().len();
    // Measured as a delta, unlike the `barriers` tests: this recorder also holds what
    // building the renderer recorded — the page upload alone is two barriers per
    // image — and a total would be counting those as the frame's.
    let before = harness.recorded_barriers().len();
    harness.record(|encoder| {
        compiled
            .execute(harness.device.as_ref(), &mut pool, encoder, None)
            .expect("execution succeeded");
    });
    assert_eq!(
        harness.recorded_barriers().len() - before,
        expected,
        "the stream the backend saw is the plan"
    );
    harness.recorder.assert_valid();
    pool.destroy(harness.device.as_ref());
    renderer.destroy(harness.device.as_ref());
}
