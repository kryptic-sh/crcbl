//! Draw-and-readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, ClearValue, ColorAttachment,
    ColorTargetState, ColorWrites, CommandBufferHandle, CommandEncoderDesc, CullMode, Extent3d,
    Format, FrontFace, GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect, ImageDesc,
    ImageHandle, ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage,
    ImageViewDesc, ImageViewHandle, ImageViewType, LoadOp, MemoryLocation, MultisampleState,
    Offset3d, PipelineLayoutDesc, PipelineLayoutHandle, PolygonMode, PrimitiveState,
    PrimitiveTopology, QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d, RenderPassDesc,
    ShaderEntry, ShaderModuleDesc, ShaderModuleHandle, StoreOp, SubmitInfo,
};

use super::{PROBE_READBACK_SIZE, Probe, ReadbackState, probe_handle};

/// Nothing has been asked, or there is no channel to ask through.
pub const DRAW_UNASKED: u32 = 0;
/// The setup frame — the pipeline, a clear, a bound pipeline, a draw, the copy,
/// the submit and the request — is on the stream, and no poll has been issued.
pub const DRAW_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const DRAW_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const DRAW_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_draw_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_draw_bytes_len`] carry them — one drawn texel
/// per four, which the gate checks is the draw colour and not the clear.
pub const DRAW_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`READBACK_UNDECODABLE`](crate::probe::READBACK_UNDECODABLE)'s twin.
pub const DRAW_UNDECODABLE: u32 = 5;
/// The browser refused the draw readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_draw_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_draw_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const DRAW_FAILED: u32 = 6;
/// The clear the draw pass loads with — the colour the draw must overwrite.
///
/// The same channels as [`PROBE_READBACK_CLEAR`](crate::probe::PROBE_READBACK_CLEAR), and exact in 8 bits for its
/// reason. It is decisive that this is **not** [`PROBE_DRAW_COLOR_BYTES`]: a stub
/// that binds no pipeline and draws nothing leaves these bytes in the buffer, so
/// the gate reading back the draw colour instead is what proves the draw ran.
pub const PROBE_DRAW_CLEAR: [f32; 4] = [0.25, 0.5, 0.75, 1.0];
/// The colour the fragment shader writes, as the bytes a `Rgba8Unorm` texel
/// holds — opaque red, `vec4<f32>(1.0, 0.0, 0.0, 1.0)`. What the gate checks
/// every pixel against, and what only a real `setPipeline` + `draw` produces.
pub const PROBE_DRAW_COLOR_BYTES: [u8; 4] = [255, 0, 0, 255];
/// The queue the draw probe names in its command encoder. `2 << 32` — carried,
/// not used to pick a queue: WebGPU has one implicit queue.
pub const PROBE_DRAW_QUEUE: QueueHandle = probe_handle(2 << 32);
/// The command buffer the draw probe finishes its encoder into. `2 << 32`.
pub const PROBE_DRAW_COMMAND_BUFFER: CommandBufferHandle = probe_handle(2 << 32);
/// The in-flight readback the draw probe requests and polls. `2 << 32`.
pub const PROBE_DRAW_READBACK: ReadbackHandle = probe_handle(2 << 32);
/// The image the draw probe renders into and copies out of — a 64×64
/// [`Format::Rgba8Unorm`] colour target and copy source, [`PROBE_DRAW_IMAGE`]'s
/// own descriptor so it never shares a slot with the readback probe's image.
#[must_use]
pub const fn probe_draw_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu draw image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}
/// The image handle the draw probe renders into. `2 << 32`.
pub const PROBE_DRAW_IMAGE: ImageHandle = probe_handle(2 << 32);
/// The image-view handle the draw probe's pass clears and draws into. `2 << 32`.
pub const PROBE_DRAW_IMAGE_VIEW: ImageViewHandle = probe_handle(2 << 32);
/// The view of [`probe_draw_image_desc`]'s image the draw pass renders into.
pub const PROBE_DRAW_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu draw view"),
    image: PROBE_DRAW_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};
/// The buffer handle the drawn pixels are copied into and read back from.
/// `2 << 32`.
pub const PROBE_DRAW_BUFFER: BufferHandle = probe_handle(2 << 32);
/// The buffer the drawn pixels are copied into and read back from — the readback
/// buffer's shape (`64 * 64 * 4` bytes, [`MemoryLocation::HostReadback`],
/// [`BufferUsage::TRANSFER_DST`]) under [`PROBE_DRAW_BUFFER`].
#[must_use]
pub const fn probe_draw_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu draw buffer"),
        size: (PROBE_READBACK_SIZE as u64) * (PROBE_READBACK_SIZE as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}
/// The image→buffer copy that moves the drawn pixels into the readback buffer —
/// tightly packed (`64 × 4 = 256` bytes per row, already 256-aligned), the whole
/// 64×64 mip-0 slice, under the draw probe's own image and buffer handles.
#[must_use]
pub const fn probe_draw_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_DRAW_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_DRAW_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
    }
}
/// A fullscreen-triangle WGSL module that paints the target one flat colour.
///
/// **No vertex buffers.** `vsMain` positions three vertices from
/// `@builtin(vertex_index)` alone — `(-1,-1)`, `(3,-1)`, `(-1,3)`, the oversized
/// triangle that covers the whole viewport — so the draw needs no geometry bound,
/// which is what lets the probe draw with an empty pipeline layout. `fsMain`
/// returns a constant opaque red, [`PROBE_DRAW_COLOR_BYTES`]'s colour, so every
/// covered texel is the same known value. `vsMain`/`fsMain` are the entry points
/// [`PROBE_DRAW_PIPELINE_DESC`] names.
pub const PROBE_DRAW_WGSL: &str = concat!(
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> { ",
    "var positions = array<vec2<f32>, 3>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0)); ",
    "return vec4<f32>(positions[vertex], 0.0, 1.0); } ",
    "@fragment fn fsMain() -> @location(0) vec4<f32> ",
    "{ return vec4<f32>(1.0, 0.0, 0.0, 1.0); }"
);
/// The shader module the draw probe's frame creates for its pipeline. WGSL only,
/// on [`PROBE_GRAPHICS_SHADER_MODULE_DESC`](crate::probe::PROBE_GRAPHICS_SHADER_MODULE_DESC)'s terms, filed at
/// [`PROBE_DRAW_SHADER_MODULE`].
pub const PROBE_DRAW_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu draw shader"),
    spirv: &[],
    wgsl: Some(PROBE_DRAW_WGSL),
    msl: None,
    dxil: &[],
};
/// The shader-module handle the draw probe's pipeline names. `2 << 32`.
pub const PROBE_DRAW_SHADER_MODULE: ShaderModuleHandle = probe_handle(2 << 32);
/// The pipeline-layout handle the draw probe's pipeline is built against.
/// `2 << 32`.
pub const PROBE_DRAW_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(2 << 32);
/// The pipeline layout the draw probe's frame creates. **Empty** — the shaders
/// bind nothing, so there are no bind-group layouts and no push constants.
pub const PROBE_DRAW_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu draw pipeline layout"),
    bind_group_layouts: &[],
    push_constants: None,
};
/// The graphics-pipeline handle the draw probe binds and draws with. `2 << 32`.
pub const PROBE_DRAW_PIPELINE: GraphicsPipelineHandle = probe_handle(2 << 32);
/// The one colour target [`PROBE_DRAW_PIPELINE_DESC`] writes.
///
/// [`Format::Rgba8Unorm`] to match the render target, and **`blend: None`** —
/// opaque, so the fragment's colour is written to the texel exactly with no
/// blend against the clear underneath it. That exactness is what lets the gate
/// assert the read-back bytes are [`PROBE_DRAW_COLOR_BYTES`] and not a mix.
pub const PROBE_DRAW_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];
/// The pipeline the draw probe binds before its draw.
///
/// **Colour only** — `depth_stencil: None`, not the graphics-probe default's
/// reversed-Z depth — because the pass has no depth attachment and the draw only
/// needs to write colour. A plain [`PrimitiveTopology::TriangleList`] with no
/// culling so the fullscreen triangle always rasterises whichever way it winds;
/// single-sampled so no attachment must be multisampled; and the one opaque
/// colour target above. `vertex` and `fragment` both name
/// [`PROBE_DRAW_SHADER_MODULE`] with the two entry points its WGSL declares.
pub const PROBE_DRAW_PIPELINE_DESC: GraphicsPipelineDesc<'static> = GraphicsPipelineDesc {
    label: Some("crcbl-webgpu draw pipeline"),
    layout: PROBE_DRAW_PIPELINE_LAYOUT,
    vertex: ShaderEntry {
        module: PROBE_DRAW_SHADER_MODULE,
        entry_point: "vsMain",
    },
    fragment: Some(ShaderEntry {
        module: PROBE_DRAW_SHADER_MODULE,
        entry_point: "fsMain",
    }),
    primitive: PrimitiveState {
        topology: PrimitiveTopology::TriangleList,
        front_face: FrontFace::Ccw,
        cull_mode: CullMode::None,
        polygon_mode: PolygonMode::Fill,
        depth_clamp: false,
    },
    depth_stencil: None,
    multisample: MultisampleState {
        samples: 1,
        alpha_to_coverage: false,
    },
    color_targets: &PROBE_DRAW_COLOR_TARGETS,
};

impl Probe {
    /// Encode the draw setup frame: a red-triangle pipeline, a pass that clears
    /// to [`PROBE_DRAW_CLEAR`] and then binds it and draws, and the copy to a host
    /// buffer that is read back.
    ///
    /// **One frame, many commands, no reply** — [`request_readback`](Self::request_readback)'s
    /// frame with three creations prepended (the shader module, the empty pipeline
    /// layout, the pipeline) and two commands added inside the pass (the bind and
    /// the draw). It records the image, its view, the host buffer, the pipeline's
    /// three resources, a command encoder, a render pass that clears the view,
    /// **binds [`PROBE_DRAW_PIPELINE`] and draws three vertices**, the copy, the
    /// finish, the submit, and the `request_readback` under [`PROBE_DRAW_READBACK`].
    /// None is answered — every handle is caller-allocated — so it is
    /// [`encode`](StreamChannel::encode); the poll is what is awaited.
    ///
    /// `false` until a device has opened, [`request_readback`](Self::request_readback)'s
    /// ordering rule — every command here is a device method.
    pub(super) fn request_draw(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(PROBE_DRAW_IMAGE, &probe_draw_image_desc());
                stream.create_image_view(PROBE_DRAW_IMAGE_VIEW, &PROBE_DRAW_VIEW_DESC);
                stream.create_buffer(PROBE_DRAW_BUFFER, &probe_draw_buffer_desc());
                stream
                    .create_shader_module(PROBE_DRAW_SHADER_MODULE, &PROBE_DRAW_SHADER_MODULE_DESC);
                stream.create_pipeline_layout(
                    PROBE_DRAW_PIPELINE_LAYOUT,
                    &PROBE_DRAW_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(PROBE_DRAW_PIPELINE, &PROBE_DRAW_PIPELINE_DESC);
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu draw encoder"),
                    queue: PROBE_DRAW_QUEUE,
                });
                let attachments = [ColorAttachment {
                    view: PROBE_DRAW_IMAGE_VIEW,
                    resolve: None,
                    load: LoadOp::Clear,
                    store: StoreOp::Store,
                    clear: ClearValue::color(PROBE_DRAW_CLEAR),
                }];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu draw pass"),
                    color_attachments: &attachments,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_DRAW_PIPELINE);
                stream.draw(0..3, 0..1);
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_draw_copy());
                stream.finish(PROBE_DRAW_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_DRAW_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_DRAW_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu draw readback"),
                        buffer: PROBE_DRAW_BUFFER,
                        offset: 0,
                        size: probe_draw_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.draw = ReadbackState::Requested;
        }
        encoded
    }
    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// draw's readback and register its wait, unless it is already waiting or
    /// ready — [`poll_readback`](Self::poll_readback)'s protocol on the draw's
    /// handle.
    pub(super) fn poll_draw(&mut self) -> bool {
        if !self.draw.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_DRAW_READBACK))
        else {
            return false;
        };
        self.draw = ReadbackState::Waiting { sequence };
        true
    }
    /// Drain, absorb, and report where the draw readback has got to.
    pub(super) fn draw_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.draw = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return DRAW_UNDECODABLE;
        }
        match &self.draw {
            ReadbackState::Unasked => DRAW_UNASKED,
            ReadbackState::Requested => DRAW_REQUESTED,
            ReadbackState::Waiting { .. } => DRAW_WAITING,
            ReadbackState::Pending => DRAW_PENDING,
            ReadbackState::Ready { .. } => DRAW_READY,
            ReadbackState::Failed { .. } => DRAW_FAILED,
            ReadbackState::Undecodable { .. } => DRAW_UNDECODABLE,
        }
    }
    /// The bytes the draw readback came back with, or an empty slice if it has
    /// not.
    pub(super) fn draw_bytes(&self) -> &[u8] {
        self.draw.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;
    use super::DRAW_UNASKED;

    /// Ask the page to draw a red triangle over a clear and start reading it back
    /// on the device it opened.
    ///
    /// `1` when the setup frame — the pipeline's three resources, image, view,
    /// host buffer, encoder, a render pass that clears then binds and draws, the
    /// copy, finish, submit and `request_readback` — is on the stream; `0` when no
    /// device has opened yet, the probe is re-entered, or another channel is
    /// installed.
    ///
    /// **This is the decisive observation point of the draw arms**: the readback
    /// probe proves a clear reaches host memory, and this proves a `setPipeline` +
    /// `draw` overwrites that clear — its bytes are the fragment's colour, not the
    /// clear's, and a stub that skips the draw cannot forge them.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_draw() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_draw()),
            Err(_) => 0,
        })
    }
    /// Poll the draw's in-flight readback, once, on the reply channel.
    ///
    /// `1` when a [`poll_readback`](crate::StreamWriter::poll_readback) is on the
    /// stream with its wait registered; `0` when there is nothing to poll for — no
    /// draw requested, a poll already unanswered, or the bytes already in — or when
    /// the channel would not take it. A no-op until the previous poll is answered,
    /// so the gate can call it blindly each frame.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_draw_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_draw()),
            Err(_) => 0,
        })
    }
    /// Drain the replies and report where the draw readback has got to — one of
    /// the `DRAW_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_draw_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.draw_state(),
            Err(_) => super::DRAW_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_draw_state`] starts — the browser's words under
    /// [`DRAW_FAILED`](super::DRAW_FAILED), the decode error under
    /// [`DRAW_UNDECODABLE`](super::DRAW_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_draw_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.draw.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_draw_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.draw.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// A pointer into wasm memory to the bytes the draw readback came back with.
    ///
    /// Read [`__crcbl_web_gpu_probe_draw_bytes_len`] bytes from here, and only once
    /// [`__crcbl_web_gpu_probe_draw_state`] has answered [`DRAW_READY`](super::DRAW_READY):
    /// before that the length is `0` and this points at an empty buffer. Nothing
    /// here grows wasm memory, so the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_draw_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.draw_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How many bytes [`__crcbl_web_gpu_probe_draw_bytes_ptr`] points at — the draw
    /// readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_draw_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.draw_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
