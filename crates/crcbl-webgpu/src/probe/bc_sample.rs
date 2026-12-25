//! BC1 texture-sampling readback probe: state codes, fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutHandle,
    BindingResource, BufferDesc, BufferHandle, BufferImageCopy, BufferUsage, CommandBufferHandle,
    CommandEncoderDesc, Extent3d, Features, Format, GraphicsPipelineDesc, GraphicsPipelineHandle,
    ImageAspect, ImageDesc, ImageHandle, ImageSubresourceLayers, ImageSubresourceRange, ImageType,
    ImageUsage, ImageViewDesc, ImageViewHandle, ImageViewType, MemoryLocation, Offset3d,
    PipelineLayoutDesc, PipelineLayoutHandle, QueueHandle, ReadbackDesc, ReadbackHandle, Rect2d,
    RenderPassDesc, SamplerHandle, ShaderModuleHandle, SubmitInfo,
};

use super::{
    GatedReadbackState, PROBE_TEXTURE_SAMPLE_BLOCK_BYTES, PROBE_TEXTURE_SAMPLE_CORNERS,
    PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES, PROBE_TEXTURE_SAMPLE_SAMPLER_DESC,
    PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC, PROBE_TEXTURE_SAMPLE_SIZE, Probe, ReadbackState,
    probe_handle, probe_sampled_quad_color_attachment, probe_sampled_quad_pipeline_desc,
    probe_sampled_quad_readback_copy, probe_sampled_quad_target_image_desc,
    probe_sampled_quad_target_view_desc,
};

/// Nothing has been asked, or there is no channel to ask through.
pub const BC_SAMPLE_UNASKED: u32 = 0;
/// The setup frame — a [`PROBE_BC_SAMPLE_SOURCE_SIZE`]-square
/// [`Format::Bc1RgbaUnorm`] source and a
/// [`PROBE_TEXTURE_SAMPLE_SIZE`] target, the upload buffer filled with
/// [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] and copied into the source, the sampler
/// group AJ samples through, a bind group holding the source's view and that
/// sampler, one pipeline, a pass that clears to
/// [`PROBE_TEXTURE_SAMPLE_CLEAR_BYTES`](crate::probe::PROBE_TEXTURE_SAMPLE_CLEAR_BYTES) and draws a quad sampling the source,
/// the copy out, the submit and the request — is on the stream, and no poll has
/// been issued.
pub const BC_SAMPLE_REQUESTED: u32 = 1;
/// A [`poll_readback`](crate::StreamWriter::poll_readback) is out and its reply
/// has not arrived.
pub const BC_SAMPLE_WAITING: u32 = 2;
/// The last poll was answered [`Pending`](crcbl_hal::ReadbackState::Pending):
/// the map has not resolved yet, so the next frame polls again.
pub const BC_SAMPLE_PENDING: u32 = 3;
/// The bytes are in. [`shim::__crcbl_web_gpu_probe_bc_sample_bytes_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_bc_sample_bytes_len`] carry them — one block of
/// `Rgba8Unorm` texels, and the GPU decoded the compressed source exactly when
/// each quadrant of it is the `color0` of the BC1 block in the same corner.
pub const BC_SAMPLE_READY: u32 = 4;
/// The committed reply buffer would not decode, or answered a command nobody
/// asked; the reason is the [`DecodeError`](crate::DecodeError).
/// [`TEXTURE_SAMPLE_UNDECODABLE`](crate::probe::TEXTURE_SAMPLE_UNDECODABLE)'s twin.
pub const BC_SAMPLE_UNDECODABLE: u32 = 5;
/// The **device** opened without
/// [`Features::TEXTURE_COMPRESSION_BC`](crcbl_hal::Features::TEXTURE_COMPRESSION_BC),
/// so nothing was encoded: WebGPU refuses a `bc1-rgba-unorm` texture on such a
/// device outright, and a frame that quietly uploaded the same colours through
/// an *uncompressed* source instead would read back four correct quadrants and
/// prove only what group AJ already proves.
/// [`FIRST_INSTANCE_UNSUPPORTED`](crate::probe::FIRST_INSTANCE_UNSUPPORTED)'s shape, and
/// [`shim::__crcbl_web_gpu_probe_bc_sample_supported`] is what the device
/// reported.
///
/// **This is the arm CI's Linux runner takes**, so it is the one that must not
/// read as covered on its own: the browser gate holds it to the browser's own
/// refusal of a BC1 texture rather than to nothing at all.
pub const BC_SAMPLE_UNSUPPORTED: u32 = 6;
/// The browser refused the BC readback and said why: a
/// [`Reply::ReadbackFailed`](crate::reply::Reply::ReadbackFailed) named this probe's poll. The reason is the
/// browser's own words, carried by
/// [`shim::__crcbl_web_gpu_probe_bc_sample_reason_ptr`] and
/// [`shim::__crcbl_web_gpu_probe_bc_sample_reason_len`].
///
/// **A settled code, not a step**, [`CLAMP_FAILED`](crate::probe::CLAMP_FAILED)'s reasoning: a readback is
/// answered exactly once, so nothing further is coming.
pub const BC_SAMPLE_FAILED: u32 = 7;

// ---------------------------------------------------------------------------
// Group AK — a BC1 block is decoded by the GPU
// ---------------------------------------------------------------------------
//
// **THE GATE THAT SHOWS A COMPRESSED TEXTURE BEING DECODED.** This crate reports
// `Features::TEXTURE_COMPRESSION_BC` to callers off the browser's
// `texture-compression-bc`, `crcbl_hal::Format` spells nine BC formats and
// `web/engine/gpu-replay.js` maps every one of them — and until this group the
// whole of that was answered by `web/tools/gpu-replay.mjs` under node, against a
// stub device that records the descriptor it is handed. **A recorded descriptor
// is not a decoded block**: the feature gate, the block-pitch conversion and the
// bytes themselves had never met a browser.
//
// WHAT IT DOES: group AJ's frame with the source swapped for a compressed one.
// The source is [`PROBE_BC_SAMPLE_SOURCE_SIZE`] texels square, which is two BC1
// blocks each way, and every block is encoded so that *every texel of it is that
// block's `color0`* — see [`probe_bc_sample_block`] for why that is the only
// reading a fixture may assert on. The same nearest sampler, the same fullscreen
// quad and the same shader as group AJ, so the four quadrants of the readback
// are the four blocks' colours.
//
// **THE OBSERVABLE IS THE SAME AS GROUP AJ'S, FROM DATA NO CPU HERE DECODED.**
// Nothing in this repository decompresses BC1: the bytes are laid out by
// [`probe_bc_sample_block`], handed to WebGPU, and what comes back is whatever
// the GPU's own decoder produced. So the quadrants are a claim about the
// hardware and the wire together — that the block reached the texture at the
// right pitch, and that its endpoint decoded to the colour that endpoint spells.
//
// **THE FEATURE GATES IT, AND BOTH BRANCHES ARE REAL.** Group AJ has no absent
// branch because sampling is core WebGPU; this one has, and SwiftShader is the
// browser that takes it — so it is the arm CI's Linux job runs. The page holds
// it to the browser's own refusal of a `bc1-rgba-unorm` texture rather than to
// nothing, which is what keeps "not supported here" from arriving as "passed".

/// Texels a BC1 block covers, each way —
/// [`Format::block_extent`](crcbl_hal::Format::block_extent) asked of the format
/// this probe uses, rather than the number restated.
pub const PROBE_BC_SAMPLE_BLOCK_TEXELS: u32 = Format::Bc1RgbaUnorm.block_extent().0;

/// Bytes one BC1 block occupies —
/// [`Format::block_size`](crcbl_hal::Format::block_size), for
/// [`PROBE_BC_SAMPLE_BLOCK_TEXELS`]'s reason.
pub const PROBE_BC_SAMPLE_BLOCK_SIZE: u32 = Format::Bc1RgbaUnorm.block_size();

/// Texels across and down the **source** image — the compressed one.
///
/// Two blocks each way, which is group AJ's two-by-two source with each of its
/// texels grown into a block. It is the smallest compressed image with a
/// quadrant to put each colour in, and the smallest whose copy is more than one
/// block row deep — which is what makes [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`]
/// have to exist at all.
pub const PROBE_BC_SAMPLE_SOURCE_SIZE: u32 = PROBE_BC_SAMPLE_BLOCK_TEXELS * 2;

/// WebGPU's alignment for a `copyBufferToTexture` whose copy is more than one
/// row deep: a fixed number in the specification rather than a limit anything
/// reports, and one the seam has no padding field to satisfy any other way.
const BYTES_PER_ROW_ALIGNMENT: u32 = 256;

/// Blocks that fit in one [`BYTES_PER_ROW_ALIGNMENT`]-byte row.
///
/// Its own constant so [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`] fits on one line,
/// which is not cosmetic: `js_mirror`'s parse reads a `pub const … : u32 = `
/// and its value off a single line, so a declaration rustfmt wraps is one that
/// guard cannot see — and it says so rather than skipping it.
const BC_ROW_BLOCKS: u32 = BYTES_PER_ROW_ALIGNMENT / PROBE_BC_SAMPLE_BLOCK_SIZE;

/// The **padded** row pitch of [`PROBE_BC_SAMPLE_UPLOAD_BYTES`], in texels.
///
/// # The arithmetic, because a block-compressed pitch has two conversions in it
///
/// WebGPU's `bytesPerRow` counts bytes between **block rows** and must be a
/// multiple of `BYTES_PER_ROW_ALIGNMENT` on a copy this deep. The seam — like
/// Vulkan — states `buffer_row_length` in **texels**, and
/// `web/engine/gpu-replay.js`'s `BLOCK_FOOTPRINT` is what carries it across:
/// texels ÷ block width × block bytes. So the texel figure that lands on the
/// alignment is `BYTES_PER_ROW_ALIGNMENT ÷ PROBE_BC_SAMPLE_BLOCK_SIZE ×
/// PROBE_BC_SAMPLE_BLOCK_TEXELS`, and the row it names is far wider than the
/// image — the rest is padding the copy never reads.
///
/// A tight row here would be two blocks, which is the one thing WebGPU will not
/// accept from a copy two block rows deep. `0` — the seam's "tightly packed" —
/// would produce exactly that, which is why this copy names its pitch and group
/// AJ's readback copy does not.
///
/// `the_bc_sample_upload_row_is_a_legal_bytes_per_row` is what holds all of that
/// to the number.
pub const PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS: u32 = BC_ROW_BLOCKS * PROBE_BC_SAMPLE_BLOCK_TEXELS;

/// Bytes one padded block row of [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] occupies —
/// [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`] put through the conversion its own
/// documentation describes, which is [`BYTES_PER_ROW_ALIGNMENT`] by
/// construction.
const BC_SAMPLE_UPLOAD_ROW_BYTES: usize = PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS as usize
    / PROBE_BC_SAMPLE_BLOCK_TEXELS as usize
    * PROBE_BC_SAMPLE_BLOCK_SIZE as usize;

/// The `color1` every block of [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] carries.
///
/// **Zero, and nothing ever reads it.** A BC1 block is in four-colour *opaque*
/// mode exactly when `color0 > color1` compared as unsigned 16-bit, and in
/// three-colour-plus-transparent mode otherwise; zero is the smallest value a
/// `u16` has, so every `color0` this probe uses is strictly greater than it and
/// every block is opaque. Every index in every block is `0`, so the palette
/// entry this names is never selected — it is chosen to settle the *mode*, not
/// to be seen.
///
/// **Its distance from `color0` would matter if the endpoints were mid-tones,
/// and it is why they are not.** D3D's error bound grows with
/// `|endpoint_0 - endpoint_1|`, so a black `color1` is the worst case for a
/// mid-tone fixture; [`PROBE_BC_SAMPLE_TOP_LEFT_565`] explains why this one is
/// exempt from that bound entirely rather than merely inside it.
pub const PROBE_BC_SAMPLE_COLOR1: u16 = 0;

/// The `color0` of the block the **top-left** quadrant of the target samples,
/// in RGB565 — opaque red.
///
/// # Why these four colours, and not four prettier mid-tones
///
/// **Every channel of every one of them is either fully off or fully on**, so
/// the four are corners of the RGB cube rather than the mid-tones group AJ
/// chose. That looks like a worse fixture and is the only defensible one, for a
/// reason that took two specifications to establish and must not be undone by a
/// later reader reaching for nicer colours:
///
/// * **There is no single decoded value for a mid-tone BC1 endpoint.** The
///   Khronos Data Format Specification 1.3 §18.1 — the text Vulkan and WebGPU
///   inherit, and WebGPU defers to it so completely that it never defines the
///   decode itself — gives `R = color^15..11 / 31`, `G = color^10..5 / 63`,
///   `B = color^4..0 / 31`, an exact rational. Direct3D 11.3's functional
///   specification §19.5.3 gives bit replication (`UNORMPromote`, MSB
///   extension) instead. The two disagree by one UNORM8 step at 5-bit values
///   `3, 7, 24, 28` and 6-bit values `11..=15, 48..=52`, and §19.5.2 licenses
///   *both*: an implementation "may optionally promote **or** do
///   round-to-nearest division".
/// * **The endpoints are not privileged.** §19.5.2's tolerance —
///   `absolute_error + 0.03 × MAX(|endpoint_0 - endpoint_1|, …)` — is stated
///   "for all channels of all texels", with no carve-out for the two palette
///   entries that are the endpoints. Only BC6H and BC7 are required to be bit
///   accurate. So "assert on the endpoint texels and avoid the interpolants" is
///   *not* on its own enough to make an exact comparison legal.
/// * **What is exact is named, and it is the only thing that is.** §19.5.2 ends
///   "Values that the reference decodes to 0.0, 1.0 or -1.0 must always be
///   exact." A channel of `0` or of full scale decodes to exactly `0.0` or
///   `1.0`, which is also the only place the Khronos rational and bit
///   replication agree — `0/31 = 0/255` and `31/31 = 255/255`. One guarantee
///   from the specification, not two implementations that happen to concur.
///
/// So the assertion these support is exact **because the specification says so**
/// rather than because the hardware here obliges, and
/// `the_four_bc_sample_colours_are_exact_on_every_decoder` is what holds them to
/// it — by doing both expansions independently and requiring them to agree.
///
/// # What that costs, and what replaces it
///
/// Cube corners cannot satisfy [`PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES`](crate::probe::PROBE_TEXTURE_SAMPLE_TOP_LEFT_BYTES)'s
/// multiset rule: red has two channels alike, so a swap of those two leaves it
/// unchanged. The discrimination is recovered **positionally** instead — no
/// channel permutation carries this ordered four onto itself, and a channel
/// stuck at either rail changes at least one quadrant — which
/// `the_four_bc_sample_colours_are_told_apart_where_they_sit` holds and which is
/// what the quadrant-by-quadrant comparison actually needs.
///
/// **The alpha rule cannot be recovered at all, and this is where that is
/// said.** A four-colour BC1 block is opaque: every texel decodes with alpha
/// `1.0`, so these four cannot carry four distinct alphas and **an alpha dropped
/// between the source and the readback is invisible to this group**. Group AJ is
/// where that failure is caught, on a source whose alphas can differ. Nothing
/// here should be read as checking it. The clear keeps an alpha below full so
/// that "nothing was drawn" is still its own reading.
pub const PROBE_BC_SAMPLE_TOP_LEFT_565: u16 = 0xF800;

/// The `color0` of the **top-right** quadrant's block — opaque green. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_565`] for why the four are cube corners.
pub const PROBE_BC_SAMPLE_TOP_RIGHT_565: u16 = 0x07E0;

/// The `color0` of the **bottom-left** quadrant's block — opaque blue. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_565`].
pub const PROBE_BC_SAMPLE_BOTTOM_LEFT_565: u16 = 0x001F;

/// The `color0` of the **bottom-right** quadrant's block — opaque yellow, the
/// one of the four that lights two channels at once. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_565`].
pub const PROBE_BC_SAMPLE_BOTTOM_RIGHT_565: u16 = 0xFFE0;

/// The texel the **top-left** quadrant of the target must come back as:
/// [`PROBE_BC_SAMPLE_TOP_LEFT_565`] decoded, opaque.
///
/// Written out rather than computed here **because the thing under test is a
/// decoder's expansion of that endpoint**, and a constant derived by this
/// crate's own arithmetic would agree with this crate's own arithmetic whatever
/// either of them said. The test named on [`PROBE_BC_SAMPLE_TOP_LEFT_565`] does
/// both specifications' expansions independently and holds all three together.
pub const PROBE_BC_SAMPLE_TOP_LEFT_BYTES: [u8; 4] = [255, 0, 0, 255];

/// The texel the **top-right** quadrant must come back as. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_BC_SAMPLE_TOP_RIGHT_BYTES: [u8; 4] = [0, 255, 0, 255];

/// The texel the **bottom-left** quadrant must come back as. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_BC_SAMPLE_BOTTOM_LEFT_BYTES: [u8; 4] = [0, 0, 255, 255];

/// The texel the **bottom-right** quadrant must come back as. See
/// [`PROBE_BC_SAMPLE_TOP_LEFT_BYTES`].
pub const PROBE_BC_SAMPLE_BOTTOM_RIGHT_BYTES: [u8; 4] = [255, 255, 0, 255];

/// One BC1 block whose every texel is `color0`.
///
/// # The block, transcribed from the format's own definition
///
/// The Khronos Data Format Specification 1.3 §18.1 lays a `bc1-rgba-unorm`
/// block out as [`PROBE_BC_SAMPLE_BLOCK_SIZE`] bytes covering
/// [`PROBE_BC_SAMPLE_BLOCK_TEXELS`] texels each way, "in order of increasing
/// address":
///
/// * bytes 0–1 are `color0`, a `u16` **little-endian** in RGB565 — the
///   specification spells it `color_0 = c0_lo + c0_hi × 256`;
/// * bytes 2–3 are `color1`, likewise — [`PROBE_BC_SAMPLE_COLOR1`] here;
/// * bytes 4–7 are sixteen two-bit indices, `code(x, y) = bits[2 × (4y + x) + 1
///   … 2 × (4y + x) + 0]`, where `bits[0]` is the least significant bit — so the
///   indices run row-major with texel `(0, 0)` in the **low** two bits of byte
///   4.
///
/// **Every index is zero**, so every texel selects palette entry 0, which is
/// `color0` decoded. That, plus [`PROBE_BC_SAMPLE_TOP_LEFT_565`]'s choice of
/// endpoints, is what makes the readback comparable byte for byte: the two
/// interpolated entries a four-colour block also carries are not exact under
/// either specification, so a fixture that used one would be asserting on a
/// value nothing pins and would fail on a conforming GPU.
///
/// `the_bc_sample_blocks_select_only_their_endpoint` is what holds the bytes to
/// that.
#[must_use]
pub const fn probe_bc_sample_block(color0: u16) -> [u8; PROBE_BC_SAMPLE_BLOCK_SIZE as usize] {
    let [color0_lo, color0_hi] = color0.to_le_bytes();
    let [color1_lo, color1_hi] = PROBE_BC_SAMPLE_COLOR1.to_le_bytes();
    [color0_lo, color0_hi, color1_lo, color1_hi, 0, 0, 0, 0]
}

/// The upload buffer's contents: the four blocks laid out the way
/// `copyBufferToTexture` reads them, with the padding
/// [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`] requires between the two block rows.
///
/// Built rather than written out, because almost all of these bytes are padding
/// the copy never reads. The two blocks of the top block row sit at the start;
/// the two of the bottom row sit one padded row in. Two padded rows long, which
/// is `rowsPerImage × bytesPerRow` and so comfortably past the
/// `(rows - 1) × bytesPerRow + last row` a copy of this shape actually needs.
///
/// `the_bc_sample_upload_places_each_block_in_its_own_quadrant` is what holds
/// the layout to the four endpoints.
pub const PROBE_BC_SAMPLE_UPLOAD_BYTES: [u8; BC_SAMPLE_UPLOAD_ROW_BYTES * 2] = {
    let mut bytes = [0u8; BC_SAMPLE_UPLOAD_ROW_BYTES * 2];
    let stride = PROBE_BC_SAMPLE_BLOCK_SIZE as usize;
    let blocks = [
        (0, probe_bc_sample_block(PROBE_BC_SAMPLE_TOP_LEFT_565)),
        (stride, probe_bc_sample_block(PROBE_BC_SAMPLE_TOP_RIGHT_565)),
        (
            BC_SAMPLE_UPLOAD_ROW_BYTES,
            probe_bc_sample_block(PROBE_BC_SAMPLE_BOTTOM_LEFT_565),
        ),
        (
            BC_SAMPLE_UPLOAD_ROW_BYTES + stride,
            probe_bc_sample_block(PROBE_BC_SAMPLE_BOTTOM_RIGHT_565),
        ),
    ];
    let mut at = 0;
    while at < blocks.len() {
        let (offset, encoded) = blocks[at];
        let mut byte = 0;
        while byte < encoded.len() {
            bytes[offset + byte] = encoded[byte];
            byte += 1;
        }
        at += 1;
    }
    bytes
};

/// The queue the BC probe names in its command encoder. `17 << 32`.
pub const PROBE_BC_SAMPLE_QUEUE: QueueHandle = probe_handle(17 << 32);

/// The command buffer the BC probe finishes its encoder into. `17 << 32`.
pub const PROBE_BC_SAMPLE_COMMAND_BUFFER: CommandBufferHandle = probe_handle(17 << 32);

/// The in-flight readback the BC probe requests and polls. `17 << 32`.
pub const PROBE_BC_SAMPLE_READBACK: ReadbackHandle = probe_handle(17 << 32);

/// The compressed image the blocks are uploaded into and the shader samples.
/// `17 << 32`, index `0`.
pub const PROBE_BC_SAMPLE_SOURCE_IMAGE: ImageHandle = probe_handle(17 << 32);

/// The image the pass draws into and the copy reads back. `17 << 32`, index `1`.
pub const PROBE_BC_SAMPLE_TARGET_IMAGE: ImageHandle = probe_handle((17 << 32) | 1);

/// The source image's descriptor — [`Format::Bc1RgbaUnorm`], with
/// [`ImageUsage::SAMPLED`] so a bind group can name a view of it and
/// [`ImageUsage::TRANSFER_DST`] so the upload copy can fill it.
///
/// **No [`ImageUsage::COLOR_ATTACHMENT`], and that is not an omission**: a
/// compressed format is one nothing renders to, and asking for it would be
/// refused by the browser for a reason that has nothing to do with this probe.
///
/// One mip level, which is also what keeps the extent legal: WebGPU refuses to
/// *create* a compressed texture whose size is not a whole number of blocks, and
/// halving [`PROBE_BC_SAMPLE_SOURCE_SIZE`] would reach one that is not.
pub const PROBE_BC_SAMPLE_SOURCE_IMAGE_DESC: ImageDesc<'static> = ImageDesc {
    label: Some("crcbl-webgpu bc-sample source image"),
    image_type: ImageType::D2,
    extent: Extent3d::d2(PROBE_BC_SAMPLE_SOURCE_SIZE, PROBE_BC_SAMPLE_SOURCE_SIZE),
    format: Format::Bc1RgbaUnorm,
    mip_levels: 1,
    samples: 1,
    usage: ImageUsage::TRANSFER_DST.union(ImageUsage::SAMPLED),
};

/// The target's descriptor — group AJ's target, from the same place.
pub const PROBE_BC_SAMPLE_TARGET_IMAGE_DESC: ImageDesc<'static> =
    probe_sampled_quad_target_image_desc("crcbl-webgpu bc-sample target image");

/// The view of the compressed source the bind group binds. `17 << 32`, index
/// `0`.
pub const PROBE_BC_SAMPLE_SOURCE_VIEW: ImageViewHandle = probe_handle(17 << 32);

/// The view of the target the pass renders into. `17 << 32`, index `1`.
pub const PROBE_BC_SAMPLE_TARGET_VIEW: ImageViewHandle = probe_handle((17 << 32) | 1);

/// The source view's descriptor — the whole image, in the image's own
/// compressed format. A view that reinterpreted it as an uncompressed one would
/// be refused, and WGSL samples it as a `texture_2d<f32>` either way.
pub const PROBE_BC_SAMPLE_SOURCE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu bc-sample source view"),
    image: PROBE_BC_SAMPLE_SOURCE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Bc1RgbaUnorm,
    range: ImageSubresourceRange::all(Format::Bc1RgbaUnorm),
};

/// The target view's descriptor.
pub const PROBE_BC_SAMPLE_TARGET_VIEW_DESC: ImageViewDesc<'static> =
    probe_sampled_quad_target_view_desc(
        "crcbl-webgpu bc-sample target view",
        PROBE_BC_SAMPLE_TARGET_IMAGE,
    );

/// The buffer `write_buffer` fills with [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] and the
/// upload copy reads out of. `17 << 32`, index `0`.
pub const PROBE_BC_SAMPLE_UPLOAD_BUFFER: BufferHandle = probe_handle(17 << 32);

/// The upload buffer — [`probe_texture_sample_upload_buffer_desc`](crate::probe::probe_texture_sample_upload_buffer_desc)'s shape, at
/// this probe's own size.
#[must_use]
pub const fn probe_bc_sample_upload_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu bc-sample upload buffer"),
        size: PROBE_BC_SAMPLE_UPLOAD_BYTES.len() as u64,
        usage: BufferUsage::TRANSFER_SRC.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}

/// The buffer the target is copied into and read back from. `17 << 32`, index
/// `1`.
pub const PROBE_BC_SAMPLE_BUFFER: BufferHandle = probe_handle((17 << 32) | 1);

/// The readback buffer's descriptor — one block of
/// [`PROBE_TEXTURE_SAMPLE_BLOCK_BYTES`], because the target it reads is group
/// AJ's target.
#[must_use]
pub const fn probe_bc_sample_buffer_desc() -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu bc-sample buffer"),
        size: PROBE_TEXTURE_SAMPLE_BLOCK_BYTES,
        usage: BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::HostReadback,
    }
}

/// The sampler the bind group binds. `17 << 32`.
///
/// Its descriptor is [`PROBE_TEXTURE_SAMPLE_SAMPLER_DESC`] — the same nearest,
/// clamped, non-comparison sampler group AJ samples through, and for exactly
/// that documentation's reasons. A linear filter here would blend across the
/// block boundary and hand back gradients no byte comparison could name.
pub const PROBE_BC_SAMPLE_SAMPLER: SamplerHandle = probe_handle(17 << 32);

/// The bind-group layout handle the pipeline layout is built from. `17 << 32`.
pub const PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(17 << 32);

/// The layout the BC bind group conforms to —
/// [`PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES`], because the shader is group AJ's
/// shader and declares the same two slots.
///
/// [`SampleType::Float`](crcbl_hal::SampleType::Float) is right for a BC1 view: a compressed colour format is
/// filterable float on this seam and in WebGPU alike, so nothing about the
/// binding changes when the source does.
pub const PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> =
    BindGroupLayoutDesc {
        label: Some("crcbl-webgpu bc-sample layout"),
        entries: &PROBE_TEXTURE_SAMPLE_LAYOUT_ENTRIES,
    };

/// The bind group the pass binds. `17 << 32`.
pub const PROBE_BC_SAMPLE_BIND_GROUP: BindGroupHandle = probe_handle(17 << 32);

/// What the bind group binds: the compressed source's view, then the sampler.
pub const PROBE_BC_SAMPLE_BIND_GROUP_ENTRIES: [BindGroupEntry; 2] = [
    BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::ImageView(PROBE_BC_SAMPLE_SOURCE_VIEW),
    },
    BindGroupEntry {
        binding: 1,
        array_index: 0,
        resource: BindingResource::Sampler(PROBE_BC_SAMPLE_SAMPLER),
    },
];

/// The bind group's descriptor.
pub const PROBE_BC_SAMPLE_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu bc-sample bind group"),
    layout: PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT,
    entries: &PROBE_BC_SAMPLE_BIND_GROUP_ENTRIES,
    variable_count: None,
};

/// The buffer→image copy that puts the four blocks into the compressed source.
///
/// `buffer_row_length` is [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`] and not `0` for
/// that constant's documented reason, and it is in **texels** —
/// `web/engine/gpu-replay.js` converts it through the block extent on the way to
/// WebGPU's `bytesPerRow`. `image_extent` is in texels too and takes **no**
/// conversion: dividing it as well would shrink this copy to a quarter of the
/// image it names, which is the same trap in the opposite direction.
/// `buffer_image_height` stays `0`, which is the copy's own height and carries
/// no alignment rule.
#[must_use]
pub const fn probe_bc_sample_upload_copy() -> BufferImageCopy {
    BufferImageCopy {
        buffer: PROBE_BC_SAMPLE_UPLOAD_BUFFER,
        buffer_offset: 0,
        buffer_row_length: PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS,
        buffer_image_height: 0,
        image: PROBE_BC_SAMPLE_SOURCE_IMAGE,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(PROBE_BC_SAMPLE_SOURCE_SIZE, PROBE_BC_SAMPLE_SOURCE_SIZE),
    }
}

/// The shader-module handle the BC pipeline names. `17 << 32`.
///
/// Its descriptor is [`PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC`]: **the same
/// WGSL**, because a compressed texture is sampled through a `texture_2d<f32>`
/// exactly as an uncompressed one is. A second copy of the shader would be a
/// second place for the V flip to be wrong in.
pub const PROBE_BC_SAMPLE_SHADER_MODULE: ShaderModuleHandle = probe_handle(17 << 32);

/// The pipeline-layout handle the BC pipeline is built against. `17 << 32`.
pub const PROBE_BC_SAMPLE_PIPELINE_LAYOUT: PipelineLayoutHandle = probe_handle(17 << 32);

/// The one set the BC pipeline layout names.
pub const PROBE_BC_SAMPLE_SET_LAYOUTS: [BindGroupLayoutHandle; 1] =
    [PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT];

/// The pipeline layout the BC probe's frame creates.
pub const PROBE_BC_SAMPLE_PIPELINE_LAYOUT_DESC: PipelineLayoutDesc<'static> = PipelineLayoutDesc {
    label: Some("crcbl-webgpu bc-sample pipeline layout"),
    bind_group_layouts: &PROBE_BC_SAMPLE_SET_LAYOUTS,
    push_constants: None,
};

/// The pipeline handle the pass binds. `17 << 32`.
pub const PROBE_BC_SAMPLE_PIPELINE: GraphicsPipelineHandle = probe_handle(17 << 32);

/// The pipeline the BC pass draws its quad through — group AJ's rasteriser
/// state, on this probe's layout and module.
///
/// The readings [`probe_texture_sample_pipeline_desc`](crate::probe::probe_texture_sample_pipeline_desc) enumerates all apply
/// here, and this probe adds one of its own: **a quadrant holding a colour near
/// but not equal to the one expected** is a decoder that produced an
/// interpolated palette entry rather than the endpoint, or a block read at the
/// wrong offset so that a neighbouring endpoint was selected. It is caught by
/// the comparison being exact, byte for byte, over every texel of a quadrant —
/// which [`PROBE_BC_SAMPLE_TOP_LEFT_565`] is what makes legal.
#[must_use]
pub const fn probe_bc_sample_pipeline_desc() -> GraphicsPipelineDesc<'static> {
    probe_sampled_quad_pipeline_desc(
        "crcbl-webgpu bc-sample pipeline",
        PROBE_BC_SAMPLE_PIPELINE_LAYOUT,
        PROBE_BC_SAMPLE_SHADER_MODULE,
    )
}

impl Probe {
    /// Whether the device this page opened has the browser's
    /// `texture-compression-bc`.
    ///
    /// [`first_instance_supported`](Self::first_instance_supported)'s shape and
    /// its reason: a fact the *device* reported, so a probe that could not run
    /// says why rather than being silently skipped.
    pub(super) fn bc_sample_supported(&mut self) -> bool {
        self.opened()
            .is_some_and(|caps| caps.features.contains(Features::TEXTURE_COMPRESSION_BC))
    }

    /// Encode the BC setup frame: a `Bc1RgbaUnorm` source and group AJ's target,
    /// the upload buffer written with [`PROBE_BC_SAMPLE_UPLOAD_BYTES`] and
    /// copied into the source at [`PROBE_BC_SAMPLE_UPLOAD_ROW_TEXELS`], group
    /// AJ's sampler and shader, a bind group holding the compressed view and
    /// that sampler, a pass that draws a fullscreen quad sampling it, the copy
    /// out and the request.
    ///
    /// [`request_texture_sample`](Self::request_texture_sample)'s frame with the
    /// source's format changed, which is the whole of what this group varies.
    ///
    /// `false` on three counts, and the third is not a failure:
    ///
    /// * no device has opened — [`request_readback`](Self::request_readback)'s
    ///   ordering rule, since every command here is a device method;
    /// * the channel had no room, or another channel is installed;
    /// * **the device opened without [`Features::TEXTURE_COMPRESSION_BC`]**,
    ///   which leaves the probe [`BC_SAMPLE_UNSUPPORTED`] and encodes nothing.
    ///   WebGPU refuses a compressed texture on such a device, and the replayer
    ///   refuses it one step earlier still — `webgpuTextureFormatFor` in
    ///   `web/engine/gpu-replay.js` — so a frame encoded anyway would produce a
    ///   refusal per command and a readback of a buffer nothing wrote.
    pub(super) fn request_bc_sample(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        if !self.bc_sample_supported() {
            self.bc_sample = GatedReadbackState::Unsupported;
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let encoded = channel
            .encode(|stream| {
                stream.create_image(
                    PROBE_BC_SAMPLE_SOURCE_IMAGE,
                    &PROBE_BC_SAMPLE_SOURCE_IMAGE_DESC,
                );
                stream.create_image_view(
                    PROBE_BC_SAMPLE_SOURCE_VIEW,
                    &PROBE_BC_SAMPLE_SOURCE_VIEW_DESC,
                );
                stream.create_image(
                    PROBE_BC_SAMPLE_TARGET_IMAGE,
                    &PROBE_BC_SAMPLE_TARGET_IMAGE_DESC,
                );
                stream.create_image_view(
                    PROBE_BC_SAMPLE_TARGET_VIEW,
                    &PROBE_BC_SAMPLE_TARGET_VIEW_DESC,
                );
                stream.create_buffer(
                    PROBE_BC_SAMPLE_UPLOAD_BUFFER,
                    &probe_bc_sample_upload_buffer_desc(),
                );
                stream.create_buffer(PROBE_BC_SAMPLE_BUFFER, &probe_bc_sample_buffer_desc());
                // Group AJ's sampler descriptor, on this probe's handle: nearest
                // on every filter, so each quadrant is one endpoint exactly.
                stream.create_sampler(PROBE_BC_SAMPLE_SAMPLER, &PROBE_TEXTURE_SAMPLE_SAMPLER_DESC);
                // The layout before the group that names it, and both before the
                // pipeline layout built from the layout.
                stream.create_bind_group_layout(
                    PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT,
                    &PROBE_BC_SAMPLE_BIND_GROUP_LAYOUT_DESC,
                );
                stream.create_bind_group(
                    PROBE_BC_SAMPLE_BIND_GROUP,
                    &PROBE_BC_SAMPLE_BIND_GROUP_DESC,
                );
                stream.create_shader_module(
                    PROBE_BC_SAMPLE_SHADER_MODULE,
                    &PROBE_TEXTURE_SAMPLE_SHADER_MODULE_DESC,
                );
                stream.create_pipeline_layout(
                    PROBE_BC_SAMPLE_PIPELINE_LAYOUT,
                    &PROBE_BC_SAMPLE_PIPELINE_LAYOUT_DESC,
                );
                stream.create_graphics_pipeline(
                    PROBE_BC_SAMPLE_PIPELINE,
                    &probe_bc_sample_pipeline_desc(),
                );
                stream.write_buffer(
                    PROBE_BC_SAMPLE_UPLOAD_BUFFER,
                    0,
                    &PROBE_BC_SAMPLE_UPLOAD_BYTES,
                );
                stream.create_command_encoder(&CommandEncoderDesc {
                    label: Some("crcbl-webgpu bc-sample encoder"),
                    queue: PROBE_BC_SAMPLE_QUEUE,
                });
                // The blocks reach the compressed source here, before the pass
                // that samples it. WebGPU tracks the hazard itself, which is why
                // no barrier sits between the two.
                stream.copy_buffer_to_image(&probe_bc_sample_upload_copy());
                let target = [probe_sampled_quad_color_attachment(
                    PROBE_BC_SAMPLE_TARGET_VIEW,
                )];
                stream.begin_render_pass(&RenderPassDesc {
                    label: Some("crcbl-webgpu bc-sample pass"),
                    color_attachments: &target,
                    depth_stencil_attachment: None,
                    render_area: Rect2d::from_size(
                        PROBE_TEXTURE_SAMPLE_SIZE,
                        PROBE_TEXTURE_SAMPLE_SIZE,
                    ),
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                stream.bind_graphics_pipeline(PROBE_BC_SAMPLE_PIPELINE);
                stream.bind_group(
                    0,
                    PROBE_BC_SAMPLE_BIND_GROUP,
                    &[],
                    PROBE_BC_SAMPLE_PIPELINE_LAYOUT,
                );
                stream.draw(0..PROBE_TEXTURE_SAMPLE_CORNERS, 0..1);
                stream.end_render_pass();
                stream.copy_image_to_buffer(&probe_sampled_quad_readback_copy(
                    PROBE_BC_SAMPLE_BUFFER,
                    PROBE_BC_SAMPLE_TARGET_IMAGE,
                ));
                stream.finish(PROBE_BC_SAMPLE_COMMAND_BUFFER);
                stream.submit(&SubmitInfo::new(&[PROBE_BC_SAMPLE_COMMAND_BUFFER]));
                stream.request_readback(
                    PROBE_BC_SAMPLE_READBACK,
                    &ReadbackDesc {
                        label: Some("crcbl-webgpu bc-sample readback"),
                        buffer: PROBE_BC_SAMPLE_BUFFER,
                        offset: 0,
                        size: probe_bc_sample_buffer_desc().size,
                        after: None,
                    },
                )
            })
            .is_some();
        if encoded {
            self.bc_sample = GatedReadbackState::Active(ReadbackState::Requested);
        }
        encoded
    }

    /// Encode one [`poll_readback`](crate::StreamWriter::poll_readback) for the
    /// BC readback and register its wait, unless it is already waiting or ready
    /// — [`poll_texture_sample`](Self::poll_texture_sample)'s protocol on the BC
    /// handle.
    pub(super) fn poll_bc_sample(&mut self) -> bool {
        if !self.bc_sample.can_poll() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        let Some(sequence) =
            channel.encode_awaited(|stream| stream.poll_readback(PROBE_BC_SAMPLE_READBACK))
        else {
            return false;
        };
        self.bc_sample = GatedReadbackState::Active(ReadbackState::Waiting { sequence });
        true
    }

    /// Drain, absorb, and report where the BC readback has got to.
    pub(super) fn bc_sample_state(&mut self) -> u32 {
        if let Some(error) = self.drain() {
            self.bc_sample = GatedReadbackState::Active(ReadbackState::Undecodable {
                reason: error.to_string(),
            });
            return BC_SAMPLE_UNDECODABLE;
        }
        match &self.bc_sample {
            GatedReadbackState::Active(ReadbackState::Unasked) => BC_SAMPLE_UNASKED,
            GatedReadbackState::Active(ReadbackState::Requested) => BC_SAMPLE_REQUESTED,
            GatedReadbackState::Active(ReadbackState::Waiting { .. }) => BC_SAMPLE_WAITING,
            GatedReadbackState::Active(ReadbackState::Pending) => BC_SAMPLE_PENDING,
            GatedReadbackState::Active(ReadbackState::Ready { .. }) => BC_SAMPLE_READY,
            GatedReadbackState::Active(ReadbackState::Failed { .. }) => BC_SAMPLE_FAILED,
            GatedReadbackState::Active(ReadbackState::Undecodable { .. }) => BC_SAMPLE_UNDECODABLE,
            GatedReadbackState::Unsupported => BC_SAMPLE_UNSUPPORTED,
        }
    }

    /// The bytes the BC readback came back with, or an empty slice if it has
    /// not.
    pub(super) fn bc_sample_bytes(&self) -> &[u8] {
        self.bc_sample.bytes()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Whether the device this page opened has the browser's
    /// `texture-compression-bc`.
    ///
    /// `1` when it does. Read this to tell a device that withheld the feature
    /// from a request that never happened. `0` before a device opens.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_supported() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.bc_sample_supported()),
            Err(_) => 0,
        })
    }

    /// Encode the BC setup frame — a `Bc1RgbaUnorm` source uploaded with four
    /// single-endpoint blocks, group AJ's nearest sampler and shader, a bind
    /// group holding the compressed view and that sampler, one pipeline, a pass
    /// that draws a fullscreen quad sampling the source, the copy and the
    /// readback request.
    ///
    /// `1` when the frame is on the stream, `0` if no device has opened, the
    /// device opened without `texture-compression-bc`, the probe is re-entered,
    /// or another channel is installed.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_bc_sample()),
            Err(_) => 0,
        })
    }

    /// Poll the BC readback once. `1` when a poll is on the stream, `0` when
    /// there is nothing to poll for.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_poll() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.poll_bc_sample()),
            Err(_) => 0,
        })
    }

    /// Drain, and answer one of the `BC_SAMPLE_*` codes.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_state() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => probe.bc_sample_state(),
            Err(_) => super::BC_SAMPLE_UNASKED,
        })
    }

    /// Where the reason belonging to the last
    /// [`__crcbl_web_gpu_probe_bc_sample_state`] starts — the browser's words
    /// under [`BC_SAMPLE_FAILED`](super::BC_SAMPLE_FAILED), the decode error
    /// under [`BC_SAMPLE_UNDECODABLE`](super::BC_SAMPLE_UNDECODABLE), and empty
    /// otherwise. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_reason_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.bc_sample.reason().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How long that reason is, in UTF-8 bytes. Allocates nothing.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_reason_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.bc_sample.reason().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }

    /// Where the decoded target's texels start, once
    /// [`__crcbl_web_gpu_probe_bc_sample_state`] answers
    /// [`super::BC_SAMPLE_READY`]. Null while it has not; the pointer is stable
    /// until the next drain.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_bytes_ptr() -> *const u8 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => probe.bc_sample_bytes().as_ptr(),
            Err(_) => core::ptr::null(),
        })
    }

    /// How many bytes [`__crcbl_web_gpu_probe_bc_sample_bytes_ptr`] points at —
    /// the BC readback's length, or `0` if it has not answered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bc_sample_bytes_len() -> u32 {
        PROBE.with(|probe| match probe.try_borrow() {
            Ok(probe) => u32::try_from(probe.bc_sample_bytes().len()).unwrap_or(u32::MAX),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
