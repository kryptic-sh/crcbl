//! Depth-clamp readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, ClearValue, ColorAttachment,
    ColorTargetState, ColorWrites, CommandBufferHandle, CommandEncoderDesc, CullMode, Extent3d,
    Features, Format, FrontFace, GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect,
    ImageDesc, ImageHandle, ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage,
    ImageViewDesc, ImageViewHandle, ImageViewType, LoadOp, MemoryLocation, MultisampleState,
    Offset3d, PipelineLayoutDesc, PipelineLayoutHandle, PolygonMode, PrimitiveState,
    PrimitiveTopology, QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d, RenderPassDesc,
    ShaderEntry, ShaderModuleDesc, ShaderModuleHandle, StoreOp, SubmitInfo,
};

use super::{GatedReadbackState, PROBE_READBACK_SIZE, Probe, ReadbackState, probe_handle, unorm8};

/// Nothing has been asked, or there is no channel to ask through.
pub const CLAMP_UNASKED: u32 = 0;
/// The setup frame — two colour targets of the same size, two pipelines that
/// differ in [`depth_clamp`](crcbl_hal::PrimitiveState::depth_clamp) and in
/// nothing else, a pass into each that clears to
/// [`PROBE_CLAMP_CLEAR_BYTES`] and draws the same triangle at
/// [`PROBE_CLAMP_NDC_DEPTH`], the two copies into one buffer, the submit and the
/// request — is on the stream, and no poll has been issued.
pub const CLAMP_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const CLAMP_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const CLAMP_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_clamp_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_clamp_bytes_len`] carry them — the clamped
/// target's `Rgba8Unorm` texels followed by the clipped target's, and depth
/// clamping happened exactly when the first block is
/// [`PROBE_CLAMP_DRAW_BYTES`] and the second [`PROBE_CLAMP_CLEAR_BYTES`].
pub const CLAMP_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`](crate::probe::DRAW_UNDECODABLE)'s twin.
pub const CLAMP_UNDECODABLE: u32 = 5;
/// The **device** opened without [`Features::DEPTH_CLAMP`], so nothing was
/// encoded: a `createRenderPipeline` carrying `primitive.unclippedDepth` is
/// refused on such a device, and a frame that quietly built both pipelines
/// unclamped instead would read back two identical halves and prove nothing.
/// [`MSAA_UNSUPPORTED`](crate::probe::MSAA_UNSUPPORTED)'s shape, and
/// [`shim::__crcbl_web_gpu_probe_clamp_supported`] is what the device reported.
pub const CLAMP_UNSUPPORTED: u32 = 6;
/// The browser refused the clamp readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_clamp_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_clamp_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const CLAMP_FAILED: u32 = 7;

// The depth-clamp probe (group AH): the one gate that shows DEPTH CLAMPING
// changing what a GPU produced. Every handle it names is `14 << 32` — a
// generation past the indirect-dispatch probe's `13 << 32` — so its live
// resources never land in another probe's slot in the shared page. It creates two
// images, two views and two graphics pipelines, which the three types that carry
// two here distinguish by index; the buffer, the module, the layout and the
// encoder are each the only one of their kind at this generation.
//
// It is here because `Features::DEPTH_CLAMP` is reported to callers off the
// browser's `depth-clip-control` and no other check anywhere has ever carried
// [`PrimitiveState::depth_clamp`](crcbl_hal::PrimitiveState::depth_clamp) `true`
// to a browser: [`PROBE_GRAPHICS_PIPELINE_DESC`] keeps it `false` so that it
// builds on a device without the feature, and the `true` path was driven only by
// `web/tools/gpu-replay.mjs` under node, against a stub device that records the
// descriptor it was handed. A recorded descriptor is not a clamped fragment.
//
// **THE OBSERVABLE IS A DIFFERENCE IN THE PICTURE, NOT A SURVIVED CALL.** A
// pipeline built with `unclippedDepth` and a GPU that ignores it raise no error
// anywhere — the pipeline is created, the pass runs, the readback resolves — so
// the probe draws the *same* triangle twice, at [`PROBE_CLAMP_NDC_DEPTH`], through
// two pipelines that differ in `depth_clamp` and in nothing else, into two
// targets of the same size cleared to the same colour. Depth clipping is what
// separates them: geometry past the far plane rasterises under the clamped
// pipeline and is discarded under the other, so the pair of readings is the
// claim. See [`probe_clamp_clamped_pipeline_desc`] for the four readings and
// what each of them means.

/// The clip-space `z` both draws emit, with `w` at `1.0` — so it is the NDC
/// depth too, and it is **past the far plane**, which WebGPU puts at `1.0`.
///
/// That is the whole fixture: a value inside the range would rasterise under
/// both pipelines and the probe could not tell them apart. The
/// `the_clamp_wgsl_puts_the_triangle_past_the_far_plane` test is what holds the
/// WGSL below to this number and this number to the range it must be outside.
pub const PROBE_CLAMP_NDC_DEPTH: f32 = 1.5;

/// Texels across and down each of the two colour targets. [`PROBE_READBACK_SIZE`]'s
/// figure, for its 256-byte-row reason.
pub const PROBE_CLAMP_SIZE: u32 = PROBE_READBACK_SIZE;

/// The colour both passes clear their target to.
///
/// **The reading that means the triangle was clipped away**, which is what the
/// clipped target must show and what the clamped one must not. It is not a
/// channel permutation of [`PROBE_CLAMP_DRAW_BYTES`] and its alpha differs, so no
/// swap on the way out can turn one reading into the other, and every colour
/// channel is a mid-tone — away from the `0` and `255` an untouched or saturated
/// one reads as.
pub const PROBE_CLAMP_CLEAR_BYTES: [u8; 4] = [45, 125, 85, 255];

/// The colour the fragment shader writes.
///
/// **The reading that means the triangle rasterised**, which is what the clamped
/// target must show.
pub const PROBE_CLAMP_DRAW_BYTES: [u8; 4] = [215, 95, 35, 240];

/// The queue the depth-clamp probe names in its command encoder. `14 << 32`.
pub const PROBE_CLAMP_QUEUE: QueueHandle = probe_handle(14 << 32);

/// The command buffer the depth-clamp probe finishes its encoder into.
/// `14 << 32`.
pub const PROBE_CLAMP_COMMAND_BUFFER: CommandBufferHandle = probe_handle(14 << 32);

/// The in-flight readback the depth-clamp probe requests and polls. `14 << 32`.
pub const PROBE_CLAMP_READBACK: ReadbackHandle = probe_handle(14 << 32);

/// The target the **clamped** pipeline draws into. `14 << 32`, index `0`.
pub const PROBE_CLAMP_CLAMPED_IMAGE: ImageHandle = probe_handle(14 << 32);

/// The target the **clipped** pipeline draws into. `14 << 32`, index `1`.
pub const PROBE_CLAMP_CLIPPED_IMAGE: ImageHandle = probe_handle((14 << 32) | 1);

/// Either target's descriptor — they are the same size, the same format and the
/// same usage, because the *only* difference the probe permits between the two
/// halves of its readback is the pipeline that drew them.
#[must_use]
pub const fn probe_clamp_image_desc(label: &'static str) -> ImageDesc<'static> {
    ImageDesc {
        label: Some(label),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_CLAMP_SIZE, PROBE_CLAMP_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The clamped target's view. `14 << 32`, index `0`.
pub const PROBE_CLAMP_CLAMPED_VIEW: ImageViewHandle = probe_handle(14 << 32);

/// The clipped target's view. `14 << 32`, index `1`.
pub const PROBE_CLAMP_CLIPPED_VIEW: ImageViewHandle = probe_handle((14 << 32) | 1);

/// The view of the clamped target the first pass renders into.
pub const PROBE_CLAMP_CLAMPED_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu clamped view"),
    image: PROBE_CLAMP_CLAMPED_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The view of the clipped target the second pass renders into.
pub const PROBE_CLAMP_CLIPPED_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu clipped view"),
    image: PROBE_CLAMP_CLIPPED_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The buffer both targets are copied into and read back from. `14 << 32`.
pub const PROBE_CLAMP_BUFFER: BufferHandle = probe_handle(14 << 32);

/// How many bytes one target occupies in [`probe_clamp_buffer_desc`]'s buffer —
/// and the offset the clipped target's copy lands at, since the clamped one
/// starts at zero.
///
/// A multiple of 256 by construction, which is what `copyTextureToBuffer`
/// requires of a `bufferLayout.offset` here: [`PROBE_CLAMP_SIZE`] rows of
/// [`PROBE_CLAMP_SIZE`] `Rgba8Unorm` texels are 256-byte rows, so any whole
/// number of them is aligned.
pub const PROBE_CLAMP_BLOCK_BYTES: u64 = (PROBE_CLAMP_SIZE as u64) * (PROBE_CLAMP_SIZE as u64) * 4;

/// The readback buffer's descriptor — **both** targets, the clamped one first.
///
/// One buffer rather than two, and one readback rather than two, because the
/// evidence is the *pair*: a gate that polled two readbacks could see one land
/// and the other not, and would have to decide what a half-answer means. Here
/// there is one answer and it either holds both blocks or holds nothing.
#[must_use]
pub const fn probe_clamp_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu clamp buffer"),
        size: PROBE_CLAMP_BLOCK_BYTES * 2,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The clear both passes load with — [`PROBE_CLAMP_CLEAR_BYTES`] in the colour
/// slot, and a depth and stencil slot neither pass has an attachment for.
#[must_use]
pub const fn probe_clamp_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_CLAMP_CLEAR_BYTES[0]),
            unorm8(PROBE_CLAMP_CLEAR_BYTES[1]),
            unorm8(PROBE_CLAMP_CLEAR_BYTES[2]),
            unorm8(PROBE_CLAMP_CLEAR_BYTES[3]),
        ],
        depth: 0.0,
        stencil: 0,
    }
}

/// The colour attachment a clamp pass writes — cleared to
/// [`PROBE_CLAMP_CLEAR_BYTES`] and stored, so the copy afterwards reads what the
/// draw left.
#[must_use]
pub const fn probe_clamp_color_attachment(view: ImageViewHandle) -> ColorAttachment {
    ColorAttachment {
        view,
        resolve: None,
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_clamp_clear_value(),
    }
}

/// The image→buffer copy that moves one target's texels into its block of the
/// readback buffer.
#[must_use]
pub const fn probe_clamp_copy(image: ImageHandle, buffer_offset: u64) -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_CLAMP_BUFFER,
        buffer_offset,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_CLAMP_SIZE, PROBE_CLAMP_SIZE),
    }
}

/// One oversized triangle, past the far plane, in a flat colour.
///
/// **No vertex buffers**, [`PROBE_DRAW_WGSL`](crate::probe::PROBE_DRAW_WGSL)'s trick: `vsMain` positions from
/// `@builtin(vertex_index)` alone, and the three vertices are the oversized
/// triangle that covers the whole target rather than a fitted quad, so one draw
/// of three vertices reaches every texel.
///
/// **`w` is `1.0` and `z` is [`PROBE_CLAMP_NDC_DEPTH`]**, so the clip-space
/// depth survives the perspective divide as itself and every fragment of the
/// triangle is outside `0..=1`. Both pipelines are handed this same module —
/// what separates them is `depth_clamp` and nothing else, which is what makes
/// the two readings comparable.
///
/// **Each channel is spelled `n.0/255.0`**, the byte the readback is compared
/// against divided by the `Rgba8Unorm` maximum, rather than a decimal that would
/// have to be kept in step by hand.
/// `the_clamp_wgsl_paints_the_colour_the_gate_asserts` is what holds the string
/// to the constants, and
/// `the_clamp_wgsl_puts_the_triangle_past_the_far_plane` what holds its depth to
/// [`PROBE_CLAMP_NDC_DEPTH`].
pub const PROBE_CLAMP_WGSL: &str = concat!(
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> { ",
    "var positions = array<vec2<f32>, 3>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0)); ",
    "return vec4<f32>(positions[vertex], 1.5, 1.0); } ",
    "@fragment fn fsMain() -> @location(0) vec4<f32> { return vec4<f32>(",
    "215.0/255.0, 95.0/255.0, 35.0/255.0, 240.0/255.0); }"
);

/// The shader module the depth-clamp probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`](crate::probe::PROBE_GRAPHICS_SHADER_MODULE_DESC)'s terms.
pub const PROBE_CLAMP_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu clamp shader"),
    spirv: &[],
    wgsl: Some(PROBE_CLAMP_WGSL),
    msl: None,
    dxil: &[],
};

/// The shader-module handle both depth-clamp pipelines name. `14 << 32`.
pub const PROBE_CLAMP_SHADER_MODULE: ShaderModuleHandle = probe_handle(14 << 32);

/// The pipeline-layout handle both depth-clamp pipelines are built against.
/// `14 << 32`.
pub const PROBE_CLAMP_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(14 << 32);

/// The pipeline layout the depth-clamp probe's frame creates. **Empty** — the
/// shaders bind nothing.
pub const PROBE_CLAMP_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu clamp pipeline layout"),
    bind_group_layouts: &[],
    push_constants: None,
};

/// The pipeline whose `depth_clamp` is `true`. `14 << 32`, index `0`.
pub const PROBE_CLAMP_CLAMPED_PIPELINE: GraphicsPipelineHandle = probe_handle(14 << 32);

/// The pipeline whose `depth_clamp` is `false`. `14 << 32`, index `1`.
pub const PROBE_CLAMP_CLIPPED_PIPELINE: GraphicsPipelineHandle = probe_handle((14 << 32) | 1);

/// The one colour target either depth-clamp pipeline writes — opaque, so a
/// surviving fragment's colour reaches the texel exactly rather than blended
/// with the clear underneath it.
pub const PROBE_CLAMP_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];

/// Either depth-clamp pipeline, `depth_clamp` apart.
///
/// **`depth_stencil` is `None`**, and that is a decision rather than an economy:
/// depth clipping is a rasterisation-stage test on clip coordinates and needs no
/// depth attachment to happen, while a depth test *would* be a second reason a
/// fragment could vanish — and the whole evidence here is that a fragment vanished
/// for exactly one reason. Nothing writes or reads depth, so there is no plane to
/// attach.
///
/// The rest is the shape [`PROBE_GRAPHICS_PIPELINE_DESC`](crate::probe::PROBE_GRAPHICS_PIPELINE_DESC) settled on: a
/// [`PrimitiveTopology::TriangleList`] with counter-clockwise winding, no culling
/// — so the oversized triangle's winding is not a second reason it could
/// disappear — and a single-sampled, unblended `Rgba8Unorm` target.
#[must_use]
pub(super) const fn probe_clamp_pipeline_desc(
    label: &'static str,
    depth_clamp: bool,
) -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some(label),
        layout: PROBE_CLAMP_PIPELINE_LAYOUT,
        vertex: ShaderEntry {
            module: PROBE_CLAMP_SHADER_MODULE,
            entry_point: "vsMain",
        },
        fragment: Some(ShaderEntry {
            module: PROBE_CLAMP_SHADER_MODULE,
            entry_point: "fsMain",
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            front_face: FrontFace::Ccw,
            cull_mode: CullMode::None,
            polygon_mode: PolygonMode::Fill,
            depth_clamp,
        },
        depth_stencil: None,
        multisample: MultisampleState {
            samples: 1,
            alpha_to_coverage: false,
        },
        color_targets: &PROBE_CLAMP_COLOR_TARGETS,
    }
}

/// The pipeline that keeps the triangle: `depth_clamp` is **`true`**, which the
/// replayer lowers to `primitive.unclippedDepth` and WebGPU refuses on a device
/// without `depth-clip-control`.
///
/// # The four readings, and why only one of them is a pass
///
/// Both pipelines draw [`PROBE_CLAMP_WGSL`]'s triangle at
/// [`PROBE_CLAMP_NDC_DEPTH`], past the far plane, into targets cleared to
/// [`PROBE_CLAMP_CLEAR_BYTES`]. Reading the clamped block first and the clipped
/// block second:
///
/// * **draw, clear** — the only pass. The flag reached the browser, the browser
///   disabled depth clipping for that pipeline alone, and the fragments the other
///   pipeline lost are the fragments this one kept.
/// * **clear, clear** — the flag reached nothing. Either it was dropped on the
///   wire, or the browser took `unclippedDepth` and clipped anyway; both
///   pipelines behaved as the unclamped one, which is the state this probe was
///   written to end.
/// * **draw, draw** — nothing was clipped anywhere, so the triangle is not
///   outside the depth range after all and the clamped reading means nothing.
///   That is the probe's own control failing, and it is a failure of the fixture
///   rather than of the browser.
/// * **clear, draw** — inverted: the two pipelines, the two passes or the two
///   copies were crossed, and the clamped flag is on the pipeline that was
///   supposed to be the control.
///
/// The control is not optional. Without it, a vertex shader that quietly put the
/// triangle *inside* the range would produce the draw colour whatever
/// `depth_clamp` did, and the gate would be green and worthless.
#[must_use]
pub const fn probe_clamp_clamped_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    probe_clamp_pipeline_desc("crcbl-webgpu clamped pipeline", true)
}

/// The control pipeline: the one above with `depth_clamp` **`false`** and every
/// other field identical, so what separates the two readings is the flag and
/// nothing else. See [`probe_clamp_clamped_pipeline_desc`] for what the pair
/// means.
#[must_use]
pub const fn probe_clamp_clipped_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    probe_clamp_pipeline_desc("crcbl-webgpu clipped pipeline", false)
}

impl Probe {
    /// Whether the device this page opened has the browser's
    /// `depth-clip-control`.
    ///
    /// [`timestamp_supported`](Self::timestamp_supported)'s shape and its reason:
    /// a fact the *device* reported, so a probe that could not run says why
    /// rather than being silently skipped.
    pub(super) fn clamp_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::DEPTH_CLAMP))
    }

    /// Encode the depth-clamp setup frame: two colour targets, the two pipelines
    /// that differ only in
    /// [`depth_clamp`](crcbl_hal::PrimitiveState::depth_clamp), a pass into each
    /// that clears and draws [`PROBE_CLAMP_WGSL`]'s triangle at
    /// [`PROBE_CLAMP_NDC_DEPTH`], the two copies into one buffer, and the request
    /// that reads both blocks back.
    ///
    /// **One frame, two passes, one reply** — [`request_stencil`](Self::request_stencil)'s
    /// shape with the second draw moved into a pass of its own, because the two
    /// draws must not share an attachment: what is being compared is what each
    /// pipeline left behind, and one target could only hold whichever drew last.
    ///
    /// `false` on three counts, and the third is not a failure:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed;
    /// * **the device opened without [`Features::DEPTH_CLAMP`]**, which leaves
    ///   the probe [`CLAMP_UNSUPPORTED`] and encodes nothing. WebGPU refuses
    ///   `primitive.unclippedDepth` on such a device, and a frame that quietly
    ///   built both pipelines unclamped instead would read back two identical
    ///   blocks and call that a pass.
    pub(super) fn request_clamp(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.clamp_supported() {
            self.clamp = GatedReadbackState::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(
                    PROBE_CLAMP_CLAMPED_IMAGE,
                    &probe_clamp_image_desc("crcbl-webgpu clamped image"),
                );
                stream.create_image_view(PROBE_CLAMP_CLAMPED_VIEW, &PROBE_CLAMP_CLAMPED_VIEW_DESC);
                stream.create_image(
                    PROBE_CLAMP_CLIPPED_IMAGE,
                    &probe_clamp_image_desc("crcbl-webgpu clipped image"),
                );
                stream.create_image_view(PROBE_CLAMP_CLIPPED_VIEW, &PROBE_CLAMP_CLIPPED_VIEW_DESC);
                stream.create_buffer(PROBE_CLAMP_BUFFER, &probe_clamp_buffer_desc());
                stream.create_shader_module(
                    PROBE_CLAMP_SHADER_MODULE,
                    &PROBE_CLAMP_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_CLAMP_PIPELINE_LAYOUT,
                    &PROBE_CLAMP_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_CLAMP_CLAMPED_PIPELINE,
                    &probe_clamp_clamped_pipeline_desc(),
                );
                stream.create_graphics_pipeline(
                    PROBE_CLAMP_CLIPPED_PIPELINE,
                    &probe_clamp_clipped_pipeline_desc(),
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu clamp encoder"),
                    queue: PROBE_CLAMP_QUEUE,
                });
                let clamped = [probe_clamp_color_attachment(PROBE_CLAMP_CLAMPED_VIEW)];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu clamped pass"),
                    color_attachments: &clamped,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_CLAMP_SIZE, PROBE_CLAMP_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_CLAMP_CLAMPED_PIPELINE);
                stream.draw(0..3, 0..1);
                stream.end_render_pass();
                let clipped = [probe_clamp_color_attachment(PROBE_CLAMP_CLIPPED_VIEW)];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu clipped pass"),
                    color_attachments: &clipped,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_CLAMP_SIZE, PROBE_CLAMP_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_CLAMP_CLIPPED_PIPELINE);
                stream.draw(0..3, 0..1);
                stream.end_render_pass();
                // The clamped block first, so the readback's two halves are in
                // the order the gate names them.
                stream.copy_image_to_buffer(&probe_clamp_copy(PROBE_CLAMP_CLAMPED_IMAGE, 0));
                stream.copy_image_to_buffer(&probe_clamp_copy(
                    PROBE_CLAMP_CLIPPED_IMAGE,
                    PROBE_CLAMP_BLOCK_BYTES,
                ));
                stream.finish(PROBE_CLAMP_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_CLAMP_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_CLAMP_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu clamp readback"),
                        buffer: PROBE_CLAMP_BUFFER,
                        offset: 0,
                        size: probe_clamp_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.clamp = GatedReadbackState::Active(ReadbackState::Requested);
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// depth-clamp readback and register its wait, unless it is already waiting,
    /// ready or unsupported — [`poll_msaa`](Self::poll_msaa)'s protocol on the
    /// clamp handle.
    pub(super) fn poll_clamp(&mut self) -> bool {
        if !self.clamp.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_CLAMP_READBACK))
        else {
            return false;
        };
        self.clamp = GatedReadbackState::Active(ReadbackState::Waiting { sequence });
        true
    }

    /// Drain, absorb, and report where the depth-clamp readback has got to.
    pub(super) fn clamp_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.clamp = GatedReadbackState::Active(ReadbackState::Undecodable {
                reason: error.to_string(),
            });
            return CLAMP_UNDECODABLE;
        }
        match &self.clamp {
            GatedReadbackState::Active(ReadbackState::Unasked) => CLAMP_UNASKED,
            GatedReadbackState::Active(ReadbackState::Requested) => CLAMP_REQUESTED,
            GatedReadbackState::Active(ReadbackState::Waiting { .. }) => CLAMP_WAITING,
            GatedReadbackState::Active(ReadbackState::Pending) => CLAMP_PENDING,
            GatedReadbackState::Active(ReadbackState::Ready { .. }) => CLAMP_READY,
            GatedReadbackState::Active(ReadbackState::Failed { .. }) => CLAMP_FAILED,
            GatedReadbackState::Active(ReadbackState::Undecodable { .. }) => CLAMP_UNDECODABLE,
            GatedReadbackState::Unsupported => CLAMP_UNSUPPORTED,
        }
    }

    /// The bytes the depth-clamp readback came back with, or an empty slice if
    /// it has not.
    pub(super) fn clamp_bytes(&self) -> &[u8] {
        self.clamp.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Whether the device this page opened has the browser's
    /// `depth-clip-control`.
    ///
    /// **Read before `__crcbl_web_gpu_probe_clamp`, and the reason the
    /// depth-clamp probe has a flag of its own**: it is what says whether a
    /// [`super::CLAMP_UNSUPPORTED`] is a device that withheld the feature or a
    /// request that never happened. `0` before a device opens.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.clamp_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the depth-clamp setup frame — the two targets, the two pipelines
    /// that differ only in `depth_clamp`, a pass into each that draws the same
    /// triangle past the far plane, the two copies, the submit and the readback
    /// request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device opened without `depth-clip-control`, the probe is re-entered, or
    /// another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_clamp()),
            Err(_) => 0,
        })
    }

    /// Poll the depth-clamp readback once. `1` when a poll is on the stream, `0`
    /// when there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_clamp()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `CLAMP_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.clamp_state(),
            Err(_) => super::CLAMP_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_clamp_state`] starts — the browser's words under
    /// [`CLAMP_FAILED`](super::CLAMP_FAILED), the decode error under
    /// [`CLAMP_UNDECODABLE`](super::CLAMP_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.clamp.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.clamp.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the two targets' texels start, once
    /// [`__crcbl_web_gpu_probe_clamp_state`] answers [`super::CLAMP_READY`] —
    /// the clamped target's block first. Null while it has not; the pointer is
    /// stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.clamp_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_clamp_bytes_ptr`] points at — the
    /// depth-clamp readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_clamp_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.clamp_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
