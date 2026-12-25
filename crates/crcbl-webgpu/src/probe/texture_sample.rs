//! Texture-sampling readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource, BufferDesc, BufferHandle,
    BufferImageCopy, BufferUsage, ClearValue, ColorAttachment, ColorTargetState, ColorWrites,
    CommandBufferHandle, CommandEncoderDesc, CullMode, Extent3d, FilterMode, Format, FrontFace,
    GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect, ImageDesc, ImageHandle,
    ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage, ImageViewDesc,
    ImageViewHandle, ImageViewType, LoadOp, MemoryLocation, MultisampleState, Offset3d,
    PipelineLayoutDesc, PipelineLayoutHandle, PolygonMode, PrimitiveState, PrimitiveTopology,
    QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d, RenderPassDesc, SampleType,
    SamplerAddressMode, SamplerDesc, SamplerHandle, ShaderEntry, ShaderModuleDesc,
    ShaderModuleHandle, ShaderStages, StoreOp, SubmitInfo,
};

use super::{PROBE_READBACK_SIZE, Probe, ReadbackState, probe_handle, unorm8};

/// Nothing has been asked, or there is no channel to ask through.
pub const TEXTURE_SAMPLE_UNASKED: u32 = 0;
/// The setup frame — a two-by-two source image and a
/// [`PROBE_TEXTURE_SAMPLE_SIZE`] target, the upload buffer filled and copied
/// into the source, a nearest sampler, a bind group holding the source's view
/// and that sampler, one pipeline, a pass that clears to
/// [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] and draws a quad sampling the source,
/// the copy out, the submit and the request — is on the stream, and no poll has
/// been issued.
pub const TEXTURE_SAMPLE_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const TEXTURE_SAMPLE_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const TEXTURE_SAMPLE_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_texture_sample_bytes_ptr`]
/// and [`shim::__crcbl_web_gpu_probe_texture_sample_bytes_len`] carry them — one
/// block of `Rgba8Unorm` texels, and the texture reached the fragment shader
/// exactly when each quadrant of it is the source texel in the same corner.
pub const TEXTURE_SAMPLE_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`DRAW_UNDECODABLE`](crate::probe::DRAW_UNDECODABLE)'s twin.
pub const TEXTURE_SAMPLE_UNDECODABLE: u32 = 5;
/// The browser refused the texture-sample readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_texture_sample_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_texture_sample_reason_len`].
///
/// **A settled code, not a step**, [`CLAMP_FAILED`](crate::probe::CLAMP_FAILED)'s reasoning: a readback is
/// answered exactly once, so nothing further is coming.
///
/// **`6`, and there is no `7`.** The depth-clamp and first-instance probes spend
/// `6` on an `UNSUPPORTED` because a device can withhold the feature their
/// fixtures need; sampling a texture is core WebGPU and no device can withhold
/// it, so this probe's codes are [`DRAW_FAILED`](crate::probe::DRAW_FAILED)'s seven rather than those eight.
/// An arm nothing can reach would read as covered and cover nothing.
pub const TEXTURE_SAMPLE_FAILED: u32 = 6;

// The texture-sampling probe (group AJ): the one gate that shows a texture
// reaching a fragment shader. Every handle it names is `16 << 32` — a
// generation past the first-instance probe's `15 << 32` — so its live resources
// never land in another probe's slot in the shared page. It creates two images
// and two views, which those two types distinguish by index, and two buffers,
// which that type distinguishes the same way; the sampler, the bind-group
// layout, the bind group, the module, the pipeline layout, the pipeline, the
// queue, the command buffer and the readback are each the only one of their
// kind at this generation.
//
// It is here because [`BindingKind::SampledImage`] and [`BindingKind::Sampler`]
// had never been exercised past *creation*. [`PROBE_BIND_GROUP_LAYOUT_ENTRIES`]
// declares both, and group M asks a browser to build that layout — but a
// `GPUBindGroupLayout` reports its `label` and nothing else, so what group M can
// hold it to is that the device queued no error. No probe shader had ever
// contained a `textureSample` at all: the seam could describe a sampled-image
// binding and nothing had ever shown that a texture bound through one reaches a
// fragment shader, let alone that the texel it delivers is the right one.
//
// **THE OBSERVABLE IS WHICH COLOUR EACH QUADRANT OF THE TARGET CAME BACK AS.** A
// sampler bound to the wrong slot, a view resolved out of the wrong table, an
// axis flipped between the vertex shader and the texture — none of them raises
// an error anywhere. The pass runs, the readback resolves, and a plausible
// picture comes back. So the source image carries **four different colours, one
// per texel**, the fullscreen quad maps the whole source over the whole target,
// and the four quadrants that come back are the claim. See
// [`probe_texture_sample_pipeline_desc`] for which wrong reading each quadrant
// rules out.
//
// **NO FEATURE GATES IT.** Sampling a `rgba8unorm` texture is core WebGPU: there
// is no adapter that can refuse this and no device that can withhold it, so
// unlike the depth-clamp probe (group AH) and the first-instance one (group AI)
// this probe has no `Unsupported` state. Its codes are
// [`DRAW_UNASKED`]'s seven, not those two probes' eight, precisely so there is
// no arm a runner could take that reads as covered while proving nothing.

/// Texels across and down the colour target the sampling pass draws into and
/// reads back. [`PROBE_READBACK_SIZE`]'s figure, for its 256-byte-row reason.
pub const PROBE_TEXTURE_SAMPLE_SIZE: u32 = PROBE_READBACK_SIZE;

/// Texels across and down the **source** image — the one the shader samples.
///
/// Two, which is the smallest image with a quadrant to put each colour in. One
/// texel could not tell "sampled the texture" from "returned a constant"; a
/// single row could not tell a flipped V axis from a correct one; a single
/// column could not tell a flipped U. Two by two is the smallest fixture where
/// every one of those readings differs from every other.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_SIZE: u32 = 2;

/// How many corners [`PROBE_TEXTURE_SAMPLE_WGSL`]'s array holds, and so the
/// vertex count the draw records: two triangles of a quad, with no index buffer
/// and no vertex buffer.
pub const PROBE_TEXTURE_SAMPLE_CORNERS: u32 = 6;

/// The **padded** row pitch of [`PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES`], in texels.
///
/// A `copyBufferToTexture` whose copy is more than one row deep must name a
/// `bytesPerRow` that is a multiple of 256, and this image is two rows deep. Its
/// own row is `PROBE_TEXTURE_SAMPLE_SOURCE_SIZE` `Rgba8Unorm` texels — eight
/// bytes — so the upload cannot be tight and the second row starts 256 bytes in
/// with the space between them unread. [`PROBE_READBACK_SIZE`]'s figure again
/// and for its reason: this many `Rgba8Unorm` texels is exactly that alignment.
pub const PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS: u32 = PROBE_READBACK_SIZE;

/// The source texel the **top-left** quadrant of the target must come back as.
///
/// # Why these four colours, and not four arbitrary ones
///
/// The four are pairwise distinct as *multisets*, not merely as tuples: sort
/// each one's `r`, `g` and `b` and no two agree, and no colour's own three
/// channels agree either. So a path that swapped two channels on the way out
/// cannot turn any of the four into any other — including into itself, which is
/// what a same-colour-in-every-quadrant fixture could not have caught.
/// [`PROBE_FIRST_INSTANCE_CLEAR_BYTES`](crate::probe::PROBE_FIRST_INSTANCE_CLEAR_BYTES)'s reasoning, applied across four values
/// rather than two.
///
/// Their alphas are pairwise distinct too, and none of them is `255`: an alpha
/// channel dropped somewhere between the upload and the readback reads back as
/// opaque, and a fixture whose alphas were all `255` would call that a pass.
///
/// Every channel is a mid-tone — away from the `0` and `255` an untouched or
/// saturated one reads as. `the_four_texture_sample_colours_survive_a_channel_swap`
/// is what holds all of that to the constants.
pub const PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES: [u8; 4] = [43, 99, 214, 233];

/// The source texel the **top-right** quadrant of the target must come back as.
/// See [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`] for why the four differ the way
/// they do.
pub const PROBE_TEXTURE_SAMPLE_TOP_RIGHT_BYTES: [u8; 4] = [214, 62, 33, 191];

/// The source texel the **bottom-left** quadrant of the target must come back
/// as. See [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_TEXTURE_SAMPLE_BOTTOM_LEFT_BYTES: [u8; 4] = [88, 176, 71, 143];

/// The source texel the **bottom-right** quadrant of the target must come back
/// as. See [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_TEXTURE_SAMPLE_BOTTOM_RIGHT_BYTES: [u8; 4] = [131, 120, 245, 90];

/// The colour the pass clears its target to.
///
/// **The reading that means no fragment reached the target at all**, which the
/// four above cannot express between them: a quad that produced no fragments
/// leaves this, and a gate that only knew the four would report it as "the wrong
/// colour" rather than "nothing was drawn". Held to the same multiset rule as
/// the four, so it cannot be confused with any of them by a channel swap either.
pub const PROBE_TEXTURE_SAMPLE_CLEAR_BYTES: [u8; 4] = [150, 30, 105, 60];

/// The upload buffer's contents: the four source texels laid out the way
/// `copyBufferToTexture` reads them, with the padding
/// [`PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS`] requires between the two rows.
///
/// Built rather than written out, because all but sixteen of these bytes are
/// padding the copy never reads. The two texels of the top row sit at the start;
/// the two of the bottom row sit one padded row in. Two padded rows long, which
/// is `rowsPerImage` × `bytesPerRow` and so comfortably past the
/// `(rows - 1) × bytesPerRow + last row` a copy of this shape actually needs.
///
/// `the_texture_sample_upload_places_each_colour_in_its_own_texel` is what holds
/// the layout to the four constants.
pub const PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES: [u8; PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS as usize
    * 4
    * 2] = {
    let row = PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS as usize * 4;
    let mut bytes = [0u8; PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS as usize * 4 * 2];
    let mut channel = 0;
    while channel < 4 {
        bytes[channel] = PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES[channel];
        bytes[4 + channel] = PROBE_TEXTURE_SAMPLE_TOP_RIGHT_BYTES[channel];
        bytes[row + channel] = PROBE_TEXTURE_SAMPLE_BOTTOM_LEFT_BYTES[channel];
        bytes[row + 4 + channel] = PROBE_TEXTURE_SAMPLE_BOTTOM_RIGHT_BYTES[channel];
        channel += 1;
    }
    bytes
};

/// The queue the texture-sampling probe names in its command encoder.
/// `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_QUEUE: QueueHandle = probe_handle(16 << 32);

/// The command buffer the texture-sampling probe finishes its encoder into.
/// `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_COMMAND_BUFFER: CommandBufferHandle = probe_handle(16 << 32);

/// The in-flight readback the texture-sampling probe requests and polls.
/// `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_READBACK: ReadbackHandle = probe_handle(16 << 32);

/// The image the four colours are uploaded into and the shader samples.
/// `16 << 32`, index `0`.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE: ImageHandle = probe_handle(16 << 32);

/// The image the pass draws into and the copy reads back. `16 << 32`, index `1`.
pub const PROBE_TEXTURE_SAMPLE_TARGET_IMAGE: ImageHandle = probe_handle((16 << 32) | 1);

/// The source image's descriptor — [`ImageUsage::SAMPLED`] so a bind group can
/// name a view of it, and [`ImageUsage::TRANSFER_DST`] so the upload copy can
/// fill it. One mip level and one sample, which is what makes
/// [`PROBE_TEXTURE_SAMPLE_SAMPLER_DESC`]'s lod clamp and mip filter unable to
/// change what comes back.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE_DESC: ImageDesc<'static> = ImageDesc {
    label: Some("crcbl-webgpu texture-sample source image"),
    image_type: ImageType::D2,
    extent: Extent3d::d2(
        PROBE_TEXTURE_SAMPLE_SOURCE_SIZE,
        PROBE_TEXTURE_SAMPLE_SOURCE_SIZE,
    ),
    format: Format::Rgba8Unorm,
    mip_levels: 1,
    samples: 1,
    usage: ImageUsage::TRANSFER_DST.union(ImageUsage::SAMPLED),
};

/// The target's descriptor — the shape every readback probe here uses, at
/// [`PROBE_TEXTURE_SAMPLE_SIZE`].
pub const PROBE_TEXTURE_SAMPLE_TARGET_IMAGE_DESC: ImageDesc<'static> =
    probe_sampled_quad_target_image_desc("crcbl-webgpu texture-sample target image");

/// The view of the source the bind group binds. `16 << 32`, index `0`.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_VIEW: ImageViewHandle = probe_handle(16 << 32);

/// The view of the target the pass renders into. `16 << 32`, index `1`.
pub const PROBE_TEXTURE_SAMPLE_TARGET_VIEW: ImageViewHandle = probe_handle((16 << 32) | 1);

/// The source view's descriptor — the whole image, in the image's own format.
pub const PROBE_TEXTURE_SAMPLE_SOURCE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu texture-sample source view"),
    image: PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};

/// The target view's descriptor.
pub const PROBE_TEXTURE_SAMPLE_TARGET_VIEW_DESC: ImageViewDesc<'static> =
    probe_sampled_quad_target_view_desc(
        "crcbl-webgpu texture-sample target view",
        PROBE_TEXTURE_SAMPLE_TARGET_IMAGE,
    );

/// The buffer `write_buffer` fills with [`PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES`]
/// and the upload copy reads out of. `16 << 32`, index `0`.
pub const PROBE_TEXTURE_SAMPLE_UPLOAD_BUFFER: BufferHandle = probe_handle(16 << 32);

/// The upload buffer — [`BufferUsage::TRANSFER_DST`] so `queue.writeBuffer` can
/// fill it and [`BufferUsage::TRANSFER_SRC`] so the copy into the image can read
/// it. `DeviceLocal`, on [`probe_first_instance_args_buffer_desc`](crate::probe::probe_first_instance_args_buffer_desc)'s terms.
#[must_use]
pub const fn probe_texture_sample_upload_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu texture-sample upload buffer"),
        size: PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES.len() as u64,
        usage: BufferUsage::TRANSFER_SRC.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The buffer the target is copied into and read back from. `16 << 32`,
/// index `1`.
pub const PROBE_TEXTURE_SAMPLE_BUFFER: BufferHandle = probe_handle((16 << 32) | 1);

/// How many bytes the target occupies in the readback buffer, which is the whole
/// of it: one target, one block, unlike the two the depth-clamp and
/// first-instance probes each read back.
pub const PROBE_TEXTURE_SAMPLE_BLOCK_BYTES: u64 =
    (PROBE_TEXTURE_SAMPLE_SIZE as u64) * (PROBE_TEXTURE_SAMPLE_SIZE as u64) * 4;

/// The readback buffer's descriptor.
#[must_use]
pub const fn probe_texture_sample_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu texture-sample buffer"),
        size: PROBE_TEXTURE_SAMPLE_BLOCK_BYTES,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The sampler the bind group binds. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_SAMPLER: SamplerHandle = probe_handle(16 << 32);

/// The sampler the fragment shader samples through.
///
/// **[`FilterMode::Nearest`] on all three filters, and that is the whole point.**
/// Every texel of the target must come back as one of the four source texels
/// exactly; a linear filter would blend across the source's two-texel span and
/// hand back gradients no byte comparison could name. `PROBE_SAMPLER_DESC` is
/// linear for the opposite reason — it exists to be *refused or accepted* by a
/// browser and never sampled through.
///
/// **[`SamplerAddressMode::ClampToEdge`] on all three axes**, so a `u` or `v` a
/// hair outside `0..1` cannot wrap round to the opposite texel and turn a flipped
/// axis into a reading that still looks right.
///
/// **`compare` is `None`.** A comparison sampler is a `'comparison'` binding in
/// WebGPU and can only be bound to a `texture_depth_*`; this one is bound
/// alongside a float texture, which is the pairing
/// [`PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES`] declares.
///
/// `lod_max` is [`f32::MAX`], the seam's "no limit" sentinel and the value
/// `PROBE_SAMPLER_DESC` already puts in front of a real `createSampler`. The
/// source has one mip level, so no clamp here can change which one is read.
pub const PROBE_TEXTURE_SAMPLE_SAMPLER_DESC: SamplerDesc<'static> = SamplerDesc {
    label: Some("crcbl-webgpu texture-sample sampler"),
    mag_filter: FilterMode::Nearest,
    min_filter: FilterMode::Nearest,
    mip_filter: FilterMode::Nearest,
    address_mode: [
        SamplerAddressMode::ClampToEdge,
        SamplerAddressMode::ClampToEdge,
        SamplerAddressMode::ClampToEdge,
    ],
    lod_min: 0.0,
    lod_max: f32::MAX,
    anisotropy: 1.0,
    compare: None,
};

/// The bind-group layout handle the pipeline layout is built from. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(16 << 32);

/// The two slots [`PROBE_TEXTURE_SAMPLE_WGSL`] declares, in the order it
/// declares them.
///
/// **The first [`BindingKind::SampledImage`] and [`BindingKind::Sampler`]
/// anywhere that a shader actually reads through.** The pair in
/// [`PROBE_BIND_GROUP_LAYOUT_ENTRIES`](crate::probe::PROBE_BIND_GROUP_LAYOUT_ENTRIES) and the pair in
/// [`PROBE_GROUP_LAYOUT_ENTRIES`](crate::probe::PROBE_GROUP_LAYOUT_ENTRIES) are declared and built and never sampled from;
/// these two are named by `@group(0) @binding(0)` and `@binding(1)` in the
/// shader below.
///
/// Both are [`ShaderStages::FRAGMENT`], which is where `textureSample` is legal.
pub const PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 2] = [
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
];

/// The layout the sampling bind group conforms to.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu texture-sample layout"),
        entries: &PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES,
    };

/// The bind group the pass binds. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP: BindGroupHandle = probe_handle(16 << 32);

/// What the bind group binds: the source's view, then the sampler.
///
/// The two handles are the same eight bytes as each other and resolve in
/// different tables, which is [`PROBE_BIND_GROUP_ENTRIES`](crate::probe::PROBE_BIND_GROUP_ENTRIES)'s point — and here a
/// replayer that crossed them would not merely queue an error, it would hand the
/// shader the wrong object and the readback is where that shows.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP_ENTRIES: [BindGroupEntry; 2] = [
    BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::ImageView(PROBE_TEXTURE_SAMPLE_SOURCE_VIEW),
    },
    BindGroupEntry {
        binding: 1,
        array_index: 0,
        resource: BindingResource::Sampler(PROBE_TEXTURE_SAMPLE_SAMPLER),
    },
];

/// The bind group's descriptor.
pub const PROBE_TEXTURE_SAMPLE_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu texture-sample bind group"),
    layout: PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT,
    entries: &PROBE_TEXTURE_SAMPLE_BIND_GROUP_ENTRIES,
    variable_count: None,
};

/// The clear the pass loads with — [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] in the
/// colour slot, and a depth and stencil slot the pass has no attachment for.
#[must_use]
pub const fn probe_texture_sample_clear_value() -> ClearValue {
    ClearValue {
        color: [
            unorm8(PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[0]),
            unorm8(PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[1]),
            unorm8(PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[2]),
            unorm8(PROBE_TEXTURE_SAMPLE_CLEAR_BYTES[3]),
        ],
        depth: 0.0,
        stencil: 0,
    }
}

/// The colour attachment the sampling pass writes —
/// [`probe_sampled_quad_color_attachment`] on this probe's view.
#[must_use]
pub const fn probe_texture_sample_color_attachment() -> ColorAttachment {
    probe_sampled_quad_color_attachment(PROBE_TEXTURE_SAMPLE_TARGET_VIEW)
}

/// The buffer→image copy that puts the four colours into the source image.
///
/// `buffer_row_length` is [`PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS`] and not `0`:
/// the seam spells "tightly packed" as `0`, and a tight row here would be eight
/// bytes, which is the one thing WebGPU will not accept from a copy two rows
/// deep. `buffer_image_height` stays `0`, which is the copy's own height and
/// carries no alignment rule.
#[must_use]
pub const fn probe_texture_sample_upload_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_TEXTURE_SAMPLE_UPLOAD_BUFFER,
        buffer_offset: 0,
        buffer_row_length: PROBE_TEXTURE_SAMPLE_UPLOAD_ROW_TEXELS,
        buffer_image_height: 0,
        image: PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(
            PROBE_TEXTURE_SAMPLE_SOURCE_SIZE,
            PROBE_TEXTURE_SAMPLE_SOURCE_SIZE,
        ),
    }
}

/// The image→buffer copy that moves the target's texels into the readback
/// buffer — [`probe_sampled_quad_readback_copy`] on this probe's handles.
#[must_use]
pub const fn probe_texture_sample_readback_copy() -> BufferImageCopy {
    probe_sampled_quad_readback_copy(
        PROBE_TEXTURE_SAMPLE_BUFFER,
        PROBE_TEXTURE_SAMPLE_TARGET_IMAGE,
    )
}

/// A fullscreen quad that samples the whole source over the whole target.
///
/// **No vertex buffers**, [`PROBE_DRAW_WGSL`](crate::probe::PROBE_DRAW_WGSL)'s trick: `vsMain` positions from
/// `@builtin(vertex_index)` alone, out of a
/// [`PROBE_TEXTURE_SAMPLE_CORNERS`]-corner array covering clip space twice over
/// as two triangles.
///
/// **`textureSample` is the whole of the fixture**, and the first anywhere in
/// this crate. The vertex shader hands the fragment shader a `uv`, and what
/// comes out is whatever the sampler reads at it — a shader that returned a
/// literal would compile, run and paint one flat colour, which is the reading
/// group AJ calls a failure.
///
/// **The `uv` is derived from the clip-space corner, and its `y` is flipped.**
/// Clip space runs `y` up and texture space runs `v` down, so `y = +1` — the row
/// the readback hands back *first* — has to be `v = 0`, the source's top row.
/// That is what `0.5 - corner.y * 0.5` is; write `0.5 + corner.y * 0.5` and the
/// two rows of the source arrive swapped, which is the failure group AJ names as
/// a flipped V axis. `u` needs no flip: clip `x` and texture `u` both run right.
///
/// `the_texture_sample_wgsl_samples_the_bound_texture` and
/// `the_texture_sample_wgsl_flips_v_and_not_u` hold the string to both halves.
pub const PROBE_TEXTURE_SAMPLE_WGSL: &str = concat!(
    "struct Varyings { @builtin(position) position: vec4<f32>, ",
    "@location(0) uv: vec2<f32> }; ",
    "@group(0) @binding(0) var source: texture_2d<f32>; ",
    "@group(0) @binding(1) var source_sampler: sampler; ",
    "@vertex fn vsMain(@builtin(vertex_index) vertex: u32) -> Varyings { ",
    "var corners = array<vec2<f32>, 6>(",
    "vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0), ",
    "vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)); ",
    "let corner = corners[vertex]; ",
    "var varyings: Varyings; ",
    "varyings.position = vec4<f32>(corner.x, corner.y, 0.0, 1.0); ",
    "varyings.uv = vec2<f32>(0.5 + corner.x * 0.5, 0.5 - corner.y * 0.5); ",
    "return varyings; } ",
    "@fragment fn fsMain(varyings: Varyings) -> @location(0) vec4<f32> { ",
    "return textureSample(source, source_sampler, varyings.uv); }"
);

/// The shader module the texture-sampling probe's frame creates. WGSL only, on
/// [`PROBE_GRAPHICS_SHADER_MODULE_DESC`](crate::probe::PROBE_GRAPHICS_SHADER_MODULE_DESC)'s terms.
pub const PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC: ShaderModuleDesc<'static> = ShaderModuleDesc {
    label: Some("crcbl-webgpu texture-sample shader"),
    spirv: &[],
    wgsl: Some(PROBE_TEXTURE_SAMPLE_WGSL),
    msl: None,
    dxil: &[],
};

/// The shader-module handle the sampling pipeline names. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_SHADER_MODULE: ShaderModuleHandle = probe_handle(16 << 32);

/// The pipeline-layout handle the sampling pipeline is built against.
/// `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(16 << 32);

/// The one set the sampling pipeline layout names — the layout the texture and
/// the sampler are declared in. **Not empty**, unlike every other pipeline
/// layout in this module: this is the first probe whose shader binds anything at
/// all.
pub const PROBE_TEXTURE_SAMPLE_SET_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT];

/// The pipeline layout the texture-sampling probe's frame creates.
pub const PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> =
    PipelineLayoutDesc {
        label: Some("crcbl-webgpu texture-sample pipeline layout"),
        bind_group_layouts: &PROBE_TEXTURE_SAMPLE_SET_LAYOUTS,
        push_constants: None,
    };

/// The pipeline handle the pass binds. `16 << 32`.
pub const PROBE_TEXTURE_SAMPLE_PIPELINE: GraphicsPipelineHandle = probe_handle(16 << 32);

/// The one colour target [`probe_texture_sample_pipeline_desc`] writes.
///
/// **Unblended, and that is load-bearing here rather than incidental.** The
/// four source alphas are all below `255`; with a blend state on, each sampled
/// colour would be mixed with the clear underneath it and the readback would
/// carry neither. `ColorWrites::ALL` for the same reason — a mask that dropped
/// alpha would leave the clear's alpha in place and make the four colours'
/// alphas unobservable.
pub const PROBE_TEXTURE_SAMPLE_COLOR_TARGETS: [ColorTargetState; 1] = [ColorTargetState {
    format: Format::Rgba8Unorm,
    blend: None,
    write_mask: ColorWrites::ALL,
}];

/// The pipeline the sampling pass draws its quad through.
///
/// # The readings, and which part of the assertion rules each of them out
///
/// The pass clears the target to [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] and draws
/// a quad over all of it, sampling a two-by-two source whose four texels are
/// four different colours. Each quadrant of the readback must be, uniformly, the
/// source texel that lies in the same corner:
///
/// * **the four quadrants hold the four colours, each in its own corner** — the
///   only pass. A texture reached the fragment shader and the texel it delivered
///   was the right one.
/// * **all four quadrants hold one colour** — the shader returned a constant, or
///   the sampler read one texel for every `uv`. Caught by the four colours being
///   four *different* colours: no single value satisfies more than one quadrant.
/// * **top and bottom exchanged** — the V axis is flipped: the vertex shader's
///   `uv.y` runs the wrong way, or the upload's two rows were written in the
///   wrong order. Caught by the top pair differing from the bottom pair.
/// * **left and right exchanged** — the U axis is flipped. Caught by the left
///   pair differing from the right pair.
/// * **top-right and bottom-left exchanged, the other two unmoved** — `u` and
///   `v` are transposed. This is the reading a fixture with a symmetric source
///   could not see at all, and the *only* two quadrants that can see it are those
///   two: a transpose leaves the diagonal alone. It is why those two colours are
///   asserted separately rather than as "the four are all present".
/// * **a channel permutation of the right answer in every quadrant** — a swap on
///   the way out. Caught by [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`]'s multiset
///   rule, which no permutation of any of the four can satisfy.
/// * **the clear, in every quadrant** — the draw produced no fragments at all.
///   Caught by [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] being none of the four, and
///   named separately so the failure says "nothing was drawn" rather than "the
///   wrong colour".
/// * **a gradient rather than four flats** — the sampler filtered. Caught by the
///   quadrant tallies requiring *every* texel of a quadrant to match, not a
///   majority.
///
/// The rest is [`probe_sampled_quad_pipeline_desc`] — the shape
/// [`probe_first_instance_pipeline_desc`](crate::probe::probe_first_instance_pipeline_desc) settled on, and the state group AK
/// draws its own quad through, so the two probes differ in their source's format
/// and in nothing else.
#[must_use]
pub const fn probe_texture_sample_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    probe_sampled_quad_pipeline_desc(
        "crcbl-webgpu texture-sample pipeline",
        PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT,
        PROBE_TEXTURE_SAMPLE_SHADER_MODULE,
    )
}

/// The target a sampling probe draws into, at [`PROBE_TEXTURE_SAMPLE_SIZE`].
///
/// **Shared by the two sampling probes rather than written twice.** Groups AJ
/// and AK differ in the *source* they sample — one `Rgba8Unorm`, one
/// `Bc1RgbaUnorm` — and in nothing on the target side: both read back one block
/// of the same size and divide it into the same four quadrants, so a target that
/// differed between them would make the two quadrant walks two arithmetics
/// instead of one.
#[must_use]
pub const fn probe_sampled_quad_target_image_desc(label: &'static str) -> ImageDesc<'static> {
    ImageDesc {
        label: Some(label),
        image_type: ImageType::D2,
        extent: Extent3d::d2(PROBE_TEXTURE_SAMPLE_SIZE, PROBE_TEXTURE_SAMPLE_SIZE),
        format: Format::Rgba8Unorm,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT.union(ImageUsage::TRANSFER_SRC),
    }
}

/// The view of one of those targets the pass renders into — the whole image, in
/// the image's own format.
#[must_use]
pub const fn probe_sampled_quad_target_view_desc(
    label: &'static str,
    image: ImageHandle,
) -> ImageViewDesc<'static> {
    ImageViewDesc {
        label: Some(label),
        image,
        view_type: ImageViewType::D2,
        format: Format::Rgba8Unorm,
        range: ImageSubresourceRange::all(Format::Rgba8Unorm),
    }
}

/// The colour attachment a sampling pass writes — cleared to
/// [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`] and stored, so the copy afterwards reads
/// what the draw left.
///
/// The clear is shared for [`probe_sampled_quad_target_image_desc`]'s reason,
/// and it carries a claim each probe's own colours are held to: it is the
/// reading that means *no fragment reached the target at all*, so it must be
/// none of the colours that probe expects.
/// `the_four_texture_sample_colours_survive_a_channel_swap` and
/// `the_four_bc_sample_colours_are_told_apart_where_they_sit` are what hold it.
#[must_use]
pub const fn probe_sampled_quad_color_attachment(view: ImageViewHandle) -> ColorAttachment {
    ColorAttachment {
        view,
        resolve: None,
        load: LoadOp::Clear,
        store: StoreOp::Store,
        clear: probe_texture_sample_clear_value(),
    }
}

/// The image→buffer copy that moves a sampling probe's target into its readback
/// buffer. Tightly packed, because a row of [`PROBE_TEXTURE_SAMPLE_SIZE`]
/// `Rgba8Unorm` texels is already 256 bytes.
#[must_use]
pub const fn probe_sampled_quad_readback_copy(
    buffer: BufferHandle,
    image: ImageHandle,
) -> BufferImageCopy {
    BufferImageCopy {
        buffer,
        buffer_offset: 0,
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
        image_extent: Extent3d::d2(PROBE_TEXTURE_SAMPLE_SIZE, PROBE_TEXTURE_SAMPLE_SIZE),
    }
}

/// The pipeline a sampling probe draws its fullscreen quad through, built
/// against `layout` and running `module`.
///
/// **The whole of the rasteriser state is shared between the two sampling
/// probes**, and deliberately: what group AK varies against group AJ is the
/// source's *format*, so every other knob being the same value from the same
/// place is what makes the comparison mean anything. See
/// [`probe_texture_sample_pipeline_desc`] for which wrong reading each quadrant
/// of the readback rules out.
///
/// [`PrimitiveTopology::TriangleList`] with counter-clockwise winding and no
/// culling — so neither triangle's winding is a second reason it could
/// disappear — no depth-stencil state, and a single-sampled `Rgba8Unorm` target.
#[must_use]
pub const fn probe_sampled_quad_pipeline_desc(
    label: &'static str,
    layout: PipelineLayoutHandle,
    module: ShaderModuleHandle,
) -> GraphicsPipelineDesc<'static> {
    GraphicsPipelineDesc {
        label: Some(label),
        layout,
        vertex: ShaderEntry {
            module,
            entry_point: "vsMain",
        },
        fragment: Some(ShaderEntry {
            module,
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
        color_targets: &PROBE_TEXTURE_SAMPLE_COLOR_TARGETS,
    }
}

impl Probe {
    /// Encode the texture-sampling setup frame and register its readback.
    ///
    /// `false` on two counts, and neither of them is a feature:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed.
    ///
    /// **There is no third**, which is the difference between this probe and the
    /// two beside it. [`request_clamp`](Self::request_clamp) and
    /// [`request_first_instance`](Self::request_first_instance) each refuse on a
    /// device that withheld an optional feature; sampling a `rgba8unorm` texture
    /// is core WebGPU, so every device that opens at all can run this frame.
    pub(super) fn request_texture_sample(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(
                    PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE,
                    &PROBE_TEXTURE_SAMPLE_SOURCE_IMAGE_DESC,
                );
                stream.create_image_view(
                    PROBE_TEXTURE_SAMPLE_SOURCE_VIEW,
                    &PROBE_TEXTURE_SAMPLE_SOURCE_VIEW_DESC,
                );
                stream.create_image(
                    PROBE_TEXTURE_SAMPLE_TARGET_IMAGE,
                    &PROBE_TEXTURE_SAMPLE_TARGET_IMAGE_DESC,
                );
                stream.create_image_view(
                    PROBE_TEXTURE_SAMPLE_TARGET_VIEW,
                    &PROBE_TEXTURE_SAMPLE_TARGET_VIEW_DESC,
                );
                stream.create_buffer(
                    PROBE_TEXTURE_SAMPLE_UPLOAD_BUFFER,
                    &probe_texture_sample_upload_buffer_desc(),
                );
                stream.create_buffer(
                    PROBE_TEXTURE_SAMPLE_BUFFER,
                    &probe_texture_sample_buffer_desc(),
                );
                stream.create_sampler(
                    PROBE_TEXTURE_SAMPLE_SAMPLER,
                    &PROBE_TEXTURE_SAMPLE_SAMPLER_DESC,
                );
                // The layout before the group that names it, and both before the
                // pipeline layout built from the layout.
                stream.create_bind_group_layout(
                    PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT,
                    &PROBE_TEXTURE_SAMPLE_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(
                    PROBE_TEXTURE_SAMPLE_BIND_GROUP,
                    &PROBE_TEXTURE_SAMPLE_BIND_GROUP_DESC,
                );
                stream.create_shader_module(
                    PROBE_TEXTURE_SAMPLE_SHADER_MODULE,
                    &PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT,
                    &PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_TEXTURE_SAMPLE_PIPELINE,
                    &probe_texture_sample_pipeline_desc(),
                );
                stream.write_buffer(
                    PROBE_TEXTURE_SAMPLE_UPLOAD_BUFFER,
                    0,
                    &PROBE_TEXTURE_SAMPLE_UPLOAD_BYTES,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu texture-sample encoder"),
                    queue: PROBE_TEXTURE_SAMPLE_QUEUE,
                });
                // The four colours reach the source image here, before the pass
                // that samples it. WebGPU tracks the hazard itself, which is why
                // no barrier sits between the two.
                stream.copy_buffer_to_image(&probe_texture_sample_upload_copy());
                let target = [probe_texture_sample_color_attachment()];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu texture-sample pass"),
                    color_attachments: &target,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(
                        PROBE_TEXTURE_SAMPLE_SIZE,
                        PROBE_TEXTURE_SAMPLE_SIZE,
                    ),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_TEXTURE_SAMPLE_PIPELINE);
                stream.bind_group(
                    0,
                    PROBE_TEXTURE_SAMPLE_BIND_GROUP,
                    &[],
                    PROBE_TEXTURE_SAMPLE_PIPELINE_LAYOUT,
                );
                stream.draw(0..PROBE_TEXTURE_SAMPLE_CORNERS, 0..1);
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_texture_sample_readback_copy());
                stream.finish(PROBE_TEXTURE_SAMPLE_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_TEXTURE_SAMPLE_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_TEXTURE_SAMPLE_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu texture-sample readback"),
                        buffer: PROBE_TEXTURE_SAMPLE_BUFFER,
                        offset: 0,
                        size: probe_texture_sample_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.texture_sample = ReadbackState::Requested;
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// texture-sampling readback and register its wait, unless it is already
    /// waiting or ready — [`poll_first_instance`](Self::poll_first_instance)'s
    /// protocol on the texture-sampling handle.
    pub(super) fn poll_texture_sample(&mut self) -> bool {
        if !self.texture_sample.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_TEXTURE_SAMPLE_READBACK))
        else {
            return false;
        };
        self.texture_sample = ReadbackState::Waiting { sequence };
        true
    }

    /// Drain, absorb, and report where the texture-sampling readback has got to.
    pub(super) fn texture_sample_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.texture_sample = ReadbackState::Undecodable {
                reason: error.to_string(),
            };
            return TEXTURE_SAMPLE_UNDECODABLE;
        }
        match &self.texture_sample {
            ReadbackState::Unasked => TEXTURE_SAMPLE_UNASKED,
            ReadbackState::Requested => TEXTURE_SAMPLE_REQUESTED,
            ReadbackState::Waiting { .. } => TEXTURE_SAMPLE_WAITING,
            ReadbackState::Pending => TEXTURE_SAMPLE_PENDING,
            ReadbackState::Ready { .. } => TEXTURE_SAMPLE_READY,
            ReadbackState::Failed { .. } => TEXTURE_SAMPLE_FAILED,
            ReadbackState::Undecodable { .. } => TEXTURE_SAMPLE_UNDECODABLE,
        }
    }

    /// The bytes the texture-sampling readback came back with, or an empty slice
    /// if it has not.
    pub(super) fn texture_sample_bytes(&self) -> &[u8] {
        self.texture_sample.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Encode the texture-sampling setup frame — a two-by-two source image
    /// uploaded with four different texels, a nearest sampler, a bind group
    /// holding the source's view and that sampler, one pipeline, a pass that
    /// draws a fullscreen quad sampling the source, the copy and the readback
    /// request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// probe is re-entered, or another channel is installed.
    ///
    /// **No `_supported` flag beside it**, unlike the depth-clamp and
    /// first-instance probes: sampling is core WebGPU, so there is nothing a
    /// device can withhold and no absent branch for this export to explain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_texture_sample()),
            Err(_) => 0,
        })
    }

    /// Poll the texture-sampling readback once. `1` when a poll is on the
    /// stream, `0` when there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_texture_sample()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `TEXTURE_SAMPLE_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.texture_sample_state(),
            Err(_) => super::TEXTURE_SAMPLE_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_texture_sample_state`] starts — the browser's
    /// words under [`TEXTURE_SAMPLE_FAILED`](super::TEXTURE_SAMPLE_FAILED), the
    /// decode error under
    /// [`TEXTURE_SAMPLE_UNDECODABLE`](super::TEXTURE_SAMPLE_UNDECODABLE), and
    /// empty otherwise. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.texture_sample.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.texture_sample.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the sampled target's texels start, once
    /// [`__crcbl_web_gpu_probe_texture_sample_state`] answers
    /// [`super::TEXTURE_SAMPLE_READY`]. Null while it has not; the pointer is
    /// stable until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.texture_sample_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_texture_sample_bytes_ptr`] points
    /// at — the texture-sampling readback's length, or `0` if it has not
    /// answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_texture_sample_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.texture_sample_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
