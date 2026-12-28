//! Stencil reference and readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc,
    BufferHandle,
    BufferImageCopy,
    BufferUsage,
    ClearValue,
    ColorAttachment,
    ColorTargetState,
    ColorWrites,
    CommandBufferHandle,
    CommandEncoderDesc,
    CompareOp,
    CullMode,
    DepthBias,
    DepthStencilAttachment,
    DepthStencilState,
    Extent3d,
    Format,
    FrontFace,
    GraphicsPipelineDesc,
    GraphicsPipelineHandle,
    ImageAspect,
    ImageDesc,
    ImageHandle,
    ImageSubresourceLayers,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewHandle,
    ImageViewType,
    LoadOp,
    MemoryLocation,
    MultisampleState,
    Offset3d,
    PipelineLayoutDesc,
    PipelineLayoutHandle,
    PolygonMode,
    PrimitiveState,
    PrimitiveTopology,
    QueueHandle,
    ReadbackDesc,
    ReadbackHandle,
    Rect2d,
    RenderPassDesc,
    ShaderEntry,
    ShaderModuleDesc,
    ShaderModuleHandle,
    StoreOp,
    SubmitInfo,
};

use super::{
    PROBE_READBACK_SIZE,
    Probe,
    ReadbackState,
    probe_handle,
    unorm8,
};

/// Nothing has been asked, or there is no channel to ask through.
pub const STENCIL_UNASKED: u32 = 0;
/// The setup frame — a colour target and a [`Format::D24UnormS8Uint`]
/// depth-stencil target, a pipeline that compares the stencil plane
/// [`CompareOp::Equal`] against whatever the pass last set, a pass that clears
/// the plane to [`PROBE_STENCIL_CLEARED`] and draws twice with a
/// `set_stencil_reference` before each, the copy, the submit and the request —
/// is on the stream, and no poll has been issued.
pub const STENCIL_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const STENCIL_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const STENCIL_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_stencil_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_stencil_bytes_len`] carry them — 64×64
/// `Rgba8Unorm` texels, every one [`PROBE_STENCIL_FIRST_BYTES`] if both
/// references reached the browser and were applied.
pub const STENCIL_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`](crate::probe::DRAW_UNDECODABLE)'s twin.
pub const STENCIL_UNDECODABLE: u32 = 5;
/// The browser refused the stencil readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_stencil_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_stencil_reason_len`].
///
/// **A settled code, not a step.** A readback is answered exactly once, so
/// nothing further is coming and the probe stops here instead of polling on
/// to the gate's deadline — which is what used to turn a named refusal into
/// a timeout.
pub const STENCIL_FAILED: u32 = 6;

// The stencil probe (group AC): the one gate that shows a SET STENCIL REFERENCE
// deciding which fragments survive. Every handle it names is `9 << 32` — a
// generation past the depth probe's `8 << 32` — so its seven live resources never
// land in another probe's slot in the shared page. It creates two images and two
// views, which the two types that carry two here distinguish by index; the
// buffer, the module, the layouts and the pipeline are each the only one of their
// kind at this generation.
//
// It is here because `Capability::StencilReference` is declared supported on this
// backend and no native test can witness that: the seam suite
// (`exercise_stencil_reference` in `crates/crcbl/tests/hal_seam_e2e/raster.rs`) is a
// native binary and this backend runs in a browser.
//
// **THE OBSERVABLE IS A VALUE, NOT A SURVIVED CALL.** A frame that recorded
// `setStencilReference` and had it ignored raises no error anywhere — the draw
// still runs, the readback still resolves, and the only difference is which
// fragments the stencil test discarded. So the probe is built so that exactly one
// reading follows from "both references were applied" and every other way it can
// go lands somewhere else. See [`probe_stencil_pipeline_desc`] for the three
// outcomes and what each of them means.

/// The stencil value the probe's pass clears its plane to, and the value the
/// first draw's reference matches.
///
/// **Not [`stencil::INITIAL_REFERENCE`](crcbl_hal::stencil::INITIAL_REFERENCE)**,
/// which is what a fresh pass holds and the value a `stencilClearValue` that
/// never crossed would leave: a probe that cleared to zero could not tell "the
/// reference arrived" from "nothing happened and both defaults agreed".
pub const PROBE_STENCIL_CLEARED: u32 = 0x2A;

/// The reference the second draw is given — a value the cleared plane does not
/// hold, so every one of its fragments must be discarded.
pub const PROBE_STENCIL_MISS: u32 = 0x11;

/// The stencil read mask the comparison sees through — every bit, so the mask is
/// not a second reason a reference could fail to match.
pub const PROBE_STENCIL_READ_MASK: u32 = 0xFF;

/// Texels across and down the colour target the stencil probe draws into and
/// reads back. [`PROBE_READBACK_SIZE`]'s figure, for its 256-byte-row reason.
pub const PROBE_STENCIL_SIZE: u32 = PROBE_READBACK_SIZE;

/// The colour the pass clears its target to, as the bytes a `Rgba8Unorm` texel
/// holds. **The reading that means the *first* reference never took effect**:
/// neither draw survived, so both were tested against the pass's initial
/// [`stencil::INITIAL_REFERENCE`](crcbl_hal::stencil::INITIAL_REFERENCE), which
/// [`PROBE_STENCIL_CLEARED`] is deliberately not.
///
/// The three colours here are pairwise distinct as multisets, not merely as
/// tuples: no two of them are a channel permutation of each other, so a path that
/// swapped `r` and `b` on the way out cannot turn one into another. Each is a
/// mid-tone — away from `0` and `255`, which is what an untouched or saturated
/// channel reads as.
pub const PROBE_STENCIL_BACKGROUND_BYTES: [u8; 4] = [30, 90, 150, 255];

/// The colour the first draw writes. **The one reading that means both
/// references were applied**, and the only one the gate passes on.
pub const PROBE_STENCIL_FIRST_BYTES: [u8; 4] = [60, 130, 200, 255];

/// The colour the second draw writes. **The reading that means the *second*
/// reference never took effect** — either the call was dropped or the stencil
/// test is not enabled at all, and the draw that should have been discarded drew
/// over the first.
pub const PROBE_STENCIL_SECOND_BYTES: [u8; 4] = [200, 70, 110, 255];

/// The queue the stencil probe names in its command encoder. `9 << 32`.
pub const PROBE_STENCIL_QUEUE: QueueHandle = probe_handle(9 << 32);

/// The command buffer the stencil probe finishes its encoder into. `9 << 32`.
pub const PROBE_STENCIL_COMMAND_BUFFER: CommandBufferHandle = probe_handle(9 << 32);

/// The in-flight readback the stencil probe requests and polls. `9 << 32`.
pub const PROBE_STENCIL_READBACK: ReadbackHandle = probe_handle(9 << 32);

/// The colour target the stencil probe draws into and copies out of. `9 << 32`,
/// index `0`.
pub const PROBE_STENCIL_IMAGE: ImageHandle = probe_handle(9 << 32);

/// The colour target's descriptor — the draw probe's image at this generation.
#[must_use]
pub const fn probe_stencil_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu stencil colour image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_STENCIL_SIZE, PROBE_STENCIL_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The colour target's view. `9 << 32`, index `0`.
pub const PROBE_STENCIL_IMAGE_VIEW: ImageViewHandle = probe_handle(9 << 32);

/// The view of [`probe_stencil_image_desc`]'s image the pass renders into.
pub const PROBE_STENCIL_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu stencil colour view"),
    image: PROBE_STENCIL_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The depth-stencil target whose stencil plane the draws are tested against.
/// `9 << 32`, index `1`.
pub const PROBE_STENCIL_PLANE_IMAGE: ImageHandle = probe_handle((9 << 32) | 1);

/// The depth-stencil target's descriptor.
///
/// **[`Format::D24UnormS8Uint`], which is WebGPU's `depth24plus-stencil8`** — the
/// only stencil format in core WebGPU. Its sibling `depth32float-stencil8` is
/// behind the `depth32float-stencil8` feature, and this probe's device asks for
/// nothing optional, so a probe that named it would be refused on a conforming
/// browser. Nothing here reads the *depth* plane back, which is what makes
/// `depth24plus`'s undefined memory layout irrelevant: the plane is written and
/// tested on the GPU and never copied.
///
/// [`ImageUsage::DEPTH_STENCIL_ATTACHMENT`] alone — no `TRANSFER_SRC`, because
/// the evidence is the colour target and not the plane.
#[must_use]
pub const fn probe_stencil_plane_image_desc() -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu stencil plane image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_STENCIL_SIZE, PROBE_STENCIL_SIZE),
        format: Format::D24UnormS8Uint,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
    }
}

/// The depth-stencil target's view. `9 << 32`, index `1`.
pub const PROBE_STENCIL_PLANE_VIEW: ImageViewHandle = probe_handle((9 << 32) | 1);

/// The view of [`probe_stencil_plane_image_desc`]'s image the pass attaches.
///
/// [`ImageSubresourceRange::all`] of a depth-stencil format is
/// [`ImageAspect::DEPTH`] **and** [`ImageAspect::STENCIL`], so the replayer
/// records both planes off this view and the attachment reaches WebGPU with all
/// four load and store ops — which a `depth24plus-stencil8` attachment requires
/// and a depth-only one forbids.
pub const PROBE_STENCIL_PLANE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu stencil plane view"),
    image: PROBE_STENCIL_PLANE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::D24UnormS8Uint,
    range: ImageSubresourceRange::all(Format::D24UnormS8Uint),
};

/// The buffer the drawn pixels are copied into and read back from. `9 << 32`.
pub const PROBE_STENCIL_BUFFER: BufferHandle = probe_handle(9 << 32);

/// The readback buffer's descriptor — `64 * 64 * 4` bytes, one `Rgba8Unorm`
/// texel per four.
#[must_use]
pub const fn probe_stencil_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu stencil buffer"),
        size: (PROBE_STENCIL_SIZE as u64) * (PROBE_STENCIL_SIZE as u64) * 4,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The clear the stencil pass loads with — [`PROBE_STENCIL_BACKGROUND_BYTES`] in
/// the colour slot and [`PROBE_STENCIL_CLEARED`] in the stencil one.
///
/// The depth slot is `0.0` and inert: the pipeline's `depth_compare` is
/// [`CompareOp::Always`] and it writes no depth, so nothing here can discard a
/// fragment for a reason other than the stencil test — which is the whole point
/// of a probe whose evidence is *which* fragments survived.
#[must_use]
pub const fn probe_stencil_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_STENCIL_BACKGROUND_BYTES[0]),
            unorm8(PROBE_STENCIL_BACKGROUND_BYTES[1]),
            unorm8(PROBE_STENCIL_BACKGROUND_BYTES[2]),
            unorm8(PROBE_STENCIL_BACKGROUND_BYTES[3]),
        ],
        depth: 0.0,
        stencil: PROBE_STENCIL_CLEARED,
    }
}

/// The colour attachment the stencil pass writes — cleared to the background and
/// stored, so the copy afterwards reads what the draws left.
#[must_use]
pub const fn probe_stencil_color_attachment() -> ColorAttachment {
    ColorAttachment {
        view: PROBE_STENCIL_IMAGE_VIEW,
        resolve: None,
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_stencil_clear_value(),
    }
}

/// The depth-stencil attachment the stencil pass tests against — the plane
/// cleared to [`PROBE_STENCIL_CLEARED`].
///
/// `read_only: false` because a read-only attachment reaches WebGPU with none of
/// the four load and store ops, and the clear is what puts the known value in the
/// plane.
#[must_use]
pub const fn probe_stencil_attachment() -> DepthStencilAttachment {
    DepthStencilAttachment {
        view: PROBE_STENCIL_PLANE_VIEW,
        read_only: false,
        depth_load: LoadOp::Clear,
        depth_store: StoreOp::Discard,
        stencil_load: LoadOp::Clear,
        stencil_store: StoreOp::Store,
        clear: probe_stencil_clear_value(),
    }
}

/// The image→buffer copy that moves the drawn pixels into the readback buffer —
/// the draw probe's copy on this probe's colour target and buffer.
#[must_use]
pub const fn probe_stencil_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_STENCIL_BUFFER,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: PROBE_STENCIL_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_STENCIL_SIZE, PROBE_STENCIL_SIZE),
    }
}

/// Two fullscreen triangles in one WGSL module, each a flat colour of its own.
///
/// **No vertex buffers**, [`PROBE_DRAW_WGSL`](crate::probe::PROBE_DRAW_WGSL)'s trick: `vsMain` positions from
/// `@builtin(vertex_index)` alone and `vertex % 3u` makes vertices `3..6` the
/// same oversized triangle as `0..3`, so one draw of each range covers the whole
/// target. What differs between them is the colour, chosen by `vertex < 3u` —
/// [`PROBE_STENCIL_FIRST_BYTES`] for the first, [`PROBE_STENCIL_SECOND_BYTES`]
/// for the second — and carried to the fragment stage flat, since all three
/// vertices of a triangle agree.
///
/// **Each channel is spelled `n.0/255.0`**, the byte the readback is compared
/// against divided by the `Rgba8Unorm` maximum, rather than a decimal that would
/// have to be kept in step by hand. `the_stencil_wgsl_paints_the_colours_the_gate_asserts`
/// is what holds the string to the constants.
pub const PROBE_STENCIL_WGSL: &str = concat!(
    "struct VsOut { @builtin(position) position: vec4<f32>, ",
    "@location(0) colour: vec4<f32> }; ",
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32) -> VsOut { ",
    "var positions = array<vec2<f32>, 3>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0)); ",
    "var out: VsOut; ",
    "out.position = vec4<f32>(positions[vertex % 3u], 0.0, 1.0); ",
    "out.colour = select(",
    "vec4<f32>(200.0/255.0, 70.0/255.0, 110.0/255.0, 255.0/255.0), ",
    "vec4<f32>(60.0/255.0, 130.0/255.0, 200.0/255.0, 255.0/255.0), ",
    "vertex < 3u); ",
    "return out; } ",
    "@fragment fn fsMain(in: VsOut) -> @location(0) vec4<f32> { return in.colour; }"
);

/// The shader module the stencil probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`](crate::probe::PROBE_GRAPHICS_SHADER_MODULE_DESC)'s terms.
pub const PROBE_STENCIL_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu stencil shader"),
    spirv: &[],
    wgsl: Some(PROBE_STENCIL_WGSL),
    msl: None,
    dxil: &[],
};

/// The shader-module handle the stencil probe's pipeline names. `9 << 32`.
pub const PROBE_STENCIL_SHADER_MODULE: ShaderModuleHandle = probe_handle(9 << 32);

/// The pipeline-layout handle the stencil probe's pipeline is built against.
/// `9 << 32`.
pub const PROBE_STENCIL_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(9 << 32);

/// The pipeline layout the stencil probe's frame creates. **Empty** — the shaders
/// bind nothing.
pub const PROBE_STENCIL_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu stencil pipeline layout"),
    bind_group_layouts: &[],
    push_constants: None,
};

/// The graphics-pipeline handle the stencil probe binds and draws with.
/// `9 << 32`.
pub const PROBE_STENCIL_PIPELINE: GraphicsPipelineHandle = probe_handle(9 << 32);

/// The one colour target the stencil pipeline writes — opaque, so a surviving
/// fragment's colour reaches the texel exactly rather than blended with the
/// clear underneath it.
pub const PROBE_STENCIL_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];

/// Both faces of the stencil test: compare [`CompareOp::Equal`] and write
/// nothing back whatever happens.
///
/// Front and back are identical because the triangles are not culled and their
/// winding is not the subject; keeping every op [`StencilOp::Keep`](crcbl_hal::StencilOp::Keep) beside
/// `write_mask: 0` is what makes the second draw see the same plane the first
/// one did.
const PROBE_STENCIL_FACE: crcbl_hal::StencilFaceState = crcbl_hal::StencilFaceState {
    compare: CompareOp::Equal,
    fail_op: crcbl_hal::StencilOp::Keep,
    depth_fail_op: crcbl_hal::StencilOp::Keep,
    pass_op: crcbl_hal::StencilOp::Keep,
};

/// The pipeline the stencil probe binds before both of its draws.
///
/// # The three readings, and why only one of them is a pass
///
/// The plane is cleared to [`PROBE_STENCIL_CLEARED`] and this pipeline compares
/// [`CompareOp::Equal`] against it, writing nothing back. Two draws follow, in one
/// pass, with the reference set differently before each: [`PROBE_STENCIL_CLEARED`]
/// then the first triangle, [`PROBE_STENCIL_MISS`] then the second. So
///
/// * [`PROBE_STENCIL_FIRST_BYTES`] is the only reading a browser that applied
///   both values produces — the first draw passed the test, the second was
///   discarded;
/// * [`PROBE_STENCIL_SECOND_BYTES`] means the second reference never took effect,
///   so the draw that should have been discarded drew over the first;
/// * [`PROBE_STENCIL_BACKGROUND_BYTES`] means the *first* reference never took
///   effect either, so both draws were tested against the pass's initial
///   [`stencil::INITIAL_REFERENCE`](crcbl_hal::stencil::INITIAL_REFERENCE) — the
///   reading a browser that ignored `setStencilReference` outright produces.
///
/// **The order is not free to reverse.** Drawing the rejected reference first
/// would make "the stencil test is not enabled" and "both references were
/// applied" produce the same texel, because the last draw would win either way.
///
/// `depth_write: false` with [`CompareOp::Always`] keeps the depth half inert, so
/// a discarded fragment has exactly one explanation.
#[must_use]
pub const fn probe_stencil_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some("crcbl-webgpu stencil pipeline"),
        layout: PROBE_STENCIL_PIPELINE_LAYOUT,
        vertex: ShaderEntry {
            module: PROBE_STENCIL_SHADER_MODULE,
            entry_point: "vsMain",
        },
        fragment: Some(ShaderEntry {
            module: PROBE_STENCIL_SHADER_MODULE,
            entry_point: "fsMain",
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            front_face: FrontFace::Ccw,
            cull_mode: CullMode::None,
            polygon_mode: PolygonMode::Fill,
            depth_clamp: false,
        },
        depth_stencil: Some(DepthStencilState {
            format: Format::D24UnormS8Uint,
            depth_write: false,
            depth_compare: CompareOp::Always,
            stencil: Some(crcbl_hal::StencilState {
                front: PROBE_STENCIL_FACE,
                back: PROBE_STENCIL_FACE,
                read_mask: PROBE_STENCIL_READ_MASK,
                write_mask: 0,
            }),
            bias: DepthBias {
                constant: 0,
                slope_scale: 0.0,
                clamp: 0.0,
            },
        }),
        multisample: MultisampleState {
            samples: 1,
            alpha_to_coverage: false,
        },
        color_targets: &PROBE_STENCIL_COLOR_TARGETS,
    }
}

impl Probe {
    /// Encode the stencil setup frame: a colour target and a
    /// `depth24plus-stencil8` one, the pipeline that compares the plane
    /// [`CompareOp::Equal`], a pass that clears both and draws twice with a
    /// **different stencil reference before each**, and the copy of the colour
    /// target out to the buffer that is read back.
    ///
    /// **One frame, many commands, no reply** — [`request_draw`](Self::request_draw)'s
    /// shape with a depth-stencil attachment added and a second draw, and the two
    /// `set_stencil_reference` commands that are the whole point: the first names
    /// [`PROBE_STENCIL_CLEARED`], which the plane holds, and the second
    /// [`PROBE_STENCIL_MISS`], which it does not. See
    /// [`probe_stencil_pipeline_desc`] for what each possible reading means.
    ///
    /// `false` until a device has opened, [`request_readback`](Self::request_readback)'s
    /// ordering rule — every command here is a device method.
    pub(super) fn request_stencil(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(PROBE_STENCIL_IMAGE, &probe_stencil_image_desc());
                stream.create_image_view(PROBE_STENCIL_IMAGE_VIEW, &PROBE_STENCIL_VIEW_DESC);
                stream.create_image(PROBE_STENCIL_PLANE_IMAGE, &probe_stencil_plane_image_desc());
                stream.create_image_view(PROBE_STENCIL_PLANE_VIEW, &PROBE_STENCIL_PLANE_VIEW_DESC);
                stream.create_buffer(PROBE_STENCIL_BUFFER, &probe_stencil_buffer_desc());
                stream.create_shader_module(
                    PROBE_STENCIL_SHADER_MODULE,
                    &PROBE_STENCIL_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_STENCIL_PIPELINE_LAYOUT,
                    &PROBE_STENCIL_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_STENCIL_PIPELINE,
                    &probe_stencil_pipeline_desc(),
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu stencil encoder"),
                    queue: PROBE_STENCIL_QUEUE,
                });
                let attachments = [probe_stencil_color_attachment()];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu stencil pass"),
                    color_attachments: &attachments,
                    depth_stencil_attachment: Some(probe_stencil_attachment()),
                    render_area: Rect2d::from_size(PROBE_STENCIL_SIZE, PROBE_STENCIL_SIZE),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                // The first reference is set **before** the bind, which is the
                // seam's other claim about it: a pipeline bind does not disturb
                // the current reference. A replayer that reset it here would
                // discard both draws and come back as the background colour.
                stream.set_stencil_reference(PROBE_STENCIL_CLEARED);
                stream.bind_graphics_pipeline(PROBE_STENCIL_PIPELINE);
                stream.draw(0..3, 0..1);
                stream.set_stencil_reference(PROBE_STENCIL_MISS);
                stream.draw(3..6, 0..1);
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_stencil_copy());
                stream.finish(PROBE_STENCIL_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_STENCIL_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_STENCIL_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu stencil readback"),
                        buffer: PROBE_STENCIL_BUFFER,
                        offset: 0,
                        size: probe_stencil_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.stencil = ReadbackState::Requested;
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// stencil readback and register its wait, unless it is already waiting or
    /// ready — [`poll_draw`](Self::poll_draw)'s protocol on the stencil handle.
    pub(super) fn poll_stencil(&mut self) -> bool {
        if !self.stencil.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_STENCIL_READBACK))
        else {
            return false;
        };
        self.stencil = ReadbackState::Waiting { sequence };
        true
    }

    /// Drain, absorb, and report where the stencil readback has got to.
    pub(super) fn stencil_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.stencil = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return STENCIL_UNDECODABLE;
        }
        match &self.stencil {
            ReadbackState::Unasked => STENCIL_UNASKED,
            ReadbackState::Requested => STENCIL_REQUESTED,
            ReadbackState::Waiting { .. } => STENCIL_WAITING,
            ReadbackState::Pending => STENCIL_PENDING,
            ReadbackState::Ready { .. } => STENCIL_READY,
            ReadbackState::Failed { .. } => STENCIL_FAILED,
            ReadbackState::Undecodable { .. } => STENCIL_UNDECODABLE,
        }
    }

    /// The bytes the stencil readback came back with, or an empty slice if it has
    /// not.
    pub(super) fn stencil_bytes(&self) -> &[u8] {
        self.stencil.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Encode the stencil setup frame — two targets, the masked pipeline, a pass
    /// that draws twice with a different stencil reference before each, the copy
    /// and the readback request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// probe is re-entered, or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_stencil()),
            Err(_) => 0,
        })
    }

    /// Poll the stencil readback once. `1` when a poll is on the stream, `0` when
    /// there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_stencil()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `STENCIL_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.stencil_state(),
            Err(_) => super::STENCIL_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_stencil_state`] starts — the browser's words under
    /// [`STENCIL_FAILED`](super::STENCIL_FAILED), the decode error under
    /// [`STENCIL_UNDECODABLE`](super::STENCIL_UNDECODABLE), and empty otherwise.
    /// Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.stencil.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.stencil.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the stencil probe's drawn pixels start, once
    /// [`__crcbl_web_gpu_probe_stencil_state`] answers
    /// [`super::STENCIL_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.stencil_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_stencil_bytes_ptr`] points at — the
    /// stencil readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_stencil_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.stencil_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
