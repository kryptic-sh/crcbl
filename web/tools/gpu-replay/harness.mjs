// Shared assertions, reply decoder, spec constants, and command builders for
// `web/tools/gpu-replay.mjs`.

import { deepStrictEqual } from 'node:assert/strict';

import { say } from '../browser-launch.mjs';
import { ReplyWriter } from '../../engine/gpu-reply.js';
import { frameOf, handle, readyWithDevice, stubDevice } from './stubs.mjs';

/**
 * `NO_ADAPTER_REASON` in `web/engine/gpu-replay.js`, restated rather than
 * imported: a value taken from the thing under test agrees with it by
 * construction, and this string is what a page ends up showing a person.
 */
export const NO_ADAPTER_REASON =
  'navigator.gpu.requestAdapter() granted no adapter';

/** `MAX_REASON_CHARS` in `web/engine/gpu-replay.js`, restated for that reason. */
export const MAX_REASON_CHARS = 512;

/** `MAX_PENDING_ERRORS` in `web/engine/gpu-replay.js`, restated for that reason. */
export const MAX_PENDING_ERRORS = 64;

/** `tag::MAX_DEVICE_ERRORS` — the most one `DeviceErrors` reply carries.
 * Restated rather than imported, for `MAX_PENDING_ERRORS`'s reason: the two are
 * equal today and neither follows the other. */
export const MAX_DEVICE_ERRORS = 64;

/**
 * The `GPUBufferUsage` bits, from the WebGPU specification.
 *
 * Spelled out here as well as in `gpu-replay.js` and deliberately not imported
 * from it: every expected value in this file is written out, because one taken
 * from the thing under test agrees with it whatever it says. These are the
 * numbers a browser's own `GPUBufferUsage` holds, and `browser-e2e.mjs` is what
 * holds this seam's mapping against that object in a real browser.
 */
export const GPU_BUFFER_USAGE = Object.freeze({
  MAP_READ: 0x0001,
  MAP_WRITE: 0x0002,
  COPY_SRC: 0x0004,
  COPY_DST: 0x0008,
  INDEX: 0x0010,
  VERTEX: 0x0020,
  UNIFORM: 0x0040,
  STORAGE: 0x0080,
  INDIRECT: 0x0100,
  QUERY_RESOLVE: 0x0200,
});

/**
 * The `GPUTextureUsage` bits, from the WebGPU specification.
 *
 * Written out for {@link GPU_BUFFER_USAGE}'s reason, and held against a real
 * browser's own namespace object by `browser-e2e.mjs` for the same one.
 */
export const GPU_TEXTURE_USAGE = Object.freeze({
  COPY_SRC: 0x01,
  COPY_DST: 0x02,
  TEXTURE_BINDING: 0x04,
  STORAGE_BINDING: 0x08,
  RENDER_ATTACHMENT: 0x10,
});

/**
 * `ImageSubresourceRange::ALL`, as it arrives off the wire.
 *
 * Written out rather than imported for every other expectation's reason, and
 * this one earns it twice over: what the checks below assert is that this number
 * **does not reach a browser**, so a constant taken from the translation that is
 * meant to remove it would be exactly the wrong source.
 */
export const SUBRESOURCE_ALL = 0xffff_ffff;

/**
 * `f32::MAX`, which is `SamplerDesc::default`'s `lod_max` — "no limit".
 *
 * Written out for {@link SUBRESOURCE_ALL}'s reason and earning it the same way
 * twice over, in the opposite direction: what the checks below assert is that
 * this number **does** reach the browser, as an explicit `lodMaxClamp` rather
 * than as an omitted member, so a constant taken from the file that decides that
 * would be exactly the wrong source.
 */
export const LOD_NO_LIMIT = 3.4028234663852886e38;

/**
 * `BindingResource::WHOLE_BUFFER`, which is `u64::MAX` on the wire.
 *
 * Written out for {@link SUBRESOURCE_ALL}'s reason, and earning it the same way:
 * what the checks below assert is that this number **does not reach a browser** —
 * it resolves to an *absent* `GPUBufferBinding.size` — so a constant taken from
 * the translation that removes it would be the wrong source. A `BigInt` because
 * it is a `u64`, which is what carries it verbatim.
 */
export const BUFFER_WHOLE = 0xffff_ffff_ffff_ffffn;

/** @type {string[]} */
export const failures = [];

/**
 * @param {boolean} condition
 * @param {string} what
 */
export function check(condition, what) {
  if (condition) say(`  ok   ${what}`);
  else {
    say(`  FAIL ${what}`);
    failures.push(what);
  }
}

/**
 * @param {unknown} actual
 * @param {unknown} expected
 * @param {string} what
 */
export function checkEqual(actual, expected, what) {
  try {
    deepStrictEqual(actual, expected);
    check(true, what);
  } catch (error) {
    const detail = String(error instanceof Error ? error.message : error)
      .split('\n')
      .map((line) => `       ${line}`)
      .join('\n');
    check(false, `${what}\n${detail}`);
  }
}

/**
 * The one reply in `bytes`, as far as the checks here need to read it.
 *
 * A READER FOR THIS FILE, AND NOT A CODEC. The reply format has exactly two
 * implementations and both are held to the committed fixture — Rust writes it,
 * `reply-encode.mjs` re-encodes it byte for byte — so nothing here defines
 * anything. What this exists for is the refusals: their reason is a string the
 * replayer *composes*, and asserting on whole buffers would mean restating that
 * wording verbatim, which pins prose rather than behaviour. So the two fields
 * that are behaviour — which reply came back, and the feature bits it blames —
 * are read out and asserted, and the wording is only ever checked for the part
 * that has to be actionable.
 *
 * The two device replies, the two surface-capability ones, the device errors and
 * the three a readback poll can answer are understood; anything else is a bug in
 * the check that called this. Of a
 * `Device` it reads the feature word and the first limit, which are the two the
 * checks below are about — and reading them *out of the buffer* is what makes
 * those checks about the replayer rather than about the mapping function they
 * would otherwise call twice. The capability record is read whole for the same
 * reason and a sharper one: every field of it is a decision this replayer made
 * about what a browser can honestly answer, and comparing against numbers spelled
 * out below is what says those are the decisions it made.
 *
 * A BUFFER WITH NO REPLY IN IT IS `undefined`, not a crash. "Nothing came back"
 * is a real outcome and the one several checks below exist to rule out — a
 * replayer that threw instead of answering leaves exactly this — so it has to
 * arrive at the check that asserts on it rather than as a `RangeError` from a
 * `DataView` three frames up, which names nothing and stops the run.
 *
 * @param {Uint8Array} bytes A whole reply buffer, header included.
 * @returns {{ tag: string, sequence: bigint, features?: bigint,
 *             maxImage2d?: number, reason?: string, unsupported?: bigint,
 *             caps?: object, cause?: number, messages?: string[],
 *             readback?: { index: number, generation: number },
 *             set?: { index: number, generation: number },
 *             firstQuery?: number, values?: bigint[],
 *             data?: number[] } | undefined}
 */
export function decodeOneReply(bytes) {
  // The header is the magic and the version word; every reply then opens with
  // its tag and the sequence it answers.
  if (bytes.length <= 10) return undefined;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 10;
  const tag = view.getUint8(at);
  const sequence = view.getBigUint64(at + 1, true);
  at += 9;
  /** A `u32` count, then that many one-byte enum codes. */
  const enumList = () => {
    const count = view.getUint32(at, true);
    at += 4;
    const codes = [...bytes.subarray(at, at + count)];
    at += count;
    return codes;
  };
  /** A `u32` length prefix, then that many UTF-8 bytes. */
  const string = () => {
    const length = view.getUint32(at, true);
    at += 4;
    const text = new TextDecoder('utf-8', { fatal: true }).decode(
      bytes.subarray(at, at + length)
    );
    at += length;
    return text;
  };
  if (tag === 0x02) {
    return {
      tag: 'Device',
      sequence,
      // `DeviceCaps` is the feature word and then `Limits` in declaration
      // order, whose first field is `max_image_2d`.
      features: view.getBigUint64(at, true),
      maxImage2d: view.getUint32(at + 8, true),
    };
  }
  if (tag === 0x03) {
    const reason = string();
    return {
      tag: 'DeviceFailed',
      sequence,
      reason,
      unsupported: view.getBigUint64(at, true),
    };
  }
  if (tag === 0x04) {
    // `SurfaceCaps` in declaration order: three counted lists of codes, two
    // counts, then an extent behind a presence byte. Spelled out one statement
    // at a time rather than as an object literal, so that reading the lists
    // before the counts is stated rather than left to evaluation order.
    const formats = enumList();
    const presentModes = enumList();
    const compositeAlpha = enumList();
    const minImageCount = view.getUint32(at, true);
    const maxImageCount = view.getUint32(at + 4, true);
    at += 8;
    const currentExtent =
      view.getUint8(at) === 1
        ? [view.getUint32(at + 1, true), view.getUint32(at + 5, true)]
        : null;
    return {
      tag: 'SurfaceCaps',
      sequence,
      caps: {
        formats,
        presentModes,
        compositeAlpha,
        minImageCount,
        maxImageCount,
        currentExtent,
      },
    };
  }
  /** A handle: an index and a generation packed into a `u64`. */
  const readHandle = () => {
    const bits = view.getBigUint64(at, true);
    at += 8;
    return {
      index: Number(bits & 0xffff_ffffn),
      generation: Number(bits >> 32n),
    };
  };
  if (tag === 0x10) {
    return { tag: 'ReadbackPending', sequence, readback: readHandle() };
  }
  if (tag === 0x11) {
    const readback = readHandle();
    const length = view.getUint32(at, true);
    at += 4;
    return {
      tag: 'ReadbackReady',
      sequence,
      readback,
      data: [...bytes.subarray(at, at + length)],
    };
  }
  if (tag === 0x12) {
    // `ReadbackFailed`: the handle, then the reason. Read whole, because the
    // reason *is* the behaviour here — the point of this reply is that a caller
    // learns why, rather than being told to poll again for ever.
    const readback = readHandle();
    return { tag: 'ReadbackFailed', sequence, readback, reason: string() };
  }
  if (tag === 0x18) {
    // `QueryResults`: the set, the first query, then a count and that many
    // `u64`s. Read whole, because the values *are* the behaviour — and an empty
    // list is the one way this reply says the read could not be served, so a
    // check has to be able to tell zero values from some.
    const set = readHandle();
    const firstQuery = view.getUint32(at, true);
    at += 4;
    const count = view.getUint32(at, true);
    at += 4;
    const values = [];
    for (let i = 0; i < count; i += 1) {
      values.push(view.getBigUint64(at, true));
      at += 8;
    }
    return { tag: 'QueryResults', sequence, set, firstQuery, values };
  }
  if (tag === 0x20) {
    // `DeviceErrors`: a count, then that many length-prefixed messages. Read
    // whole rather than sampled, because the messages *are* the behaviour here
    // — the check this exists for is that the text the browser produced is the
    // text that reaches wasm, not that something came back.
    const count = view.getUint32(at, true);
    at += 4;
    const messages = [];
    for (let i = 0; i < count; i += 1) messages.push(string());
    return { tag: 'DeviceErrors', sequence, messages };
  }
  if (tag !== 0x05) {
    throw new Error(`decodeOneReply does not read tag 0x${tag.toString(16)}`);
  }
  const reason = string();
  return {
    tag: 'SurfaceCapsFailed',
    sequence,
    reason,
    cause: view.getUint8(at),
  };
}

/**
 * One decoded reply as a line a failure message can carry.
 *
 * Hand-written rather than `JSON.stringify`, which throws on a `BigInt` — and
 * both interesting fields here are one.
 *
 * @param {ReturnType<typeof decodeOneReply> | undefined} reply
 */
export function shown(reply) {
  if (reply === undefined) return 'nothing';
  return (
    `${reply.tag} answering ${reply.sequence}` +
    `, unsupported 0x${(reply.unsupported ?? 0n).toString(16)}` +
    `, reason ${JSON.stringify(reply.reason ?? '')}`
  );
}

/**
 * What a `ReplyWriter` produces for one reply, for comparing against what the
 * replayer produced. See the header for what this does and does not prove.
 *
 * @param {(replies: ReplyWriter) => void} encode
 */
export function expectedReplies(encode) {
  const replies = new ReplyWriter();
  encode(replies);
  return replies.bytes;
}

// The resources a bind group names have to be built first, so these helpers
// record a layout and a resource of each kind at a chosen handle. Every
// descriptor is one this backend accepts, so what is under test is the group.
export const emptyLayoutAt = (h) => ({
  name: 'CreateBindGroupLayout',
  layout: h,
  label: null,
  entries: [],
});
export const storageBufferAt = (h) => ({
  name: 'CreateBuffer',
  buffer: h,
  label: null,
  size: 4096n,
  usage: ['STORAGE'],
  memory: 'DeviceLocal',
});
export const sampledImageAt = (h) => ({
  name: 'CreateImage',
  image: h,
  label: null,
  imageType: 'D2',
  extent: { width: 4, height: 4, depthOrLayers: 1 },
  format: 'RGBA8_UNORM',
  mipLevels: 1,
  samples: 1,
  usage: ['SAMPLED'],
});
export const viewOf = (h, imageHandle) => ({
  name: 'CreateImageView',
  view: h,
  label: null,
  image: imageHandle,
  viewType: 'D2',
  format: 'RGBA8_UNORM',
  range: {
    aspect: ['COLOR'],
    baseMip: 0,
    mipCount: SUBRESOURCE_ALL,
    baseLayer: 0,
    layerCount: SUBRESOURCE_ALL,
  },
});
export const samplerAt = (h) => ({
  name: 'CreateSampler',
  sampler: h,
  label: null,
  magFilter: 'Linear',
  minFilter: 'Linear',
  mipFilter: 'Linear',
  addressMode: ['ClampToEdge', 'Repeat', 'MirrorRepeat'],
  lodMin: 0,
  lodMax: LOD_NO_LIMIT,
  anisotropy: 1,
  compare: null,
});

export const emptyPipelineLayoutAt = (h) => ({
  name: 'CreatePipelineLayout',
  layout: h,
  label: null,
  bindGroupLayouts: [],
  pushConstants: null,
});

export const rasterReady = () =>
  readyWithDevice({ device: stubDevice(['depth32float-stencil8']) });

export const encoderCommand = {
  name: 'CreateCommandEncoder',
  label: null,
  queue: handle(1, 1),
};
export const openPass = {
  name: 'BeginRenderPass',
  label: null,
  colorAttachments: [],
  depthStencilAttachment: null,
  renderArea: { x: 0, y: 0, width: 1, height: 1 },
};
/**
 * Opens an encoder and a render pass on `replayer` and hands back the pass
 * the device recorded, so a check can read the calls made on it.
 *
 * @param {Replayer} replayer
 * @param {{ createdEncoders: object[] }} device
 */
export const openedPass = (replayer, device) => {
  replayer.replay(frameOf(encoderCommand, 600n));
  replayer.replay(frameOf(openPass, 601n));
  return device.createdEncoders.at(-1).pass;
};

export const querySetCommand = {
  name: 'CreateQuerySet',
  set: handle(90, 1),
  label: 'visibility',
  kind: 'Occlusion',
  count: 4,
};

export const beginComputePass = { name: 'BeginComputePass', label: null };
/**
 * Opens an encoder and a compute pass on `replayer` and hands back the compute
 * pass the device recorded, so a check can read the calls made on it.
 *
 * @param {Replayer} replayer
 * @param {{ createdEncoders: object[] }} device
 */
export const openedComputePass = (replayer, device) => {
  replayer.replay(frameOf(encoderCommand, 700n));
  replayer.replay(frameOf(beginComputePass, 701n));
  return device.createdEncoders.at(-1).computePass;
};
