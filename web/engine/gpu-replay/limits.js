// Adapter info, device caps, and limits translation.

import { DEVICE_TYPE } from '../gpu-reply.js';
import { COPY_BYTES_PER_ROW_ALIGNMENT } from './copy.js';
import { halFeaturesFor } from './features.js';

/**
 * `crcbl_hal::Limits`, as `gpu-reply.js` wants it.
 *
 * @typedef {object} HalLimits
 * @property {number} maxImage2d
 * @property {number} maxImage3d
 * @property {number} maxImageArrayLayers
 * @property {bigint} maxStorageBufferRange
 * @property {bigint} maxUniformBufferRange
 * @property {number} maxBindGroups
 * @property {number} maxBindlessDescriptors
 * @property {number} maxPushConstantSize
 * @property {number} maxColorAttachments
 * @property {number} maxSampleCount
 * @property {number} maxDrawIndirectCount
 * @property {number[]} maxComputeWorkgroupSize
 * @property {number} maxComputeInvocationsPerWorkgroup
 * @property {number} maxComputeWorkgroupsPerDimension
 * @property {bigint} minUniformBufferOffsetAlignment
 * @property {bigint} minStorageBufferOffsetAlignment
 * @property {bigint} optimalBufferCopyOffsetAlignment
 * @property {number} maxSamplerAnisotropy
 */

/**
 * `crcbl_hal::AdapterInfo` without `backend`, which never crosses the wire.
 *
 * @typedef {object} HalAdapterInfo
 * @property {number} id
 * @property {string} name
 * @property {number} vendorId
 * @property {number} deviceId
 * @property {number} deviceType One of `DEVICE_TYPE`.
 * @property {string} driver
 * @property {bigint} features `crcbl_hal::Features` bits.
 * @property {HalLimits} limits
 */

/**
 * The sample counts WebGPU guarantees, as a ceiling.
 *
 * `GPUTextureDescriptor.sampleCount` is specified to be exactly `1` or `4` and
 * there is no limit to read a larger one from, so this is the spec's number and
 * not a guess about the hardware.
 */
const MAX_SAMPLE_COUNT = 4;

/**
 * A `GPUAdapter`'s or `GPUDevice`'s `limits` in the seam's names and units.
 *
 * BOTH KINDS, for `halFeaturesFor`'s reason and with a sharper consequence: an
 * adapter's limits are the ceilings it *could* grant, and a device's are the
 * ones it was created with — the specification's defaults for every member the
 * request did not name. Reporting the adapter's for a device would promise a
 * texture size a default device refuses, which is what this separation prevents.
 *
 * For the device *this backend* opens the two now coincide by construction,
 * because {@link requiredLimitsFor} asks for every member the adapter reports.
 * That is not a licence to read one off the other: the features still differ —
 * an optional feature the caller did not ask for is not granted — and any device
 * opened with a different descriptor differs on both.
 *
 * A few of the fields have no `GPUSupportedLimits` member behind them, and each
 * is a value the specification fixes rather than a number invented to fill a
 * gap: two are `0` because the feature they bound is absent — which is what
 * `crcbl_hal::Limits` documents `max_bindless_descriptors` and
 * `max_push_constant_size` to mean — and two are spec constants named above.
 * `max_draw_indirect_count` is `1` for the same reason: without
 * `DRAW_INDIRECT_COUNT`, one indirect call emits one draw.
 *
 * `max_sampler_anisotropy` is `1.0`, the floor, and deliberately not `16`.
 * WebGPU accepts a larger `maxAnisotropy` and clamps it to whatever the device
 * does, and reports that number nowhere — so there is no ceiling this backend
 * can *guarantee*, which is what a `Limits` field is. `SAMPLER_ANISOTROPY` is
 * withheld to match: a feature saying "anisotropy, see the limit for the cap"
 * beside a cap of 1 would be a contradiction.
 *
 * **This is a floor, not a refusal, and the other half of that is
 * {@link webgpuMaxAnisotropyFor}**, which passes an ask above `1` on to
 * `createSampler` and lets the device clamp it. The pair is deliberate — a
 * caller who respects this limit never asks for more, and one who ignores it
 * gets what the device gives — but it only reads as deliberate from whichever
 * of the two you happen to open, so each names the other. The pass-through was
 * kept (decided 2026-09-06, `docs/browser.md`): refusing above `1` would
 * make anisotropic filtering permanently unreachable here.
 *
 * @param {{ limits?: object, features?: ReadonlySet<string> }} source An
 *   adapter or a device.
 * @returns {HalLimits}
 */
export function halLimitsFor(source) {
  const limits = source.limits ?? {};
  /**
   * One `GPUSupportedLimits` member as the `BigInt` the seam wants, naming it
   * if the browser had no number there. `BigInt(undefined)` throws a `TypeError`
   * that says only "cannot convert", which in a promise callback three frames
   * from the call is nothing to go on.
   *
   * @param {unknown} value
   * @param {string} name
   */
  const big = (value, name) => {
    if (typeof value !== 'number' || !Number.isInteger(value)) {
      throw new TypeError(
        `the adapter reported no integer ${name}: ${String(value)}`
      );
    }
    return BigInt(value);
  };
  return {
    maxImage2d: limits.maxTextureDimension2D,
    maxImage3d: limits.maxTextureDimension3D,
    maxImageArrayLayers: limits.maxTextureArrayLayers,
    maxStorageBufferRange: big(
      limits.maxStorageBufferBindingSize,
      'maxStorageBufferBindingSize'
    ),
    maxUniformBufferRange: big(
      limits.maxUniformBufferBindingSize,
      'maxUniformBufferBindingSize'
    ),
    maxBindGroups: limits.maxBindGroups,
    // No bindless model, so the count `Limits` documents for its absence.
    maxBindlessDescriptors: 0,
    // WGSL has no push constants, so likewise.
    maxPushConstantSize: 0,
    maxColorAttachments: limits.maxColorAttachments,
    maxSampleCount: MAX_SAMPLE_COUNT,
    maxDrawIndirectCount: 1,
    maxComputeWorkgroupSize: [
      limits.maxComputeWorkgroupSizeX,
      limits.maxComputeWorkgroupSizeY,
      limits.maxComputeWorkgroupSizeZ,
    ],
    maxComputeInvocationsPerWorkgroup: limits.maxComputeInvocationsPerWorkgroup,
    maxComputeWorkgroupsPerDimension: limits.maxComputeWorkgroupsPerDimension,
    minUniformBufferOffsetAlignment: big(
      limits.minUniformBufferOffsetAlignment,
      'minUniformBufferOffsetAlignment'
    ),
    minStorageBufferOffsetAlignment: big(
      limits.minStorageBufferOffsetAlignment,
      'minStorageBufferOffsetAlignment'
    ),
    optimalBufferCopyOffsetAlignment: COPY_BYTES_PER_ROW_ALIGNMENT,
    maxSamplerAnisotropy: 1,
  };
}

/**
 * An adapter's own ceilings, as the `requiredLimits` a device is asked for.
 *
 * WHY THE CEILINGS AND NOT THE DEFAULTS. WebGPU is the only backend under this
 * seam that caps *per-stage binding counts*, and it caps them low: eight storage
 * buffers per stage, where `crcbl-render`'s draw-argument pass binds fourteen in
 * one compute layout. Nothing in `crcbl_hal::Limits` can express that number —
 * the seam has no per-stage binding field at all, because Vulkan, Metal and DX12
 * do not need one — so a device opened with the specification's defaults refuses
 * that bind group layout, then its pipeline, then every draw behind it. That is
 * a device this backend cannot render with, whatever the caller asked for.
 *
 * WHY IT IS NOT THIS FILE DECIDING SOMETHING THE CALLER DID NOT. `crcbl-wgpu`
 * opens its device with `adapter.limits()` for the same reason (see
 * `WgpuDevice::request`), so "everything this adapter offers" is the engine's
 * established policy for opening a device rather than a number chosen here.
 * Asking for exactly the adapter's own ceilings is also the one request that
 * cannot be refused over limits: every member of `GPUSupportedLimits` is by
 * definition supported by the adapter reporting it, and `requestDevice` rejects
 * the *whole* request over one that is not — the same hazard `requiredFeatures`
 * has above.
 *
 * NOTHING IS CLAMPED AND NOTHING IS HIDDEN. The device is asked for the ceilings
 * and then reports its own limits back through {@link halLimitsFor}, which is
 * what `Reply::Device` carries and what `crcbl_hal::Device::caps` answers — so a
 * browser that granted less than was asked for says so where the caller already
 * looks, rather than leaving the engine believing it got what it asked for.
 *
 * The keys are the adapter's own, walked rather than listed: `requiredLimits`
 * rejects a key WebGPU does not define, and a hand-written list is a second
 * place for a spec addition to go missing. Non-numeric members are skipped so a
 * future `GPUSupportedLimits` member that is not a number cannot turn a device
 * request into a `TypeError`.
 *
 * @param {{ limits?: object }} adapter The `GPUAdapter` being opened.
 * @returns {Record<string, number>} A `GPUDeviceDescriptor.requiredLimits`.
 */
export function requiredLimitsFor(adapter) {
  /** @type {Record<string, number>} */
  const asked = {};
  const limits = adapter.limits;
  if (!limits) return asked;
  for (const key in limits) {
    const value = limits[key];
    if (typeof value === 'number' && Number.isFinite(value)) asked[key] = value;
  }
  return asked;
}

/**
 * Everything the seam wants to know about an adapter, from everything WebGPU
 * will say about one.
 *
 * FOUR FIELDS HAVE NO WEBGPU ANSWER AT ALL, and each gets the value that means
 * absent rather than one that looks real. `GPUAdapterInfo` is four strings —
 * `vendor`, `architecture`, `device`, `description` — and nothing else:
 *
 *   * `vendorId` and `deviceId` are `0`, which `crcbl_hal::AdapterInfo`
 *     documents as "unknown". `info.vendor` is a *name* like `"apple"`; turning
 *     one into a PCI id would be an invention the far side could not tell from a
 *     real id.
 *   * `deviceType` is `OTHER` — "the backend declined to say". WebGPU does not
 *     report discrete versus integrated. `adapter.isFallbackAdapter` is the
 *     nearest thing on offer and is a different claim: it grades performance,
 *     not device class, so reading it as `CPU` would be a guess.
 *   * `driver` is the empty string. There is no driver name or version anywhere
 *     in WebGPU; empty is the absence, not a driver called `""`.
 *
 * `id` is `0` because `requestAdapter()` grants one adapter or none, so there is
 * no second position to be in.
 *
 * @param {GPUAdapter} adapter
 * @returns {HalAdapterInfo}
 */
export function halAdapterInfoFor(adapter) {
  return {
    id: 0,
    name: adapterName(adapter),
    vendorId: 0,
    deviceId: 0,
    deviceType: DEVICE_TYPE.OTHER,
    driver: '',
    features: halFeaturesFor(adapter),
    limits: halLimitsFor(adapter),
  };
}

/**
 * `crcbl_hal::DeviceCaps` for the device that was actually opened.
 *
 * Read off the `GPUDevice` and never off the adapter it came from — see
 * `halFeaturesFor` and `halLimitsFor` for what differs between the two, and
 * `crates/crcbl-webgpu/src/reply.rs` for why the seam insists on the
 * distinction.
 *
 * @param {GPUDevice} device
 * @returns {{ features: bigint, limits: HalLimits }}
 */
export function halDeviceCapsFor(device) {
  return { features: halFeaturesFor(device), limits: halLimitsFor(device) };
}

/**
 * Everything the browser can say about an adapter, as one line.
 *
 * `GPUAdapter.info` is a `GPUAdapterInfo` with four strings, any of which a
 * browser may leave empty — Chrome fills `vendor`, `architecture` and `device`
 * on some platforms and only `description` on others, and Firefox differs again.
 * They are joined rather than picked between so the name says as much as the
 * browser was willing to, and an adapter that answered nothing at all comes back
 * as the empty string rather than as `undefined`: the reply's `name` field is
 * allowed to be empty, and that is a real answer.
 *
 * @param {GPUAdapter} adapter
 * @returns {string}
 */
function adapterName(adapter) {
  const info = adapter.info ?? {};
  return [info.vendor, info.architecture, info.device, info.description]
    .filter(Boolean)
    .join(' ');
}
