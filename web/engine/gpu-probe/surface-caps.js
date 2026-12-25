// Surface capabilities query probe.

import { readUtf8 } from '../wasm.js';

/**
 * The `SURFACE_CAPS_*` codes `__crcbl_web_gpu_probe_surface_caps_state` answers, from
 * `crates/crcbl-webgpu/src/probe/surface_caps.rs`.
 *
 * `REFUSED` is **not** an error on this seam: `Instance::surface_caps` is how
 * adapter selection is done, so a query that answers nothing is an ordinary step
 * of it and comes back through the reply channel rather than as a thrown frame.
 * `UNDECODABLE` is the format's two halves having drifted, which blames the
 * other end of the build entirely.
 */
export const SURFACE_CAPS = Object.freeze({
  UNASKED: 0,
  WAITING: 1,
  ANSWERED: 2,
  REFUSED: 3,
  UNDECODABLE: 4,
});

/**
 * The `SurfaceCapsFailure` codes `crates/crcbl-webgpu/src/tag.rs` assigns, which
 * `__crcbl_web_gpu_probe_surface_caps_cause` answers with.
 *
 * One code, because `Command::SurfaceCaps` carries no arguments and so has
 * nothing to refuse: what is left is the query itself failing. `BACKEND` is `0`,
 * so it is also, unavoidably, what the export answers when nothing was refused.
 * That is why the cause is read only once the state says `REFUSED`.
 */
export const CAPS_FAILURE = Object.freeze({
  BACKEND: 0,
});

/**
 * The `PresentMode` codes the mode word's bits stand at, from the same file.
 *
 * `SurfaceCaps` promises `FIFO` is always offered, and a browser offers nothing
 * else: WebGPU has no present mode at all and a canvas presents at the
 * `requestAnimationFrame` boundary, which is what `Fifo` describes.
 */
export const PRESENT_MODE = Object.freeze({
  FIFO: 0,
  FIFO_RELAXED: 1,
  MAILBOX: 2,
  IMMEDIATE: 3,
});

/**
 * The same again, for the capability query's codes. Its own function for
 * {@link deviceStateName}'s reason.
 *
 * @param {number} state
 * @returns {string}
 */
export function surfaceCapsStateName(state) {
  const found = Object.entries(SURFACE_CAPS).find(([, code]) => code === state);
  return found ? found[0] : `unknown(${state})`;
}

/**
 * The name of the `SurfaceCapsFailure` a `cause` code stands for.
 *
 * @param {number} cause
 * @returns {string}
 */
export function capsFailureName(cause) {
  const found = Object.entries(CAPS_FAILURE).find(([, code]) => code === cause);
  return found ? found[0] : `unknown(${cause})`;
}

/**
 * Asks wasm to encode a query for what a canvas surface will accept.
 *
 * The third command that makes a round trip, and the encode-and-return half of
 * it: {@link readSurfaceCapsProbe} is where the answer surfaces, and everything
 * between belongs to the demo's loop.
 *
 * **There is nothing to choose, because the command carries nothing.** The
 * surface and the adapter `Instance::surface_caps` takes are validated against
 * an impl's own handle tables and never reach the wire — the record depends on
 * neither, since `getPreferredCanvasFormat()` is a method on `GPU`.
 *
 * Unlike {@link startDeviceProbe} this needs no adapter to have been granted
 * first, so it is legal on any frame.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm took the query. `false` is a channel already
 *   installed by something else, or a full waiting set.
 */
export function startSurfaceCapsProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_surface_caps() === 1;
}

/**
 * The same for the capability query.
 *
 * **This read drains wasm's reply buffer for every probe**, on
 * {@link readDeviceProbe}'s terms and for its reason: there is one channel and
 * one committed buffer, so whichever `state` call runs first in a frame decodes
 * it and hands each probe its own answer.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {WebAssembly.Memory} options.memory
 * @returns {{ state: number, name: string, reason: string, cause: number,
 *            causeName: string, format: number, presentModes: number,
 *            hasExtent: boolean }}
 *   `reason` says why the query answered nothing and is empty when it answered.
 *   `cause` is meaningful only under `REFUSED` — `0` is a real cause as well as
 *   "nothing was refused". `format`, `presentModes` and `hasExtent` are
 *   meaningful only under `ANSWERED`, where `0` is legal for each, so read them
 *   only once the state says so.
 */
export function readSurfaceCapsProbe({ exports, memory }) {
  // `state` first, `ptr` second, for `readAdapterProbe`'s reason: this is the
  // call that allocates.
  const state = exports.__crcbl_web_gpu_probe_surface_caps_state();
  const reason = readUtf8(
    memory,
    exports.__crcbl_web_gpu_probe_surface_caps_reason_ptr(),
    exports.__crcbl_web_gpu_probe_surface_caps_reason_len()
  );
  const cause = exports.__crcbl_web_gpu_probe_surface_caps_cause() >>> 0;
  // THE PART A BROWSER CAN CORROBORATE IS `format`, AND ONLY IT. The whole of
  // `SurfaceCaps` crosses the wire, but five of its six fields are decisions
  // `gpu-replay.js` made rather than answers the browser gave — a browser has no
  // present mode, no image count and no `currentExtent` to disagree about. The
  // preferred canvas format is the one field it fills, and the page can ask
  // `navigator.gpu.getPreferredCanvasFormat()` for itself, which is what makes
  // `browser-e2e.mjs`'s check on it evidence rather than a constant.
  //
  // The other two below are here for a different job: `presentModes` and the
  // extent flag are the cheapest facts that say the rest of the record survived
  // the crossing, because a format decodes correctly whatever happened to the
  // lists behind it. See `crates/crcbl-webgpu/src/probe/surface_caps.rs`.
  return {
    state,
    name: surfaceCapsStateName(state),
    reason,
    cause,
    causeName: capsFailureName(cause),
    format: exports.__crcbl_web_gpu_probe_surface_caps_format() >>> 0,
    presentModes:
      exports.__crcbl_web_gpu_probe_surface_caps_present_modes() >>> 0,
    hasExtent: exports.__crcbl_web_gpu_probe_surface_caps_has_extent() === 1,
  };
}
