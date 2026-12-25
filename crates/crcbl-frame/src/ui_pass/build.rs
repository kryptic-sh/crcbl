//! Construction and teardown of [`UiRenderer`]: start-up texture uploads,
//! layouts, pipelines, per-frame buffers and rollback on partial failure.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource, BlendState, BufferDesc,
    BufferHandle, BufferUsage, ColorTargetState, ColorWrites, Device, FilterMode, Format,
    GraphicsPipelineDesc, GraphicsPipelineHandle, HalError, ImageViewType, MemoryLocation,
    PipelineLayoutDesc, PipelineLayoutHandle, PrimitiveState, QueueHandle, SampleType,
    SamplerAddressMode, SamplerDesc, SamplerHandle, ShaderEntry, ShaderModuleDesc, ShaderStages,
    check_portable_storage_buffers,
};

use crcbl_shaders::{Stage, UI};
use crcbl_ui::draw_list::Vertex2d;
use crcbl_ui::font::atlas::{GLYPH_MAX_PAGES, GLYPH_PAGE_SIZE, GLYPH_RASTER_BUDGET, GlyphAtlas};
use crcbl_ui::font::color::ColorGlyphCache;
use crcbl_ui::image::{ImageAtlas, PAGE_SIZE};
use crcbl_ui::text::FontAtlas;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::texture::{
    ClearedTextureDesc, PendingUpload, TexturePatch, UploadBatch, UploadedTexture,
};

use super::opacity::LAYER_FORMAT;
use super::textures::TextureGroups;
use super::{
    CONSTANTS_BINDING, CONSTANTS_UNIFORM_BYTES, FRAMES_IN_FLIGHT, FrameTextures,
    GLYPH_PAGES_BINDING, IMAGE_ATLAS_BINDING, IMAGE_FORMAT, IMAGE_SAMPLER_BINDING,
    INITIAL_RING_BYTES, UiRenderer, frame_entries,
};

impl UiRenderer {
    /// Creates the UI pipeline, glyph atlas, and per-frame geometry buffers.
    ///
    /// `target_format` must be the format of the image the pass composites
    /// onto — normally the swapchain's, which is `Bgra8UnormSrgb` on most
    /// desktop platforms. Under dynamic rendering the pipeline's colour-target
    /// format is checked against the attachment at pass-begin time rather than
    /// at creation, so a pipeline built for the wrong one fails the frame, not
    /// the constructor. `crcbl_render`'s `ForwardRenderer::new` takes it for
    /// the same reason.
    ///
    /// The atlas is uploaded immediately via a staging copy. The image atlas
    /// starts empty; [`with_images`](Self::with_images) starts it with pictures
    /// already registered.
    ///
    /// The upload is submitted to `queue` and not waited for, so `queue` must
    /// be the device's [`QueueKind::Graphics`](crcbl_hal::QueueKind::Graphics) queue — the one frames are
    /// submitted to, and the one the build refuses anything else for: queue
    /// order is what puts the copies before the first frame that samples them
    /// — see [`PendingUpload`]. Its staging is released by the first
    /// [`begin_frame`](Self::begin_frame) after the copies have run.
    ///
    /// This pass asks for no device feature of its own — its constants are a
    /// uniform buffer, which every target has — so a browser and a native
    /// Vulkan device build the same pipeline from the same artifact.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] for a `queue` that is not the device's
    /// graphics queue, before anything is created, and [`HalError`] from any
    /// seam call. A failure part-way through releases everything already
    /// created, so a caller that retries or exits leaves nothing behind.
    pub fn new(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
    ) -> Result<Self, HalError> {
        Self::with_images(device, queue, target_format, ImageAtlas::new())
    }

    /// [`new`](Self::new), with `images` as the image atlas: the pictures
    /// registered in it are uploaded with the page, at start-up, rather than
    /// copied in a frame.
    ///
    /// For art that is always on screen from the first frame — the engine's
    /// menu skin is registered this way by `crcbl_render`'s `UiRenderer`. A
    /// picture registered later through [`images_mut`](Self::images_mut) works
    /// too, one frame's copy later.
    ///
    /// # Errors
    ///
    /// As [`new`](Self::new).
    pub fn with_images(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        images: ImageAtlas,
    ) -> Result<Self, HalError> {
        Self::with_ring(device, queue, target_format, images, FRAMES_IN_FLIGHT)
    }

    /// [`with_images`](Self::with_images), keeping `frames_in_flight` frames
    /// of buffers in flight instead of [`FRAMES_IN_FLIGHT`].
    ///
    /// For a program presenting through a frame ring of its own depth, such as
    /// a `crcbl_app` presenter opened with a deeper `frames_in_flight`: this
    /// pass must be at least that deep, or it rewrites a slot the device may
    /// still be reading.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] for a ring of no frames, and otherwise
    /// as [`new`](Self::new).
    pub fn with_ring(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        images: ImageAtlas,
        frames_in_flight: usize,
    ) -> Result<Self, HalError> {
        if frames_in_flight == 0 {
            return Err(HalError::InvalidDescriptor(
                "a UI pass needs at least one frame of buffers in flight".to_string(),
            ));
        }
        // Enforced rather than documented: the start-up upload is not waited
        // for, and only the frames' own queue orders its copies before them.
        crate::texture::require_frame_queue(device, queue, "a UI pass")?;
        let mut rollback = Rollback::default();
        match Self::build(
            device,
            queue,
            target_format,
            images,
            frames_in_flight,
            &mut rollback,
        ) {
            Ok(renderer) => Ok(renderer),
            Err(error) => {
                rollback.run(device);
                Err(error)
            }
        }
    }

    /// The body of [`UiRenderer::with_images`], recording what it has created
    /// into `rollback` as it goes.
    fn build(
        device: &dyn Device,
        queue: QueueHandle,
        target_format: Format,
        mut images: ImageAtlas,
        frames_in_flight: usize,
        rollback: &mut Rollback,
    ) -> Result<Self, HalError> {
        // Every texture below is recorded into one batch and submitted, with
        // no wait, once the last of them is. A frame samples them later on the
        // same queue, which is all the ordering they need; see `PendingUpload`.
        let mut uploads = UploadBatch::new(device, queue, "ui textures");

        let pages = build_page_textures(device, &mut uploads, &mut images, rollback)?;
        let layouts = build_layouts(device, rollback)?;
        let blank = build_blank(device, uploads, layouts.texture_layout, rollback)?;
        let frames = build_frame_buffers(
            device,
            frames_in_flight,
            layouts.bind_group_layout,
            &pages,
            rollback,
        )?;
        let pipelines = build_pipelines(
            device,
            layouts.bind_group_layout,
            layouts.texture_layout,
            target_format,
            rollback,
        )?;

        Ok(Self {
            pipeline_layout: pipelines.pipeline_layout,
            pipeline: pipelines.pipeline,
            composite_pipeline: pipelines.composite_pipeline,
            layer_pipelines: pipelines.layer_pipelines,
            bind_group_layout: layouts.bind_group_layout,
            atlas: pages.atlas,
            atlas_sampler: pages.atlas_sampler,
            images,
            image_page: pages.image_page,
            image_sampler: pages.image_sampler,
            image_staging: vec![None; frames_in_flight],
            image_upload: None,
            image_recorded: Arc::new(AtomicBool::new(false)),
            glyphs: pages.glyphs,
            glyph_pages: pages.glyph_pages,
            glyph_staging: vec![Vec::new(); frames_in_flight],
            glyph_uploads: Vec::new(),
            glyph_recorded: Arc::new(AtomicBool::new(false)),
            colors: ColorGlyphCache::new(),
            texture_layout: layouts.texture_layout,
            blank: blank.blank,
            blank_group: blank.blank_group,
            texture_groups: TextureGroups::new(frames_in_flight),
            last_texture_runs: vec![Vec::new(); frames_in_flight],
            last_groups: vec![Vec::new(); frames_in_flight],
            frame_groups: frames.frame_groups,
            vertex_buffers: frames.vertex_buffers,
            index_buffers: frames.index_buffers,
            frame: 0,
            frames_in_flight,
            constant_buffers: frames.constant_buffers,
            vertex_capacity: frames.vertex_capacity,
            index_capacity: frames.index_capacity,
            last_vertex_count: frames.last_vertex_count,
            last_index_count: frames.last_index_count,
            last_overlay_index: frames.last_overlay_index,
            target_format,
            startup: rollback
                .startup
                .take()
                .expect("submitted above, and only `run` takes it"),
            destroyed: false,
        })
    }

    /// Destroys all GPU resources.
    ///
    /// The device must be idle. The start-up upload is waited for first all
    /// the same, so a renderer destroyed before any frame — whose upload
    /// nothing else has waited for — does not destroy its textures under
    /// their own copies.
    pub fn destroy(mut self, device: &dyn Device) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        if let Err(error) = self.startup.wait(device) {
            crcbl_core::log::warn!(
                "UiRenderer::destroy: the start-up upload's wait failed ({error}); its staging \
                 buffers are leaked rather than freed under the GPU"
            );
        }
        for bg in self.frame_groups.drain(..) {
            device.destroy_bind_group(bg);
        }
        for vb in self.vertex_buffers.drain(..) {
            device.destroy_buffer(vb);
        }
        for ib in self.index_buffers.drain(..) {
            device.destroy_buffer(ib);
        }
        for cb in self.constant_buffers.drain(..) {
            device.destroy_buffer(cb);
        }
        for staging in self.image_staging.drain(..).flatten() {
            device.destroy_buffer(staging);
        }
        for staging in self.glyph_staging.drain(..).flatten() {
            device.destroy_buffer(staging);
        }
        self.texture_groups.destroy(device);
        device.destroy_bind_group(self.blank_group);
        self.blank.destroy(device);
        self.glyph_pages.destroy(device);
        device.destroy_sampler(self.atlas_sampler);
        self.atlas.destroy(device);
        device.destroy_sampler(self.image_sampler);
        self.image_page.destroy(device);
        device.destroy_graphics_pipeline(self.pipeline);
        device.destroy_graphics_pipeline(self.composite_pipeline);
        for pipeline in self.layer_pipelines {
            device.destroy_graphics_pipeline(pipeline);
        }
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group_layout(self.bind_group_layout);
        device.destroy_bind_group_layout(self.texture_layout);
    }
}

impl Drop for UiRenderer {
    fn drop(&mut self) {
        if !self.destroyed {
            crcbl_core::log::warn!(
                "UiRenderer dropped without calling destroy() — GPU resources leaked"
            );
        }
    }
}

/// What a partly-built [`UiRenderer`] has to give back.
///
/// `build` creates a dozen objects with `?` between them and the seam's
/// `destroy_*` is explicit, so a failure half way through would otherwise leak
/// everything created before it — a glyph atlas and two rings per failed
/// start-up. `crcbl_render::forward` carries the same shape for the same reason.
#[derive(Default)]
struct Rollback {
    buffers: Vec<BufferHandle>,
    bind_groups: Vec<BindGroupHandle>,
    bind_group_layouts: Vec<BindGroupLayoutHandle>,
    pipeline_layouts: Vec<PipelineLayoutHandle>,
    pipelines: Vec<GraphicsPipelineHandle>,
    samplers: Vec<SamplerHandle>,
    textures: Vec<UploadedTexture>,
    /// The textures' upload, once submitted: waited for before they go.
    startup: Option<PendingUpload>,
}

impl Rollback {
    /// Releases everything, in the same dependency order as
    /// [`UiRenderer::destroy`].
    fn run(mut self, device: &dyn Device) {
        if let Some(mut startup) = self.startup.take()
            && let Err(error) = startup.wait(device)
        {
            crcbl_core::log::warn!(
                "UiRenderer: the start-up upload's wait failed ({error}) while rolling back a \
                 failed build; its staging buffers are leaked rather than freed under the GPU"
            );
        }
        for handle in self.bind_groups {
            device.destroy_bind_group(handle);
        }
        for handle in self.buffers {
            device.destroy_buffer(handle);
        }
        for handle in self.samplers {
            device.destroy_sampler(handle);
        }
        for texture in self.textures {
            texture.destroy(device);
        }
        for handle in self.pipelines {
            device.destroy_graphics_pipeline(handle);
        }
        for handle in self.pipeline_layouts {
            device.destroy_pipeline_layout(handle);
        }
        for handle in self.bind_group_layouts {
            device.destroy_bind_group_layout(handle);
        }
    }
}

fn entry(shader: &crcbl_shaders::Shader, stage: Stage) -> Result<&'static str, HalError> {
    shader.entry_point(stage).ok_or_else(|| {
        HalError::ShaderCompilation(format!(
            "{}.slang exposes no unambiguous {stage:?} entry point",
            shader.name()
        ))
    })
}

/// The page textures a renderer owns, with the samplers they are sampled
/// through and the glyph atlas that rasterises into them.
struct PageTextures {
    atlas: UploadedTexture,
    atlas_sampler: SamplerHandle,
    image_page: UploadedTexture,
    image_sampler: SamplerHandle,
    glyphs: GlyphAtlas,
    glyph_pages: UploadedTexture,
}

/// The bind group layouts every bind group and pipeline is built from.
struct Layouts {
    bind_group_layout: BindGroupLayoutHandle,
    texture_layout: BindGroupLayoutHandle,
}

/// The transparent 1×1 texture and the bind group naming it.
struct BlankTexture {
    blank: UploadedTexture,
    blank_group: BindGroupHandle,
}

/// One frame in flight's ring buffers, bind group and tracked geometry state.
struct FrameBuffers {
    frame_groups: Vec<BindGroupHandle>,
    vertex_buffers: Vec<BufferHandle>,
    index_buffers: Vec<BufferHandle>,
    constant_buffers: Vec<BufferHandle>,
    last_vertex_count: Vec<usize>,
    last_index_count: Vec<usize>,
    last_overlay_index: Vec<usize>,
    vertex_capacity: Vec<u64>,
    index_capacity: Vec<u64>,
}

/// The pipeline layout and the four pipelines built from one shader module.
struct Pipelines {
    pipeline_layout: PipelineLayoutHandle,
    pipeline: GraphicsPipelineHandle,
    composite_pipeline: GraphicsPipelineHandle,
    layer_pipelines: [GraphicsPipelineHandle; 2],
}

/// Uploads the glyph atlas, image atlas page and glyph pages, with their
/// samplers, recording each into `rollback`.
fn build_page_textures(
    device: &dyn Device,
    uploads: &mut UploadBatch<'_>,
    images: &mut ImageAtlas,
    rollback: &mut Rollback,
) -> Result<PageTextures, HalError> {
    let atlas = FontAtlas::built_in();
    let (atlas_w, atlas_h, atlas_pixels) = atlas.glyph_bitmap();

    // Upload glyph atlas texture via staging.
    let atlas = uploads.texture(
        "ui glyph atlas",
        Format::R8Unorm,
        (atlas_w, atlas_h),
        &[&[&atlas_pixels]],
        ImageViewType::D2,
    )?;
    rollback.textures.push(atlas);

    let atlas_sampler = device.create_sampler(&SamplerDesc {
        label: Some("ui glyph atlas"),
        mag_filter: FilterMode::Nearest,
        min_filter: FilterMode::Nearest,
        mip_filter: FilterMode::Nearest,
        address_mode: [SamplerAddressMode::ClampToEdge; 3],
        ..SamplerDesc::default()
    })?;
    rollback.samplers.push(atlas_sampler);

    // The image atlas's page, created once, at start-up — zeroed on the GPU
    // with only the caller's registered rectangle staged from the host, and
    // legal here for the same reason as the glyphs. What changes later is
    // copied inside a frame; see the module docs.
    // Taken rather than read: the rectangle is on the GPU once the page is,
    // so nothing is owed.
    let registered = images.take_dirty().map(|rect| (rect, images.region(rect)));
    let patches: Vec<TexturePatch<'_>> = registered
        .iter()
        .map(|(rect, pixels)| TexturePatch {
            layer: 0,
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            pixels,
        })
        .collect();
    let image_page = uploads.cleared_texture(&ClearedTextureDesc {
        label: "ui image atlas",
        format: IMAGE_FORMAT,
        width: PAGE_SIZE,
        height: PAGE_SIZE,
        layers: 1,
        view_type: ImageViewType::D2,
        patches: &patches,
    })?;
    rollback.textures.push(image_page);
    // Linear, for the shader's sharp-bilinear bend — see `ui.slang`.
    let image_sampler = device.create_sampler(&SamplerDesc {
        label: Some("ui image atlas"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mip_filter: FilterMode::Nearest,
        address_mode: [SamplerAddressMode::ClampToEdge; 3],
        ..SamplerDesc::default()
    })?;
    rollback.samplers.push(image_sampler);

    // The glyph pages: every page the atlas may open, empty, once — zeroed on
    // the GPU rather than sent from the host. What the atlas rasterises later
    // is copied inside a frame; see the module docs.
    let glyphs = GlyphAtlas::new(GLYPH_PAGE_SIZE, GLYPH_MAX_PAGES, GLYPH_RASTER_BUDGET);
    let glyph_pages = uploads.cleared_texture(&ClearedTextureDesc {
        label: "ui glyph pages",
        format: Format::R8Unorm,
        width: GLYPH_PAGE_SIZE,
        height: GLYPH_PAGE_SIZE,
        layers: GLYPH_MAX_PAGES as u32,
        view_type: ImageViewType::D2Array,
        patches: &[],
    })?;
    rollback.textures.push(glyph_pages);

    Ok(PageTextures {
        atlas,
        atlas_sampler,
        image_page,
        image_sampler,
        glyphs,
        glyph_pages,
    })
}

/// Creates the pass's two bind group layouts: set 0 for the frame group, set 1
/// for the renderer-owned texture a draw names.
fn build_layouts(device: &dyn Device, rollback: &mut Rollback) -> Result<Layouts, HalError> {
    // Bind group layout: atlas texture, sampler, vertex storage buffer, the
    // constants uniform buffer, the image atlas and its sampler, then the
    // glyph pages.
    let layout_entries = [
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
        BindGroupLayoutEntry {
            binding: 2,
            visibility: ShaderStages::VERTEX,
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: size_of::<Vertex2d>() as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        },
        BindGroupLayoutEntry {
            binding: CONSTANTS_BINDING,
            visibility: ShaderStages::VERTEX,
            // `dynamic: false`: one buffer per frame in flight, bound whole.
            // See this module's docs on why a dynamic offset would only ever
            // be zero here.
            kind: BindingKind::UniformBuffer { dynamic: false },
            count: 1,
            flags: BindingFlags::empty(),
        },
        BindGroupLayoutEntry {
            binding: IMAGE_ATLAS_BINDING,
            visibility: ShaderStages::FRAGMENT,
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                sample_type: SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        },
        BindGroupLayoutEntry {
            binding: IMAGE_SAMPLER_BINDING,
            visibility: ShaderStages::FRAGMENT,
            kind: BindingKind::Sampler { comparison: false },
            count: 1,
            flags: BindingFlags::empty(),
        },
        BindGroupLayoutEntry {
            binding: GLYPH_PAGES_BINDING,
            visibility: ShaderStages::FRAGMENT,
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2Array,
                sample_type: SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        },
    ];
    let layout_desc = BindGroupLayoutDesc {
        label: Some("ui pass"),
        entries: &layout_entries,
    };
    check_portable_storage_buffers(Some("ui"), &[&layout_desc])?;
    let bind_group_layout = device.create_bind_group_layout(&layout_desc)?;
    rollback.bind_group_layouts.push(bind_group_layout);

    // Set 1: the renderer-owned texture a `DrawList::texture` rectangle
    // samples, and the transparent 1×1 every other draw binds there.
    let texture_layout = device.create_bind_group_layout(&BindGroupLayoutDesc {
        label: Some("ui texture"),
        entries: &[BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::FRAGMENT,
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                sample_type: SampleType::Float,
            },
            count: 1,
            flags: BindingFlags::empty(),
        }],
    })?;
    rollback.bind_group_layouts.push(texture_layout);

    Ok(Layouts {
        bind_group_layout,
        texture_layout,
    })
}

/// Uploads the transparent 1×1 texture, submits the batch carrying every page
/// texture, and creates the texture's bind group.
fn build_blank(
    device: &dyn Device,
    mut uploads: UploadBatch<'_>,
    texture_layout: BindGroupLayoutHandle,
    rollback: &mut Rollback,
) -> Result<BlankTexture, HalError> {
    let blank = uploads.cleared_texture(&ClearedTextureDesc {
        label: "ui blank texture",
        format: Format::Rgba8Unorm,
        width: 1,
        height: 1,
        layers: 1,
        view_type: ImageViewType::D2,
        patches: &[],
    })?;
    rollback.textures.push(blank);
    rollback.startup = Some(uploads.submit_deferred()?);
    let blank_group = device.create_bind_group(&BindGroupDesc {
        label: Some("ui blank texture"),
        layout: texture_layout,
        entries: &[BindGroupEntry {
            binding: 0,
            array_index: 0,
            resource: BindingResource::ImageView(blank.view),
        }],
        variable_count: None,
    })?;
    rollback.bind_groups.push(blank_group);

    Ok(BlankTexture { blank, blank_group })
}

/// Creates the per-frame rings and the frame bind group naming each frame's
/// slice of them.
fn build_frame_buffers(
    device: &dyn Device,
    frames_in_flight: usize,
    bind_group_layout: BindGroupLayoutHandle,
    pages: &PageTextures,
    rollback: &mut Rollback,
) -> Result<FrameBuffers, HalError> {
    // Per-frame bind groups (atlas/sampler are static, the rest rotate)
    let mut frame_groups = Vec::with_capacity(frames_in_flight);
    let mut vertex_buffers = Vec::with_capacity(frames_in_flight);
    let mut index_buffers = Vec::with_capacity(frames_in_flight);
    let mut constant_buffers = Vec::with_capacity(frames_in_flight);
    let mut last_vertex_count = Vec::with_capacity(frames_in_flight);
    let mut last_index_count = Vec::with_capacity(frames_in_flight);
    let mut last_overlay_index = Vec::with_capacity(frames_in_flight);
    let mut vertex_capacity = Vec::with_capacity(frames_in_flight);
    let mut index_capacity = Vec::with_capacity(frames_in_flight);
    for _ in 0..frames_in_flight {
        let vb = device.create_buffer(&BufferDesc {
            label: Some("ui vertices"),
            size: INITIAL_RING_BYTES,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })?;
        rollback.buffers.push(vb);
        let ib = device.create_buffer(&BufferDesc {
            label: Some("ui indices"),
            size: INITIAL_RING_BYTES,
            usage: BufferUsage::INDEX,
            memory: MemoryLocation::HostUpload,
        })?;
        rollback.buffers.push(ib);
        let cb = device.create_buffer(&BufferDesc {
            label: Some("ui constants"),
            size: CONSTANTS_UNIFORM_BYTES,
            usage: BufferUsage::UNIFORM,
            memory: MemoryLocation::HostUpload,
        })?;
        rollback.buffers.push(cb);
        constant_buffers.push(cb);
        let bg = device.create_bind_group(&BindGroupDesc {
            label: Some("ui frame"),
            layout: bind_group_layout,
            entries: &frame_entries(
                FrameTextures {
                    glyphs: (pages.atlas.view, pages.atlas_sampler),
                    images: (pages.image_page.view, pages.image_sampler),
                    glyph_pages: pages.glyph_pages.view,
                },
                vb,
                cb,
            ),
            variable_count: None,
        })?;
        rollback.bind_groups.push(bg);
        vertex_buffers.push(vb);
        index_buffers.push(ib);
        frame_groups.push(bg);
        last_vertex_count.push(0);
        last_index_count.push(0);
        last_overlay_index.push(0);
        vertex_capacity.push(INITIAL_RING_BYTES);
        index_capacity.push(INITIAL_RING_BYTES);
    }

    Ok(FrameBuffers {
        frame_groups,
        vertex_buffers,
        index_buffers,
        constant_buffers,
        last_vertex_count,
        last_index_count,
        last_overlay_index,
        vertex_capacity,
        index_capacity,
    })
}

/// Creates the pipeline layout and the four UI pipelines.
fn build_pipelines(
    device: &dyn Device,
    bind_group_layout: BindGroupLayoutHandle,
    texture_layout: BindGroupLayoutHandle,
    target_format: Format,
    rollback: &mut Rollback,
) -> Result<Pipelines, HalError> {
    let set_layouts = [bind_group_layout, texture_layout];
    let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDesc {
        label: Some("ui"),
        bind_group_layouts: &set_layouts,
        // No range at all: the block arrives through the bind group, and a
        // backend without push constants must refuse a range rather than
        // drop the writes silently — which is exactly what the null backend
        // does, and is how the browser used to lose its HUD.
        push_constants: None,
    })?;
    rollback.pipeline_layouts.push(pipeline_layout);

    // Entry points resolved before the module exists: a manifest that
    // disagreed with the artifact would otherwise fail inside the descriptor
    // literal, with the module already created and nothing holding it.
    let vertex_entry = entry(&UI, Stage::Vertex)?;
    let fragment_entry = entry(&UI, Stage::Fragment)?;
    let ui_module = device.create_shader_module(&ShaderModuleDesc {
        label: Some("ui.slang"),
        spirv: UI.spirv(),
        wgsl: UI.wgsl(),
        msl: UI.msl(),
        // One container per entry point, both of them, in one module; see
        // `crcbl_render::forward`.
        dxil: &UI.dxil_containers(),
    })?;
    // Four pipelines of one shader: the draw list's own blend and the
    // premultiplied one a layer is blended back with, each for the target
    // and for a layer — dynamic rendering holds a pipeline to the format it
    // was built for. Built up front, so a frame that opens its first
    // opacity group creates nothing.
    let mut create = |label: &'static str, format: Format, blend: BlendState| {
        let targets = [ColorTargetState {
            format,
            blend: Some(blend),
            write_mask: ColorWrites::ALL,
        }];
        let pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some(label),
            layout: pipeline_layout,
            vertex: ShaderEntry {
                module: ui_module,
                entry_point: vertex_entry,
            },
            fragment: Some(ShaderEntry {
                module: ui_module,
                entry_point: fragment_entry,
            }),
            primitive: PrimitiveState::default(), // TriangleList, no culling
            depth_stencil: None,
            multisample: Default::default(),
            color_targets: &targets,
        })?;
        rollback.pipelines.push(pipeline);
        Ok::<_, HalError>(pipeline)
    };
    let created = [
        ("ui compositing", target_format, BlendState::alpha()),
        ("ui layer blend", target_format, BlendState::premultiplied()),
        ("ui layer", LAYER_FORMAT, BlendState::alpha()),
        (
            "ui nested layer blend",
            LAYER_FORMAT,
            BlendState::premultiplied(),
        ),
    ]
    .map(|(label, format, blend)| create(label, format, blend));
    device.destroy_shader_module(ui_module);
    let [
        pipeline,
        composite_pipeline,
        layer_pipeline,
        layer_composite_pipeline,
    ] = created;
    let (pipeline, composite_pipeline) = (pipeline?, composite_pipeline?);
    let (layer_pipeline, layer_composite_pipeline) = (layer_pipeline?, layer_composite_pipeline?);

    Ok(Pipelines {
        pipeline_layout,
        pipeline,
        composite_pipeline,
        layer_pipelines: [layer_pipeline, layer_composite_pipeline],
    })
}
