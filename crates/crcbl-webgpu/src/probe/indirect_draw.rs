//! Indirect indexed-draw readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, ClearValue, ColorAttachment,
    ColorTargetState, ColorWrites, CommandBufferHandle, CommandEncoderDesc, CullMode, Extent3d,
    Format, FrontFace, GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect, ImageDesc,
    ImageHandle, ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage,
    ImageViewDesc, ImageViewHandle, ImageViewType, IndexFormat, LoadOp, MemoryLocation,
    MultisampleState, Offset3d, PipelineLayoutDesc, PipelineLayoutHandle, PolygonMode,
    PrimitiveState, PrimitiveTopology, QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d,
    RenderPassDesc, ShaderEntry, ShaderModuleDesc, ShaderModuleHandle, StoreOp, SubmitInfo,
};

use super::{
    PROBE_DRAW_CLEAR, PROBE_DRAW_COLOR_BYTES, PROBE_DRAW_WGSL, PROBE_READBACK_SIZE, Probe,
    ReadbackState, probe_handle,
};

/// Nothing has been asked, or there is no channel to ask through.
pub const INDIRECT_DRAW_UNASKED: u32 = 0;
/// The setup frame — the pipeline, the args and index buffers filled by
/// `write_buffer`, a clear, a bound pipeline, a bound index buffer, an indexed
/// indirect draw walking [`PROBE_INDIRECT_DRAW_ARGS_BYTES`] at
/// [`PROBE_INDIRECT_DRAW_STRIDE`], the copy, the submit and the request — is on the
/// stream, and no poll has been issued.
pub const INDIRECT_DRAW_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const INDIRECT_DRAW_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const INDIRECT_DRAW_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_indirect_draw_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_indirect_draw_bytes_len`] carry them — one drawn texel
/// per four, which the gate checks is the draw colour and not the clear, proving
/// an indirect draw put exactly what a direct draw would on the frame **and that
/// it read its second argument structure where [`PROBE_INDIRECT_DRAW_STRIDE`] put
/// it**.
pub const INDIRECT_DRAW_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`](crate::probe::DRAW_UNDECODABLE)'s twin.
pub const INDIRECT_DRAW_UNDECODABLE: u32 = 5;
/// The browser refused the indirect draw readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_indirect_draw_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_indirect_draw_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const INDIRECT_DRAW_FAILED: u32 = 6;
/// The clear the indirect pass loads with — the colour the indirect draw must
/// overwrite. [`PROBE_DRAW_CLEAR`]'s blue, decisive for its reason: a stub that
/// records no draw leaves these bytes, so reading the draw colour back is what
/// proves the indirect draw ran.
pub const PROBE_INDIRECT_DRAW_CLEAR: [f32; 4] = PROBE_DRAW_CLEAR;
/// The colour the fragment shader writes, as the bytes a `Rgba8Unorm` texel holds
/// — opaque red, [`PROBE_DRAW_COLOR_BYTES`]'s value. What the gate checks every
/// pixel against, and what only a real indirect draw of the fullscreen triangle
/// produces.
pub const PROBE_INDIRECT_DRAW_COLOR_BYTES: [u8; 4] = PROBE_DRAW_COLOR_BYTES;
/// One tightly packed `VkDrawIndexedIndirectCommand` — the five `u32`s
/// `indexCount`, `instanceCount`, `firstIndex`, `baseVertex` and
/// `firstInstance`, which is the structure WebGPU's `drawIndexedIndirect` reads.
///
/// Not the stride the draw asks for: [`PROBE_INDIRECT_DRAW_STRIDE`] is, and this is
/// what makes that one *padded*.
pub const PROBE_INDIRECT_DRAW_TIGHT_STRIDE: u32 = 20;
/// The stride the indirect draw walks its arguments at — twice
/// [`PROBE_INDIRECT_DRAW_TIGHT_STRIDE`], so the structures are **padded** rather than
/// tightly packed, and a multiple of 4 so every offset the walk lands on is one
/// `drawIndexedIndirect` accepts.
///
/// This is the whole of what `Capability::IndirectArgumentPaddedStride` claims
/// on this backend, and [`PROBE_INDIRECT_DRAW_ARGS_BYTES`] is laid out so that a
/// replayer which ignored it cannot pass.
pub const PROBE_INDIRECT_DRAW_STRIDE: u32 = PROBE_INDIRECT_DRAW_TIGHT_STRIDE * 2;
/// How many argument structures the draw reads — the CPU-known `draw_count`
/// `web/engine/gpu-replay.js` unrolls into that many single-draw WebGPU calls.
///
/// More than one, because a stride between structures means nothing to a draw
/// that reads one.
pub const PROBE_INDIRECT_DRAW_DRAWS: u32 = 2;
/// The args buffer's contents: two argument structures
/// [`PROBE_INDIRECT_DRAW_STRIDE`] apart, with a **decoy** in the padding between
/// them, as the little-endian bytes WebGPU's `drawIndexedIndirect` reads.
///
/// **Where the second structure is read from decides the whole picture**, which
/// is what makes the readback evidence for a padded stride rather than only for
/// an indirect draw. The first structure draws nothing at all, so nothing is
/// decided by it; the decoy sitting one *tight* stride in draws nothing either;
/// and the real 3-index single draw — `indexCount = 3`, `instanceCount = 1`,
/// then `firstIndex = 0`, `baseVertex = 0`, `firstInstance = 0`, exactly the
/// direct `draw_indexed(0..3, 0, 0..1)` the fullscreen triangle would make —
/// sits where the padded stride puts it. So the target comes back the draw
/// colour only if the walk was `offset + i * PROBE_INDIRECT_DRAW_STRIDE`, and comes
/// back the clear if the stride was ignored, if the draw count was, or if the
/// draw never happened.
///
/// [`PROBE_DISPATCH_INDIRECT_ARGS_BYTES`](crate::probe::PROBE_DISPATCH_INDIRECT_ARGS_BYTES)'s decoy is the same idea one call
/// over, and for the same reason: a probe that reads its arguments from the
/// start of the buffer proves nothing about the offset it was told to use.
pub const PROBE_INDIRECT_DRAW_ARGS_BYTES: [u8; 60] = [
    // The first structure, at offset 0 — the one every reading of the stride
    // lands on, and it draws nothing.
    0, 0, 0, 0, // indexCount = 0
    1, 0, 0, 0, // instanceCount = 1
    0, 0, 0, 0, // firstIndex = 0
    0, 0, 0, 0, // baseVertex = 0
    0, 0, 0, 0, // firstInstance = 0
    // The decoy, one tight stride in: what a walk that ignored the stride would
    // read as its second structure. It draws nothing, so that walk leaves the
    // clear.
    0, 0, 0, 0, // decoy indexCount = 0
    1, 0, 0, 0, // decoy instanceCount = 1
    0, 0, 0, 0, // decoy firstIndex = 0
    0, 0, 0, 0, // decoy baseVertex = 0
    0, 0, 0, 0, // decoy firstInstance = 0
    // The second structure, where PROBE_INDIRECT_DRAW_STRIDE puts it — the only one
    // that draws.
    3, 0, 0, 0, // indexCount = 3
    1, 0, 0, 0, // instanceCount = 1
    0, 0, 0, 0, // firstIndex = 0
    0, 0, 0, 0, // baseVertex = 0
    0, 0, 0, 0, // firstInstance = 0
];
/// The index buffer's contents, as the 8 little-endian bytes of four `Uint16`
/// indices `[0, 1, 2, 0]`. The draw reads the first three — vertex indices 0, 1
/// and 2, the fullscreen triangle's corners — and the fourth pads the write to the
/// 4-byte multiple `queue.writeBuffer` requires.
pub const PROBE_INDIRECT_DRAW_INDEX_BYTES: [u8; 8] = [0, 0, 1, 0, 2, 0, 0, 0];
/// The queue the indirect probe names in its command encoder. `7 << 32`.
pub const PROBE_INDIRECT_DRAW_QUEUE: QueueHandle = probe_handle(7 << 32);
/// The command buffer the indirect probe finishes its encoder into. `7 << 32`.
pub const PROBE_INDIRECT_DRAW_COMMAND_BUFFER: CommandBufferHandle = probe_handle(7 << 32);
/// The in-flight readback the indirect probe requests and polls. `7 << 32`.
pub const PROBE_INDIRECT_DRAW_READBACK: ReadbackHandle = probe_handle(7 << 32);
/// The image the indirect probe renders into and copies out of — the draw probe's
/// 64×64 [`Format::Rgba8Unorm`] colour target and copy source, under its own
/// handle.
#[must_use]
pub const fn probe_indirect_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu indirect image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}
/// The image handle the indirect probe renders into. `7 << 32`.
pub const PROBE_INDIRECT_DRAW_IMAGE: ImageHandle = probe_handle(7 << 32);
/// The image-view handle the indirect probe's pass clears and draws into.
/// `7 << 32`.
pub const PROBE_INDIRECT_DRAW_IMAGE_VIEW: ImageViewHandle = probe_handle(7 << 32);
/// The view of [`probe_indirect_image_desc`]'s image the indirect pass renders
/// into.
pub const PROBE_INDIRECT_DRAW_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu indirect view"),
    image: PROBE_INDIRECT_DRAW_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};
/// The buffer handle the drawn pixels are copied into and read back from.
/// `7 << 32`, index `0`.
pub const PROBE_INDIRECT_DRAW_BUFFER: BufferHandle = probe_handle(7 << 32);
/// The buffer the drawn pixels are copied into and read back from — the readback
/// buffer's shape (`64 * 64 * 4` bytes, [`MemoryLocation::HostReadback`],
/// [`BufferUsage::TRANSFER_DST`]) under [`PROBE_INDIRECT_DRAW_BUFFER`].
#[must_use]
pub const fn probe_indirect_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu indirect buffer"),
        size: (PROBE_READBACK_SIZE as u64) * (PROBE_READBACK_SIZE as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}
/// The indirect-args buffer handle `write_buffer` fills and
/// `draw_indexed_indirect` reads. `7 << 32`, index `1`.
pub const PROBE_INDIRECT_DRAW_ARGS_BUFFER: BufferHandle = probe_handle((7 << 32) | 1);
/// The indirect-args buffer — [`PROBE_INDIRECT_DRAW_ARGS_BYTES`] on the device,
/// [`BufferUsage::INDIRECT`] so it can back the draw and
/// [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can fill it.
///
/// Sized from those bytes, which is what keeps the last structure the padded
/// walk reaches inside the buffer: WebGPU refuses a `drawIndexedIndirect` whose
/// `indirectOffset` leaves fewer than [`PROBE_INDIRECT_DRAW_TIGHT_STRIDE`] bytes
/// behind it, and the padded walk's last offset is the widest one this buffer
/// has to cover.
#[must_use]
pub const fn probe_indirect_args_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu indirect args buffer"),
        size: PROBE_INDIRECT_DRAW_ARGS_BYTES.len() as u64,
        usage: BufferUsage::INDIRECT.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}
/// The index buffer handle `write_buffer` fills and `bind_index_buffer` binds.
/// `7 << 32`, index `2`.
pub const PROBE_INDIRECT_DRAW_INDEX_BUFFER: BufferHandle = probe_handle((7 << 32) | 2);
/// The index buffer — [`PROBE_INDIRECT_DRAW_INDEX_BYTES`]'s 8 bytes on the device,
/// [`BufferUsage::INDEX`] so the pass can bind it and
/// [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can fill it.
#[must_use]
pub const fn probe_indirect_index_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu indirect index buffer"),
        size: PROBE_INDIRECT_DRAW_INDEX_BYTES.len() as u64,
        usage: BufferUsage::INDEX.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}
/// The image→buffer copy that moves the drawn pixels into the readback buffer —
/// [`probe_draw_copy`](crate::probe::probe_draw_copy)'s shape under the indirect probe's own handles.
#[must_use]
pub const fn probe_indirect_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_INDIRECT_DRAW_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_INDIRECT_DRAW_IMAGE,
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
/// The shader module the indirect probe's frame creates for its pipeline — the
/// draw probe's fullscreen-triangle WGSL ([`PROBE_DRAW_WGSL`]), filed at
/// [`PROBE_INDIRECT_DRAW_SHADER_MODULE`].
pub const PROBE_INDIRECT_DRAW_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu indirect shader"),
    spirv: &[],
    wgsl: Some(PROBE_DRAW_WGSL),
    msl: None,
    dxil: &[],
};
/// The shader-module handle the indirect probe's pipeline names. `7 << 32`.
pub const PROBE_INDIRECT_DRAW_SHADER_MODULE: ShaderModuleHandle = probe_handle(7 << 32);
/// The pipeline-layout handle the indirect probe's pipeline is built against.
/// `7 << 32`.
pub const PROBE_INDIRECT_DRAW_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(7 << 32);
/// The pipeline layout the indirect probe's frame creates. **Empty** — the shaders
/// bind nothing, [`PROBE_DRAW_PIPELINE_LAYOUT_DESC`](crate::probe::PROBE_DRAW_PIPELINE_LAYOUT_DESC)'s shape.
pub const PROBE_INDIRECT_DRAW_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> =
    PipelineLayoutDesc {
        label: Some("crcbl-webgpu indirect pipeline layout"),
        bind_group_layouts: &[],
        push_constants: None,
    };
/// The graphics-pipeline handle the indirect probe binds and draws with.
/// `7 << 32`.
pub const PROBE_INDIRECT_DRAW_PIPELINE: GraphicsPipelineHandle = probe_handle(7 << 32);
/// The one colour target [`PROBE_INDIRECT_DRAW_PIPELINE_DESC`] writes —
/// [`PROBE_DRAW_COLOR_TARGETS`](crate::probe::PROBE_DRAW_COLOR_TARGETS)'s opaque `Rgba8Unorm` target.
pub const PROBE_INDIRECT_DRAW_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];
/// The pipeline the indirect probe binds before its indirect draw —
/// [`PROBE_DRAW_PIPELINE_DESC`](crate::probe::PROBE_DRAW_PIPELINE_DESC)'s colour-only fullscreen-triangle pipeline under
/// the indirect probe's own handles.
pub const PROBE_INDIRECT_DRAW_PIPELINE_DESC: GraphicsPipelineDesc<'static> = GraphicsPipelineDesc {
    label: Some("crcbl-webgpu indirect pipeline"),
    layout: PROBE_INDIRECT_DRAW_PIPELINE_LAYOUT,
    vertex: ShaderEntry {
        module: PROBE_INDIRECT_DRAW_SHADER_MODULE,
        entry_point: "vsMain",
    },
    fragment: Some(ShaderEntry {
        module: PROBE_INDIRECT_DRAW_SHADER_MODULE,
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
    color_targets: &PROBE_INDIRECT_DRAW_COLOR_TARGETS,
};

impl Probe {
    /// Encode the indirect-draw setup frame: [`request_draw`](Self::request_draw)'s
    /// frame with the draw made INDIRECT.
    ///
    /// **One frame, many commands, no reply** — the draw probe's shape on the
    /// indirect path, the live 3D-forward geometry path
    /// ([`GeometryPath::IndirectPerBatch`](crcbl_hal::GeometryPath::IndirectPerBatch)).
    /// It records the image, its view, the host readback buffer, the indirect-args
    /// buffer ([`BufferUsage::INDIRECT`]) and the index buffer
    /// ([`BufferUsage::INDEX`]), the pipeline's three resources, then **fills the
    /// args and index buffers with [`write_buffer`](crate::StreamWriter::write_buffer)**
    /// — the args are [`PROBE_INDIRECT_DRAW_ARGS_BYTES`] (two structures a padded
    /// stride apart, with a decoy in between), the indices
    /// [`PROBE_INDIRECT_DRAW_INDEX_BYTES`]. A command encoder, a render pass that
    /// clears [`PROBE_INDIRECT_DRAW_VIEW_DESC`]'s view to [`PROBE_INDIRECT_DRAW_CLEAR`], binds
    /// the pipeline, binds the index buffer and records
    /// [`draw_indexed_indirect`](crate::StreamWriter::draw_indexed_indirect) reading
    /// the args from offset 0, [`PROBE_INDIRECT_DRAW_DRAWS`] of them at
    /// [`PROBE_INDIRECT_DRAW_STRIDE`]. The copy out, the finish, the submit, and the
    /// `request_readback` under [`PROBE_INDIRECT_DRAW_READBACK`] close it.
    ///
    /// **The stride is the point of the draw being this shape**, not
    /// decoration: only the structure the padded stride reaches draws the
    /// triangle, so the pixels that come back are what holds
    /// `Capability::IndirectArgumentPaddedStride`'s `Support::Yes` to a value.
    /// [`PROBE_INDIRECT_DRAW_ARGS_BYTES`] says which reading of the buffer each
    /// outcome is.
    ///
    /// The writes are recorded before the encoder so `queue.writeBuffer` is ordered
    /// on the queue ahead of the submit that reads the buffers.
    ///
    /// None is answered — every handle is caller-allocated — so it is
    /// [`encode`](crate::web::StreamChannel::encode); the poll is what is awaited.
    ///
    /// `false` until a device has opened, [`request_draw`](Self::request_draw)'s
    /// ordering rule — every command after the resources is a device method.
    pub(super) fn request_indirect(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(PROBE_INDIRECT_DRAW_IMAGE, &probe_indirect_image_desc());
                stream.create_image_view(
                    PROBE_INDIRECT_DRAW_IMAGE_VIEW,
                    &PROBE_INDIRECT_DRAW_VIEW_DESC,
                );
                stream.create_buffer(PROBE_INDIRECT_DRAW_BUFFER, &probe_indirect_buffer_desc());
                stream.create_buffer(
                    PROBE_INDIRECT_DRAW_ARGS_BUFFER,
                    &probe_indirect_args_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_INDIRECT_DRAW_INDEX_BUFFER,
                    &probe_indirect_index_buffer_desc(),
                );
                stream.create_shader_module(
                    PROBE_INDIRECT_DRAW_SHADER_MODULE,
                    &PROBE_INDIRECT_DRAW_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_INDIRECT_DRAW_PIPELINE_LAYOUT,
                    &PROBE_INDIRECT_DRAW_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_INDIRECT_DRAW_PIPELINE,
                    &PROBE_INDIRECT_DRAW_PIPELINE_DESC,
                );
                stream.write_buffer(
                    PROBE_INDIRECT_DRAW_ARGS_BUFFER,
                    0,
                    &PROBE_INDIRECT_DRAW_ARGS_BYTES,
                );
                stream.write_buffer(
                    PROBE_INDIRECT_DRAW_INDEX_BUFFER,
                    0,
                    &PROBE_INDIRECT_DRAW_INDEX_BYTES,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu indirect encoder"),
                    queue: PROBE_INDIRECT_DRAW_QUEUE,
                });
                let attachments = [ColorAttachment {
                    view: PROBE_INDIRECT_DRAW_IMAGE_VIEW,
                    resolve: None,
                    load: LoadOp::Clear,
                    store: StoreOp::Store,
                    clear: ClearValue::color(PROBE_INDIRECT_DRAW_CLEAR),
                }];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu indirect pass"),
                    color_attachments: &attachments,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(PROBE_READBACK_SIZE, PROBE_READBACK_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_INDIRECT_DRAW_PIPELINE);
                stream.bind_index_buffer(PROBE_INDIRECT_DRAW_INDEX_BUFFER, 0, IndexFormat::Uint16);
                stream.draw_indexed_indirect(
                    PROBE_INDIRECT_DRAW_ARGS_BUFFER,
                    0,
                    PROBE_INDIRECT_DRAW_DRAWS,
                    PROBE_INDIRECT_DRAW_STRIDE,
                );
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_indirect_copy());
                stream.finish(PROBE_INDIRECT_DRAW_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_INDIRECT_DRAW_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_INDIRECT_DRAW_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu indirect readback"),
                        buffer: PROBE_INDIRECT_DRAW_BUFFER,
                        offset: 0,
                        size: probe_indirect_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.indirect = ReadbackState::Requested;
        }
        encoded
    }
    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// indirect draw's readback and register its wait, unless it is already waiting
    /// or ready — [`poll_draw`](Self::poll_draw)'s protocol on the indirect handle.
    pub(super) fn poll_indirect(&mut self) -> bool {
        if !self.indirect.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_INDIRECT_DRAW_READBACK))
        else {
            return false;
        };
        self.indirect = ReadbackState::Waiting { sequence };
        true
    }
    /// Drain, absorb, and report where the indirect-draw readback has got to.
    pub(super) fn indirect_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.indirect = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return INDIRECT_DRAW_UNDECODABLE;
        }
        match &self.indirect {
            ReadbackState::Unasked => INDIRECT_DRAW_UNASKED,
            ReadbackState::Requested => INDIRECT_DRAW_REQUESTED,
            ReadbackState::Waiting { .. } => INDIRECT_DRAW_WAITING,
            ReadbackState::Pending => INDIRECT_DRAW_PENDING,
            ReadbackState::Ready { .. } => INDIRECT_DRAW_READY,
            ReadbackState::Failed { .. } => INDIRECT_DRAW_FAILED,
            ReadbackState::Undecodable { .. } => INDIRECT_DRAW_UNDECODABLE,
        }
    }
    /// The bytes the indirect-draw readback came back with, or an empty slice if it
    /// has not.
    pub(super) fn indirect_bytes(&self) -> &[u8] {
        self.indirect.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Ask the page to render one frame with an INDIRECT draw and start reading it
    /// back on the device it opened.
    ///
    /// `1` when the setup frame — the pipeline's three resources, image, view,
    /// host buffer, indirect-args and index buffers, the two `write_buffer` fills,
    /// an encoder, a render pass that clears then binds the pipeline and index
    /// buffer and records a `drawIndexedIndirect`, the copy, finish, submit and
    /// `request_readback` — is on the stream; `0` when no device has opened yet,
    /// the probe is re-entered, or another channel is installed.
    ///
    /// **This is the decisive observation point of the indirect-draw arms**: the
    /// draw probe proves a direct `draw` overwrites a clear, and this proves an
    /// indirect `drawIndexedIndirect` reading its counts from a buffer puts exactly
    /// the same pixels there — the fragment's colour, not the clear's, and a stub
    /// that skips the draw cannot forge them.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_indirect_draw() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_indirect()),
            Err(_) => 0,
        })
    }
    /// Poll the indirect draw's in-flight readback, once, on the reply channel.
    ///
    /// `1` when a [`poll_readback`](crate::StreamWriter::poll_readback) is on the
    /// stream with its wait registered; `0` when there is nothing to poll for — no
    /// indirect draw requested, a poll already unanswered, or the bytes already in
    /// — or when the channel would not take it. A no-op until the previous poll is
    /// answered, so the gate can call it blindly each frame.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_indirect_draw_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_indirect()),
            Err(_) => 0,
        })
    }
    /// Drain the replies and report where the indirect-draw readback has got to —
    /// one of the `INDIRECT_DRAW_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_indirect_draw_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.indirect_state(),
            Err(_) => super::INDIRECT_DRAW_UNASKED,
        })
    }
    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_indirect_draw_state`] starts — the browser's words under
    /// [`INDIRECT_DRAW_FAILED`](super::INDIRECT_DRAW_FAILED), the decode error under
    /// [`INDIRECT_DRAW_UNDECODABLE`](super::INDIRECT_DRAW_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_indirect_draw_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.indirect.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_indirect_draw_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.indirect.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
    /// A pointer into wasm memory to the bytes the indirect-draw readback came back
    /// with.
    ///
    /// Read [`__crcbl_web_gpu_probe_indirect_draw_bytes_len`] bytes from here, and only
    /// once [`__crcbl_web_gpu_probe_indirect_draw_state`] has answered
    /// [`INDIRECT_DRAW_READY`](super::INDIRECT_DRAW_READY): before that the length is `0` and
    /// this points at an empty buffer. Nothing here grows wasm memory, so the
    /// pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_indirect_draw_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.indirect_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }
    /// How many bytes [`__crcbl_web_gpu_probe_indirect_draw_bytes_ptr`] points at — the
    /// indirect-draw readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_indirect_draw_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.indirect_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
