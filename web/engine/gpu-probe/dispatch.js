// Compute dispatch probe.

import { readUtf8 } from '../wasm.js';

/**
 * The `DISPATCH_*` codes `__crcbl_web_gpu_probe_dispatch_state` answers, from
 * `crates/crcbl-webgpu/src/probe/dispatch.rs`.
 *
 * The dispatch probe is a readback at heart — its setup frame ends in the same
 * `request_readback` — so its codes mirror {@link READBACK} exactly. `READY`
 * carries the 64 `u32`s the dispatch wrote, which the gate checks are all the
 * known pattern and so proves the dispatch ran.
 */
export const DISPATCH = Object.freeze({
  UNASKED: 0,
  REQUESTED: 1,
  WAITING: 2,
  PENDING: 3,
  READY: 4,
  UNDECODABLE: 5,
  FAILED: 6,
});

/**
 * The same state-name helper again, for the dispatch codes. Its own function for
 * {@link readbackStateName}'s reason.
 *
 * @param {number} state
 * @returns {string}
 */
export function dispatchStateName(state) {
  const found = Object.entries(DISPATCH).find(([, code]) => code === state);
  return found ? found[0] : `unknown(${state})`;
}

/**
 * Ask wasm to run a compute dispatch that writes a known pattern into a storage
 * buffer and start reading it back on the device it opened.
 *
 * {@link startDrawProbe}'s dispatch sibling: one frame that builds a compute
 * pipeline, binds and dispatches it, copies its storage buffer to a host buffer,
 * submits and requests. {@link pollDispatchProbe} drives the poll and
 * {@link readDispatchProbe} reads the bytes when they land. Its answer is *data*
 * and it needs a **device**, so `false` before one has opened is ordering rather
 * than failure — wait for {@link readDeviceProbe} to say `OPENED`.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded the setup frame. `false` is no device
 *   yet, the probe being re-entered, or another channel being installed.
 */
export function startDispatchProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_dispatch() === 1;
}

/**
 * Poll the dispatch's in-flight readback once.
 *
 * A no-op — `false` — while a previous poll is unanswered or the bytes are
 * already in, so the gate can call it every frame. See
 * `__crcbl_web_gpu_probe_dispatch_poll`.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether a poll was encoded this frame.
 */
export function pollDispatchProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_dispatch_poll() === 1;
}

/**
 * Read where the dispatch readback has got to, and its bytes once it is `READY`.
 *
 * {@link readDrawProbe}'s dispatch sibling, and `state` first for its reason —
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
export function readDispatchProbe({ exports, memory }) {
  const state = exports.__crcbl_web_gpu_probe_dispatch_state() >>> 0;
  const reason = readUtf8(
    memory,
    exports.__crcbl_web_gpu_probe_dispatch_reason_ptr(),
    exports.__crcbl_web_gpu_probe_dispatch_reason_len()
  );
  const ptr = exports.__crcbl_web_gpu_probe_dispatch_bytes_ptr();
  const len = exports.__crcbl_web_gpu_probe_dispatch_bytes_len() >>> 0;
  const bytes =
    len === 0
      ? new Uint8Array(0)
      : new Uint8Array(memory.buffer, ptr, len).slice();
  return { state, name: dispatchStateName(state), reason, bytes };
}
