// The replayer: decoded commands in, WebGPU calls out, replies back.
//
// `gpu-stream.js` turns a frame of wasm's bytes into command objects and
// `gpu-reply.js` turns answers back into bytes; this is what sits between them
// and actually calls the browser. `gpu-transport.js` is what moves either
// buffer across the wasm seam, and this file knows nothing about that — it takes
// what `takeCommandStream` returned and produces what `putReplyStream` sends,
// so it can be driven under node against a stub `navigator.gpu` with no wasm
// instance anywhere. `web/tools/gpu-replay.mjs` does exactly that.
//
// TWO OF THE COMMANDS IT REPLAYS ASK THE BROWSER SOMETHING IT CANNOT ANSWER AT
// ONCE — the two whose answer is a promise. `EnumerateAdapters`
// calls `navigator.gpu.requestAdapter()` and answers with the whole of the
// seam's `AdapterInfo` — the browser's name for it, its features and its limits
// in the seam's vocabulary, and the documented absence for the four fields
// WebGPU has no answer for — or with the reason there is none. `RequestDevice`
// calls `requestDevice()` on the adapter that enumeration granted and answers
// with the **device's own** `DeviceCaps`, or with the reason there is no device.
// The translations live in `gpu-replay/features.js` and `gpu-replay/limits.js`
// and are where every one of those choices is argued.
//
// THE FEATURE MAPPING RUNS BOTH WAYS AND IS ONE TABLE. `halFeaturesFor` turns a
// browser's `GPUFeatureName`s into `crcbl_hal::Features` bits; `webgpuFeaturesFor`
// turns a `DeviceDesc`'s bits back into the names `requestDevice` wants. Both
// read `FEATURE_MAP` and `CORE_FEATURES`, so the pair cannot drift from each
// other — and the direction that matters for correctness is the new one:
// `requiredFeatures` fails the *whole* request if it names something the adapter
// lacks, and a HAL flag with no WebGPU name at all can never be satisfied. Such
// a flag therefore fails the request loudly rather than being dropped from the
// list, because a device that opened without something the caller declared it
// could not run without is the one outcome `required` exists to prevent.
//
// AND TWO SURFACE COMMANDS, WHICH MAKE NO ROUND TRIP AT ALL. `CreateSurface`
// looks its `canvasId` up in the canvas registry this replayer was handed —
// `SurfaceTarget::Web` is that key and nothing else — asks the canvas for its
// `webgpu` context and holds it against the surface handle; `DestroySurface`
// drops it again. Neither queues a reply, because neither has one on this
// channel: wasm allocated the handle itself and moved on, so there is nothing
// waiting to be answered. Two things about them are decisions rather than
// omissions, and each is argued where it is made: the context is deliberately
// **not** configured, and a lookup that finds no canvas throws.
//
// AND THE BUFFER PAIR, WHICH RUNS AGAINST THE DEVICE AND ANSWERS NOTHING
// EITHER. `CreateBuffer` translates a `crcbl_hal::BufferDesc` into a
// `GPUBufferDescriptor` and calls `createBuffer` on the device `RequestDevice`
// opened; `DestroyBuffer` calls `destroy()` on what it made and lets go of the
// slot. Neither queues a reply, for `CreateSurface`'s reason — wasm allocated
// the handle and moved on. The translation is `webgpuBufferUsageFor` and every
// bit WebGPU cannot express is named there.
//
// AND THE IMAGE PAIR AND THE VIEW PAIR, WHICH RUN AGAINST THE DEVICE AND THE
// IMAGE. `CreateImage` translates a `crcbl_hal::ImageDesc` into a
// `GPUTextureDescriptor` and calls `createTexture` on that same device;
// `CreateImageView` looks its image handle up in the table the first one filled
// and calls `createView` on the `GPUTexture` it finds, because a view in WebGPU
// is made by the texture rather than by the device. `DestroyImage` calls
// `destroy()`; `DestroyImageView` only lets go, because a `GPUTextureView` has
// no destroy to call. None of the four queues a reply, for `CreateSurface`'s
// reason. The translations live in `gpu-replay/usage.js` and
// `gpu-replay/format.js`, and every seam value WebGPU cannot express is named
// there — including the two whose failure has to be reported rather than
// translated: a format this device did not enable the feature for, and an image
// handle that resolves to nothing.
//
// AND THE SAMPLER PAIR, WHICH RUNS AGAINST THE DEVICE AND ANSWERS NOTHING
// EITHER. `CreateSampler` translates a `crcbl_hal::SamplerDesc` into a
// `GPUSamplerDescriptor`; `DestroySampler` only lets go, because a `GPUSampler`
// has no destroy to call. It is the descriptor with the most to decide and the
// least to check afterwards: three of its nine fields arrive as something WebGPU
// cannot hold — an address mode it has no word for, a "no limit" sentinel whose
// spelling is not an absence, and a float where it wants an integer whose
// validity depends on the filters beside it — and what comes back reports its
// `label` and nothing else. `gpu-replay/sampler.js` is where every one of those
// is argued.
//
// AND THE BIND-GROUP-LAYOUT PAIR, WHICH IS THE FIRST COMMAND CARRYING A LIST OF
// STRUCTS. `CreateBindGroupLayout` translates a `crcbl_hal::BindGroupLayoutDesc`
// into a `GPUBindGroupLayoutDescriptor` — one entry at a time, in the slice's own
// order — and calls `createBindGroupLayout` on the device; `DestroyBindGroupLayout`
// only lets go, because a `GPUBindGroupLayout` has no destroy to call either.
// Neither queues a reply, for `CreateSurface`'s reason. It is the descriptor
// whose fields WebGPU has the *least* room for: an entry's `count` and its
// `BindingFlags` describe a bindless model WebGPU does not have, two of the five
// `ShaderStages` have no `GPUShaderStage` bit, and one `BindingKind` needs a
// texture format the seam does not carry. Every one of those is refused rather
// than smoothed over, and `gpu-replay/binding.js` is where each is argued —
// including which of `check_entries`'s rules this file re-checks and which it
// leaves to the browser.
//
// SO A BUFFER THAT CANNOT BE MADE HAS NOWHERE TO BE REPORTED, and the answer is
// the seam's own: `Device::take_error`, which `crcbl_hal` documents as existing
// *for WebGPU* and which `crcbl::engine`'s `GpuContext::acquire`
// drains at the top of every frame. This replayer keeps that queue — see
// {@link DeviceErrorLog} — and everything that can go wrong with a buffer goes
// into it: the refusals this file makes before asking the browser, a
// `createBuffer` that throws, and the errors the device reports asynchronously
// through `uncapturederror`. Not a throw, and not a reply of its own; the
// `TakeError` command is what carries them across, because a reply has to name a
// sequence something is waiting on and an `uncapturederror` names nothing.
//
// AND `SurfaceCaps`, WHICH ANSWERS WITHIN THE CALL. It is the third command
// with a reply and the only one whose answer is ready immediately: WebGPU has no
// asynchronous capability query, and almost nothing it has at all — one string
// from `getPreferredCanvasFormat()`, and a handful of facts the specification
// fixes. So it queues its reply during `replay` rather than a frame later, and
// `gpu-replay/surface-caps.js` is where every field that has no browser answer
// is named as such rather than filled in with a plausible number.
// It carries no arguments, because the record depends on none — that string
// comes off `navigator.gpu` and not off a canvas — so there is nothing here to
// look up and nothing to refuse for. The one way it can fail is the browser
// naming a canvas format this seam has no `Format` for, and that is answered
// with a `SurfaceCapsFailed` reply rather than thrown, because
// `Instance::surface_caps` is how adapter selection is done and a refusal is an
// ordinary step of it rather than a reason to lose the frame.
//
// Every other command in the stream is *unimplemented*, and says so: `replay`
// throws a `ReplayError` naming the command and the sequence that carried it,
// rather than skipping it. A skipped command is a draw that never happened and a
// frame that renders almost right, which is the hardest kind of bug to see; a
// throw names the opcode the day it first arrives. Later slices fill them in.
//
// ASYNCHRONY AGAINST A SYNCHRONOUS REPLAY, WHICH IS THE WHOLE PROBLEM HERE.
// WebGPU's adapter API is a promise and the stream is replayed once per frame,
// synchronously, at the `requestAnimationFrame` boundary — the frame cannot wait
// and must not be blocked. So `replay` returns as soon as it has *started* the
// work, and the answer is queued into this replayer's `ReplyWriter` whenever the
// promise settles. It goes to wasm on whichever frame comes next, named by the
// sequence of the command that asked, which is exactly what the sequence number
// is for: a reply's position says nothing, so three frames later still names a
// command nothing else has been.
//
// Two consequences worth stating rather than discovering:
//
//   * A frame that replays an enumeration produces NO reply on that frame. The
//     caller must be willing to ask again — `hasReplies` is false and that is
//     the ordinary case, not a failure.
//   * A reply is queued exactly once per command, on every path. A promise that
//     rejected, a browser with no `navigator.gpu` at all, an adapter that
//     resolved `null`: each answers, because a dropped reply is a command wasm
//     waits on for ever.
//
// SEQUENCE NUMBERS ARE POSITIONAL ON THE WAY IN. Nothing per command is on the
// wire: the nth command's number is the buffer's `baseSequence` plus n, and it
// is computed here rather than carried, which is why `replay` takes the base
// alongside the list rather than the list alone.

import {
  MAX_DEVICE_ERRORS,
  SURFACE_CAPS_FAILURE,
  ReplyWriter,
} from './gpu-reply.js';
import {
  webgpuBindingLayoutFor,
  webgpuShaderStageFor,
} from './gpu-replay/binding.js';
import {
  createBindGroup,
  createBindGroupLayout,
  destroyBindGroup,
  destroyBindGroupLayout,
} from './gpu-replay/bind-groups.js';
import {
  BLOCK_FOOTPRINT,
  COPY_BYTES_PER_ROW_ALIGNMENT,
  DEPTH_STENCIL_COPY,
  GPU_MAP_READ,
  QUERY_RESOLVE_BUFFER_ALIGNMENT,
  QUERY_RESULT_BYTES,
  copyOrigin,
} from './gpu-replay/copy.js';
import {
  DeviceErrorLog,
  DeviceRequestError,
  ERROR_SCOPE_FILTERS,
  MAX_PENDING_ERRORS,
  MAX_REASON_CHARS,
  ReplayError,
  SurfaceCapsError,
  SurfaceError,
} from './gpu-replay/errors.js';
import { halFeaturesFor, webgpuFeaturesFor } from './gpu-replay/features.js';
import {
  attachmentPlanesFor,
  webgpuTextureAspectFor,
  webgpuTextureFormatFor,
} from './gpu-replay/format.js';
import { HandleTable } from './gpu-replay/handles.js';
import {
  halAdapterInfoFor,
  halDeviceCapsFor,
  halLimitsFor,
  requiredLimitsFor,
} from './gpu-replay/limits.js';
import { LOAD_OP, STORE_OP } from './gpu-replay/pipeline-state.js';
import {
  createComputePipeline,
  createGraphicsPipeline,
  createPipelineLayout,
  createShaderModule,
  destroyComputePipeline,
  destroyGraphicsPipeline,
  destroyPipelineLayout,
  destroyShaderModule,
} from './gpu-replay/pipelines.js';
import {
  acquireNextFrame,
  createOffscreenSurface,
  createSurface,
  createSwapchain,
  destroySurface,
  destroySwapchain,
  enumerateAdapters,
  present,
  reconfigureSwapchain,
  replyNoAdapter,
  requestDevice,
  surfaceCaps,
} from './gpu-replay/presentation.js';
import {
  createBuffer,
  createImage,
  createImageView,
  createQuerySet,
  createSampler,
  destroyBuffer,
  destroyImage,
  destroyImageView,
  destroyQuerySet,
  destroySampler,
} from './gpu-replay/resources.js';
import {
  webgpuAddressModesFor,
  webgpuMaxAnisotropyFor,
} from './gpu-replay/sampler.js';
import { webgpuAlphaModeFor } from './gpu-replay/surface-caps.js';
import {
  GPU_BUFFER_USAGE,
  webgpuBufferUsageFor,
  webgpuTextureUsageFor,
} from './gpu-replay/usage.js';

export {
  DeviceRequestError,
  HandleTable,
  ReplayError,
  SurfaceCapsError,
  SurfaceError,
  attachmentPlanesFor,
  halAdapterInfoFor,
  halDeviceCapsFor,
  halFeaturesFor,
  halLimitsFor,
  requiredLimitsFor,
  webgpuAddressModesFor,
  webgpuAlphaModeFor,
  webgpuBindingLayoutFor,
  webgpuBufferUsageFor,
  webgpuFeaturesFor,
  webgpuMaxAnisotropyFor,
  webgpuShaderStageFor,
  webgpuTextureAspectFor,
  webgpuTextureFormatFor,
  webgpuTextureUsageFor,
};

/** @typedef {import('./gpu-replay/limits.js').HalLimits} HalLimits */
/** @typedef {import('./gpu-replay/limits.js').HalAdapterInfo} HalAdapterInfo */

/**
 * Replays decoded command streams against WebGPU and collects the answers.
 *
 * One replayer for the life of a page, not one per frame: the reply buffer
 * outlives the frame that started the work, which is the point.
 */
export class Replayer {
  /**
   * Mutable state for this replayer, kept in one private object so command
   * families extracted to separate modules can receive it without exposing the
   * raw fields on the instance (where they would collide with the public
   * getters that {@link Replayer#liveObjects} walks).
   */
  #state;

  /**
   * @param {object} [options]
   * @param {GPU} [options.gpu] The `navigator.gpu` to replay against. Injected
   *   rather than reached for so the replayer can be driven under node, where
   *   there is none — and so a test can hand it one that refuses.
   * @param {{ get(canvasId: number): HTMLCanvasElement | undefined }}
   *   [options.canvases] The shell's canvas registry, injected for the same two
   *   reasons: node has no DOM to query, and a test needs to hand over one that
   *   does not have the canvas being asked for. It defaults to empty rather
   *   than to a document lookup so that constructing a replayer costs nothing
   *   and touches no DOM.
   */
  constructor({ gpu = globalThis.navigator?.gpu, canvases = new Map() } = {}) {
    this.#state = {
      /** @type {GPU | undefined} */
      gpu,
      /** @type {ReplyWriter} */
      replies: new ReplyWriter(),
      /** Whether anything has been written into `#replies` since the last clear. */
      queued: false,
      /** Commands started and not yet answered. */
      inFlight: 0,
      /**
       * The adapters this replayer has granted, indexed as it numbered them.
       *
       * A `DeviceDesc` names an `AdapterId`, and that id is a position in the list
       * `Instance::adapters` returned — so the list has to still be here when the
       * device request arrives, a frame or more later. WebGPU grants one adapter or
       * none, so this holds at most one entry.
       *
       * @type {GPUAdapter[]}
       */
      adapters: [],
      /**
       * The device this replayer opened, held for its whole life.
       *
       * Not decoration and not for later: the `GPUDevice` lives on this side of the
       * seam — wasm has an id and nothing more — so dropping the reference would
       * make it collectable while the reply says a device is open. Later slices
       * record commands against it; this one only has to keep it alive and let a
       * test see that it is the device whose capabilities were reported.
       *
       * @type {GPUDevice | null}
       */
      device: null,
      /**
       * What `GPUDevice.lost` settled with, or `null` while the device is alive.
       *
       * THE TERMINAL STATE OF THIS REPLAYER. `lost` settles once and means the
       * device is gone — every buffer, texture, pipeline and encoder made on it is
       * unusable, and nothing this replayer can do brings it back — so it is
       * recorded here rather than pushed onto the error queue and carried on from.
       * {@link Replayer#replay} reads it before every command and
       * {@link Replayer#answerLost} is what a command gets instead of being run.
       *
       * `text` is the one sentence every one of those answers carries, composed
       * once so that the loss reads identically wherever it surfaces — a command's
       * reply, a readback's failure, the `take_error` queue. It is not truncated
       * here: it is another runtime's prose like every `uncapturederror` message,
       * so it is cut where those are cut, by `putMessage` in `gpu-reply.js`, to
       * `tag::MAX_DEVICE_ERROR_BYTES` with the shared marker.
       *
       * @type {{ reason: string, message: string, text: string } | null}
       */
      lost: null,
      /**
       * What was still in the handle tables when the stream ended, or `null` while
       * it has not.
       *
       * `crcbl-vk`'s `DeviceInner::drop` keeps no such field because it has a
       * destructor to hang the report on; this side has no device teardown to
       * observe, so the wasm ABI's `__crcbl_web_gpu_stream_ended` is the event and
       * this is where the answer it produced is kept.
       *
       * **AN EMPTY ARRAY IS NOT `null` AND THE DIFFERENCE IS THE POINT.** `[]` is a
       * run that ended holding nothing — the good outcome, and the only evidence
       * anywhere that the reporter ran at all. `null` is a run that has not ended,
       * *or* one whose teardown never reached this side: a `retain` that did not
       * fire, a shim that stopped pumping, a final frame that threw part-way. Those
       * two facts read identically off the warning alone, because the warning is
       * silence in both cases, which is why `web/tools/browser-e2e.mjs` asserts on
       * this field rather than on the absence of a console line.
       *
       * @type {{ kind: string, count: number }[] | null}
       */
      teardown: null,
      /**
       * The canvases a `CreateSurface` may name, by the key it names them with.
       *
       * `SurfaceTarget::Web` is "an integer key into the shell's JS-side canvas
       * registry" and nothing else — no string crosses the wasm boundary — so this
       * is that registry, and the lookup is the whole of resolving a surface
       * target.
       *
       * @type {{ get(canvasId: number): HTMLCanvasElement | undefined }}
       */
      canvases,
      /**
       * The `GPUCanvasContext` behind each live surface.
       *
       * One flat table for this resource kind, which is what `crcbl-webgpu`'s crate
       * docs require: handles are typed and each kind's indexes are its own, so a
       * single table shared across kinds would let a buffer and a surface holding
       * the same index stand on each other. {@link HandleTable} is that table, and
       * is the same one {@link Replayer#buffers} uses.
       *
       * @type {HandleTable<GPUCanvasContext>}
       */
      surfaces: new HandleTable(),
      /**
       * What each live swapchain handle configured.
       *
       * A table of its own for {@link Replayer#surfaces}'s reason — a swapchain
       * handle and a surface handle can carry identical bits. An entry is one of two
       * shapes, told apart by which field it carries:
       *
       *   * A CANVAS swapchain is `{ context, format }` — the configured
       *     `GPUCanvasContext` and the `GPUTextureFormat` string it was configured
       *     with, so `AcquireNextFrame` can call `getCurrentTexture` and
       *     `DestroySwapchain` can `unconfigure`. The format is kept beside the
       *     context because a canvas reports no way back to what it was configured
       *     with.
       *   * An OFFSCREEN swapchain is `{ ring, index, format }` — the owned ring of
       *     `GPUTexture`s that replaces the canvas's `getCurrentTexture`, the
       *     next-frame cursor into it, and the format the ring was allocated with.
       *     Destroying it destroys the textures rather than unconfiguring a context.
       *
       * @type {HandleTable<{ context: GPUCanvasContext, format: string } |
       *   { ring: GPUTexture[], index: number, format: string }>}
       */
      swapchains: new HandleTable(),
      /**
       * The `GPUBuffer` behind each live buffer handle.
       *
       * {@link Replayer#surfaces}'s twin in every respect, including the one that
       * matters: it is a table of its own rather than a share of that one, because
       * a buffer handle and a surface handle can carry identical bits.
       *
       * @type {HandleTable<GPUBuffer>}
       */
      buffers: new HandleTable(),
      /**
       * The `GPUTexture` behind each live image handle.
       *
       * {@link Replayer#buffers}'s twin, and a table of its own for that one's
       * reason — but with a second job the other two do not have: a
       * `CreateImageView` **looks its image up here**, because WebGPU makes a view
       * from the texture rather than from the device. So this is the one of these
       * tables a command reads rather than only writes, and a lookup that finds
       * nothing is a failure with somewhere to go rather than a `undefined` to carry
       * on past.
       *
       * @type {HandleTable<GPUTexture>}
       */
      images: new HandleTable(),

      /**
       * Every texture that belongs to a swapchain rather than to a handle.
       *
       * `crcbl-vk` carries the same fact as a `swapchain_owned` flag on its image
       * entries, and for the same reason: an acquired frame is filed under a handle
       * the engine minted, but the object behind it is **borrowed** — a canvas
       * texture the browser expires by itself, or one slot of an offscreen ring
       * this replayer will hand out again a few frames later. A `DestroyImage`
       * naming one of those may forget the handle and must not call `destroy()`:
       * doing it to a ring slot wrecks the ring, which the engine goes on drawing
       * into.
       *
       * A `WeakSet` because membership is a property of the texture and outlives
       * every handle that ever named it, and because a canvas hands out a fresh
       * texture per frame — a set that kept them would be the leak this exists to
       * help stop.
       *
       * @type {WeakSet<GPUTexture>}
       */
      swapchainImages: new WeakSet(),
      /**
       * The `GPUTextureView` behind each live image-view handle.
       *
       * Its own table rather than a share of {@link Replayer#images}, for the reason
       * every table here is its own: a view handle and its image's handle are
       * genuinely allowed to carry identical bits, and the fixture's own do.
       *
       * @type {HandleTable<GPUTextureView>}
       */
      imageViews: new HandleTable(),
      /**
       * Which depth and stencil planes each live `GPUTextureView` presents, for
       * {@link attachmentPlanesFor}'s rule.
       *
       * **KEYED ON THE VIEW OBJECT RATHER THAN ON ITS HANDLE**, which is what makes
       * this a record and not a second table to keep in step with
       * {@link Replayer#imageViews}: two `HandleTable`s written by the same creates
       * and read by the same destroys are two chances to forget one, and what they
       * would disagree about — whether an attachment has a stencil plane — is
       * silently wrong rather than loud. A `WeakMap` cannot drift: the planes are
       * filed against the view itself, at the one moment the format and aspect are
       * both in hand, and they go when it does.
       *
       * Every path that files a view files its planes, so a view found in
       * {@link Replayer#imageViews} and missing here is this class's own bug, and
       * `#beginRenderPass` says so rather than guessing.
       *
       * @type {WeakMap<GPUTextureView, { depth: boolean, stencil: boolean }>}
       */
      viewPlanes: new WeakMap(),
      /**
       * The `GPUSampler` behind each live sampler handle.
       *
       * Its own table for the reason every table here is its own, and the probe's
       * handles make the case concrete: `PROBE_SAMPLER` carries the same eight bytes
       * as `PROBE_IMAGE`, `PROBE_IMAGE_VIEW`, `PROBE_BUFFER` and `PROBE_SURFACE`,
       * deliberately, so five kinds share one index and one generation and only the
       * opcode says which of these tables an id belongs to.
       *
       * @type {HandleTable<GPUSampler>}
       */
      samplers: new HandleTable(),
      /**
       * The `GPUBindGroupLayout` behind each live layout handle.
       *
       * Its own table for the reason every table here is its own, and this is the
       * kind that will be *read* next: a `GPUBindGroup` is made against a layout, so
       * this is the second table a later command looks something up in — as
       * {@link Replayer#images} already is for a view.
       *
       * @type {HandleTable<GPUBindGroupLayout>}
       */
      bindGroupLayouts: new HandleTable(),
      /**
       * The `GPUBindGroup` behind each live bind-group handle.
       *
       * Its own table for the reason every table here is its own — and the kind that
       * *reads* the most: a `CreateBindGroup` looks its layout up in
       * {@link Replayer#bindGroupLayouts} and each of its entries up in
       * {@link Replayer#buffers}, {@link Replayer#imageViews} or
       * {@link Replayer#samplers}, so a bind group's handle and every handle it names
       * may all carry identical bits and only the opcode and the entry's discriminant
       * say which table each indexes.
       *
       * @type {HandleTable<GPUBindGroup>}
       */
      bindGroups: new HandleTable(),
      /**
       * The `GPUShaderModule` behind each live shader-module handle.
       *
       * Its own table for the reason every table here is its own: a shader-module
       * handle is genuinely allowed to carry the same eight bytes as a buffer's or a
       * sampler's, and the probe's `PROBE_SHADER_MODULE` deliberately does. It holds
       * only the modules built from WGSL — the one artifact a browser consumes —
       * because a module carrying no WGSL is refused before there is anything to file.
       *
       * @type {HandleTable<GPUShaderModule>}
       */
      shaderModules: new HandleTable(),
      /**
       * The `GPUPipelineLayout` behind each live pipeline-layout handle.
       *
       * Its own table for the reason every table here is its own, and — like
       * {@link Replayer#bindGroupLayouts} — a table a later command *reads*: a
       * pipeline layout is the resource layout a pipeline is built against, so a
       * graphics or compute pipeline (a later slice) looks its layout up here. It is
       * also the second kind to read one, since a `CreatePipelineLayout` looks each
       * of its own set handles up in {@link Replayer#bindGroupLayouts}.
       *
       * @type {HandleTable<GPUPipelineLayout>}
       */
      pipelineLayouts: new HandleTable(),
      /**
       * The `GPUComputePipeline` behind each live compute-pipeline handle.
       *
       * Its own table for the reason every table here is its own — a compute-pipeline
       * handle is allowed to carry the same eight bytes as a buffer's or a shader
       * module's, and the probe's `PROBE_COMPUTE_PIPELINE` deliberately does. It is
       * the first creation to resolve handles into *two* other tables: a
       * `CreateComputePipeline` looks its layout up in {@link Replayer#pipelineLayouts}
       * and its compute module up in {@link Replayer#shaderModules}.
       *
       * @type {HandleTable<GPUComputePipeline>}
       */
      computePipelines: new HandleTable(),
      /**
       * Graphics (render) pipelines, by handle.
       *
       * Its own table for {@link Replayer#computePipelines}'s reason — a handle
       * carries no kind — and the one whose creation reads the most other tables: a
       * `CreateGraphicsPipeline` resolves its layout out of
       * {@link Replayer#pipelineLayouts} and both its vertex and fragment modules out
       * of {@link Replayer#shaderModules}. The probe's `PROBE_GRAPHICS_PIPELINE`
       * carries the same bits as its layout and its module deliberately.
       *
       * @type {HandleTable<GPURenderPipeline>}
       */
      graphicsPipelines: new HandleTable(),
      /**
       * Finished command buffers, filed by {@link Replayer#finish} at the handle
       * wasm allocated and resolved by {@link Replayer#submit}. Its own table for
       * {@link Replayer#computePipelines}'s reason — a handle carries no kind.
       *
       * @type {HandleTable<GPUCommandBuffer>}
       */
      commandBuffers: new HandleTable(),
      /**
       * In-flight readbacks, filed by {@link Replayer#requestReadback} at the handle
       * wasm allocated. Each entry is
       * `{ buffer, offset, size, state, bytes, reason, abandoned }`: `state` is
       * `'mapping'` until `mapAsync` settles and `'ready'` or `'failed'` after,
       * `bytes` is the copied-out `Uint8Array` a `PollReadback` answers with, and
       * `reason` is the text it answers with instead when the map settled the wrong
       * way. A request this replayer refused outright is filed `'failed'` with no
       * `buffer` at all — the browser was never asked.
       *
       * `abandoned` is set by {@link Replayer#destroyReadback} and read by the map's
       * own handlers, which is the one piece of this state that outlives the entry:
       * the entry leaves the table on the destroy while the promise it belongs to is
       * still to settle, and the handlers hold their own reference to it.
       *
       * **Not the persistent-object tables' shape**, which is the whole reason it is
       * separate: those hold a browser object for the frames between its create and
       * its destroy, and this holds transient poll state that a `mapAsync` promise
       * mutates a turn of the event loop later.
       *
       * @type {HandleTable<{ buffer: GPUBuffer | null, offset: number, size: number, state: 'mapping' | 'ready' | 'failed', bytes: Uint8Array | null, reason: string | null, abandoned: boolean }>}
       */
      readbacks: new HandleTable(),
      /**
       * The `GPUQuerySet` behind each live query-set handle, and how many queries it
       * holds.
       *
       * Its own table for the reason every table here is its own — a handle carries
       * no kind — and one that four later commands *read*: the reset, the resolve,
       * the direct read and the destroy all name a set. The `count` is kept beside
       * the object because `GPUQuerySet.count` is the number the browser was asked
       * for and every range this replayer refuses is refused against it: WebGPU
       * would report an out-of-range resolve out of band, a frame later and
       * attributed to nothing.
       *
       * @type {HandleTable<{ set: GPUQuerySet, count: number }>}
       */
      querySets: new HandleTable(),
      /**
       * The encoder recording commands right now, or `null` between a
       * {@link Replayer#finish} and the next {@link Replayer#createCommandEncoder}.
       *
       * **Implicit-current, not named by a handle**, because `crcbl-hal`'s recording
       * methods name no encoder — a `Box<dyn CommandEncoder>` records into itself —
       * and this stream keeps that model. A `BeginRenderPass`, a `CopyImageToBuffer`
       * or a `Finish` with none open is a malformed stream routed to the error
       * queue, not a throw.
       *
       * @type {GPUCommandEncoder | null}
       */
      currentEncoder: null,
      /**
       * The render pass open on {@link #currentEncoder}, or `null`. Set by
       * {@link Replayer#beginRenderPass} and cleared by
       * {@link Replayer#endRenderPass}.
       *
       * @type {GPURenderPassEncoder | null}
       */
      currentPass: null,
      /**
       * The compute pass open on {@link #currentEncoder}, or `null`. Set by
       * {@link Replayer#beginComputePass} and cleared by
       * {@link Replayer#endComputePass}. Its own field beside {@link #currentPass}
       * because a compute pass and a render pass are distinct WebGPU objects with
       * distinct methods, and {@link Replayer#bindGroup} routes to whichever is open.
       *
       * @type {GPUComputePassEncoder | null}
       */
      currentComputePass: null,
      /**
       * The scope each open debug region was pushed onto, innermost last.
       *
       * **The objects, not the labels**, and that is the whole reason this exists.
       * `pushDebugGroup` lives on the command encoder AND on both pass encoders, and
       * the three keep independent group stacks — so a region opened on the encoder
       * and closed after a render pass has begun must still pop the *encoder*.
       * Resolving the scope again at pop time would pop the pass instead, leaving
       * one stack unbalanced and the other short, and WebGPU refuses the whole
       * `finish()` over an unbalanced group.
       *
       * Emptied whenever the implicit-current encoder goes away — a region left open
       * on a finished encoder has nothing left to pop.
       *
       * @type {Array<GPUCommandEncoder | GPURenderPassEncoder | GPUComputePassEncoder>}
       */
      debugGroups: [],
      /**
       * Errors the device reported out of band, oldest first, with a cursor for
       * each of the two things that read them — see {@link DeviceErrorLog}.
       *
       * @type {DeviceErrorLog}
       */
      errors: new DeviceErrorLog(),
    };
  }

  /** Whether there is at least one reply waiting to go to wasm. */
  get hasReplies() {
    return this.#state.queued;
  }

  /** How many commands have been started and not yet answered. */
  get inFlight() {
    return this.#state.inFlight;
  }

  /** The device this replayer opened, or `null` if none has opened. */
  get device() {
    return this.#state.device;
  }

  /**
   * The surfaces that are live right now.
   *
   * The live table rather than a copy, as `device` hands back the real device:
   * later slices read it to find the context a present or a swapchain names.
   * For now the only readers are a test and the browser gate, and what they are
   * there to see is the pair of things a surface command has to get right —
   * that a `CreateSurface` resolved the canvas its `canvasId` named, and that a
   * `DestroySurface` let go of it.
   *
   * @type {HandleTable<GPUCanvasContext>}
   */
  get surfaces() {
    return this.#state.surfaces;
  }

  /**
   * The swapchains that are configured right now, on {@link Replayer#surfaces}'s
   * terms. Each entry is the `{ context, format }` `CreateSwapchain` filed.
   *
   * @type {HandleTable<{ context: GPUCanvasContext, format: string }>}
   */
  get swapchains() {
    return this.#state.swapchains;
  }

  /**
   * The buffers that are live right now, on {@link Replayer#surfaces}'s terms.
   *
   * @type {HandleTable<GPUBuffer>}
   */
  get buffers() {
    return this.#state.buffers;
  }

  /**
   * The query sets that are live right now, on the same terms — each the
   * `{ set, count }` {@link createQuerySet} filed.
   *
   * @type {HandleTable<{ set: GPUQuerySet, count: number }>}
   */
  get querySets() {
    return this.#state.querySets;
  }

  /**
   * The images that are live right now, on {@link Replayer#surfaces}'s terms.
   *
   * @type {HandleTable<GPUTexture>}
   */
  get images() {
    return this.#state.images;
  }

  /**
   * The image views that are live right now, on the same terms.
   *
   * @type {HandleTable<GPUTextureView>}
   */
  get imageViews() {
    return this.#state.imageViews;
  }

  /**
   * The samplers that are live right now, on the same terms.
   *
   * **The only thing a reader can learn about one of these**, beyond that it is
   * there: a `GPUSampler` reports its `label` and nothing else, so the browser
   * gate's evidence is this table's contents and the device's error queue rather
   * than anything read back off the object.
   *
   * @type {HandleTable<GPUSampler>}
   */
  get samplers() {
    return this.#state.samplers;
  }

  /**
   * The bind-group layouts that are live right now, on the same terms.
   *
   * **A `GPUBindGroupLayout` reports its `label` and nothing else** — not its
   * entries, not their bindings, not their visibility — so this table's contents
   * and the device's error queue are the whole of what a reader can learn, as
   * they are for a sampler. What the descriptor was is checkable only before it
   * is handed over, which is what `web/tools/gpu-replay.mjs` does.
   *
   * @type {HandleTable<GPUBindGroupLayout>}
   */
  get bindGroupLayouts() {
    return this.#state.bindGroupLayouts;
  }

  /**
   * The bind groups that are live right now, on the same terms.
   *
   * **A `GPUBindGroup` reports its `label` and nothing else** — not its layout,
   * not its entries — so this table's contents and the device's error queue are
   * the whole of what a reader can learn, as they are for a sampler and a layout.
   * What the descriptor bound is checkable only before it is handed over, which is
   * what `web/tools/gpu-replay.mjs` does.
   *
   * @type {HandleTable<GPUBindGroup>}
   */
  get bindGroups() {
    return this.#state.bindGroups;
  }

  /**
   * The shader modules that are live right now, on {@link Replayer#surfaces}'s
   * terms.
   *
   * **A `GPUShaderModule` reports its `label`, and — unlike a sampler or a
   * layout — one thing more that matters here: `getCompilationInfo()`**, because
   * a shader module is where compilation happens. So this table's contents, the
   * device's error queue, and that async report are what a reader can learn.
   * `web/tools/browser-e2e.mjs` reads the compilation info; `web/tools/gpu-replay.mjs`
   * proves the descriptor against a stub.
   *
   * @type {HandleTable<GPUShaderModule>}
   */
  get shaderModules() {
    return this.#state.shaderModules;
  }

  /**
   * The pipeline layouts that are live right now, on {@link Replayer#surfaces}'s
   * terms.
   *
   * **A `GPUPipelineLayout` reports its `label` and nothing else** — not its
   * bind-group layouts, not its push-constant ranges (WebGPU has none) — so this
   * table's contents and the device's error queue are the whole of what a reader
   * can learn, as they are for a sampler, a bind-group layout and a bind group.
   * What the descriptor was is checkable only before it is handed over, which is
   * what `web/tools/gpu-replay.mjs` does.
   *
   * @type {HandleTable<GPUPipelineLayout>}
   */
  get pipelineLayouts() {
    return this.#state.pipelineLayouts;
  }

  /**
   * The compute pipelines that are live right now, on {@link Replayer#surfaces}'s
   * terms.
   *
   * **A `GPUComputePipeline` reports its `label` and — unlike a layout — one thing
   * more that matters here: `getBindGroupLayout(n)`**, the derived layout only a
   * genuinely-built pipeline can answer, because a pipeline is where the shader
   * and its layout are validated against each other. So this table's contents,
   * that call, and the device's error queue are what a reader can learn.
   * `web/tools/browser-e2e.mjs` reads `getBindGroupLayout`; `web/tools/gpu-replay.mjs`
   * proves the descriptor against a stub.
   *
   * @type {HandleTable<GPUComputePipeline>}
   */
  get computePipelines() {
    return this.#state.computePipelines;
  }

  /**
   * The graphics (render) pipelines that are live right now, on
   * {@link Replayer#surfaces}'s terms.
   *
   * **A `GPURenderPipeline` reports its `label` and — like a compute pipeline —
   * `getBindGroupLayout(n)`**, the derived layout only a genuinely-built pipeline
   * can answer, because a pipeline is where the shaders and their layout are
   * validated against each other. So this table's contents, that call, and the
   * device's error queue are what a reader can learn.
   * `web/tools/browser-e2e.mjs` reads `getBindGroupLayout`; `web/tools/gpu-replay.mjs`
   * proves the descriptor against a stub.
   *
   * @type {HandleTable<GPURenderPipeline>}
   */
  get graphicsPipelines() {
    return this.#state.graphicsPipelines;
  }

  /**
   * Finished command buffers, keyed by the handle wasm allocated.
   *
   * @type {HandleTable<GPUCommandBuffer>}
   */
  get commandBuffers() {
    return this.#state.commandBuffers;
  }

  /**
   * In-flight readbacks, keyed by the handle wasm allocated — the poll state a
   * `PollReadback` answers from, not a browser object. The browser gate reads
   * the ready entry's `bytes` to prove the clear colour reached memory.
   *
   * @type {HandleTable<{ buffer: GPUBuffer, offset: number, size: number, state: string, bytes: Uint8Array | null }>}
   */
  get readbacks() {
    return this.#state.readbacks;
  }

  /**
   * Every kind this replayer is still holding objects of, with how many, the
   * biggest first.
   *
   * `crcbl-vk`'s `DeviceInner::drop` seen from this side, and built for the
   * same reader: a caller that took something and never let go of it, named by
   * kind because a bare count says something leaked and nothing about where to
   * look. The counts are the tables' own {@link HandleTable#size} read at the
   * moment of the call — there is no second ledger to fall out of step with
   * them, which is the failure a hand-kept tally of creates minus destroys has.
   *
   * **THE KINDS COME FROM THE GETTERS RATHER THAN FROM A LIST WRITTEN HERE**,
   * and that is the whole design. A list of the tables would be a second thing
   * to remember to add to, and the way it fails — a kind quietly missing from
   * every count — reads as "nothing leaked" rather than as a mistake. So this
   * asks the prototype instead: every accessor on it is called, and the ones
   * that answer a {@link HandleTable} are the kinds. A table reachable through
   * a getter is therefore counted by construction, and the only table this
   * cannot see is one no reader can see either.
   *
   * `kind` IS THE PROPERTY NAME, not prose — `imageViews` rather than "image
   * view" — because it is what a reader types next: `replayer.imageViews` in a
   * console, or `crcbl.gpu.replayer.imageViews` on a demo page, is the step
   * after reading the count, and a prettier noun would have to be translated
   * back before it could be used.
   *
   * **KINDS WEBGPU HAS NO `destroy()` FOR ARE COUNTED LIKE THE REST** — views,
   * samplers, bind groups and their layouts, shader modules, pipeline layouts,
   * pipelines. A `GPUTextureView` is collected when the last reference to it
   * goes, so nothing is *lost* by holding one; but this table IS the last
   * reference, and it is held because a stream created the object and never
   * said it was finished with it. That is the same fact about the caller as a
   * leaked buffer, differing only in what it costs, and a reader chasing an
   * unbounded table needs to see it. What the count means is therefore "still
   * held", and whether a given kind's entry also costs device memory is the
   * kind's own question.
   *
   * @returns {{ kind: string, count: number }[]}
   */
  liveObjects() {
    /** @type {{ kind: string, count: number }[]} */
    const held = [];
    for (const [kind, descriptor] of Object.entries(
      Object.getOwnPropertyDescriptors(Replayer.prototype)
    )) {
      if (typeof descriptor.get !== 'function') continue;
      const table = descriptor.get.call(this);
      if (!(table instanceof HandleTable) || table.size === 0) continue;
      held.push({ kind, count: table.size });
    }
    // Biggest first, because the biggest is the one that is growing; ties by
    // name so that two runs of the same page print the same line.
    held.sort((a, b) => b.count - a.count || (a.kind < b.kind ? -1 : 1));
    return held;
  }

  /**
   * What {@link Replayer#liveObjects} answered when the stream ended, or `null`
   * while it has not ended.
   *
   * The reporter's receipt. An empty array is a run that finished holding
   * nothing; `null` is a run that has not finished — or one whose teardown never
   * arrived here at all, which is the failure a reader of the console warning
   * cannot tell from success, since both are silence. See the field's own docs.
   *
   * @type {{ kind: string, count: number }[] | null}
   */
  get teardownReport() {
    return this.#state.teardown;
  }

  /**
   * How many out-of-band errors this file's own callers have not taken yet.
   *
   * The gate's cursor, not the engine's: a `TakeError` carrying errors to wasm
   * leaves this number where it was, because the two readers drain the same log
   * independently — see {@link DeviceErrorLog}.
   */
  get pendingErrors() {
    return this.#state.errors.pending('gate');
  }

  /**
   * The oldest error the device reported out of band that *this file's callers*
   * have not taken, or `null`.
   *
   * `crcbl_hal::Device::take_error` seen from this side, and named for it: each
   * error is reported once to each reader — taking it clears it for that reader
   * — and `crcbl::engine`'s `GpuContext::acquire` drains it at the
   * top of every frame. That draining now happens: a `TakeError` command carries
   * the same messages to wasm through {@link Replayer#takeErrorCommand}, on a
   * cursor of its own, so `web/tools/gpu-replay.mjs` and the browser gate go on
   * seeing every error the engine also sees.
   *
   * **WHY A QUEUE AND NOT A THROW OR A REPLY.** A `CreateBuffer` that cannot be
   * honoured has nowhere else to go, and the two alternatives are both wrong
   * here rather than merely worse:
   *
   *   * A throw, as {@link createSurface} makes for a canvas it cannot resolve,
   *     abandons the rest of the frame — every command after the create,
   *     including the draws that would have used it. That is right for a
   *     surface, which fails once at start-up because a *page* is misconfigured
   *     and which a person fixes by changing the canvas id; it is wrong for a
   *     buffer, which fails mid-frame because a *device* ran out of room or was
   *     asked for something invalid, and which WebGPU itself does not report by
   *     throwing at all: `createBuffer` hands back a `GPUBuffer` and the reason
   *     arrives later on the device's error channel.
   *   * A reply *of its own* would name a sequence nothing is waiting on.
   *     Identity here is positional — wasm allocated the handle and moved on —
   *     so no wait is registered, and `crcbl-webgpu`'s reader turns a reply for
   *     an unawaited sequence into a `DecodeError::UnexpectedSequence` that
   *     refuses the *whole frame's* replies, stranding every other answer in it.
   *     That is why the errors leave on the back of a command that *asks* for
   *     them, whose sequence something is waiting on by construction, rather
   *     than at the moment they happen.
   *
   * The last of these to come out, once the queue has been emptied, is a
   * synthesised line naming how many were refused for want of room — so a page
   * that produced more than {@link MAX_PENDING_ERRORS} learns that it did
   * rather than being told the first few were all there was.
   *
   * @returns {string | null}
   */
  takeError() {
    return this.#state.errors.take('gate');
  }

  /**
   * What the device was lost with, or `null` while it is alive.
   *
   * The one way to see a loss that was **not** a failure: a device destroyed
   * deliberately is recorded here and deliberately kept off the error queue, so
   * {@link Replayer#pendingErrors} says nothing about it and only this does.
   * `web/tools/gpu-replay.mjs` reads it to tell that case from a driver's.
   *
   * @returns {{ reason: string, message: string, text: string } | null}
   */
  get lost() {
    return this.#state.lost;
  }

  /**
   * The encoded replies, header included, as a view over the writer's buffer.
   *
   * Hand it to `putReplyStream` in `gpu-transport.js`; call {@link clear} only
   * once that returned `true`. A `false` is "not now", and the same bytes are
   * offered again next frame — discarding them there is the one unrecoverable
   * bug this channel can have.
   */
  get replies() {
    return this.#state.replies.bytes;
  }

  /** Drops the queued replies. Only after wasm has taken them. */
  clear() {
    this.#state.replies.clear();
    this.#state.queued = false;
  }

  /**
   * Executes one frame's worth of commands.
   *
   * Synchronous: it returns once every command has been executed or started,
   * never once they have finished. Nothing here awaits, and nothing blocks the
   * frame.
   *
   * A frame whose `streamEnded` is true is the run's last, and this is where
   * that is acted on — see {@link Replayer#reportTeardown}.
   *
   * @param {{ baseSequence: bigint, commands: object[], streamEnded?: boolean }} frame What
   *   `takeCommandStream` returned. `null` is accepted and does nothing, which
   *   is what that function answers when no channel is installed.
   * @throws {ReplayError} On the first command this replayer cannot execute.
   *   The commands before it have already run, which is the same position a
   *   backend is in when a call fails part-way through a frame.
   * @throws {SurfaceError} On a `CreateSurface` whose canvas this page does not
   *   have, which is a command that ran and failed rather than one with no
   *   implementation. See that class for why it is not swallowed.
   */
  replay(frame) {
    if (frame === null || frame === undefined) return;
    const { baseSequence, commands } = frame;
    // A frame that carries nothing is not scoped. The pump runs on every
    // animation frame of every page and almost every one of them finds an empty
    // stream, so scoping here would be a stack push, a pop and a round trip to
    // the GPU process sixty times a second to ask about commands that were
    // never issued.
    if (commands.length > 0) {
      // THE SCOPES ARE OPENED BEFORE THE FIRST COMMAND AND CLOSED AFTER THE
      // LAST, WHICH IS WHAT MAKES THE ATTRIBUTION A SEQUENCE RANGE. See
      // {@link Replayer#openErrorScopes}. `null` means this flush is unscoped —
      // no device yet, or a device that is already lost — and its errors reach
      // the `uncapturederror` listener as they always have.
      const scoped = this.#openErrorScopes();
      try {
        this.#replayEach(baseSequence, commands);
      } finally {
        // IN A `finally` BECAUSE THE SCOPE STACK IS THE DEVICE'S, NOT THIS
        // CALL'S. `replay` throws on a `ReplayError` and on a `SurfaceError`,
        // and a throw that left three scopes pushed would leave them there for
        // the life of the page — every later flush nesting three more, and every
        // one of those capturing errors nothing will ever pop.
        if (scoped !== null) {
          this.#closeErrorScopes(scoped, baseSequence, commands.length);
        }
      }
    }
    // AFTER THE COMMANDS AND NOT BEFORE: this frame is the teardown, so its own
    // destroys are what empty the tables, and counting first would name every
    // object the run cleaned up correctly. Deliberately outside the `try` above
    // as well — a frame that threw part-way left destroys unrun, and blaming the
    // engine for what the throw stranded is worse than saying nothing.
    if (frame.streamEnded) this.#reportTeardown();
  }

  /**
   * Says what this replayer is still holding now that the stream has ended.
   *
   * **`crcbl-vk`'s `DeviceInner::drop` warning, from the other side of the
   * seam, and worded identically on purpose.** `crcbl-vk`, `crcbl-dx12` and
   * `crcbl-mtl` each log `N object(s) still alive at device teardown (…)` from
   * their device's destructor, and their e2e runners fail the run on that
   * literal substring. `crcbl-webgpu` is a command stream with no pools to warn
   * about — but these handle tables are where the objects that stream created
   * actually live, so this is where the same question has an answer, and the
   * line is spelled the same way so that one grep covers all four backends.
   *
   * The kinds are {@link Replayer#liveObjects}'s own, which are property names
   * rather than prose — `textures`, not "texture" — because they are what a
   * reader types next: `crcbl.gpu.replayer.textures` in a console is the step
   * after reading the count.
   *
   * **ONCE, NOT ONCE A FRAME.** The `#teardown` guard is what makes that true
   * of this method; the ABI makes it true anyway, since a channel that has been
   * let go answers a length of zero and `takeCommandStream` stops returning
   * frames at all. Both, because a reporter that repeats is how a diagnostic
   * stops being read.
   */
  #reportTeardown() {
    if (this.#state.teardown !== null) return;
    const held = this.liveObjects();
    this.#state.teardown = held;
    if (held.length === 0) return;
    const total = held.reduce((sum, entry) => sum + entry.count, 0);
    const named = held.map(({ kind, count }) => `${count} ${kind}`).join(', ');
    // `console.warn` for the reason `storage.js` and `audio.js` use it: it is
    // what the page's log carries and what `web/tools/browser-e2e.mjs` records
    // through `Runtime.consoleAPICalled`. The prefix is the crate's name, as the
    // other three backends' lines carry theirs.
    console.warn(
      `crcbl-webgpu: ${total} object(s) still alive at device teardown (${named})`
    );
  }

  /**
   * Executes the commands of one frame, in order, dispatching each to its
   * handler.
   *
   * The whole of what {@link Replayer#replay} used to be, split out so that the
   * error scopes wrapping it can be closed in a `finally` — the pair has to
   * balance whichever way this returns, and a `try` around two hundred lines of
   * `switch` says less about what is guarded than a `try` around one call.
   *
   * @param {bigint} baseSequence
   * @param {object[]} commands
   */
  #replayEach(baseSequence, commands) {
    for (let i = 0; i < commands.length; i += 1) {
      // Positional, and wrapped to 64 bits for the reason the decoders wrap:
      // the base came off the wire, so a buffer declaring the largest possible
      // number must not produce a sequence outside the range it is typed as.
      const sequence = BigInt.asUintN(64, baseSequence + BigInt(i));
      const command = commands[i];
      // THE TERMINAL STATE, CHECKED ONCE RATHER THAN IN EVERY HANDLER. A lost
      // device serves nothing, so running the handler would only produce a
      // second failure naming whichever call happened to touch the corpse —
      // `createBuffer` reporting an allocation failure on a GPU with two spare
      // gigabytes, a `mapAsync` reporting an `AbortError` — and leave whoever
      // reads it looking for a cause in the wrong place.
      if (this.#state.lost !== null) {
        this.#answerLost(sequence, command);
        continue;
      }
      switch (command.name) {
        case 'EnumerateAdapters':
          enumerateAdapters(this.#state, sequence);
          break;
        case 'RequestDevice':
          requestDevice(this.#state, sequence, command, (info) =>
            this.#loseDevice(info)
          );
          break;
        case 'CreateSurface':
          createSurface(this.#state, sequence, command);
          break;
        case 'CreateOffscreenSurface':
          createOffscreenSurface(this.#state, command);
          break;
        case 'DestroySurface':
          destroySurface(this.#state, command);
          break;
        case 'CreateBuffer':
          createBuffer(this.#state, sequence, command);
          break;
        case 'DestroyBuffer':
          destroyBuffer(this.#state, command);
          break;
        case 'CreateImage':
          createImage(this.#state, sequence, command);
          break;
        case 'DestroyImage':
          destroyImage(this.#state, command);
          break;
        case 'CreateImageView':
          createImageView(this.#state, sequence, command);
          break;
        case 'DestroyImageView':
          destroyImageView(this.#state, command);
          break;
        case 'CreateSampler':
          createSampler(this.#state, sequence, command);
          break;
        case 'DestroySampler':
          destroySampler(this.#state, command);
          break;
        case 'CreateBindGroupLayout':
          createBindGroupLayout(this.#state, sequence, command);
          break;
        case 'DestroyBindGroupLayout':
          destroyBindGroupLayout(this.#state, command);
          break;
        case 'CreateBindGroup':
          createBindGroup(this.#state, sequence, command);
          break;
        case 'DestroyBindGroup':
          destroyBindGroup(this.#state, command);
          break;
        case 'CreateShaderModule':
          createShaderModule(this.#state, sequence, command);
          break;
        case 'DestroyShaderModule':
          destroyShaderModule(this.#state, command);
          break;
        case 'CreatePipelineLayout':
          createPipelineLayout(this.#state, sequence, command);
          break;
        case 'DestroyPipelineLayout':
          destroyPipelineLayout(this.#state, command);
          break;
        case 'CreateComputePipeline':
          createComputePipeline(this.#state, sequence, command);
          break;
        case 'DestroyComputePipeline':
          destroyComputePipeline(this.#state, command);
          break;
        case 'CreateGraphicsPipeline':
          createGraphicsPipeline(this.#state, sequence, command);
          break;
        case 'DestroyGraphicsPipeline':
          destroyGraphicsPipeline(this.#state, command);
          break;
        case 'SurfaceCaps':
          surfaceCaps(this.#state, sequence);
          break;
        case 'CreateSwapchain':
          createSwapchain(this.#state, sequence, command);
          break;
        case 'AcquireNextFrame':
          acquireNextFrame(this.#state, sequence, command);
          break;
        case 'Present':
          present(this.#state, sequence, command);
          break;
        case 'DestroySwapchain':
          destroySwapchain(this.#state, command);
          break;
        case 'ReconfigureSwapchain':
          reconfigureSwapchain(this.#state, sequence, command);
          break;
        case 'CreateCommandEncoder':
          this.#createCommandEncoder(sequence, command);
          break;
        case 'BeginDebugLabel':
          this.#beginDebugLabel(sequence, command);
          break;
        case 'EndDebugLabel':
          this.#endDebugLabel(sequence);
          break;
        case 'InsertDebugMarker':
          this.#insertDebugMarker(sequence, command);
          break;
        case 'BeginRenderPass':
          this.#beginRenderPass(sequence, command);
          break;
        case 'EndRenderPass':
          this.#endRenderPass(sequence);
          break;
        case 'BindGraphicsPipeline':
          this.#bindGraphicsPipeline(sequence, command);
          break;
        case 'BindGroup':
          this.#bindGroup(sequence, command);
          break;
        case 'PushConstants':
          this.#pushConstants(sequence, command);
          break;
        case 'SetViewport':
          this.#setViewport(sequence, command);
          break;
        case 'SetScissor':
          this.#setScissor(sequence, command);
          break;
        case 'SetStencilReference':
          this.#setStencilReference(sequence, command);
          break;
        case 'BindIndexBuffer':
          this.#bindIndexBuffer(sequence, command);
          break;
        case 'Draw':
          this.#draw(sequence, command);
          break;
        case 'DrawIndexed':
          this.#drawIndexed(sequence, command);
          break;
        case 'DrawIndirect':
          this.#drawIndirect(sequence, command);
          break;
        case 'DrawIndexedIndirect':
          this.#drawIndexedIndirect(sequence, command);
          break;
        case 'BeginComputePass':
          this.#beginComputePass(sequence, command);
          break;
        case 'EndComputePass':
          this.#endComputePass(sequence);
          break;
        case 'BindComputePipeline':
          this.#bindComputePipeline(sequence, command);
          break;
        case 'Dispatch':
          this.#dispatch(sequence, command);
          break;
        case 'DispatchIndirect':
          this.#dispatchIndirect(sequence, command);
          break;
        case 'CopyImageToBuffer':
          this.#copyImageToBuffer(sequence, command);
          break;
        case 'CopyBufferToBuffer':
          this.#copyBufferToBuffer(sequence, command);
          break;
        case 'CopyBufferToImage':
          this.#copyBufferToImage(sequence, command);
          break;
        case 'CopyImageToImage':
          this.#copyImageToImage(sequence, command);
          break;
        case 'ClearBuffer':
          this.#clearBuffer(sequence, command);
          break;
        case 'WriteBuffer':
          this.#writeBuffer(sequence, command);
          break;
        case 'PipelineBarrier':
          this.#pipelineBarrier(sequence, command);
          break;
        case 'Finish':
          this.#finish(sequence, command);
          break;
        case 'Submit':
          this.#submit(sequence, command);
          break;
        case 'RequestReadback':
          this.#requestReadback(sequence, command);
          break;
        case 'PollReadback':
          this.#pollReadback(sequence, command);
          break;
        case 'TakeError':
          this.#takeErrorCommand(sequence);
          break;
        case 'DestroyReadback':
          this.#destroyReadback(command);
          break;
        case 'DestroyCommandBuffer':
          this.#destroyCommandBuffer(command);
          break;
        case 'CreateQuerySet':
          createQuerySet(this.#state, sequence, command);
          break;
        case 'DestroyQuerySet':
          destroyQuerySet(this.#state, command);
          break;
        case 'ResetQuerySet':
          this.#resetQuerySet(sequence, command);
          break;
        case 'ResolveQuerySet':
          this.#resolveQuerySet(sequence, command);
          break;
        case 'QueryResults':
          this.#queryResults(sequence, command);
          break;
        default:
          throw new ReplayError(String(command.name), sequence);
      }
    }
  }

  /**
   * Opens the implicit-current command encoder.
   *
   * **No handle to file it under**, unlike every resource creation: the encoder
   * is the one `crcbl-hal`'s recording methods record into without naming it,
   * so it is held in {@link #currentEncoder} rather than a table.
   * {@link Replayer#finish} is what turns it into a command buffer at a handle.
   *
   * `queue` is DROPPED, and that is not a refusal. WebGPU has one implicit queue,
   * `device.queue`, so there is no queue for a handle to select — the field
   * crosses so a transposition is visible and is ignored here, exactly as a
   * compute pipeline's `workgroupSize` is.
   *
   * @param {bigint} sequence
   * @param {{ label: string | null, queue: { index: number, generation: number } }} command
   */
  #createCommandEncoder(sequence, command) {
    if (!this.#state.device) {
      this.#deviceError(
        `command encoder (command ${sequence}) was created before any device opened`
      );
      return;
    }
    this.#state.currentEncoder = this.#state.device.createCommandEncoder(
      command.label === null ? {} : { label: command.label }
    );
    this.#state.currentPass = null;
    this.#state.currentComputePass = null;
    this.#state.debugGroups.length = 0;
  }

  // WHY THE THREE DEBUG COMMANDS GET NO PROBE GROUP, and probably never will.
  //
  // `web/tools/probe-groups.mjs` gates this replayer command by command against
  // a real `GPUDevice`, and every group there works the same way: encode a
  // frame, read something back, and hold the bytes against a value only the
  // command under test could have produced. `BeginDebugLabel`, `EndDebugLabel`
  // and `InsertDebugMarker` cannot be gated that way, because WebGPU gives a
  // page no way to observe them at all. `pushDebugGroup`, `popDebugGroup` and
  // `insertDebugMarker` return nothing, change no resource, and are readable
  // only inside a native capture tool attached to the browser process — there
  // is no query, no error and no pixel that differs between a frame that
  // recorded them and one that did not.
  //
  // So a group here would encode the three calls and then assert the frame
  // still submitted, which is the shape this repository keeps deleting: a check
  // that passes identically whether the commands were replayed or dropped on
  // the floor. What IS checkable is which scope each call lands on and what the
  // malformed cases do, and that is already covered without a browser:
  // `web/tools/gpu-replay.mjs` replays all three against a stub device whose
  // encoder and pass objects record their own `pushDebugGroup`,
  // `popDebugGroup` and `insertDebugMarker` calls, so a push that went to the
  // wrong object — the unbalanced group that would cost a real `finish()` — and
  // every error-queue arm below fail there by name.
  //
  // If that changes — a WebGPU extension that reports recorded markers back, or
  // a headless capture the harness can read — a group belongs here and this
  // comment is what should be deleted.

  /**
   * The scope a debug op records onto: the innermost open one.
   *
   * `pushDebugGroup`, `popDebugGroup` and `insertDebugMarker` exist on
   * `GPUCommandEncoder`, `GPURenderPassEncoder` and `GPUComputePassEncoder`
   * alike, so a marker belongs to whichever of the three the stream is inside —
   * {@link #currentPass} if a render pass is open, else
   * {@link #currentComputePass}, else the encoder itself. `null` means there is
   * no encoder either, which every caller turns into an error-queue line.
   *
   * The pass encoders are checked FIRST because a pass is open *on* the encoder:
   * recording a group on the encoder while a pass is open is what WebGPU
   * forbids, and it costs the whole `finish()`.
   *
   * @returns {GPUCommandEncoder | GPURenderPassEncoder | GPUComputePassEncoder | null}
   */
  #debugScope() {
    return (
      this.#state.currentPass ??
      this.#state.currentComputePass ??
      this.#state.currentEncoder
    );
  }

  /**
   * Opens a labelled region on the innermost open scope — `BeginDebugLabel` →
   * `pushDebugGroup(label)`.
   *
   * THE SCOPE IS REMEMBERED, not re-derived at pop time: see
   * {@link #debugGroups} for why that is the difference between a balanced
   * frame and a refused `finish()`.
   *
   * A REGION WITH NO ENCODER OPEN GOES TO THE ERROR QUEUE and does not throw —
   * the mid-frame ordering fault every recording arm refuses.
   *
   * @param {bigint} sequence
   * @param {{ label: string }} command
   */
  #beginDebugLabel(sequence, command) {
    const scope = this.#debugScope();
    if (!scope) {
      this.#deviceError(
        `a debug label was begun (command ${sequence}) with no command encoder open`
      );
      return;
    }
    scope.pushDebugGroup(command.label);
    this.#state.debugGroups.push(scope);
  }

  /**
   * Closes the innermost open region — `EndDebugLabel` → `popDebugGroup()` on
   * the scope that pushed it.
   *
   * POPPING WITH NO REGION OPEN IS A MALFORMED STREAM, routed to the error queue
   * rather than thrown — {@link Replayer#endRenderPass}'s judgement, and the
   * same reasoning: an unbalanced label is the far side's bug, and throwing
   * would abandon every command after it in the frame.
   *
   * @param {bigint} sequence
   */
  #endDebugLabel(sequence) {
    const scope = this.#state.debugGroups.pop();
    if (scope === undefined) {
      this.#deviceError(
        `a debug label was ended (command ${sequence}) with none open`
      );
      return;
    }
    scope.popDebugGroup();
  }

  /**
   * Marks a point in time on the innermost open scope — `InsertDebugMarker` →
   * `insertDebugMarker(label)`.
   *
   * IT OPENS NO REGION, which is why it is a command of its own rather than a
   * flag on {@link Replayer#beginDebugLabel}: nothing is pushed, so
   * {@link #debugGroups} is untouched and a later `EndDebugLabel` does not see
   * it. A marker with no encoder open goes to the error queue.
   *
   * @param {bigint} sequence
   * @param {{ label: string }} command
   */
  #insertDebugMarker(sequence, command) {
    const scope = this.#debugScope();
    if (!scope) {
      this.#deviceError(
        `a debug marker was inserted (command ${sequence}) with no command encoder open`
      );
      return;
    }
    scope.insertDebugMarker(command.label);
  }

  /**
   * Opens a render pass on the implicit-current encoder.
   *
   * This slice records a pass with a `LoadOp::Clear` colour attachment and no
   * draws — the clear is the whole of it — so what matters here is that every
   * attachment's view resolves and the load/store ops lower correctly. Draws,
   * bindings and pipelines are a later slice and have no arm yet.
   *
   * A PASS WITH NO ENCODER, OR AN UNRESOLVABLE VIEW, GOES TO THE ERROR QUEUE and
   * does not throw — both are a far side that got its ordering wrong mid-frame,
   * which is {@link Replayer#takeError}'s case, not a reason to abandon the rest
   * of the frame. `#currentPass` is left `null` so a later `EndRenderPass` is
   * itself a named malformed-stream error rather than a throw.
   *
   * @param {bigint} sequence
   * @param {object} command
   */
  #beginRenderPass(sequence, command) {
    const named = `render pass (command ${sequence})`;
    if (!this.#state.currentEncoder) {
      this.#deviceError(`${named} was begun with no command encoder open`);
      return;
    }
    const colorAttachments = [];
    for (let i = 0; i < command.colorAttachments.length; i += 1) {
      const attachment = command.colorAttachments[i];
      const view = this.#state.imageViews.get(attachment.view);
      if (view === undefined) {
        this.#deviceError(
          `${named} colour attachment ${i} names image view ` +
            `${attachment.view.index}.${attachment.view.generation}, which this ` +
            'replayer holds no live view under'
        );
        return;
      }
      const entry = {
        view,
        loadOp: LOAD_OP[attachment.load],
        storeOp: STORE_OP[attachment.store],
        clearValue: attachment.clear.color,
      };
      if (attachment.resolve !== null) {
        const resolveTarget = this.#state.imageViews.get(attachment.resolve);
        if (resolveTarget === undefined) {
          this.#deviceError(
            `${named} colour attachment ${i} resolves into image view ` +
              `${attachment.resolve.index}.${attachment.resolve.generation}, which this ` +
              'replayer holds no live view under'
          );
          return;
        }
        entry.resolveTarget = resolveTarget;
      }
      colorAttachments.push(entry);
    }

    const descriptor = { colorAttachments };
    if (command.label !== null) descriptor.label = command.label;
    const ds = command.depthStencilAttachment;
    if (ds !== null) {
      const view = this.#state.imageViews.get(ds.view);
      if (view === undefined) {
        this.#deviceError(
          `${named} depth-stencil attachment names image view ` +
            `${ds.view.index}.${ds.view.generation}, which this replayer holds no live view under`
        );
        return;
      }
      // **EACH PLANE IS DESCRIBED ONLY IF THE ATTACHMENT HAS IT.** See
      // {@link attachmentPlanesFor}: the seam carries four ops whatever the
      // format, and WebGPU refuses the whole `finish()` — every command in the
      // frame, not just this pass — if ops are set for a plane the attachment
      // does not have. A `depth32float` shadow atlas is the case that costs a
      // frame: it has no stencil plane, so `stencilLoadOp` and `stencilStoreOp`
      // must be *absent* rather than any value.
      const planes = this.#state.viewPlanes.get(view);
      if (planes === undefined) {
        this.#deviceError(
          `${named} depth-stencil attachment names image view ` +
            `${ds.view.index}.${ds.view.generation}, which this replayer holds no ` +
            'plane record for'
        );
        return;
      }
      // `read_only` maps to both `depthReadOnly` and `stencilReadOnly`: the HAL
      // carries one flag because a read-only depth attachment is read-only in
      // both planes. WebGPU forbids load/store ops on a read-only plane too, so
      // a read-only attachment reaches the browser with none of the four — the
      // same absence as an absent plane, for the other reason.
      descriptor.depthStencilAttachment = {
        view,
        ...(planes.depth
          ? {
              depthReadOnly: ds.readOnly,
              ...(ds.readOnly
                ? {}
                : {
                    depthLoadOp: LOAD_OP[ds.depthLoad],
                    depthStoreOp: STORE_OP[ds.depthStore],
                    depthClearValue: ds.clear.depth,
                  }),
            }
          : {}),
        ...(planes.stencil
          ? {
              stencilReadOnly: ds.readOnly,
              ...(ds.readOnly
                ? {}
                : {
                    stencilLoadOp: LOAD_OP[ds.stencilLoad],
                    stencilStoreOp: STORE_OP[ds.stencilStore],
                    stencilClearValue: ds.clear.stencil,
                  }),
            }
          : {}),
      };
    }
    const timestampWrites = this.#resolveTimestampWrites(
      named,
      command.timestampWrites
    );
    if (timestampWrites === undefined) return;
    if (timestampWrites !== null) descriptor.timestampWrites = timestampWrites;
    this.#state.currentPass =
      this.#state.currentEncoder.beginRenderPass(descriptor);
  }

  /**
   * Resolves a pass's `timestampWrites` into the GPU object WebGPU wants, or
   * `null` when the pass is untimed.
   *
   * Returns `undefined` for a pair this replayer refuses, having already put the
   * reason on the error queue — the caller must abandon the pass, because
   * beginning it without the writes would produce a pass that runs and measures
   * nothing, and a profiler would read the unwritten queries back as a frame
   * that took no time. That is the failure the seam moved timestamps into the
   * pass descriptor to prevent, so it must not be reintroduced here.
   *
   * The two indices must be distinct and inside the set — both are WebGPU's own
   * validation, refused by name here so the diagnosis is this command rather
   * than a device error attributed to nothing a frame later.
   *
   * @param {string} named
   * @param {{ set: { index: number, generation: number },
   *           beginningOfPass: number, endOfPass: number } | null | undefined} writes
   * @returns {GPUComputePassTimestampWrites | null | undefined}
   */
  #resolveTimestampWrites(named, writes) {
    if (!writes) return null;
    const entry = this.#state.querySets.get(writes.set);
    if (entry === undefined) {
      this.#deviceError(
        `${named} takes its timestamps in query set ` +
          `${writes.set.index}.${writes.set.generation}, which this replayer holds no live set under`
      );
      return undefined;
    }
    if (writes.beginningOfPass === writes.endOfPass) {
      this.#deviceError(
        `${named} writes both of its timestamps into query ${writes.beginningOfPass}; WebGPU ` +
          'requires beginningOfPassWriteIndex and endOfPassWriteIndex to be distinct'
      );
      return undefined;
    }
    for (const index of [writes.beginningOfPass, writes.endOfPass]) {
      if (index >= entry.count) {
        this.#deviceError(
          `${named} writes a timestamp into query ${index} of a ${entry.count}-query set`
        );
        return undefined;
      }
    }
    return {
      querySet: entry.set,
      beginningOfPassWriteIndex: writes.beginningOfPass,
      endOfPassWriteIndex: writes.endOfPass,
    };
  }

  /**
   * Closes the render pass on the implicit-current encoder.
   *
   * ENDING WITH NO OPEN PASS IS A MALFORMED STREAM, routed to the error queue
   * rather than thrown — a mis-nested pass is the far side's ordering bug, and
   * throwing would take down every command after it in the frame.
   *
   * @param {bigint} sequence
   */
  #endRenderPass(sequence) {
    if (!this.#state.currentPass) {
      this.#deviceError(
        `a render pass was ended (command ${sequence}) with none open`
      );
      return;
    }
    this.#state.currentPass.end();
    this.#state.currentPass = null;
  }

  /**
   * Binds a graphics pipeline onto the open render pass.
   *
   * A BIND WITH NO PASS OPEN, OR AN UNRESOLVABLE PIPELINE, GOES TO THE ERROR
   * QUEUE and does not throw — both are a far side that got its ordering wrong
   * mid-frame, {@link Replayer#takeError}'s case, not a reason to abandon the
   * rest of the frame.
   *
   * @param {bigint} sequence
   * @param {{ pipeline: { index: number, generation: number } }} command
   */
  #bindGraphicsPipeline(sequence, command) {
    if (!this.#state.currentPass) {
      this.#deviceError(
        `a graphics pipeline was bound (command ${sequence}) with no render pass open`
      );
      return;
    }
    const pipeline = this.#state.graphicsPipelines.get(command.pipeline);
    if (pipeline === undefined) {
      this.#deviceError(
        `a graphics pipeline was bound (command ${sequence}) naming pipeline ` +
          `${command.pipeline.index}.${command.pipeline.generation}, which this ` +
          'replayer holds no live graphics pipeline under'
      );
      return;
    }
    this.#state.currentPass.setPipeline(pipeline);
  }

  /**
   * Binds a bind group to a slot on WHICHEVER pass is open — render or compute.
   *
   * A `BindGroup` is legal in both a render pass and a compute pass, and
   * `setBindGroup(slot, group, dynamicOffsets)` has the same shape on both
   * encoders, so this resolves the active pass: {@link #currentPass} if a render
   * pass is open, else {@link #currentComputePass} if a compute pass is, else the
   * error queue.
   *
   * A BIND WITH NO PASS OPEN, OR AN UNRESOLVABLE GROUP, GOES TO THE ERROR QUEUE
   * and does not throw — the same mid-frame ordering fault
   * {@link Replayer#bindGraphicsPipeline} refuses.
   *
   * `command.layout` is CARRIED AND NOT USED — WebGPU derives the binding layout
   * from the bound pipeline, so there is no descriptor member to hand it to. It
   * crosses so a transposition is visible and is dropped here, exactly as
   * {@link Replayer#createCommandEncoder}'s `queue` is.
   *
   * @param {bigint} sequence
   * @param {{ slot: number, group: { index: number, generation: number },
   *           dynamicOffsets: number[],
   *           layout: { index: number, generation: number } }} command
   */
  #bindGroup(sequence, command) {
    const pass = this.#state.currentPass ?? this.#state.currentComputePass;
    if (!pass) {
      this.#deviceError(
        `a bind group was bound (command ${sequence}) with no render or compute pass open`
      );
      return;
    }
    const group = this.#state.bindGroups.get(command.group);
    if (group === undefined) {
      this.#deviceError(
        `a bind group was bound (command ${sequence}) naming bind group ` +
          `${command.group.index}.${command.group.generation}, which this ` +
          'replayer holds no live bind group under'
      );
      return;
    }
    pass.setBindGroup(command.slot, group, command.dynamicOffsets);
  }

  /**
   * Refuses a push-constant write, by name.
   *
   * WebGPU HAS NO PUSH CONSTANTS AT ALL, so this arm routes UNCONDITIONALLY to
   * the error queue, mirroring the refusal {@link createPipelineLayout}
   * already makes of a push-constant range.
   *
   * A push-constant range never survives `createPipelineLayout` — it is refused
   * there — so a valid stream cannot reach this arm inside a pass. The arm
   * exists so a hand-written encoder that emits a `PushConstants` is refused by
   * name rather than throwing off the dispatch's `default`.
   *
   * @param {bigint} sequence
   * @param {{ stages: string[], offset: number,
   *           layout: { index: number, generation: number } }} command
   */
  #pushConstants(sequence, command) {
    const stages =
      command.stages.map((stage) => `ShaderStages::${stage}`).join(' | ') ||
      '(no stages)';
    this.#deviceError(
      `a push constant was written (command ${sequence}) (${stages}, offset ` +
        `${command.offset}), and WebGPU has no push constants at all: WGSL ` +
        'cannot express one, so Features::PUSH_CONSTANTS is never reported and a ' +
        'GPUPipelineLayoutDescriptor has no member to carry the range'
    );
  }

  /**
   * Records a draw on the open render pass.
   *
   * A DRAW WITH NO PASS OPEN GOES TO THE ERROR QUEUE and does not throw — the
   * same mid-frame ordering fault the binds above refuse.
   *
   * `vertices` and `instances` are `{ start, end }` half-open ranges — the HAL's
   * `Range<u32>` — so the counts are their spans and the firsts are their starts.
   *
   * @param {bigint} sequence
   * @param {{ vertices: { start: number, end: number },
   *           instances: { start: number, end: number } }} command
   */
  #draw(sequence, command) {
    if (!this.#state.currentPass) {
      this.#deviceError(
        `a draw was recorded (command ${sequence}) with no render pass open`
      );
      return;
    }
    const { vertices, instances } = command;
    this.#state.currentPass.draw(
      vertices.end - vertices.start,
      instances.end - instances.start,
      vertices.start,
      instances.start
    );
  }

  /**
   * Binds the index buffer for subsequent indexed draws on the open render pass —
   * `BindIndexBuffer` → `setIndexBuffer(buffer, format, offset)`.
   *
   * ON THE PASS, for {@link Replayer#draw}'s reason: `setIndexBuffer` is a
   * `GPURenderPassEncoder` method. The decoded `'Uint16'`/`'Uint32'` — the HAL
   * enum's own spelling — becomes WebGPU's `'uint16'`/`'uint32'`, and the `u64`
   * offset is narrowed with `Number`. With no pass open, or an unresolvable
   * buffer, the reason goes to the error queue rather than throwing.
   *
   * @param {bigint} sequence
   * @param {{ buffer: { index: number, generation: number }, offset: bigint,
   *   format: string }} command
   */
  #bindIndexBuffer(sequence, command) {
    const named = `index buffer bind (command ${sequence})`;
    if (!this.#state.currentPass) {
      this.#deviceError(`${named} was recorded with no render pass open`);
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#deviceError(
        `${named} binds buffer ${command.buffer.index}.${command.buffer.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    const format = command.format === 'Uint16' ? 'uint16' : 'uint32';
    this.#state.currentPass.setIndexBuffer(
      buffer,
      format,
      Number(command.offset)
    );
  }

  /**
   * Records an indexed draw on the open render pass — `DrawIndexed` →
   * `drawIndexed(indexCount, instanceCount, firstIndex, baseVertex,
   * firstInstance)`.
   *
   * The two ranges become spans-and-firsts exactly as {@link Replayer#draw} does,
   * with the signed `baseVertex` passed through between them. ON THE PASS, and a
   * draw with none open goes to the error queue.
   *
   * @param {bigint} sequence
   * @param {{ indices: { start: number, end: number }, baseVertex: number,
   *   instances: { start: number, end: number } }} command
   */
  #drawIndexed(sequence, command) {
    if (!this.#state.currentPass) {
      this.#deviceError(
        `an indexed draw was recorded (command ${sequence}) with no render pass open`
      );
      return;
    }
    const { indices, baseVertex, instances } = command;
    this.#state.currentPass.drawIndexed(
      indices.end - indices.start,
      instances.end - instances.start,
      indices.start,
      baseVertex,
      instances.start
    );
  }

  /**
   * Records an indirect non-indexed draw on the open render pass — `DrawIndirect`
   * → one or more `drawIndirect(indirectBuffer, indirectOffset)`.
   *
   * UNROLLED, because WebGPU's `drawIndirect` is a SINGLE draw — multi-draw
   * indirect is not core WebGPU — so a HAL `drawCount` becomes that many calls,
   * the `i`th reading its argument structure at `offset + i * stride`.
   * `drawCount === 1` is the common case and one call. Each call reads
   * `[vertexCount, instanceCount, firstVertex, firstInstance]` from the buffer.
   *
   * ON THE PASS, for {@link Replayer#draw}'s reason, and a draw with none open
   * goes to the error queue. An unresolvable argument buffer is named there too,
   * mirroring {@link Replayer#bindIndexBuffer}, rather than throwing.
   *
   * @param {bigint} sequence
   * @param {{ buffer: { index: number, generation: number }, offset: bigint,
   *   drawCount: number, stride: number }} command
   */
  #drawIndirect(sequence, command) {
    const named = `an indirect draw (command ${sequence})`;
    if (!this.#state.currentPass) {
      this.#deviceError(`${named} was recorded with no render pass open`);
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#deviceError(
        `${named} reads args from buffer ${command.buffer.index}.${command.buffer.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    const offset = Number(command.offset);
    for (let i = 0; i < command.drawCount; i += 1) {
      this.#state.currentPass.drawIndirect(buffer, offset + i * command.stride);
    }
  }

  /**
   * Records an indirect indexed draw on the open render pass —
   * `DrawIndexedIndirect` → one or more `drawIndexedIndirect(indirectBuffer,
   * indirectOffset)`.
   *
   * {@link Replayer#drawIndirect}'s indexed twin and unrolled for its reason; the
   * only difference is the argument structure each call reads: `[indexCount,
   * instanceCount, firstIndex, baseVertex, firstInstance]`. Needs a bound index
   * buffer, exactly as {@link Replayer#drawIndexed} does.
   *
   * @param {bigint} sequence
   * @param {{ buffer: { index: number, generation: number }, offset: bigint,
   *   drawCount: number, stride: number }} command
   */
  #drawIndexedIndirect(sequence, command) {
    const named = `an indexed indirect draw (command ${sequence})`;
    if (!this.#state.currentPass) {
      this.#deviceError(`${named} was recorded with no render pass open`);
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#deviceError(
        `${named} reads args from buffer ${command.buffer.index}.${command.buffer.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    const offset = Number(command.offset);
    for (let i = 0; i < command.drawCount; i += 1) {
      this.#state.currentPass.drawIndexedIndirect(
        buffer,
        offset + i * command.stride
      );
    }
  }

  /**
   * Sets the viewport on the open render pass — `Viewport` → `setViewport(x, y,
   * width, height, minDepth, maxDepth)`.
   *
   * ON THE PASS, not the encoder: WebGPU's `setViewport` is a
   * `GPURenderPassEncoder` method, so this needs {@link #currentPass}. With none
   * open the viewport belongs to nothing, which goes to the error queue rather
   * than throwing — {@link Replayer#draw}'s judgement.
   *
   * @param {bigint} sequence
   * @param {{ viewport: { x: number, y: number, width: number, height: number,
   *   depthMin: number, depthMax: number } }} command
   */
  #setViewport(sequence, command) {
    if (!this.#state.currentPass) {
      this.#deviceError(
        `a viewport was set (command ${sequence}) with no render pass open`
      );
      return;
    }
    const { x, y, width, height, depthMin, depthMax } = command.viewport;
    this.#state.currentPass.setViewport(
      x,
      y,
      width,
      height,
      depthMin,
      depthMax
    );
  }

  /**
   * Sets the scissor rectangle on the open render pass — `Rect2d` →
   * `setScissorRect(x, y, width, height)`.
   *
   * ON THE PASS, for {@link Replayer#setViewport}'s reason. The wire `x`/`y` are
   * signed; `setScissorRect` takes unsigned coordinates and the browser rejects a
   * scissor that runs outside the attachment, so a negative origin surfaces there
   * as a device error rather than being clamped here — the seam carries what the
   * caller gave. With no pass open it goes to the error queue.
   *
   * @param {bigint} sequence
   * @param {{ rect: { x: number, y: number, width: number, height: number } }}
   *   command
   */
  #setScissor(sequence, command) {
    if (!this.#state.currentPass) {
      this.#deviceError(
        `a scissor was set (command ${sequence}) with no render pass open`
      );
      return;
    }
    const { x, y, width, height } = command.rect;
    this.#state.currentPass.setScissorRect(x, y, width, height);
  }

  /**
   * Sets the stencil reference on the open render pass — the wire `u32` →
   * `setStencilReference(reference)`.
   *
   * ON THE PASS, for {@link Replayer#setViewport}'s reason, and the value passes
   * straight through: `GPUStencilValue` is a `u32` too, so there is nothing to
   * narrow and nothing a negative could mean. What the pipeline's
   * `stencilReadMask` does not cover, the comparison does not see — which is the
   * pipeline's business, not this arm's. With no pass open it goes to the error
   * queue, {@link Replayer#setScissor}'s judgement: a mid-frame ordering fault on
   * the far side, not a reason to abandon the rest of the frame.
   *
   * @param {bigint} sequence
   * @param {{ reference: number }} command
   */
  #setStencilReference(sequence, command) {
    if (!this.#state.currentPass) {
      this.#deviceError(
        `a stencil reference was set (command ${sequence}) with no render pass open`
      );
      return;
    }
    this.#state.currentPass.setStencilReference(command.reference);
  }

  /**
   * Opens a compute pass on the implicit-current encoder.
   *
   * `ComputePassDesc` is only a label — compute has no attachments — so the whole
   * of the descriptor is `{ label }`, and the label is omitted when absent so the
   * descriptor an unlabelled pass hands `beginComputePass` is empty.
   *
   * A PASS WITH NO ENCODER GOES TO THE ERROR QUEUE and does not throw — a far side
   * that got its ordering wrong mid-frame, {@link Replayer#takeError}'s case, not
   * a reason to abandon the rest of the frame. {@link #currentComputePass} is left
   * `null` so a later `EndComputePass` is itself a named malformed-stream error.
   *
   * @param {bigint} sequence
   * @param {{ label: string | null,
   *           timestampWrites?: { set: { index: number, generation: number },
   *                               beginningOfPass: number, endOfPass: number } | null }} command
   */
  #beginComputePass(sequence, command) {
    if (!this.#state.currentEncoder) {
      this.#deviceError(
        `compute pass (command ${sequence}) was begun with no command encoder open`
      );
      return;
    }
    const descriptor = command.label === null ? {} : { label: command.label };
    const timestampWrites = this.#resolveTimestampWrites(
      `compute pass (command ${sequence})`,
      command.timestampWrites
    );
    if (timestampWrites === undefined) return;
    if (timestampWrites !== null) descriptor.timestampWrites = timestampWrites;
    this.#state.currentComputePass =
      this.#state.currentEncoder.beginComputePass(descriptor);
  }

  /**
   * Closes the compute pass on the implicit-current encoder.
   *
   * ENDING WITH NO OPEN PASS IS A MALFORMED STREAM, routed to the error queue
   * rather than thrown — {@link Replayer#endRenderPass}'s judgement on the compute
   * pass.
   *
   * @param {bigint} sequence
   */
  #endComputePass(sequence) {
    if (!this.#state.currentComputePass) {
      this.#deviceError(
        `a compute pass was ended (command ${sequence}) with none open`
      );
      return;
    }
    this.#state.currentComputePass.end();
    this.#state.currentComputePass = null;
  }

  /**
   * Binds a compute pipeline onto the open compute pass.
   *
   * A BIND WITH NO COMPUTE PASS OPEN, OR AN UNRESOLVABLE PIPELINE, GOES TO THE
   * ERROR QUEUE and does not throw — {@link Replayer#bindGraphicsPipeline}'s
   * judgement on the compute pass and its pipeline table.
   *
   * @param {bigint} sequence
   * @param {{ pipeline: { index: number, generation: number } }} command
   */
  #bindComputePipeline(sequence, command) {
    if (!this.#state.currentComputePass) {
      this.#deviceError(
        `a compute pipeline was bound (command ${sequence}) with no compute pass open`
      );
      return;
    }
    const pipeline = this.#state.computePipelines.get(command.pipeline);
    if (pipeline === undefined) {
      this.#deviceError(
        `a compute pipeline was bound (command ${sequence}) naming pipeline ` +
          `${command.pipeline.index}.${command.pipeline.generation}, which this ` +
          'replayer holds no live compute pipeline under'
      );
      return;
    }
    this.#state.currentComputePass.setPipeline(pipeline);
  }

  /**
   * Records a dispatch on the open compute pass.
   *
   * A DISPATCH WITH NO COMPUTE PASS OPEN GOES TO THE ERROR QUEUE and does not
   * throw — the same mid-frame ordering fault the binds refuse. The three counts
   * are workgroup counts, handed straight to `dispatchWorkgroups`.
   *
   * @param {bigint} sequence
   * @param {{ x: number, y: number, z: number }} command
   */
  #dispatch(sequence, command) {
    if (!this.#state.currentComputePass) {
      this.#deviceError(
        `a dispatch was recorded (command ${sequence}) with no compute pass open`
      );
      return;
    }
    this.#state.currentComputePass.dispatchWorkgroups(
      command.x,
      command.y,
      command.z
    );
  }

  /**
   * Records an indirect dispatch on the open compute pass — `DispatchIndirect` →
   * `dispatchWorkgroupsIndirect(indirectBuffer, indirectOffset)`.
   *
   * NOT UNROLLED, unlike {@link Replayer#drawIndirect}: WebGPU's indirect
   * dispatch is a single dispatch and so is the HAL call, so exactly one call is
   * made and the command carries no count and no stride. The argument structure
   * WebGPU reads is `[workgroupCountX, workgroupCountY, workgroupCountZ]`, and
   * the `u64` offset is narrowed with `Number` as every other buffer offset here
   * is.
   *
   * A DISPATCH WITH NO COMPUTE PASS OPEN, OR AN UNRESOLVABLE ARGUMENT BUFFER,
   * GOES TO THE ERROR QUEUE and does not throw — {@link Replayer#dispatch}'s and
   * {@link Replayer#drawIndirect}'s judgement.
   *
   * @param {bigint} sequence
   * @param {{ buffer: { index: number, generation: number }, offset: bigint }}
   *   command
   */
  #dispatchIndirect(sequence, command) {
    const named = `an indirect dispatch (command ${sequence})`;
    if (!this.#state.currentComputePass) {
      this.#deviceError(`${named} was recorded with no compute pass open`);
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#deviceError(
        `${named} reads its workgroup counts from buffer ` +
          `${command.buffer.index}.${command.buffer.generation}, which this ` +
          'replayer holds no live buffer under'
      );
      return;
    }
    this.#state.currentComputePass.dispatchWorkgroupsIndirect(
      buffer,
      Number(command.offset)
    );
  }

  /**
   * The shared buffer↔texture copy layout — the mapping both
   * {@link Replayer#copyImageToBuffer} and {@link Replayer#copyBufferToImage}
   * need, resolved once from a `crcbl_hal::BufferImageCopy`.
   *
   * THE 256-BYTE TRAP. `BufferImageCopy::buffer_row_length` is in TEXELS (`0` =
   * tightly packed), and WebGPU's `bytesPerRow` is in BYTES and must be a
   * multiple of {@link COPY_BYTES_PER_ROW_ALIGNMENT}. So the texel pitch is
   * converted through the format's block footprint here, and the result is
   * passed through UNPADDED: padding it would change the buffer layout the other
   * side expects, so a misaligned pitch is left for WebGPU to refuse on
   * `uncapturederror` rather than silently repaired. The copy-chain probe picks
   * a 64×64 `rgba8unorm` texture precisely so its natural row is 64 × 4 = 256
   * bytes, already aligned, and the happy path needs no padding at all.
   *
   * AND THE CONVERSION IS IN BLOCKS, WHICH IS NOT THE SAME STATEMENT. WebGPU
   * measures a buffer layout's two pitches in whole texel blocks and the seam
   * measures both in texels, so a block-compressed format's row is a quarter of
   * the texels it names — {@link BLOCK_FOOTPRINT} carries the extent to divide
   * by, and carries `1 × 1` for every uncompressed format so the one formula
   * covers them too. The copy `size` is the exception and stays in TEXELS: it is
   * a `GPUExtent3D`, which WebGPU keeps in texels for every format.
   *
   * The texture side's origin comes from {@link copyOrigin}: a page's layer
   * arrives in `imageSubresource.baseLayer`, and WebGPU wants it in `origin.z`.
   *
   * THE ASPECT IS PART OF THE COPY, not decoration. A colour format has one
   * plane and `'all'` is the only aspect it accepts, so the colour path reads as
   * though the field were absent; a depth-stencil format accepts exactly one
   * named plane and rejects `'all'`, and which plane it is decides both the
   * footprint above and whether this direction is legal at all —
   * {@link DEPTH_STENCIL_COPY} is where those two facts live.
   *
   * Returns the `GPUImageCopyTexture`, the `GPUImageDataLayout` WITHOUT its
   * buffer — the caller adds the resolved buffer, whose role (source or
   * destination) and error wording differ by direction — and the copy size; or
   * queues a `#deviceError` naming `named` and returns `null` when the image is
   * unresolvable, its aspect is one WebGPU cannot spell, or the format and
   * aspect together have no copy in this direction.
   *
   * @param {object} command
   * @param {string} named
   * @param {'source'|'destination'} role Which side of the copy the TEXTURE is
   *   — the direction a depth or stencil plane is permitted separately for.
   * @returns {{ texture: object,
   *   textureView: { texture: object, mipLevel: number,
   *     origin: { x: number, y: number, z: number }, aspect: string },
   *   bufferLayout: { offset: number, bytesPerRow: number, rowsPerImage: number },
   *   size: { width: number, height: number, depthOrArrayLayers: number } } | null}
   */
  #textureCopyLayout(command, named, role) {
    const texture = this.#state.images.get(command.image);
    if (texture === undefined) {
      this.#deviceError(
        `${named} names image ${command.image.index}.${command.image.generation}, ` +
          'which this replayer holds no live image under'
      );
      return null;
    }
    const aspect = webgpuTextureAspectFor(command.imageSubresource.aspect);
    if (aspect.aspect === null) {
      this.#deviceError(`${named} ${aspect.reason}`);
      return null;
    }
    const planes = DEPTH_STENCIL_COPY[texture.format];
    let block;
    if (planes === undefined) {
      block = BLOCK_FOOTPRINT[texture.format];
      if (block === undefined) {
        this.#deviceError(
          `${named} touches a ${texture.format} texture, which has no block footprint ` +
            'this replayer can turn buffer_row_length into a bytesPerRow with'
        );
        return null;
      }
    } else if (aspect.aspect === 'all') {
      this.#deviceError(
        `${named} resolves to the 'all' aspect of a ${texture.format} texture. A buffer↔texture ` +
          'copy of a depth-stencil format moves exactly one plane, so it must name the depth or ' +
          'the stencil one'
      );
      return null;
    } else if (planes[aspect.aspect] === undefined) {
      this.#deviceError(
        `${named} names the ${aspect.aspect} plane of a ${texture.format} texture, which WebGPU ` +
          'copies in neither direction: depth24plus leaves its depth plane to the driver and so ' +
          'has no layout to lay a buffer out against, and a format without a stencil plane has ' +
          'no stencil aspect to copy'
      );
      return null;
    } else if (!planes[aspect.aspect][role]) {
      this.#deviceError(
        `${named} makes the ${aspect.aspect} plane of a ${texture.format} texture the copy's ` +
          `${role}, which WebGPU's depth-stencil formats table does not permit — that plane ` +
          `copies in the other direction only`
      );
      return null;
    } else {
      // No depth-stencil format is block compressed, so a plane's block is one
      // texel wide and one texel tall and holds that plane's own byte count.
      block = { width: 1, height: 1, bytes: planes[aspect.aspect].bytes };
    }
    // `0` means tightly packed, so the pitch is the copy extent; otherwise the
    // caller's explicit one.
    const rowTexels =
      command.bufferRowLength === 0
        ? command.imageExtent.width
        : command.bufferRowLength;
    const imageTexelRows =
      command.bufferImageHeight === 0
        ? command.imageExtent.height
        : command.bufferImageHeight;
    // BOTH PITCHES ARRIVE IN TEXELS AND WEBGPU WANTS BLOCKS, so each is divided
    // by the format's block extent — by `1` for an uncompressed format, which is
    // why there is one formula here and not two. Rounded up rather than
    // truncated: a copy that reaches the image's edge may end in a partial
    // block, and a partial block still occupies a whole one in the buffer, so
    // truncating would hand WebGPU a `GPUSize32` short of a block per row.
    // The byte pitch is passed through UNPADDED — see the 256-byte trap above.
    const bytesPerRow = Math.ceil(rowTexels / block.width) * block.bytes;
    const rowsPerImage = Math.ceil(imageTexelRows / block.height);
    return {
      texture,
      textureView: {
        texture,
        mipLevel: command.imageSubresource.mip,
        origin: copyOrigin(command.imageSubresource, command.imageOffset),
        aspect: aspect.aspect,
      },
      bufferLayout: {
        offset: Number(command.bufferOffset),
        bytesPerRow,
        rowsPerImage,
      },
      size: {
        width: command.imageExtent.width,
        height: command.imageExtent.height,
        depthOrArrayLayers: command.imageExtent.depthOrLayers,
      },
    };
  }

  /**
   * Records an image→buffer copy on the implicit-current encoder — the readback
   * path's copy.
   *
   * The buffer is the copy's DESTINATION, so the TEXTURE is the copy's
   * `'source'` — which is the direction a depth plane is permitted separately
   * for, and the reason that word is passed down.
   * {@link Replayer#textureCopyLayout} resolves the image side and the
   * 256-byte-trap layout. A missing encoder, an unresolvable buffer or image, or
   * a format and aspect with no readable footprint all go to the error queue.
   *
   * @param {bigint} sequence
   * @param {object} command
   */
  #copyImageToBuffer(sequence, command) {
    const named = `image→buffer copy (command ${sequence})`;
    if (!this.#state.currentEncoder) {
      this.#deviceError(`${named} was recorded with no command encoder open`);
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#deviceError(
        `${named} copies into buffer ${command.buffer.index}.${command.buffer.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    const layout = this.#textureCopyLayout(command, named, 'source');
    if (!layout) return;
    this.#state.currentEncoder.copyTextureToBuffer(
      layout.textureView,
      { buffer, ...layout.bufferLayout },
      layout.size
    );
  }

  /**
   * Records a buffer→image copy on the implicit-current encoder — the upload
   * counterpart of {@link Replayer#copyImageToBuffer}.
   *
   * The buffer is the copy's SOURCE, so the TEXTURE is the copy's
   * `'destination'` — and this is the direction WebGPU withholds from a float
   * depth plane, so a `depth32float` upload is refused here while the readback
   * above is not. {@link Replayer#textureCopyLayout} resolves the image side and
   * the 256-byte-trap layout. `copyBufferToTexture` takes its arguments
   * (source = buffer layout, destination = texture view, size) in the OPPOSITE
   * order to `copyTextureToBuffer`. A missing encoder, an unresolvable buffer or
   * image, or a format and aspect with no writable footprint all go to the error
   * queue.
   *
   * @param {bigint} sequence
   * @param {object} command
   */
  #copyBufferToImage(sequence, command) {
    const named = `buffer→image copy (command ${sequence})`;
    if (!this.#state.currentEncoder) {
      this.#deviceError(`${named} was recorded with no command encoder open`);
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#deviceError(
        `${named} copies from buffer ${command.buffer.index}.${command.buffer.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    const layout = this.#textureCopyLayout(command, named, 'destination');
    if (!layout) return;
    this.#state.currentEncoder.copyBufferToTexture(
      { buffer, ...layout.bufferLayout },
      layout.textureView,
      layout.size
    );
  }

  /**
   * Records an image→image copy on the implicit-current encoder.
   *
   * Both sides are textures — each with its own mip level, array layer and texel
   * origin — so this resolves the two images and maps straight to
   * `copyTextureToTexture`; there is no buffer layout and no 256-byte trap. Each
   * side's origin comes from {@link copyOrigin}, which is where the subresource's
   * array layer joins the offset's `z`. A missing encoder or an unresolvable
   * source or destination image goes to the error queue naming the handle,
   * distinctly by direction.
   *
   * @param {bigint} sequence
   * @param {{ copy: { src: { index: number, generation: number },
   *   srcSubresource: { mip: number, baseLayer: number },
   *   srcOffset: { x: number, y: number, z: number },
   *   dst: { index: number, generation: number },
   *   dstSubresource: { mip: number, baseLayer: number },
   *   dstOffset: { x: number, y: number, z: number },
   *   extent: { width: number, height: number, depthOrLayers: number } } }} command
   */
  #copyImageToImage(sequence, command) {
    const named = `image→image copy (command ${sequence})`;
    if (!this.#state.currentEncoder) {
      this.#deviceError(`${named} was recorded with no command encoder open`);
      return;
    }
    const { copy } = command;
    const src = this.#state.images.get(copy.src);
    if (src === undefined) {
      this.#deviceError(
        `${named} copies from image ${copy.src.index}.${copy.src.generation}, ` +
          'which this replayer holds no live image under'
      );
      return;
    }
    const dst = this.#state.images.get(copy.dst);
    if (dst === undefined) {
      this.#deviceError(
        `${named} copies into image ${copy.dst.index}.${copy.dst.generation}, ` +
          'which this replayer holds no live image under'
      );
      return;
    }
    this.#state.currentEncoder.copyTextureToTexture(
      {
        texture: src,
        mipLevel: copy.srcSubresource.mip,
        origin: copyOrigin(copy.srcSubresource, copy.srcOffset),
      },
      {
        texture: dst,
        mipLevel: copy.dstSubresource.mip,
        origin: copyOrigin(copy.dstSubresource, copy.dstOffset),
      },
      {
        width: copy.extent.width,
        height: copy.extent.height,
        depthOrArrayLayers: copy.extent.depthOrLayers,
      }
    );
  }

  /**
   * Records a buffer fill on the implicit-current encoder.
   *
   * WEBGPU HAS NO VALUED DEVICE-SIDE FILL. Its `clearBuffer` zeroes and nothing
   * else, so a `value` of `0` maps to `clearBuffer(buffer, offset, size)` and any
   * other value is a write this replayer refuses to the error queue — the same
   * judgement the `crcbl-wgpu` backend makes. A missing encoder or an
   * unresolvable buffer also goes to the error queue.
   *
   * @param {bigint} sequence
   * @param {{ buffer: { index: number, generation: number }, offset: bigint,
   *   size: bigint, value: number }} command
   */
  #clearBuffer(sequence, command) {
    const named = `buffer clear (command ${sequence})`;
    if (!this.#state.currentEncoder) {
      this.#deviceError(`${named} was recorded with no command encoder open`);
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#deviceError(
        `${named} clears buffer ${command.buffer.index}.${command.buffer.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    this.#state.currentEncoder.clearBuffer(
      buffer,
      Number(command.offset),
      Number(command.size)
    );
  }

  /**
   * Uploads bytes into a buffer through the queue — `Device::write_buffer`.
   *
   * ON THE QUEUE, NOT AN ENCODER. `write_buffer` is a `Device` method, not a
   * `CommandEncoder` one, so this needs {@link #device} rather than an open
   * encoder — `queue.writeBuffer` submits its own copy directly, between frames
   * and without a command buffer. A write before any device opened, or of an
   * unresolvable buffer, goes to the error queue naming the handle rather than
   * throwing — {@link Replayer#clearBuffer}'s judgement.
   *
   * The `u64` offset arrives as `BigInt` and is narrowed with `Number` for the
   * WebGPU call, exactly as {@link Replayer#clearBuffer}'s is: an offset past
   * `Number.MAX_SAFE_INTEGER` is not one this seam produces. The bytes are the
   * `Uint8Array` the decoder read them into.
   *
   * @param {bigint} sequence
   * @param {{ buffer: { index: number, generation: number }, offset: bigint,
   *   data: Uint8Array }} command
   */
  #writeBuffer(sequence, command) {
    const named = `buffer write (command ${sequence})`;
    if (!this.#state.device) {
      this.#deviceError(`${named} ran before any device opened`);
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#deviceError(
        `${named} writes buffer ${command.buffer.index}.${command.buffer.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    this.#state.device.queue.writeBuffer(
      buffer,
      Number(command.offset),
      command.data
    );
  }

  /**
   * Records a buffer→buffer copy on the implicit-current encoder — the path a
   * dispatch's storage-buffer output takes to a host-readable buffer.
   *
   * On the encoder, NOT a pass: a copy is recorded between passes, so this needs
   * {@link #currentEncoder} rather than an open pass. A missing encoder or an
   * unresolvable source or destination buffer goes to the error queue naming the
   * handle, {@link Replayer#copyImageToBuffer}'s judgement.
   *
   * The three `u64` fields — the two offsets and the size — arrive as `BigInt`
   * and are narrowed with `Number` for the WebGPU call, exactly as
   * {@link Replayer#copyImageToBuffer}'s `bufferOffset` is: a copy region past
   * `Number.MAX_SAFE_INTEGER` is not one this seam produces.
   *
   * @param {bigint} sequence
   * @param {{ copy: { src: { index: number, generation: number },
   *           srcOffset: bigint, dst: { index: number, generation: number },
   *           dstOffset: bigint, size: bigint } }} command
   */
  #copyBufferToBuffer(sequence, command) {
    const named = `buffer→buffer copy (command ${sequence})`;
    if (!this.#state.currentEncoder) {
      this.#deviceError(`${named} was recorded with no command encoder open`);
      return;
    }
    const { copy } = command;
    const src = this.#state.buffers.get(copy.src);
    if (src === undefined) {
      this.#deviceError(
        `${named} copies from buffer ${copy.src.index}.${copy.src.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    const dst = this.#state.buffers.get(copy.dst);
    if (dst === undefined) {
      this.#deviceError(
        `${named} copies into buffer ${copy.dst.index}.${copy.dst.generation}, ` +
          'which this replayer holds no live buffer under'
      );
      return;
    }
    this.#state.currentEncoder.copyBufferToBuffer(
      src,
      Number(copy.srcOffset),
      dst,
      Number(copy.dstOffset),
      Number(copy.size)
    );
  }

  /**
   * The documented no-op: a pipeline barrier records NOTHING on the encoder.
   *
   * THIS IS THE ONE ARM WHOSE CORRECTNESS IS "DOES NOTHING, ON PURPOSE." WebGPU
   * serialises its single implicit queue and inserts every hazard barrier itself
   * — the same reason a `Submit`'s `waits`/`signals` have no home (see
   * {@link Replayer#submit}) — so there is no transition for this to record and
   * nothing for a `commandEncoder` to do with the barrier lists. wasm still sends
   * them for wire fidelity (the barrier is a faithful transposition of the HAL
   * call), and {@link decodeCommand} decodes them whole, but replay ends here.
   *
   * Unlike the copies and the fill, this does NOT route a missing encoder to the
   * error queue: a barrier with no encoder open is still nothing to do, so there
   * is no failure to report. It is recognised — reaching this method rather than
   * the dispatch `default` throw is the whole point — and it returns having
   * touched neither {@link Replayer#currentEncoder} nor the device.
   *
   * @param {bigint} _sequence
   * @param {{ buffers: object[], images: object[], global: boolean }} _command
   */
  #pipelineBarrier(_sequence, _command) {
    // Intentionally empty — see the doc comment above.
  }

  /**
   * Seals the implicit-current encoder into a command buffer at the handle wasm
   * allocated.
   *
   * A FINISH WITH NO ENCODER OPEN IS A MALFORMED STREAM, into the error queue.
   * On success `#currentEncoder` is cleared, so a stray recording command after
   * it is a named error rather than a call on a finished encoder.
   *
   * @param {bigint} sequence
   * @param {{ commandBuffer: { index: number, generation: number } }} command
   */
  #finish(sequence, command) {
    if (!this.#state.currentEncoder) {
      this.#deviceError(
        `an encoder was finished (command ${sequence}) with none open`
      );
      return;
    }
    let buffer;
    try {
      buffer = this.#state.currentEncoder.finish();
    } catch (error) {
      this.#deviceError(
        `the command buffer ${command.commandBuffer.index}.${command.commandBuffer.generation} ` +
          `(command ${sequence}) could not be finished: ${String(error)}`
      );
      this.#state.currentEncoder = null;
      this.#state.currentPass = null;
      this.#state.currentComputePass = null;
      this.#state.debugGroups.length = 0;
      return;
    }
    this.#state.commandBuffers.insert(command.commandBuffer, buffer);
    this.#state.currentEncoder = null;
    this.#state.currentPass = null;
    this.#state.currentComputePass = null;
    this.#state.debugGroups.length = 0;
  }

  /**
   * Submits command buffers to the device's one implicit queue.
   *
   * A NON-EMPTY `waits` OR `signals` IS REFUSED BY NAME. WebGPU serialises its
   * single queue and inserts hazard barriers itself, so it has no semaphores at
   * all — dropping a wait would be a silent synchronisation bug, and the engine's
   * real frame will carry them, so this is the loud refusal
   * the stream's conventions ask for rather than a quiet
   * omission. An unresolvable command buffer is refused too. Both are the far
   * side's bug, so both go to the error queue rather than throwing.
   *
   * @param {bigint} sequence
   * @param {object} command
   */
  #submit(sequence, command) {
    const named = `submit (command ${sequence})`;
    if (!this.#state.device) {
      this.#deviceError(`${named} ran before any device opened`);
      return;
    }
    if (command.waits.length > 0 || command.signals.length > 0) {
      this.#deviceError(
        `${named} carries ${command.waits.length} wait(s) and ${command.signals.length} ` +
          'signal(s), and WebGPU has no semaphores to satisfy them — its single queue ' +
          'is ordered and it inserts hazard barriers itself'
      );
      return;
    }
    const buffers = [];
    for (let i = 0; i < command.commandBuffers.length; i += 1) {
      const handle = command.commandBuffers[i];
      const buffer = this.#state.commandBuffers.get(handle);
      if (buffer === undefined) {
        this.#deviceError(
          `${named} names command buffer ${handle.index}.${handle.generation}, which this ` +
            'replayer holds no finished command buffer under'
        );
        return;
      }
      buffers.push(buffer);
    }
    this.#state.device.queue.submit(buffers);
  }

  /**
   * Starts a readback: maps the buffer asynchronously and files the in-flight
   * request under the handle wasm allocated.
   *
   * NO REPLY — the handle came in with the command, so nothing is waiting to
   * learn it; {@link Replayer#pollReadback} is what is answered. The `mapAsync`
   * is NOT awaited inside `replay`: the request is filed `'mapping'`, and when
   * the promise resolves the mapped range is copied out and the state becomes
   * `'ready'`. Copied, not viewed — `getMappedRange` returns a view that
   * `unmap`/destroy invalidates, so a poll a frame later would read a detached
   * buffer.
   *
   * REFUSALS WEBGPU CANNOT EXPRESS, each into the error queue AND onto the
   * request itself: a request before any device opened, a `Some` `after` (a
   * semaphore wait — WebGPU's `mapAsync` is exactly "everything submitted so
   * far", the `None` case, and it has no way to wait on a value), and an
   * unresolvable buffer. A `mapAsync` that rejects — a buffer destroyed before
   * it resolved, a range the browser will not map — and a `getMappedRange` that
   * throws after it resolved land there too. A DEVICE LOST MID-MAP DOES NOT:
   * it is one event for the whole replayer rather than this request's own
   * failure, so {@link Replayer#loseDevice} files it on every entry in flight
   * with the reason the loss composed, and the `AbortError` that then arrives
   * here is left alone.
   *
   * BOTH DESTINATIONS, AND THEY ANSWER DIFFERENT QUESTIONS. The error queue is
   * what `Device::take_error` drains, which tells the engine its device is
   * unwell; {@link Replayer#pollReadback} is what tells the one caller waiting
   * on *these bytes* that they are never arriving. Recording only the first is
   * what used to leave a request filed `'mapping'` for ever, with
   * `poll_readback` answering `Pending` every frame to a caller that had no
   * other way to stop.
   *
   * NEITHER DESTINATION HEARS FROM A READBACK THAT WAS ABANDONED. A caller may
   * {@link Replayer#destroyReadback} one whose map has not settled — the seam
   * allows it, and `crcbl-render`'s culling-statistics ring releases a slot's
   * request once per frame whether or not it settled — and the `unmap` that
   * release consists of is specified to reject the map in flight with an
   * `AbortError`. That rejection is this replayer cancelling its
   * own request, not the device reporting a fault, so the handlers below leave
   * on the flag rather than filing it; see {@link Replayer#destroyReadback} for
   * why there is nothing to tell it apart from a genuine one by.
   *
   * @param {bigint} sequence
   * @param {object} command
   */
  #requestReadback(sequence, command) {
    const named = `readback ${command.readback.index}.${command.readback.generation} (command ${sequence})`;
    if (!this.#state.device) {
      this.#failReadback(
        command.readback,
        `${named} was requested before any device opened`
      );
      return;
    }
    if (command.after !== null) {
      this.#failReadback(
        command.readback,
        `${named} names an 'after' semaphore, which WebGPU has no way to wait on — ` +
          'its mapAsync observes everything submitted so far and nothing finer'
      );
      return;
    }
    const buffer = this.#state.buffers.get(command.buffer);
    if (buffer === undefined) {
      this.#failReadback(
        command.readback,
        `${named} reads buffer ${command.buffer.index}.${command.buffer.generation}, which this ` +
          'replayer holds no live buffer under'
      );
      return;
    }
    const offset = Number(command.offset);
    const size = Number(command.size);
    const entry = {
      buffer,
      offset,
      size,
      state: 'mapping',
      bytes: null,
      reason: null,
      abandoned: false,
    };
    this.#state.readbacks.insert(command.readback, entry);
    this.#state.inFlight += 1;
    buffer
      .mapAsync(GPU_MAP_READ, offset, size)
      .then(() => {
        // Resolved and then destroyed, in that order and inside one turn of the
        // event loop: the destroy has already unmapped, so there is nothing left
        // to copy out and `getMappedRange` would throw on a buffer whose mapping
        // is gone. Nobody can ask for the bytes either — the entry left the
        // table with the destroy.
        if (entry.abandoned) return;
        // The device died while this was in flight: the entry is already filed
        // `'failed'` with the loss, and a map that somehow resolved anyway is
        // reading memory a dead device owns.
        if (this.#state.lost !== null) return;
        // A fresh copy: `getMappedRange` is a view onto memory `unmap` reclaims,
        // so the bytes have to leave it before a destroy can.
        entry.bytes = new Uint8Array(
          buffer.getMappedRange(offset, size).slice(0)
        );
        entry.state = 'ready';
      })
      .catch((error) => {
        // The `.catch` covers the `.then` above it as well as the map, which is
        // deliberate: a buffer destroyed between the two makes `getMappedRange`
        // throw, and that is the same outcome for the same request.
        //
        // Except when the request was abandoned, where the rejection is the
        // destroy's own `unmap` arriving back. Filing it made the ordinary
        // release of an outstanding readback look like a device fault, and
        // `Engine::acquire` takes any `take_error` message as a reason to stop
        // the frame loop.
        if (entry.abandoned) return;
        // AND WHEN THE DEVICE DIED, THIS REJECTION IS THE DEATH ARRIVING
        // THROUGH THIS CALL. WebGPU rejects an outstanding map with an
        // `AbortError` when the device goes, and filing that is how a lost
        // device got reported as "readback N could not be mapped: AbortError" —
        // a sentence naming a call that was fine. {@link Replayer#loseDevice}
        // has already filed this entry with the loss by then, so the rejection
        // is left alone — "by then" being the specification's order for "lose
        // the device", which resolves `lost` before it completes the steps that
        // wait on a loss, and what a real browser was watched doing under a real
        // loss. `docs/browser.md` records the one ordering that does not
        // hold.
        if (this.#state.lost !== null) return;
        const reason = `${named} could not be mapped: ${String(error)}`;
        this.#deviceError(reason);
        entry.state = 'failed';
        entry.reason = reason;
      })
      .finally(() => {
        this.#state.inFlight -= 1;
      });
  }

  /**
   * Files a readback as failed before it ever reached the browser, and records
   * the reason on the error queue too.
   *
   * The entry exists so the poll has something to answer: a refusal that filed
   * nothing leaves {@link Replayer#pollReadback} looking at an absent handle,
   * which is the same dead end from the caller's side.
   *
   * @param {{ index: number, generation: number }} readback
   * @param {string} reason
   */
  #failReadback(readback, reason) {
    this.#deviceError(reason);
    this.#state.readbacks.insert(readback, {
      buffer: null,
      offset: 0,
      size: 0,
      state: 'failed',
      bytes: null,
      reason,
      abandoned: false,
    });
  }

  /**
   * Answers where a readback has got to, on the reply channel.
   *
   * ANSWERED WITHIN THE CALL, like {@link surfaceCaps}: the map runs on
   * its own promise and this only reads the state it left, so deferring would add
   * a frame for nothing. A `'ready'` request answers {@link ReplyWriter#readbackReady}
   * with the copied bytes, a `'failed'` one {@link ReplyWriter#readbackFailed}
   * with the reason, and anything else {@link ReplyWriter#readbackPending}. Every
   * path queues exactly one reply naming this command's sequence, because a poll
   * that named nothing would leave the far side waiting for ever.
   *
   * PENDING IS ONLY HONEST WHILE SOMETHING IS STILL COMING. `Pending` means "ask
   * again next frame", so answering it to a request that has settled the wrong
   * way is an instruction to poll for ever — the caller has no deadline and no
   * other channel. That is why a rejected map and a handle nothing was requested
   * under both answer `ReadbackFailed`: neither will ever produce bytes, and the
   * far side turns the reason into a `HalError::DeviceLost` the caller can act
   * on. The error queue still gets a copy, for the engine's own health check.
   *
   * @param {bigint} sequence
   * @param {{ readback: { index: number, generation: number } }} command
   */
  #pollReadback(sequence, command) {
    const entry = this.#state.readbacks.get(command.readback);
    if (entry === undefined) {
      const reason =
        `poll (command ${sequence}) names readback ` +
        `${command.readback.index}.${command.readback.generation}, which this replayer holds ` +
        'no in-flight readback under';
      this.#deviceError(reason);
      this.#state.replies.readbackFailed(sequence, command.readback, reason);
      this.#state.queued = true;
      return;
    }
    if (entry.state === 'ready') {
      this.#state.replies.readbackReady(
        sequence,
        command.readback,
        entry.bytes
      );
    } else if (entry.state === 'failed') {
      this.#state.replies.readbackFailed(
        sequence,
        command.readback,
        entry.reason
      );
    } else {
      this.#state.replies.readbackPending(sequence, command.readback);
    }
    this.#state.queued = true;
  }

  /**
   * Releases a readback and unmaps its buffer.
   *
   * `GPUBuffer.unmap()` is the release WebGPU calls for — abandoning a readback
   * without it leaks a mapped buffer — and it is what makes destroying a readback
   * an explicit op on this seam. It does NOT destroy the buffer: the buffer has
   * its own `DestroyBuffer`.
   *
   * A DESTROY THAT NAMES NOTHING LIVE IS A NO-OP, in both of its ways — an empty
   * slot and a stale generation — because {@link HandleTable#remove} answers
   * `undefined` for both. A request refused before it reached the browser has no
   * buffer to unmap either: nothing was ever mapped for it.
   *
   * DESTROYING ONE WHOSE MAP HAS NOT SETTLED IS LEGAL, AND IT IS WHAT `abandoned`
   * IS FOR. `unmap()`'s first specified step is "if `this.[[pending_map]]` is not
   * null, reject `this.[[pending_map]]` with an `AbortError`", so cancelling a
   * map in flight is not a misuse of WebGPU — it *is* WebGPU's cancellation, and
   * the rejection is the acknowledgement rather than a failure. The flag is set
   * before the `unmap` so that {@link Replayer#requestReadback}'s handlers, which
   * hold this same entry, can leave rather than file it. Without it a caller that
   * gave up on an outstanding readback got the cancellation back as a device
   * error, which is what `Engine::acquire` stops the frame loop over.
   *
   * NOTHING TELLS THAT REJECTION APART FROM A GENUINE ONE, which is why the flag
   * and not a check of the error. WebGPU rejects a map with an `AbortError` when
   * the device is lost too, and the specification's map-failure steps say so in
   * as many words: "this is the same error type produced by cancelling the map
   * using `unmap()`". A device lost is not told apart *here* either, and does
   * not have to be: {@link Replayer#loseDevice} has already recorded it and
   * failed this entry with the reason by the time such a rejection arrives, so
   * the handler leaves on that rather than on this flag.
   *
   * THE SETTLED STATES NEED NO BRANCH. The same steps end "if `this.[[mapping]]`
   * is null, return", so unmapping a request whose map rejected — mapped nothing,
   * holds nothing — is a no-op rather than an error, and a `'ready'` one has had
   * its bytes copied out already.
   *
   * @param {{ readback: { index: number, generation: number } }} command
   */
  #destroyReadback(command) {
    const entry = this.#state.readbacks.remove(command.readback);
    if (!entry?.buffer) return;
    entry.abandoned = true;
    entry.buffer.unmap();
  }

  /**
   * Lets go of a finished command buffer.
   *
   * **Letting go is the whole of the release**: a `GPUCommandBuffer` has no
   * `destroy()`, so dropping the reference is everything there is to do, exactly
   * as it is for a pipeline or a view. A destroy naming nothing live is a no-op
   * in both of its ways.
   *
   * @param {{ commandBuffer: { index: number, generation: number } }} command
   */
  #destroyCommandBuffer(command) {
    this.#state.commandBuffers.remove(command.commandBuffer);
  }

  /**
   * The documented no-op: **WebGPU has no query reset**, so this records
   * nothing.
   *
   * A `GPUQuerySet` is not a pool a caller re-arms, and the specification defines
   * an unwritten query to resolve as zero — so there is nothing for a reset to do
   * and nothing it could break. The seam requires every caller to record one all
   * the same, because Vulkan forbids reading a pool that was never reset and
   * making everybody call it keeps the Vulkan path from being the special case.
   *
   * **What it does do is check**, and that is the reason the command crosses at
   * all: `CommandEncoder::reset_query_set` returns `()`, so a range naming a set
   * this replayer does not hold — or running past that set's `count` — has
   * nowhere else to be reported. Recording nothing and checking nothing would be
   * indistinguishable from the command never having been sent.
   *
   * @param {bigint} sequence
   * @param {{ set: { index: number, generation: number }, firstQuery: number,
   *           queryCount: number }} command
   */
  #resetQuerySet(sequence, command) {
    const named = `a query reset (command ${sequence})`;
    if (!this.#state.currentEncoder) {
      this.#deviceError(`${named} ran with no command encoder open`);
      return;
    }
    this.#resolveQueryRange(named, command);
  }

  /**
   * Copies a query range into a buffer — `resolveQuerySet(querySet, firstQuery,
   * queryCount, destination, destinationOffset)`.
   *
   * **ON THE ENCODER, NOT A PASS.** `resolveQuerySet` is a `GPUCommandEncoder`
   * method, so a stream that reached it with a pass still open is a malformed
   * recording; it goes to the error queue rather than throwing, which is
   * {@link Replayer#setScissor}'s judgement about a mid-frame ordering fault.
   *
   * **TWO VALIDATION RULES ARE REFUSED BY NAME HERE**, and both are WebGPU's
   * rather than this stream's:
   *
   *   * `destinationOffset` must be a multiple of
   *     {@link QUERY_RESOLVE_BUFFER_ALIGNMENT}. `wgpu-core`'s
   *     `command::query::resolve_query_set` checks
   *     `destination_offset.is_multiple_of(QUERY_RESOLVE_BUFFER_ALIGNMENT)`
   *     before anything else about the call.
   *   * `destination` must carry `GPUBufferUsage.QUERY_RESOLVE`. The same
   *     function calls `check_usage(BufferUsages::QUERY_RESOLVE)` on it, and
   *     `GPUBuffer.usage` is readable here so the check needs nothing the
   *     browser has not already published.
   *
   * Both would otherwise be a WebGPU validation error reported on the device — a
   * frame later, attributed to no command — so naming them at the command that
   * carried them is what makes the diagnosis the recording rather than the
   * device.
   *
   * @param {bigint} sequence
   * @param {{ set: { index: number, generation: number }, firstQuery: number,
   *           queryCount: number, dst: { index: number, generation: number },
   *           dstOffset: bigint }} command
   */
  #resolveQuerySet(sequence, command) {
    const named = `a query resolve (command ${sequence})`;
    if (!this.#state.currentEncoder) {
      this.#deviceError(`${named} ran with no command encoder open`);
      return;
    }
    if (this.#state.currentPass || this.#state.currentComputePass) {
      this.#deviceError(
        `${named} ran inside an open pass, and resolveQuerySet is a GPUCommandEncoder method`
      );
      return;
    }
    const entry = this.#resolveQueryRange(named, command);
    if (!entry) return;
    const dst = this.#state.buffers.get(command.dst);
    if (dst === undefined) {
      this.#deviceError(
        `${named} resolves into buffer ${command.dst.index}.${command.dst.generation}, which this ` +
          'replayer holds no live buffer under'
      );
      return;
    }
    if (command.dstOffset % QUERY_RESOLVE_BUFFER_ALIGNMENT !== 0n) {
      this.#deviceError(
        `${named} resolves at destination offset ${command.dstOffset}, which WebGPU requires to ` +
          `be a multiple of ${QUERY_RESOLVE_BUFFER_ALIGNMENT}`
      );
      return;
    }
    if ((dst.usage & GPU_BUFFER_USAGE.QUERY_RESOLVE) === 0) {
      this.#deviceError(
        `${named} resolves into a buffer whose usage ${dst.usage} does not include ` +
          `QUERY_RESOLVE (${GPU_BUFFER_USAGE.QUERY_RESOLVE})`
      );
      return;
    }
    this.#state.currentEncoder.resolveQuerySet(
      entry.set,
      command.firstQuery,
      command.queryCount,
      dst,
      Number(command.dstOffset)
    );
  }

  /**
   * Resolves a command's query set and checks its range against that set's
   * `count`.
   *
   * Shared by the reset, the resolve and the direct read because all three name a
   * range of one set and all three are wrong in the same two ways — and because
   * an out-of-range range is what WebGPU reports out of band, so each of them
   * needs the same sentence at the command rather than a device error a frame
   * later.
   *
   * @param {string} named
   * @param {{ set: { index: number, generation: number }, firstQuery: number,
   *           queryCount: number }} command
   * @returns {{ set: GPUQuerySet, count: number } | null} The entry, or `null`
   *   once the reason is on the error queue.
   */
  #resolveQueryRange(named, command) {
    const entry = this.#state.querySets.get(command.set);
    if (entry === undefined) {
      this.#deviceError(
        `${named} names query set ${command.set.index}.${command.set.generation}, which this ` +
          'replayer holds no live query set under'
      );
      return null;
    }
    if (command.firstQuery + command.queryCount > entry.count) {
      this.#deviceError(
        `${named} covers queries ${command.firstQuery}..` +
          `${command.firstQuery + command.queryCount} of a ${entry.count}-query set`
      );
      return null;
    }
    return entry;
  }

  /**
   * Answers a direct query read — the values, on the reply channel.
   *
   * **WEBGPU CANNOT READ A `GPUQuerySet` AT ALL**, which is the whole shape of
   * this method: there is no accessor, so the only way to a value is to resolve
   * the range into a buffer, copy that into a mappable one and map it. Three
   * objects and a submit for what the seam calls a read, and it is not an
   * extravagance — it is what the API offers.
   *
   * ANSWERED LATER, like {@link enumerateAdapters} and unlike
   * {@link Replayer#pollReadback}: the map is a promise, so the reply is queued
   * when it settles rather than inside this call. The far side's
   * `Device::query_results` reports that the answer is not here yet and asks
   * again next frame, which is the same protocol `Device::take_error` runs.
   *
   * **EXACTLY ONE REPLY ON EVERY PATH, AND AN EMPTY ONE MEANS FAILED.**
   * `Reply::QueryResults` has no failed counterpart, and a sequence nobody
   * answers stays registered on the far side for ever — so a read this replayer
   * cannot serve is answered with an empty `values` list and its reason goes on
   * the error queue. Empty is unambiguous because the seam never asks for zero
   * values: `Device::query_results` with an empty `out` is answered without
   * touching the wire.
   *
   * @param {bigint} sequence
   * @param {{ set: { index: number, generation: number }, firstQuery: number,
   *           queryCount: number }} command
   */
  #queryResults(sequence, command) {
    const named = `a query read (command ${sequence})`;
    if (!this.#state.device) {
      this.#failQueryResults(
        sequence,
        command,
        `${named} ran before any device opened`
      );
      return;
    }
    const entry = this.#state.querySets.get(command.set);
    if (entry === undefined) {
      this.#failQueryResults(
        sequence,
        command,
        `${named} names query set ${command.set.index}.${command.set.generation}, which this ` +
          'replayer holds no live query set under'
      );
      return;
    }
    if (command.firstQuery + command.queryCount > entry.count) {
      this.#failQueryResults(
        sequence,
        command,
        `${named} covers queries ${command.firstQuery}..` +
          `${command.firstQuery + command.queryCount} of a ${entry.count}-query set`
      );
      return;
    }
    const bytes = command.queryCount * QUERY_RESULT_BYTES;
    let resolved;
    let mapped;
    try {
      // Both are this replayer's own and neither outlives the read: the scratch
      // one exists because `resolveQuerySet` needs a QUERY_RESOLVE destination
      // and the mappable one because MAP_READ may not be combined with it.
      resolved = this.#state.device.createBuffer({
        label: 'crcbl query resolve',
        size: bytes,
        usage: GPU_BUFFER_USAGE.QUERY_RESOLVE | GPU_BUFFER_USAGE.COPY_SRC,
      });
      mapped = this.#state.device.createBuffer({
        label: 'crcbl query readback',
        size: bytes,
        usage: GPU_BUFFER_USAGE.COPY_DST | GPU_BUFFER_USAGE.MAP_READ,
      });
      const encoder = this.#state.device.createCommandEncoder({
        label: 'crcbl query read',
      });
      encoder.resolveQuerySet(
        entry.set,
        command.firstQuery,
        command.queryCount,
        resolved,
        0
      );
      encoder.copyBufferToBuffer(resolved, 0, mapped, 0, bytes);
      this.#state.device.queue.submit([encoder.finish()]);
    } catch (error) {
      resolved?.destroy();
      mapped?.destroy();
      this.#failQueryResults(
        sequence,
        command,
        `${named} could not be recorded: ${String(error)}`
      );
      return;
    }
    this.#state.inFlight += 1;
    mapped
      .mapAsync(GPU_MAP_READ, 0, bytes)
      .then(() => {
        // A fresh copy for `getMappedRange`'s reason — the view is onto memory
        // the destroy below reclaims — and a `BigUint64Array` because a resolved
        // query is a `u64` and the reply writer takes `BigInt`s.
        const values = [
          ...new BigUint64Array(mapped.getMappedRange(0, bytes).slice(0)),
        ];
        this.#state.replies.queryResults(
          sequence,
          command.set,
          command.firstQuery,
          values
        );
        this.#state.queued = true;
      })
      .catch((error) => {
        this.#failQueryResults(
          sequence,
          command,
          `${named} could not be mapped: ${String(error)}`
        );
      })
      .finally(() => {
        resolved.destroy();
        mapped.destroy();
        this.#state.inFlight -= 1;
      });
  }

  /**
   * Answers a query read that cannot be served: an empty value list, and the
   * reason on the error queue.
   *
   * Both destinations, for {@link Replayer#requestReadback}'s reason — the error
   * queue is what tells the engine its device is unwell, and the reply is what
   * stops the one caller waiting on *these values* from waiting for ever.
   *
   * @param {bigint} sequence
   * @param {{ set: { index: number, generation: number }, firstQuery: number }} command
   * @param {string} reason
   */
  #failQueryResults(sequence, command, reason) {
    this.#deviceError(reason);
    this.#state.replies.queryResults(
      sequence,
      command.set,
      command.firstQuery,
      []
    );
    this.#state.queued = true;
  }

  /**
   * Opens this flush's error scopes on the device, or answers `null`.
   *
   * WHAT THIS BUYS, AND WHAT IT DOES NOT. WebGPU reports its own validation and
   * out-of-memory failures **on the device rather than to the call**, so
   * `createBuffer` returns a plausible `GPUBuffer` and the refusal arrives
   * later with no currently-executing command to name — which is why
   * {@link Replayer#takeError}'s queue used to record every one of them as the
   * device's and unattributed. A scope around the flush changes what can be
   * said about them from nothing to a **range**: the failure came from one of
   * the commands between the first and last sequence this flush replayed.
   *
   * **IT IS STILL NOT SYNCHRONOUS WITH THE FAILING CALL, and per-command scopes
   * would not have been either.** `popErrorScope` hands back a promise, so the
   * attribution exists a round trip after the frame it belongs to whatever the
   * granularity. What per-command would buy over this is precision — one
   * sequence instead of a range — and
   * `web/tools/error-scope-bench.mjs` is what measured the price of that
   * precision.
   *
   * **A GPU-TIMELINE ERROR IS ATTRIBUTED TO THE FLUSH THAT ISSUED IT, NOT TO
   * WHICHEVER ONE HAPPENS TO BE OPEN WHEN IT SURFACES.** WebGPU routes an error
   * to the scope that was current when the operation was *issued*, so a
   * submission this flush made that fails after `replay` has returned still
   * lands in this flush's scope rather than in the next frame's.
   *
   * `null` — an unscoped flush — for the two states where there is nothing to
   * push onto: no device has opened yet, and a device that is already lost.
   * Both are exactly the states in which the commands are not reaching WebGPU
   * either, so there is no error for a scope to capture.
   *
   * @returns {GPUDevice | null} The device the scopes were pushed on.
   */
  #openErrorScopes() {
    const device = this.#state.device;
    if (device === null || this.#state.lost !== null) return null;
    // Unguarded, for the reason {@link requestDevice} registers its
    // listener unguarded: `pushErrorScope` is on every `GPUDevice`, and a stub
    // that has none should fail loudly rather than quietly stop attributing.
    for (const filter of ERROR_SCOPE_FILTERS) device.pushErrorScope(filter);
    return device;
  }

  /**
   * Pops this flush's scopes and files whatever they caught, stamped with the
   * sequence range the flush covered.
   *
   * **THE CAPTURED ERRORS GO TO THE SAME LOG `uncapturederror` FEEDS, AND THAT
   * IS THE WHOLE POINT.** A scope is exclusive rather than additional: an error
   * it captures never reaches the listener {@link requestDevice}
   * registered. So a `popErrorScope` whose result went anywhere but
   * {@link Replayer#deviceError} would not merely fail to attribute — it would
   * make the device stop reporting altogether, on a path where every gate stays
   * green because nothing counts errors that were never delivered.
   * `web/tools/gpu-replay.mjs` holds the arms that fail when that path is cut.
   *
   * **THE ATTRIBUTED LINE ARRIVES AFTER THE REPLAYER'S OWN REFUSALS FROM THE
   * SAME FLUSH.** Those are pushed inside the call; this one is pushed when the
   * promise settles, a round trip later. The log's order is still "what went
   * wrong first is what caused the rest" for everything the replayer decided
   * itself, and the device's own answer about a flush lands after it — which is
   * the order it landed in before this existed, through the listener.
   *
   * A REJECTION IS NOT SWALLOWED. `popErrorScope` rejects when the device is
   * lost, which {@link Replayer#loseDevice} has already recorded as the terminal
   * thing it is, so that case adds nothing; anything else is this replayer
   * having lost track of the scope stack and is filed as the fault it is.
   *
   * @param {GPUDevice} device What {@link Replayer#openErrorScopes} returned.
   * @param {bigint} baseSequence The sequence of the flush's first command.
   * @param {number} count How many commands it carried; at least one.
   */
  #closeErrorScopes(device, baseSequence, count) {
    const last = BigInt.asUintN(64, baseSequence + BigInt(count - 1));
    const during =
      last === baseSequence
        ? `during command ${baseSequence}`
        : `during commands ${baseSequence}–${last}`;
    for (let i = 0; i < ERROR_SCOPE_FILTERS.length; i += 1) {
      device.popErrorScope().then(
        (error) => {
          // Null is the ordinary answer: a scope that caught nothing. Only a
          // `GPUError` is worth a line.
          if (!error) return;
          this.#deviceError(
            `the device reported ${String(error.message ?? error)} ${during}`
          );
        },
        (reason) => {
          if (this.#state.lost !== null) return;
          this.#deviceError(
            `the device's error scope ${during} could not be popped: ${String(reason)}`
          );
        }
      );
    }
  }

  /**
   * Records an error the far side will take through `Device::take_error`.
   *
   * @param {string} message
   */
  #deviceError(message) {
    this.#state.errors.push(message);
  }

  /**
   * Records that `GPUDevice.lost` settled, and settles everything waiting on the
   * device with it.
   *
   * **A LOSS IS NOT AN ERROR ON A WORKING DEVICE**, which is why this does not
   * simply push a line and return. `lost` settles once and every object made on
   * that device is unusable from then on, so the loss is written to
   * {@link Replayer#lost} — the state {@link Replayer#replay} consults before
   * every command — and the queue gets it once, as the *first* thing a reader
   * sees, rather than once per call that then failed for a reason of its own.
   *
   * **A DELIBERATE DESTROY IS NOT A FAILURE AND IS NOT REPORTED AS ONE.**
   * `GPUDeviceLostReason` is exactly `'destroyed'` and `'unknown'`, and the
   * specification reaches `'destroyed'` down one path only — the page calling
   * `GPUDevice.destroy()`. Nothing in this engine calls it: teardown is
   * `demo.js`'s `pagehide` handler, which runs `shutdown()` and lets the page
   * go, and the specification says a device merely collected never settles
   * `lost` at all. So a `'destroyed'` loss is somebody tearing down on purpose,
   * and putting it on the error queue would hand `Engine::acquire` a reason to
   * report a failure on every ordinary page close. It is still terminal — a
   * destroyed device serves nothing either — so it is recorded, and the
   * commands and readbacks behind it are answered exactly as any other loss is.
   *
   * **THE READBACKS IN FLIGHT ARE FAILED HERE, WITH THE LOSS.** WebGPU rejects
   * an outstanding `mapAsync` with an `AbortError` when the device goes, and
   * that name says nothing about why; the reason the caller needs is this one.
   *
   * **AND SO ARE THE ONES A REJECTION HAS ALREADY CLAIMED, WHICH IS THE HALF
   * THAT CANNOT BE LEFT TO ORDERING.** The specification's "lose the device"
   * resolves `lost` before it completes "any outstanding steps that are waiting
   * until device becomes lost", so a rejection *caused by the loss* arrives
   * after this and {@link Replayer#requestReadback}'s handler leaves it alone.
   * `GPUDevice.destroy()` does not follow that route: it cancels an outstanding
   * map through the *buffer*, and Chromium was watched rejecting one with
   * "Buffer was unmapped before mapping was resolved" a whole task ahead of
   * `lost`. So `rejected` — set by that handler, and true only of a reason a map
   * rejection wrote — is re-filed here too, and the entry ends up saying the
   * same thing whichever of the two the browser settled first.
   *
   * A rejection this replaces was pushed to the error queue when it landed and
   * cannot be taken back, so on that one path the queue reads the browser's
   * sentence before this one. `docs/browser.md` records what closing that
   * would take.
   *
   * @param {{ reason?: string, message?: string }} info The `GPUDeviceLostInfo`
   *   the promise resolved with.
   */
  #loseDevice(info) {
    // `lost` settles once, so a second call is a stub or a browser repeating
    // itself; the first loss is the one that explains the rest either way.
    if (this.#state.lost !== null) return;
    const reason = String(info?.reason ?? 'unknown');
    const message = String(info?.message ?? '');
    this.#state.lost = {
      reason,
      message,
      text: `the device was lost: ${reason}: ${message}`,
    };
    if (reason !== 'destroyed') this.#deviceError(this.#state.lost.text);
    for (const [, entry] of this.#state.readbacks.entries()) {
      if (entry.state !== 'mapping' && !entry.rejected) continue;
      entry.state = 'failed';
      entry.reason = this.#state.lost.text;
      entry.rejected = false;
    }
  }

  /**
   * Answers one command against a device that is gone.
   *
   * **THE SAME SENTENCE EVERY TIME.** Every reply this queues carries
   * {@link Replayer#lost}'s `text`, so a caller draining a frame's answers reads
   * one cause rather than a different downstream symptom per call. The loss
   * itself reached the error queue once, in {@link Replayer#loseDevice}, and is
   * not pushed again here: identical repeats would fill
   * {@link MAX_PENDING_ERRORS} and then be counted as dropped, which reads as a
   * flood of errors rather than the single event it was.
   *
   * **ONLY THE COMMANDS THAT OWE A REPLY APPEAR BELOW.** A `CreateBuffer` or a
   * `Draw` answers nothing on a healthy device either — its failures go to the
   * error queue, which already holds the loss — so there is nothing for it to
   * say here. The ones named are the ones a sequence is registered against on
   * the far side, and leaving any of them unanswered would strand that sequence
   * for ever, which is the one outcome worse than a failure.
   *
   * A name this replayer does not know is dropped rather than refused, unlike
   * {@link Replayer#replay}'s `default`: the opcode check exists to stop a
   * stream being executed wrongly, and past a loss nothing is executed at all.
   *
   * @param {bigint} sequence
   * @param {{ name: string }} command
   */
  #answerLost(sequence, command) {
    const reason = this.#state.lost.text;
    switch (command.name) {
      case 'EnumerateAdapters':
        // The adapter may well still be there — but a replayer that granted one
        // would then be asked to open a device on it, and this one is holding a
        // corpse. `NoAdapter` is the honest answer with the loss as its reason.
        replyNoAdapter(this.#state, sequence, reason);
        break;
      case 'RequestDevice':
        this.#state.replies.deviceFailed(
          sequence,
          reason.slice(0, MAX_REASON_CHARS),
          0n
        );
        this.#state.queued = true;
        break;
      case 'SurfaceCaps':
        this.#state.replies.surfaceCapsFailed(
          sequence,
          reason.slice(0, MAX_REASON_CHARS),
          SURFACE_CAPS_FAILURE.BACKEND
        );
        this.#state.queued = true;
        break;
      case 'RequestReadback':
        // Filed rather than ignored, for {@link Replayer#failReadback}'s
        // reason: a request that recorded nothing leaves the poll below looking
        // at an absent handle. The reason is not pushed to the error queue —
        // the loss that caused it is already there.
        this.#state.readbacks.insert(command.readback, {
          buffer: null,
          offset: 0,
          size: 0,
          state: 'failed',
          bytes: null,
          reason,
          abandoned: false,
        });
        break;
      case 'PollReadback':
        // The ordinary poll, because it already answers from the state the loss
        // left: `'failed'` with this reason for anything that was in flight or
        // has been asked for since. A readback that had already been copied out
        // still answers `Ready` with its bytes — they are in JS memory and a
        // dead device does not unmake them.
        this.#pollReadback(sequence, command);
        break;
      case 'QueryResults':
        // An empty value list, which is what a query read that cannot be served
        // answers — see {@link Replayer#failQueryResults}. The reason goes
        // nowhere new: this command's reason channel is the error queue, and the
        // loss is already the first thing in it.
        this.#state.replies.queryResults(
          sequence,
          command.set,
          command.firstQuery,
          []
        );
        this.#state.queued = true;
        break;
      case 'TakeError':
        // The one command that must still run: it is how the loss crosses to
        // wasm at all, and on a deliberate destroy it is how the far side hears
        // the queue is empty and nothing is wrong.
        this.#takeErrorCommand(sequence);
        break;
      default:
        break;
    }
  }

  /**
   * Answers a `TakeError`: the errors the device reported since wasm last asked.
   *
   * ANSWERED WITHIN THE CALL, and answered even when there is nothing to say —
   * an empty list. Silence is not an option: one command is answered exactly
   * once, and a sequence that is never answered stays registered on the far side
   * for ever. This command is asked again every time the engine's own queue runs
   * dry, so a replayer that stayed quiet on a healthy page would fill wasm's
   * waiting set and stop it asking anything at all.
   *
   * AT MOST `MAX_DEVICE_ERRORS`, AND THE REST ARE KEPT, NOT DROPPED. The cursor
   * only moves for the messages that go into this reply, so anything past the
   * cap is the next ask's — which is a frame later, and a frame later is what
   * this whole channel already is.
   *
   * The cursor is the `'wasm'` one, so nothing taken here is taken from
   * {@link Replayer#takeError} — see {@link DeviceErrorLog}.
   *
   * @param {bigint} sequence
   */
  #takeErrorCommand(sequence) {
    const messages = [];
    while (messages.length < MAX_DEVICE_ERRORS) {
      const message = this.#state.errors.take('wasm');
      if (message === null) break;
      messages.push(message);
    }
    this.#state.replies.deviceErrors(sequence, messages);
    this.#state.queued = true;
  }
}
