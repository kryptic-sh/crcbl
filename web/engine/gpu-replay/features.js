// Feature-bit translation between WebGPU and `crcbl_hal::Features`.

// ─────────────────────────────────────────────────────────────────────────────
// WebGPU's vocabulary, in the seam's
// ─────────────────────────────────────────────────────────────────────────────
//
// THIS IS THE ONE PLACE THE TRANSLATION HAPPENS, and it lives here rather than
// in Rust on purpose. This file is the WebGPU-facing half, so it is the half
// that should own "what a `GPUFeatureName` means in `crcbl_hal::Features`" —
// exactly as `crcbl-wgpu's instance module (deleted 2026-08-21)` owns it for wgpu's enum. The
// wire then speaks the seam's vocabulary end to end, as it already does for
// load ops, store ops and handles, instead of carrying one foreign spelling.
//
// THE MAPPING IS LOSSY IN BOTH DIRECTIONS AND BOTH LISTS ARE WRITTEN OUT BELOW.
// A reader needs to know which HAL flags can never be set here, so that their
// absence is not read as a browser that declined; and which WebGPU features are
// dropped, so that nobody looks for their effect on the far side.
//
// IT REPORTS WHAT THE BROWSER SAID, NOT WHAT `crcbl-webgpu` CAN EXECUTE. The
// channel's job is to carry the browser's answer intact; a capability on the
// seam is a promise about what a caller may *ask for*, so that set has to be
// intersected somewhere with what the stream can encode.
// `crates/crcbl-webgpu/src/instance.rs` says so too. `TIMESTAMP_QUERY` used to
// be the standing example of a bit the stream could not serve, and is no longer
// one: `CreateQuerySet` takes the timestamp kind and both pass commands carry
// `timestampWrites`, so a browser that reports `timestamp-query` gets a bit that
// means something.
//
// WHAT IS ENFORCED, AND WHAT IS NOT — two halves of that intersection, and only
// one of them has anything holding it. `web/tools/gpu-replay.mjs`'s "every
// mapped feature has a command that can serve it" section reads the keys of
// `FEATURE_MAP` out of the table itself and drives, for each one, the command
// that serves it against a stub device that opened with it. A row added here
// for a feature whose commands do not exist yet has no such command to drive
// and fails that suite by construction, so the **mapping** can no longer
// outrun the stream unnoticed. Every row today passes it.
//
// THE RUNTIME INTERSECTION IS THE HALF THAT STILL DOES NOT HAPPEN.
// `crcbl_webgpu::hal::WebGpuInstance` implements `Instance`, and its `adapters`
// hands back the `AdapterInfo`s this file filled, unchanged: no bit is withheld
// there for a command the stream cannot encode. That is sound only while the
// table above is honest, which is precisely what the gate keeps it — a check on
// this table, not a filter on the reply.

/**
 * `crcbl_hal::Features` bits that core WebGPU grants unconditionally.
 *
 * No `GPUFeatureName` gates any of them — every WebGPU implementation has them
 * or is not a WebGPU implementation:
 *
 *   * `COMPUTE` (1 << 8) — compute pipelines are core.
 *   * `TIMELINE_SEMAPHORE`? No. See the never-set list below.
 *   * `OCCLUSION_QUERY` (1 << 7) — `GPURenderPassDescriptor.occlusionQuerySet`
 *     is core; only *timestamp* queries need a feature.
 *   * `DEPTH_BIAS_CLAMP` (1 << 14) — `GPUDepthStencilState.depthBiasClamp` is
 *     core and honoured.
 *   * `DEBUG_MARKERS` (1 << 18) — `pushDebugGroup`, `popDebugGroup` and
 *     `insertDebugMarker` are core on every encoder and reach the browser's own
 *     capture tooling. All three are replayed — see
 *     {@link Replayer#beginDebugLabel} — which is what makes granting the bit
 *     honest: a capability the device reports and the stream then refuses would
 *     take down a whole command buffer at `finish()`.
 */
const CORE_FEATURES = (1n << 8n) | (1n << 7n) | (1n << 14n) | (1n << 18n); // COMPUTE | OCCLUSION_QUERY | DEPTH_BIAS_CLAMP | DEBUG_MARKERS

/**
 * Every `GPUFeatureName` that has a `crcbl_hal::Features` bit, and the bit.
 *
 * Iterated rather than searched, so a feature name this table does not list is
 * dropped by construction and no browser can widen the set by adding one.
 *
 * WHAT IS DROPPED, and it is most of the spec's list: `core-features-and-limits`,
 * `depth32float-stencil8`, `texture-compression-bc-sliced-3d`,
 * `texture-compression-etc2`, `texture-compression-astc`,
 * `texture-compression-astc-sliced-3d`, `shader-f16`, `rg11b10ufloat-renderable`,
 * `bgra8unorm-storage`, `float32-filterable`, `float32-blendable`,
 * `clip-distances`, `dual-source-blending` and `subgroups`. The seam has no flag
 * for any of them — most are format or shading-language capabilities, which
 * `crcbl_hal::Features` does not model at all — so a device with them reports
 * the same set as a device without, and anything wanting them will need a HAL
 * flag first.
 */
const FEATURE_MAP = Object.freeze({
  /** `Features::DEPTH_CLAMP` (1 << 13). WebGPU's `unclippedDepth` is depth
   * clamping under another name, and it is the mapping `crcbl-wgpu` makes for
   * wgpu's `DEPTH_CLIP_CONTROL`. */
  'depth-clip-control': 1n << 13n,
  /** `Features::TEXTURE_COMPRESSION_BC` (1 << 16). */
  'texture-compression-bc': 1n << 16n,
  /** `Features::TIMESTAMP_QUERY` (1 << 5). */
  'timestamp-query': 1n << 5n,
  /** `Features::INDIRECT_FIRST_INSTANCE` (1 << 4). Core WebGPU requires
   * `firstInstance` to be zero in an indirect draw; this is the feature that
   * lifts it. */
  'indirect-first-instance': 1n << 4n,
});

// WHAT CAN NEVER BE SET, and why — the other half of the lossiness, spelled out
// so an absence here is read as "WebGPU has no such thing" rather than as "this
// browser declined". Every seam flag WebGPU never sets:
//
//   DESCRIPTOR_INDEXING, BUFFER_DEVICE_ADDRESS   WebGPU has no bindless model
//                                                and no raw GPU pointers.
//   DRAW_INDIRECT_COUNT, MULTI_DRAW_INDIRECT     `drawIndirect` emits exactly
//                                                one draw and takes no count
//                                                buffer.
//   PIPELINE_STATISTICS_QUERY                    only occlusion and timestamp
//                                                queries exist.
//   TIMELINE_SEMAPHORE                           WebGPU has no semaphores at
//                                                all; `onSubmittedWorkDone` is
//                                                a promise, not a counter.
//   ASYNC_COMPUTE_QUEUE, TRANSFER_QUEUE          one queue, and no way to ask
//                                                for another.
//   PUSH_CONSTANTS                               WGSL cannot express one.
//   POLYGON_MODE_LINE                            no fill mode in
//                                                `GPUPrimitiveState`.
//   SAMPLER_ANISOTROPY                           `maxAnisotropy` is accepted
//                                                but nothing reports a
//                                                *ceiling*, and `Limits` is
//                                                documented as what the backend
//                                                guarantees. See `limitsFor`.
//   SHADER_DEBUG_PRINTF                          no GPU-side print.
//   PRESENT_FEEDBACK, PRESENT_TIMING             the page learns nothing about
//                                                when a frame was shown beyond
//                                                `requestAnimationFrame`.
//   MESH_SHADER, TASK_SHADER                     no mesh pipeline.
//   RAY_QUERY, RAY_TRACING_PIPELINE,             no ray tracing of any kind.
//   ACCELERATION_STRUCTURE
//   DRAW_INDEX                                   WGSL has no draw-index
//                                                builtin, and no multi-draw
//                                                for one to index.
//   GPU_CLOCK                                    no member of `GPUDevice` or
//                                                `GPUQueue` reads the GPU's
//                                                clock.

/**
 * The `crcbl_hal::Features` bits a `GPUAdapter`'s or `GPUDevice`'s own
 * `features` amount to.
 *
 * BOTH KINDS, AND THE DIFFERENCE IS NOT COSMETIC. `GPUSupportedFeatures` is the
 * same shape on either, but the *sets* differ: an adapter reports what it could
 * grant and a device reports what was actually asked for and given. Reading a
 * device's caps off its adapter is how a renderer ends up selecting a path
 * against a feature the device does not have.
 *
 * @param {{ features?: ReadonlySet<string> }} source An adapter or a device.
 * @returns {bigint}
 */
export function halFeaturesFor(source) {
  let bits = CORE_FEATURES;
  const features = source.features;
  if (features) {
    for (const [name, bit] of Object.entries(FEATURE_MAP)) {
      if (features.has(name)) bits |= bit;
    }
  }
  return bits;
}

/**
 * The inverse: which `GPUFeatureName`s a `crcbl_hal::Features` word asks for,
 * and which of its bits nothing in WebGPU can ever satisfy.
 *
 * THE SAME TABLE READ BACKWARDS, deliberately — two independently written
 * mappings would agree until the day one of them was edited. Three kinds of bit
 * come out of it:
 *
 *   * bits in `CORE_FEATURES`, which core WebGPU grants with no name behind
 *     them, so they need nothing in `requiredFeatures` and are dropped here;
 *   * bits in `FEATURE_MAP`, which become their `GPUFeatureName`;
 *   * everything else — the seam's flags WebGPU has nothing behind, listed
 *     above — which come back in `unsatisfiable`.
 *
 * The caller decides what that means, and the two words in a `DeviceDesc` decide
 * it differently: for `required_features` an unsatisfiable bit fails the
 * request, and for `optional_features` it is simply not asked for.
 *
 * @param {bigint} bits
 * @returns {{ names: string[], unsatisfiable: bigint }}
 */
export function webgpuFeaturesFor(bits) {
  // Core first: those are granted whether or not anybody names them, so they
  // are satisfied rather than unsatisfiable.
  let left = bits & ~CORE_FEATURES;
  const names = [];
  for (const [name, bit] of Object.entries(FEATURE_MAP)) {
    if ((left & bit) !== 0n) {
      names.push(name);
      left &= ~bit;
    }
  }
  return { names, unsatisfiable: left };
}

/**
 * The `crcbl_hal::Features` bits a list of `GPUFeatureName`s stands for.
 *
 * `webgpuFeaturesFor` the other way round again, for the one case that needs it:
 * a required feature whose name exists but whose *adapter* does not have it. The
 * refusal has to name the same bits the request did, so that both kinds of
 * "unsupported" reach the far side in the same shape.
 *
 * @param {readonly string[]} names
 * @returns {bigint}
 */
export function featuresFromNames(names) {
  let bits = 0n;
  for (const name of names) bits |= FEATURE_MAP[name] ?? 0n;
  return bits;
}

/**
 * The bits set in `word`, as the `1 << n` indices `crcbl-hal` declares them
 * with.
 *
 * For a message a person reads. The flag *names* are `crcbl_hal::Features`'s
 * and stay there: a row per flag copied here would be a second thing
 * to keep in step for the sake of one string, and the reply carries the word
 * itself so the Rust side can print the names.
 *
 * @param {bigint} word
 * @returns {number[]}
 */
export function featureBitIndices(word) {
  const bits = [];
  for (let bit = 0n; bit < 64n; bit += 1n) {
    if ((word >> bit) & 1n) bits.push(Number(bit));
  }
  return bits;
}
