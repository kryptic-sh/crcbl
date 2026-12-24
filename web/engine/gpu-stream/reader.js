// `StreamDecodeError` and `ByteReader` for `crcbl-webgpu`'s command stream.

import {
  ABSENT,
  BINDING_FLAGS,
  BINDING_KIND,
  BINDING_RESOURCE,
  BLEND_FACTOR,
  BLEND_OP,
  COLOR_WRITES,
  COMPARE_OP,
  CULL_MODE,
  FEATURES_CLAIMED,
  FRONT_FACE,
  IMAGE_ASPECT,
  IMAGE_FORMAT,
  IMAGE_VIEW_TYPE,
  LOAD_OP,
  MAX_ELEMENT_COUNT,
  MAX_FIELD_BYTES,
  POLYGON_MODE,
  PRESENT,
  PRIMITIVE_TOPOLOGY,
  RESOURCE_STATE,
  SAMPLE_TYPE,
  SHADER_STAGES,
  STENCIL_OP,
  STORE_OP,
} from './tables.js';

// ── Errors ───────────────────────────────────────────────────────────────────

/**
 * Everything a malformed stream can be.
 *
 * `kind` mirrors a variant of `crcbl_webgpu::DecodeError` one for one, and
 * `details` carries that variant's fields under their Rust names. A caller
 * branches on `kind`; the message is for a human.
 *
 * @typedef {object} DecodeErrorDetails
 * @property {string} [field] Field that carried the offending value.
 * @property {number} [tag] The unknown tag byte.
 * @property {number} [offset] Where a too-short read started.
 * @property {number} [needed] Bytes that read wanted.
 * @property {number} [remaining] Bytes actually left.
 * @property {number} [len] A length or count past its cap.
 * @property {number|bigint} [code] An enum, bitflags or presence value no
 *   variant claims. A `bigint` for the one field that is sixty-four bits wide,
 *   `crcbl_hal::Features`, because a number could not carry the offending value
 *   back exactly — which is the whole of what this field is for.
 * @property {number} [found] Version the buffer declared.
 * @property {number} [expected] Version this build speaks.
 */
export class StreamDecodeError extends Error {
  /**
   * @param {'BadMagic'|'UnsupportedVersion'|'TooShort'|'UnknownTag'|'InvalidLength'|'InvalidEnum'|'NullHandle'|'NotUtf8'} kind
   * @param {string} message
   * @param {DecodeErrorDetails} [details]
   */
  constructor(kind, message, details = {}) {
    super(message);
    this.name = 'StreamDecodeError';
    this.kind = kind;
    this.details = details;
  }
}

// ── ByteReader ───────────────────────────────────────────────────────────────

/**
 * A cursor over a stream buffer that bounds-checks every read.
 *
 * Every command decoder goes through this rather than hand-rolling an offset test
 * per field, for the reason `reader.rs` gives: that is one more chance to get a
 * bound wrong at each of them, and this seam has a lot of fields.
 */
export class ByteReader {
  /** @type {Uint8Array} */
  #bytes;
  /** @type {DataView} */
  #view;
  /** @type {TextDecoder} */
  #utf8 = new TextDecoder('utf-8', { fatal: true });
  #offset = 0;

  /** @param {Uint8Array} bytes */
  constructor(bytes) {
    this.#bytes = bytes;
    this.#view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }

  get remaining() {
    return this.#bytes.byteLength - this.#offset;
  }

  get isEmpty() {
    return this.remaining === 0;
  }

  /**
   * Reserves `needed` bytes and returns where they start, advancing past them.
   * Every read in this class begins here, so no other method indexes.
   *
   * @param {number} needed
   * @returns {number}
   */
  #take(needed) {
    if (this.remaining < needed) {
      throw new StreamDecodeError(
        'TooShort',
        `stream too short: need ${needed} bytes at offset ${this.#offset}, have ${this.remaining}`,
        { needed, offset: this.#offset, remaining: this.remaining }
      );
    }
    const at = this.#offset;
    this.#offset += needed;
    return at;
  }

  /**
   * A borrowed window on `len` bytes. It is a view over whatever the caller
   * handed in — wasm memory, in the browser — so it is compared or copied
   * before this method is called again, and never retained.
   *
   * @param {number} len
   * @returns {Uint8Array}
   */
  readBytes(len) {
    const at = this.#take(len);
    return this.#bytes.subarray(at, at + len);
  }

  readU8() {
    return this.#view.getUint8(this.#take(1));
  }

  readU16() {
    return this.#view.getUint16(this.#take(2), true);
  }

  readU32() {
    return this.#view.getUint32(this.#take(4), true);
  }

  readI32() {
    return this.#view.getInt32(this.#take(4), true);
  }

  readU64() {
    return this.#view.getBigUint64(this.#take(8), true);
  }

  readF32() {
    return this.#view.getFloat32(this.#take(4), true);
  }

  /**
   * A handle, as the `u64` `Handle::to_bits` packs: index low, generation high.
   * Bounds-checked as the eight bytes it is, so a truncation reports the same
   * numbers the Rust decoder does.
   *
   * @returns {{ index: number, generation: number }}
   */
  #readHandleBits() {
    const at = this.#take(8);
    return {
      index: this.#view.getUint32(at, true),
      generation: this.#view.getUint32(at + 4, true),
    };
  }

  /**
   * A handle that may not be absent. A zero generation is what
   * `Handle::from_bits` rejects, and no real handle ever has one.
   *
   * @param {string} field
   * @returns {{ index: number, generation: number }}
   */
  readHandle(field) {
    const handle = this.#readHandleBits();
    if (handle.generation === 0) {
      throw new StreamDecodeError('NullHandle', `${field} is a null handle`, {
        field,
      });
    }
    return handle;
  }

  /**
   * A handle that may be absent, as a bare `u64` with zero for `None`. No
   * presence byte: the generation's niche is what makes zero unambiguous.
   *
   * @returns {{ index: number, generation: number } | null}
   */
  readOptHandle() {
    const handle = this.#readHandleBits();
    return handle.generation === 0 ? null : handle;
  }

  /**
   * @param {string} field
   * @param {number} cap
   * @returns {number}
   */
  #readLen(field, cap) {
    const len = this.readU32();
    if (len > cap) {
      throw new StreamDecodeError(
        'InvalidLength',
        `invalid length for ${field}: ${len}`,
        { field, len }
      );
    }
    return len;
  }

  /**
   * A length-prefixed byte field, capped by `MAX_FIELD_BYTES`. Copied, because
   * the command object outlives the view it was decoded from.
   *
   * @param {string} field
   * @returns {Uint8Array}
   */
  readField(field) {
    return this.readBytes(this.#readLen(field, MAX_FIELD_BYTES)).slice();
  }

  /**
   * @param {string} field
   * @returns {string}
   */
  readString(field) {
    // `slice`, because `decode` refuses a view onto a `SharedArrayBuffer` and
    // the browser's threaded build hands this reader exactly that. Without it a
    // threaded demo reports its first `DeviceDesc::label` as invalid UTF-8 —
    // measured — because the `TypeError` lands in the `catch` below and is
    // reported as the only failure this decode used to have.
    const bytes = this.readBytes(this.#readLen(field, MAX_FIELD_BYTES)).slice();
    try {
      return this.#utf8.decode(bytes);
    } catch {
      throw new StreamDecodeError('NotUtf8', `${field} is not valid UTF-8`, {
        field,
      });
    }
  }

  /**
   * A presence byte, then the string if there is one. `Some("")` and `None` are
   * different values and stay different here.
   *
   * @param {string} field
   * @returns {string | null}
   */
  readOptString(field) {
    return this.readPresent(field) ? this.readString(field) : null;
  }

  /**
   * A presence byte. Anything but the two canonical values is refused rather
   * than read as truthy.
   *
   * @param {string} field
   * @returns {boolean}
   */
  readPresent(field) {
    const code = this.readU8();
    if (code === ABSENT) return false;
    if (code === PRESENT) return true;
    throw new StreamDecodeError(
      'InvalidEnum',
      `invalid code for ${field}: 0x${code.toString(16)}`,
      { field, code }
    );
  }

  /**
   * An element count, capped by `MAX_ELEMENT_COUNT` *and* by the bytes left —
   * every element costs at least one byte, so a count past that cannot be
   * honest, and neither cap alone bounds the work on its own.
   *
   * @param {string} field
   * @returns {number}
   */
  readCount(field) {
    const count = this.#readLen(field, MAX_ELEMENT_COUNT);
    if (count > this.remaining) {
      throw new StreamDecodeError(
        'InvalidLength',
        `invalid length for ${field}: ${count}`,
        { field, len: count }
      );
    }
    return count;
  }

  /**
   * An enum code, through the table that claims it.
   *
   * @param {string} field
   * @param {readonly string[]} table
   * @returns {string}
   */
  readEnum(field, table) {
    const code = this.readU8();
    const name = table[code];
    if (name === undefined) {
      throw new StreamDecodeError(
        'InvalidEnum',
        `invalid code for ${field}: 0x${code.toString(16)}`,
        { field, code }
      );
    }
    return name;
  }

  /**
   * A presence byte, then an enum code if there is one.
   *
   * The optional-field rule applied to an enum rather than to a string: a
   * presence byte, because nothing but a handle has a niche to spare. It is two
   * reads rather than a table with a reserved "absent" row for a reason a
   * one-variant table would hide — `CompareOp::Never` is code `0`, so a reserved
   * absent row would put "no comparison at all" and "a comparison that always
   * fails" one byte apart, and a shadow sampler built with the second returns
   * zero everywhere.
   *
   * @param {string} field
   * @param {readonly string[]} table
   * @returns {string | null}
   */
  readOptEnum(field, table) {
    return this.readPresent(field) ? this.readEnum(field, table) : null;
  }

  /**
   * A presence byte, then a `u32` if there is one.
   *
   * The optional-field rule applied to a scalar rather than a string or an enum,
   * for `BindGroupDesc::variable_count`: a presence byte, because a bare `u32`
   * has no value to spare for `None` — `Some(0)` is a real variable count, so a
   * decoder that read the presence byte as the value would turn "no count" into
   * "a count of zero".
   *
   * @param {string} field
   * @returns {number | null}
   */
  readOptU32(field) {
    return this.readPresent(field) ? this.readU32() : null;
  }

  /**
   * A presence byte, then a `crcbl_hal::PushConstantRange` if there is one.
   *
   * The optional-field rule applied to a struct rather than a scalar. Its
   * `stages` reads through {@link ByteReader#readFlags} against {@link
   * SHADER_STAGES}, so a stage bit no flag claims is an error rather than a
   * truncation. The whole range crosses only so `gpu-replay.js` can refuse a
   * present one *by name* — WebGPU has no push constants at all — which is why
   * the strictness on the stages it carries still matters.
   *
   * @param {string} field
   * @returns {{ stages: string[], offset: number, size: number } | null}
   */
  readOptPushConstantRange(field) {
    if (!this.readPresent(field)) return null;
    return {
      stages: this.readFlags('PushConstantRange::stages', SHADER_STAGES),
      offset: this.readU32(),
      size: this.readU32(),
    };
  }

  /**
   * A presence byte, then a `crcbl_hal::PassTimestampWrites` if there is one.
   *
   * The trailing field of both pass descriptors, and the only way a timestamp
   * reaches this backend: it becomes `GPURenderPassDescriptor.timestampWrites`
   * unchanged, `querySet`/`beginningOfPassWriteIndex`/`endOfPassWriteIndex` for
   * `set`/`beginning_of_pass`/`end_of_pass`. Shared by both arms so the two
   * cannot decode it differently.
   *
   * @param {string} field
   * @returns {{ set: bigint, beginningOfPass: number, endOfPass: number } | null}
   */
  readTimestampWrites(field) {
    if (!this.readPresent(field)) return null;
    return {
      set: this.readHandle('PassTimestampWrites::set'),
      beginningOfPass: this.readU32(),
      endOfPass: this.readU32(),
    };
  }

  /**
   * A `u32`-word slice: a count of words, then that many little-endian words.
   *
   * `crcbl_hal::ShaderModuleDesc::spirv`'s shape, and the one field on this stream
   * a browser never *uses* — WGSL is what `createShaderModule` consumes — but
   * still has to *traverse*, because it sits before the fields after it. Decoded
   * to a plain array of numbers, each `u32` and therefore exact, so the cursor
   * lands correctly on the WGSL that follows however many words there are. Absence
   * is the empty slice: a zero count is a real absent artifact, not a sentinel.
   *
   * @param {string} field
   * @returns {number[]}
   */
  readWords(field) {
    const count = this.readCount(field);
    const words = new Array(count);
    for (let i = 0; i < count; i += 1) words[i] = this.readU32();
    return words;
  }

  /**
   * A counted list of `(entry point, container)` pairs — the shape
   * `crcbl_hal::ShaderModuleDesc::dxil` crosses on, and the worst-shaped field on
   * the seam: each element is a length-prefixed string **and** a length-prefixed
   * byte slice, two variable-length leaves a fixed-stride reader cannot skip.
   *
   * The name is read first and the container second, each with its own length
   * prefix, so a pair whose container is empty is a *present* pair with a
   * zero-length blob rather than an absent one — the empty list is the only
   * absence. The container is copied, because the command object outlives the view
   * it was decoded from, exactly as {@link ByteReader#readField} is.
   *
   * @param {string} field
   * @returns {{ entryPoint: string, container: Uint8Array }[]}
   */
  readDxil(field) {
    const count = this.readCount(field);
    const pairs = new Array(count);
    for (let i = 0; i < count; i += 1) {
      pairs[i] = {
        entryPoint: this.readString(field),
        container: this.readField(field),
      };
    }
    return pairs;
  }

  /**
   * A bitflags value, as the names of the bits it sets in ascending bit order.
   *
   * Strict, like `from_bits` and unlike `from_bits_truncate`: a bit no flag
   * claims is an error, because truncating would silently drop something the
   * encoder meant.
   *
   * @param {string} field
   * @param {readonly string[]} table
   * @returns {string[]}
   */
  readFlags(field, table) {
    const bits = this.readU32();
    const claimed = 2 ** table.length - 1;
    if ((bits & ~claimed) >>> 0 !== 0) {
      throw new StreamDecodeError(
        'InvalidEnum',
        `invalid code for ${field}: 0x${bits.toString(16)}`,
        { field, code: bits }
      );
    }
    return table.filter((_, bit) => (bits & (1 << bit)) !== 0);
  }

  /**
   * A `crcbl_hal::Features` word, as the `BigInt` it is — sixty-four bits, and
   * a number is exact only to fifty-three.
   *
   * Strict for `readFlags`'s reason and refused the same way; see
   * {@link FEATURES_CLAIMED} for why this one stays a word rather than becoming
   * a list of names.
   *
   * @param {string} field
   * @returns {bigint}
   */
  readFeatures(field) {
    const bits = this.readU64();
    if ((bits & ~FEATURES_CLAIMED) !== 0n) {
      throw new StreamDecodeError(
        'InvalidEnum',
        `invalid code for ${field}: 0x${bits.toString(16)}`,
        { field, code: bits }
      );
    }
    return bits;
  }

  /** @returns {{ color: number[], depth: number, stencil: number }} */
  readClearValue() {
    return {
      color: [this.readF32(), this.readF32(), this.readF32(), this.readF32()],
      depth: this.readF32(),
      stencil: this.readU32(),
    };
  }

  /** @returns {{ x: number, y: number, width: number, height: number }} */
  readRect() {
    return {
      x: this.readI32(),
      y: this.readI32(),
      width: this.readU32(),
      height: this.readU32(),
    };
  }

  /**
   * A `crcbl_hal::Extent3d`. `depthOrLayers` is the depth for an `ImageType.D3`
   * and the array-layer count otherwise, and only the image type says which.
   *
   * @returns {{ width: number, height: number, depthOrLayers: number }}
   */
  readExtent() {
    return {
      width: this.readU32(),
      height: this.readU32(),
      depthOrLayers: this.readU32(),
    };
  }

  /**
   * A `crcbl_hal::ImageSubresourceRange`. `mipCount` and `layerCount` carry
   * `ImageSubresourceRange::ALL` — `0xFFFFFFFF`, "every remaining one" —
   * verbatim: resolving it needs the image's own counts, which the encoder does
   * not have either.
   *
   * @returns {{ aspect: string[], baseMip: number, mipCount: number, baseLayer: number, layerCount: number }}
   */
  readSubresourceRange() {
    return {
      aspect: this.readFlags('ImageSubresourceRange::aspect', IMAGE_ASPECT),
      baseMip: this.readU32(),
      mipCount: this.readU32(),
      baseLayer: this.readU32(),
      layerCount: this.readU32(),
    };
  }

  /**
   * A `crcbl_hal::ImageSubresourceLayers` — the single mip level a copy
   * addresses, distinct from the range above in that it has one `mip` rather
   * than a base-and-count. Its aspect goes through the same strict flag reader.
   *
   * @returns {{ aspect: string[], mip: number, baseLayer: number, layerCount: number }}
   */
  readSubresourceLayers() {
    return {
      aspect: this.readFlags('ImageSubresourceLayers::aspect', IMAGE_ASPECT),
      mip: this.readU32(),
      baseLayer: this.readU32(),
      layerCount: this.readU32(),
    };
  }

  /**
   * A `crcbl_hal::Offset3d` — three signed texel offsets, `x`, `y`, `z`.
   *
   * @returns {{ x: number, y: number, z: number }}
   */
  readOffset() {
    return { x: this.readI32(), y: this.readI32(), z: this.readI32() };
  }

  /**
   * A `crcbl_hal::SemaphoreWait` (or `SemaphoreSignal`, which is the same two
   * fields): the handle, then the `u64` value carried as a `BigInt`. WebGPU has
   * no semaphores, so the replayer refuses any non-empty list this appears in —
   * but the pair is decoded whole so the refusal can name it and the round trip
   * holds.
   *
   * @returns {{ semaphore: { index: number, generation: number }, value: bigint }}
   */
  readSemaphore(field) {
    return {
      semaphore: this.readHandle(field),
      value: this.readU64(),
    };
  }

  /**
   * A barrier's optional `crcbl_hal::QueueTransfer`: a presence byte, then the
   * releasing and acquiring queue handles if present. `null` when absent. WebGPU
   * has one implicit queue, so the replayer has none to honour a transfer with —
   * but it decodes whole so the round trip holds.
   *
   * @returns {{ from: { index: number, generation: number },
   *   to: { index: number, generation: number } } | null}
   */
  readQueueTransfer() {
    if (!this.readPresent('QueueTransfer')) return null;
    return {
      from: this.readHandle('QueueTransfer::from'),
      to: this.readHandle('QueueTransfer::to'),
    };
  }

  /**
   * A `crcbl_hal::BufferBarrier`: the buffer, its `from`/`to` states, then the
   * optional queue transfer. Carried whole though a `PipelineBarrier` is a
   * no-op — see {@link RESOURCE_STATE}.
   *
   * @returns {{ buffer: { index: number, generation: number }, from: string,
   *   to: string, queueTransfer: object|null }}
   */
  readBufferBarrier() {
    return {
      buffer: this.readHandle('BufferBarrier::buffer'),
      from: this.readEnum('BufferBarrier::from', RESOURCE_STATE),
      to: this.readEnum('BufferBarrier::to', RESOURCE_STATE),
      queueTransfer: this.readQueueTransfer(),
    };
  }

  /**
   * A `crcbl_hal::ImageBarrier`: the image, the subresource range it covers, its
   * `from`/`to` states, then the optional queue transfer.
   *
   * @returns {{ image: { index: number, generation: number }, range: object,
   *   from: string, to: string, queueTransfer: object|null }}
   */
  readImageBarrier() {
    return {
      image: this.readHandle('ImageBarrier::image'),
      range: this.readSubresourceRange(),
      from: this.readEnum('ImageBarrier::from', RESOURCE_STATE),
      to: this.readEnum('ImageBarrier::to', RESOURCE_STATE),
      queueTransfer: this.readQueueTransfer(),
    };
  }

  /**
   * A `crcbl_hal::BindingKind`: a code, then that variant's own fields.
   *
   * The one enum on this stream whose rows have bodies, and the reason the
   * refusal below is not optional: the bodies are different lengths, so a code
   * this build does not claim cannot be skipped past — there is no way to know
   * how far. See {@link BINDING_KIND}.
   *
   * The shape it answers with is `{ name, …fields }`, which is the shape a
   * command already has, so `gpu-replay.js` switches on `kind.name` exactly as
   * `replay` switches on `command.name`.
   *
   * @param {string} field
   * @returns {object}
   */
  readBindingKind(field) {
    const name = this.readEnum(field, BINDING_KIND);
    switch (name) {
      case 'UniformBuffer':
        return { name, dynamic: this.readPresent('BindingKind::dynamic') };
      case 'StorageBuffer':
        return {
          name,
          readOnly: this.readPresent('BindingKind::read_only'),
          dynamic: this.readPresent('BindingKind::dynamic'),
          // D3D12's structured-view element size. WebGPU has no member for it,
          // so the replayer never reads it — but it is in the record, and the
          // cursor has to step over it.
          stride: this.readU32(),
        };
      case 'SampledImage':
        return {
          name,
          viewType: this.readEnum('BindingKind::view_type', IMAGE_VIEW_TYPE),
          sampleType: this.readEnum('BindingKind::sample_type', SAMPLE_TYPE),
        };
      // The longest body of the five: a presence byte and *two* code bytes,
      // because `GPUStorageTextureBindingLayout` needs both a `viewDimension`
      // and a `format` and has no default for the format at all.
      case 'StorageImage':
        return {
          name,
          readOnly: this.readPresent('BindingKind::read_only'),
          viewType: this.readEnum('BindingKind::view_type', IMAGE_VIEW_TYPE),
          format: this.readEnum('BindingKind::format', IMAGE_FORMAT),
        };
      // The last row, and spelled out rather than left to a `default`: a
      // `default` here would give a variant added tomorrow an empty body and
      // leave the cursor one field short, which is the failure the table's own
      // docs describe.
      default:
        return {
          name,
          comparison: this.readPresent('BindingKind::comparison'),
        };
    }
  }

  /**
   * One `crcbl_hal::BindGroupLayoutEntry`, in the order the struct declares its
   * fields.
   *
   * `count` and `flags` cross **verbatim**, sentinel and all: `u32::MAX` means
   * "as many descriptors as this device can" and is resolved against a device's
   * own `max_bindless_descriptors`, which is a number this decoder does not have
   * — and `gpu-replay.js` has no binding arrays to resolve it into, so it
   * refuses. Both are the sentinel rule in `docs/browser.md`: the
   * encoder never decides, and what the resolution is remains the replayer's to
   * work out per field.
   *
   * @returns {{ binding: number, visibility: string[], kind: object,
   *             count: number, flags: string[] }}
   */
  readBindGroupLayoutEntry() {
    return {
      binding: this.readU32(),
      visibility: this.readFlags(
        'BindGroupLayoutEntry::visibility',
        SHADER_STAGES
      ),
      kind: this.readBindingKind('BindGroupLayoutEntry::kind'),
      count: this.readU32(),
      flags: this.readFlags('BindGroupLayoutEntry::flags', BINDING_FLAGS),
    };
  }

  /**
   * A `crcbl_hal::BindingResource`: a discriminant, then that variant's own
   * fields.
   *
   * The second enum on this stream whose rows have bodies, and the reason the
   * refusal below is not optional is {@link BINDING_RESOURCE}'s: the bodies are
   * different lengths, so a code this build does not claim cannot be skipped past.
   *
   * `offset` and `size` are `BigInt` — they are `u64` on the wire, and `size`
   * carries `BindingResource::WHOLE_BUFFER` (`u64::MAX`) through verbatim, which a
   * `Number` would round. The shape it answers with is `{ name, …fields }`, so
   * `gpu-replay.js` switches on `resource.name` exactly as `replay` switches on
   * `command.name`.
   *
   * @param {string} field
   * @returns {object}
   */
  readBindingResource(field) {
    const name = this.readEnum(field, BINDING_RESOURCE);
    switch (name) {
      case 'Buffer':
        return {
          name,
          buffer: this.readHandle('BindingResource::buffer'),
          offset: this.readU64(),
          size: this.readU64(),
        };
      case 'ImageView':
        return { name, view: this.readHandle('BindingResource::view') };
      // The last row, spelled out rather than left to a `default`, for
      // {@link ByteReader#readBindingKind}'s reason.
      default:
        return { name, sampler: this.readHandle('BindingResource::sampler') };
    }
  }

  /**
   * One `crcbl_hal::BindGroupEntry`, in the order the struct declares its fields.
   *
   * `arrayIndex` crosses beside `binding` and is not folded into it: it is the
   * bindless write path, and two entries that share a `binding` and differ only
   * in it are two distinct assignments the wire must keep apart.
   *
   * @returns {{ binding: number, arrayIndex: number, resource: object }}
   */
  readBindGroupEntry() {
    return {
      binding: this.readU32(),
      arrayIndex: this.readU32(),
      resource: this.readBindingResource('BindGroupEntry::resource'),
    };
  }

  readColorAttachment() {
    return {
      view: this.readHandle('ColorAttachment::view'),
      resolve: this.readOptHandle(),
      load: this.readEnum('ColorAttachment::load', LOAD_OP),
      store: this.readEnum('ColorAttachment::store', STORE_OP),
      clear: this.readClearValue(),
    };
  }

  readDepthStencilAttachment() {
    return {
      view: this.readHandle('DepthStencilAttachment::view'),
      readOnly: this.readPresent('DepthStencilAttachment::read_only'),
      depthLoad: this.readEnum('DepthStencilAttachment::depth_load', LOAD_OP),
      depthStore: this.readEnum(
        'DepthStencilAttachment::depth_store',
        STORE_OP
      ),
      stencilLoad: this.readEnum(
        'DepthStencilAttachment::stencil_load',
        LOAD_OP
      ),
      stencilStore: this.readEnum(
        'DepthStencilAttachment::stencil_store',
        STORE_OP
      ),
      clear: this.readClearValue(),
    };
  }

  /**
   * A `crcbl_hal::PrimitiveState`: four leaf enums and a `bool`, in the struct's
   * order. Each is named for its own field, so a byte out of position is an error
   * against the field it belongs to rather than a valid variant of the wrong one.
   *
   * @returns {{ topology: string, frontFace: string, cullMode: string, polygonMode: string, depthClamp: boolean }}
   */
  readPrimitiveState() {
    return {
      topology: this.readEnum('PrimitiveState::topology', PRIMITIVE_TOPOLOGY),
      frontFace: this.readEnum('PrimitiveState::front_face', FRONT_FACE),
      cullMode: this.readEnum('PrimitiveState::cull_mode', CULL_MODE),
      polygonMode: this.readEnum('PrimitiveState::polygon_mode', POLYGON_MODE),
      depthClamp: this.readPresent('PrimitiveState::depth_clamp'),
    };
  }

  /**
   * A `crcbl_hal::StencilFaceState`: compare, then the three `StencilOp`s in the
   * struct's order — `fail_op`, `depth_fail_op`, `pass_op`. Spelled out because
   * the three ops are the same table three times and any two read in the wrong
   * order still decodes to a face state.
   *
   * @returns {{ compare: string, failOp: string, depthFailOp: string, passOp: string }}
   */
  readStencilFaceState() {
    return {
      compare: this.readEnum('StencilFaceState::compare', COMPARE_OP),
      failOp: this.readEnum('StencilFaceState::fail_op', STENCIL_OP),
      depthFailOp: this.readEnum('StencilFaceState::depth_fail_op', STENCIL_OP),
      passOp: this.readEnum('StencilFaceState::pass_op', STENCIL_OP),
    };
  }

  /**
   * A `crcbl_hal::DepthStencilState` — the deepest optional chain on the seam.
   *
   * The stencil rides a presence byte and, when present, its `front` and `back`
   * faces come in that order — distinct in the fixture so a front/back swap goes
   * red — followed by the two masks. **There is no `reference` word**: the value
   * a draw compares against is pass state on the seam as it is in WebGPU, and
   * the pass's own `SetStencilReference` command is the only thing that carries
   * one. The bias closes it out, immediately after `writeMask`: a signed
   * `constant` — `GPUDepthBias` is an `i32` and so is the seam's field, so the
   * word on the wire is one too — and then its two floats.
   *
   * @returns {{ format: string, depthWrite: boolean, depthCompare: string,
   *   stencil: object | null, bias: { constant: number, slopeScale: number, clamp: number } }}
   */
  readDepthStencilState() {
    const format = this.readEnum('DepthStencilState::format', IMAGE_FORMAT);
    const depthWrite = this.readPresent('DepthStencilState::depth_write');
    const depthCompare = this.readEnum(
      'DepthStencilState::depth_compare',
      COMPARE_OP
    );
    let stencil = null;
    if (this.readPresent('DepthStencilState::stencil')) {
      stencil = {
        front: this.readStencilFaceState(),
        back: this.readStencilFaceState(),
        readMask: this.readU32(),
        writeMask: this.readU32(),
      };
    }
    return {
      format,
      depthWrite,
      depthCompare,
      stencil,
      bias: {
        constant: this.readI32(),
        slopeScale: this.readF32(),
        clamp: this.readF32(),
      },
    };
  }

  /**
   * A `crcbl_hal::MultisampleState`: the sample count, then the coverage flag,
   * with no sample-mask word between them. The seam carries no mask — Metal's
   * pipeline descriptor has no member for one — so the replayer fills
   * `GPUMultisampleState.mask` with every bit itself, and a stream that still
   * has the word is an older `STREAM_VERSION` the header gate refuses.
   *
   * @returns {{ samples: number, alphaToCoverage: boolean }}
   */
  readMultisampleState() {
    return {
      samples: this.readU32(),
      alphaToCoverage: this.readPresent('MultisampleState::alpha_to_coverage'),
    };
  }

  /**
   * A `crcbl_hal::BlendState`: colour source/dest/op, then alpha source/dest/op,
   * in the struct's order — six leaf codes any two of which read in the wrong
   * order still decodes to a blend state, which is why the order is pinned here.
   *
   * @returns {{ colorSrc: string, colorDst: string, colorOp: string,
   *   alphaSrc: string, alphaDst: string, alphaOp: string }}
   */
  readBlendState() {
    return {
      colorSrc: this.readEnum('BlendState::color_src', BLEND_FACTOR),
      colorDst: this.readEnum('BlendState::color_dst', BLEND_FACTOR),
      colorOp: this.readEnum('BlendState::color_op', BLEND_OP),
      alphaSrc: this.readEnum('BlendState::alpha_src', BLEND_FACTOR),
      alphaDst: this.readEnum('BlendState::alpha_dst', BLEND_FACTOR),
      alphaOp: this.readEnum('BlendState::alpha_op', BLEND_OP),
    };
  }

  /**
   * A `crcbl_hal::ColorTargetState`: a format, an optional blend behind a
   * presence byte, and the `ColorWrites` mask. `None` for the blend is a shorter
   * body than a `Some` and stays distinct from an all-zero blend.
   *
   * @returns {{ format: string, blend: object | null, writeMask: string[] }}
   */
  readColorTargetState() {
    return {
      format: this.readEnum('ColorTargetState::format', IMAGE_FORMAT),
      blend: this.readPresent('ColorTargetState::blend')
        ? this.readBlendState()
        : null,
      writeMask: this.readFlags('ColorTargetState::write_mask', COLOR_WRITES),
    };
  }
}
