// Limit-table decoding shared by the adapter and device probes.

/**
 * How a limit row's two halves become one JavaScript number.
 *
 * `>>> 0` on each because a wasm `i32` arrives signed. The 64-bit join
 * multiplies rather than shifts: `<<` in JavaScript is a 32-bit operator, so
 * `hi << 32` is `hi`. Every value the seam carries here is an image dimension,
 * a buffer size or an alignment, all far below `2 ** 53`, so a `number` holds
 * them exactly and nothing has to become a `BigInt` — which would not survive
 * the wire back to the browser-gate driver anyway.
 */
const joinU32 = (lo) => lo >>> 0;

const joinU64 = (lo, hi) => (hi >>> 0) * 2 ** 32 + (lo >>> 0);

/**
 * The one row that is not an integer: `max_sampler_anisotropy` is an `f32` and
 * this ABI carries no floats, so it travels as `f32::to_bits` and the bit
 * pattern is reinterpreted here.
 */
const joinF32 = (lo) => new Float32Array(new Uint32Array([lo >>> 0]).buffer)[0];

/**
 * `crcbl_hal::Limits` in the index order `__crcbl_web_gpu_probe_adapter_limit_lo` takes,
 * which is the order `crates/crcbl-webgpu/src/probe.rs` writes out under its
 * `# Exports` heading. Each row names the seam field in the lowerCamel spelling
 * `halLimitsFor` in `gpu-replay.js` uses, says how its two halves join, and — for the one
 * array field — how many consecutive indices it spends.
 *
 * **What keeps the two lists in step is not this file.** The Rust side
 * destructures `Limits` with no rest pattern, so a field added to the seam
 * cannot compile without a row there; and `__crcbl_web_gpu_probe_adapter_limit_count`
 * is what says whether the table below reaches as far as that one does, which
 * is why {@link readLimitTable} reports the count it read rather than assuming
 * this list is the whole of it.
 *
 * One table for both replies, because wasm flattens one `crcbl_hal::Limits` the
 * one way whichever reply carried it — see `granted_limits` in
 * `crates/crcbl-webgpu/src/probe/limits.rs`.
 *
 * @type {ReadonlyArray<{ field: string,
 *                        join: (lo: number, hi: number) => number,
 *                        arity?: number }>}
 */
const LIMIT_ROWS = [
  { field: 'maxImage2d', join: joinU32 },
  { field: 'maxImage3d', join: joinU32 },
  { field: 'maxImageArrayLayers', join: joinU32 },
  { field: 'maxStorageBufferRange', join: joinU64 },
  { field: 'maxUniformBufferRange', join: joinU64 },
  { field: 'maxBindGroups', join: joinU32 },
  { field: 'maxBindlessDescriptors', join: joinU32 },
  { field: 'maxPushConstantSize', join: joinU32 },
  { field: 'maxColorAttachments', join: joinU32 },
  { field: 'maxSampleCount', join: joinU32 },
  { field: 'maxDrawIndirectCount', join: joinU32 },
  { field: 'maxComputeWorkgroupSize', join: joinU32, arity: 3 },
  { field: 'maxComputeInvocationsPerWorkgroup', join: joinU32 },
  { field: 'maxComputeWorkgroupsPerDimension', join: joinU32 },
  { field: 'minUniformBufferOffsetAlignment', join: joinU64 },
  { field: 'minStorageBufferOffsetAlignment', join: joinU64 },
  { field: 'optimalBufferCopyOffsetAlignment', join: joinU64 },
  { field: 'maxSamplerAnisotropy', join: joinF32 },
];

/**
 * `crcbl_hal::Limits` as an indexed pair of readers answers it, keyed by
 * {@link LIMIT_ROWS}.
 *
 * **Two callers, one loop.** {@link readAdapterProbe} and
 * {@link readDeviceProbe} ask different exports for numbers that are genuinely
 * different — an adapter's limits are its ceilings, a device's are the ones it
 * was created with — but the flattening they are decoding is the same one, so a
 * second copy of this walk would be the place the two orders drift apart.
 *
 * Driven by `count`, which is wasm's own, rather than by {@link LIMIT_ROWS}'
 * length: a seam that grew a limit then shows up as a table this file is short
 * of, rather than as a loop that stopped early and looked complete.
 *
 * **Allocates nothing in wasm**, which is what lets it run after the `state`
 * call that may have grown memory: every export it reaches for is a numeric
 * getter.
 *
 * @param {number} count How many scalars wasm says it flattened.
 * @param {(index: number) => number} lo The low half of the scalar at `index`.
 * @param {(index: number) => number} hi The high half of the same scalar.
 * @returns {Record<string, number | number[] | undefined>} Keyed by
 *   {@link LIMIT_ROWS}, with `undefined` in any field wasm reported fewer
 *   scalars than this file has rows for.
 */
export function readLimitTable(count, lo, hi) {
  /** @type {{ lo: number, hi: number }[]} */
  const scalars = [];
  for (let index = 0; index < count; index += 1) {
    scalars.push({ lo: lo(index) >>> 0, hi: hi(index) >>> 0 });
  }
  let cursor = 0;
  /** The next scalar, joined, or `undefined` if wasm reported fewer than that. */
  const take = (join) => {
    const scalar = scalars[cursor];
    cursor += 1;
    return scalar === undefined ? undefined : join(scalar.lo, scalar.hi);
  };
  /** @type {Record<string, number | number[] | undefined>} */
  const limits = {};
  for (const { field, join, arity } of LIMIT_ROWS) {
    limits[field] =
      arity === undefined
        ? take(join)
        : Array.from({ length: arity }, () => take(join));
  }
  return limits;
}
