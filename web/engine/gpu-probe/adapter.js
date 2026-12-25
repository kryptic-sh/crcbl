// Adapter enumeration probe.

import { readUtf8 } from '../wasm.js';
import { readLimitTable } from './limits.js';

/**
 * The `ADAPTER_*` codes `__crcbl_web_gpu_probe_adapter_state` answers, from
 * `crates/crcbl-webgpu/src/probe/adapter.rs`.
 *
 * `UNDECODABLE` is deliberately not folded into `REFUSED`: a refusal is a
 * browser with no GPU behind its WebGPU, and this is the two hand-written halves
 * of the format having drifted. They blame opposite ends of the build.
 */
export const ADAPTER = Object.freeze({
  UNASKED: 0,
  WAITING: 1,
  GRANTED: 2,
  REFUSED: 3,
  UNDECODABLE: 4,
});

/**
 * Names for those codes, for a log line that reads.
 *
 * @param {number} state
 * @returns {string}
 */
export function probeStateName(state) {
  const found = Object.entries(ADAPTER).find(([, code]) => code === state);
  return found ? found[0] : `unknown(${state})`;
}

/**
 * Asks wasm to encode an adapter enumeration.
 *
 * **It is not replayed here, and this call cannot say what the frame carried.**
 * The command sits in the channel's buffer until the demo's next frame, where
 * that loop drains it, replays it, and — a frame or more later, because WebGPU's
 * adapter API is a promise — hands the answer back. What the frame carried is
 * therefore the loop's to report: `globalThis.crcbl.gpu.stats()` names the
 * commands of the last frame it replayed, and {@link readAdapterProbe} is where
 * the answer surfaces.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm took the request. `false` is a channel
 *   already installed by something else, or a full waiting set.
 */
export function startAdapterProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_adapters() === 1;
}

/**
 * Reads where the adapter probe has got to.
 *
 * A reader and nothing more: the replies it is reading reached wasm through the
 * demo's frame loop, which is the page's one delivery. Call it once a frame
 * until the state settles. `WAITING` is the ordinary answer on the frames before
 * the browser has resolved its promise, and it is not a failure — it is the
 * whole shape of this seam.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {WebAssembly.Memory} options.memory
 * @returns {{ state: number, name: string, text: string,
 *            caps: { featuresLo: number, featuresHi: number, maxImage2d: number,
 *                    limitCount: number,
 *                    limits: Record<string, number | number[] | undefined> } }}
 *   `text` is the adapter's name under `GRANTED`, the reason under `REFUSED`,
 *   and the decode error under `UNDECODABLE`. `caps` is the part of the granted
 *   adapter's `DeviceCaps` the probe exports — see below — and is all zeros
 *   under every state but `GRANTED`, where `0` is also a legal value, so read it
 *   only once the state says so. `caps.limits` is the whole of the adapter's
 *   `crcbl_hal::Limits`, keyed by {@link LIMIT_ROWS}; `caps.limitCount` is how
 *   many scalars wasm said it had, so a caller can tell a full read from a
 *   table this file has fallen behind on.
 */
export function readAdapterProbe({ exports, memory }) {
  // `state` first, `ptr` second: `state` decodes a buffer and clones a string,
  // so it allocates, and an allocation may grow wasm memory and detach any view
  // built before it. `ptr`, `len` and every number read below allocate nothing,
  // which is what lets the limit table be read after the string.
  const state = exports.__crcbl_web_gpu_probe_adapter_state();
  const text = readUtf8(
    memory,
    exports.__crcbl_web_gpu_probe_adapter_text_ptr(),
    exports.__crcbl_web_gpu_probe_adapter_text_len()
  );
  // THE PART OF THE ANSWER A BROWSER CAN CORROBORATE. The whole of
  // `AdapterInfo` crosses the wire, but five of its seven wire fields are the
  // absences WebGPU forces — a browser has nothing to disagree with about a
  // vendor id it does not have. The feature word and the limits are what vary
  // per machine, so they are what `crates/crcbl-webgpu/src/probe/adapter.rs`
  // exports and what `browser-e2e.mjs` checks against `navigator.gpu`.
  //
  // Two halves rather than one `i64`, because the whole of this ABI is
  // `(i32, …) -> i32`. `>>> 0` because a wasm `i32` arrives signed.
  //
  // `maxImage2d` stays a member of its own beside the indexed table that also
  // carries it: it is the number every existing caller reads, and the table
  // arrived later.
  const limitCount = exports.__crcbl_web_gpu_probe_adapter_limit_count() >>> 0;
  const caps = {
    featuresLo: exports.__crcbl_web_gpu_probe_adapter_features_lo() >>> 0,
    featuresHi: exports.__crcbl_web_gpu_probe_adapter_features_hi() >>> 0,
    maxImage2d: exports.__crcbl_web_gpu_probe_adapter_max_image_2d() >>> 0,
    limitCount,
    limits: readLimitTable(
      limitCount,
      (index) => exports.__crcbl_web_gpu_probe_adapter_limit_lo(index),
      (index) => exports.__crcbl_web_gpu_probe_adapter_limit_hi(index)
    ),
  };
  return { state, name: probeStateName(state), text, caps };
}
