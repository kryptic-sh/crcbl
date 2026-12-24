// Buffer and image usage-flag translation tables.

// ─────────────────────────────────────────────────────────────────────────────
// A buffer's vocabulary, in WebGPU's
// ─────────────────────────────────────────────────────────────────────────────
//
// TWO SEAM FIELDS LAND ON ONE WEBGPU FIELD, which is the whole shape of this
// translation. `crcbl_hal::BufferDesc` says both what a buffer is *for*
// (`usage`) and where its memory *lives* (`memory`); `GPUBufferDescriptor` has
// only `usage`, because WebGPU has no heap selection at all — an implementation
// places a buffer from the uses it was declared with. So both seam fields
// become usage bits, and the second one has almost nothing to become.

/**
 * The `GPUBufferUsage` bits, as the specification fixes them.
 *
 * Spelled out rather than read off `globalThis.GPUBufferUsage`, for the reason
 * {@link MAX_SAMPLE_COUNT} is spelled out: these are constants of the format
 * rather than facts about a browser, and node has no `GPUBufferUsage` to read
 * them from — this file has to be drivable there. `web/tools/browser-e2e.mjs`
 * holds them against the real namespace object in a real browser, which is
 * where a wrong value would be caught.
 */
export const GPU_BUFFER_USAGE = Object.freeze({
  MAP_READ: 0x0001,
  MAP_WRITE: 0x0002,
  COPY_SRC: 0x0004,
  COPY_DST: 0x0008,
  INDEX: 0x0010,
  VERTEX: 0x0020,
  UNIFORM: 0x0040,
  STORAGE: 0x0080,
  INDIRECT: 0x0100,
  QUERY_RESOLVE: 0x0200,
});

/**
 * Every `crcbl_hal::BufferUsage` flag with a `GPUBufferUsage` bit, and the bit.
 *
 * Keyed by the names `gpu-stream.js` decodes a usage word into, so a flag this
 * table does not list cannot be mapped by accident — it comes back from
 * {@link webgpuBufferUsageFor} as unsatisfiable instead.
 *
 * THE ONE FLAG WITH NO WEBGPU BIT IS `DEVICE_ADDRESS`, and it is **refused
 * rather than dropped**. WebGPU has no buffer device address, no bindless model
 * and no raw GPU pointers — which is why `Features::BUFFER_DEVICE_ADDRESS` is
 * on the never-set list in `features.js`, and `crcbl_hal::BufferUsage::DEVICE_ADDRESS`
 * documents itself as requiring that feature. So a buffer asking for it is a
 * caller using a capability this device reported it does not have, and the two
 * quieter answers are both worse: dropping the bit hands back a buffer whose
 * address cannot be taken, and the failure then surfaces at whatever shader
 * dereferences it, which is nowhere near the creation that was wrong.
 *
 * NOTHING GOES THE OTHER WAY, and one omission is worth naming: WebGPU's
 * `VERTEX` has no seam flag, because this engine pulls vertices out of storage
 * buffers rather than binding vertex buffers — `BufferUsage::STORAGE`'s own
 * documentation says so. `MAP_READ` and `MAP_WRITE` are not usages on this seam
 * either; they are what {@link MEMORY_LOCATION_USAGE} is about.
 */
const BUFFER_USAGE_MAP = Object.freeze({
  TRANSFER_SRC: GPU_BUFFER_USAGE.COPY_SRC,
  TRANSFER_DST: GPU_BUFFER_USAGE.COPY_DST,
  UNIFORM: GPU_BUFFER_USAGE.UNIFORM,
  STORAGE: GPU_BUFFER_USAGE.STORAGE,
  INDEX: GPU_BUFFER_USAGE.INDEX,
  INDIRECT: GPU_BUFFER_USAGE.INDIRECT,
  QUERY_RESOLVE: GPU_BUFFER_USAGE.QUERY_RESOLVE,
});

/**
 * What each `crcbl_hal::MemoryLocation` adds to a buffer's usage.
 *
 * WEBGPU HAS NO HEAP TO CHOOSE, so this is not a heap type under another name.
 * The only mapping-related things `GPUBufferDescriptor` has are `MAP_READ` and
 * `MAP_WRITE`, and the specification forbids either from being combined with
 * anything but one copy usage: a buffer with `MAP_WRITE` may carry `COPY_SRC`
 * and nothing else, and one with `MAP_READ` may carry `COPY_DST` and nothing
 * else. That constraint is what decides all three rows.
 *
 *   * `DeviceLocal` adds **nothing**, and needs to: a buffer with no mapping
 *     usage is the one an implementation is free to place in device-local
 *     memory, which is exactly what this location asks for.
 *   * `HostReadback` adds `MAP_READ`. This is the one location WebGPU can
 *     express outright — `mapAsync(GPUMapMode.READ)` needs the bit at creation
 *     and `Device::poll_readback` is the seam call that will need it — and the
 *     combination the specification permits alongside it, `COPY_DST`, is
 *     precisely what the seam's readback ring is: a copy destination the GPU
 *     never writes through a shader. A descriptor that pairs this location with
 *     some other usage is refused by the browser rather than quietly stripped
 *     here, because a readback buffer that cannot be mapped is not the thing
 *     that was asked for.
 *   * `HostUpload` adds `COPY_DST`, **and this is the row WebGPU cannot
 *     express.** The location means CPU-writable and GPU-readable, and the
 *     buffers the engine puts there are uniform blocks and read-only storage
 *     tables — none of which may carry `MAP_WRITE` at all under the rule above,
 *     so the obvious mapping is one `createBuffer` would reject outright. What
 *     WebGPU offers for the same job is `queue.writeBuffer`, which is what
 *     `Device::write_buffer` becomes on this backend and which requires
 *     `COPY_DST`. So the location becomes the usage that mechanism needs.
 *     It **widens** what the buffer may be used for rather than narrowing it,
 *     which can cost placement but never correctness, and it is written down
 *     here because a reader comparing this row against Vulkan's memory
 *     properties will otherwise read it as a mistake.
 */
const MEMORY_LOCATION_USAGE = Object.freeze({
  DeviceLocal: 0,
  HostUpload: GPU_BUFFER_USAGE.COPY_DST,
  HostReadback: GPU_BUFFER_USAGE.MAP_READ,
});

/**
 * The `GPUBufferUsage` word a decoded `BufferDesc`'s two fields amount to, and
 * whatever in them WebGPU has no bit for.
 *
 * `unsatisfiable` is a list of seam names rather than a word, because it is for
 * a message a person reads — the caller refuses the creation and says which
 * flag did it. It is empty for every descriptor this backend can honour.
 *
 * @param {readonly string[]} usage `crcbl_hal::BufferUsage` flag names, as
 *   `gpu-stream.js` decodes them.
 * @param {string} memory A `crcbl_hal::MemoryLocation` variant name.
 * @returns {{ bits: number, unsatisfiable: string[] }}
 */
export function webgpuBufferUsageFor(usage, memory) {
  let bits = 0;
  const unsatisfiable = [];
  for (const name of usage) {
    const bit = BUFFER_USAGE_MAP[name];
    if (bit === undefined) unsatisfiable.push(`BufferUsage::${name}`);
    else bits |= bit;
  }
  const located = MEMORY_LOCATION_USAGE[memory];
  // A location this table does not know is a decoder that has grown a variant
  // this file has not. Named rather than treated as `DeviceLocal`, which would
  // be this file guessing about where memory the seam placed deliberately ought
  // to live.
  if (located === undefined) unsatisfiable.push(`MemoryLocation::${memory}`);
  else bits |= located;
  return { bits, unsatisfiable };
}

// ─────────────────────────────────────────────────────────────────────────────
// An image's vocabulary, in WebGPU's
// ─────────────────────────────────────────────────────────────────────────────
//
// FIVE SEAM FIELDS AND ONE WEBGPU DESCRIPTOR, and every one of the five is a
// translation with something to argue. `crcbl_hal::ImageDesc` says what an image
// *is* (`image_type`, `extent`), what it holds (`format`), how much of it there
// is (`mip_levels`, `samples`) and what it is *for* (`usage`);
// `GPUTextureDescriptor` has a member for each, and the members are not the same
// shape. The tables below are where each difference is written down rather than
// smoothed over, in the order `ImageDesc` declares them.
//
// AND `ImageViewDesc` IS THE SECOND HALF, with a difference that decides its
// whole shape: a view is made by the *image*, not by the device —
// `GPUTexture.createView` — so the image handle in the descriptor is a lookup
// this replayer must do rather than a field it passes on. See
// {@link Replayer#images}.
//
// WHAT `ImageDesc` CANNOT SAY, AND WEBGPU NEEDS TO BE TOLD. A
// `GPUTextureDescriptor` carries `viewFormats`, the list of formats a view of
// this texture may reinterpret it as, and WebGPU **refuses a view whose format
// is not the texture's own or one of that list**. `ImageViewDesc::format`
// documents itself as free to differ "for sRGB reinterpretation", and there is
// no field on `ImageDesc` that could carry the permission — so this backend
// creates every texture with WebGPU's default empty list, and a reinterpreting
// view is refused by the browser on the device's error channel. Nothing here can
// fix that: the texture is already made by the time the view names its format,
// and inventing a list would be this file granting a permission the caller never
// asked for. It is a gap in the seam rather than in this translation, and it is
// written here because that is where a reader meets it. No caller has ever
// asked: every `ImageViewDesc` the engine builds copies the format of the image
// it views.
//
// A SWAPCHAIN FRAME IS THE ONE VIEW THIS FILE DOES REINTERPRET, and it is not an
// exception to the above — it goes nowhere near `CreateImageView`. A canvas
// frame's texture is made by `GPUCanvasContext.configure`, which this file
// calls, so it is the one texture whose `viewFormats` this file is entitled to
// set: see {@link Replayer#configureSwapchain}, which configures the canvas with
// the browser's linear preferred format and names the sRGB counterpart the
// caller's `SwapchainDesc` asked for.

/**
 * The `GPUTextureUsage` bits, as the specification fixes them.
 *
 * Spelled out rather than read off `globalThis.GPUTextureUsage`, for
 * {@link GPU_BUFFER_USAGE}'s reason: these are constants of the format rather
 * than facts about a browser, and node has none of them to read.
 * `web/tools/browser-e2e.mjs` holds them against the real namespace object.
 */
export const GPU_TEXTURE_USAGE = Object.freeze({
  COPY_SRC: 0x01,
  COPY_DST: 0x02,
  TEXTURE_BINDING: 0x04,
  STORAGE_BINDING: 0x08,
  RENDER_ATTACHMENT: 0x10,
});

/**
 * Every `crcbl_hal::ImageUsage` flag with a `GPUTextureUsage` bit, and the bit.
 *
 * Keyed by the names `gpu-stream.js` decodes a usage word into, as
 * {@link BUFFER_USAGE_MAP} is, so a flag this table does not list cannot be
 * mapped by accident.
 *
 * TWO SEAM FLAGS LAND ON ONE WEBGPU BIT, and it is not a loss.
 * `COLOR_ATTACHMENT` and `DEPTH_STENCIL_ATTACHMENT` are both
 * `RENDER_ATTACHMENT`: WebGPU has one attachment usage and reads *which kind*
 * off the format, so a `depth32float` texture with `RENDER_ATTACHMENT` is a
 * depth attachment and an `rgba8unorm` one is a colour attachment, with no way
 * to say either wrongly. The seam's two flags carry the same information twice
 * over — `ImageAspect::of` derives the same split from the same format — so
 * nothing is dropped by folding them.
 *
 * THE ONE FLAG WITH NO WEBGPU BIT IS `PRESENT`, and it is **refused rather than
 * dropped**, exactly as `BufferUsage::DEVICE_ADDRESS` is and for a sharper
 * version of that reason. A presentable image is not something WebGPU's
 * `createTexture` can make at all: a canvas's texture comes from
 * `GPUCanvasContext.getCurrentTexture()`, its usage comes from
 * `GPUCanvasConfiguration.usage`, and it is owned by the canvas for one frame.
 * So a `CreateImage` asking for `PRESENT` is asking this backend to hand-build a
 * swapchain image, and dropping the bit would answer with an ordinary texture
 * that can never be presented — a failure that then surfaces at the present, a
 * whole frame away from the creation that was wrong.
 *
 * NOTHING GOES THE OTHER WAY: every `GPUTextureUsage` bit has a seam flag above.
 */
const IMAGE_USAGE_MAP = Object.freeze({
  TRANSFER_SRC: GPU_TEXTURE_USAGE.COPY_SRC,
  TRANSFER_DST: GPU_TEXTURE_USAGE.COPY_DST,
  SAMPLED: GPU_TEXTURE_USAGE.TEXTURE_BINDING,
  STORAGE: GPU_TEXTURE_USAGE.STORAGE_BINDING,
  COLOR_ATTACHMENT: GPU_TEXTURE_USAGE.RENDER_ATTACHMENT,
  DEPTH_STENCIL_ATTACHMENT: GPU_TEXTURE_USAGE.RENDER_ATTACHMENT,
});

/**
 * The `GPUTextureUsage` word a decoded `ImageDesc`'s usage amounts to, and
 * whatever in it WebGPU has no bit for.
 *
 * {@link webgpuBufferUsageFor}'s twin, in shape and in what `unsatisfiable`
 * means: seam names rather than a word, because it is for a message a person
 * reads, and empty for every descriptor this backend can honour.
 *
 * @param {readonly string[]} usage `crcbl_hal::ImageUsage` flag names, as
 *   `gpu-stream.js` decodes them.
 * @returns {{ bits: number, unsatisfiable: string[] }}
 */
export function webgpuTextureUsageFor(usage) {
  let bits = 0;
  const unsatisfiable = [];
  for (const name of usage) {
    const bit = IMAGE_USAGE_MAP[name];
    if (bit === undefined) unsatisfiable.push(`ImageUsage::${name}`);
    else bits |= bit;
  }
  return { bits, unsatisfiable };
}
