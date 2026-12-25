// Device request probe.

import { readUtf8 } from '../wasm.js';
import { readLimitTable } from './limits.js';

/**
 * The `DEVICE_*` codes `__crcbl_web_gpu_probe_device_state` answers, from
 * `crates/crcbl-webgpu/src/probe/device.rs`.
 *
 * `WAITING` is the ordinary answer on every frame between the ask and the
 * answer — `requestDevice` is a promise, and this is
 * `DeviceRequestState::Pending` seen through the ABI. `FAILED` is the browser
 * refusing, or wasm refusing to ask; `UNDECODABLE` is the format's two halves
 * having drifted, which blames the other end of the build entirely.
 */
export const DEVICE = Object.freeze({
  UNASKED: 0,
  WAITING: 1,
  OPENED: 2,
  FAILED: 3,
  UNDECODABLE: 4,
});

/**
 * The same, for the device's codes. Its own function rather than a second
 * argument, because the two tables happen to share their numbers and a call
 * that passed the wrong one would print a plausible name for the wrong state.
 *
 * @param {number} state
 * @returns {string}
 */
export function deviceStateName(state) {
  const found = Object.entries(DEVICE).find(([, code]) => code === state);
  return found ? found[0] : `unknown(${state})`;
}

/**
 * Asks wasm to encode a device request against the adapter it was granted.
 *
 * The device half of {@link startAdapterProbe} in every respect, including the
 * one that matters: it encodes and returns, and the demo's loop does the rest.
 *
 * The enumeration has to have been answered first — the descriptor names an
 * adapter id from one — so a `false` here right after
 * {@link startAdapterProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean}
 */
export function startDeviceProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_device() === 1;
}

/**
 * The same for the device request.
 *
 * **Either read drains wasm's reply buffer for both probes** — there is one
 * channel and one committed buffer, so whichever of the two `state` calls runs
 * first decodes it and hands each probe its own answer. Calling only this one is
 * therefore enough to settle an enumeration too, and a frame that called neither
 * leaves both waiting on a buffer the demo's loop has already delivered.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {WebAssembly.Memory} options.memory
 * @returns {{ state: number, name: string, reason: string,
 *            caps: { featuresLo: number, featuresHi: number, maxImage2d: number,
 *                    limitCount: number,
 *                    limits: Record<string, number | number[] | undefined> } }}
 *   `reason` says why no device opened and is empty when one did. `caps` is the
 *   **device's** — not the adapter's — and is all zeros under every state but
 *   `OPENED`, where `0` is also a legal value, so read it only once the state
 *   says so. `caps.limits` is the whole of the device's `crcbl_hal::Limits`,
 *   keyed by {@link LIMIT_ROWS}; `caps.limitCount` is how many scalars wasm said
 *   it had, and is the same count the adapter's read reports because the
 *   flattening is the same one.
 */
export function readDeviceProbe({ exports, memory }) {
  // `state` first, `ptr` second, for `readAdapterProbe`'s reason: this is the
  // call that allocates.
  const state = exports.__crcbl_web_gpu_probe_device_state();
  const reason = readUtf8(
    memory,
    exports.__crcbl_web_gpu_probe_device_reason_ptr(),
    exports.__crcbl_web_gpu_probe_device_reason_len()
  );
  // THE PART A BROWSER CAN CORROBORATE, and here it corroborates something the
  // adapter's numbers cannot: a page can open its own default device and read
  // `device.features` and `device.limits` off it, and both differ from the
  // adapter's on any machine whose adapter reports more than the floor.
  const limitCount = exports.__crcbl_web_gpu_probe_adapter_limit_count() >>> 0;
  const caps = {
    featuresLo: exports.__crcbl_web_gpu_probe_device_features_lo() >>> 0,
    featuresHi: exports.__crcbl_web_gpu_probe_device_features_hi() >>> 0,
    maxImage2d: exports.__crcbl_web_gpu_probe_device_max_image_2d() >>> 0,
    limitCount,
    limits: readLimitTable(
      limitCount,
      (index) => exports.__crcbl_web_gpu_probe_device_limit_lo(index),
      (index) => exports.__crcbl_web_gpu_probe_device_limit_hi(index)
    ),
  };
  return { state, name: deviceStateName(state), reason, caps };
}
