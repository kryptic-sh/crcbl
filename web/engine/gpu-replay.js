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

import { ReplyWriter } from './gpu-reply.js';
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
  answerLost,
  closeErrorScopes,
  loseDevice,
  openErrorScopes,
  takeErrorCommand,
} from './gpu-replay/error-scopes.js';
import {
  DeviceErrorLog,
  DeviceRequestError,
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
import {
  beginComputePass,
  beginDebugLabel,
  beginRenderPass,
  bindComputePipeline,
  bindGraphicsPipeline,
  bindGroup,
  bindIndexBuffer,
  createCommandEncoder,
  destroyCommandBuffer,
  dispatch,
  dispatchIndirect,
  draw,
  drawIndexed,
  drawIndexedIndirect,
  drawIndirect,
  endComputePass,
  endDebugLabel,
  endRenderPass,
  finish,
  insertDebugMarker,
  pipelineBarrier,
  pushConstants,
  setScissor,
  setStencilReference,
  setViewport,
} from './gpu-replay/passes.js';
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
  requestDevice,
  surfaceCaps,
} from './gpu-replay/presentation.js';
import {
  queryResults,
  resetQuerySet,
  resolveQuerySet,
} from './gpu-replay/queries.js';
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
  clearBuffer,
  copyBufferToBuffer,
  copyBufferToImage,
  copyImageToBuffer,
  copyImageToImage,
  destroyReadback,
  pollReadback,
  requestReadback,
  submit,
  writeBuffer,
} from './gpu-replay/transfers.js';
import {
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
       * {@link answerLost} is what a command gets instead of being run.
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
       * What was still in the handle tables when the last stream ended, or `null`
       * while one is running or none has ended.
       *
       * `crcbl-vk`'s `DeviceInner::drop` keeps no such field because it has a
       * destructor to hang the report on; this side has no device teardown to
       * observe, so the wasm ABI's `__crcbl_web_gpu_stream_ended` is the event and
       * this is where the answer it produced is kept.
       *
       * **AN EMPTY ARRAY IS NOT `null` AND THE DIFFERENCE IS THE POINT.** `[]` is a
       * run that ended holding nothing — the good outcome, and the only evidence
       * anywhere that the reporter ran at all. `null` is a run that has not ended,
       * *or* one whose teardown never reached this side: a channel nothing
       * parked, a shim that stopped pumping, a final frame that threw part-way.
       * Those two facts read identically off the warning alone, because the
       * warning is silence in both cases, which is why
       * `web/tools/browser-e2e.mjs` asserts on this field rather than on the
       * absence of a console line.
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
       * {@link beginRenderPass} says so rather than guessing.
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
       * Finished command buffers, filed by {@link finish} at the handle
       * wasm allocated and resolved by {@link submit}. Its own table for
       * {@link Replayer#computePipelines}'s reason — a handle carries no kind.
       *
       * @type {HandleTable<GPUCommandBuffer>}
       */
      commandBuffers: new HandleTable(),
      /**
       * In-flight readbacks, filed by {@link requestReadback} at the handle
       * wasm allocated. Each entry is
       * `{ buffer, offset, size, state, bytes, reason, abandoned }`: `state` is
       * `'mapping'` until `mapAsync` settles and `'ready'` or `'failed'` after,
       * `bytes` is the copied-out `Uint8Array` a `PollReadback` answers with, and
       * `reason` is the text it answers with instead when the map settled the wrong
       * way. A request this replayer refused outright is filed `'failed'` with no
       * `buffer` at all — the browser was never asked.
       *
       * `abandoned` is set by {@link destroyReadback} and read by the map's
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
       * {@link finish} and the next {@link createCommandEncoder}.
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
       * The render pass open on `currentEncoder`, or `null`. Set by
       * {@link beginRenderPass} and cleared by
       * {@link endRenderPass}.
       *
       * @type {GPURenderPassEncoder | null}
       */
      currentPass: null,
      /**
       * The compute pass open on `currentEncoder`, or `null`. Set by
       * {@link beginComputePass} and cleared by
       * {@link endComputePass}. Its own field beside `currentPass`
       * because a compute pass and a render pass are distinct WebGPU objects with
       * distinct methods, and {@link bindGroup} routes to whichever is open.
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
   * What {@link Replayer#liveObjects} answered when the last stream ended, or
   * `null` while one is running or none has ended.
   *
   * The reporter's receipt. An empty array is a stream that ended holding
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
   * the same messages to wasm through {@link takeErrorCommand}, on a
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
   * that produced more than `MAX_PENDING_ERRORS` (`errors.js`) learns that it
   * did rather than being told the first few were all there was.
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
      // A stream is running again, so what an earlier one ended with is no
      // longer the report: an open the browser refused ends its stream too, and
      // the run after it has its own leaks to name.
      this.#state.teardown = null;
      // THE SCOPES ARE OPENED BEFORE THE FIRST COMMAND AND CLOSED AFTER THE
      // LAST, WHICH IS WHAT MAKES THE ATTRIBUTION A SEQUENCE RANGE. See
      // {@link openErrorScopes}. `null` means this flush is unscoped —
      // no device yet, or a device that is already lost — and its errors reach
      // the `uncapturederror` listener as they always have.
      const scoped = openErrorScopes(this.#state);
      try {
        this.#replayEach(baseSequence, commands);
      } finally {
        // IN A `finally` BECAUSE THE SCOPE STACK IS THE DEVICE'S, NOT THIS
        // CALL'S. `replay` throws on a `ReplayError` and on a `SurfaceError`,
        // and a throw that left three scopes pushed would leave them there for
        // the life of the page — every later flush nesting three more, and every
        // one of those capturing errors nothing will ever pop.
        if (scoped !== null) {
          closeErrorScopes(this.#state, scoped, baseSequence, commands.length);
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
   * **ONCE PER ENDED STREAM, NOT ONCE A FRAME.** The `#teardown` guard is what
   * makes that true of this method, until commands replay again; the ABI makes
   * it true anyway, since a channel that has been let go answers a length of
   * zero and `takeCommandStream` stops returning frames at all. Both, because a
   * reporter that repeats is how a diagnostic stops being read.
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
        answerLost(this.#state, sequence, command);
        continue;
      }
      switch (command.name) {
        case 'EnumerateAdapters':
          enumerateAdapters(this.#state, sequence);
          break;
        case 'RequestDevice':
          requestDevice(this.#state, sequence, command, (info) =>
            loseDevice(this.#state, info)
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
          createCommandEncoder(this.#state, sequence, command);
          break;
        case 'BeginDebugLabel':
          beginDebugLabel(this.#state, sequence, command);
          break;
        case 'EndDebugLabel':
          endDebugLabel(this.#state, sequence);
          break;
        case 'InsertDebugMarker':
          insertDebugMarker(this.#state, sequence, command);
          break;
        case 'BeginRenderPass':
          beginRenderPass(this.#state, sequence, command);
          break;
        case 'EndRenderPass':
          endRenderPass(this.#state, sequence);
          break;
        case 'BindGraphicsPipeline':
          bindGraphicsPipeline(this.#state, sequence, command);
          break;
        case 'BindGroup':
          bindGroup(this.#state, sequence, command);
          break;
        case 'PushConstants':
          pushConstants(this.#state, sequence, command);
          break;
        case 'SetViewport':
          setViewport(this.#state, sequence, command);
          break;
        case 'SetScissor':
          setScissor(this.#state, sequence, command);
          break;
        case 'SetStencilReference':
          setStencilReference(this.#state, sequence, command);
          break;
        case 'BindIndexBuffer':
          bindIndexBuffer(this.#state, sequence, command);
          break;
        case 'Draw':
          draw(this.#state, sequence, command);
          break;
        case 'DrawIndexed':
          drawIndexed(this.#state, sequence, command);
          break;
        case 'DrawIndirect':
          drawIndirect(this.#state, sequence, command);
          break;
        case 'DrawIndexedIndirect':
          drawIndexedIndirect(this.#state, sequence, command);
          break;
        case 'BeginComputePass':
          beginComputePass(this.#state, sequence, command);
          break;
        case 'EndComputePass':
          endComputePass(this.#state, sequence);
          break;
        case 'BindComputePipeline':
          bindComputePipeline(this.#state, sequence, command);
          break;
        case 'Dispatch':
          dispatch(this.#state, sequence, command);
          break;
        case 'DispatchIndirect':
          dispatchIndirect(this.#state, sequence, command);
          break;
        case 'CopyImageToBuffer':
          copyImageToBuffer(this.#state, sequence, command);
          break;
        case 'CopyBufferToBuffer':
          copyBufferToBuffer(this.#state, sequence, command);
          break;
        case 'CopyBufferToImage':
          copyBufferToImage(this.#state, sequence, command);
          break;
        case 'CopyImageToImage':
          copyImageToImage(this.#state, sequence, command);
          break;
        case 'ClearBuffer':
          clearBuffer(this.#state, sequence, command);
          break;
        case 'WriteBuffer':
          writeBuffer(this.#state, sequence, command);
          break;
        case 'PipelineBarrier':
          pipelineBarrier(this.#state, sequence, command);
          break;
        case 'Finish':
          finish(this.#state, sequence, command);
          break;
        case 'Submit':
          submit(this.#state, sequence, command);
          break;
        case 'RequestReadback':
          requestReadback(this.#state, sequence, command);
          break;
        case 'PollReadback':
          pollReadback(this.#state, sequence, command);
          break;
        case 'TakeError':
          takeErrorCommand(this.#state, sequence);
          break;
        case 'DestroyReadback':
          destroyReadback(this.#state, command);
          break;
        case 'DestroyCommandBuffer':
          destroyCommandBuffer(this.#state, command);
          break;
        case 'CreateQuerySet':
          createQuerySet(this.#state, sequence, command);
          break;
        case 'DestroyQuerySet':
          destroyQuerySet(this.#state, command);
          break;
        case 'ResetQuerySet':
          resetQuerySet(this.#state, sequence, command);
          break;
        case 'ResolveQuerySet':
          resolveQuerySet(this.#state, sequence, command);
          break;
        case 'QueryResults':
          queryResults(this.#state, sequence, command);
          break;
        default:
          throw new ReplayError(String(command.name), sequence);
      }
    }
  }
}
