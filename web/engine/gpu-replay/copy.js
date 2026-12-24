// Buffer/texture copy layout constants, footprints, and origin helpers.

/**
 * WebGPU's guaranteed `bytesPerRow` alignment for a buffer↔texture copy.
 *
 * A constant in the specification rather than a limit anything reports, which is
 * why it is written here: `GPUImageDataLayout.bytesPerRow` must be a multiple of
 * 256, and no `GPUSupportedLimits` member says so. `crcbl-wgpu` reports the same
 * number from wgpu's `COPY_BYTES_PER_ROW_ALIGNMENT`.
 */
export const COPY_BYTES_PER_ROW_ALIGNMENT = 256n;

/**
 * `GPUMapMode.READ`, spelled as its specification value rather than reached for
 * off the global.
 *
 * A fixed number in the WebGPU specification — `GPUMapMode.READ` is `0x0001` —
 * so writing it here is not a guess, and it lets {@link Replayer#requestReadback}
 * run under node against a stub buffer where the `GPUMapMode` namespace does not
 * exist, exactly as {@link GPU_SHADER_STAGE} does for the shader-stage bits.
 */
export const GPU_MAP_READ = 0x0001;

/**
 * The alignment `GPUCommandEncoder.resolveQuerySet`'s `destinationOffset` must
 * satisfy.
 *
 * A constant of the specification rather than a limit anything reports, like
 * {@link COPY_BYTES_PER_ROW_ALIGNMENT}: `wgpu-types` spells the same number
 * `QUERY_RESOLVE_BUFFER_ALIGNMENT`, and `wgpu-core`'s
 * `command::query::resolve_query_set` checks it before anything else about the
 * call. Refused here rather than left to the browser because a WebGPU validation
 * error arrives out of band — a frame later, attributed to nothing — so the
 * command that carried the offset would not be the one named.
 */
export const QUERY_RESOLVE_BUFFER_ALIGNMENT = 256n;

/**
 * Bytes one resolved query occupies in the destination buffer.
 *
 * `wgpu-types`' `QUERY_SIZE`: a `GPUQuerySet` resolves one `u64` per query, for
 * both of the types WebGPU has. It is what {@link Replayer#queryResults} sizes
 * its scratch buffers with and what turns a query count into a byte length.
 */
export const QUERY_RESULT_BYTES = 8;

/**
 * What one texel block of a colour format occupies in a linear buffer, keyed by
 * the `GPUTextureFormat` string {@link TEXTURE_FORMAT} maps to.
 *
 * **Why this table and not {@link TEXTURE_FORMAT}**: a copy carries no format —
 * it names the image, and the texture's own `format` is read back off it — so
 * the conversion from `crcbl_hal::BufferImageCopy::buffer_row_length` (which is
 * in *texels*) to WebGPU's `bytesPerRow` (which is in *bytes*) needs a footprint
 * the format string does not carry.
 *
 * **A TEXEL IS THE DEGENERATE BLOCK, WHICH IS WHY THERE IS NO SECOND TABLE FOR
 * THE COMPRESSED ONES.** WebGPU's `GPUTexelCopyBufferLayout` strides between
 * *block* rows and counts *block* rows — `bytesPerRow` is the distance between
 * one row of whole blocks and the next, and `rowsPerImage` is how many such rows
 * an image has — while the seam, mirroring Vulkan, states both pitches in
 * texels. `width` and `height` are the block's extent in texels and `bytes` is
 * what one block occupies, which is `crcbl_hal::Format::block_extent` and
 * `Format::block_size` restated in the two numbers this file's arithmetic wants.
 * An uncompressed format's extent is `1 × 1`, so dividing by it is a no-op and
 * {@link Replayer#textureCopyLayout} needs one formula rather than a compressed
 * branch beside an uncompressed one — two branches being where the arithmetic
 * for the rarer case would rot unnoticed.
 *
 * Every BC row is gated behind `texture-compression-bc` at creation, so a
 * texture reaching a copy with one of these formats is one the device enabled;
 * {@link webgpuTextureFormatFor} is where that was decided, and a row here for a
 * format that never got created costs nothing.
 *
 * A depth or stencil plane is the case this table does *not* answer: its
 * footprint depends on which plane the copy names, which is
 * {@link DEPTH_STENCIL_COPY}'s table. No depth format is block compressed, so
 * each of its planes is a `1 × 1` block of that plane's own byte count.
 *
 * @see https://www.w3.org/TR/webgpu/#gputexelcopybufferlayout
 */
export const BLOCK_FOOTPRINT = Object.freeze({
  r8unorm: { width: 1, height: 1, bytes: 1 },
  rg8unorm: { width: 1, height: 1, bytes: 2 },
  rgba8unorm: { width: 1, height: 1, bytes: 4 },
  'rgba8unorm-srgb': { width: 1, height: 1, bytes: 4 },
  bgra8unorm: { width: 1, height: 1, bytes: 4 },
  'bgra8unorm-srgb': { width: 1, height: 1, bytes: 4 },
  rgb10a2unorm: { width: 1, height: 1, bytes: 4 },
  rg11b10ufloat: { width: 1, height: 1, bytes: 4 },
  r16float: { width: 1, height: 1, bytes: 2 },
  rg16float: { width: 1, height: 1, bytes: 4 },
  rgba16float: { width: 1, height: 1, bytes: 8 },
  r32float: { width: 1, height: 1, bytes: 4 },
  rg32float: { width: 1, height: 1, bytes: 8 },
  rgba32float: { width: 1, height: 1, bytes: 16 },
  r32uint: { width: 1, height: 1, bytes: 4 },
  rg32uint: { width: 1, height: 1, bytes: 8 },
  'bc1-rgba-unorm': { width: 4, height: 4, bytes: 8 },
  'bc1-rgba-unorm-srgb': { width: 4, height: 4, bytes: 8 },
  'bc3-rgba-unorm': { width: 4, height: 4, bytes: 16 },
  'bc3-rgba-unorm-srgb': { width: 4, height: 4, bytes: 16 },
  'bc4-r-unorm': { width: 4, height: 4, bytes: 8 },
  'bc5-rg-unorm': { width: 4, height: 4, bytes: 16 },
  'bc6h-rgb-ufloat': { width: 4, height: 4, bytes: 16 },
  'bc7-rgba-unorm': { width: 4, height: 4, bytes: 16 },
  'bc7-rgba-unorm-srgb': { width: 4, height: 4, bytes: 16 },
});

/**
 * What WebGPU lets a buffer↔texture copy do with each plane of each
 * depth-stencil format this backend can create. The specification's own table,
 * transcribed — not a judgement made here.
 *
 * **A DEPTH PLANE IS NOT A COLOUR PLANE OF A DIFFERENT WIDTH.** Three things
 * differ at once, and each is a wrong picture rather than an error if it is
 * guessed:
 *
 *   * **The footprint is per plane.** `depth32float-stencil8` moves four bytes a
 *     texel through its depth plane and one through its stencil plane, so
 *     {@link BLOCK_FOOTPRINT}'s one-row-per-format shape cannot hold it.
 *   * **So is the direction.** `depth32float` is a legal copy *source* and an
 *     illegal copy *destination*, and `depth24plus-stencil8`'s depth plane is
 *     neither — `depth24plus` names whatever the driver chose to store, so there
 *     is no memory layout to lay a buffer out against.
 *   * **A copy names ONE plane.** `'all'` is rejected for a depth-stencil format
 *     however the buffer is laid out, which a colour copy never has to think
 *     about because `'all'` is the only aspect a colour format has.
 *
 * Keyed by `GPUTextureFormat`, then by the `GPUTextureAspect`
 * {@link webgpuTextureAspectFor} answers. A format absent from this table is a
 * colour one and goes through {@link BLOCK_FOOTPRINT}; an aspect absent from a
 * row is a plane the format does not have or one WebGPU will not copy in either
 * direction. `source` and `destination` are the two directions separately,
 * because that is how the specification states them.
 *
 * The four rows are the four depth formats {@link TEXTURE_FORMAT} can produce.
 * `stencil8` and `depth24plus` have no `crcbl_hal::Format` spelling, so no
 * texture this replayer holds can carry either.
 *
 * @see https://www.w3.org/TR/webgpu/#depth-formats
 */
export const DEPTH_STENCIL_COPY = Object.freeze({
  depth16unorm: { 'depth-only': { bytes: 2, source: true, destination: true } },
  depth32float: {
    'depth-only': { bytes: 4, source: true, destination: false },
  },
  'depth32float-stencil8': {
    'depth-only': { bytes: 4, source: true, destination: false },
    'stencil-only': { bytes: 1, source: true, destination: true },
  },
  'depth24plus-stencil8': {
    'stencil-only': { bytes: 1, source: true, destination: true },
  },
});

/**
 * A copy's `GPUOrigin3D`, from a `crcbl_hal::ImageSubresourceLayers` and the
 * `crcbl_hal::Offset3d` beside it.
 *
 * **THE ARRAY LAYER IS `origin.z`, AND IT ARRIVES IN THE SUBRESOURCE.** The
 * seam spells a copy the way Vulkan does — `VkBufferImageCopy` names the layer
 * in `imageSubresource.baseArrayLayer` and leaves `imageOffset.z` for a 3D
 * image's depth — while WebGPU has one `z` carrying both. So the two are added
 * here, exactly as `crcbl-wgpu`'s `texture_info` adds them, and the two
 * backends stay one mapping rather than two.
 *
 * Dropping the layer does not fail: every copy lands on layer 0, the last one
 * wins, and an array page reads back as its final layer everywhere. That is a
 * picture, not an error, and no validation message names it.
 *
 * @param {{ baseLayer: number }} subresource
 * @param {{ x: number, y: number, z: number }} offset
 * @returns {{ x: number, y: number, z: number }}
 */
export function copyOrigin(subresource, offset) {
  return { x: offset.x, y: offset.y, z: offset.z + subresource.baseLayer };
}
