// Adapter, device, surface, surface-capabilities, and swapchain command
// handlers for `Replayer`.

import { SURFACE_CAPS_FAILURE } from '../gpu-reply.js';
import {
  DeviceRequestError,
  MAX_REASON_CHARS,
  NO_ADAPTER_REASON,
  SurfaceCapsError,
  SurfaceError,
} from './errors.js';
import {
  featureBitIndices,
  featuresFromNames,
  webgpuFeaturesFor,
} from './features.js';
import { webgpuTextureFormatFor } from './format.js';
import {
  halAdapterInfoFor,
  halDeviceCapsFor,
  requiredLimitsFor,
} from './limits.js';
import {
  CANVAS_BASE_FORMAT,
  OFFSCREEN_SURFACE,
  surfaceCapsFor,
  webgpuAlphaModeFor,
} from './surface-caps.js';
import { GPU_TEXTURE_USAGE } from './usage.js';

/**
 * Asks the browser for an adapter and queues the answer for a later frame.
 *
 * The request is deferred to a microtask rather than issued inline, so that
 * `replay` cannot be handed a `navigator.gpu` whose `requestAdapter` does its
 * work synchronously and thereby make one frame's cost depend on the browser.
 * Every path below queues exactly one reply.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 */
export function enumerateAdapters(state, sequence) {
  state.inFlight += 1;
  Promise.resolve()
    .then(() => {
      if (!state.gpu) throw new Error('navigator.gpu is not available here');
      return state.gpu.requestAdapter();
    })
    .then((adapter) => {
      if (adapter) replyAdapter(state, sequence, adapter);
      else replyNoAdapter(state, sequence, NO_ADAPTER_REASON);
    })
    .catch((error) => replyNoAdapter(state, sequence, String(error)))
    .finally(() => {
      state.inFlight -= 1;
    });
}

/**
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {GPUAdapter} adapter
 */
function replyAdapter(state, sequence, adapter) {
  // Kept for the device request that may name it, by the id this reply gives
  // it — which is `0`, because `requestAdapter()` grants one adapter or none.
  state.adapters = [adapter];
  state.replies.adapter(sequence, halAdapterInfoFor(adapter));
  state.queued = true;
}

/**
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {string} reason
 */
export function replyNoAdapter(state, sequence, reason) {
  state.replies.noAdapter(sequence, reason.slice(0, MAX_REASON_CHARS));
  state.queued = true;
}

/**
 * Opens a device on the adapter the enumeration granted, and queues the
 * answer for a later frame.
 *
 * Deferred to a microtask and answered exactly once on every path, as
 * `enumerateAdapters` is and for the same reasons.
 *
 * THE DESCRIPTOR IS CHECKED BEFORE THE BROWSER IS ASKED, and each refusal is
 * something WebGPU has no way to express:
 *
 *   * an `adapter` id no enumeration granted — the id is a position in the
 *     list this replayer answered with, and there is nothing to open;
 *   * a required feature with no `GPUFeatureName` behind it. `requiredFeatures`
 *     can only carry names, so such a bit cannot be passed on, and dropping it
 *     would grant a device the caller declared it could not use.
 *
 * Optional features go the other way: only the ones this adapter actually has
 * are asked for, because `requestDevice` fails the *whole* request over a
 * feature the adapter lacks — which would turn "nice to have" into fatal.
 *
 * THE LIMITS ASKED FOR ARE THE ADAPTER'S OWN CEILINGS, not the
 * specification's defaults: those defaults allow eight storage buffers per
 * shader stage and `crcbl-render` binds fourteen in one compute layout, so a
 * default device refuses that layout and every pipeline and draw behind it.
 * `DeviceDesc` carries no limits to ask with — `crcbl_hal::Limits` has no
 * per-stage binding field for the caller to have named one in — so the policy
 * is `crcbl-wgpu`'s, which opens its device with `adapter.limits()`. See
 * {@link requiredLimitsFor}.
 *
 * A DEVICE LOST LATER IS NOT THIS. `GPUDevice.lost` and `uncapturederror`
 * report a device that opened and then failed, and a `DeviceFailed` answers
 * only the request itself. That is `Device::take_error`'s territory, and the
 * listener registered below is where this replayer picks it up: WebGPU
 * reports a validation failure or an allocation failure **on the device
 * rather than to the call**, so a `createBuffer` whose descriptor the browser
 * refuses looks like a success here and says so a turn of the event loop
 * later. Registered once for the device's whole life rather than around each
 * command — see `Replayer#takeError` — and unguarded, because a
 * `GPUDevice` is an `EventTarget` in every implementation and a stub that is
 * not one should fail loudly rather than quietly stop reporting errors.
 *
 * `GPUDevice.lost` IS WATCHED, AND NOT THROUGH THAT QUEUE. It is a promise
 * that settles once and means the device is gone rather than that a call
 * failed, so handing it to the error queue would report a dead device as one
 * more error to log and carry on from — which is why it went unwatched while
 * this channel had no device-lost path. It has one now: a `ReadbackFailed`
 * becomes a `HalError::DeviceLost` on the far side, so a loss has somewhere to
 * arrive that says what it is. `onDeviceLost` (`Replayer#loseDevice`) is what
 * the listener runs, and it makes the loss terminal rather than another entry
 * in a log. Registered here, unguarded, for the `uncapturederror` listener's
 * reason: `lost` is a promise on every `GPUDevice`, and a stub that has none
 * should fail loudly rather than quietly stop watching for the one failure
 * nothing else on this channel reports.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ adapter: number, label: string | null, requiredFeatures: bigint,
 *           optionalFeatures: bigint,
 *           compatibleSurface: { index: number, generation: number } | null }} command
 * @param {(info: { reason?: string, message?: string }) => void} onDeviceLost
 */
export function requestDevice(state, sequence, command, onDeviceLost) {
  state.inFlight += 1;
  Promise.resolve()
    .then(() => {
      const adapter = state.adapters[command.adapter];
      if (!adapter) {
        throw new DeviceRequestError(
          'NoSuchAdapter',
          `no adapter ${command.adapter} has been enumerated`
        );
      }
      // A `compatibleSurface` is *dropped*, not refused. WebGPU has no
      // surface-specific device — `requestDevice` takes no surface and every
      // device a browser opens can present to any canvas — so the field is a
      // carried-over Vulkan-ism with no WebGPU meaning. Refusing over it would
      // fail device-open under the real engine, which passes the surface it
      // just created; ignoring it opens the same device the caller would get
      // by omitting it, which is the correct one.
      const required = webgpuFeaturesFor(command.requiredFeatures);
      if (required.unsatisfiable !== 0n) {
        throw new DeviceRequestError(
          'UnsupportedFeatures',
          'no WebGPU feature satisfies required crcbl_hal::Features ' +
            `0x${required.unsatisfiable.toString(16)} ` +
            `(bit${featureBitIndices(required.unsatisfiable).length === 1 ? '' : 's'} ` +
            `${featureBitIndices(required.unsatisfiable).join(', ')})`,
          required.unsatisfiable
        );
      }
      const missing = required.names.filter(
        (name) => !adapter.features?.has(name)
      );
      if (missing.length > 0) {
        // The adapter's own gap rather than WebGPU's: the names exist, this
        // adapter does not have them. Reported with the bits that named them,
        // so the far side sees the same shape either way.
        throw new DeviceRequestError(
          'UnsupportedFeatures',
          `the adapter does not have required ${missing.join(', ')}`,
          featuresFromNames(missing)
        );
      }
      const optional = webgpuFeaturesFor(command.optionalFeatures).names;
      return adapter.requestDevice({
        ...(command.label === null ? {} : { label: command.label }),
        requiredFeatures: [
          ...required.names,
          ...optional.filter((name) => adapter.features?.has(name)),
        ],
        requiredLimits: requiredLimitsFor(adapter),
      });
    })
    .then((device) => {
      // Before the device is held, so that a device this replayer cannot
      // listen to is a failed request rather than a live device with no error
      // channel behind it.
      device.addEventListener('uncapturederror', (event) => {
        // `event.error` is a `GPUError`, whose `message` is the whole of what
        // the browser has to say. Named as the device's own rather than
        // attributed to a command, and this is now the *narrower* of the two
        // paths into that queue rather than the only one:
        // `Replayer#openErrorScopes` scopes each flush, and a scope is
        // exclusive, so everything a command issued is captured there and
        // arrives with the sequence range it came from. What is left for this
        // listener is what happens with no flush open — an error from the
        // continuation of a `mapAsync`, a device opening, anything the browser
        // reports between frames — and for those there genuinely is no
        // currently-executing command, so a number here would be a guess
        // dressed as attribution.
        state.errors.push(
          `the device reported ${String(event.error?.message ?? event.error)}`
        );
      });
      // Attached before the device is held, for the listener's reason: a
      // device whose loss this replayer cannot hear about must be a failed
      // request rather than a live device that will die silently.
      device.lost.then((info) => onDeviceLost(info));
      state.device = device;
      state.replies.device(sequence, halDeviceCapsFor(device));
      state.queued = true;
    })
    .catch((error) => {
      state.replies.deviceFailed(
        sequence,
        String(error).slice(0, MAX_REASON_CHARS),
        error instanceof DeviceRequestError ? error.unsupported : 0n
      );
      state.queued = true;
    })
    .finally(() => {
      state.inFlight -= 1;
    });
}

/**
 * Resolves a canvas key to its `GPUCanvasContext` and holds it against the
 * surface handle wasm allocated.
 *
 * Synchronous, unlike the two commands above, because nothing here is a
 * promise: `getContext` answers in the call. There is no reply either — the
 * handle came in with the command, so nothing on the far side is waiting to
 * learn it.
 *
 * THE CONTEXT IS DELIBERATELY NOT CONFIGURED, and this is the paragraph that
 * exists because "we forgot" and "not here on purpose" look identical in
 * code. `GPUCanvasContext.configure` takes a `GPUDevice`, and this is
 * `Instance::create_surface` — an `Instance` method, which the seam lets a
 * caller make before any device exists, and `crcbl-render` does exactly that:
 * the surface is what `DeviceDesc::compatible_surface` names when the device
 * is *then* requested. Configuring here would need a device this replayer may
 * not have, and would pick a format, alpha mode and size that belong to a
 * swapchain nobody has described yet. That configure call is swapchain
 * creation's.
 *
 * A LOOKUP THAT FAILS THROWS. Both ways it can — no canvas under that key, or
 * a canvas that will not give up a `webgpu` context — are the page being
 * wrong rather than the stream being malformed, and {@link SurfaceError} is
 * where the choice is argued.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {{ surface: { index: number, generation: number }, canvasId: number }} command
 */
export function createSurface(state, sequence, command) {
  const canvas = state.canvases.get(command.canvasId);
  if (!canvas) {
    throw new SurfaceError(
      'NoSuchCanvas',
      `no canvas is registered under id ${command.canvasId}`,
      sequence,
      command.canvasId
    );
  }
  // `'webgpu'` and never a variable: it is the one context type a surface can
  // present through, and a canvas that already handed out a `'2d'` context
  // answers `null` here rather than throwing.
  const context = canvas.getContext('webgpu');
  if (!context) {
    throw new SurfaceError(
      'NoCanvasContext',
      `canvas ${command.canvasId} gave up no webgpu context — this browser ` +
        'has no WebGPU, or the canvas is already bound to another context',
      sequence,
      command.canvasId
    );
  }
  state.surfaces.insert(command.surface, context);
}

/**
 * Marks a surface id as offscreen — the counterpart of {@link createSurface}
 * for a target that names no canvas.
 *
 * NOTHING IS RESOLVED AND NOTHING IS ALLOCATED HERE, and for the same reason
 * `createSurface` configures no context: a surface is created before any
 * device exists, and an offscreen ring is `device.createTexture` calls that
 * need one. There is also no extent or format yet — `SurfaceTarget`'s
 * offscreen variant deliberately carries no size, and the format belongs to
 * the swapchain — so both arrive with `CreateSwapchain`, which is where the
 * ring is built. All this does is file {@link OFFSCREEN_SURFACE} under the
 * handle, so a later `CreateSwapchain` naming it takes the ring branch instead
 * of the canvas `configure` branch.
 *
 * SYNCHRONOUS AND WITH NO REPLY, exactly as the canvas surface pair is: wasm
 * allocated the handle and moved on.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ surface: { index: number, generation: number } }} command
 */
export function createOffscreenSurface(state, command) {
  state.surfaces.insert(command.surface, OFFSCREEN_SURFACE);
}

/**
 * Lets go of a surface's context.
 *
 * A DESTROY OF AN EMPTY SLOT IS A NO-OP, not an error, and that is the
 * stream's rule rather than this file's convenience: `crcbl-render` destroys
 * a resource whose creation returned an `Err` before it applies `?`, so an id
 * nothing ever created still arrives here. `crcbl-webgpu`'s own decoder
 * consults no table for the same reason. `HandleTable#remove` is
 * already that behaviour — and it is also the no-op for a handle whose index
 * has been *reissued* since, which a table keyed on the index alone could not
 * tell from the live occupant.
 *
 * Dropping the reference is the whole of the release. There is no
 * `unconfigure` to make because `Replayer#surfaces`'s contexts are
 * never configured — see `createSurface` — and `destroySwapchain` is what
 * unconfigures them.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ surface: { index: number, generation: number } }} command
 */
export function destroySurface(state, command) {
  state.surfaces.remove(command.surface);
}

/**
 * Answers what a canvas surface on this instance will accept, or why it
 * cannot.
 *
 * ANSWERED WITHIN THE CALL, unlike the two commands that make a round trip:
 * nothing here is a promise, so deferring would only make the answer arrive a
 * frame later than it has to. The reply still names the sequence, and the
 * buffer still goes to wasm at the frame boundary.
 *
 * NOTHING IS LOOKED UP, BECAUSE THE COMMAND NAMES NOTHING. `surface_caps` is
 * per-surface and per-adapter on this seam because Vulkan's is: presentation
 * support is a property of a queue family. WebGPU has no such query — the
 * canvas formats come from `navigator.gpu`, whichever canvas and whichever
 * adapter — so the two ids the HAL call takes are validated by an
 * `impl Instance` against its own tables and never travel. This replayer's
 * surface table and adapter list are therefore not consulted here, which is a
 * decision rather than an omission.
 *
 * WHAT IS LEFT CAN STILL FAIL, AND DOES NOT THROW. `surfaceCapsFor` refuses a
 * canvas format this seam has no `Format` for, and the reply writer refuses a
 * field it will not encode; both are the `Err` half of a call whose `Err` half
 * is ordinary — see {@link SurfaceCapsError} — so both are replies. Every path
 * below queues exactly one, and a record that will not encode is rolled back
 * whole by the writer before the failure is written, so nothing half-written
 * can reach the buffer.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 */
export function surfaceCaps(state, sequence) {
  try {
    state.replies.surfaceCaps(sequence, surfaceCapsFor(state.gpu));
  } catch (error) {
    state.replies.surfaceCapsFailed(
      sequence,
      String(error).slice(0, MAX_REASON_CHARS),
      // Anything this replayer did not anticipate — a browser with no
      // `navigator.gpu`, a reply the writer refused — is `Backend` too: the
      // cause that promises nothing, which is the only honest thing to say
      // about a failure nobody wrote a branch for.
      error instanceof SurfaceCapsError
        ? error.code
        : SURFACE_CAPS_FAILURE.BACKEND
    );
  }
  state.queued = true;
}

/**
 * Configures a canvas swapchain: resolves the surface's `GPUCanvasContext` and
 * calls `configure`, then files `{ context, format }` under the handle wasm
 * allocated.
 *
 * SWAPCHAIN CREATION ON WEBGPU IS A CANVAS `configure`, not an allocation — the
 * `configure` `createSurface` deliberately does not make, because it needs a
 * device this replayer may not have had then and a format nobody had described
 * yet. Both exist now: the device is open and the descriptor carries the
 * format. Synchronous and with no reply, as the surface pair is.
 *
 * `imageCount` AND `presentMode` ARE CARRIED AND DROPPED, the way a compute
 * pipeline's `workgroupSize` is: a browser only offers fifo and manages its own
 * buffering, so a canvas `configure` has no knob for either. `extent` is
 * informational too — the canvas owns its size — so it is read for nothing here.
 * Everything that can go wrong goes to `Replayer#takeError`: no device, a
 * surface that resolves to no context, a format or alpha mode a canvas cannot
 * express, or a `configure` that throws — the last four in
 * {@link configureSwapchain}, which {@link reconfigureSwapchain} shares.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function createSwapchain(state, sequence, command) {
  const named = `swapchain ${command.swapchain.index}.${command.swapchain.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was configured before any device opened`);
    return;
  }
  const context = state.surfaces.get(command.surface);
  if (context === undefined) {
    state.errors.push(
      `${named} names surface ${command.surface.index}.${command.surface.generation}, ` +
        'which this replayer holds no live surface under'
    );
    return;
  }
  if (context === OFFSCREEN_SURFACE) {
    configureOffscreenSwapchain(state, named, command);
    return;
  }
  configureSwapchain(state, named, command, context);
}

/**
 * Re-configures an already-configured swapchain in place — the same descriptor
 * {@link createSwapchain} takes, on a swapchain this replayer already holds.
 *
 * WEBGPU HAS NO SEPARATE RECONFIGURE: it is `context.configure(...)` called a
 * second time, so the format, usage and alpha mode change while the canvas keeps
 * its size and the handle stays valid. This resolves the EXISTING swapchain
 * entry rather than the surface — the context to reconfigure is the one already
 * filed — and re-runs the same map-and-`configure` body
 * {@link configureSwapchain} holds, which OVERWRITES the stored
 * `{ context, format }` so a later acquire or copy sees the new format.
 *
 * A RECONFIGURE NAMING NO CONFIGURED SWAPCHAIN GOES TO THE ERROR QUEUE, as a
 * far-side ordering bug rather than a throw — the same treatment
 * {@link acquireNextFrame} gives an unresolved swapchain.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function reconfigureSwapchain(state, sequence, command) {
  const named = `swapchain ${command.swapchain.index}.${command.swapchain.generation} (command ${sequence})`;
  if (!state.device) {
    state.errors.push(`${named} was reconfigured before any device opened`);
    return;
  }
  const entry = state.swapchains.get(command.swapchain);
  if (entry === undefined) {
    state.errors.push(
      `${named} was reconfigured, and this replayer holds none configured under it`
    );
    return;
  }
  if (entry.ring !== undefined) {
    // An offscreen ring has no `configure` to re-run: its size and format are
    // baked into `GPUTexture`s, so a reconfigure destroys the old ring and
    // builds a new one at the descriptor's extent and format under the same
    // handle, exactly as the canvas branch overwrites its stored format.
    for (const texture of entry.ring) texture.destroy();
    configureOffscreenSwapchain(state, named, command);
    return;
  }
  configureSwapchain(state, named, command, entry.context);
}

/**
 * Maps the descriptor's format and alpha, calls `configure` on `context`, and
 * files `{ context, format }` under the command's swapchain handle — the body
 * {@link createSwapchain} and {@link reconfigureSwapchain} share.
 *
 * THE `COPY_SRC` IN THE USAGE IS DELIBERATE AND LOAD-BEARING. `SwapchainDesc`
 * carries no usage field, and a canvas context defaults to `RENDER_ATTACHMENT`
 * only — which cannot be copied *from*. The WebGPU backend configures the canvas
 * as a copy source as well, a benign superset of the render-target usage, so an
 * acquired frame can be read back and used as a copy source. Without it the
 * present probe's `copyTextureToBuffer` off the acquired texture would be a
 * validation error, and the golden-image path could never read a presented
 * frame.
 *
 * `HandleTable#insert` REPLACES whatever the index held, so a reconfigure
 * updates the stored format in place — which is the point, since a later acquire
 * or copy must see the format the reconfigure changed to.
 *
 * AN sRGB FORMAT IS CONFIGURED AS ITS BASE AND REACHED THROUGH `viewFormats`,
 * and that is the whole of why the browser build is not dark.
 * `GPUCanvasConfiguration.format` takes only `bgra8unorm` and `rgba8unorm` and
 * refuses an `-srgb` one outright, so an engine that asked for
 * `Bgra8UnormSrgb` — which is what {@link surfaceCapsFor} offers it and what
 * `preferred_format()` picks — could not be answered by passing the name
 * through. `viewFormats` is exactly the mechanism: the canvas is configured
 * with the *base* format, which is still the browser's own preferred one and
 * so still costs no copy per present, and the frames it hands back may be
 * viewed through the counterpart named here. {@link acquireNextFrame}
 * is what creates that view, off the format this stores.
 *
 * @param {object} state The replayer's mutable state.
 * @param {string} named A phrase naming the swapchain and command, for errors.
 * @param {object} command
 * @param {GPUCanvasContext} context The context to configure.
 */
function configureSwapchain(state, named, command, context) {
  const format = webgpuTextureFormatFor(command.format, state.device.features);
  if (format.reason !== null) {
    state.errors.push(`${named} ${format.reason}`);
    return;
  }
  const alpha = webgpuAlphaModeFor(command.compositeAlpha);
  if (alpha.reason !== null) {
    state.errors.push(`${named} ${alpha.reason}`);
    return;
  }
  // A base format is configured as itself and viewed as itself; an sRGB one is
  // configured as the base it reinterprets and named in `viewFormats`. See the
  // function docs — the frame's view is created in `format.name` either way.
  const base = CANVAS_BASE_FORMAT[format.name] ?? format.name;
  try {
    context.configure({
      device: state.device,
      format: base,
      viewFormats: base === format.name ? [] : [format.name],
      // COPY_SRC beside RENDER_ATTACHMENT: the acquired frame must be readable
      // as a copy source. See the function docs — this is the load-bearing line.
      usage: GPU_TEXTURE_USAGE.RENDER_ATTACHMENT | GPU_TEXTURE_USAGE.COPY_SRC,
      alphaMode: alpha.mode,
    });
  } catch (error) {
    state.errors.push(`${named} could not be configured: ${String(error)}`);
    return;
  }
  state.swapchains.insert(command.swapchain, {
    context,
    format: format.name,
  });
}

/**
 * Allocates an offscreen swapchain's ring of textures and files it under the
 * command's swapchain handle — the offscreen counterpart of
 * {@link configureSwapchain}.
 *
 * WHERE THE CANVAS BRANCH CALLS `context.configure`, THIS OWNS ITS TEXTURES.
 * There is no canvas to hand back frames, so the ring is `imageCount`
 * `GPUTexture`s this replayer creates at the descriptor's extent and format,
 * and `AcquireNextFrame` hands out the next one in place of
 * `context.getCurrentTexture()`. `imageCount` and `extent` are the load-bearing
 * fields here — the canvas branch drops both because a canvas owns its own
 * buffering and size, but an offscreen ring has neither unless this reads them.
 *
 * THE `RENDER_ATTACHMENT | COPY_SRC` USAGE IS THE CANVAS BRANCH'S, and for its
 * reason: a frame is drawn into as a render target and then read back as a copy
 * source, so the golden path's `copyTextureToBuffer` off an acquired texture is
 * valid. See {@link configureSwapchain}'s note on that pair.
 *
 * EVERYTHING THAT CAN GO WRONG GOES TO `Replayer#takeError`: a format the
 * device cannot express, an `imageCount` of zero (a ring with no textures could
 * never answer an acquire), or a `createTexture` that throws. The device is
 * already known present — {@link createSwapchain} checks it before resolving
 * the surface.
 *
 * @param {object} state The replayer's mutable state.
 * @param {string} named A phrase naming the swapchain and command, for errors.
 * @param {object} command
 */
function configureOffscreenSwapchain(state, named, command) {
  const format = webgpuTextureFormatFor(command.format, state.device.features);
  if (format.reason !== null) {
    state.errors.push(`${named} ${format.reason}`);
    return;
  }
  if (command.imageCount < 1) {
    state.errors.push(
      `${named} asks for an offscreen ring of ${command.imageCount} textures, and a ring ` +
        'with none could never answer an acquire'
    );
    return;
  }
  const { width, height } = command.extent;
  const ring = [];
  try {
    for (let i = 0; i < command.imageCount; i += 1) {
      ring.push(
        state.device.createTexture({
          label: command.label ?? undefined,
          size: [width, height, 1],
          format: format.name,
          // The canvas branch's usage: a render target that is also readable as
          // a copy source, so an acquired frame can be read back.
          usage:
            GPU_TEXTURE_USAGE.RENDER_ATTACHMENT | GPU_TEXTURE_USAGE.COPY_SRC,
        })
      );
    }
  } catch (error) {
    for (const texture of ring) texture.destroy();
    state.errors.push(
      `${named} could not allocate its offscreen ring: ${String(error)}`
    );
    return;
  }
  state.swapchains.insert(command.swapchain, {
    ring,
    index: 0,
    format: format.name,
  });
}

/**
 * Acquires the swapchain's current frame and files it and its view under the
 * handles wasm allocated.
 *
 * SYNCHRONOUS AND DETERMINISTIC ON WEBGPU — `getCurrentTexture()` answers in the
 * call — so there is no reply; wasm allocated the image and view handles and
 * moved on. The acquired `GPUTexture` is filed under `image` exactly as
 * `CreateImage` files a created one, and its `createView()` under `view` exactly
 * as `CreateImageView` files a created view, so every command downstream that
 * names either resolves it through the tables it already reads.
 *
 * A SWAPCHAIN THAT RESOLVES TO NOTHING GOES TO THE ERROR QUEUE and does not
 * throw — a far side that acquired before it configured, which is the ordering
 * bug `Replayer#takeError` exists to keep from taking the frame down.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function acquireNextFrame(state, sequence, command) {
  const named = `acquire (command ${sequence})`;
  const entry = state.swapchains.get(command.swapchain);
  if (entry === undefined) {
    state.errors.push(
      `${named} names swapchain ${command.swapchain.index}.${command.swapchain.generation}, ` +
        'which this replayer holds no configured swapchain under'
    );
    return;
  }
  let texture;
  if (entry.ring !== undefined) {
    // The offscreen branch hands out the next texture in the ring, in place of
    // the canvas `getCurrentTexture()`, and advances the index — the way a
    // canvas rolls its own buffer once a frame is presented. The acquired
    // texture is filed under `command.image` as a specific object, so a later
    // readback reads exactly this frame regardless of where the index has since
    // moved.
    texture = entry.ring[entry.index];
    entry.index = (entry.index + 1) % entry.ring.length;
  } else {
    try {
      texture = entry.context.getCurrentTexture();
    } catch (error) {
      state.errors.push(
        `${named} could not get the current texture: ${String(error)}`
      );
      return;
    }
  }
  state.images.insert(command.image, texture);
  // Borrowed, not owned — see `state.swapchainImages`.
  state.swapchainImages.add(texture);
  // NAMED RATHER THAN DEFAULTED, AND THAT IS THE sRGB ENCODE. A canvas is
  // configured with a linear base format — `configure` refuses an `-srgb` one
  // — so a defaulted view is linear and every pass above the seam, which
  // writes display-referred values and leaves the encode to the hardware,
  // lands unencoded and presents a transfer function too dark.
  // {@link configureSwapchain} put the sRGB counterpart in the canvas's
  // `viewFormats`, so this view is the format the engine asked for.
  // The offscreen ring stores its textures' own format, so naming it there is
  // the default spelled out.
  const view = texture.createView({ format: entry.format });
  state.imageViews.insert(command.view, view);
  // A swapchain frame is a colour target and has neither plane: WebGPU has no
  // presentable depth format, so `GPUCanvasConfiguration.format` and the
  // offscreen ring's are colour by construction. Recorded rather than left out
  // so that every view in `state.imageViews` has an entry in `state.viewPlanes`,
  // which is what lets a missing one be a bug rather than a shrug.
  state.viewPlanes.set(view, { depth: false, stencil: false });
}

/**
 * Presents a swapchain — a documented NO-OP.
 *
 * WEBGPU HAS NO EXPLICIT PRESENT: the browser composites the configured canvas
 * on its own `requestAnimationFrame`, so there is nothing to call and this
 * touches nothing. It is here so the command is recognised rather than thrown,
 * exactly as `PipelineBarrier` is.
 *
 * A NON-EMPTY `waits` IS REFUSED BY NAME, the way `Replayer#submit`'s is:
 * WebGPU has no semaphores, so there is nothing to wait on, and silently
 * dropping a wait is a synchronisation bug. `presentId` is dropped because
 * WebGPU has no present-completion query to number.
 *
 * @param {object} state The replayer's mutable state.
 * @param {bigint} sequence
 * @param {object} command
 */
export function present(state, sequence, command) {
  if (command.waits.length > 0) {
    state.errors.push(
      `present (command ${sequence}) carries ${command.waits.length} wait(s), and WebGPU has ` +
        'no semaphores to satisfy them — the browser composites the configured canvas on its ' +
        'own requestAnimationFrame'
    );
  }
  // Otherwise nothing: the present is the browser's rAF composite, which this
  // replayer does not and cannot drive.
}

/**
 * Unconfigures a swapchain's canvas context and lets go of its slot.
 *
 * `GPUCanvasContext.unconfigure()` is the counterpart of the `configure`
 * {@link createSwapchain} made, and it is what makes destroying a swapchain an
 * explicit op on this seam. A destroy that names nothing live is a no-op in
 * both of its ways — an empty slot and a stale generation — because
 * `HandleTable#remove` answers `undefined` for both, so a stale handle is left
 * alone exactly as every other destroy leaves one.
 *
 * @param {object} state The replayer's mutable state.
 * @param {{ swapchain: { index: number, generation: number } }} command
 */
export function destroySwapchain(state, command) {
  const entry = state.swapchains.remove(command.swapchain);
  if (entry === undefined) return;
  if (entry.ring !== undefined) {
    // An offscreen ring owns its textures, so releasing it is destroying each
    // one — the counterpart of the canvas branch's `unconfigure`.
    for (const texture of entry.ring) texture.destroy();
  } else {
    entry.context.unconfigure();
  }
}
