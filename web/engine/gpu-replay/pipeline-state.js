// Render-pass and graphics-pipeline enum translation tables.

/**
 * The `GPULoadOp` a decoded `crcbl_hal::LoadOp` lowers to.
 *
 * `DontCare` has no WebGPU spelling — WebGPU offers only `'load'` and `'clear'`
 * — and it lowers to **`'clear'`**, not `'load'`. `LoadOp::DontCare` means "the
 * previous contents are not meaningful", which is true precisely when the pass
 * writes every pixel or a swapchain image was just acquired; lowering it to
 * `'clear'` writes the attachment's own clear value, which is deterministic,
 * where `'load'` would preserve contents WebGPU leaves undefined and a validation
 * layer may flag as uninitialised. The seam's `ColorAttachment` always carries a
 * clear value, so there is always one to use.
 */
export const LOAD_OP = Object.freeze({
  Load: 'load',
  Clear: 'clear',
  DontCare: 'clear',
});

/** The `GPUStoreOp` a decoded `crcbl_hal::StoreOp` lowers to. */
export const STORE_OP = Object.freeze({ Store: 'store', Discard: 'discard' });

/**
 * `crcbl_hal::PrimitiveTopology` as `GPUPrimitiveTopology`.
 *
 * One to one, and the only translation is the punctuation — `TriangleList` is
 * `'triangle-list'`. A string WebGPU does not have is a `TypeError` out of
 * `createRenderPipeline` rather than a silent default.
 */
export const PRIMITIVE_TOPOLOGY = Object.freeze({
  PointList: 'point-list',
  LineList: 'line-list',
  LineStrip: 'line-strip',
  TriangleList: 'triangle-list',
  TriangleStrip: 'triangle-strip',
});

/** `crcbl_hal::FrontFace` as `GPUFrontFace`. */
export const FRONT_FACE = Object.freeze({ Ccw: 'ccw', Cw: 'cw' });

/**
 * `crcbl_hal::CullMode` as `GPUCullMode`. `None` is `'none'` — the string, not
 * the absence — which is why this is a table rather than an omitted member.
 */
export const CULL_MODE = Object.freeze({
  None: 'none',
  Front: 'front',
  Back: 'back',
});

/** `crcbl_hal::StencilOp` as `GPUStencilOperation`. */
export const STENCIL_OPERATION = Object.freeze({
  Keep: 'keep',
  Zero: 'zero',
  Replace: 'replace',
  Invert: 'invert',
  IncrementClamp: 'increment-clamp',
  DecrementClamp: 'decrement-clamp',
  IncrementWrap: 'increment-wrap',
  DecrementWrap: 'decrement-wrap',
});

/** `crcbl_hal::BlendFactor` as `GPUBlendFactor`. */
export const BLEND_FACTOR = Object.freeze({
  Zero: 'zero',
  One: 'one',
  Src: 'src',
  OneMinusSrc: 'one-minus-src',
  SrcAlpha: 'src-alpha',
  OneMinusSrcAlpha: 'one-minus-src-alpha',
  Dst: 'dst',
  OneMinusDst: 'one-minus-dst',
  DstAlpha: 'dst-alpha',
  OneMinusDstAlpha: 'one-minus-dst-alpha',
});

/** `crcbl_hal::BlendOp` as `GPUBlendOperation`. */
export const BLEND_OPERATION = Object.freeze({
  Add: 'add',
  Subtract: 'subtract',
  ReverseSubtract: 'reverse-subtract',
  Min: 'min',
  Max: 'max',
});

/**
 * Each `crcbl_hal::ColorWrites` channel as its `GPUColorWrite` bit.
 *
 * `gpu-stream.js` decodes the mask to a list of channel names in ascending bit
 * order; this maps each back to the flag WebGPU's `writeMask` is a bitmask of.
 * The seam's `ALL` is `R | G | B | A`, which reduces to `0xF` here rather than
 * needing its own row.
 */
export const COLOR_WRITE_BIT = Object.freeze({ R: 1, G: 2, B: 4, A: 8 });
