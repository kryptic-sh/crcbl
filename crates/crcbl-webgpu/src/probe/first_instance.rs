//! First-instance readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, ClearValue, ColorAttachment,
    ColorTargetState, ColorWrites, CommandBufferHandle, CommandEncoderDesc, CullMode, Extent3d,
    Features, Format, FrontFace, GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect,
    ImageDesc, ImageHandle, ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage,
    ImageViewDesc, ImageViewHandle, ImageViewType, IndexFormat, LoadOp, MemoryLocation,
    MultisampleState, Offset3d, PipelineLayoutDesc, PipelineLayoutHandle, PolygonMode,
    PrimitiveState, PrimitiveTopology, QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d,
    RenderPassDesc, ShaderEntry, ShaderModuleDesc, ShaderModuleHandle, StoreOp, SubmitInfo,
};

use super::{
    GatedReadbackState, PROBE_INDIRECT_DRAW_TIGHT_STRIDE, PROBE_READBACK_SIZE, Probe,
    ReadbackState, probe_handle, unorm8,
};

/// Nothing has been asked, or there is no channel to ask through.
pub const FIRST_INSTANCE_UNASKED: u32 = 0;
/// The setup frame — two colour targets of the same size, one pipeline, the
/// args and index buffers filled, a pass into each target that clears to
/// [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`] and records one
/// `draw_indexed_indirect` off [`PROBE_FIRST_INSTANCE_ARGS_BYTES`], the two
/// copies into one buffer, the submit and the request — is on the stream, and
/// no poll has been issued.
pub const FIRST_INSTANCE_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const FIRST_INSTANCE_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const FIRST_INSTANCE_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_first_instance_bytes_ptr`]
/// and [`shim::__crcbl_web_gpu_probe_first_instance_bytes_len`] carry them — the
/// zero draw's target followed by the one draw's, and the `firstInstance`
/// reached the GPU exactly when the first block's left half is
/// [`PROBE_FIRST_INSTANCE_DRAW_BYTES`] and the second block's right half is.
pub const FIRST_INSTANCE_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`CLAMP_UNDECODABLE`](crate::probe::CLAMP_UNDECODABLE)'s twin.
pub const FIRST_INSTANCE_UNDECODABLE: u32 = 5;
/// The **device** opened without [`Features::INDIRECT_FIRST_INSTANCE`], so
/// nothing was encoded: core WebGPU accepts only a zero `firstInstance` in an
/// indirect draw, and a frame that quietly wrote zero into both structures
/// instead would read back two identical halves and prove nothing.
/// [`CLAMP_UNSUPPORTED`](crate::probe::CLAMP_UNSUPPORTED)'s shape, and
/// [`shim::__crcbl_web_gpu_probe_first_instance_supported`] is what the device
/// reported.
pub const FIRST_INSTANCE_UNSUPPORTED: u32 = 6;
/// The browser refused the first-instance readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_first_instance_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_first_instance_reason_len`].
///
/// **A settled code, not a step**, [`CLAMP_FAILED`](crate::probe::CLAMP_FAILED)'s reasoning: a readback is
/// answered exactly once, so nothing further is coming.
pub const FIRST_INSTANCE_FAILED: u32 = 7;

// The first-instance probe (group AI): the one gate that shows a NON-ZERO
// `firstInstance` changing what a GPU produced. Every handle it names is
// `15 << 32` — a generation past the depth-clamp probe's `14 << 32` — so its
// live resources never land in another probe's slot in the shared page. It
// creates two images and two views, which those two types distinguish by index,
// and three buffers, which that type distinguishes the indirect probe's way;
// the module, the layout, the pipeline, the queue, the command buffer and the
// readback are each the only one of their kind at this generation.
//
// It is here because `Features::INDIRECT_FIRST_INSTANCE` is reported to callers
// off the browser's `indirect-first-instance` and nothing anywhere has ever
// carried a non-zero `firstInstance` to a browser. [`PROBE_INDIRECT_DRAW_ARGS_BYTES`]
// sets it to zero in every structure it holds — core WebGPU accepts no other
// value — and no other probe shader reads
// [`@builtin(instance_index)`](PROBE_FIRST_INSTANCE_WGSL) at all, so a
// constant-colour fullscreen triangle could not have shown the difference even
// if one had. The feature was granted, reported through the seam, and exercised
// by nothing.
//
// **THE OBSERVABLE IS WHICH HALF OF THE TARGET WAS PAINTED.** A draw whose
// `firstInstance` a browser quietly dropped raises no error anywhere — the
// buffer is written, the pass runs, the readback resolves — so the probe draws
// the *same* half-width quad twice, through one pipeline and one args buffer,
// into two targets of the same size cleared to the same colour, and the only
// difference between the two draws is the `firstInstance` in the argument
// structure each reads. [`PROBE_FIRST_INSTANCE_WGSL`] shifts the quad right by
// `instance_index`, so `firstInstance = 0` paints the left half and
// `firstInstance = 1` the right one; the pair of readings is the claim. See
// [`probe_first_instance_pipeline_desc`] for the four readings and what each of
// them means.

/// Texels across and down each of the two colour targets. [`PROBE_READBACK_SIZE`]'s
/// figure, for its 256-byte-row reason.
pub const PROBE_FIRST_INSTANCE_SIZE: u32 = PROBE_READBACK_SIZE;

/// The colour both passes clear their targets to.
///
/// **The reading that means the quad did not land here**, which is what each
/// target's *other* half must show. It is not a channel permutation of
/// [`PROBE_FIRST_INSTANCE_DRAW_BYTES`] and its alpha differs, so no swap on the
/// way out can turn one reading into the other, and every colour channel is a
/// mid-tone — away from the `0` and `255` an untouched or saturated one reads
/// as.
pub const PROBE_FIRST_INSTANCE_CLEAR_BYTES: [u8; 4] = [35, 105, 175, 255];

/// The colour the fragment shader writes.
///
/// **The reading that means the quad landed here**, which is what the half the
/// instance index selects must show.
pub const PROBE_FIRST_INSTANCE_DRAW_BYTES: [u8; 4] = [200, 145, 55, 235];

/// How many argument structures each of the two draws reads: **one**.
///
/// The pair is not a stride walk — [`PROBE_INDIRECT_DRAW_DRAWS`](crate::probe::PROBE_INDIRECT_DRAW_DRAWS) is what holds the
/// padded stride, and holding it twice would prove nothing new. What separates
/// these two draws is the offset each starts at, and so the structure each
/// reads its `firstInstance` out of.
pub const PROBE_FIRST_INSTANCE_DRAWS: u32 = 1;

/// Where the draw that must paint the **left** half reads its arguments — the
/// start of the buffer, where [`PROBE_FIRST_INSTANCE_ARGS_BYTES`] puts the
/// structure whose `firstInstance` is zero.
pub const PROBE_FIRST_INSTANCE_ZERO_OFFSET: u64 = 0;

/// Where the draw that must paint the **right** half reads its arguments — two
/// [`PROBE_INDIRECT_DRAW_TIGHT_STRIDE`]s in, past the decoy, where
/// [`PROBE_FIRST_INSTANCE_ARGS_BYTES`] puts the structure whose `firstInstance`
/// is one.
///
/// A multiple of 4, which is what `drawIndexedIndirect` requires of an
/// `indirectOffset`.
pub const PROBE_FIRST_INSTANCE_ONE_OFFSET: u64 = 2 * PROBE_INDIRECT_DRAW_TIGHT_STRIDE as u64;

/// The args buffer's contents: the two argument structures the two draws read,
/// with a **decoy** between them, as the little-endian bytes WebGPU's
/// `drawIndexedIndirect` reads.
///
/// [`PROBE_INDIRECT_DRAW_ARGS_BYTES`](crate::probe::PROBE_INDIRECT_DRAW_ARGS_BYTES)'s layout and its habit — a wrong reading of the
/// buffer leaves the clear rather than a plausible picture. The first structure
/// draws the quad with `firstInstance = 0`; the decoy one tight stride in draws
/// nothing at all, so a second draw that ignored
/// [`PROBE_FIRST_INSTANCE_ONE_OFFSET`] and stepped by the tight stride leaves
/// its target untouched; and the structure at that offset draws the same quad
/// with `firstInstance = 1`.
///
/// **The two structures differ in `firstInstance` and in nothing else**, which
/// is what makes the two readings a comparison rather than two unrelated draws.
/// `the_first_instance_args_differ_in_first_instance_and_nothing_else` is what
/// holds them to that.
pub const PROBE_FIRST_INSTANCE_ARGS_BYTES: [u8; 60] = [
    // The structure at PROBE_FIRST_INSTANCE_ZERO_OFFSET — the quad, unshifted.
    6, 0, 0, 0, // indexCount = 6
    1, 0, 0, 0, // instanceCount = 1
    0, 0, 0, 0, // firstIndex = 0
    0, 0, 0, 0, // baseVertex = 0
    0, 0, 0, 0, // firstInstance = 0
    // The decoy, one tight stride in: what a walk that stepped by the packed
    // size would read as its second structure. It draws nothing, so that walk
    // leaves the clear.
    0, 0, 0, 0, // decoy indexCount = 0
    1, 0, 0, 0, // decoy instanceCount = 1
    0, 0, 0, 0, // decoy firstIndex = 0
    0, 0, 0, 0, // decoy baseVertex = 0
    0, 0, 0, 0, // decoy firstInstance = 0
    // The structure at PROBE_FIRST_INSTANCE_ONE_OFFSET — the same quad, one
    // instance along, which is the whole of what this probe reads back.
    6, 0, 0, 0, // indexCount = 6
    1, 0, 0, 0, // instanceCount = 1
    0, 0, 0, 0, // firstIndex = 0
    0, 0, 0, 0, // baseVertex = 0
    1, 0, 0, 0, // firstInstance = 1
];

/// The index buffer's contents, as the 12 little-endian bytes of six `Uint16`
/// indices `[0, 1, 2, 3, 4, 5]` — the two triangles of
/// [`PROBE_FIRST_INSTANCE_WGSL`]'s quad, in the order its corner array holds
/// them. Twelve bytes is a multiple of the 4 `queue.writeBuffer` requires, so
/// nothing pads it.
pub const PROBE_FIRST_INSTANCE_INDEX_BYTES: [u8; 12] = [0, 0, 1, 0, 2, 0, 3, 0, 4, 0, 5, 0];

/// The queue the first-instance probe names in its command encoder. `15 << 32`.
pub const PROBE_FIRST_INSTANCE_QUEUE: QueueHandle = probe_handle(15 << 32);

/// The command buffer the first-instance probe finishes its encoder into.
/// `15 << 32`.
pub const PROBE_FIRST_INSTANCE_COMMAND_BUFFER: CommandBufferHandle = probe_handle(15 << 32);

/// The in-flight readback the first-instance probe requests and polls.
/// `15 << 32`.
pub const PROBE_FIRST_INSTANCE_READBACK: ReadbackHandle = probe_handle(15 << 32);

/// The target the draw whose `firstInstance` is **zero** paints. `15 << 32`,
/// index `0`.
pub const PROBE_FIRST_INSTANCE_ZERO_IMAGE: ImageHandle = probe_handle(15 << 32);

/// The target the draw whose `firstInstance` is **one** paints. `15 << 32`,
/// index `1`.
pub const PROBE_FIRST_INSTANCE_ONE_IMAGE: ImageHandle = probe_handle((15 << 32) | 1);

/// Either target's descriptor — they are the same size, the same format and the
/// same usage, because the *only* difference the probe permits between the two
/// halves of its readback is the `firstInstance` the draw read.
#[must_use]
pub const fn probe_first_instance_image_desc(label: &'static str) -> ImageDesc<'static> {
    ImageDesc {
        label: Some(label),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_FIRST_INSTANCE_SIZE, PROBE_FIRST_INSTANCE_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The zero draw's target view. `15 << 32`, index `0`.
pub const PROBE_FIRST_INSTANCE_ZERO_VIEW: ImageViewHandle = probe_handle(15 << 32);

/// The one draw's target view. `15 << 32`, index `1`.
pub const PROBE_FIRST_INSTANCE_ONE_VIEW: ImageViewHandle = probe_handle((15 << 32) | 1);

/// The view of the zero draw's target its pass renders into.
pub const PROBE_FIRST_INSTANCE_ZERO_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu first-instance zero view"),
    image: PROBE_FIRST_INSTANCE_ZERO_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The view of the one draw's target its pass renders into.
pub const PROBE_FIRST_INSTANCE_ONE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu first-instance one view"),
    image: PROBE_FIRST_INSTANCE_ONE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The buffer both targets are copied into and read back from. `15 << 32`,
/// index `0`.
pub const PROBE_FIRST_INSTANCE_BUFFER: BufferHandle = probe_handle(15 << 32);

/// How many bytes one target occupies in [`probe_first_instance_buffer_desc`]'s
/// buffer — and the offset the second target's copy lands at, since the first
/// starts at zero.
///
/// A multiple of 256 by construction, which is what `copyTextureToBuffer`
/// requires of a `bufferLayout.offset` here: [`PROBE_FIRST_INSTANCE_SIZE`] rows
/// of [`PROBE_FIRST_INSTANCE_SIZE`] `Rgba8Unorm` texels are 256-byte rows, so
/// any whole number of them is aligned.
pub const PROBE_FIRST_INSTANCE_BLOCK_BYTES: u64 =
    (PROBE_FIRST_INSTANCE_SIZE as u64) * (PROBE_FIRST_INSTANCE_SIZE as u64) * 4;

/// The readback buffer's descriptor — **both** targets, the zero draw's first.
///
/// One buffer rather than two, and one readback rather than two, on
/// [`probe_clamp_buffer_desc`](crate::probe::probe_clamp_buffer_desc)'s reasoning: the evidence is the *pair*, so there
/// is one answer and it either holds both blocks or holds nothing.
#[must_use]
pub const fn probe_first_instance_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu first-instance buffer"),
        size: PROBE_FIRST_INSTANCE_BLOCK_BYTES * 2,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The indirect-args buffer handle `write_buffer` fills and both
/// `draw_indexed_indirect`s read. `15 << 32`, index `1`.
pub const PROBE_FIRST_INSTANCE_ARGS_BUFFER: BufferHandle = probe_handle((15 << 32) | 1);

/// The indirect-args buffer — [`PROBE_FIRST_INSTANCE_ARGS_BYTES`] on the device,
/// [`BufferUsage::INDIRECT`] so it can back both draws and
/// [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can fill it.
///
/// Sized from those bytes, which is what keeps the structure at
/// [`PROBE_FIRST_INSTANCE_ONE_OFFSET`] inside the buffer: WebGPU refuses a
/// `drawIndexedIndirect` whose `indirectOffset` leaves fewer than
/// [`PROBE_INDIRECT_DRAW_TIGHT_STRIDE`] bytes behind it.
#[must_use]
pub const fn probe_first_instance_args_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu first-instance args buffer"),
        size: PROBE_FIRST_INSTANCE_ARGS_BYTES.len() as u64,
        usage: BufferUsage::INDIRECT.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The index buffer handle `write_buffer` fills and both passes bind.
/// `15 << 32`, index `2`.
pub const PROBE_FIRST_INSTANCE_INDEX_BUFFER: BufferHandle = probe_handle((15 << 32) | 2);

/// The index buffer — [`PROBE_FIRST_INSTANCE_INDEX_BYTES`] on the device,
/// [`BufferUsage::INDEX`] so the passes can bind it and
/// [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can fill it.
#[must_use]
pub const fn probe_first_instance_index_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu first-instance index buffer"),
        size: PROBE_FIRST_INSTANCE_INDEX_BYTES.len() as u64,
        usage: BufferUsage::INDEX.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The clear both passes load with — [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`] in the
/// colour slot, and a depth and stencil slot neither pass has an attachment for.
#[must_use]
pub const fn probe_first_instance_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_FIRST_INSTANCE_CLEAR_BYTES[0]),
            unorm8(PROBE_FIRST_INSTANCE_CLEAR_BYTES[1]),
            unorm8(PROBE_FIRST_INSTANCE_CLEAR_BYTES[2]),
            unorm8(PROBE_FIRST_INSTANCE_CLEAR_BYTES[3]),
        ],
        depth: 0.0,
        stencil: 0,
    }
}

/// The colour attachment a first-instance pass writes — cleared to
/// [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`] and stored, so the copy afterwards reads
/// what the draw left.
#[must_use]
pub const fn probe_first_instance_color_attachment(view: ImageViewHandle) -> ColorAttachment {
    ColorAttachment {
        view,
        resolve: None,
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_first_instance_clear_value(),
    }
}

/// The image→buffer copy that moves one target's texels into its block of the
/// readback buffer.
#[must_use]
pub const fn probe_first_instance_copy(image: ImageHandle, buffer_offset: u64) -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_FIRST_INSTANCE_BUFFER,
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
        image_extent: Extent3d::d2(PROBE_FIRST_INSTANCE_SIZE, PROBE_FIRST_INSTANCE_SIZE),
    }
}

/// A half-width quad in a flat colour, shifted right by the instance index.
///
/// **No vertex buffers**, [`PROBE_DRAW_WGSL`](crate::probe::PROBE_DRAW_WGSL)'s trick: `vsMain` positions from
/// `@builtin(vertex_index)` alone, out of a six-corner array the index buffer
/// walks as two triangles. The quad spans `-1..0` in clip space — the left half
/// of the target — and `f32(instance)` slides it one full half to the right, so
/// instance `0` paints the left half and instance `1` the right one and neither
/// touches the other's texels.
///
/// **`@builtin(instance_index)` is the whole of the fixture.** WebGPU defines it
/// as the draw's `firstInstance` plus the instance number, and both draws here
/// have `instanceCount = 1` — so it *is* the `firstInstance` the argument
/// structure carried, and which half comes back painted is what says whether
/// that number reached the GPU. A shader that ignored it would paint the same
/// half in both targets, which is the reading group AI calls a failure.
///
/// **Each channel is spelled `n.0/255.0`**, the byte the readback is compared
/// against divided by the `Rgba8Unorm` maximum, rather than a decimal that would
/// have to be kept in step by hand.
/// `the_first_instance_wgsl_paints_the_colour_the_gate_asserts` is what holds
/// the string to the constants, and
/// `the_first_instance_wgsl_shifts_the_quad_by_the_instance_index` what holds it
/// to reading the builtin at all.
pub const PROBE_FIRST_INSTANCE_WGSL: &str = concat!(
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32, ",
    "@builtin(instance_index) instance: u32) -> @builtin(position) vec4<f32> { ",
    "var corners = array<vec2<f32>, 6>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, -1.0), vec2<f32>(-1.0, 1.0), ",
    "vec2<f32>(0.0, -1.0), vec2<f32>(0.0, 1.0), vec2<f32>(-1.0, 1.0)); ",
    "let corner = corners[vertex]; ",
    "return vec4<f32>(corner.x + f32(instance), corner.y, 0.0, 1.0); } ",
    "@fragment fn fsMain() -> @location(0) vec4<f32> { return vec4<f32>(",
    "200.0/255.0, 145.0/255.0, 55.0/255.0, 235.0/255.0); }"
);

/// The shader module the first-instance probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`](crate::probe::PROBE_GRAPHICS_SHADER_MODULE_DESC)'s terms.
pub const PROBE_FIRST_INSTANCE_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu first-instance shader"),
    spirv: &[],
    wgsl: Some(PROBE_FIRST_INSTANCE_WGSL),
    msl: None,
    dxil: &[],
};

/// The shader-module handle the first-instance pipeline names. `15 << 32`.
pub const PROBE_FIRST_INSTANCE_SHADER_MODULE: ShaderModuleHandle = probe_handle(15 << 32);

/// The pipeline-layout handle the first-instance pipeline is built against.
/// `15 << 32`.
pub const PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(15 << 32);

/// The pipeline layout the first-instance probe's frame creates. **Empty** — the
/// shaders bind nothing.
pub const PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> =
    PipelineLayoutDesc {
        label: Some("crcbl-webgpu first-instance pipeline layout"),
        bind_group_layouts: &[],
        push_constants: None,
    };

/// The pipeline handle both passes bind. `15 << 32`.
///
/// **One pipeline, not two.** The depth-clamp probe needs a pair because the
/// flag it is testing lives in the pipeline; `firstInstance` lives in the
/// argument structure, so a second pipeline would be a second thing that could
/// differ and nothing that could be tested.
pub const PROBE_FIRST_INSTANCE_PIPELINE: GraphicsPipelineHandle = probe_handle(15 << 32);

/// The one colour target [`probe_first_instance_pipeline_desc`] writes — opaque,
/// so a surviving fragment's colour reaches the texel exactly rather than
/// blended with the clear underneath it.
pub const PROBE_FIRST_INSTANCE_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];

/// The pipeline both first-instance passes draw the quad through.
///
/// # The four readings, and why only one of them is a pass
///
/// Both passes draw [`PROBE_FIRST_INSTANCE_WGSL`]'s half-width quad into targets
/// cleared to [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`], through this pipeline and
/// off [`PROBE_FIRST_INSTANCE_ARGS_BYTES`]; what separates them is the
/// `firstInstance` in the structure each reads. Reading the zero draw's block
/// first and the one draw's block second:
///
/// * **left, right** — the only pass. The `firstInstance` in the argument
///   structure reached the shader's `instance_index`, and the two draws landed
///   a half-target apart because of it.
/// * **left, left** — the second draw's `firstInstance` reached nothing: it was
///   dropped on the wire, or the browser read the arguments and ignored the
///   field. Both draws behaved as the zero one, which is the state this probe
///   was written to end.
/// * **right, right** — both draws were shifted, so something other than the
///   argument structure is deciding the instance index and the pair proves
///   nothing. That is the probe's own control failing rather than the browser.
/// * **right, left** — inverted: the two passes, the two offsets or the two
///   copies were crossed, and the non-zero `firstInstance` is on the draw that
///   was meant to be the control.
///
/// The control is not optional. Without it, a shader that quietly shifted every
/// instance would paint the right half whatever `firstInstance` did, and the
/// gate would be green and worthless.
///
/// The rest is the shape [`PROBE_GRAPHICS_PIPELINE_DESC`](crate::probe::PROBE_GRAPHICS_PIPELINE_DESC) settled on: a
/// [`PrimitiveTopology::TriangleList`] with counter-clockwise winding, no culling
/// — so neither triangle's winding is a second reason it could disappear — no
/// depth-stencil state, and a single-sampled, unblended `Rgba8Unorm` target.
#[must_use]
pub const fn probe_first_instance_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some("crcbl-webgpu first-instance pipeline"),
        layout: PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT,
        vertex: ShaderEntry {
            module: PROBE_FIRST_INSTANCE_SHADER_MODULE,
            entry_point: "vsMain",
        },
        fragment: Some(ShaderEntry {
            module: PROBE_FIRST_INSTANCE_SHADER_MODULE,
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
        color_targets: &PROBE_FIRST_INSTANCE_COLOR_TARGETS,
    }
}

impl Probe {
    /// Whether the device this page opened has the browser's
    /// `indirect-first-instance`.
    ///
    /// [`clamp_supported`](Self::clamp_supported)'s shape and its reason: a fact
    /// the *device* reported, so a probe that could not run says why rather than
    /// being silently skipped.
    pub(super) fn first_instance_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::INDIRECT_FIRST_INSTANCE))
    }

    /// Encode the first-instance setup frame: two colour targets, one pipeline,
    /// the args and index buffers, a pass into each target that clears and
    /// records one `draw_indexed_indirect`, the two copies into one buffer, and
    /// the request that reads both blocks back.
    ///
    /// **One frame, two passes, one reply** — [`request_clamp`](Self::request_clamp)'s
    /// shape, and the two draws are in passes of their own for its reason: what
    /// is being compared is where each draw landed, and one target could only
    /// hold whichever drew last.
    ///
    /// The two draws differ in the offset they read their arguments from and in
    /// nothing else, so what separates their pictures is the `firstInstance` in
    /// the structure at that offset. [`PROBE_FIRST_INSTANCE_ARGS_BYTES`] says
    /// which reading of the buffer each outcome is.
    ///
    /// The writes are recorded before the encoder so `queue.writeBuffer` is
    /// ordered on the queue ahead of the submit that reads the buffers.
    ///
    /// `false` on three counts, and the third is not a failure:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed;
    /// * **the device opened without [`Features::INDIRECT_FIRST_INSTANCE`]**,
    ///   which leaves the probe [`FIRST_INSTANCE_UNSUPPORTED`] and encodes
    ///   nothing. Core WebGPU accepts only a zero `firstInstance` in an indirect
    ///   draw, and a frame that quietly zeroed both structures instead would read
    ///   back two identical blocks and call that a pass.
    pub(super) fn request_first_instance(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.first_instance_supported() {
            self.first_instance = GatedReadbackState::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(
                    PROBE_FIRST_INSTANCE_ZERO_IMAGE,
                    &probe_first_instance_image_desc("crcbl-webgpu first-instance zero image"),
                );
                stream.create_image_view(
                    PROBE_FIRST_INSTANCE_ZERO_VIEW,
                    &PROBE_FIRST_INSTANCE_ZERO_VIEW_DESC,
                );
                stream.create_image(
                    PROBE_FIRST_INSTANCE_ONE_IMAGE,
                    &probe_first_instance_image_desc("crcbl-webgpu first-instance one image"),
                );
                stream.create_image_view(
                    PROBE_FIRST_INSTANCE_ONE_VIEW,
                    &PROBE_FIRST_INSTANCE_ONE_VIEW_DESC,
                );
                stream.create_buffer(
                    PROBE_FIRST_INSTANCE_BUFFER,
                    &probe_first_instance_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                    &probe_first_instance_args_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_FIRST_INSTANCE_INDEX_BUFFER,
                    &probe_first_instance_index_buffer_desc(),
                );
                stream.create_shader_module(
                    PROBE_FIRST_INSTANCE_SHADER_MODULE,
                    &PROBE_FIRST_INSTANCE_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT,
                    &PROBE_FIRST_INSTANCE_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_FIRST_INSTANCE_PIPELINE,
                    &probe_first_instance_pipeline_desc(),
                );
                stream.write_buffer(
                    PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                    0,
                    &PROBE_FIRST_INSTANCE_ARGS_BYTES,
                );
                stream.write_buffer(
                    PROBE_FIRST_INSTANCE_INDEX_BUFFER,
                    0,
                    &PROBE_FIRST_INSTANCE_INDEX_BYTES,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu first-instance encoder"),
                    queue: PROBE_FIRST_INSTANCE_QUEUE,
                });
                let zero = [probe_first_instance_color_attachment(
                    PROBE_FIRST_INSTANCE_ZERO_VIEW,
                )];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu first-instance zero pass"),
                    color_attachments: &zero,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(
                        PROBE_FIRST_INSTANCE_SIZE,
                        PROBE_FIRST_INSTANCE_SIZE,
                    ),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_FIRST_INSTANCE_PIPELINE);
                stream.bind_index_buffer(PROBE_FIRST_INSTANCE_INDEX_BUFFER, 0, IndexFormat::Uint16);
                stream.draw_indexed_indirect(
                    PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                    PROBE_FIRST_INSTANCE_ZERO_OFFSET,
                    PROBE_FIRST_INSTANCE_DRAWS,
                    PROBE_INDIRECT_DRAW_TIGHT_STRIDE,
                );
                stream.end_render_pass();
                let one = [probe_first_instance_color_attachment(
                    PROBE_FIRST_INSTANCE_ONE_VIEW,
                )];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu first-instance one pass"),
                    color_attachments: &one,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(
                        PROBE_FIRST_INSTANCE_SIZE,
                        PROBE_FIRST_INSTANCE_SIZE,
                    ),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_FIRST_INSTANCE_PIPELINE);
                stream.bind_index_buffer(PROBE_FIRST_INSTANCE_INDEX_BUFFER, 0, IndexFormat::Uint16);
                stream.draw_indexed_indirect(
                    PROBE_FIRST_INSTANCE_ARGS_BUFFER,
                    PROBE_FIRST_INSTANCE_ONE_OFFSET,
                    PROBE_FIRST_INSTANCE_DRAWS,
                    PROBE_INDIRECT_DRAW_TIGHT_STRIDE,
                );
                stream.end_render_pass();
                // The zero draw's block first, so the readback's two halves are
                // in the order the gate names them.
                stream.copy_image_to_buffer(&probe_first_instance_copy(
                    PROBE_FIRST_INSTANCE_ZERO_IMAGE,
                    0,
                ));
                stream.copy_image_to_buffer(&probe_first_instance_copy(
                    PROBE_FIRST_INSTANCE_ONE_IMAGE,
                    PROBE_FIRST_INSTANCE_BLOCK_BYTES,
                ));
                stream.finish(PROBE_FIRST_INSTANCE_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_FIRST_INSTANCE_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_FIRST_INSTANCE_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu first-instance readback"),
                        buffer: PROBE_FIRST_INSTANCE_BUFFER,
                        offset: 0,
                        size: probe_first_instance_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.first_instance = GatedReadbackState::Active(ReadbackState::Requested);
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// first-instance readback and register its wait, unless it is already
    /// waiting, ready or unsupported — [`poll_clamp`](Self::poll_clamp)'s
    /// protocol on the first-instance handle.
    pub(super) fn poll_first_instance(&mut self) -> bool {
        if !self.first_instance.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_FIRST_INSTANCE_READBACK))
        else {
            return false;
        };
        self.first_instance = GatedReadbackState::Active(ReadbackState::Waiting { sequence });
        true
    }

    /// Drain, absorb, and report where the first-instance readback has got to.
    pub(super) fn first_instance_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.first_instance = GatedReadbackState::Active(ReadbackState::Undecodable {
                reason: error.to_string(),
            });
            return FIRST_INSTANCE_UNDECODABLE;
        }
        match &self.first_instance {
            GatedReadbackState::Active(ReadbackState::Unasked) => FIRST_INSTANCE_UNASKED,
            GatedReadbackState::Active(ReadbackState::Requested) => FIRST_INSTANCE_REQUESTED,
            GatedReadbackState::Active(ReadbackState::Waiting { .. }) => FIRST_INSTANCE_WAITING,
            GatedReadbackState::Active(ReadbackState::Pending) => FIRST_INSTANCE_PENDING,
            GatedReadbackState::Active(ReadbackState::Ready { .. }) => FIRST_INSTANCE_READY,
            GatedReadbackState::Active(ReadbackState::Failed { .. }) => FIRST_INSTANCE_FAILED,
            GatedReadbackState::Active(ReadbackState::Undecodable { .. }) => {
                FIRST_INSTANCE_UNDECODABLE
            }
            GatedReadbackState::Unsupported => FIRST_INSTANCE_UNSUPPORTED,
        }
    }

    /// The bytes the first-instance readback came back with, or an empty slice
    /// if it has not.
    pub(super) fn first_instance_bytes(&self) -> &[u8] {
        self.first_instance.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Whether the device this page opened has the browser's
    /// `indirect-first-instance`.
    ///
    /// **Read before `__crcbl_web_gpu_probe_first_instance`, and the reason the
    /// first-instance probe has a flag of its own**: it is what says whether a
    /// [`super::FIRST_INSTANCE_UNSUPPORTED`] is a device that withheld the
    /// feature or a request that never happened. `0` before a device opens.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.first_instance_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the first-instance setup frame — the two targets, the one
    /// pipeline, the args and index buffers, a pass into each target that draws
    /// the same quad off an argument structure of its own, the two copies, the
    /// submit and the readback request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device opened without `indirect-first-instance`, the probe is re-entered,
    /// or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_first_instance()),
            Err(_) => 0,
        })
    }

    /// Poll the first-instance readback once. `1` when a poll is on the stream,
    /// `0` when there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_first_instance()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `FIRST_INSTANCE_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.first_instance_state(),
            Err(_) => super::FIRST_INSTANCE_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_first_instance_state`] starts — the browser's
    /// words under [`FIRST_INSTANCE_FAILED`](super::FIRST_INSTANCE_FAILED), the
    /// decode error under
    /// [`FIRST_INSTANCE_UNDECODABLE`](super::FIRST_INSTANCE_UNDECODABLE), and
    /// empty otherwise. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.first_instance.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.first_instance.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the two targets' texels start, once
    /// [`__crcbl_web_gpu_probe_first_instance_state`] answers
    /// [`super::FIRST_INSTANCE_READY`] — the zero draw's block first. Null while
    /// it has not; the pointer is stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.first_instance_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_first_instance_bytes_ptr`] points
    /// at — the first-instance readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_first_instance_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.first_instance_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
