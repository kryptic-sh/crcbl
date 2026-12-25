// Buffer-to-image and image-to-image copy-chain probe.

import { readUtf8 } from '../wasm.js';

/**
 * The `COPY_CHAIN_*` codes `__crcbl_web_gpu_probe_copy_chain_state` answers, from
 * `crates/crcbl-webgpu/src/probe/copy_chain.rs`.
 *
 * The copy-chain probe is a readback at heart — its setup frame ends in the same
 * `request_readback` — so its codes mirror {@link READBACK} exactly. `READY`
 * carries the 64×64 `rgba8unorm` texels the chain moved, which the gate checks
 * are all red and so proves `copyBufferToTexture` and `copyTextureToTexture` ran.
 */
export const COPY_CHAIN = Object.freeze({
  UNASKED: 0,
  REQUESTED: 1,
  WAITING: 2,
  PENDING: 3,
  READY: 4,
  UNDECODABLE: 5,
  FAILED: 6,
});

/**
 * The same state-name helper again, for the copy-chain codes. Its own function
 * for {@link readbackStateName}'s reason.
 *
 * @param {number} state
 * @returns {string}
 */
export function copyChainStateName(state) {
  const found = Object.entries(COPY_CHAIN).find(([, code]) => code === state);
  return found ? found[0] : `unknown(${state})`;
}

/**
 * Ask wasm to run the copy chain — a dispatch that fills a storage buffer red, a
 * buffer→image copy into a texture, an image→image copy to a second texture, and
 * an image→buffer copy out to a host buffer — and start reading it back on the
 * device it opened.
 *
 * {@link startDispatchProbe}'s copy sibling. {@link pollCopyChainProbe} drives the
 * poll and {@link readCopyChainProbe} reads the bytes when they land. Its answer
 * is *data* and it needs a **device**, so `false` before one has opened is
 * ordering rather than failure — wait for {@link readDeviceProbe} to say
 * `OPENED`.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded the setup frame. `false` is no device
 *   yet, the probe being re-entered, or another channel being installed.
 */
export function startCopyChainProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_copy_chain() === 1;
}

/**
 * Poll the copy chain's in-flight readback once.
 *
 * A no-op — `false` — while a previous poll is unanswered or the bytes are
 * already in, so the gate can call it every frame. See
 * `__crcbl_web_gpu_probe_copy_chain_poll`.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether a poll was encoded this frame.
 */
export function pollCopyChainProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_copy_chain_poll() === 1;
}

/**
 * Read where the copy chain's readback has got to, and its bytes once it is
 * `READY`.
 *
 * {@link readDispatchProbe}'s copy sibling, and `state` first for its reason.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {WebAssembly.Memory} options.memory
 * @returns {{ state: number, name: string, reason: string, bytes: Uint8Array }}
 *   `reason` is the browser's own words under `FAILED`, the decode error
 *   under `UNDECODABLE`, and empty otherwise.
 */
export function readCopyChainProbe({ exports, memory }) {
  const state = exports.__crcbl_web_gpu_probe_copy_chain_state() >>> 0;
  const reason = readUtf8(
    memory,
    exports.__crcbl_web_gpu_probe_copy_chain_reason_ptr(),
    exports.__crcbl_web_gpu_probe_copy_chain_reason_len()
  );
  const ptr = exports.__crcbl_web_gpu_probe_copy_chain_bytes_ptr();
  const len = exports.__crcbl_web_gpu_probe_copy_chain_bytes_len() >>> 0;
  const bytes =
    len === 0
      ? new Uint8Array(0)
      : new Uint8Array(memory.buffer, ptr, len).slice();
  return { state, name: copyChainStateName(state), reason, bytes };
}
