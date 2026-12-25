//! Per-frame upload, draw planning and render-graph pass recording for
//! [`UiRenderer`].

use crcbl_hal::{
    BindGroupDesc, BindGroupHandle, BindGroupLayoutHandle, BufferDesc, BufferHandle,
    BufferImageCopy, BufferUsage, ClearValue, CommandEncoder, Device, Extent3d, Format,
    GraphicsPipelineHandle, HalError, ImageAspect, ImageSubresourceLayers, ImageUsage, IndexFormat,
    LoadOp, MemoryLocation, Offset3d, PipelineLayoutHandle, ResourceState, StoreOp,
};

use crcbl_ui::draw_list::{ColorGlyphs, DrawList, QUAD_INDICES, Vertex2d};
use crcbl_ui::font::atlas::GLYPH_PAGE_SIZE;
use crcbl_ui::image::PAGE_SIZE;
use crcbl_ui::text::FontAtlas;

use core::ops::Range;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::counters::FrameCounters;
use crate::graph::{ImageId, ImportedImage, InitialClaim, PassContext, RenderGraph};
use crate::texture::stage_region;
use crate::transient::TransientImageDesc;

use super::opacity::{self, LAYER_FORMAT, QUAD_VERTEX_COUNT, Source, Target};
use super::textures::{TextureGroups, UiTexture, image_of};
use super::{
    FrameTextures, GlyphUpload, IMAGE_FORMAT, INITIAL_RING_BYTES, ImageUpload, TEXTURE_SET,
    UiConstants, UiRenderer, frame_entries,
};

/// The size a ring buffer grows to when `needed` bytes no longer fit.
///
/// Doubling rather than fitting exactly, so a UI that grows a few vertices per
/// frame reallocates a handful of times rather than every frame.
fn grown(needed: u64) -> u64 {
    needed
        .max(INITIAL_RING_BYTES)
        .next_power_of_two()
        .next_multiple_of(256)
}

impl UiRenderer {
    /// Uploads the draw list's triangulated geometry and advances the ring.
    ///
    /// Call once per frame before `add_passes`. If the draw list is empty, the
    /// frame stores zero geometry and the passes draw nothing.
    ///
    /// **One expansion, both halves.** The list is tessellated once and the
    /// index where [`DrawList::begin_overlay`] cut it comes back with the
    /// geometry, so the two passes below share one upload and cannot disagree
    /// about where the HUD ends.
    ///
    /// **One glyph-atlas frame per call.** The tessellation rasterises every
    /// glyph a run misses, up to the atlas's budget, and what it put on a page
    /// is staged after it; a glyph past the budget is left out of this frame
    /// and drawn by a later one.
    ///
    /// **Colour glyphs come with it.** The tessellation draws each colour
    /// glyph — an emoji — as an image quad, registering its picture in the
    /// image atlas through this renderer's colour-glyph cache, and the image
    /// atlas is staged after the tessellation, so the picture uploads in the
    /// frame that draws it. See the module docs.
    ///
    /// # Errors
    ///
    /// [`HalError`] if buffer upload failed.
    pub fn begin_frame(
        &mut self,
        device: &dyn Device,
        draw_list: &DrawList,
        atlas: &FontAtlas,
        scale: f32,
    ) -> Result<(), HalError> {
        self.startup.poll(device)?;
        self.frame = (self.frame + 1) % self.frames_in_flight;
        let idx = self.frame;
        self.texture_groups.retire(device, idx);

        self.glyphs.begin_frame();
        self.colors.begin_frame(&mut self.images);
        let colors = ColorGlyphs {
            cache: &mut self.colors,
            images: &mut self.images,
        };
        let crcbl_ui::draw_list::Triangles {
            vertices,
            mut indices,
            overlay,
            textures,
            groups,
        } = draw_list.to_triangles_with_colors(
            Some(atlas),
            Some(&mut self.glyphs),
            Some(colors),
            scale,
        );
        // After the tessellation, so a colour glyph it registered uploads in
        // the frame that draws it.
        self.stage_images(device, idx)?;
        self.stage_glyphs(device, idx)?;

        // Each opacity group's layer quad goes after the list's geometry: its
        // indices now, and its vertices, which depend on the extent, from the
        // pass that draws it — see `add_segment`.
        let list_indices = indices.len();
        for group in 0..groups.len() {
            let base = (vertices.len() + group * QUAD_VERTEX_COUNT as usize) as u32;
            indices.extend(QUAD_INDICES.map(|index| base + index));
        }
        let quad_vertices = groups.len() * QUAD_VERTEX_COUNT as usize;

        // Grow the ring buffers only when this frame genuinely needs more room.
        // Both sides of every comparison here are **bytes**.
        let vb_needed = ((vertices.len() + quad_vertices) * std::mem::size_of::<Vertex2d>()) as u64;
        let ib_needed = (indices.len() * std::mem::size_of::<u32>()) as u64;

        // The vertex buffer is named by the frame's bind group, so replacing it
        // is the only thing that makes the group stale.
        let mut vertex_buffer_replaced = false;
        if vb_needed > self.vertex_capacity[idx] {
            let size = grown(vb_needed);
            // Create before destroying: a creation that fails must not leave a
            // destroyed handle in the struct for `destroy` to hand back to the
            // device a second time. `TransientPool::image` has the same shape.
            let fresh = device.create_buffer(&BufferDesc {
                label: Some("ui vertices"),
                size,
                usage: BufferUsage::STORAGE,
                memory: MemoryLocation::HostUpload,
            })?;
            device.destroy_buffer(std::mem::replace(&mut self.vertex_buffers[idx], fresh));
            self.vertex_capacity[idx] = size;
            vertex_buffer_replaced = true;
        }
        if ib_needed > self.index_capacity[idx] {
            let size = grown(ib_needed);
            let fresh = device.create_buffer(&BufferDesc {
                label: Some("ui indices"),
                size,
                usage: BufferUsage::INDEX,
                memory: MemoryLocation::HostUpload,
            })?;
            device.destroy_buffer(std::mem::replace(&mut self.index_buffers[idx], fresh));
            self.index_capacity[idx] = size;
        }
        // Upload vertex data
        if !vertices.is_empty() {
            let bytes: &[u8] = bytemuck::cast_slice(&vertices);
            device.write_buffer(self.vertex_buffers[idx], 0, bytes)?;
        }

        // Upload index data
        if !indices.is_empty() {
            let bytes: &[u8] = bytemuck::cast_slice(&indices);
            device.write_buffer(self.index_buffers[idx], 0, bytes)?;
        }

        // The counts describe the bytes just written: committing them only after
        // the uploads succeeded keeps a failed write from drawing new counts over
        // stale indices (a Vulkan OOB index read).
        self.last_vertex_count[idx] = vertices.len();
        self.last_index_count[idx] = list_indices;
        self.last_overlay_index[idx] = overlay;
        self.last_texture_runs[idx] = textures;
        self.last_groups[idx] = groups;

        // Only a new vertex buffer needs a new bind group; the atlas and the
        // sampler never change, so a steady-state frame writes no descriptors.
        if vertex_buffer_replaced {
            let entries = frame_entries(
                FrameTextures {
                    glyphs: (self.atlas.view, self.atlas_sampler),
                    images: (self.image_page.view, self.image_sampler),
                    glyph_pages: self.glyph_pages.view,
                },
                self.vertex_buffers[idx],
                self.constant_buffers[idx],
            );
            let fresh = device.create_bind_group(&BindGroupDesc {
                label: Some("ui frame"),
                layout: self.bind_group_layout,
                entries: &entries,
                variable_count: None,
            })?;
            device.destroy_bind_group(std::mem::replace(&mut self.frame_groups[idx], fresh));
        }

        Ok(())
    }

    /// Stages whatever of the image atlas changed since the last upload, for
    /// this frame's `ui-images` copy pass.
    ///
    /// Also where last frame's staging is settled: an upload that was staged
    /// and never recorded — a graph built and dropped, or `add_passes` never
    /// called — hands its rectangle back to the atlas so it is not lost, and
    /// this slot's buffer from a whole ring ago is released.
    fn stage_images(&mut self, device: &dyn Device, idx: usize) -> Result<(), HalError> {
        if let Some(upload) = self.image_upload.take()
            && !self.image_recorded.swap(false, Ordering::Relaxed)
        {
            self.images.mark_dirty(upload.rect);
        }
        if let Some(stale) = self.image_staging[idx].take() {
            device.destroy_buffer(stale);
        }
        let Some(rect) = self.images.take_dirty() else {
            return Ok(());
        };
        let staged = stage_region(
            device,
            "ui image atlas staging",
            IMAGE_FORMAT,
            (rect.width, rect.height),
            &self.images.region(rect),
        );
        let (buffer, row_texels) = match staged {
            Ok(staged) => staged,
            Err(error) => {
                // Not lost: the next frame stages it again.
                self.images.mark_dirty(rect);
                return Err(error);
            }
        };
        self.image_staging[idx] = Some(buffer);
        self.image_recorded.store(false, Ordering::Relaxed);
        self.image_upload = Some(ImageUpload {
            staging: buffer,
            rect,
            row_texels,
        });
        Ok(())
    }

    /// Stages every glyph page rectangle this frame's tessellation dirtied, for
    /// the `ui-glyphs` copy pass — and settles last frame's, as
    /// [`stage_images`](Self::stage_images) does for the image atlas.
    fn stage_glyphs(&mut self, device: &dyn Device, idx: usize) -> Result<(), HalError> {
        if !self.glyph_recorded.swap(false, Ordering::Relaxed) {
            for upload in self.glyph_uploads.drain(..) {
                self.glyphs.mark_dirty(upload.page as usize, upload.rect);
            }
        }
        self.glyph_uploads.clear();
        for stale in self.glyph_staging[idx].drain(..) {
            device.destroy_buffer(stale);
        }
        for page in 0..self.glyphs.page_count() {
            let Some(rect) = self.glyphs.take_dirty(page) else {
                continue;
            };
            let staged = stage_region(
                device,
                "ui glyph page staging",
                Format::R8Unorm,
                (rect.width, rect.height),
                &self.glyphs.region(page, rect),
            );
            let (staging, row_texels) = match staged {
                Ok(staged) => staged,
                Err(error) => {
                    // Not lost: this rectangle and every one staged before it
                    // this frame go back on the atlas for the next frame.
                    self.glyphs.mark_dirty(page, rect);
                    for upload in self.glyph_uploads.drain(..) {
                        self.glyphs.mark_dirty(upload.page as usize, upload.rect);
                    }
                    return Err(error);
                }
            };
            self.glyph_staging[idx].push(staging);
            self.glyph_uploads.push(GlyphUpload {
                staging,
                page: page as u32,
                rect,
                row_texels,
            });
        }
        Ok(())
    }

    /// This frame's two index ranges: the HUD half, then the overlay half.
    ///
    /// **The one place the split is computed**, so
    /// [`counters`](Self::counters) and [`add_passes`](Self::add_passes) cannot
    /// disagree about which halves a frame draws — the pair the counters' docs
    /// promise. Both are empty on a frame with nothing uploaded, and the second
    /// is empty on a frame whose draw list was never cut.
    fn segments(&self) -> (Range<u32>, Range<u32>) {
        let idx = self.frame;
        if self.last_vertex_count[idx] == 0 {
            return (0..0, 0..0);
        }
        let total = self.last_index_count[idx] as u32;
        // Clamped rather than trusted: the two ranges must partition the index
        // buffer, and a cut past its end would otherwise hand the draw call a
        // range the buffer does not hold.
        let split = (self.last_overlay_index[idx] as u32).min(total);
        (0..split, split..total)
    }

    /// What the last [`begin_frame`](Self::begin_frame) left this pass to draw.
    ///
    /// **Off the same plan of passes and draws
    /// [`add_passes`](Self::add_passes) records** — `segments`' two index
    /// ranges, each split into a draw per texture run and cut around its
    /// opacity groups — so a draw this counts is a draw that gets recorded and
    /// the two cannot disagree. One draw of one instance per non-empty half
    /// and texture run, and per opacity group one more, its layer blended
    /// back: a frame with no overlay and no texture on it reports one, a paused
    /// frame reports two, a frame with a view drawn in the middle of its HUD
    /// reports three, and an empty draw list reports nothing.
    ///
    /// The triangles are the index counts of those draws — the draw list's
    /// expansion produced them, and each layer quad is two, and the pipeline's
    /// `PrimitiveState::default()` is a triangle list, so the count is a
    /// division and not an estimate.
    #[must_use]
    pub fn counters(&self) -> FrameCounters {
        let (below, above) = self.segments();
        let mut recorded = 0;
        let mut indices = 0;
        for segment in [below, above] {
            for pass in self.plan(segment) {
                recorded += pass.draws.len() as u64;
                indices += pass
                    .draws
                    .iter()
                    .map(|draw| draw.indices.len() as u64)
                    .sum::<u64>();
            }
        }
        if recorded == 0 {
            return FrameCounters::default();
        }
        FrameCounters {
            draws: recorded,
            instances: recorded,
            drawn: Some(recorded),
            triangles: Some(indices / 3),
            // No cluster geometry and no readback: a known zero and no second
            // lag to declare — see [`crate::counters`].
            clusters: Some(0),
            cull_frame: None,
        }
    }

    /// Adds the UI's passes to `graph`, drawing on top of `target`.
    ///
    /// In order: `ui-images` when [`begin_frame`](Self::begin_frame) staged a
    /// changed rectangle of the image atlas, `ui-glyphs` when it staged glyph
    /// page rectangles, then `ui-composite` for the commands below
    /// [`DrawList::begin_overlay`]'s cut — the game's HUD and GUI — then
    /// `ui-overlay` for the commands above it — the menu, the debug panel and
    /// the console.
    ///
    /// A half with no triangles in it adds **no pass at all** rather than an
    /// empty one, the rule this pass has always had — so an unpaused frame with
    /// the console closed still records exactly one pass, named as it always
    /// was.
    ///
    /// Each pass reads nothing except its own vertex buffer; both blend onto
    /// the target using alpha blending. Call after the tonemap pass.
    ///
    /// `extent` is the target's size in pixels, which the shader divides by to
    /// reach NDC. It is *not* used to set the viewport or the scissor: the
    /// graph already sets both from the pass's own render area
    /// ([`CompiledGraph::execute`](crate::graph::CompiledGraph::execute)), and a
    /// body that set them again could only disagree with it.
    ///
    /// `extent` is also the *only* source of the viewport constants, which is
    /// why the uniform buffer is written in the pass body rather than in
    /// [`begin_frame`](Self::begin_frame): a second extent taken a second time
    /// is a second thing that can disagree.
    ///
    /// [`add_passes_with_textures`](Self::add_passes_with_textures) with no
    /// texture handed over: a [`DrawList::texture`] rectangle draws nothing.
    pub fn add_passes<'a>(
        &'a self,
        graph: &mut RenderGraph<'a>,
        target: ImageId,
        extent: (u32, u32),
    ) {
        self.add_passes_with_textures(graph, target, extent, &[]);
    }

    /// [`add_passes`](Self::add_passes) for a frame whose draw list samples
    /// renderer-owned textures: each [`UiTexture`] says which image of `graph`
    /// a [`TextureId`](crcbl_ui::TextureId) stands for this frame.
    ///
    /// A half that samples one of them declares that it reads the image, so
    /// the graph puts the barrier between it and the passes that drew it — a
    /// view's frame, say — which the caller adds first; see the module docs.
    /// The first pairing
    /// naming an id wins, and an id the list uses that none names draws
    /// transparent.
    ///
    /// The image must be sampleable as filterable float — a colour target of
    /// the forward renderer's format is — and must not be `target`, which the
    /// same pass is drawing into.
    pub fn add_passes_with_textures<'a>(
        &'a self,
        graph: &mut RenderGraph<'a>,
        target: ImageId,
        extent: (u32, u32),
        textures: &[UiTexture],
    ) {
        let (below, above) = self.segments();
        let pages = [self.add_image_upload(graph), self.add_glyph_upload(graph)];
        let halves = [(below, "ui-composite"), (above, "ui-overlay")];
        for (segment, label) in halves {
            self.add_segment(
                graph,
                Segment {
                    target,
                    extent,
                    label,
                    indices: segment,
                },
                pages,
                textures,
            );
        }
    }

    /// Adds the `ui-glyphs` copy of this frame's staged page rectangles, and
    /// returns the page image as the graph knows it — or does nothing and
    /// returns `None` on a frame that staged nothing.
    ///
    /// Imported tracked in [`ResourceState::ShaderRead`] and back, for
    /// [`add_image_upload`](Self::add_image_upload)'s reason. One copy per
    /// rectangle, each into its page's layer.
    fn add_glyph_upload<'a>(&'a self, graph: &mut RenderGraph<'a>) -> Option<ImageId> {
        if self.glyph_uploads.is_empty() {
            return None;
        }
        let pages = graph.import_image(
            "ui glyph pages",
            ImportedImage {
                image: self.glyph_pages.image,
                view: self.glyph_pages.view,
                format: Format::R8Unorm,
                extent: (GLYPH_PAGE_SIZE, GLYPH_PAGE_SIZE),
                initial: ResourceState::ShaderRead,
                claim: InitialClaim::Tracked,
                final_state: ResourceState::ShaderRead,
            },
        );
        let uploads = self.glyph_uploads.clone();
        let recorded = Arc::clone(&self.glyph_recorded);
        graph
            .add_copy_pass("ui-glyphs")
            .use_image(pages, ResourceState::TransferDst)
            .execute(move |ctx| {
                let image = ctx.image(pages);
                for upload in &uploads {
                    ctx.encoder().copy_buffer_to_image(&BufferImageCopy {
                        buffer: upload.staging,
                        buffer_offset: 0,
                        buffer_row_length: upload.row_texels,
                        buffer_image_height: upload.rect.height,
                        image,
                        image_subresource: ImageSubresourceLayers {
                            aspect: ImageAspect::COLOR,
                            mip: 0,
                            base_layer: upload.page,
                            layer_count: 1,
                        },
                        image_offset: Offset3d {
                            x: upload.rect.x as i32,
                            y: upload.rect.y as i32,
                            z: 0,
                        },
                        image_extent: Extent3d::d2(upload.rect.width, upload.rect.height),
                    });
                }
                recorded.store(true, Ordering::Relaxed);
            });
        Some(pages)
    }

    /// Adds the `ui-images` copy of this frame's staged rectangle, and returns
    /// the page as the graph knows it — or does nothing and returns `None` on a
    /// frame that staged nothing.
    ///
    /// The page is imported **tracked**, in [`ResourceState::ShaderRead`] and
    /// back to it: that is where the start-up upload left it and where every
    /// frame's graph leaves it, so the claim is one the pool's ledger can check.
    fn add_image_upload<'a>(&'a self, graph: &mut RenderGraph<'a>) -> Option<ImageId> {
        let upload = self.image_upload?;
        let page = graph.import_image(
            "ui image atlas",
            ImportedImage {
                image: self.image_page.image,
                view: self.image_page.view,
                format: IMAGE_FORMAT,
                extent: (PAGE_SIZE, PAGE_SIZE),
                initial: ResourceState::ShaderRead,
                claim: InitialClaim::Tracked,
                final_state: ResourceState::ShaderRead,
            },
        );
        let recorded = Arc::clone(&self.image_recorded);
        graph
            .add_copy_pass("ui-images")
            .use_image(page, ResourceState::TransferDst)
            .execute(move |ctx| {
                let image = ctx.image(page);
                ctx.encoder().copy_buffer_to_image(&BufferImageCopy {
                    buffer: upload.staging,
                    buffer_offset: 0,
                    buffer_row_length: upload.row_texels,
                    buffer_image_height: upload.rect.height,
                    image,
                    image_subresource: ImageSubresourceLayers {
                        aspect: ImageAspect::COLOR,
                        mip: 0,
                        base_layer: 0,
                        layer_count: 1,
                    },
                    image_offset: Offset3d {
                        x: upload.rect.x as i32,
                        y: upload.rect.y as i32,
                        z: 0,
                    },
                    image_extent: Extent3d::d2(upload.rect.width, upload.rect.height),
                });
                recorded.store(true, Ordering::Relaxed);
            });
        Some(page)
    }

    /// Adds one half of the draw list as one render pass, or nothing if the
    /// half is empty.
    ///
    /// Both halves index the *same* vertex and index buffers — the shader reads
    /// `vertices[SV_VertexID]` and the index values are absolute — so a half is
    /// a range of the frame's one upload rather than a second one.
    ///
    /// `pages` are the image atlas and the glyph pages, each when this frame's
    /// graph imported it for an upload, and the pass then declares that it
    /// samples it, so the graph returns it from the copy's `TransferDst` before
    /// the draw reads it. Every image of `textures` a draw of this half samples
    /// is declared the same way, which is what orders the pass that wrote it
    /// first.
    ///
    /// **One draw per bind of set 1** — see [`super::textures::draws`]: a half with no
    /// texture run in it is the one draw it always was.
    ///
    /// **An opacity group cuts the half into passes** — see [`opacity`]: each
    /// group's own are `ui-opacity` passes into its layer, a transient image of
    /// `graph` made the first time the plan draws into it.
    fn add_segment<'a>(
        &'a self,
        graph: &mut RenderGraph<'a>,
        segment: Segment,
        pages: [Option<ImageId>; 2],
        textures: &[UiTexture],
    ) {
        let groups = &self.last_groups[self.frame];
        let mut layers: Vec<Option<ImageId>> = vec![None; groups.len()];
        let layer_desc = TransientImageDesc::new(
            segment.extent,
            LAYER_FORMAT,
            ImageUsage::COLOR_ATTACHMENT | ImageUsage::SAMPLED,
        );
        for pass in self.plan(segment.indices.clone()) {
            let (image, label) = match pass.target {
                Target::Frame => (segment.target, segment.label),
                Target::Layer(group) => (
                    *layers[group]
                        .get_or_insert_with(|| graph.create_image("ui opacity layer", layer_desc)),
                    "ui-opacity",
                ),
            };
            // Each draw with the image it samples, resolved now, while the
            // caller's pairing is in hand; the view behind the image is the
            // graph's to realise, so that waits for the body.
            let draws: Vec<PlannedDraw> = pass
                .draws
                .into_iter()
                .map(|draw| match draw.source {
                    Source::Indices(texture) => PlannedDraw {
                        indices: draw.indices,
                        image: texture.and_then(|id| image_of(textures, id)),
                        layer: None,
                    },
                    Source::Layer(group) => PlannedDraw {
                        indices: draw.indices,
                        image: Some(layers[group].expect(
                            "the plan draws a group's layer before it blends the layer back",
                        )),
                        layer: Some(group),
                    },
                })
                .collect();
            self.add_pass(
                graph,
                PassTarget {
                    image,
                    label,
                    extent: segment.extent,
                    layer: pass.target != Target::Frame,
                    clear: pass.clear,
                },
                draws,
                pages,
            );
        }
    }

    /// The passes and draws of one half: [`opacity::plan`] over this frame's
    /// texture runs and opacity groups, whose layer quads follow the list's
    /// indices.
    fn plan(&self, segment: Range<u32>) -> Vec<opacity::Pass> {
        opacity::plan(
            segment,
            &self.last_texture_runs[self.frame],
            &self.last_groups[self.frame],
            self.last_index_count[self.frame] as u32,
        )
    }

    /// Adds one planned pass: `draws` onto `target`, sampling `pages` when
    /// this frame uploaded into them.
    ///
    /// A draw of a group's layer writes that group's quad into the vertex ring
    /// first, from the body, as the constants are written: it is placed by the
    /// extent, which [`begin_frame`](Self::begin_frame) never sees. It is a
    /// host write into this frame's slot, so it lands before the frame is
    /// submitted.
    fn add_pass<'a>(
        &'a self,
        graph: &mut RenderGraph<'a>,
        target: PassTarget,
        draws: Vec<PlannedDraw>,
        pages: [Option<ImageId>; 2],
    ) {
        let PassTarget {
            image: target,
            label,
            extent,
            layer,
            clear,
        } = target;
        let [pipeline, composite_pipeline] = if layer {
            self.layer_pipelines
        } else {
            [self.pipeline, self.composite_pipeline]
        };
        let quads = self.layer_quads(&draws, extent);

        let (load, clear_value) = if clear {
            // Transparent: what blends over nothing leaves premultiplied
            // colour behind, which is what the layer quad blends back.
            (LoadOp::Clear, ClearValue::color([0.0; 4]))
        } else {
            // Draw on top of what is there — the tonemapped target, or the
            // layer's earlier passes — with alpha blending.
            (LoadOp::Load, ClearValue::default())
        };
        let mut pass =
            graph
                .add_render_pass(label)
                .color(target, load, StoreOp::Store, clear_value);
        for page in pages.into_iter().flatten() {
            pass = pass.read_image(page);
        }
        let mut sampled: Vec<ImageId> = Vec::new();
        for image in draws.iter().filter_map(|draw| draw.image) {
            if !sampled.contains(&image) {
                sampled.push(image);
                pass = pass.read_image(image);
            }
        }
        let bindings = DrawBindings {
            group0: self.frame_groups[self.frame],
            layout: self.pipeline_layout,
            index_buffer: self.index_buffers[self.frame],
        };
        let bind_state = BindState {
            texture_layout: self.texture_layout,
            slot: self.frame,
            blank_group: self.blank_group,
            plain_pipeline: pipeline,
            layer_pipeline: composite_pipeline,
            groups: &self.texture_groups,
        };
        let constants = self.constant_buffers[self.frame];
        let vertex_buffer = self.vertex_buffers[self.frame];
        pass.execute(move |ctx| {
            if !write_pass_data(ctx.device(), constants, vertex_buffer, extent, &quads) {
                return;
            }
            let bound = resolve_bound(ctx, draws, &bind_state);
            let encoder = ctx.encoder();
            draw_bound(encoder, bound, &bindings);
        });
    }

    /// The layer quads a pass's draws write into the vertex ring, each with the
    /// byte offset it lands at.
    fn layer_quads(&self, draws: &[PlannedDraw], extent: (u32, u32)) -> Vec<(u64, [Vertex2d; 4])> {
        let quad_base = self.last_vertex_count[self.frame];
        draws
            .iter()
            .filter_map(|draw| draw.layer)
            .map(|group| {
                let first = quad_base + group * QUAD_VERTEX_COUNT as usize;
                let offset = (first * size_of::<Vertex2d>()) as u64;
                (
                    offset,
                    self.last_groups[self.frame][group].layer_quad(extent),
                )
            })
            .collect()
    }
}

/// One half of the draw list, as [`UiRenderer::add_segment`] adds it: the
/// target and its extent, the pass's label, and the half's indices.
struct Segment {
    target: ImageId,
    extent: (u32, u32),
    label: &'static str,
    indices: Range<u32>,
}

/// Where [`UiRenderer::add_pass`] draws: the image, the pass's label, the
/// extent the shader divides by, whether the image is an opacity group's layer
/// — which picks the pipelines built for its format — and whether the pass
/// clears it first.
struct PassTarget {
    image: ImageId,
    label: &'static str,
    extent: (u32, u32),
    layer: bool,
    clear: bool,
}

/// One draw of a planned pass, resolved against the graph: its indices, the
/// image its set 1 binds — the transparent placeholder for `None` — and, for
/// the draw that blends a layer back, which group's.
struct PlannedDraw {
    indices: Range<u32>,
    image: Option<ImageId>,
    layer: Option<usize>,
}

/// One resolved draw of a pass: its index range, the set 1 group, and the
/// pipeline that draws it.
type BoundDraw = (Range<u32>, BindGroupHandle, GraphicsPipelineHandle);

/// The frame state a pass's draws resolve their set 1 groups and pipelines
/// against.
struct BindState<'a> {
    texture_layout: BindGroupLayoutHandle,
    slot: usize,
    blank_group: BindGroupHandle,
    plain_pipeline: GraphicsPipelineHandle,
    layer_pipeline: GraphicsPipelineHandle,
    groups: &'a TextureGroups,
}

/// The frame handles a pass's bound draws bind.
struct DrawBindings {
    group0: BindGroupHandle,
    layout: PipelineLayoutHandle,
    index_buffer: BufferHandle,
}

/// Writes the pass's constants block and every opacity group's layer quad, or
/// logs and returns `false` on a failed write so the pass draws nothing.
fn write_pass_data(
    device: &dyn Device,
    constants: BufferHandle,
    vertex_buffer: BufferHandle,
    extent: (u32, u32),
    quads: &[(u64, [Vertex2d; 4])],
) -> bool {
    let block = UiConstants {
        viewport: [extent.0 as f32, extent.1 as f32],
    };
    let bytes: &[u8] = bytemuck::bytes_of(&block);
    // A host-visible write, not a command: it lands before this
    // frame is submitted, and the buffer is one of
    // `frames_in_flight` — the same rotation that makes the vertex
    // ring safe makes this safe.
    if let Err(error) = device.write_buffer(constants, 0, bytes) {
        // Recording a pass that draws nothing beats aborting the
        // frame, as in the tonemap's bind-group path: the HUD
        // vanishes for a frame, the log says why, the next frame
        // retries.
        crcbl_core::log::error!("graph: ui constants write failed: {error}");
        return false;
    }
    for (offset, quad) in quads {
        if let Err(error) = device.write_buffer(vertex_buffer, *offset, bytemuck::cast_slice(quad))
        {
            // The constants' answer: this pass draws nothing this
            // frame, and the log says why.
            crcbl_core::log::error!("graph: ui layer quad write failed: {error}");
            return false;
        }
    }
    true
}

/// Resolves each planned draw to the set 1 group the frame texture cache binds
/// and the pipeline that draws it.
fn resolve_bound(
    ctx: &PassContext<'_>,
    draws: Vec<PlannedDraw>,
    state: &BindState<'_>,
) -> Vec<BoundDraw> {
    // A group the device refused skips its draw and nothing else, as
    // `crcbl_render::bind_group_cache` skips a pass; the log says why.
    draws
        .into_iter()
        .filter_map(|draw| {
            let group = match draw.image {
                None => state.blank_group,
                Some(image) => {
                    let view = ctx.image_view(image);
                    state
                        .groups
                        .group(ctx.device(), state.texture_layout, state.slot, view)?
                }
            };
            let pipeline = if draw.layer.is_some() {
                state.layer_pipeline
            } else {
                state.plain_pipeline
            };
            Some((draw.indices, group, pipeline))
        })
        .collect()
}

/// Binds and draws every resolved draw, rebinding the pipeline and set 0 on a
/// pipeline change and set 1 on a group change.
fn draw_bound(encoder: &mut dyn CommandEncoder, bound: Vec<BoundDraw>, bindings: &DrawBindings) {
    let mut current_pipeline = None;
    let mut current = None;
    for (range, group, pipeline) in bound {
        if current_pipeline != Some(pipeline) {
            // Everything again after a switch: the layout is the same,
            // but no backend is held here to keeping it bound.
            encoder.bind_graphics_pipeline(pipeline);
            encoder.bind_group(0, bindings.group0, &[], bindings.layout);
            encoder.bind_index_buffer(bindings.index_buffer, 0, IndexFormat::Uint32);
            current_pipeline = Some(pipeline);
            current = None;
        }
        if current != Some(group) {
            encoder.bind_group(TEXTURE_SET, group, &[], bindings.layout);
            current = Some(group);
        }
        encoder.draw_indexed(range, 0, 0..1);
    }
}
