// Canvas swapchain present probe.

import { readUtf8 } from '../wasm.js';

/**
 * The `PRESENT_*` codes `__crcbl_web_gpu_probe_present_state` answers, from
 * `crates/crcbl-webgpu/src/probe/present.rs`.
 *
 * The present probe is a readback at heart — its setup frame ends in the same
 * `request_readback` — so its codes mirror {@link READBACK} exactly. `READY`
 * carries the presented pixels, which the gate checks are the present colour and
 * so proves the real canvas-context path (configure, getCurrentTexture, render,
 * copy) ran end to end.
 */
export const PRESENT = Object.freeze({
  UNASKED: 0,
  REQUESTED: 1,
  WAITING: 2,
  PENDING: 3,
  READY: 4,
  UNDECODABLE: 5,
  FAILED: 6,
});

/**
 * The same state-name helper again, for the present codes. Its own function for
 * {@link readbackStateName}'s reason.
 *
 * @param {number} state
 * @returns {string}
 */
export function presentStateName(state) {
  const found = Object.entries(PRESENT).find(([, code]) => code === state);
  return found ? found[0] : `unknown(${state})`;
}

/**
 * Ask wasm to present a frame to a canvas and start reading it back on the
 * device it opened.
 *
 * {@link startDrawProbe}'s present sibling, and the first probe to drive a *real
 * canvas context*: one frame that creates a surface on the canvas `canvasId`
 * names, configures a swapchain on it, acquires the frame, clears the acquired
 * view red, copies it out, submits, presents (a no-op) and requests.
 * {@link pollPresentProbe} drives the poll and {@link readPresentProbe} reads the
 * bytes when they land. Its answer is *data* and it needs a **device**, so
 * `false` before one has opened is ordering rather than failure — wait for
 * {@link readDeviceProbe} to say `OPENED`.
 *
 * `canvasId` must be a key the demo's registry holds, exactly as
 * {@link startSurfaceProbe}'s must — `crcbl.gpu.canvasId` is the one the page's
 * canvas is registered under.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {number} options.canvasId The registry key of the canvas to present to.
 * @returns {boolean} Whether wasm encoded the setup frame. `false` is no device
 *   yet, the probe being re-entered, or another channel being installed.
 */
export function startPresentProbe({ exports, canvasId }) {
  return exports.__crcbl_web_gpu_probe_present(canvasId) === 1;
}

/**
 * Poll the present's in-flight readback once.
 *
 * A no-op — `false` — while a previous poll is unanswered or the bytes are
 * already in, so the gate can call it every frame. See
 * `__crcbl_web_gpu_probe_present_poll`.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether a poll was encoded this frame.
 */
export function pollPresentProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_present_poll() === 1;
}

/**
 * Read where the present readback has got to, and its bytes once it is `READY`.
 *
 * {@link readDrawProbe}'s present sibling, and `state` first for its reason —
 * draining allocates and may detach a view built before it, so the `Uint8Array`
 * is built after the state call and copied out with `slice`.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {WebAssembly.Memory} options.memory
 * @returns {{ state: number, name: string, reason: string, bytes: Uint8Array }}
 *   `reason` is the browser's own words under `FAILED`, the decode error
 *   under `UNDECODABLE`, and empty otherwise.
 */
export function readPresentProbe({ exports, memory }) {
  const state = exports.__crcbl_web_gpu_probe_present_state() >>> 0;
  const reason = readUtf8(
    memory,
    exports.__crcbl_web_gpu_probe_present_reason_ptr(),
    exports.__crcbl_web_gpu_probe_present_reason_len()
  );
  const ptr = exports.__crcbl_web_gpu_probe_present_bytes_ptr();
  const len = exports.__crcbl_web_gpu_probe_present_bytes_len() >>> 0;
  const bytes =
    len === 0
      ? new Uint8Array(0)
      : new Uint8Array(memory.buffer, ptr, len).slice();
  return { state, name: presentStateName(state), reason, bytes };
}
